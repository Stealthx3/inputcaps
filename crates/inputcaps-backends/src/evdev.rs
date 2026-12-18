// SPDX-License-Identifier: MIT OR Apache-2.0
//! The thin evdev layer: what an event node says about itself through read-only ioctls.
//!
//! Capability bits, ids, names and properties come from sysfs (see `crate::enumerate`), which needs
//! no device node. Only two things need the node itself: the absolute axes' ranges (`EVIOCGABS`)
//! and key repeat (`EVIOCGREP`). For those a node is opened read-only and non-blocking, the two
//! ioctls are issued, and it is closed again. Nothing is read from it, so no input event is ever
//! seen, and nothing is written: no grab (`EVIOCGRAB`), no force feedback, no LEDs.
//!
//! The results are a serializable [`EvdevDump`], which the capture tool stores as
//! `commands/evdev.json`, so a fixture replays what the node said.

#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use serde::{Deserialize, Serialize};

/// The name of the dump in a capture (`commands/evdev.json`).
pub const CAPTURE_NAME: &str = "evdev";

/// What a set of event nodes said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvdevDump {
    /// By node path (`/dev/input/event3`).
    pub nodes: BTreeMap<String, NodeDump>,
}

/// What one event node said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeDump {
    /// `ok`, `permission_denied`, `not_found` or `error: <kind>`.
    pub open: String,
    /// Ranges of the absolute axes asked for, by axis code: min, max, fuzz, flat, resolution.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub abs: BTreeMap<u32, [i32; 5]>,
    /// Key repeat: delay and period in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<[u32; 2]>,
}

/// `struct input_absinfo`.
#[repr(C)]
#[derive(Default)]
struct InputAbsinfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

/// Reads one node: the ranges of `abs_axes` and, when `repeat` is set, key repeat.
pub fn read_node(path: &str, abs_axes: &[u32], repeat: bool) -> NodeDump {
    let mut out = NodeDump::default();
    if !path.starts_with("/dev/input/event") || path.contains("..") {
        out.open = "error: not an event node".into();
        return out;
    }
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_CLOEXEC | nix::libc::O_NOCTTY)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => {
            out.open = match e.kind() {
                // File permissions allow the read but the open is refused: a security module
                // (a strict Snap's AppArmor profile) stands in the way, not the seat.
                std::io::ErrorKind::PermissionDenied if dac_allows_read(path) => {
                    "sandbox_denied".into()
                }
                std::io::ErrorKind::PermissionDenied => "permission_denied".into(),
                std::io::ErrorKind::NotFound => "not_found".into(),
                k => format!("error: {k}"),
            };
            return out;
        }
    };
    out.open = "ok".into();
    let fd = file.as_raw_fd();
    for &axis in abs_axes.iter().filter(|a| **a < 0x40) {
        let mut info = InputAbsinfo::default();
        let req = nix::request_code_read!(b'E', 0x40 + axis, std::mem::size_of::<InputAbsinfo>());
        // SAFETY: EVIOCGABS(axis) writes one `struct input_absinfo` into `info`, which is a
        // correctly sized and aligned #[repr(C)] value; `fd` is open for the call's duration.
        let rc = unsafe { nix::libc::ioctl(fd, req as _, &mut info as *mut InputAbsinfo) };
        if rc >= 0 {
            out.abs.insert(
                axis,
                [
                    info.minimum,
                    info.maximum,
                    info.fuzz,
                    info.flat,
                    info.resolution,
                ],
            );
        }
    }
    if repeat {
        let mut rep = [0u32; 2];
        let req = nix::request_code_read!(b'E', 0x03, std::mem::size_of::<[u32; 2]>());
        // SAFETY: EVIOCGREP writes two `unsigned int`s (delay, period) into `rep`; `fd` is open.
        let rc = unsafe { nix::libc::ioctl(fd, req as _, rep.as_mut_ptr()) };
        if rc >= 0 {
            out.repeat = Some(rep);
        }
    }
    out
}

/// One stick axis read for the drift check: `[value, min, max, fuzz, flat]` from `EVIOCGABS`, and
/// the mean of the axis' events during the sample with how many there were.
#[derive(Debug, Clone, Default)]
pub struct StickRead {
    /// The kernel's last value and the range: value, min, max, fuzz, flat.
    pub info: [i32; 5],
    /// Sum of the sampled values and their count.
    pub sampled: (i64, u32),
}

/// `struct input_event`: a timeval, then type, code and value (the last 8 bytes).
const EVENT_SIZE: usize = std::mem::size_of::<nix::libc::input_event>();
const EV_ABS: u16 = 0x03;

/// Stick drift (opt-in, pads only; the caller checks the class): the stick axes' `EVIOCGABS`
/// values of each node and, when `sample` is non-zero, the mean of their `EV_ABS` events over that
/// time. Every node is opened read-only and non-blocking, read only for `EV_ABS` events of the
/// axes asked for, and closed again; nothing is grabbed or written.
pub fn read_sticks(
    nodes: &[(String, Vec<u32>)],
    sample: std::time::Duration,
) -> BTreeMap<String, Result<BTreeMap<u32, StickRead>, String>> {
    let mut out = BTreeMap::new();
    let mut open = vec![];
    for (path, axes) in nodes {
        if !path.starts_with("/dev/input/event") || path.contains("..") {
            out.insert(path.clone(), Err("not an event node".to_string()));
            continue;
        }
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_CLOEXEC | nix::libc::O_NOCTTY)
            .open(path)
        {
            Ok(f) => f,
            Err(e) => {
                out.insert(path.clone(), Err(format!("{}", e.kind())));
                continue;
            }
        };
        let fd = file.as_raw_fd();
        let mut axes_read = BTreeMap::new();
        for &axis in axes.iter().filter(|a| **a < 0x40) {
            let mut info = InputAbsinfo::default();
            let req =
                nix::request_code_read!(b'E', 0x40 + axis, std::mem::size_of::<InputAbsinfo>());
            // SAFETY: as in `read_node`: EVIOCGABS writes one `struct input_absinfo` into `info`.
            let rc = unsafe { nix::libc::ioctl(fd, req as _, &mut info as *mut InputAbsinfo) };
            if rc >= 0 {
                axes_read.insert(
                    axis,
                    StickRead {
                        info: [info.value, info.minimum, info.maximum, info.fuzz, info.flat],
                        sampled: (0, 0),
                    },
                );
            }
        }
        open.push((path.clone(), file, axes_read));
    }
    if !sample.is_zero() && !open.is_empty() {
        use std::io::Read as _;
        let end = std::time::Instant::now() + sample;
        let mut buf = [0u8; EVENT_SIZE * 64];
        while std::time::Instant::now() < end {
            for (_, file, axes) in open.iter_mut() {
                // Drain each node until it would block (EAGAIN), so a busy pad can't overflow the
                // kernel's queue (SYN_DROPPED) between passes; the sample's end bounds a node that
                // never stops.
                while std::time::Instant::now() < end {
                    let n = match file.read(&mut buf) {
                        Ok(n) if n > 0 => n,
                        _ => break,
                    };
                    for ev in buf[..n].as_chunks::<EVENT_SIZE>().0 {
                        let t = EVENT_SIZE - 8;
                        let kind = u16::from_ne_bytes([ev[t], ev[t + 1]]);
                        let code = u16::from_ne_bytes([ev[t + 2], ev[t + 3]]) as u32;
                        let value =
                            i32::from_ne_bytes([ev[t + 4], ev[t + 5], ev[t + 6], ev[t + 7]]);
                        if kind == EV_ABS
                            && let Some(a) = axes.get_mut(&code)
                        {
                            a.sampled.0 += value as i64;
                            a.sampled.1 += 1;
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    for (path, file, axes) in open {
        drop(file);
        out.insert(path, Ok(axes));
    }
    out
}

/// Reads every event and joystick node of the live system (the capture tool's dump), with the same
/// rules as a probe: event nodes opened read-only for the two ioctls, joystick nodes only checked
/// with `access(2)`.
pub fn dump_all() -> EvdevDump {
    let root = crate::root::SystemRoot::Live;
    let mut out = EvdevDump::default();
    if root.dev_input_visible() == Some(false) {
        return out;
    }
    for g in crate::enumerate::enumerate(&root).groups {
        for inp in &g.inputs {
            if let Some((path, axes, repeat)) = crate::assemble::evdev_request(inp) {
                let n = read_node(&path, &axes, repeat);
                out.nodes.insert(path, n);
            }
            for n in inp.nodes.iter().filter(|n| n.kind == "js") {
                out.nodes.insert(n.path.clone(), check_access(&n.path));
            }
        }
    }
    out
}

/// Whether the file permissions (mode bits and POSIX ACL, the way the kernel checks them) let
/// this process read `path`. A strict Snap's AppArmor profile refuses `open` and `access(2)` on a
/// node the seat grants, but not `stat` or reading the ACL, so this tells the two apart.
pub fn dac_allows_read(path: &str) -> bool {
    use nix::unistd::{getegid, geteuid, getgroups};
    let Ok(st) = nix::sys::stat::stat(path) else {
        return false;
    };
    let uid = geteuid().as_raw();
    let mut groups: Vec<u32> = getgroups()
        .unwrap_or_default()
        .iter()
        .map(|g| g.as_raw())
        .collect();
    groups.push(getegid().as_raw());
    let acl = read_acl(path);
    dac_read(
        st.st_mode,
        st.st_uid,
        st.st_gid,
        uid,
        &groups,
        acl.as_deref(),
    )
}

/// `system.posix_acl_access` as (tag, perm, id) entries, when the node has one.
fn read_acl(path: &str) -> Option<Vec<(u16, u16, u32)>> {
    let c = std::ffi::CString::new(path).ok()?;
    let name = c"system.posix_acl_access";
    let mut buf = [0u8; 512];
    // SAFETY: `c` and `name` are NUL-terminated; `buf` is writable for its full length.
    let n = unsafe {
        nix::libc::getxattr(
            c.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    let n = usize::try_from(n).ok()?;
    parse_acl(buf.get(..n)?)
}

fn parse_acl(b: &[u8]) -> Option<Vec<(u16, u16, u32)>> {
    // Version 2 header, then 8-byte entries: tag u16, perm u16, id u32 (little-endian).
    let (head, rest) = b.split_first_chunk::<4>()?;
    if u32::from_le_bytes(*head) != 2 {
        return None;
    }
    let (entries, _) = rest.as_chunks::<8>();
    Some(
        entries
            .iter()
            .map(|e| {
                (
                    u16::from_le_bytes([e[0], e[1]]),
                    u16::from_le_bytes([e[2], e[3]]),
                    u32::from_le_bytes([e[4], e[5], e[6], e[7]]),
                )
            })
            .collect(),
    )
}

/// The kernel's read-permission check (owner, named users, groups, other; the ACL mask limits
/// named users and every group).
fn dac_read(
    mode: u32,
    owner: u32,
    group: u32,
    uid: u32,
    groups: &[u32],
    acl: Option<&[(u16, u16, u32)]>,
) -> bool {
    const USER: u16 = 0x02;
    const GROUP: u16 = 0x08;
    const MASK: u16 = 0x10;
    const R: u16 = 4;
    if uid == 0 {
        return true;
    }
    if uid == owner {
        return mode & 0o400 != 0;
    }
    let Some(acl) = acl else {
        if groups.contains(&group) {
            return mode & 0o040 != 0;
        }
        return mode & 0o004 != 0;
    };
    let mask = acl.iter().find(|e| e.0 == MASK).map_or(0o7, |e| e.1);
    if let Some(e) = acl.iter().find(|e| e.0 == USER && e.2 == uid) {
        return e.1 & mask & R != 0;
    }
    // The owning group's bits sit in the mode's group bits only when there is no mask; with an
    // ACL the group class is the GROUP_OBJ entry, masked.
    let group_obj = acl
        .iter()
        .find(|e| e.0 == 0x04)
        .map_or((mode >> 3) as u16 & 0o7, |e| e.1);
    let mut matched = false;
    if groups.contains(&group) {
        matched = true;
        if group_obj & mask & R != 0 {
            return true;
        }
    }
    for e in acl.iter().filter(|e| e.0 == GROUP && groups.contains(&e.2)) {
        matched = true;
        if e.1 & mask & R != 0 {
            return true;
        }
    }
    if matched {
        return false;
    }
    mode & 0o004 != 0
}

/// Whether this process may open `path` for reading, without opening it (`access(2)`).
pub fn check_access(path: &str) -> NodeDump {
    use nix::unistd::{AccessFlags, access};
    let open = match access(path, AccessFlags::R_OK) {
        Ok(()) => "ok".into(),
        // AppArmor refuses access(2) too, so the file permissions are evaluated by hand.
        Err(nix::errno::Errno::EACCES) if dac_allows_read(path) => "sandbox_denied".into(),
        Err(nix::errno::Errno::EACCES) | Err(nix::errno::Errno::EPERM) => {
            "permission_denied".into()
        }
        Err(nix::errno::Errno::ENOENT) => "not_found".into(),
        Err(e) => format!("error: {e}"),
    };
    NodeDump {
        open,
        ..NodeDump::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dac_read_follows_the_kernel() {
        // crw-rw---- root:input, user 1000 in input (999).
        assert!(dac_read(0o20660, 0, 999, 1000, &[1000, 999], None));
        assert!(!dac_read(0o20660, 0, 999, 1000, &[1000], None));
        // uaccess: user:1000:rw- with mask rw-.
        let acl = [
            (0x01, 6, u32::MAX),
            (0x02, 6, 1000),
            (0x04, 6, u32::MAX),
            (0x10, 6, u32::MAX),
            (0x20, 0, u32::MAX),
        ];
        assert!(dac_read(0o20660, 0, 999, 1000, &[1000], Some(&acl)));
        assert!(!dac_read(0o20660, 0, 999, 1001, &[1001], Some(&acl)));
        // A mask without read hides the named user's read.
        let masked = [
            (0x01, 6, u32::MAX),
            (0x02, 6, 1000),
            (0x04, 6, u32::MAX),
            (0x10, 2, u32::MAX),
            (0x20, 0, u32::MAX),
        ];
        assert!(!dac_read(0o20660, 0, 999, 1000, &[1000], Some(&masked)));
        let mut raw = 2u32.to_le_bytes().to_vec();
        for (t, p, i) in acl {
            raw.extend_from_slice(&u16::to_le_bytes(t));
            raw.extend_from_slice(&u16::to_le_bytes(p));
            raw.extend_from_slice(&u32::to_le_bytes(i));
        }
        assert_eq!(parse_acl(&raw).unwrap(), acl);
        assert!(parse_acl(&[1, 0, 0, 0]).is_none());
    }

    #[test]
    fn refuses_anything_but_event_nodes() {
        assert!(
            read_node("/dev/input/js0", &[], false)
                .open
                .starts_with("error")
        );
        assert!(
            read_node("/dev/input/event0/../../sda", &[], false)
                .open
                .starts_with("error")
        );
        assert_eq!(
            read_node("/dev/input/event9999", &[0], true).open,
            "not_found"
        );
    }
}

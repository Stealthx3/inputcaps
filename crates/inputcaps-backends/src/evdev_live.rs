// SPDX-License-Identifier: LGPL-2.1-or-later
//! The evdev layer's system calls (Linux): the ioctls, the drift sample and the permission checks.
//! What they may and may not do is in the parent module.

#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use super::{NodeDump, StickRead, dac_read, parse_acl};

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
    let overflow = std::fs::read_to_string("/proc/sys/kernel/overflowgid")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(65534);
    super::drop_unmapped(&mut groups, overflow);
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

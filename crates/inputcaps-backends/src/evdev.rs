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

/// Whether this process may open `path` for reading, without opening it (`access(2)`).
pub fn check_access(path: &str) -> NodeDump {
    use nix::unistd::{AccessFlags, access};
    let open = match access(path, AccessFlags::R_OK) {
        Ok(()) => "ok".into(),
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

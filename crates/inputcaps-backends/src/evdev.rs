// SPDX-License-Identifier: LGPL-2.1-or-later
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

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
#[path = "evdev_live.rs"]
mod live;

/// Event nodes exist on Linux only.
#[cfg(not(target_os = "linux"))]
mod live {
    use std::collections::BTreeMap;

    use super::{NodeDump, StickRead};

    const NONE: &str = "error: event nodes exist on Linux only";

    /// Reads nothing here.
    pub fn read_node(_: &str, _: &[u32], _: bool) -> NodeDump {
        check_access("")
    }

    /// Reads nothing here.
    pub fn read_sticks(
        nodes: &[(String, Vec<u32>)],
        _: std::time::Duration,
    ) -> BTreeMap<String, Result<BTreeMap<u32, StickRead>, String>> {
        nodes
            .iter()
            .map(|(p, _)| (p.clone(), Err(NONE.to_string())))
            .collect()
    }

    /// No node is accessible here.
    pub fn check_access(_: &str) -> NodeDump {
        NodeDump {
            open: NONE.into(),
            ..NodeDump::default()
        }
    }
}

#[cfg(target_os = "linux")]
pub use live::dac_allows_read;
pub use live::{check_access, read_node, read_sticks};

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

/// One stick axis read for the drift check: `[value, min, max, fuzz, flat]` from `EVIOCGABS`, and
/// the mean of the axis' events during the sample with how many there were.
#[derive(Debug, Clone, Default)]
pub struct StickRead {
    /// The kernel's last value and the range: value, min, max, fuzz, flat.
    pub info: [i32; 5],
    /// Sum of the sampled values and their count.
    pub sampled: (i64, u32),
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

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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

/// Drops the overflow id. In a user namespace (Flatpak's bubblewrap) every group that isn't mapped
/// shows as that id, the account's and the node's alike, so a match on it says nothing: a missing
/// group would read as the sandbox's refusal.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn drop_unmapped(groups: &mut Vec<u32>, overflow: u32) {
    groups.retain(|g| *g != overflow);
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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
    fn an_unmapped_group_is_no_match() {
        // In a Flatpak: the node belongs to an unmapped owner and group, and so do all of the
        // account's groups but its own.
        const OVERFLOW: u32 = 65534;
        let (mode, o) = (0o20660, OVERFLOW);
        let named = [(0x04, 0, u32::MAX), (0x08, 6, o), (0x10, 6, u32::MAX)];
        let mut groups = vec![o, o, 1000];
        assert!(dac_read(mode, o, o, 1000, &groups, None), "the wrong match");
        drop_unmapped(&mut groups, OVERFLOW);
        assert_eq!(groups, [1000]);
        assert!(!dac_read(mode, o, o, 1000, &groups, None));
        assert!(!dac_read(mode, o, o, 1000, &groups, Some(&named)));
        // The seat's ACL names the account itself, which is mapped.
        let seat = [(0x02, 6, 1000), (0x04, 6, u32::MAX), (0x10, 6, u32::MAX)];
        assert!(dac_read(mode, o, o, 1000, &groups, Some(&seat)));
    }

    #[cfg(target_os = "linux")]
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

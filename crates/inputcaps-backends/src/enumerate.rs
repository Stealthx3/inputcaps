// SPDX-License-Identifier: LGPL-2.1-or-later
//! Enumeration: every input device under `/sys/class/input`, with its nodes, parents, driver and
//! udev properties, grouped into physical devices and classified. Reads files only (sysfs and the
//! udev database under `/run/udev/data`), through [`SystemRoot`], so it works the same on a
//! fixture; the event nodes themselves are read by [`crate::evdev`].
//!
//! Grouping: the input devices under one HID device (a DualSense's pad, motion sensor and touchpad)
//! are one device; otherwise those under one USB device; otherwise each input device is its own.

use std::collections::BTreeMap;

use inputcaps_parse::evdev::{self as ev, Bitmap};
use inputcaps_parse::uevent::{self, UdevEntry};

use crate::root::{EntryKind, SystemRoot};

/// One input device (`/sys/class/input/inputN`) as read.
#[derive(Debug, Clone, Default)]
pub struct InputDev {
    /// `inputN`.
    pub name_in_class: String,
    /// Real sysfs path (`/sys/devices/…/inputN`).
    pub sys: String,
    /// `name`.
    pub name: Option<String>,
    /// `phys`.
    pub phys: Option<String>,
    /// `uniq`.
    pub uniq: Option<String>,
    /// `id/bustype`, `id/vendor`, `id/product`, `id/version`.
    pub ids: [Option<u16>; 4],
    /// Capability bitmaps: ev, key, abs, rel, ff, and the properties.
    pub ev: Option<Bitmap>,
    /// Keys and buttons.
    pub key: Option<Bitmap>,
    /// Absolute axes.
    pub abs: Option<Bitmap>,
    /// Relative axes.
    pub rel: Option<Bitmap>,
    /// Force-feedback effects.
    pub ff: Option<Bitmap>,
    /// Input properties.
    pub props: Option<Bitmap>,
    /// Nodes: kind (`event`, `js`, `mouse`), `/dev/input/…` path, udev entry when readable.
    pub nodes: Vec<NodeRead>,
    /// The udev entry of the input device itself (`+input:inputN`).
    pub udev: Option<UdevEntry>,
}

/// One node of an input device.
#[derive(Debug, Clone, Default)]
pub struct NodeRead {
    /// `event`, `js` or `mouse`.
    pub kind: String,
    /// `/dev/input/eventN`.
    pub path: String,
    /// Its udev database entry, when readable.
    pub udev: Option<UdevEntry>,
}

/// A group of input devices that make one physical (or virtual) device.
#[derive(Debug, Clone, Default)]
pub struct Group {
    /// The sysfs path that keys the group (a HID device, a USB device or the input device).
    pub key: String,
    /// HID device directory, when there is one.
    pub hid: Option<String>,
    /// USB device directory, when there is one.
    pub usb: Option<String>,
    /// Driver name bound to the nearest parent with a driver.
    pub driver: Option<String>,
    /// rc-core protocols file contents, for remotes.
    pub rc_protocols: Option<String>,
    /// The input devices, in `inputN` order.
    pub inputs: Vec<InputDev>,
}

/// What enumeration found.
#[derive(Debug, Clone, Default)]
pub struct Enumeration {
    /// Whether `/sys/class/input` could be listed.
    pub listed: bool,
    /// Whether the udev database could be read at all.
    pub udev_readable: bool,
    /// The groups, ordered by key.
    pub groups: Vec<Group>,
}

/// Joins a relative symlink target onto the link's directory and normalizes `.` and `..`.
pub(crate) fn resolve_link(root: &SystemRoot, link: &str) -> Option<String> {
    let target = root.read_link(link).ok()?;
    let base = if target.starts_with('/') {
        String::new()
    } else {
        link.rsplit_once('/').map(|(d, _)| d.to_string())?
    };
    let mut parts: Vec<&str> = vec![];
    for c in base.split('/').chain(target.split('/')) {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    Some(format!("/{}", parts.join("/")))
}

fn read_trim(root: &SystemRoot, path: &str) -> Option<String> {
    root.read_string(path)
        .ok()
        .map(|s| s.trim_end_matches('\n').to_string())
}

fn bitmap(root: &SystemRoot, path: &str) -> Option<Bitmap> {
    read_trim(root, path).and_then(|t| Bitmap::parse(&t, 64))
}

/// A HID device directory name: `BBBB:VVVV:PPPP.NNNN`.
fn is_hid_name(c: &str) -> bool {
    let b = c.as_bytes();
    b.len() == 19
        && b[4] == b':'
        && b[9] == b':'
        && b[14] == b'.'
        && c.split([':', '.'])
            .all(|p| p.len() == 4 && p.chars().all(|x| x.is_ascii_hexdigit()))
}

/// A USB device directory name: `B-P[.P…]` (no `:`, which interfaces have).
fn is_usb_device_name(c: &str) -> bool {
    let Some((bus, port)) = c.split_once('-') else {
        return false;
    };
    !bus.is_empty()
        && bus.chars().all(|x| x.is_ascii_digit())
        && !port.is_empty()
        && port.chars().all(|x| x.is_ascii_digit() || x == '.')
}

/// Reads every input device and groups them.
pub fn enumerate(root: &SystemRoot) -> Enumeration {
    let mut out = Enumeration::default();
    let Ok(entries) = root.read_dir("/sys/class/input") else {
        return out;
    };
    out.listed = true;
    out.udev_readable = root.read_dir("/run/udev/data").is_ok();
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for e in entries {
        if !e.name.starts_with("input") || !e.name[5..].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let class_path = format!("/sys/class/input/{}", e.name);
        let Some(sys) = (match e.kind {
            EntryKind::Symlink => resolve_link(root, &class_path),
            _ => Some(class_path.clone()),
        }) else {
            continue;
        };
        let dev = read_input(root, &e.name, &sys);
        let parents = parents_of(&sys);
        let hid = parents.iter().find(|p| is_hid_name(last(p))).cloned();
        let usb = parents
            .iter()
            .find(|p| is_usb_device_name(last(p)))
            .cloned();
        let key = hid
            .clone()
            .or_else(|| usb.clone())
            .unwrap_or_else(|| sys.clone());
        let g = groups.entry(key.clone()).or_insert_with(|| Group {
            key: key.clone(),
            hid: hid.clone(),
            usb: usb.clone(),
            driver: parents
                .iter()
                .find_map(|p| resolve_link(root, &format!("{p}/driver")))
                .map(|d| last(&d).to_string()),
            rc_protocols: parents
                .iter()
                .find(|p| last(p).starts_with("rc") && p.contains("/rc/"))
                .and_then(|p| read_trim(root, &format!("{p}/protocols"))),
            inputs: vec![],
        });
        g.inputs.push(dev);
    }
    for g in groups.values_mut() {
        g.inputs
            .sort_by_key(|d| d.name_in_class[5..].parse::<u32>().unwrap_or(u32::MAX));
    }
    out.groups = groups.into_values().collect();
    out
}

fn last(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// The ancestors of an input device's sysfs path, nearest first (the input device excluded).
fn parents_of(sys: &str) -> Vec<String> {
    let mut out = vec![];
    let mut p = sys.to_string();
    while let Some((up, _)) = p.rsplit_once('/') {
        if up.len() <= "/sys/devices".len() {
            break;
        }
        // `…/input/inputN`: the `input` directory is not a device.
        if !up.ends_with("/input") {
            out.push(up.to_string());
        }
        p = up.to_string();
    }
    out
}

fn read_input(root: &SystemRoot, name: &str, sys: &str) -> InputDev {
    let f = |a: &str| format!("{sys}/{a}");
    let id = |a: &str| read_trim(root, &f(&format!("id/{a}"))).and_then(|t| ev::hex_u16(&t));
    let mut nodes = vec![];
    if let Ok(children) = root.read_dir(sys) {
        for c in children {
            let kind = ["event", "js", "mouse"].into_iter().find(|k| {
                c.name.starts_with(k)
                    && c.name[k.len()..].chars().all(|x| x.is_ascii_digit())
                    && c.name.len() > k.len()
            });
            let Some(kind) = kind else { continue };
            let ue = root
                .read_string(&f(&format!("{}/uevent", c.name)))
                .map(|t| uevent::parse(&t))
                .unwrap_or_default();
            let path = ue
                .get("DEVNAME")
                .map(|d| format!("/dev/{d}"))
                .unwrap_or_else(|| format!("/dev/input/{}", c.name));
            let udev = match (ue.get("MAJOR"), ue.get("MINOR")) {
                (Some(ma), Some(mi)) => root
                    .read_string(&format!("/run/udev/data/c{ma}:{mi}"))
                    .ok()
                    .map(|t| uevent::parse_udev_db(&t)),
                _ => None,
            };
            nodes.push(NodeRead {
                kind: kind.to_string(),
                path,
                udev,
            });
        }
    }
    nodes.sort_by(|a, b| (kind_rank(&a.kind), &a.path).cmp(&(kind_rank(&b.kind), &b.path)));
    InputDev {
        name_in_class: name.to_string(),
        sys: sys.to_string(),
        name: read_trim(root, &f("name")),
        phys: read_trim(root, &f("phys")).filter(|s| !s.is_empty()),
        uniq: read_trim(root, &f("uniq"))
            .filter(|s| !s.is_empty())
            .map(address_form),
        ids: [id("bustype"), id("vendor"), id("product"), id("version")],
        ev: bitmap(root, &f("capabilities/ev")),
        key: bitmap(root, &f("capabilities/key")),
        abs: bitmap(root, &f("capabilities/abs")),
        rel: bitmap(root, &f("capabilities/rel")),
        ff: bitmap(root, &f("capabilities/ff")),
        props: bitmap(root, &f("properties")),
        nodes,
        udev: root
            .read_string(&format!("/run/udev/data/+input:{name}"))
            .ok()
            .map(|t| uevent::parse_udev_db(&t)),
    }
}

fn kind_rank(k: &str) -> u8 {
    match k {
        "event" => 0,
        "js" => 1,
        _ => 2,
    }
}

/// A `uniq` that is a hardware address (a Bluetooth device's, `00:00:5e:00:53:0a` as the kernel
/// prints it) in upper case, the form AudioCaps hashes, so one headset's audio endpoint and its media
/// buttons get the same hash and the bundle can join them. Anything else is kept as it is.
pub(crate) fn address_form(uniq: String) -> String {
    if is_address(&uniq) {
        uniq.to_ascii_uppercase()
    } else {
        uniq
    }
}

/// Whether `s` is a hardware address in the colon form the kernel writes in `uniq` and `phys`.
pub(crate) fn is_address(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 17
        && b.iter().enumerate().all(|(i, c)| {
            if i % 3 == 2 {
                *c == b':'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_addresses_take_audiocaps_form() {
        assert_eq!(
            address_form("00:00:5e:00:53:0a".into()),
            "00:00:5E:00:53:0A"
        );
        assert_eq!(address_form("0123abcd".into()), "0123abcd");
        assert_eq!(
            address_form("00:00:5e:00:53:0g".into()),
            "00:00:5e:00:53:0g"
        );
    }

    #[test]
    fn names_and_parents() {
        assert!(is_hid_name("0003:054C:0CE6.0003"));
        assert!(!is_hid_name("0003:054C:0CE6"));
        assert!(is_usb_device_name("1-1") && is_usb_device_name("3-2.4"));
        assert!(!is_usb_device_name("1-1:1.0") && !is_usb_device_name("usb1"));
        let p = parents_of("/sys/devices/virtual/misc/uhid/0003:054C:0CE6.0003/input/input21");
        assert_eq!(p[0], "/sys/devices/virtual/misc/uhid/0003:054C:0CE6.0003");
    }
}

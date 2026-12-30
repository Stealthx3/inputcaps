// SPDX-License-Identifier: MIT OR Apache-2.0
//! HID report descriptor parser (HID 1.11 §6.2.2): the short-item stream sysfs exposes as
//! `report_descriptor`, reduced to what a capability report needs: the top-level application
//! collections, the size of every report, and the usage pages in use.
//!
//! Long items are skipped. Global items honour Push/Pop (bounded), local usages understand the
//! 32-bit extended form (usage page in the high 16 bits), and collections are bounded in depth.
//! Nothing here panics on any input.

use std::collections::BTreeMap;
use std::fmt;

/// Largest descriptor accepted (the kernel's `HID_MAX_DESCRIPTOR_SIZE`).
const MAX_LEN: usize = 4096;
/// Deepest Push nesting accepted.
const MAX_PUSH: usize = 16;
/// Deepest collection nesting accepted.
const MAX_DEPTH: usize = 32;

/// The kind of a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReportKind {
    /// Device to host data (Input main item).
    Input,
    /// Host to device data (Output main item).
    Output,
    /// Configuration data (Feature main item).
    Feature,
}

/// The size of one report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportSize {
    /// Report ID; 0 when the descriptor uses none.
    pub id: u8,
    /// Input, Output or Feature.
    pub kind: ReportKind,
    /// Payload bits, summed over the main items of the report (the ID byte is not counted).
    pub bits: u32,
}

/// A top-level Application collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Application {
    /// Usage page of the collection's usage.
    pub usage_page: u16,
    /// The collection's usage.
    pub usage: u16,
}

/// What the parser extracts from a descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportDescriptor {
    /// Top-level Application collections, in descriptor order.
    pub applications: Vec<Application>,
    /// One entry per (id, kind), sorted by kind then id.
    pub reports: Vec<ReportSize>,
    /// Distinct usage pages seen, sorted.
    pub usage_pages: Vec<u16>,
}

/// Why a descriptor was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HidError {
    /// Longer than 4096 bytes.
    TooLong,
    /// An item runs past the end of the data.
    Truncated,
    /// More than 16 nested Push items.
    StackOverflow,
    /// End Collection without an open collection, Pop without Push, or collections left open.
    Unbalanced,
    /// Collections nested more than 32 deep.
    TooDeep,
}

impl fmt::Display for HidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLong => "report descriptor longer than 4096 bytes",
            Self::Truncated => "report descriptor item runs past the end",
            Self::StackOverflow => "report descriptor Push nesting too deep",
            Self::Unbalanced => "report descriptor has unbalanced Push/Pop or collections",
            Self::TooDeep => "report descriptor collections nested too deep",
        })
    }
}

impl std::error::Error for HidError {}

/// Global item state, the part Push/Pop save and restore.
#[derive(Clone, Copy, Default)]
struct Globals {
    usage_page: u16,
    report_size: u32,
    report_count: u32,
    report_id: u8,
}

/// A local usage: an explicit usage page (extended form) and the usage.
#[derive(Clone, Copy)]
struct LocalUsage {
    page: Option<u16>,
    usage: u16,
}

impl LocalUsage {
    fn from_item(data: u32, size: usize) -> Self {
        if size == 4 {
            Self {
                page: Some((data >> 16) as u16),
                usage: (data & 0xFFFF) as u16,
            }
        } else {
            Self {
                page: None,
                usage: (data & 0xFFFF) as u16,
            }
        }
    }
}

/// Parses the raw bytes of a sysfs `report_descriptor`.
pub fn parse(bytes: &[u8]) -> Result<ReportDescriptor, HidError> {
    if bytes.len() > MAX_LEN {
        return Err(HidError::TooLong);
    }
    let mut globals = Globals::default();
    let mut stack: Vec<Globals> = Vec::new();
    let mut first_usage: Option<LocalUsage> = None;
    let mut depth = 0usize;
    let mut applications = Vec::new();
    let mut bits: BTreeMap<(ReportKind, u8), u32> = BTreeMap::new();
    let mut pages: Vec<u16> = Vec::new();

    let mut pos = 0usize;
    while let Some(&prefix) = bytes.get(pos) {
        if prefix == 0xFE {
            // Long item: 0xFE, data length, long tag, data. Skipped.
            let len = *bytes.get(pos + 1).ok_or(HidError::Truncated)? as usize;
            let end = pos + 3 + len;
            if end > bytes.len() {
                return Err(HidError::Truncated);
            }
            pos = end;
            continue;
        }
        let size = match prefix & 0x03 {
            3 => 4,
            n => usize::from(n),
        };
        let kind = (prefix >> 2) & 0x03;
        let tag = prefix >> 4;
        let raw = bytes
            .get(pos + 1..pos + 1 + size)
            .ok_or(HidError::Truncated)?;
        let data = raw
            .iter()
            .rev()
            .fold(0u32, |acc, b| (acc << 8) | u32::from(*b));
        pos += 1 + size;

        match kind {
            // Main
            0 => {
                match tag {
                    0x8..=0xB if tag != 0xA => {
                        let k = match tag {
                            0x8 => ReportKind::Input,
                            0x9 => ReportKind::Output,
                            _ => ReportKind::Feature,
                        };
                        let n = globals.report_size.saturating_mul(globals.report_count);
                        if n > 0 {
                            let e = bits.entry((k, globals.report_id)).or_insert(0);
                            *e = e.saturating_add(n);
                        }
                    }
                    0xA => {
                        if depth >= MAX_DEPTH {
                            return Err(HidError::TooDeep);
                        }
                        if depth == 0 && data & 0xFF == 1 {
                            let (usage_page, usage) = match first_usage {
                                Some(u) => (u.page.unwrap_or(globals.usage_page), u.usage),
                                None => (globals.usage_page, 0),
                            };
                            applications.push(Application { usage_page, usage });
                        }
                        depth += 1;
                    }
                    0xC => {
                        depth = depth.checked_sub(1).ok_or(HidError::Unbalanced)?;
                    }
                    _ => {}
                }
                first_usage = None; // local state ends with every main item
            }
            // Global
            1 => match tag {
                0x0 => {
                    globals.usage_page = (data & 0xFFFF) as u16;
                    pages.push(globals.usage_page);
                }
                0x7 => globals.report_size = data,
                0x8 => globals.report_id = (data & 0xFF) as u8,
                0x9 => globals.report_count = data,
                0xA => {
                    if stack.len() >= MAX_PUSH {
                        return Err(HidError::StackOverflow);
                    }
                    stack.push(globals);
                }
                0xB => globals = stack.pop().ok_or(HidError::Unbalanced)?,
                _ => {}
            },
            // Local: Usage / Usage Minimum
            2 if tag <= 1 => {
                let u = LocalUsage::from_item(data, size);
                if let Some(p) = u.page {
                    pages.push(p);
                }
                if first_usage.is_none() {
                    first_usage = Some(u);
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err(HidError::Unbalanced);
    }

    pages.sort_unstable();
    pages.dedup();
    let reports = bits
        .into_iter()
        .map(|((kind, id), bits)| ReportSize { id, kind, bits })
        .collect();
    Ok(ReportDescriptor {
        applications,
        reports,
        usage_pages: pages,
    })
}

impl ReportDescriptor {
    /// Whether any usage page is vendor-defined (`0xFF00..=0xFFFF`).
    pub fn vendor_defined(&self) -> bool {
        self.usage_pages.iter().any(|p| *p >= 0xFF00)
    }

    /// Payload size in bytes (rounded up) of the report with this kind and ID.
    pub fn report_bytes(&self, kind: ReportKind, id: u8) -> Option<u32> {
        self.reports
            .iter()
            .find(|r| r.kind == kind && r.id == id)
            .map(|r| r.bits.div_ceil(8))
    }
}

/// A snake_case name for what an application collection is.
pub fn application_name(a: &Application) -> &'static str {
    if a.usage_page >= 0xFF00 {
        return "vendor";
    }
    match (a.usage_page, a.usage) {
        (0x01, 0x01) => "pointer",
        (0x01, 0x02) => "mouse",
        (0x01, 0x04) => "joystick",
        (0x01, 0x05) => "gamepad",
        (0x01, 0x06) => "keyboard",
        (0x01, 0x07) => "keypad",
        (0x01, 0x08) => "multi_axis_controller",
        (0x01, 0x80) => "system_control",
        (0x0C, 0x01) => "consumer_control",
        (0x0D, 0x04) => "touch_screen",
        (0x0D, 0x05) => "touchpad",
        (0x0D, 0x02) => "pen",
        (0x0D, _) => "digitizer",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrors `vendor_rdesc` in scripts/sim/simdev.py.
    fn vendor_rdesc(
        inputs: &[(u8, u16)],
        outputs: &[(u8, u16)],
        features: &[(u8, u16)],
    ) -> Vec<u8> {
        let mut d = vec![0x05, 0x01, 0x09, 0x05, 0xA1, 0x01];
        d.extend([0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08]);
        for (main, reports) in [(0x81, inputs), (0x91, outputs), (0xB1, features)] {
            for &(rid, size) in reports {
                d.extend([0x85, rid, 0x06, 0x00, 0xFF, 0x09, 0x20, 0x96]);
                d.extend([(size & 0xFF) as u8, (size >> 8) as u8, main, 0x02]);
            }
        }
        d.push(0xC0);
        d
    }

    #[test]
    fn dualsense_shaped() {
        let d = vendor_rdesc(
            &[(0x01, 63)],
            &[(0x02, 47)],
            &[(0x05, 40), (0x09, 19), (0x20, 63)],
        );
        let r = parse(&d).unwrap();
        assert_eq!(
            r.applications,
            vec![Application {
                usage_page: 1,
                usage: 5
            }]
        );
        assert_eq!(application_name(&r.applications[0]), "gamepad");
        assert_eq!(r.reports.len(), 5);
        assert!(r.vendor_defined());
        assert_eq!(r.report_bytes(ReportKind::Input, 1), Some(63));
        assert_eq!(r.report_bytes(ReportKind::Output, 2), Some(47));
        assert_eq!(r.report_bytes(ReportKind::Feature, 5), Some(40));
        assert_eq!(r.report_bytes(ReportKind::Feature, 9), Some(19));
        assert_eq!(r.report_bytes(ReportKind::Feature, 0x20), Some(63));
        assert_eq!(r.report_bytes(ReportKind::Input, 2), None);
        // Sorted by kind, then id.
        assert_eq!(r.reports.first().map(|x| x.kind), Some(ReportKind::Input));
        assert_eq!(r.reports.last().map(|x| x.id), Some(0x20));
        assert_eq!(r.usage_pages, vec![0x01, 0xFF00]);
    }

    #[test]
    fn boot_keyboard() {
        let d = [
            0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00,
            0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01,
            0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01,
            0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07,
            0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
        ];
        let r = parse(&d).unwrap();
        assert_eq!(application_name(&r.applications[0]), "keyboard");
        assert_eq!(r.report_bytes(ReportKind::Input, 0), Some(8));
        assert_eq!(r.report_bytes(ReportKind::Output, 0), Some(1));
        assert_eq!(r.usage_pages, vec![0x01, 0x07, 0x08]);
        assert!(!r.vendor_defined());
    }

    #[test]
    fn wheel_mouse() {
        let d = [
            0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01,
            0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01,
            0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81,
            0x25, 0x7F, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xC0, 0xC0,
        ];
        let r = parse(&d).unwrap();
        assert_eq!(r.applications.len(), 1);
        assert_eq!(application_name(&r.applications[0]), "mouse");
        assert_eq!(r.report_bytes(ReportKind::Input, 0), Some(4));
    }

    #[test]
    fn extended_usage_push_pop_and_long_item() {
        let d = [
            0xFE, 0x02, 0x10, 0xAA, 0xBB, // long item, skipped
            0x0B, 0x05, 0x00, 0x0D, 0x00, // Usage (0x000D0005), extended
            0xA1, 0x01, // Application
            0xA4, // Push
            0x75, 0x08, 0x95, 0x02, 0x81, 0x02, // 16 bits
            0xB4, // Pop: size/count back to 0
            0x81, 0x02, // adds nothing
            0xC0,
        ];
        let r = parse(&d).unwrap();
        assert_eq!(application_name(&r.applications[0]), "touchpad");
        assert_eq!(r.report_bytes(ReportKind::Input, 0), Some(2));
        assert_eq!(r.usage_pages, vec![0x0D]);
    }

    #[test]
    fn errors_not_panics() {
        assert_eq!(parse(&[0x05]), Err(HidError::Truncated));
        assert_eq!(parse(&[0x06, 0x00]), Err(HidError::Truncated));
        assert_eq!(parse(&[0xFE, 0x05, 0x00, 0x01]), Err(HidError::Truncated));
        assert_eq!(parse(&[0xC0]), Err(HidError::Unbalanced));
        assert_eq!(parse(&[0xB4]), Err(HidError::Unbalanced));
        assert_eq!(parse(&[0xA1, 0x01]), Err(HidError::Unbalanced));
        assert_eq!(parse(&[0u8; 5000]), Err(HidError::TooLong));
        assert_eq!(parse(&[0xA4; 17]), Err(HidError::StackOverflow));
        assert_eq!(parse(&[0xA1, 0x00].repeat(33)), Err(HidError::TooDeep));
        assert_eq!(parse(&[]).map(|r| r.reports.len()), Ok(0));
        assert!(!HidError::Truncated.to_string().is_empty());
    }

    // The fixture's paths contain `:`, which Windows can't check out.
    #[cfg(not(windows))]
    #[test]
    fn qemu_usb_tablet_fixture() {
        let d = include_bytes!(
            "../../../tests/fixtures/lab-sim/root/sys/devices/pci0000:00/0000:00:02.1/0000:02:00.0/usb1/1-1/1-1:1.0/0003:0627:0001.0001/report_descriptor"
        );
        let r = parse(d).unwrap();
        let name = application_name(&r.applications[0]);
        assert!(name == "pointer" || name == "mouse", "{name}");
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-parse/src/cec.rs;
// short audio descriptors dropped (audio only).
//! CEC message payloads: physical addresses, vendor ids and OSD names.

/// Device type named by a logical address.
pub fn device_type(logical: u8) -> &'static str {
    match logical {
        0 => "tv",
        1 | 2 | 9 => "recording",
        3 | 6 | 7 | 10 => "tuner",
        4 | 8 | 11 => "playback",
        5 => "audio_system",
        12 | 13 => "backup",
        14 => "specific",
        _ => "unregistered",
    }
}

/// `<Report Physical Address>`: physical address (2 bytes) and device type.
pub fn physical_address(payload: &[u8]) -> Option<u16> {
    let b = payload.get(..2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

/// The physical address of a device that isn't connected (`f.f.f.f`).
pub const NOT_CONNECTED: u16 = 0xffff;

/// A physical address as CEC writes it (`1.0.0.0`); `None` for `f.f.f.f` (not connected). For text
/// shown to people; snapshots carry the number.
pub fn format_physical(pa: u16) -> Option<String> {
    (pa != 0xffff).then(|| {
        format!(
            "{:x}.{:x}.{:x}.{:x}",
            pa >> 12,
            (pa >> 8) & 0xf,
            (pa >> 4) & 0xf,
            pa & 0xf
        )
    })
}

/// `<Device Vendor ID>`: a 24-bit IEEE OUI.
pub fn vendor_id(payload: &[u8]) -> Option<u32> {
    let b = payload.get(..3)?;
    Some(u32::from_be_bytes([0, b[0], b[1], b[2]]))
}

/// `<Set OSD Name>`: up to 14 printable ASCII characters.
pub fn osd_name(payload: &[u8]) -> Option<String> {
    let s: String = payload
        .iter()
        .take(14)
        .filter(|b| b.is_ascii_graphic() || **b == b' ')
        .map(|b| *b as char)
        .collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads() {
        assert_eq!(physical_address(&[0x10, 0x00, 0x05]), Some(0x1000));
        assert_eq!(vendor_id(&[0x00, 0x05, 0xcd]), Some(0x0005cd));
        assert_eq!(osd_name(b"AVR-S660H"), Some("AVR-S660H".into()));
        assert_eq!(osd_name(&[0, 1]), None);
        assert_eq!(device_type(5), "audio_system");
    }
}

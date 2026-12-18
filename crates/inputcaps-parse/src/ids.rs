// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-parse/src/ids.rs;
// the CEC vendor table only; PNP manufacturers are an EDID matter.
//! Name tables: CEC (IEEE OUI) vendor ids. A missing entry means "not in the table", never a guess.

/// Vendor name for a CEC vendor id (IEEE OUI).
pub fn cec_vendor(oui: u32) -> Option<&'static str> {
    Some(match oui {
        0x0005cd => "Denon",
        0x0000f0 => "Samsung",
        0x00e091 => "LG",
        0x080046 => "Sony",
        0x008045 => "Panasonic",
        0x00903e => "Philips",
        0x000039 => "Toshiba",
        0x0009b0 => "Onkyo",
        0x00a0de => "Yamaha",
        0x00e036 => "Pioneer",
        0x08001f => "Sharp",
        0x001582 => "Pulse-Eight",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables() {
        assert_eq!(cec_vendor(0x0005cd), Some("Denon"));
        assert_eq!(cec_vendor(1), None);
    }
}

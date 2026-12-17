// SPDX-License-Identifier: MIT OR Apache-2.0
//! evdev capability bitmaps as sysfs prints them (`capabilities/key`, `properties`, …) and the names
//! of the codes in them (`linux/input-event-codes.h`).
//!
//! sysfs prints a bitmap as space-separated hexadecimal words, most significant word first; each
//! word is one `unsigned long` of the kernel that printed it (64 bits on 64-bit kernels).

/// A capability bitmap.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bitmap {
    words: Vec<u64>, // least significant word first
}

impl Bitmap {
    /// Parses a sysfs bitmap. `word_bits` is the kernel's `unsigned long` width (64 or 32).
    /// Returns `None` on anything that isn't hexadecimal words.
    pub fn parse(text: &str, word_bits: u32) -> Option<Self> {
        let mut words = Vec::new();
        for w in text.split_whitespace().rev() {
            if w.len() > (word_bits / 4) as usize {
                return None;
            }
            words.push(u64::from_str_radix(w, 16).ok()?);
        }
        if word_bits == 32 {
            // Pack pairs of 32-bit words into 64-bit ones.
            words = words
                .chunks(2)
                .map(|c| c[0] | (c.get(1).copied().unwrap_or(0) << 32))
                .collect();
        }
        Some(Self { words })
    }

    /// Whether bit `n` is set.
    pub fn has(&self, n: u32) -> bool {
        self.words
            .get((n / 64) as usize)
            .is_some_and(|w| w & (1u64 << (n % 64)) != 0)
    }

    /// The set bits, ascending.
    pub fn bits(&self) -> impl Iterator<Item = u32> + '_ {
        self.words.iter().enumerate().flat_map(|(i, w)| {
            (0..64u32)
                .filter(move |b| w & (1u64 << b) != 0)
                .map(move |b| i as u32 * 64 + b)
        })
    }

    /// Number of set bits.
    pub fn count(&self) -> u32 {
        self.words.iter().map(|w| w.count_ones()).sum()
    }
}

/// Event type names (`EV_*`).
pub fn event_type_name(t: u32) -> Option<&'static str> {
    Some(match t {
        0x00 => "EV_SYN",
        0x01 => "EV_KEY",
        0x02 => "EV_REL",
        0x03 => "EV_ABS",
        0x04 => "EV_MSC",
        0x05 => "EV_SW",
        0x11 => "EV_LED",
        0x12 => "EV_SND",
        0x14 => "EV_REP",
        0x15 => "EV_FF",
        0x16 => "EV_PWR",
        0x17 => "EV_FF_STATUS",
        _ => return None,
    })
}

/// Absolute axis names (`ABS_*`).
pub fn abs_name(a: u32) -> Option<&'static str> {
    Some(match a {
        0x00 => "ABS_X",
        0x01 => "ABS_Y",
        0x02 => "ABS_Z",
        0x03 => "ABS_RX",
        0x04 => "ABS_RY",
        0x05 => "ABS_RZ",
        0x06 => "ABS_THROTTLE",
        0x07 => "ABS_RUDDER",
        0x08 => "ABS_WHEEL",
        0x09 => "ABS_GAS",
        0x0a => "ABS_BRAKE",
        0x10 => "ABS_HAT0X",
        0x11 => "ABS_HAT0Y",
        0x12 => "ABS_HAT1X",
        0x13 => "ABS_HAT1Y",
        0x14 => "ABS_HAT2X",
        0x15 => "ABS_HAT2Y",
        0x16 => "ABS_HAT3X",
        0x17 => "ABS_HAT3Y",
        0x18 => "ABS_PRESSURE",
        0x19 => "ABS_DISTANCE",
        0x1a => "ABS_TILT_X",
        0x1b => "ABS_TILT_Y",
        0x1c => "ABS_TOOL_WIDTH",
        0x20 => "ABS_VOLUME",
        0x21 => "ABS_PROFILE",
        0x28 => "ABS_MISC",
        0x2f => "ABS_MT_SLOT",
        0x30 => "ABS_MT_TOUCH_MAJOR",
        0x31 => "ABS_MT_TOUCH_MINOR",
        0x32 => "ABS_MT_WIDTH_MAJOR",
        0x33 => "ABS_MT_WIDTH_MINOR",
        0x34 => "ABS_MT_ORIENTATION",
        0x35 => "ABS_MT_POSITION_X",
        0x36 => "ABS_MT_POSITION_Y",
        0x37 => "ABS_MT_TOOL_TYPE",
        0x38 => "ABS_MT_BLOB_ID",
        0x39 => "ABS_MT_TRACKING_ID",
        0x3a => "ABS_MT_PRESSURE",
        0x3b => "ABS_MT_DISTANCE",
        0x3c => "ABS_MT_TOOL_X",
        0x3d => "ABS_MT_TOOL_Y",
        _ => return None,
    })
}

/// Relative axis names (`REL_*`).
pub fn rel_name(r: u32) -> Option<&'static str> {
    Some(match r {
        0x00 => "REL_X",
        0x01 => "REL_Y",
        0x02 => "REL_Z",
        0x03 => "REL_RX",
        0x04 => "REL_RY",
        0x05 => "REL_RZ",
        0x06 => "REL_HWHEEL",
        0x07 => "REL_DIAL",
        0x08 => "REL_WHEEL",
        0x09 => "REL_MISC",
        0x0b => "REL_WHEEL_HI_RES",
        0x0c => "REL_HWHEEL_HI_RES",
        _ => return None,
    })
}

/// Force-feedback effect names (`FF_*`).
pub fn ff_name(f: u32) -> Option<&'static str> {
    Some(match f {
        0x50 => "FF_RUMBLE",
        0x51 => "FF_PERIODIC",
        0x52 => "FF_CONSTANT",
        0x53 => "FF_SPRING",
        0x54 => "FF_FRICTION",
        0x55 => "FF_DAMPER",
        0x56 => "FF_INERTIA",
        0x57 => "FF_RAMP",
        0x58 => "FF_SQUARE",
        0x59 => "FF_TRIANGLE",
        0x5a => "FF_SINE",
        0x5b => "FF_SAW_UP",
        0x5c => "FF_SAW_DOWN",
        0x5d => "FF_CUSTOM",
        0x60 => "FF_GAIN",
        0x61 => "FF_AUTOCENTER",
        _ => return None,
    })
}

/// Input property names (`INPUT_PROP_*`).
pub fn prop_name(p: u32) -> Option<&'static str> {
    Some(match p {
        0 => "INPUT_PROP_POINTER",
        1 => "INPUT_PROP_DIRECT",
        2 => "INPUT_PROP_BUTTONPAD",
        3 => "INPUT_PROP_SEMI_MT",
        4 => "INPUT_PROP_TOPBUTTONPAD",
        5 => "INPUT_PROP_POINTING_STICK",
        6 => "INPUT_PROP_ACCELEROMETER",
        _ => return None,
    })
}

/// `BTN_SOUTH` (also `BTN_A`, `BTN_GAMEPAD`): the first gamepad button.
pub const BTN_SOUTH: u32 = 0x130;
/// `BTN_JOYSTICK` (`BTN_TRIGGER`): the first joystick button.
pub const BTN_JOYSTICK: u32 = 0x120;
/// `INPUT_PROP_ACCELEROMETER`.
pub const PROP_ACCELEROMETER: u32 = 6;

/// A name for each set bit, from `names`; bits without a name become `CODE_0x..`.
pub fn names(bitmap: &Bitmap, names: fn(u32) -> Option<&'static str>) -> Vec<String> {
    bitmap
        .bits()
        .map(|b| names(b).map_or_else(|| format!("CODE_0x{b:02x}"), String::from))
        .collect()
}

/// Parses a sysfs `id/*` value (hexadecimal, e.g. `054c`).
pub fn hex_u16(text: &str) -> Option<u16> {
    u16::from_str_radix(text.trim(), 16).ok()
}

/// Splits a `MAJOR:MINOR` device number (sysfs `dev`).
pub fn dev_number(text: &str) -> Option<(u32, u32)> {
    let (a, b) = text.trim().split_once(':')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dualsense_bitmaps() {
        let key = Bitmap::parse("7fdb000000000000 0 0 0 0", 64).unwrap();
        assert!(key.has(BTN_SOUTH));
        assert!(!key.has(BTN_JOYSTICK));
        assert_eq!(key.count(), 13);
        let abs = Bitmap::parse("3003f", 64).unwrap();
        assert_eq!(
            names(&abs, abs_name),
            [
                "ABS_X",
                "ABS_Y",
                "ABS_Z",
                "ABS_RX",
                "ABS_RY",
                "ABS_RZ",
                "ABS_HAT0X",
                "ABS_HAT0Y"
            ]
        );
        let ff = Bitmap::parse("107030000 0", 64).unwrap();
        assert_eq!(names(&ff, ff_name)[0], "FF_RUMBLE");
        let ev = Bitmap::parse("20000b", 64).unwrap();
        assert_eq!(
            names(&ev, event_type_name),
            ["EV_SYN", "EV_KEY", "EV_ABS", "EV_FF"]
        );
    }

    #[test]
    fn malformed_and_32_bit() {
        assert!(Bitmap::parse("xyz", 64).is_none());
        assert!(Bitmap::parse("11112222333344445", 64).is_none());
        assert_eq!(Bitmap::parse("", 64).unwrap().count(), 0);
        let b = Bitmap::parse("1 80000000", 32).unwrap();
        assert!(b.has(31) && b.has(32) && b.count() == 2);
        assert_eq!(dev_number("13:75\n"), Some((13, 75)));
        assert_eq!(hex_u16("054c\n"), Some(0x054c));
    }
}

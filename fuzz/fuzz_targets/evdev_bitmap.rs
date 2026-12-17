// SPDX-License-Identifier: MIT OR Apache-2.0
//! sysfs capability bitmaps parse without panicking, on 64- and 32-bit word widths, and their
//! names resolve for every set bit.
#![no_main]

use inputcaps_parse::evdev::{self as ev, Bitmap};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let t = String::from_utf8_lossy(data);
    for bits in [64, 32] {
        if let Some(b) = Bitmap::parse(&t, bits) {
            let _ = b.count();
            let _ = ev::names(&b, ev::abs_name);
            let _ = b.has(0x130);
        }
    }
    let _ = ev::dev_number(&t);
    let _ = ev::hex_u16(&t);
});

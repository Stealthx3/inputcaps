// SPDX-License-Identifier: MIT OR Apache-2.0
//! sysfs `uevent` files and udev database entries parse without panicking.
#![no_main]

use inputcaps_parse::uevent;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let t = String::from_utf8_lossy(data);
    let _ = uevent::parse(&t);
    let _ = uevent::parse_udev_db(&t);
});

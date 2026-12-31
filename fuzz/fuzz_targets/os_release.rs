// SPDX-License-Identifier: LGPL-2.1-or-later
//! `/etc/os-release` parsing never panics.
#![no_main]

use inputcaps_parse::os_release;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let kv = os_release::parse(&String::from_utf8_lossy(data));
    let _ = os_release::get(&kv, "ID");
});

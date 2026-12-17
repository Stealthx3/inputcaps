// SPDX-License-Identifier: MIT OR Apache-2.0
//! rc-core `protocols` text parses without panicking.
#![no_main]

use inputcaps_parse::rc;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rc::protocols(&String::from_utf8_lossy(data));
});

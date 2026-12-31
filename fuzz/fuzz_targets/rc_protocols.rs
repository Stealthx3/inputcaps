// SPDX-License-Identifier: LGPL-2.1-or-later
//! rc-core `protocols` text parses without panicking.
#![no_main]

use inputcaps_parse::rc;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rc::protocols(&String::from_utf8_lossy(data));
});

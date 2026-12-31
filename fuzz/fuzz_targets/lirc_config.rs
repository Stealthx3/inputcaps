// SPDX-License-Identifier: LGPL-2.1-or-later
//! LIRC option and remote configuration text parses without panicking.
#![no_main]

use inputcaps_parse::lirc;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = lirc::options(&text);
    let _ = lirc::remotes(&text);
    let _ = lirc::includes(&text);
});

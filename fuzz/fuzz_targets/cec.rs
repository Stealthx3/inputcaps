// SPDX-License-Identifier: MIT OR Apache-2.0
//! CEC message payloads parse without panicking.
#![no_main]

use inputcaps_parse::{cec, ids};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = cec::physical_address(data);
    if let Some(v) = cec::vendor_id(data) {
        let _ = ids::cec_vendor(v);
    }
    let _ = cec::osd_name(data);
    if let Some(b) = data.first() {
        let _ = cec::device_type(*b);
    }
});

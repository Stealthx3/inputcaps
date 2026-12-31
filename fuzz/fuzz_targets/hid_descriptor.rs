// SPDX-License-Identifier: LGPL-2.1-or-later
//! HID report descriptors parse without panicking.
#![no_main]

use inputcaps_parse::hid;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(d) = hid::parse(data) {
        let _ = d.vendor_defined();
        for a in &d.applications {
            let _ = hid::application_name(a);
        }
        for r in &d.reports {
            let _ = d.report_bytes(r.kind, r.id);
        }
    }
});

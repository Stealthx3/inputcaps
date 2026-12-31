// SPDX-License-Identifier: LGPL-2.1-or-later
//! SDL mapping text parses, loads and looks up without panicking.
#![no_main]

use inputcaps_parse::sdl::{self, Database, Guid, Priority};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = sdl::parse_database(&text);
    let mut db = Database::new();
    let _ = db.add_text(&text, Priority::Default, 0);
    let _ = db.add_text(&text, Priority::User, 1);
    if let Some(head) = data.get(..16) {
        let mut b = [0u8; 16];
        b.copy_from_slice(head);
        let g = Guid(b);
        let _ = db.lookup(g);
        let _ = db.lookup(g.with_crc(0).with_version(0));
        let _ = g.to_string().parse::<Guid>();
    }
});

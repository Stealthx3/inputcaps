// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) fuzz/fuzz_targets/rule_pack.rs; rule packs only (the quirk pack comes in phase 3).
//! Rule packs: arbitrary pack text loads without panicking, and every loaded rule
//! evaluates on arbitrary facts. Input: pack text, a NUL byte, facts JSON.
#![no_main]

use inputcaps_rules::RuleSet;
use inputcaps_rules::engine::fired;
use inputcaps_rules::facts::Facts;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let (pack, facts) = match data.iter().position(|b| *b == 0) {
        Some(i) => (&data[..i], &data[i + 1..]),
        None => (data, &b"{}"[..]),
    };
    let pack = String::from_utf8_lossy(pack);
    let set = RuleSet::load([("fuzz".to_string(), pack.as_ref())]);
    if let Ok(j) = serde_json::from_slice::<serde_json::Value>(facts) {
        let f = Facts::from_json(&j);
        let _ = fired(&set, &f);
        let _ = fired(&RuleSet::bundled(), &f);
    }
});

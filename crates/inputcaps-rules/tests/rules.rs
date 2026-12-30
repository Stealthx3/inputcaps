// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-rules/tests/rules.rs;
// rule count and override examples adapted to InputCaps' pack.
//! Each bundled rule fires only when it should. Every rule has at least one case
//! where it fires and one near miss where it must stay silent (`packs/rules-core.cases.json`).

use inputcaps_rules::RuleSet;
use inputcaps_rules::engine::{Case, fired};
use inputcaps_rules::facts::Facts;

fn cases() -> Vec<Case> {
    let j: serde_json::Value =
        serde_json::from_str(include_str!("../packs/rules-core.cases.json")).unwrap();
    serde_json::from_value(j["cases"].clone()).unwrap()
}

#[test]
fn bundled_pack_loads_cleanly() {
    let r = RuleSet::bundled();
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    assert_eq!(r.rules.len(), 12);
    for (rule, _) in &r.rules {
        assert!(
            rule.hint.contains_key("generic"),
            "{}: generic hint",
            rule.code
        );
        assert!(!rule.evidence.is_empty(), "{}: evidence", rule.code);
        assert!(!rule.description.is_empty(), "{}: description", rule.code);
    }
}

#[test]
fn every_rule_has_a_firing_case_and_a_near_miss() {
    let r = RuleSet::bundled();
    let cs = cases();
    for (rule, _) in &r.rules {
        assert!(
            cs.iter().any(|c| c.fires.contains(&rule.code)),
            "{}: no firing case",
            rule.code
        );
        assert!(
            cs.iter().any(|c| c.silent.contains(&rule.code)),
            "{}: no near miss",
            rule.code
        );
    }
}

#[test]
fn cases_hold() {
    let r = RuleSet::bundled();
    let mut bad = vec![];
    for c in cases() {
        let got = fired(&r, &Facts::from_json(&c.facts));
        for f in &c.fires {
            if !got.contains(f) {
                bad.push(format!("{}: {f} did not fire", c.name));
            }
        }
        for s in &c.silent {
            if got.contains(s) {
                bad.push(format!("{}: {s} fired", c.name));
            }
        }
        // Nothing else fires on a case built for one rule.
        for g in &got {
            if !c.fires.contains(g) {
                bad.push(format!("{}: unexpected {g}", c.name));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn empty_facts_fire_nothing() {
    assert!(fired(&RuleSet::bundled(), &Facts::default()).is_empty());
}

#[test]
fn override_disables_and_replaces() {
    let local = r#"{"format":1,"rules":[
        {"code":"SANDBOX_PERMISSION_MISSING","severity":"info","layer":"environment","when":null},
        {"code":"LOCAL","severity":"warning","layer":"seat","when":{"known":"g.sandbox.kind"},
         "evidence":["g.sandbox.kind"],"hint":{"generic":"x"},"description":"local"}]}"#;
    let r = RuleSet::load([
        ("bundled".to_string(), inputcaps_rules::engine::BUNDLED),
        ("/etc/inputcaps/rules.d/local.json".to_string(), local),
    ]);
    assert!(r.rule("SANDBOX_PERMISSION_MISSING").is_none());
    assert_eq!(r.rule("LOCAL").unwrap().description, "local");
    let bad = RuleSet::load([(
        "x".to_string(),
        r#"{"format":1,"rules":[{"code":"Y","severity":"info","layer":"device","when":{"nope":1}}]}"#,
    )]);
    assert_eq!(bad.issues.len(), 1);
}

/// Hint placeholders a rule's `when` doesn't test, so the fact may be absent when it fires; each
/// renders as "unknown" then. Any other placeholder must be tested by the rule.
const OPTIONAL_PLACEHOLDERS: &[(&str, &str)] = &[
    ("SANDBOX_PERMISSION_MISSING", "g.sandbox.required_fixes"),
    ("FALLBACK_DRIVER", "d.driver"),
    ("GRABBED_DEVICE", "d.shadows"),
    ("IR_PROTOCOL_OFF", "d.ir.rc"),
    ("STICK_DRIFT", "d.drift.offset_percent"),
];

fn strings(j: &serde_json::Value, out: &mut Vec<String>) {
    match j {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        serde_json::Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

#[test]
fn hint_placeholders_are_tested_or_optional() {
    let r = RuleSet::bundled();
    for (rule, _) in &r.rules {
        let mut tested = vec![];
        strings(&rule.when, &mut tested);
        for text in rule.hint.values() {
            for part in text.split('{').skip(1) {
                let Some((name, _)) = part.split_once('}') else {
                    continue;
                };
                assert!(
                    tested.iter().any(|t| t == name)
                        || OPTIONAL_PLACEHOLDERS.contains(&(rule.code.as_str(), name)),
                    "{}: hint placeholder {{{name}}} is neither tested by `when` nor optional",
                    rule.code
                );
            }
        }
    }
}

#[test]
fn absent_fact_renders_unknown() {
    let t = inputcaps_rules::engine::render("driver {d.driver}, rc {d.ir.rc}", &Facts::default());
    assert_eq!(t, "driver unknown, rc unknown");
}

// SPDX-License-Identifier: MIT OR Apache-2.0
//! InputCaps declarative data and analysis.
//!
//! - [`facts`] and [`engine`]: declarative rule packs over facts derived from a snapshot; each rule
//!   that fires becomes an [`inputcaps_model::Finding`] with evidence and a distro-aware hint.
//!
//! Packs are bundled with each release and can be overridden from a system directory or the app's
//! bundle; nothing is fetched from the network. This crate does no I/O: callers pass pack text in.
//! The quirk pack (phase 3) and the device facts and diagnostics (phase 5) build on this.

pub mod engine;
pub mod facts;
pub mod quirks;

pub use engine::{RULE_PACK_FORMAT, RuleSet};

use inputcaps_model::{FieldGroup, Sandbox, Snapshot};
use serde_json::json;

use crate::engine::RuleScope;
use crate::facts::Facts;

/// System-wide facts (`g.*`).
pub fn global_facts(s: &Snapshot) -> Facts {
    let mut f = Facts::default();
    if let Some(env) = &s.environment {
        f.set_value("g.sandbox.kind", &env.sandbox, |sb| match sb {
            Sandbox::None => json!("none"),
            Sandbox::Flatpak { .. } => json!("flatpak"),
            Sandbox::Snap { .. } => json!("snap"),
        });
        f.set_value("g.sandbox.missing", &env.sandbox, |sb| match sb {
            Sandbox::None => json!([]),
            Sandbox::Flatpak { missing, .. } | Sandbox::Snap { missing, .. } => {
                json!(missing.iter().map(|m| &m.permission).collect::<Vec<_>>())
            }
        });
    }
    f
}

/// Computes findings for what the snapshot's scope asks for.
pub fn analyze(s: &mut Snapshot, rules: &RuleSet) {
    if !s.scope.fields.includes(&FieldGroup::Findings) {
        return;
    }
    let g = global_facts(s);
    let family = s
        .environment
        .as_ref()
        .and_then(|e| e.os.known())
        .map(|o| o.family);
    let at = s.taken_at_ms;
    let mut findings = vec![];
    for (rule, _) in &rules.rules {
        if rule.scope == RuleScope::System {
            if let Some(f) = engine::apply(rule, &g, family, at) {
                findings.push(f);
            }
            continue;
        }
        for d in &s.devices {
            // Device facts (`d.*`) arrive with the diagnostics in phase 5.
            if let Some(mut x) = engine::apply(rule, &g, family, at) {
                x.device = Some(d.id.clone());
                findings.push(x);
                if rule.once {
                    break;
                }
            }
        }
    }
    findings.sort_by(|a, b| {
        (std::cmp::Reverse(a.severity), &a.code.0, &a.device).cmp(&(
            std::cmp::Reverse(b.severity),
            &b.code.0,
            &b.device,
        ))
    });
    s.findings = findings;
}

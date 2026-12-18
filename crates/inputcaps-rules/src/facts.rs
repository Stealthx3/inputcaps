// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-rules/src/facts.rs;
// the generic fact set only; InputCaps' device facts are written in phase 5.
//! Facts: a snapshot flattened into named values that rules compare. Each fact keeps the
//! provenance and confidence of the model value it came from.
//!
//! Names: `g.*` system-wide, `d.*` the device being checked. A fact that can't be known is simply absent; rules never fire on an absent fact.
//! The catalogue is documented in `docs/rules.md`.

use std::collections::BTreeMap;

use serde_json::Value as J;

use inputcaps_model::{Confidence, LayerKind, Provenance, Source, Value};

/// One fact.
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    /// The value.
    pub value: J,
    /// Where it came from.
    pub provenance: Option<Provenance>,
    /// How sure it is.
    pub confidence: Confidence,
}

/// A set of facts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    map: BTreeMap<String, Fact>,
}

impl Facts {
    /// A fact by name.
    pub fn get(&self, name: &str) -> Option<&Fact> {
        self.map.get(name)
    }

    /// Sets a derived fact.
    pub fn set(&mut self, name: &str, value: J) {
        if !value.is_null() {
            self.map.insert(
                name.into(),
                Fact {
                    value,
                    provenance: None,
                    confidence: Confidence::Measured,
                },
            );
        }
    }

    /// Sets an inferred fact with the reasoning behind it.
    pub fn set_inferred(&mut self, name: &str, value: J, why: &str, at_ms: u64) {
        if !value.is_null() {
            self.map.insert(
                name.into(),
                Fact {
                    value,
                    provenance: Some(Provenance {
                        layer: LayerKind::Remapper,
                        source: Source::derived(why),
                        read_at_ms: at_ms,
                    }),
                    confidence: Confidence::Inferred,
                },
            );
        }
    }

    /// Sets a fact from a model value; an unknown value leaves the fact absent.
    pub fn set_value<T>(&mut self, name: &str, v: &Value<T>, f: impl Fn(&T) -> J) {
        if let Value::Known {
            value,
            confidence,
            provenance,
        } = v
        {
            let j = f(value);
            if !j.is_null() {
                self.map.insert(
                    name.into(),
                    Fact {
                        value: j,
                        provenance: Some(provenance.clone()),
                        confidence: *confidence,
                    },
                );
            }
        }
    }

    /// Merges another set (later wins).
    pub fn extend(&mut self, other: &Facts) {
        for (k, v) in &other.map {
            self.map.insert(k.clone(), v.clone());
        }
    }

    /// The same facts without those whose name starts with `prefix`.
    pub fn without_prefix(&self, prefix: &str) -> Facts {
        Facts {
            map: self
                .map
                .iter()
                .filter(|(k, _)| !k.starts_with(prefix))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }

    /// All names (for documentation and tests).
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.map.keys().map(String::as_str)
    }

    /// Builds facts from plain JSON (`{"d.driver": "hid-generic", …}`), for rule tests.
    pub fn from_json(j: &J) -> Self {
        let mut f = Facts::default();
        if let Some(m) = j.as_object() {
            for (k, v) in m {
                f.set(k, v.clone());
            }
        }
        f
    }
}

/// Provenance for a fact the rule engine derived itself.
pub fn derived(layer: LayerKind, at: u64, what: &str) -> Provenance {
    Provenance {
        layer,
        source: Source::derived(what.to_string()),
        read_at_ms: at,
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-rules/src/quirks.rs;
// entries match input devices by vendor and product id (and optionally bus) instead of sinks.
//! Input-device quirk data: per-id facts the kernel doesn't expose (which specific driver exists,
//! analogue switches, the device behind a 2.4 GHz dongle). Packs are JSON (`packs/quirks-core.json`
//! is bundled); later packs override entries with the same id. Entries match by vendor id plus a
//! list of product ids, optionally narrowed to one bus type.

use serde::Deserialize;

use inputcaps_model::{AppliedQuirk, QuirkEffect};

/// Version of the quirk-pack format this build reads.
pub const QUIRK_PACK_FORMAT: u32 = 1;

/// The bundled pack.
pub const BUNDLED: &str = include_str!("../packs/quirks-core.json");

#[derive(Debug, Deserialize)]
struct Pack {
    format: u32,
    #[serde(default)]
    entries: Vec<serde_json::Value>,
}

/// One quirk entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    /// Stable id.
    pub id: String,
    /// What the entry corrects or adds.
    pub description: String,
    /// Where the facts come from.
    #[serde(default)]
    pub reference: Option<String>,
    /// Match criteria.
    #[serde(rename = "match")]
    pub matcher: Match,
    /// Effects.
    pub effects: Vec<QuirkEffect>,
}

/// Match criteria: the vendor and one of the products must match, and the bus when given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Match {
    /// Vendor id, hex (`054c`).
    pub vendor: String,
    /// Product ids, hex.
    pub products: Vec<String>,
    /// Bus types as the kernel numbers them (3 USB, 5 Bluetooth); any bus when empty.
    #[serde(default)]
    pub buses: Vec<u16>,
}

/// What is known about a device, for matching.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeviceKey {
    /// Bus type.
    pub bus: Option<u16>,
    /// Vendor id.
    pub vendor: u16,
    /// Product id.
    pub product: u16,
}

fn hex_eq(s: &str, v: u16) -> bool {
    u16::from_str_radix(s.trim().trim_start_matches("0x"), 16) == Ok(v)
}

impl Match {
    fn matches(&self, k: &DeviceKey) -> bool {
        hex_eq(&self.vendor, k.vendor)
            && self.products.iter().any(|p| hex_eq(p, k.product))
            && (self.buses.is_empty() || k.bus.is_some_and(|b| self.buses.contains(&b)))
    }
}

/// A problem with one pack or entry; the rest still loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadIssue {
    /// The pack's origin.
    pub origin: String,
    /// What was wrong.
    pub detail: String,
}

/// Loaded quirk entries, later origins overriding earlier ones by id.
#[derive(Debug, Clone, Default)]
pub struct QuirkSet {
    entries: Vec<(Entry, String)>,
    /// Packs or entries that were skipped.
    pub issues: Vec<LoadIssue>,
}

impl QuirkSet {
    /// Loads packs in order (bundled first, then overrides). Each is `(origin, json text)`.
    pub fn load<'a>(packs: impl IntoIterator<Item = (String, &'a str)>) -> Self {
        let mut set = QuirkSet::default();
        for (origin, text) in packs {
            let pack: Pack = match serde_json::from_str(text) {
                Ok(p) => p,
                Err(e) => {
                    set.issues.push(LoadIssue {
                        origin,
                        detail: format!("not a quirk pack: {e}"),
                    });
                    continue;
                }
            };
            if pack.format != QUIRK_PACK_FORMAT {
                set.issues.push(LoadIssue {
                    origin,
                    detail: format!(
                        "format {} (this build reads {QUIRK_PACK_FORMAT})",
                        pack.format
                    ),
                });
                continue;
            }
            for raw in pack.entries {
                match serde_json::from_value::<Entry>(raw) {
                    Ok(e) => {
                        set.entries.retain(|(x, _)| x.id != e.id);
                        set.entries.push((e, origin.clone()));
                    }
                    Err(err) => set.issues.push(LoadIssue {
                        origin: origin.clone(),
                        detail: format!("entry skipped: {err}"),
                    }),
                }
            }
        }
        set
    }

    /// The bundled pack alone.
    pub fn bundled() -> Self {
        Self::load([("bundled".to_string(), BUNDLED)])
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries matching a device, as applied quirks.
    pub fn matching(&self, key: &DeviceKey) -> Vec<AppliedQuirk> {
        self.entries
            .iter()
            .filter(|(e, _)| e.matcher.matches(key))
            .map(|(e, origin)| AppliedQuirk {
                id: e.id.clone(),
                description: e.description.clone(),
                origin: origin.clone(),
                reference: e.reference.clone(),
                effects: e.effects.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(bus: u16, vendor: u16, product: u16) -> DeviceKey {
        DeviceKey {
            bus: Some(bus),
            vendor,
            product,
        }
    }

    #[test]
    fn bundled_pack_loads_and_matches() {
        let q = QuirkSet::bundled();
        assert!(q.issues.is_empty(), "{:?}", q.issues);
        let m = q.matching(&key(3, 0x054c, 0x0ce6));
        assert_eq!(m.len(), 1);
        assert!(m[0].effects.contains(&QuirkEffect::SpecificDriver {
            driver: "playstation".into(),
            module: Some("hid_playstation".into()),
        }));
        assert_eq!(
            q.matching(&key(3, 0x057e, 0x2009))[0].id,
            "nintendo-switch-pro"
        );
        // The vendor alone is not enough.
        assert!(q.matching(&key(3, 0x054c, 0x0001)).is_empty());
    }

    #[test]
    fn overrides_and_bad_packs() {
        let over = r#"{"format":1,"entries":[{"id":"sony-dualsense","description":"local",
            "match":{"vendor":"054c","products":["0ce6"],"buses":[5]},"effects":[]},
            {"id":"broken"}]}"#;
        let q = QuirkSet::load([
            ("bundled".to_string(), BUNDLED),
            ("/etc/inputcaps/quirks.d/x.json".to_string(), over),
            ("bad".to_string(), "not json"),
            ("future".to_string(), r#"{"format":9,"entries":[]}"#),
        ]);
        assert_eq!(q.issues.len(), 3);
        // Overridden to Bluetooth only.
        assert!(q.matching(&key(3, 0x054c, 0x0ce6)).is_empty());
        let m = q.matching(&key(5, 0x054c, 0x0ce6));
        assert_eq!(
            (m[0].description.as_str(), m[0].origin.as_str()),
            ("local", "/etc/inputcaps/quirks.d/x.json")
        );
    }
}

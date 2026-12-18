// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-model/src/schema.rs;
// renamed for InputCaps.
//! JSON schema generation. The committed schema (`schema/inputcaps-snapshot-v1.schema.json`) is
//! checked against this in tests; run with `UPDATE_EXPECT=1` to regenerate after a model change.

use crate::snapshot::Snapshot;

/// Stable `$id` of schema major version 1.
pub const SCHEMA_ID_V1: &str =
    "https://stealthx3.github.io/inputcaps/schema/inputcaps-snapshot-v1.schema.json";

/// The JSON schema for [`Snapshot`], as pretty-printed JSON with a trailing newline.
pub fn snapshot_schema() -> String {
    let mut schema = schemars::schema_for!(Snapshot);
    schema.insert("$id".into(), SCHEMA_ID_V1.into());
    schema.insert(
        "x-inputcaps-schema-version".into(),
        crate::SCHEMA_VERSION.into(),
    );
    let mut out = serde_json::to_string_pretty(&schema).expect("schema serializes");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn committed_schema_is_current() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../schema/inputcaps-snapshot-v1.schema.json"
        );
        expect_test::expect_file![path].assert_eq(&super::snapshot_schema());
    }
}

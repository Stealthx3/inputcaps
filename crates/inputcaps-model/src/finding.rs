// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-model/src/finding.rs;
// findings attach to a device and a layer instead of an endpoint and a hop.
//! Diagnostic findings.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::device::DeviceId;
use crate::path::AppApi;
use crate::scope::LayerKind;
use crate::value::{Confidence, Provenance};

/// Stable finding code, e.g. `DUPLICATE_INPUT`. Codes come from rule packs, so this is a
/// string rather than a closed enum; codes are never reused for a different meaning.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct FindingCode(pub String);

/// Severity of a finding.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Informational.
    Info,
    /// Features are lost, duplicated or relabelled.
    Warning,
    /// Input doesn't reach the app as it expects.
    Error,
}

/// A diagnostic finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    /// Stable code.
    pub code: FindingCode,
    /// Severity.
    pub severity: Severity,
    /// The device it concerns, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceId>,
    /// Other devices involved (e.g. the virtual pad that duplicates `device`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<DeviceId>,
    /// The app API it concerns, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_api: Option<AppApi>,
    /// The layer at fault.
    pub layer: LayerKind,
    /// Evidence values.
    pub evidence: Vec<Evidence>,
    /// How sure the finding is.
    pub confidence: Confidence,
    /// Remediation hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<Hint>,
}

/// One evidence value behind a finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Evidence {
    /// What the value is, e.g. `device.driver`.
    pub label: String,
    /// The value as JSON.
    pub value: serde_json::Value,
    /// Where it came from.
    pub provenance: Provenance,
}

/// A remediation hint, keyed by distro family.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hint {
    /// What to do.
    pub text: String,
    /// The distro family the hint was written for; `None` for the generic fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro_family: Option<crate::snapshot::DistroFamily>,
}

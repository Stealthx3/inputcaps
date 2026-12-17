// SPDX-License-Identifier: MIT OR Apache-2.0
//! InputCaps data model.
//!
//! OS-neutral types for everything InputCaps reports: the probe [`ProbeScope`], devices and their
//! nodes, shadows (virtual devices that mirror physical ones), input paths per app API with hops,
//! findings, provenance and confidence, and explicit unknowns. The JSON schema (`schema/`) is
//! generated from these types; see [`schema::snapshot_schema`].
//!
//! Nothing here assumes Linux: Linux-specific identifiers appear only as data inside
//! [`device::CorrelationId`] variants and [`value::Source`] locators.

pub mod depth;
pub mod device;
pub mod finding;
pub mod path;
pub mod redact;
pub mod remotes;
pub mod schema;
pub mod scope;
pub mod snapshot;
pub mod value;

pub use depth::*;
pub use device::*;
pub use finding::*;
pub use path::*;
pub use redact::{RedactionMode, RedactionPolicy, Sensitive, SensitiveKind, SensitiveValue};
pub use remotes::*;
pub use scope::*;
pub use snapshot::*;
pub use value::*;

/// Version of the JSON schema this crate produces. Draft until InputCaps 1.0; from 1.0, changes
/// within major version 1 are additive only (new optional fields, new enum variants).
pub const SCHEMA_VERSION: &str = "1.0.0";

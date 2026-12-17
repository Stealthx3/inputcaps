// SPDX-License-Identifier: MIT OR Apache-2.0
//! InputCaps system access.
//!
//! - [`root::SystemRoot`]: every reader works on the live system or a captured fixture tree.
//! - [`manifest`]: the capture manifest shared with the capture tool.
//! - [`runtime::Runtime`]: the probe thread with per-backend deadlines and snapshot generations.
//! - [`probe::probe`]: one scoped probe without deadlines (fixtures, tests, tools).
//!
//! Phase 2 adds enumeration (sysfs, the udev database, the evdev layer) and the hotplug watch.

mod environment;
pub mod manifest;
pub mod probe;
pub mod root;
pub mod runtime;
mod sandbox;

pub use probe::{probe, probe_with};
pub use root::SystemRoot;
pub use runtime::{Backend, ProbeOptions, Runtime};

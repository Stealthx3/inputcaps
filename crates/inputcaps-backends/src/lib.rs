// SPDX-License-Identifier: LGPL-2.1-or-later
//! InputCaps system access.
//!
//! - [`root::SystemRoot`]: every reader works on the live system or a captured fixture tree.
//! - [`manifest`]: the capture manifest shared with the capture tool.
//! - [`runtime::Runtime`]: the probe thread with per-backend deadlines and snapshot generations.
//! - [`probe::probe`]: one scoped probe without deadlines (fixtures, tests, tools).
//!
//! - [`enumerate`]: input devices from sysfs and the udev database, grouped into physical devices.
//! - [`evdev`]: the thin evdev layer (read-only ioctls on event nodes) and its capture dump.
//! - [`windows`]: what each Windows input API reports (facts; not in snapshots yet).
//! - [`watch`]: hotplug: re-probes when input devices appear or disappear.

mod assemble;
pub mod cec;
mod depth;
mod drift;
pub mod enumerate;
mod environment;
pub mod evdev;
pub mod manifest;
pub mod probe;
mod remappers;
mod remotes;
pub mod root;
pub mod runtime;
mod sandbox;
pub mod watch;
pub mod windows;

pub use probe::{probe, probe_with};
pub use root::SystemRoot;
pub use runtime::{Backend, GameInputUse, ProbeOptions, Runtime};

// Adapted from DisplayCaps main (commit d056d4a) crates/displaycaps-backends/src/lib.rs, with `serial`.
/// Whether a captured value is masked already: a capture's number.
pub(crate) fn is_masked(s: &str) -> bool {
    ["redacted-serial-", "container"].iter().any(|p| {
        s.strip_prefix(p)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// A serial, or another id of one unit. What a capture masked is passed on as it is: hashed, one capture's
/// `container1` would match everyone's.
pub(crate) fn serial(s: &str) -> inputcaps_model::Sensitive {
    use inputcaps_model::{Sensitive, SensitiveKind, SensitiveValue};
    let mut id = Sensitive::new(SensitiveKind::Serial, s);
    if is_masked(s) {
        id.value = SensitiveValue::Redacted(s.to_string());
    }
    id
}

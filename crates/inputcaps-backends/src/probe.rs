// SPDX-License-Identifier: MIT OR Apache-2.0
//! One scoped probe: read what the scope asks for and assemble a [`Snapshot`].
//!
//! Phase 1 reads the environment layer. The device layers are reported as not yet implemented
//! until enumeration (phase 2) and device depth (phase 3) read them; nothing outside the scope is
//! read.

use inputcaps_model::{
    Availability, EnvironmentInfo, LayerKind, ProbeScope, RedactionPolicy, SCHEMA_VERSION,
    Snapshot, SnapshotSource, SystemLayer, UnknownReason,
};

use crate::root::SystemRoot;
use crate::runtime::{self, Backend, ProbeOptions, Task};

/// What the backends read for one probe.
#[derive(Default)]
struct Read {
    environment: Option<Result<EnvironmentInfo, UnknownReason>>,
}

/// The environment layer as one task (one step: a handful of small files).
struct EnvironmentTask<'a> {
    root: &'a SystemRoot,
    now: u64,
    out: Option<EnvironmentInfo>,
}

impl Task<Read> for EnvironmentTask<'_> {
    fn backend(&self) -> Backend {
        Backend::Environment
    }

    fn step(&mut self) -> bool {
        self.out = Some(crate::environment::environment(self.root, self.now));
        true
    }

    fn finish(self: Box<Self>, out: &mut Read, timed_out: bool) {
        out.environment = Some(match self.out {
            Some(e) if !timed_out => Ok(e),
            _ => Err(UnknownReason::Timeout),
        });
    }
}

/// Probes `scope` on `root` with no deadlines. For live use with deadlines, use
/// [`crate::Runtime`].
pub fn probe(root: &SystemRoot, scope: &ProbeScope) -> Snapshot {
    probe_with(root, scope, &ProbeOptions::unbounded())
}

/// Probes `scope` on `root` with `opts`.
pub fn probe_with(root: &SystemRoot, scope: &ProbeScope, opts: &ProbeOptions) -> Snapshot {
    probe_inner(root, scope, opts, None)
}

/// The probe itself; `previous` is the latest snapshot of the same context, when there is one.
pub(crate) fn probe_inner(
    root: &SystemRoot,
    scope: &ProbeScope,
    opts: &ProbeOptions,
    _previous: Option<&Snapshot>,
) -> Snapshot {
    let now = root.now_ms();
    let source = match root {
        SystemRoot::Live => SnapshotSource::Live,
        SystemRoot::Fixture(f) => SnapshotSource::Fixture {
            name: f.name().to_string(),
        },
    };
    let mut tasks: Vec<Box<dyn Task<Read> + '_>> = vec![];
    if scope.layers.includes(&LayerKind::Environment) {
        tasks.push(Box::new(EnvironmentTask {
            root,
            now,
            out: None,
        }));
    }
    let mut read = Read::default();
    runtime::run(tasks, opts, &mut read);
    let env_availability = match &read.environment {
        Some(Err(reason)) => Availability::Unknown {
            reason: *reason,
            detail: None,
        },
        _ => Availability::Read,
    };
    let environment = read.environment.and_then(Result::ok);
    let layers = LayerKind::ALL
        .iter()
        .filter(|l| scope.layers.includes(l))
        .map(|&layer| SystemLayer {
            layer,
            availability: match layer {
                LayerKind::Environment => env_availability.clone(),
                _ => Availability::Unknown {
                    reason: UnknownReason::NotImplemented,
                    detail: Some("read from phase 2 (enumeration) on".into()),
                },
            },
        })
        .collect();
    let mut snap = Snapshot {
        schema_version: SCHEMA_VERSION.to_string(),
        generation: 0,
        taken_at_ms: now,
        source,
        scope: scope.clone(),
        redaction: RedactionPolicy::keep_all(),
        layers,
        environment,
        remappers: vec![],
        devices: vec![],
        findings: vec![],
    };
    snap.redact(&opts.redaction.clone().unwrap_or_default());
    snap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_reads_nothing() {
        let s = probe(&SystemRoot::Live, &ProbeScope::nothing());
        assert!(s.layers.is_empty());
        assert!(s.environment.is_none());
        assert!(s.devices.is_empty());
    }

    #[test]
    fn environment_only() {
        let scope = ProbeScope::nothing().with_layer(LayerKind::Environment);
        let s = probe(&SystemRoot::Live, &scope);
        assert_eq!(s.layers.len(), 1);
        assert!(s.environment.is_some());
        assert_eq!(s.redaction, RedactionPolicy::default());
    }
}

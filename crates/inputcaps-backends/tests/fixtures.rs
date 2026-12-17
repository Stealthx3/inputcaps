// SPDX-License-Identifier: MIT OR Apache-2.0
//! The committed lab fixtures replay: the environment layer reads from them, and nothing outside
//! the scope is reported.

use inputcaps_backends::{SystemRoot, probe};
use inputcaps_model::{
    Availability, DistroFamily, LayerKind, ProbeScope, Sandbox, SnapshotSource, UnknownReason,
};

fn fixture(name: &str) -> SystemRoot {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    SystemRoot::fixture(dir.join(name)).expect("fixture opens")
}

#[test]
fn lab_fixtures_replay_the_environment() {
    for name in ["lab-base", "lab-sim"] {
        let s = probe(&fixture(name), &ProbeScope::everything());
        assert_eq!(s.source, SnapshotSource::Fixture { name: name.into() });
        let env = s.environment.as_ref().expect("environment in scope");
        let os = env.os.known().expect("os-release captured");
        assert_eq!(
            (os.id.as_str(), os.family),
            ("debian", DistroFamily::Debian)
        );
        assert!(env.kernel.known().is_some());
        assert_eq!(env.sandbox.known(), Some(&Sandbox::None));
        // A fixture has no process environment, so no session.
        assert!(env.session.is_none());
        assert_eq!(s.layers.len(), LayerKind::ALL.len());
        for l in &s.layers {
            let expect_read = l.layer == LayerKind::Environment;
            match &l.availability {
                Availability::Read => assert!(expect_read, "{:?}", l.layer),
                Availability::Unknown { reason, .. } => {
                    assert!(!expect_read && *reason == UnknownReason::NotImplemented)
                }
                Availability::Partial => panic!("{:?} partial", l.layer),
            }
        }
    }
}

#[test]
fn scope_without_environment_reads_nothing() {
    let s = probe(
        &fixture("lab-sim"),
        &ProbeScope::nothing().with_layer(LayerKind::Nodes),
    );
    assert!(s.environment.is_none());
    assert_eq!(s.layers.len(), 1);
    assert!(s.devices.is_empty());
}

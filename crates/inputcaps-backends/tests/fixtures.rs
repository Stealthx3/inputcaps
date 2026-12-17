// SPDX-License-Identifier: MIT OR Apache-2.0
//! The committed lab fixtures replay: environment, enumeration, grouping, classes, nodes and what
//! the event nodes said; nothing outside the scope is reported.

use inputcaps_backends::{SystemRoot, probe};
use inputcaps_model::{
    Availability, Device, DeviceClass, DistroFamily, FieldGroup, LayerKind, NodeKind, NodeRole,
    Origin, ProbeScope, Sandbox, SnapshotSource, Transport, UnknownReason, VirtualVia,
};

fn fixture(name: &str) -> SystemRoot {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    SystemRoot::fixture(dir.join(name)).expect("fixture opens")
}

/// One line per device: id, class, transport, origin, driver, nodes with roles and axis counts.
fn summary(devices: &[Device]) -> String {
    let mut out = String::new();
    for d in devices {
        let origin = match &d.origin {
            Origin::Physical => "physical".to_string(),
            Origin::Virtual { via, creator } => format!(
                "{}{}",
                match via {
                    VirtualVia::Uinput => "uinput",
                    VirtualVia::Uhid => "uhid",
                },
                if creator.is_some() { " (steam)" } else { "" }
            ),
        };
        let nodes: Vec<String> = d
            .nodes
            .iter()
            .map(|n| {
                let axes = n
                    .capabilities
                    .as_ref()
                    .and_then(|c| c.known())
                    .map_or(0, |c| c.abs_info.len());
                format!(
                    "{}:{:?}:{}",
                    n.path.trim_start_matches("/dev/input/"),
                    n.role,
                    axes
                )
                .to_lowercase()
            })
            .collect();
        out.push_str(&format!(
            "{} {:?} {:?} {} {} [{}]\n",
            d.id.0,
            d.class.known().unwrap(),
            d.transport.known().unwrap(),
            origin,
            d.driver
                .as_ref()
                .and_then(|v| v.known())
                .map_or("-", |x| x.name.as_str()),
            nodes.join(" ")
        ));
    }
    out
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
        assert!(env.session.is_none());
        for l in &s.layers {
            match (l.layer, &l.availability) {
                (
                    LayerKind::Mapping | LayerKind::Remapper,
                    Availability::Unknown { reason, .. },
                ) => {
                    assert_eq!(*reason, UnknownReason::NotImplemented)
                }
                (_, a) => assert_eq!(*a, Availability::Read, "{:?}", l.layer),
            }
        }
    }
}

#[test]
fn lab_sim_devices() {
    let s = probe(&fixture("lab-sim"), &ProbeScope::everything());
    expect_test::expect_file!["golden/lab-sim.txt"].assert_eq(&summary(&s.devices));
    let ds = s
        .devices
        .iter()
        .find(|d| d.id.0.ends_with("054c:0ce6"))
        .expect("the DualSense");
    assert_eq!(ds.class.known(), Some(&DeviceClass::Gamepad));
    assert_eq!(ds.transport.known(), Some(&Transport::Virtual));
    let roles: Vec<_> = ds
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Evdev)
        .map(|n| n.role)
        .collect();
    assert_eq!(
        roles,
        [NodeRole::Primary, NodeRole::Motion, NodeRole::Touchpad]
    );
    let pad = ds.nodes[0].capabilities.as_ref().unwrap().known().unwrap();
    assert_eq!(
        pad.ff_effects.first().map(String::as_str),
        Some("FF_RUMBLE")
    );
    assert_eq!(pad.abs_info.len(), 8);
    // The uniq string is an address: redacted by default.
    assert!(
        ds.identity
            .uniq
            .as_ref()
            .is_some_and(|u| matches!(&u.value, inputcaps_model::SensitiveValue::Redacted(_)))
    );
    let steam = s
        .devices
        .iter()
        .find(|d| d.id.0.ends_with("28de:11ff"))
        .expect("Steam's virtual pad");
    assert!(matches!(
        &steam.origin,
        Origin::Virtual {
            creator: Some(_),
            ..
        }
    ));
}

#[test]
fn lab_base_has_no_pads() {
    let s = probe(&fixture("lab-base"), &ProbeScope::everything());
    assert!(!s.devices.is_empty());
    assert!(
        s.devices
            .iter()
            .all(|d| d.class.known() != Some(&DeviceClass::Gamepad))
    );
}

#[test]
fn scope_limits_what_is_read() {
    let root = fixture("lab-sim");
    let s = probe(&root, &ProbeScope::nothing().with_layer(LayerKind::Nodes));
    assert!(s.environment.is_none());
    assert!(s.devices.is_empty(), "no class in scope");
    let s = probe(
        &root,
        &ProbeScope::nothing()
            .with_class(DeviceClass::Gamepad)
            .with_layer(LayerKind::Device),
    );
    assert_eq!(s.devices.len(), 3);
    assert!(
        s.devices
            .iter()
            .all(|d| d.nodes.is_empty() && d.driver.is_none())
    );
    let s = probe(
        &root,
        &ProbeScope::nothing()
            .with_class(DeviceClass::Gamepad)
            .with_layer(LayerKind::Nodes)
            .with_field(FieldGroup::Nodes),
    );
    assert!(
        s.devices
            .iter()
            .all(|d| !d.nodes.is_empty() && d.nodes.iter().all(|n| n.capabilities.is_none()))
    );
}

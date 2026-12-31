// SPDX-License-Identifier: LGPL-2.1-or-later
//! The committed lab fixtures replay: environment, enumeration, grouping, classes, nodes and what
//! the event nodes said; nothing outside the scope is reported.

// Their paths contain `:`, which Windows can't check out.
#![cfg(not(windows))]

use inputcaps_backends::{SystemRoot, probe, probe_with};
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
                    VirtualVia::Software => "software",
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
        out.push_str(&format!("  depth: {}\n", depth(d)));
    }
    out
}

/// One line of phase 3 depth per device: HID applications, fallback, LEDs, battery, mapping,
/// link, keyboard and quirks.
fn depth(d: &Device) -> String {
    let mut parts = vec![];
    if let Some(h) = d.hid.as_ref().and_then(|v| v.known()) {
        parts.push(format!("hid={}", h.applications.join("+")));
    }
    if let Some(f) = d
        .driver
        .as_ref()
        .and_then(|v| v.known())
        .and_then(|x| x.fallback)
    {
        parts.push(format!("fallback={f}"));
    }
    if let Some(l) = d.leds.as_ref().and_then(|v| v.known()) {
        let names: Vec<&str> = l.iter().map(|l| l.name.as_str()).collect();
        parts.push(format!("leds={}", names.join(",")));
    }
    if let Some(b) = d.battery.as_ref().and_then(|v| v.known()) {
        parts.push(format!(
            "battery={}/{}",
            b.capacity_percent
                .map(|p| format!("{p}%"))
                .or(b.capacity_level.clone())
                .unwrap_or_default(),
            b.status.as_deref().unwrap_or("-")
        ));
    }
    if let Some(m) = d.mapping.as_ref().and_then(|v| v.known()) {
        parts.push(format!(
            "mapping={:?}{}",
            m.state,
            m.name
                .as_ref()
                .map(|n| format!("({n}, {:?}, {:?})", m.source.unwrap(), m.matched.unwrap()))
                .unwrap_or_default()
        ));
    }
    if let Some(l) = d.link.as_ref().and_then(|v| v.known()) {
        parts.push(format!("poll={:?}us", l.polling_interval_us));
    }
    if let Some(k) = &d.keyboard {
        parts.push(format!(
            "layout={} analogue={}",
            k.layout.known().map_or("unknown", |s| s.as_str()),
            k.analogue_switches
                .known()
                .map_or("unknown".into(), |b| b.to_string())
        ));
    }
    if let Some(r) = d.ir.as_ref().and_then(|v| v.known()) {
        parts.push(format!(
            "ir={}:{}:{}",
            r.rc,
            r.driver.as_deref().unwrap_or("-"),
            r.protocols_enabled.join("+")
        ));
    }
    if !d.quirks.is_empty() {
        let ids: Vec<&str> = d.quirks.iter().map(|q| q.id.as_str()).collect();
        parts.push(format!("quirks={}", ids.join(",")));
    }
    if let Some(g) = &d.identity.sdl_guid {
        parts.push(format!("guid={g}"));
    }
    parts.join(" ")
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
                (LayerKind::Mapping, Availability::Unknown { reason, .. }) => {
                    assert_eq!(*reason, UnknownReason::NotImplemented)
                }
                // A capture holds no process list, so which remappers run is unknown.
                (LayerKind::Remapper, Availability::Unknown { reason, .. }) => {
                    assert_eq!(*reason, UnknownReason::NotExposed)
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
    assert_eq!(s.devices.len(), 5);
    assert!(s.devices.iter().all(|d| d.nodes.is_empty()
        && d.driver.is_none()
        && d.hid.is_none()
        && d.leds.is_none()
        && d.battery.is_none()
        && d.mapping.is_none()
        && d.quirks.is_empty()));
    // Depth comes per field group: the battery alone reads no LEDs, descriptor or mapping.
    let s = probe(
        &root,
        &ProbeScope::nothing()
            .with_class(DeviceClass::Gamepad)
            .with_layer(LayerKind::Device)
            .with_field(FieldGroup::Battery),
    );
    assert_eq!(s.devices.iter().filter(|d| d.battery.is_some()).count(), 2);
    assert!(
        s.devices
            .iter()
            .all(|d| d.leds.is_none() && d.hid.is_none() && d.mapping.is_none())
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

#[test]
fn lab_sim_remotes() {
    use inputcaps_backends::runtime::ProbeOptions;
    let root = fixture("lab-sim");
    let s = probe(&root, &ProbeScope::everything());
    let r = s.remotes.as_ref().expect("remotes in scope");
    let lirc = r.lirc.known().expect("lirc read");
    assert!(lirc.running);
    let mut names: Vec<&str> = lirc.remotes.iter().map(|x| x.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["devinput-32", "devinput-64"]);
    // CEC only on request, even when a capture holds it.
    assert!(r.cec.known().is_none());
    let rc0 = s
        .devices
        .iter()
        .filter_map(|d| d.ir.as_ref().and_then(|v| v.known()))
        .find(|i| i.rc == "rc0")
        .expect("rc-loopback");
    assert_eq!(rc0.protocols_enabled, ["nec", "rc-6", "lirc"]);
    assert_eq!(rc0.lirc_node.as_deref(), Some("/dev/lirc0"));
    let s = probe_with(
        &root,
        &ProbeScope::everything(),
        &ProbeOptions::unbounded().with_cec(),
    );
    let cec = s.remotes.unwrap().cec.known().cloned().expect("cec read");
    assert_eq!(cec.len(), 2);
    let tv = &cec[0];
    assert_eq!(tv.logical_addresses[0].device_type, "tv");
    assert_eq!(tv.devices[0].osd_name.as_deref(), Some("LabPlayer"));
    assert_eq!(tv.devices[0].physical_address, Some(0x1000));
    assert!(tv.rc_capable && tv.rc_device.is_some());
    // lab-base: lircd stopped.
    let s = probe(&fixture("lab-base"), &ProbeScope::everything());
    assert!(!s.remotes.unwrap().lirc.known().unwrap().running);
}

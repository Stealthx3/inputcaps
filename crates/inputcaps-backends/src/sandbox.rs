// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-backends/src/sandbox.rs;
// the Flatpak devices and Snap plugs that input needs.
//! Sandbox permissions: what a Flatpak or Snap app was granted, and which permissions it lacks,
//! with the layers each one hides and the exact fix.
//!
//! - Flatpak: read from `/.flatpak-info` (`[Context]` devices and the `[System Bus Policy]`).
//!   Input nodes need `--device=input` (Flatpak 1.15.6 and later) or `--device=all`.
//!   Flatpak before 1.15.6 has no `input` device class, so the fix there is `--device=all`
//!   (the version comes from `[Instance] flatpak-version`).
//! - Snap: a library can't run `snapctl`, so plugs are inferred from what the snap can reach,
//!   after the evdev layer ran ([`finish`]). A node whose file permissions (mode and ACL) allow
//!   reading but whose open is refused was refused by the snap's AppArmor profile: `joystick` for
//!   a pad's node, `raw-input` for any other. Without `joystick` the profile also refuses the input
//!   devices' udev data and sysfs attributes; when no device's class can be read, every refused
//!   device is counted under `joystick` (connecting it shows which devices are pads). An open pad
//!   node shows `joystick`; every node opening shows `raw-input` (joystick alone opens some
//!   non-pad nodes as well).
//! - Either way, each gap that hides nodes lists the devices it hides.

use inputcaps_model::{
    Availability, Confidence, DeviceClass, DeviceId, LayerKind, NodeKind, NodeRole, PermissionGap,
    Sandbox, Snapshot, UnknownReason, Value,
};

/// The first Flatpak with `--device=input`.
const FLATPAK_DEVICE_INPUT: (u32, u32, u32) = (1, 15, 6);

fn version(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.trim().split('.').map(|x| x.parse::<u32>().ok());
    Some((
        it.next()??,
        it.next().flatten().unwrap_or(0),
        it.next().flatten().unwrap_or(0),
    ))
}

/// Granted permission lines and missing permissions of a Flatpak app.
pub(crate) fn flatpak(info: &str) -> (Vec<String>, Vec<PermissionGap>) {
    let mut section = "";
    let mut app = "<app-id>".to_string();
    let mut flatpak_version = None;
    let mut devices: Vec<String> = vec![];
    let mut system_bus: Vec<String> = vec![];
    let mut granted = vec![];
    for line in info.lines() {
        let t = line.trim();
        if let Some(s) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = match s {
                "Application" => "app",
                "Context" => "context",
                "Instance" => "instance",
                "System Bus Policy" => "system-bus",
                _ => "",
            };
            continue;
        }
        let Some((k, v)) = t.split_once('=') else {
            continue;
        };
        let list = || -> Vec<String> {
            v.split(';')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect()
        };
        match (section, k.trim()) {
            ("app", "name") => app = v.trim().to_string(),
            ("instance", "flatpak-version") => flatpak_version = version(v),
            ("context", "devices") => {
                devices = list();
                granted.push(t.to_string());
            }
            ("system-bus", name) => {
                system_bus.push(name.to_string());
                granted.push(format!("system-talk-name={name}"));
            }
            _ => {}
        }
    }
    let has = |l: &[String], x: &str| l.iter().any(|y| y == x);
    let fix =
        |arg: &str| format!("flatpak override --user {arg} {app} (packagers: finish-args {arg})");
    let mut missing = vec![];
    if !has(&devices, "input") && !has(&devices, "all") {
        // Unknown version: assume a current Flatpak.
        let old = flatpak_version.is_some_and(|v| v < FLATPAK_DEVICE_INPUT);
        let arg = if old {
            "--device=all"
        } else {
            "--device=input"
        };
        let mut f = fix(arg);
        if !old {
            f.push_str("; Flatpak before 1.15.6 needs --device=all");
        }
        missing.push(PermissionGap {
            permission: arg.into(),
            layers: vec![LayerKind::Nodes, LayerKind::Seat],
            fix: f,
            required: true,
            hides: vec![],
        });
    }
    if !system_bus
        .iter()
        .any(|n| n == "org.shadowblip.InputPlumber")
    {
        missing.push(PermissionGap {
            permission: "--system-talk-name=org.shadowblip.InputPlumber".into(),
            layers: vec![LayerKind::Remapper],
            fix: fix("--system-talk-name=org.shadowblip.InputPlumber"),
            required: false,
            hides: vec![],
        });
    }
    (granted, missing)
}

fn is_pad(c: Option<&DeviceClass>) -> bool {
    matches!(c, Some(DeviceClass::Gamepad | DeviceClass::Joystick))
}

/// A device's primary event node access, when the evdev layer checked it.
fn primary_access(d: &inputcaps_model::Device) -> Option<&Availability> {
    d.nodes
        .iter()
        .find(|n| n.kind == NodeKind::Evdev && n.role == NodeRole::Primary)
        .map(|n| &n.access)
}

fn not_granted(a: Option<&Availability>) -> bool {
    matches!(
        a,
        Some(Availability::Unknown {
            reason: UnknownReason::NotGranted,
            ..
        })
    )
}

/// Completes the sandbox after the devices are assembled: a snap's plugs (inferred from which
/// nodes opened and which the profile refused) and, for every gap that hides nodes, the devices
/// it hides. `snap_name` names the snap in the fix (`SNAP_INSTANCE_NAME`), when known.
pub(crate) fn finish(snap: &mut Snapshot, snap_name: Option<&str>) {
    // Without `joystick` a snap can read no input device's udev data or sysfs attributes, so no
    // class is known beyond `other` from bits; then every device counts as unread.
    let classes_read = snap.devices.iter().any(|d| {
        matches!(
            &d.class,
            Value::Known { value, confidence, .. }
                if *confidence == Confidence::Measured || *value != DeviceClass::Other
        )
    });
    let devices: Vec<(DeviceId, Kind, Option<Availability>)> = snap
        .devices
        .iter()
        .map(|d| {
            let kind = if !classes_read {
                Kind::Unread
            } else if is_pad(d.class.known()) {
                Kind::Pad
            } else {
                Kind::Other
            };
            (d.id.clone(), kind, primary_access(d).cloned())
        })
        .collect();
    let Some(env) = snap.environment.as_mut() else {
        return;
    };
    let Some(sb) = env.sandbox.known_mut() else {
        return;
    };
    let refused = |kinds: &[Kind]| -> Vec<DeviceId> {
        devices
            .iter()
            .filter(|(_, k, a)| kinds.contains(k) && not_granted(a.as_ref()))
            .map(|(id, ..)| id.clone())
            .collect()
    };
    match sb {
        Sandbox::None | Sandbox::AppContainer => {}
        Sandbox::Flatpak { missing, .. } => {
            for g in missing
                .iter_mut()
                .filter(|g| g.layers.contains(&LayerKind::Nodes))
            {
                g.hides = refused(&[Kind::Pad, Kind::Other, Kind::Unread]);
            }
        }
        Sandbox::Snap { connected, missing } => {
            let name = snap_name.unwrap_or("<snap>");
            let opened = |kind: Kind| {
                devices
                    .iter()
                    .any(|(_, k, a)| *k == kind && matches!(a, Some(Availability::Read)))
            };
            // raw-input reaches every event node. joystick reaches the pads' and, as the lab
            // showed, some others too, so raw-input is inferred only when none is refused.
            if opened(Kind::Other) && refused(&[Kind::Other]).is_empty() {
                connected.push("raw-input".into());
            } else if opened(Kind::Pad) {
                connected.push("joystick".into());
            }
            let gap = |plug: &str, required: bool, hides: Vec<DeviceId>| PermissionGap {
                permission: plug.into(),
                layers: vec![LayerKind::Device, LayerKind::Nodes],
                fix: format!(
                    "snap connect {name}:{plug} (packagers: plugs: [{plug}] in snapcraft.yaml)"
                ),
                required,
                hides,
            };
            let pads = refused(&[Kind::Pad, Kind::Unread]);
            if !pads.is_empty() {
                missing.push(gap("joystick", true, pads));
            }
            let others = refused(&[Kind::Other]);
            if !others.is_empty() {
                missing.push(gap("raw-input", false, others));
            }
        }
    }
}

/// What the snap inference knows about a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A gamepad or joystick.
    Pad,
    /// Anything else.
    Other,
    /// No device's class could be read (udev data and sysfs refused).
    Unread,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_minimal_and_full() {
        let minimal = "[Application]\nname=org.example.Launcher\n\n[Context]\nshared=network;ipc;\nsockets=x11;wayland;\ndevices=dri;\n";
        let (g, m) = flatpak(minimal);
        assert!(g.iter().any(|x| x.contains("dri")));
        let perms: Vec<_> = m.iter().map(|x| x.permission.as_str()).collect();
        assert_eq!(
            perms,
            [
                "--device=input",
                "--system-talk-name=org.shadowblip.InputPlumber"
            ]
        );
        assert!(m[0].required && !m[1].required);
        assert!(m[0].fix.contains("org.example.Launcher"));
        assert!(m[0].fix.contains("before 1.15.6 needs --device=all"));
        assert!(m[0].layers.contains(&LayerKind::Nodes));
        let input = "[Application]\nname=a.b\n[Context]\ndevices=dri;input;\n[System Bus Policy]\norg.shadowblip.InputPlumber=talk\n";
        assert!(flatpak(input).1.is_empty());
        let all = "[Application]\nname=a.b\n[Context]\ndevices=all;\n";
        assert_eq!(flatpak(all).1.len(), 1);
    }

    #[test]
    fn old_flatpak_needs_device_all() {
        let old = "[Application]\nname=a.b\n[Instance]\nflatpak-version=1.14.10\n[Context]\ndevices=dri;\n";
        let m = flatpak(old).1;
        assert_eq!(m[0].permission, "--device=all");
        assert!(!m[0].fix.contains("before 1.15.6"));
        let new = "[Application]\nname=a.b\n[Instance]\nflatpak-version=1.16.1\n[Context]\ndevices=dri;\n";
        assert_eq!(flatpak(new).1[0].permission, "--device=input");
        assert_eq!(version("1.15.6"), Some((1, 15, 6)));
        assert_eq!(version("2"), Some((2, 0, 0)));
        assert_eq!(version("x"), None);
    }

    // The fixture's paths contain `:`, which Windows can't check out.
    #[cfg(not(windows))]
    #[test]
    fn snap_plugs_from_refused_nodes() {
        use inputcaps_model::ProbeScope;
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lab-sim");
        let root = crate::SystemRoot::fixture(dir).unwrap();
        let mut s = crate::probe(&root, &ProbeScope::everything());
        let refuse = |s: &mut Snapshot, pad: bool| {
            for d in s
                .devices
                .iter_mut()
                .filter(|d| is_pad(d.class.known()) == pad)
            {
                for n in d.nodes.iter_mut().filter(|n| n.role == NodeRole::Primary) {
                    n.access = Availability::Unknown {
                        reason: UnknownReason::NotGranted,
                        detail: None,
                    };
                }
            }
        };
        s.environment.as_mut().unwrap().sandbox = Value::inferred(
            Sandbox::Snap {
                connected: vec![],
                missing: vec![],
            },
            inputcaps_model::Provenance {
                layer: LayerKind::Environment,
                source: inputcaps_model::Source::derived("test"),
                read_at_ms: 0,
            },
        );
        refuse(&mut s, true);
        finish(&mut s, Some("probe-app"));
        let Some(Sandbox::Snap { connected, missing }) =
            s.environment.as_ref().unwrap().sandbox.known()
        else {
            panic!("not a snap")
        };
        assert_eq!(connected, &["raw-input"]);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].permission, "joystick");
        assert!(missing[0].required && !missing[0].hides.is_empty());
        assert!(
            missing[0]
                .fix
                .starts_with("snap connect probe-app:joystick")
        );
    }
}

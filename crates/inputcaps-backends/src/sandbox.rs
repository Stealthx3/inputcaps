// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-backends/src/sandbox.rs;
// the Flatpak devices and Snap plugs that input needs.
//! Sandbox permissions: what a Flatpak or Snap app was granted, and which permissions it lacks,
//! with the layers each one hides and the exact fix.
//!
//! - Flatpak: read from `/.flatpak-info` (`[Context]` devices and the `[System Bus Policy]`).
//!   Input nodes need `--device=input` (Flatpak 1.15.6 and later) or `--device=all`.
//! - Snap: a library can't run `snapctl`, so connected plugs (`joystick`, `raw-input`,
//!   `hardware-observe`) are inferred from what the snap can reach; that inference is phase 6's
//!   permission reporting. Until then a snap reports no plugs either way.

use inputcaps_model::{LayerKind, PermissionGap};

use crate::root::SystemRoot;

/// Granted permission lines and missing permissions of a Flatpak app.
pub(crate) fn flatpak(info: &str) -> (Vec<String>, Vec<PermissionGap>) {
    let mut section = "";
    let mut app = "<app-id>".to_string();
    let mut devices: Vec<String> = vec![];
    let mut system_bus: Vec<String> = vec![];
    let mut granted = vec![];
    for line in info.lines() {
        let t = line.trim();
        if let Some(s) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = match s {
                "Application" => "app",
                "Context" => "context",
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
        missing.push(PermissionGap {
            permission: "--device=input".into(),
            layers: vec![LayerKind::Nodes, LayerKind::Seat],
            fix: fix("--device=input"),
            required: true,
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
        });
    }
    (granted, missing)
}

/// Inferred connected plugs and missing plugs of a Snap app (phase 6; nothing yet).
pub(crate) fn snap(_root: &SystemRoot) -> (Vec<String>, Vec<PermissionGap>) {
    (vec![], vec![])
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
        assert!(m[0].layers.contains(&LayerKind::Nodes));
        let input = "[Application]\nname=a.b\n[Context]\ndevices=dri;input;\n[System Bus Policy]\norg.shadowblip.InputPlumber=talk\n";
        assert!(flatpak(input).1.is_empty());
        let all = "[Application]\nname=a.b\n[Context]\ndevices=all;\n";
        assert_eq!(flatpak(all).1.len(), 1);
    }
}

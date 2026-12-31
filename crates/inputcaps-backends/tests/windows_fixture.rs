// SPDX-License-Identifier: LGPL-2.1-or-later
//! A capture from a real Windows 11 (build 26200, a lab guest with usb-pad.sh's plain pad) replays the
//! same on every system. What it should say was compared with Windows' own tools on that machine
//! (`scripts/sim/compare_windows.ps1`).

use inputcaps_backends::{SystemRoot, probe};
use inputcaps_model::{Device, ProbeScope, Snapshot};

fn replay() -> Snapshot {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/windows-11-pad");
    let root = SystemRoot::fixture(dir).expect("fixture opens");
    probe(&root, &ProbeScope::everything())
}

/// One line per device: class, transport, ids, driver, and each input path with whether it reaches an app.
fn line(d: &Device) -> String {
    let j = serde_json::to_value(d).expect("a device serialises");
    let known = |v: &serde_json::Value| v["value"].clone();
    let id = |k: &str| {
        known(&j["identity"][k])
            .as_u64()
            .map_or("none".into(), |v| format!("{v:04x}"))
    };
    let paths: Vec<String> = j["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let r = &p["reaches_app"];
            let why = r["reason"].as_str().or(r["state"].as_str());
            format!(
                "{}={}",
                p["app_api"].as_str().unwrap_or("?"),
                why.unwrap_or("?")
            )
        })
        .collect();
    format!(
        "{} {} {}:{} {} {}",
        known(&j["class"]).as_str().unwrap_or("?"),
        known(&j["transport"]).as_str().unwrap_or("?"),
        id("vendor"),
        id("product"),
        known(&j["driver"])["name"].as_str().unwrap_or("?"),
        paths.join(" ")
    )
}

#[test]
fn a_real_windows_11_capture_replays() {
    let snap = replay();
    let mut lines: Vec<String> = snap.devices.iter().map(line).collect();
    lines.sort();
    assert_eq!(
        lines,
        [
            "gamepad usb 1209:0005 HidUsb raw_input=read gaming_input=read gameinput=not_requested",
            "keyboard platform none:none i8042prt raw_input=read",
            "mouse platform none:none i8042prt raw_input=read",
            "mouse usb 0627:0001 HidUsb raw_input=read",
        ]
    );
    assert!(snap.findings.is_empty(), "{:?}", snap.findings);
    assert!(
        snap.devices.iter().all(|d| d.shadow_of.is_none()),
        "nothing shadows anything"
    );
}

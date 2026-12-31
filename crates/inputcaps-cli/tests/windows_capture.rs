// SPDX-License-Identifier: LGPL-2.1-or-later
// Adapted from DisplayCaps main (commit 09f0721) crates/displaycaps-cli/tests/cli.rs: input devices.
//! A capture of this Windows machine names neither it nor its user, and replays its devices.
#![cfg(windows)]

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn run(args: &[&OsStr]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_inputcaps"))
        .args(args)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?} {err}");
    String::from_utf8(out.stdout).unwrap()
}

/// Every file under `dir`, as lossy text.
fn all_text(dir: &Path) -> String {
    let mut out = String::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out += &all_text(&e.path());
        } else {
            out += &String::from_utf8_lossy(&std::fs::read(e.path()).unwrap());
        }
    }
    out
}

/// What a snapshot says about its devices, without the ids, which a capture numbers anew.
fn devices(snapshot: &Value) -> Vec<String> {
    let mut v: Vec<String> = snapshot["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let apis: Vec<_> = d["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| p["app_api"].to_string())
                .collect();
            format!(
                "{} {} {} {} {}",
                d["class"]["value"],
                d["identity"]["vendor"]["value"],
                d["identity"]["product"]["value"],
                d["driver"]["value"],
                apis.join(" ")
            )
        })
        .collect();
    v.sort();
    v
}

#[test]
fn windows_capture_is_masked_and_replays() {
    let t = std::env::temp_dir().join(format!("inputcaps-capture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    let tarball = run(&["capture".as_ref(), "--out".as_ref(), t.as_ref()]);
    let fixture = t.join("fixture");
    // The import checks the masking too.
    run(&["import".as_ref(), tarball.trim().as_ref(), fixture.as_ref()]);

    let facts: Value = serde_json::from_str(&run(&["windows-facts".as_ref()])).unwrap();
    let mut originals: Vec<String> = ["COMPUTERNAME", "USERNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .collect();
    let raw = &facts["raw_input"]["facts"]["devices"];
    for d in raw.as_array().into_iter().flatten() {
        // `0000` and the like name nothing.
        let instance = d["interface"].as_str().and_then(|n| n.split('#').nth(2));
        originals.extend(instance.filter(|x| x.len() > 4).map(String::from));
    }
    let text = all_text(&fixture).to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    for o in originals {
        // A short account name can be part of an ordinary word.
        let o = o.to_lowercase();
        let found = if o.len() > 4 {
            text.contains(&o)
        } else {
            words.contains(&o.as_str())
        };
        assert!(!found, "{o} is in the capture");
    }

    let replay: Value = serde_json::from_str(&run(&["replay".as_ref(), fixture.as_ref()])).unwrap();
    let live: Value =
        serde_json::from_str(&run(&["probe".as_ref(), "--unbounded".as_ref()])).unwrap();
    assert_eq!(replay["environment"]["os"]["value"]["id"], "windows");
    assert_eq!(
        replay["environment"]["kernel"]["value"],
        live["environment"]["kernel"]["value"]
    );
    assert_eq!(devices(&replay), devices(&live));
    let _ = std::fs::remove_dir_all(&t);
}

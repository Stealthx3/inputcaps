// SPDX-License-Identifier: LGPL-2.1-or-later
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-cli/src/main.rs;
// commands cut to probe and capture until the later phases add theirs.
//! `inputcaps` command-line tool.

mod archive;
mod capture;
mod explain;
mod redact;
mod timefmt;
mod windows;

use std::path::PathBuf;
use std::process::ExitCode;

use inputcaps_backends::{ProbeOptions, Runtime, SystemRoot, probe};
use inputcaps_model::{Availability, DeviceClass, DeviceId, ProbeScope, Selection, UnknownReason};

const USAGE: &str = "\
inputcaps — InputCaps command-line tool

USAGE:
  inputcaps --version
      Print the tool version and the snapshot schema version.
  inputcaps capture [--out DIR] [--label NAME] [--cec]
      Save a redacted, passive capture of this system's input devices as a .tar.gz
      (default DIR: ./captures). No device node is opened and no event is read. On Windows it
      holds what windows-facts reports, masked, and replays on every system.
  inputcaps import <capture.tar.gz> <fixture-dir>
      Extract a capture into a fixture directory and check its redaction.
  inputcaps check-redaction <fixture-dir>
      Scan a fixture for MAC or IP addresses or serials that should have been redacted.
  inputcaps redact-fixture <fixture-dir>
      Re-apply the redaction rules to an extracted fixture (after a rule change).
  inputcaps replay <fixture-dir>
      Probe a fixture with the full scope and print the snapshot as JSON.
  inputcaps probe [--device ID]... [--class CLASS]... [--unbounded] [--repeat N] [--quiet]
                  [--cec] [--drift MS] [--rule-dir DIR]... [--quirk-dir DIR]... [--mappings FILE]...
      Probe the live system through the runtime (per-backend deadlines, 150 ms default) and
      print the last snapshot as JSON. --device limits the scope to those devices; --repeat
      probes N times and prints each probe's time to stderr; --quiet skips the JSON. --cec opts
      in to CEC queries (sends query messages on HDMI-CEC); --rule-dir, --quirk-dir and
      --mappings add the application's packs and SDL mappings. --class limits the scope to a
      device class (gamepad, joystick, keyboard, mouse, remote, …). --drift opts in to the
      stick-drift check: pads' stick axes at rest (EVIOCGABS), plus a sample of their axis
      events for MS milliseconds when MS > 0 (pads only, never keyboards or mice).
  inputcaps explain [the probe options]
      Probe like probe and print a report: each device with its input paths layer by layer,
      and the findings, each naming the layer at fault.
  inputcaps watch [--device ID]... [--count N]
      Watch the live system and print one line per update: what appeared, went or changed, and
      the time from the first hotplug event to the new snapshot. Stops after N updates.
  inputcaps windows-facts [--source NAME]...
      Windows only: print what each Windows input API reports, as JSON, each on its own: raw_input
      (keyboards, mice, HID devices), xinput (the four controller slots), gaming_input
      (Windows.Gaming.Input; takes up to two seconds) and gameinput (only which copies of its
      runtime are there, without loading one). --source asks only the ones named. No key, mouse or controller input is read and
      nothing is sent to a device.
  inputcaps schema
      Print the JSON schema of the snapshot (v1).
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("capture") => cmd_capture(&args[1..]),
        Some("import") if args.len() == 3 => cmd_import(&args[1], &args[2]),
        Some("check-redaction") if args.len() == 2 => cmd_check(&args[1]),
        Some("redact-fixture") if args.len() == 2 => archive::redact_fixture(args[1].as_ref())
            .map_err(|e| e.to_string())
            .map(|n| println!("{n} files re-redacted")),
        Some("replay") if args.len() == 2 => SystemRoot::fixture(&args[1])
            .map_err(|e| e.to_string())
            .map(|r| print_snapshot(&r)),
        Some("--version" | "-V") => {
            println!(
                "inputcaps {} (snapshot schema {})",
                env!("CARGO_PKG_VERSION"),
                inputcaps_model::SCHEMA_VERSION
            );
            Ok(())
        }
        Some("probe") => cmd_probe(&args[1..]),
        Some("explain") => cmd_explain(&args[1..]),
        Some("watch") => cmd_watch(&args[1..]),
        Some("windows-facts") => cmd_windows_facts(&args[1..]),
        Some("schema") => {
            print!("{}", inputcaps_model::schema::snapshot_schema());
            Ok(())
        }
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("inputcaps: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_snapshot(root: &SystemRoot) {
    let snap = probe(root, &ProbeScope::everything());
    println!(
        "{}",
        serde_json::to_string_pretty(&snap).expect("snapshot serializes")
    );
}

/// Options shared by `probe` and `explain`.
struct ProbeArgs {
    scope: ProbeScope,
    opts: ProbeOptions,
    repeat: u32,
    quiet: bool,
}

fn parse_probe_args(args: &[String]) -> Result<ProbeArgs, String> {
    let mut scope = ProbeScope::everything();
    let mut opts = ProbeOptions::default();
    let mut repeat = 1u32;
    let mut quiet = false;
    let mut drift: Option<std::time::Duration> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--device" => {
                let id = it.next().ok_or("--device needs an id")?;
                scope = scope.with_device(DeviceId(id.clone()));
            }
            "--class" => {
                let c = it.next().ok_or("--class needs a device class")?;
                let class: DeviceClass = serde_json::from_value(serde_json::json!(c))
                    .map_err(|_| format!("unknown device class {c}"))?;
                if !matches!(scope.device_classes, Selection::Only(_)) {
                    scope.device_classes = Selection::Only(vec![]);
                }
                scope = scope.with_class(class);
            }
            "--drift" => {
                let ms: u64 = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n <= 10_000)
                    .ok_or("--drift needs a sample length in ms (0 to 10000)")?;
                drift = Some(std::time::Duration::from_millis(ms));
            }
            "--unbounded" => opts = ProbeOptions::unbounded(),
            "--repeat" => {
                repeat = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or("--repeat needs a positive number")?
            }
            "--quiet" => quiet = true,
            "--cec" => opts = opts.with_cec(),
            "--quirk-dir" => {
                opts = opts.with_quirk_dir(it.next().ok_or("--quirk-dir needs a directory")?)
            }
            "--rule-dir" => {
                opts = opts.with_rule_dir(it.next().ok_or("--rule-dir needs a directory")?)
            }
            "--mappings" => {
                let f = it.next().ok_or("--mappings needs a file")?;
                // Passed as a file, so it is read as SDL reads a mapping file.
                std::fs::metadata(f).map_err(|e| format!("{f}: {e}"))?;
                opts = opts.with_mappings(f.clone());
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    // Applied last, so --unbounded doesn't drop it.
    if let Some(d) = drift {
        opts = opts.with_drift_sample(d);
    }
    // The tool isn't an app that brings GameInput: it never loads it.
    opts = opts.without_gameinput();
    Ok(ProbeArgs {
        scope,
        opts,
        repeat,
        quiet,
    })
}

fn cmd_explain(args: &[String]) -> Result<(), String> {
    if let Some(x) = args.iter().find(|a| *a == "--repeat" || *a == "--quiet") {
        return Err(format!("explain doesn't take {x}"));
    }
    let a = parse_probe_args(args)?;
    let rt = Runtime::new(SystemRoot::Live).map_err(|e| e.to_string())?;
    let snap = rt.probe(&a.scope, &a.opts);
    print!("{}", explain::render(&snap));
    Ok(())
}

fn cmd_probe(args: &[String]) -> Result<(), String> {
    let ProbeArgs {
        scope,
        opts,
        repeat,
        quiet,
    } = parse_probe_args(args)?;
    let rt = Runtime::new(SystemRoot::Live).map_err(|e| e.to_string())?;
    let mut last = None;
    for i in 0..repeat {
        let t = std::time::Instant::now();
        let snap = rt.probe(&scope, &opts);
        if repeat > 1 {
            eprintln!(
                "probe {}: {:.2} ms, {} devices",
                i + 1,
                t.elapsed().as_secs_f64() * 1000.0,
                snap.devices.len()
            );
        }
        last = Some(snap);
    }
    if !quiet && let Some(snap) = last {
        println!(
            "{}",
            serde_json::to_string_pretty(&*snap).expect("snapshot serializes")
        );
    }
    Ok(())
}

fn cmd_windows_facts(args: &[String]) -> Result<(), String> {
    use inputcaps_backends::windows::{Answer, Source, mask_addresses, read_live};
    let mut sources = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--source" => {
                let n = it.next().ok_or("--source needs a name")?;
                sources.push(Source::from_name(n).ok_or_else(|| {
                    let all: Vec<_> = Source::ALL.iter().map(|s| s.name()).collect();
                    format!("unknown source {n} (one of {})", all.join(", "))
                })?);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    if sources.is_empty() {
        sources = Source::ALL.to_vec();
    }
    let mut facts = read_live(&sources)?;
    // The library hands over interface names as Windows gives them; this tool, like any app,
    // censors what it prints: Bluetooth addresses are masked (owner, 30 Dec).
    if let Some(Answer::Read { facts: raw }) = facts.raw_input.as_mut() {
        for d in &mut raw.devices {
            d.interface = d.interface.as_deref().map(mask_addresses);
            // Serials and addresses as the default redaction shows them: a short hash.
            if let Some(p) = d.pnp.as_mut() {
                // The container id stands for the unit like a serial (it is usually derived
                // from one), so it is hashed too.
                // The null container is no unit's: say what it means instead.
                p.container_id = p.container_id.as_deref().map(|c| {
                    if c == inputcaps_backends::windows::NULL_CONTAINER {
                        "part of the computer".to_string()
                    } else {
                        inputcaps_model::redact::stable_hash(c)
                    }
                });
                p.serial = p
                    .serial
                    .as_deref()
                    .map(inputcaps_model::redact::stable_hash);
                p.bluetooth_address = p
                    .bluetooth_address
                    .as_deref()
                    .map(|a| inputcaps_model::redact::stable_hash(&a.to_ascii_uppercase()));
            }
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&facts).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_watch(args: &[String]) -> Result<(), String> {
    let mut scope = ProbeScope::everything();
    let mut count: Option<u32> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--device" => {
                let id = it.next().ok_or("--device needs an id")?;
                scope = scope.with_device(DeviceId(id.clone()));
            }
            "--count" => {
                count = Some(
                    it.next()
                        .and_then(|n| n.parse().ok())
                        .filter(|n| *n > 0)
                        .ok_or("--count needs a positive number")?,
                )
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    let rt = Runtime::new(SystemRoot::Live).map_err(|e| e.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    let _watch = rt
        .watch(
            &scope,
            &ProbeOptions::default().without_gameinput(),
            move |u| {
                let _ = tx.send(u);
            },
        )
        .map_err(|e| e.to_string())?;
    eprintln!("watching; plug or unplug a device");
    for (seen, u) in rx.iter().enumerate() {
        let d = &u.diff;
        if let Some(why) = &d.watch_ended {
            return Err(format!("the watch ended: {why}"));
        }
        let failed = u
            .snapshot
            .layers
            .iter()
            .find_map(|l| match &l.availability {
                Availability::Unknown {
                    reason: UnknownReason::Internal,
                    detail,
                } => Some(detail.as_deref().unwrap_or("no reason given")),
                _ => None,
            });
        if let Some(why) = failed {
            eprintln!("this look failed, the next change is looked at again: {why}");
        }
        let ids = |v: &[DeviceId]| v.iter().map(|i| i.0.as_str()).collect::<Vec<_>>().join(" ");
        println!(
            "generation {} after {:.0} ms: added [{}] removed [{}] changed [{}]",
            d.to_generation,
            u.latency.as_secs_f64() * 1000.0,
            ids(&d.added),
            ids(&d.removed),
            ids(&d.changed)
        );
        if count.is_some_and(|c| seen as u32 + 1 >= c) {
            return Ok(());
        }
    }
    Err("the watch ended without a reason".into())
}

fn cmd_capture(args: &[String]) -> Result<(), String> {
    let mut opts = capture::Options {
        out_dir: PathBuf::from("captures"),
        label: "system".into(),
        cec: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => opts.out_dir = it.next().ok_or("--out needs a directory")?.into(),
            "--label" => opts.label = it.next().ok_or("--label needs a name")?.clone(),
            "--cec" => opts.cec = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    let path = capture::capture(&opts).map_err(|e| e.to_string())?;
    println!("{}", path.display());
    Ok(())
}

fn cmd_import(tarball: &str, dest: &str) -> Result<(), String> {
    let n = archive::extract(tarball.as_ref(), dest.as_ref()).map_err(|e| e.to_string())?;
    SystemRoot::fixture(dest).map_err(|e| format!("not a capture: {e}"))?;
    let leaks = archive::check_redaction(dest.as_ref()).map_err(|e| e.to_string())?;
    if !leaks.is_empty() {
        return Err(format!("redaction check failed:\n  {}", leaks.join("\n  ")));
    }
    println!("imported {n} files into {dest}; redaction check passed");
    Ok(())
}

fn cmd_check(dir: &str) -> Result<(), String> {
    let leaks = archive::check_redaction(dir.as_ref()).map_err(|e| e.to_string())?;
    if leaks.is_empty() {
        println!("redaction check passed");
        Ok(())
    } else {
        Err(format!("redaction check failed:\n  {}", leaks.join("\n  ")))
    }
}

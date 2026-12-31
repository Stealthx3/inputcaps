// SPDX-License-Identifier: LGPL-2.1-or-later
//! The remapper layer (phase 5.1): which remappers run, and which virtual pads are shadows of a
//! device they mirror.
//!
//! Running remappers come from `/proc/<pid>/comm` (a process name only, never its command line or
//! environment). Shadows are uinput pads: Steam's virtual pad (Valve's vendor, product 11ff),
//! InputPlumber's devices (named `InputPlumber …`, or any uinput pad while InputPlumber runs) and
//! other uinput pads with the vendor and product of a source pad. A shadow links to the source it
//! mirrors: by vendor and product when that pairs them one to one, else to the remaining source
//! pads when there are exactly as many, in the order they appeared. An ambiguous shadow gets no
//! link (unknown, not a guess). Every link is inferred and says why.

use inputcaps_model::{
    Availability, Confidence, Device, DeviceClass, DeviceName, LayerKind, LayerState, NodeKind,
    Origin, Provenance, Remapper, RemapperInfo, RemapperPresence, ShadowLink, Source,
    UnknownReason, Value, VirtualVia,
};

use crate::root::SystemRoot;

/// Process names (`comm`, at most 15 bytes) of the remappers looked for.
const PROCESSES: [(&str, Remapper); 4] = [
    ("steam", Remapper::SteamInput),
    ("steamwebhelper", Remapper::SteamInput),
    ("inputplumber", Remapper::InputPlumber),
    ("lircd", Remapper::Lircd),
];

fn prov(source: Source, at: u64) -> Provenance {
    Provenance {
        layer: LayerKind::Remapper,
        source,
        read_at_ms: at,
    }
}

/// Which remappers run. `Err` when the process list can't be read or isn't the system's: inside a
/// sandbox (its own process namespace), when init's name can't be read (`hidepid`), or in a
/// fixture without one.
pub(crate) fn presence(
    root: &SystemRoot,
    sandboxed: bool,
    at: u64,
) -> Result<Vec<RemapperPresence>, (UnknownReason, String)> {
    if matches!(root, SystemRoot::Live) && !cfg!(target_os = "linux") {
        return Err((
            UnknownReason::NotImplemented,
            "remappers (Steam Input and others) are detected on Linux only so far".into(),
        ));
    }
    if sandboxed {
        return Err((
            UnknownReason::NotExposed,
            "inside a sandbox, /proc shows only the sandbox's own processes".into(),
        ));
    }
    if root.read_string("/proc/1/comm").is_err() {
        return Err((
            UnknownReason::NotExposed,
            "other users' processes are hidden (no /proc/1/comm; hidepid?)".into(),
        ));
    }
    let entries = root.read_dir("/proc").map_err(|e| {
        (
            UnknownReason::NotExposed,
            format!("the process list (/proc) can't be read: {}", e.kind()),
        )
    })?;
    let mut running: Vec<Remapper> = vec![];
    let mut seen_any = false;
    for e in entries
        .iter()
        .filter(|e| !e.name.is_empty() && e.name.bytes().all(|b| b.is_ascii_digit()))
    {
        let Ok(comm) = root.read_string(&format!("/proc/{}/comm", e.name)) else {
            continue;
        };
        seen_any = true;
        let comm = comm.trim();
        if let Some((_, r)) = PROCESSES.iter().find(|(n, _)| *n == comm)
            && !running.contains(r)
        {
            running.push(*r);
        }
    }
    if !seen_any {
        return Err((
            UnknownReason::NotExposed,
            "no process names readable in /proc".into(),
        ));
    }
    let source = Source::derived("process names in /proc/<pid>/comm");
    Ok([
        Remapper::SteamInput,
        Remapper::InputPlumber,
        Remapper::Lircd,
    ]
    .into_iter()
    .map(|remapper| RemapperPresence {
        remapper,
        info: Value::measured(
            RemapperInfo {
                running: running.contains(&remapper),
                version: None,
            },
            prov(source.clone(), at),
        ),
    })
    .collect())
}

fn is_pad(d: &Device) -> bool {
    matches!(
        d.class.known(),
        Some(DeviceClass::Gamepad | DeviceClass::Joystick)
    )
}

fn ids(d: &Device) -> Option<(u16, u16)> {
    Some((*d.identity.vendor.known()?, *d.identity.product.known()?))
}

fn name(d: &Device) -> Option<&str> {
    match d.identity.name.known()? {
        DeviceName::Plain(n) => Some(n),
        DeviceName::Personal(_) => None,
    }
}

/// The lowest event-node number, as the order devices appeared in (the kernel hands out the
/// lowest free number, so this is a hint, not a clock).
fn order(d: &Device) -> u32 {
    d.nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Evdev)
        .filter_map(|n| n.path.rsplit_once("event")?.1.parse().ok())
        .min()
        .unwrap_or(u32::MAX)
}

/// Tags creators, links shadows to their sources (when `shadows` is in scope) and sets each
/// device's remapper layer.
pub(crate) fn link(
    devices: &mut [Device],
    remappers: &Result<Vec<RemapperPresence>, (UnknownReason, String)>,
    shadows: bool,
    at: u64,
) {
    if shadows {
        link_shadows(devices, remappers, at);
    }
    // The remapper layer per device.
    let layer = match remappers {
        Ok(_) => Availability::Read,
        // Shadows still link from what the devices say; which remappers run is unknown.
        Err(_) => Availability::Partial,
    };
    for d in devices.iter_mut() {
        if let Some(l) = d.layers.iter_mut().find(|l| l.layer == LayerKind::Remapper) {
            *l = LayerState {
                layer: LayerKind::Remapper,
                availability: layer.clone(),
            };
        }
    }
}

fn link_shadows(
    devices: &mut [Device],
    remappers: &Result<Vec<RemapperPresence>, (UnknownReason, String)>,
    at: u64,
) {
    let runs = |r: Remapper| {
        remappers.as_ref().ok().is_some_and(|l| {
            l.iter()
                .any(|p| p.remapper == r && p.info.known().is_some_and(|i| i.running))
        })
    };
    let plumber = runs(Remapper::InputPlumber);
    let source_ids: Vec<(u16, u16)> = devices
        .iter()
        .filter(|d| is_pad(d) && !is_uinput(d))
        .filter_map(ids)
        .collect();
    // InputPlumber's pads: named so, or (while it runs) a uinput pad with a source pad's ids.
    for d in devices.iter_mut().filter(|d| is_pad(d)) {
        let named = name(d).is_some_and(|n| n.starts_with("InputPlumber"));
        let mirrors = ids(d).is_some_and(|i| source_ids.contains(&i));
        if let Origin::Virtual {
            via: VirtualVia::Uinput,
            creator,
        } = &mut d.origin
            && creator.is_none()
            && (named || (plumber && mirrors))
        {
            let why = if named {
                "a uinput pad named InputPlumber …"
            } else {
                "a uinput pad with a source pad's vendor and product while InputPlumber runs"
            };
            *creator = Some(Value::inferred(
                Remapper::InputPlumber,
                prov(Source::derived(why), at),
            ));
        }
    }
    let shadow = |d: &Device| -> bool {
        is_pad(d)
            && match &d.origin {
                Origin::Virtual {
                    via: VirtualVia::Uinput,
                    creator,
                } => creator.is_some() || ids(d).is_some_and(|i| source_ids.contains(&i)),
                _ => false,
            }
    };
    let shadows: Vec<bool> = devices.iter().map(shadow).collect();
    let mut sources: Vec<usize> = (0..devices.len())
        .filter(|&i| is_pad(&devices[i]) && !shadows[i])
        .collect();
    sources.sort_by_key(|&s| order(&devices[s]));
    let mut mine: Vec<usize> = (0..devices.len()).filter(|&i| shadows[i]).collect();
    mine.sort_by_key(|&i| order(&devices[i]));
    let mut links: Vec<(usize, usize, String)> = vec![];
    // 1. Same vendor and product: one-to-one, and only when it isn't ambiguous (as many shadows of
    //    those ids as sources with them, paired in the order they appeared).
    let mut taken_src = vec![];
    let mut taken_sh = vec![];
    let mut by_ids: Vec<(u16, u16)> = mine.iter().filter_map(|&i| ids(&devices[i])).collect();
    by_ids.dedup();
    for key in by_ids {
        let sh: Vec<usize> = mine
            .iter()
            .copied()
            .filter(|&i| ids(&devices[i]) == Some(key))
            .collect();
        let src: Vec<usize> = sources
            .iter()
            .copied()
            .filter(|&s| ids(&devices[s]) == Some(key))
            .collect();
        if src.is_empty() {
            continue;
        }
        if sh.len() == src.len() {
            let why = if src.len() == 1 {
                format!(
                    "the only source pad with vendor {:04x}, product {:04x}",
                    key.0, key.1
                )
            } else {
                format!(
                    "{} shadows and {} source pads with vendor {:04x}, product {:04x}, paired in the order they appeared",
                    sh.len(),
                    src.len(),
                    key.0,
                    key.1
                )
            };
            for (a, b) in sh.iter().zip(&src) {
                links.push((*a, *b, why.clone()));
            }
            taken_src.extend(src);
        }
        // Mismatched counts: ambiguous, so no link for those ids.
        taken_sh.extend(sh);
    }
    // 2. Shadows with other ids (Steam's 28de:11ff, InputPlumber's own): paired with the remaining
    //    source pads in the order they appeared when there are exactly as many; else no link.
    let rest_sh: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|i| !taken_sh.contains(i))
        .collect();
    let rest_src: Vec<usize> = sources
        .iter()
        .copied()
        .filter(|s| !taken_src.contains(s))
        .collect();
    if !rest_sh.is_empty() && rest_sh.len() == rest_src.len() {
        let why = if rest_src.len() == 1 {
            "the only source pad".to_string()
        } else {
            format!(
                "{} shadows and {} source pads, paired in the order they appeared",
                rest_sh.len(),
                rest_src.len()
            )
        };
        for (a, b) in rest_sh.iter().zip(&rest_src) {
            links.push((*a, *b, why.clone()));
        }
    }
    for (i, s, why) in links {
        let target = devices[s].id.clone();
        devices[i].shadow_of = Some(ShadowLink {
            device: target,
            confidence: Confidence::Inferred,
            evidence: why,
        });
    }
}

fn is_uinput(d: &Device) -> bool {
    matches!(
        d.origin,
        Origin::Virtual {
            via: VirtualVia::Uinput,
            ..
        }
    )
}

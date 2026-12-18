// SPDX-License-Identifier: MIT OR Apache-2.0
//! The remapper layer (phase 5.1): which remappers run, and which virtual pads are shadows of a
//! device they mirror.
//!
//! Running remappers come from `/proc/<pid>/comm` (a process name only, never its command line or
//! environment). Shadows are uinput pads: Steam's virtual pad (Valve's vendor, product 11ff),
//! InputPlumber's devices (named `InputPlumber …`, or any uinput pad while InputPlumber runs) and
//! other uinput pads with the vendor and product of a source pad. A shadow links to the source it
//! mirrors: the source with the same vendor and product, else the only source pad, else the source
//! that appeared last before it. Every link is inferred and says why.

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

/// Which remappers run. `Err` when the process list can't be read (a sandbox's own `/proc`, a
/// fixture without one).
pub(crate) fn presence(
    root: &SystemRoot,
    at: u64,
) -> Result<Vec<RemapperPresence>, (UnknownReason, String)> {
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
    Ok([Remapper::SteamInput, Remapper::InputPlumber, Remapper::Lircd]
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
        .filter(|n| n.kind == NodeKind::Event)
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
        if let Some(l) = d
            .layers
            .iter_mut()
            .find(|l| l.layer == LayerKind::Remapper)
        {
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
    // Creators of uinput pads not tagged yet.
    for d in devices.iter_mut().filter(|d| is_pad(d)) {
        let named = name(d).is_some_and(|n| n.starts_with("InputPlumber"));
        if let Origin::Virtual {
            via: VirtualVia::Uinput,
            creator,
        } = &mut d.origin
            && creator.is_none()
            && (named || plumber)
        {
            let why = if named {
                "a uinput pad named InputPlumber …"
            } else {
                "a uinput pad while InputPlumber runs"
            };
            *creator = Some(Value::inferred(
                Remapper::InputPlumber,
                prov(Source::derived(why), at),
            ));
        }
    }
    let source_ids: Vec<(u16, u16)> = devices
        .iter()
        .filter(|d| is_pad(d) && !is_uinput(d))
        .filter_map(ids)
        .collect();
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
    let sources: Vec<usize> = (0..devices.len())
        .filter(|&i| is_pad(&devices[i]) && !shadows[i])
        .collect();
    for i in (0..devices.len()).filter(|&i| shadows[i]) {
        let me = &devices[i];
        let same: Vec<usize> = sources
            .iter()
            .copied()
            .filter(|&s| ids(&devices[s]).is_some() && ids(&devices[s]) == ids(me))
            .collect();
        let (pick, why) = if same.len() == 1 {
            let (v, p) = ids(me).unwrap_or_default();
            (
                Some(same[0]),
                format!("the only source pad with vendor {v:04x}, product {p:04x}"),
            )
        } else if sources.len() == 1 {
            (Some(sources[0]), "the only source pad".to_string())
        } else {
            let pool = if same.is_empty() { &sources } else { &same };
            let mine = order(me);
            let before = pool
                .iter()
                .copied()
                .filter(|&s| order(&devices[s]) < mine)
                .max_by_key(|&s| order(&devices[s]));
            (
                before,
                format!(
                    "{} candidate source pads; the one that appeared last before it",
                    pool.len()
                ),
            )
        };
        if let Some(s) = pick {
            let target = devices[s].id.clone();
            devices[i].shadow_of = Some(ShadowLink {
                device: target,
                confidence: Confidence::Inferred,
                evidence: why,
            });
        }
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

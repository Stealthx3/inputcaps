// SPDX-License-Identifier: LGPL-2.1-or-later
//! Device depth (phase 3): the HID report descriptor, LEDs, battery, the USB polling interval, the
//! keyboard layout, quirk-pack facts and the SDL mapping. Everything is read from sysfs and files
//! through [`SystemRoot`], only for the devices and field groups in scope; nothing is written and
//! no event stream is read.

use inputcaps_model::{
    AppliedQuirk, Battery, ControllerMapping, GuidMatch, HidDescriptor, HidReport, HidReportKind,
    LayerKind, Led, LinkInfo, MappingSource, MappingState, Provenance, QuirkEffect, Source,
    UnknownReason, Value,
};
use inputcaps_parse::{hid, sdl};
use inputcaps_rules::RuleSet;
use inputcaps_rules::quirks::{DeviceKey, QuirkSet};

use crate::enumerate::{Group, InputDev, resolve_link};
use crate::root::SystemRoot;
use crate::runtime::ProbeOptions;

/// System copies of the SDL mapping database, in the order they are added (later wins on equal
/// GUIDs, as in SDL).
pub(crate) const SYSTEM_MAPPINGS: [&str; 2] = [
    "/usr/share/inputcaps/gamecontrollerdb.txt",
    "/etc/inputcaps/gamecontrollerdb.txt",
];

/// Quirk-pack directories on the system, after the bundled pack and before the app's.
const SYSTEM_QUIRK_DIRS: [&str; 2] = ["/usr/share/inputcaps/quirks.d", "/etc/inputcaps/quirks.d"];
/// System directories of diagnostics rule packs.
const SYSTEM_RULE_DIRS: [&str; 2] = ["/usr/share/inputcaps/rules.d", "/etc/inputcaps/rules.d"];

/// Files that hold the system's default keyboard layout, in the order they are tried.
pub(crate) const LAYOUT_FILES: [&str; 2] = [
    "/etc/X11/xorg.conf.d/00-keyboard.conf",
    "/etc/default/keyboard",
];

/// What every device's depth is read against: the quirk set, the mapping database and the
/// layout, each built only when the scope needs it.
#[derive(Default)]
pub(crate) struct Context {
    pub quirks: QuirkSet,
    pub mappings: Option<(sdl::Database, Vec<String>)>,
    pub layout: Option<Value<String>>,
}

fn file(layer: LayerKind, path: impl Into<String>, at: u64) -> Provenance {
    Provenance {
        layer,
        source: Source::file(path),
        read_at_ms: at,
    }
}

fn read_trim(root: &SystemRoot, path: &str) -> Option<String> {
    root.read_string(path).ok().map(|s| s.trim().to_string())
}

fn last(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

const SRC_APP: u8 = 0;
const SRC_ENV: u8 = 1;
const SRC_SYSTEM: u8 = 2;
const SRC_BUNDLED: u8 = 3;

/// SDL 3's built-in database (Linux entries), pinned: see the file's header and NOTICE.
pub(crate) const BUNDLED_MAPPINGS: &str = include_str!("../data/sdl3-builtin-linux.txt");

/// Loads quirk packs: bundled, the system directories, then the application's.
pub(crate) fn quirks(root: &SystemRoot, opts: &ProbeOptions) -> QuirkSet {
    let texts = pack_texts(root, &SYSTEM_QUIRK_DIRS, &opts.quirk_dirs);
    QuirkSet::load(
        std::iter::once(("bundled".to_string(), inputcaps_rules::quirks::BUNDLED))
            .chain(texts.iter().map(|(o, t)| (o.clone(), t.as_str()))),
    )
}

/// The diagnostics rule packs: bundled, then the system directories, then the application's.
pub(crate) fn rules(root: &SystemRoot, opts: &ProbeOptions) -> RuleSet {
    let texts = pack_texts(root, &SYSTEM_RULE_DIRS, &opts.rule_dirs);
    RuleSet::load(
        std::iter::once(("bundled".to_string(), inputcaps_rules::engine::BUNDLED))
            .chain(texts.iter().map(|(o, t)| (o.clone(), t.as_str()))),
    )
}

/// The `.json` files of the system directories (through the root) and then of the application's
/// directories, each directory in name order.
fn pack_texts(
    root: &SystemRoot,
    system: &[&str],
    app: &[std::path::PathBuf],
) -> Vec<(String, String)> {
    let mut texts: Vec<(String, String)> = vec![];
    for dir in system {
        if let Ok(mut entries) = root.read_dir(dir) {
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            for e in entries.iter().filter(|e| e.name.ends_with(".json")) {
                let p = format!("{dir}/{}", e.name);
                if let Ok(t) = root.read_string(&p) {
                    texts.push((p, t));
                }
            }
        }
    }
    for dir in app {
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths
                .iter()
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
            {
                if let Ok(t) = std::fs::read_to_string(p) {
                    texts.push((p.display().to_string(), t));
                }
            }
        }
    }
    texts
}

/// Builds the mapping database the way SDL layers its sources: SDL 3's built-in database (bundled)
/// first, then the system copies, then the environment (`SDL_GAMECONTROLLERCONFIG_FILE`,
/// `SDL_GAMECONTROLLERCONFIG`, at user priority), then the application's lines (API priority).
/// Returns the database and the sources that loaded, for the provenance.
pub(crate) fn mappings(root: &SystemRoot, opts: &ProbeOptions) -> (sdl::Database, Vec<String>) {
    let mut db = sdl::Database::new();
    db.add_text(BUNDLED_MAPPINGS, sdl::Priority::Default, SRC_BUNDLED);
    let mut loaded = vec!["bundled SDL 3.2.10 database".to_string()];
    for p in SYSTEM_MAPPINGS {
        if let Ok(t) = root.read_string(p) {
            db.add_file_text(&t, sdl::Priority::Default, SRC_SYSTEM);
            loaded.push(p.to_string());
        }
    }
    // The environment is the probing process's own; a fixture has none.
    if matches!(root, SystemRoot::Live) {
        if let Some(p) = std::env::var_os("SDL_GAMECONTROLLERCONFIG_FILE")
            && let Ok(t) = std::fs::read_to_string(&p)
        {
            // SDL loads the file through SDL_AddGamepadMappingsFromFile, at API priority.
            db.add_file_text(&t, sdl::Priority::Api, SRC_ENV);
            loaded.push("SDL_GAMECONTROLLERCONFIG_FILE".into());
        }
        if let Ok(t) = std::env::var("SDL_GAMECONTROLLERCONFIG") {
            db.add_text(&t, sdl::Priority::User, SRC_ENV);
            loaded.push("SDL_GAMECONTROLLERCONFIG".into());
        }
    }
    for m in &opts.mappings {
        // A line (or several) of mappings as SDL_AddGamepadMapping takes them, or a file of them
        // as SDL_AddGamepadMappingsFromFile reads it (lines without platform: skipped).
        if m.contains(',') {
            db.add_text(m, sdl::Priority::Api, SRC_APP);
            loaded.push("application".into());
        } else if let Ok(t) = std::fs::read_to_string(m) {
            db.add_file_text(&t, sdl::Priority::Api, SRC_APP);
            loaded.push("application".into());
        }
    }
    (db, loaded)
}

/// The SDL GUID of an input device, as SDL builds it on Linux.
pub(crate) fn guid(d: &InputDev) -> Option<sdl::Guid> {
    let [Some(bus), Some(vendor), Some(product), Some(version)] = d.ids else {
        return None;
    };
    Some(sdl::Guid::for_linux(
        bus,
        vendor,
        product,
        version,
        d.name.as_deref().unwrap_or(""),
    ))
}

/// The mapping answer for a controller.
pub(crate) fn mapping(
    ctx: &Context,
    d: &InputDev,
    guid: Option<sdl::Guid>,
    at: u64,
) -> Value<ControllerMapping> {
    let Some(guid) = guid else {
        return Value::unknown(UnknownReason::ReadError, Some("ids not readable".into()));
    };
    let Some((db, loaded)) = &ctx.mappings else {
        return Value::unknown(UnknownReason::NotRequested, None);
    };
    let prov = |what: String| Provenance {
        layer: LayerKind::Mapping,
        source: Source::derived(what),
        read_at_ms: at,
    };
    if let Some((m, kind, src)) = db.lookup(guid) {
        let source = match src {
            SRC_APP => MappingSource::App,
            SRC_ENV => MappingSource::Environment,
            SRC_SYSTEM => MappingSource::System,
            _ => MappingSource::Bundled,
        };
        return Value::measured(
            ControllerMapping {
                state: MappingState::Mapped,
                source: Some(source),
                matched: Some(match kind {
                    sdl::MatchKind::Exact => GuidMatch::Exact,
                    sdl::MatchKind::CrcIgnored => GuidMatch::CrcIgnored,
                    sdl::MatchKind::VersionIgnored => GuidMatch::VersionIgnored,
                }),
                name: Some(m.name.clone()),
                mapping: Some(m.sdl_string(guid)),
            },
            prov(format!(
                "SDL mapping lookup for {guid} in {}",
                loaded.join(", ")
            )),
        );
    }
    // SDL builds a mapping of its own for a Linux pad with the standard layout.
    let has =
        |b: &Option<inputcaps_parse::evdev::Bitmap>, n: u32| b.as_ref().is_some_and(|b| b.has(n));
    let standard = has(&d.key, 0x130) && has(&d.abs, 0x00) && has(&d.abs, 0x01);
    let state = if standard {
        MappingState::KernelDefault
    } else {
        MappingState::Unmapped
    };
    Value::inferred(
        ControllerMapping {
            state,
            source: None,
            matched: None,
            name: None,
            mapping: None,
        },
        prov(format!(
            "no entry for {guid} in {}; {}",
            loaded.join(", "),
            if standard {
                "BTN_SOUTH and ABS_X/ABS_Y present"
            } else {
                "no standard gamepad layout"
            }
        )),
    )
}

/// Quirk entries for a device, when a driver is bound (a uinput device has no hardware behind
/// its ids, so per-id facts don't apply to it).
pub(crate) fn applied(ctx: &Context, g: &Group, d: &InputDev) -> Vec<AppliedQuirk> {
    let (Some(vendor), Some(product)) = (d.ids[1], d.ids[2]) else {
        return vec![];
    };
    if g.driver.is_none() {
        return vec![];
    }
    ctx.quirks.matching(&DeviceKey {
        bus: d.ids[0],
        vendor,
        product,
    })
}

/// The specific driver a quirk names, if any.
pub(crate) fn specific_driver(quirks: &[AppliedQuirk]) -> Option<&str> {
    quirks
        .iter()
        .flat_map(|q| &q.effects)
        .find_map(|e| match e {
            QuirkEffect::SpecificDriver { driver, .. } => Some(driver.as_str()),
            _ => None,
        })
}

/// The HID report descriptor's summary.
pub(crate) fn hid_descriptor(
    root: &SystemRoot,
    g: &Group,
    at: u64,
) -> Option<Value<HidDescriptor>> {
    let h = g.hid.as_ref()?;
    let path = format!("{h}/report_descriptor");
    let Ok(bytes) = root.read(&path) else {
        return Some(Value::unknown(UnknownReason::ReadError, Some(path)));
    };
    Some(match hid::parse(&bytes) {
        Ok(rd) => Value::measured(
            HidDescriptor {
                applications: rd
                    .applications
                    .iter()
                    .map(|a| hid::application_name(a).to_string())
                    .collect(),
                vendor_defined: rd.vendor_defined(),
                reports: rd
                    .reports
                    .iter()
                    .map(|r| HidReport {
                        kind: match r.kind {
                            hid::ReportKind::Input => HidReportKind::Input,
                            hid::ReportKind::Output => HidReportKind::Output,
                            hid::ReportKind::Feature => HidReportKind::Feature,
                        },
                        id: r.id,
                        bytes: r.bits.div_ceil(8),
                    })
                    .collect(),
            },
            file(LayerKind::Device, path, at),
        ),
        Err(e) => Value::unknown(UnknownReason::ParseError, Some(e.to_string())),
    })
}

/// Class entries (`/sys/class/leds`, `/sys/class/power_supply`) that belong to the group: under
/// its HID device or under one of its input devices. Returns (class name, resolved path).
fn class_members(root: &SystemRoot, class: &str, g: &Group) -> Vec<(String, String)> {
    let mut bases: Vec<String> = g.inputs.iter().map(|i| format!("{}/", i.sys)).collect();
    if let Some(h) = &g.hid {
        bases.push(format!("{h}/"));
    }
    let Ok(mut entries) = root.read_dir(&format!("/sys/class/{class}")) else {
        return vec![];
    };
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries
        .into_iter()
        .filter_map(|e| {
            let p = resolve_link(root, &format!("/sys/class/{class}/{}", e.name))?;
            bases
                .iter()
                .any(|b| p.starts_with(b))
                .then_some((e.name, p))
        })
        .collect()
}

/// The LED name without its device prefix (`inputN:` or the HID device name), split into colour
/// and function as the kernel's LED naming does (`devicename:color:function`).
fn led(name: &str, g: &Group) -> (Option<String>, String, String) {
    let hid_name = g.hid.as_deref().map(last).unwrap_or("");
    let rest = if !hid_name.is_empty() && name.starts_with(hid_name) {
        name.get(hid_name.len()..)
            .unwrap_or("")
            .trim_start_matches(':')
    } else {
        name.split_once(':').map_or(name, |(_, r)| r)
    };
    let (color, function) = match rest.rsplit_once(':') {
        Some((c, f)) => (Some(c.to_string()).filter(|c| !c.is_empty()), f.to_string()),
        None => (None, rest.to_string()),
    };
    let shown = match &color {
        Some(c) => format!("{c}:{function}"),
        None => function.clone(),
    };
    (color, function, shown)
}

/// The group's LEDs; `None` when it has none.
pub(crate) fn leds(root: &SystemRoot, g: &Group, at: u64) -> Option<Value<Vec<Led>>> {
    let members = class_members(root, "leds", g);
    if members.is_empty() {
        return None;
    }
    let mut out: Vec<Led> = members
        .iter()
        .map(|(name, p)| {
            let (color, function, shown) = led(name, g);
            Led {
                name: shown,
                color,
                function,
                max_brightness: read_trim(root, &format!("{p}/max_brightness"))
                    .and_then(|s| s.parse().ok()),
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    Some(Value::measured(
        out,
        file(LayerKind::Device, "/sys/class/leds", at),
    ))
}

/// The device's own battery (`scope` Device, or no scope given); `None` when it has none.
pub(crate) fn battery(root: &SystemRoot, g: &Group, at: u64) -> Option<Value<Battery>> {
    let (_, p) = class_members(root, "power_supply", g)
        .into_iter()
        .find(|(_, p)| {
            read_trim(root, &format!("{p}/scope")).is_none_or(|s| s == "Device")
                && read_trim(root, &format!("{p}/type")).is_none_or(|t| t == "Battery")
        })?;
    // The supply's name carries the pad's address on some drivers: report only the directory
    // it hangs under, never the name.
    let dir = p
        .rsplit_once('/')
        .map_or(p.as_str(), |(d, _)| d)
        .to_string();
    Some(Value::measured(
        Battery {
            capacity_percent: read_trim(root, &format!("{p}/capacity"))
                .and_then(|s| s.parse().ok()),
            capacity_level: read_trim(root, &format!("{p}/capacity_level")),
            status: read_trim(root, &format!("{p}/status")),
            present: read_trim(root, &format!("{p}/present")).map(|s| s == "1"),
        },
        file(LayerKind::Device, dir, at),
    ))
}

/// Microseconds between polls of an interrupt endpoint, from `bInterval` and the bus speed.
pub(crate) fn interval_us(speed_mbps: &str, b_interval: u32) -> Option<u32> {
    let speed: f64 = speed_mbps.parse().ok()?;
    if speed <= 12.0 {
        // Low and full speed: bInterval is in frames (1 ms).
        (1..=255).contains(&b_interval).then(|| b_interval * 1000)
    } else {
        // High speed and faster: 2^(bInterval-1) microframes of 125 µs.
        (1..=16)
            .contains(&b_interval)
            .then(|| 125 * (1u32 << (b_interval - 1)))
    }
}

/// The USB link's polling interval: the fastest interrupt-in endpoint of the device's interfaces.
pub(crate) fn link(
    root: &SystemRoot,
    g: &Group,
    bustype: Option<u16>,
    at: u64,
) -> Option<Value<LinkInfo>> {
    let Some(usb) = &g.usb else {
        return (bustype == Some(3)).then(|| {
            Value::unknown(
                UnknownReason::NotExposed,
                Some("no USB device behind it (a virtual device)".into()),
            )
        });
    };
    let speed = read_trim(root, &format!("{usb}/speed"));
    let mut best: Option<u32> = None;
    if let (Some(s), Ok(ifaces)) = (&speed, root.read_dir(usb)) {
        for i in ifaces.iter().filter(|i| i.name.contains(':')) {
            let Ok(eps) = root.read_dir(&format!("{usb}/{}", i.name)) else {
                continue;
            };
            // Interrupt-in endpoints only (address bit 7 set); isochronous audio and bulk
            // endpoints don't carry input reports.
            for ep in eps.iter().filter(|e| {
                e.name
                    .strip_prefix("ep_")
                    .and_then(|a| u8::from_str_radix(a, 16).ok())
                    .is_some_and(|a| a & 0x80 != 0)
            }) {
                let dir = format!("{usb}/{}/{}", i.name, ep.name);
                if read_trim(root, &format!("{dir}/type")).as_deref() != Some("Interrupt") {
                    continue;
                }
                let Some(b) = read_trim(root, &format!("{dir}/bInterval")) else {
                    continue;
                };
                let us = u32::from_str_radix(&b, 16)
                    .ok()
                    .and_then(|b| interval_us(s, b));
                best = match (best, us) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
        }
    }
    Some(Value::measured(
        LinkInfo {
            usb_speed_mbps: speed,
            polling_interval_us: best,
            max_report_rate_hz: best.filter(|u| *u > 0).map(|u| 1_000_000 / u),
        },
        file(LayerKind::Transport, usb.clone(), at),
    ))
}

/// The system's default keyboard layout. The session's own layout belongs to the compositor and
/// may differ, so this is inferred.
pub(crate) fn layout(root: &SystemRoot, at: u64) -> Value<String> {
    for p in LAYOUT_FILES {
        let Ok(text) = root.read_string(p) else {
            continue;
        };
        let found = text.lines().find_map(|l| {
            let l = l.trim();
            if let Some(v) = l.strip_prefix("XKBLAYOUT=") {
                return Some(v.trim_matches('"').to_string());
            }
            let rest = l.strip_prefix("Option")?.trim_start();
            let rest = rest.strip_prefix("\"XkbLayout\"")?;
            Some(rest.trim().trim_matches('"').to_string())
        });
        if let Some(v) = found.filter(|v| !v.is_empty()) {
            return Value::inferred(v, file(LayerKind::Environment, p, at));
        }
    }
    Value::unknown(
        UnknownReason::NotExposed,
        Some("no system default layout; the session's layout is the compositor's".into()),
    )
}

/// Whether a keyboard has analogue switches, from the quirk pack.
pub(crate) fn analogue(quirks: &[AppliedQuirk], at: u64) -> Value<bool> {
    match quirks
        .iter()
        .find(|q| q.effects.contains(&QuirkEffect::AnalogueSwitches))
    {
        Some(q) => Value::inferred(
            true,
            Provenance {
                layer: LayerKind::Device,
                source: Source::Quirk { id: q.id.clone() },
                read_at_ms: at,
            },
        ),
        None => Value::unknown(
            UnknownReason::NotExposed,
            Some("no quirk entry for this id; the kernel doesn't say".into()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_intervals() {
        assert_eq!(interval_us("12", 10), Some(10_000));
        assert_eq!(interval_us("1.5", 1), Some(1_000));
        assert_eq!(interval_us("480", 4), Some(1_000));
        assert_eq!(interval_us("480", 1), Some(125));
        assert_eq!(interval_us("5000", 0), None);
        assert_eq!(interval_us("fast", 1), None);
    }
}

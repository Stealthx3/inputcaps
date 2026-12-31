// SPDX-License-Identifier: LGPL-2.1-or-later
//! InputCaps declarative data and analysis.
//!
//! - [`facts`] and [`engine`]: declarative rule packs over facts derived from a snapshot; each rule
//!   that fires becomes an [`inputcaps_model::Finding`] with evidence and a distro-aware hint.
//!
//! Packs are bundled with each release and can be overridden from a system directory or the app's
//! bundle; nothing is fetched from the network. This crate does no I/O: callers pass pack text in.
//! The quirk pack (phase 3) and the device facts and diagnostics (phase 5) build on this.

pub mod engine;
pub mod facts;
pub mod quirks;

pub use engine::{RULE_PACK_FORMAT, RuleSet};

use inputcaps_model::{
    AppApi, Availability, Device, DeviceClass, DeviceId, FieldGroup, Hop, InputPath, LayerKind,
    Loss, LossKind, NodeKind, Origin, Remapper, Sandbox, Snapshot, UnknownReason, VirtualVia,
};
use serde_json::{Value as J, json};

use crate::engine::RuleScope;
use crate::facts::Facts;

fn snake<T: serde::Serialize>(v: &T) -> J {
    serde_json::to_value(v).unwrap_or(J::Null)
}

/// System-wide facts (`g.*`).
pub fn global_facts(s: &Snapshot) -> Facts {
    let mut f = Facts::default();
    if let Some(env) = &s.environment {
        f.set_value("g.sandbox.kind", &env.sandbox, |sb| match sb {
            Sandbox::None => json!("none"),
            Sandbox::Flatpak { .. } => json!("flatpak"),
            Sandbox::Snap { .. } => json!("snap"),
            Sandbox::AppContainer => json!("app_container"),
        });
        let gaps = |sb: &Sandbox| match sb {
            Sandbox::None | Sandbox::AppContainer => vec![],
            Sandbox::Flatpak { missing, .. } | Sandbox::Snap { missing, .. } => missing.clone(),
        };
        // Every gap, and the required ones (the shared SANDBOX_PERMISSION_MISSING fires on those).
        f.set_value("g.sandbox.missing", &env.sandbox, |sb| {
            json!(gaps(sb).iter().map(|g| &g.permission).collect::<Vec<_>>())
        });
        f.set_value("g.sandbox.fixes", &env.sandbox, |sb| {
            json!(gaps(sb).iter().map(|g| &g.fix).collect::<Vec<_>>())
        });
        f.set_value("g.sandbox.required_missing", &env.sandbox, |sb| {
            json!(
                gaps(sb)
                    .iter()
                    .filter(|g| g.required)
                    .map(|g| &g.permission)
                    .collect::<Vec<_>>()
            )
        });
        f.set_value("g.sandbox.required_fixes", &env.sandbox, |sb| {
            json!(
                gaps(sb)
                    .iter()
                    .filter(|g| g.required)
                    .map(|g| &g.fix)
                    .collect::<Vec<_>>()
            )
        });
    }
    for p in &s.remappers {
        let name = match p.remapper {
            Remapper::SteamInput => "steam_input",
            Remapper::InputPlumber => "input_plumber",
            Remapper::Lircd => "lircd",
            Remapper::Uinput => continue,
        };
        f.set_value(&format!("g.remapper.{name}"), &p.info, |i| json!(i.running));
    }
    if let Some(r) = &s.remotes {
        f.set_value("g.lircd.running", &r.lirc, |l| json!(l.running));
        // CEC adapters that can take remote keys but don't hand them to the input layer: pass-through
        // off, or no rc device to deliver them on.
        f.set_value("g.cec.not_forwarded", &r.cec, |adapters| {
            json!(
                adapters
                    .iter()
                    .filter(|a| a.skipped.is_none()
                        && a.rc_capable
                        && (a.rc_passthrough == Some(false) || a.rc_device.is_none()))
                    .map(|a| &a.node)
                    .collect::<Vec<_>>()
            )
        });
    }
    // Windows: the pads that want an XInput slot (they have an XInput path, whether or not it
    // reaches the app). Absent on Linux, and when paths aren't in scope.
    let xinput_pads = s
        .devices
        .iter()
        .filter(|d| d.paths.iter().any(|p| p.app_api == AppApi::XInput))
        .count();
    if xinput_pads > 0 {
        f.set("g.windows.xinput_pads", json!(xinput_pads));
    }
    f
}

/// A pad or joystick, as its class or as one of the other classes its unit holds (Windows: a
/// receiver whose pad shares a container with a keyboard).
fn is_pad(d: &Device) -> bool {
    matches!(
        d.class.known(),
        Some(DeviceClass::Gamepad | DeviceClass::Joystick)
    ) || d
        .other_classes
        .iter()
        .any(|c| matches!(c, DeviceClass::Gamepad | DeviceClass::Joystick))
}

/// Whether the device's event nodes can be read: `Some(true)` when one can, `Some(false)` when
/// every checked one can't, `None` when none was checked.
fn readable(d: &Device) -> Option<bool> {
    let checked: Vec<&Availability> = d
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Evdev)
        .map(|n| &n.access)
        .filter(|a| {
            !matches!(
                a,
                Availability::Unknown {
                    reason: UnknownReason::NotRequested | UnknownReason::Timeout,
                    ..
                }
            )
        })
        .collect();
    if checked.is_empty() {
        None
    } else {
        Some(checked.iter().any(|a| matches!(a, Availability::Read)))
    }
}

/// Why the first unreadable event node can't be read: `permission_denied`, `not_granted` (a
/// sandbox) or `not_found` (in sysfs, but no node in `/dev/input`).
fn blocked(d: &Device) -> Option<&'static str> {
    d.nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Evdev)
        .find_map(|n| match &n.access {
            Availability::Unknown { reason, detail } => match reason {
                UnknownReason::PermissionDenied => Some("permission_denied"),
                UnknownReason::NotGranted => Some("not_granted"),
                UnknownReason::ReadError
                    if detail.as_deref().is_some_and(|x| x.contains("not_found")) =>
                {
                    Some("not_found")
                }
                _ => None,
            },
            _ => None,
        })
}

/// The devices that are shadows of `d`.
fn shadows_of<'a>(s: &'a Snapshot, d: &Device) -> Vec<&'a Device> {
    s.devices
        .iter()
        .filter(|x| x.shadow_of.as_ref().is_some_and(|l| l.device == d.id))
        .collect()
}

/// Facts about one device (`d.*`), in the context of the whole snapshot.
pub fn device_facts(s: &Snapshot, d: &Device) -> Facts {
    let at = s.taken_at_ms;
    let mut f = Facts::default();
    f.set_value("d.class", &d.class, snake);
    f.set(
        "d.other_classes",
        json!(d.other_classes.iter().map(snake).collect::<Vec<_>>()),
    );
    f.set(
        "d.origin",
        json!(match &d.origin {
            Origin::Physical => "physical",
            Origin::Virtual {
                via: VirtualVia::Uinput,
                ..
            } => "uinput",
            Origin::Virtual {
                via: VirtualVia::Uhid,
                ..
            } => "uhid",
            Origin::Virtual {
                via: VirtualVia::Software,
                ..
            } => "software",
        }),
    );
    if let Origin::Virtual {
        creator: Some(c), ..
    } = &d.origin
    {
        f.set_value("d.creator", c, snake);
    }
    f.set("d.pad", json!(is_pad(d)));
    f.set("d.is_shadow", json!(d.shadow_of.is_some()));
    if let Some(l) = &d.shadow_of {
        f.set_inferred("d.shadow_of", json!(l.device.0), &l.evidence, at);
    }
    let shadows = shadows_of(s, d);
    if s.scope.fields.includes(&FieldGroup::Shadows) {
        let evidence = shadows
            .iter()
            .filter_map(|x| x.shadow_of.as_ref().map(|l| l.evidence.as_str()))
            .collect::<Vec<_>>()
            .join("; ");
        f.set_inferred(
            "d.shadows",
            json!(shadows.iter().map(|x| &x.id.0).collect::<Vec<_>>()),
            &evidence,
            at,
        );
        f.set_inferred(
            "d.shadows.readable",
            json!(
                shadows
                    .iter()
                    .filter(|x| readable(x) == Some(true))
                    .map(|x| &x.id.0)
                    .collect::<Vec<_>>()
            ),
            &evidence,
            at,
        );
        f.set_inferred(
            "d.shadows.creators",
            json!(
                shadows
                    .iter()
                    .filter_map(|x| match &x.origin {
                        Origin::Virtual {
                            creator: Some(c), ..
                        } => c.known().map(snake),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            ),
            &evidence,
            at,
        );
    }
    // Windows: the input APIs this device's input reaches an app through (from its paths, so
    // unknown when they aren't in scope).
    let windows_paths: Vec<_> = d
        .paths
        .iter()
        .filter(|p| {
            matches!(
                p.app_api,
                AppApi::RawInput | AppApi::XInput | AppApi::GamingInput | AppApi::GameInput
            )
        })
        .collect();
    if !windows_paths.is_empty() {
        f.set(
            "d.windows.apis",
            json!(
                windows_paths
                    .iter()
                    .filter(|p| p.reaches_app == Availability::Read)
                    .map(|p| snake(&p.app_api))
                    .collect::<Vec<_>>()
            ),
        );
    }
    if let Some(r) = readable(d) {
        f.set("d.readable", json!(r));
    }
    if let Some(b) = blocked(d) {
        f.set("d.node.blocked", json!(b));
    }
    if let Some(v) = &d.driver {
        f.set_value("d.driver", v, |x| json!(x.name));
        f.set_value("d.driver.fallback", v, |x| {
            x.fallback.map(|b| json!(b)).unwrap_or(J::Null)
        });
    }
    if let Some(v) = &d.mapping {
        f.set_value("d.mapping.state", v, |m| snake(&m.state));
    }
    if let Some(v) = &d.battery {
        f.set_value("d.battery.percent", v, |b| {
            b.capacity_percent.map(|p| json!(p)).unwrap_or(J::Null)
        });
        f.set_value("d.battery.level", v, |b| {
            b.capacity_level
                .as_ref()
                .map(|l| json!(l))
                .unwrap_or(J::Null)
        });
        f.set_value("d.battery.status", v, |b| {
            b.status.as_ref().map(|l| json!(l)).unwrap_or(J::Null)
        });
    }
    if let Some(v) = &d.link {
        f.set_value("d.link.polling_interval_us", v, |l| {
            l.polling_interval_us.map(|p| json!(p)).unwrap_or(J::Null)
        });
    }
    if let Some(v) = &d.ir {
        f.set_value("d.ir.rc", v, |i| json!(i.rc));
        f.set_value("d.ir.available", v, |i| json!(i.protocols_available));
        f.set_value("d.ir.decoders_available", v, |i| {
            json!(
                i.protocols_available
                    .iter()
                    .filter(|p| *p != "lirc")
                    .collect::<Vec<_>>()
            )
        });
        f.set_value("d.ir.enabled", v, |i| json!(i.protocols_enabled));
        // Decoders that turn IR into key events; `lirc` only passes raw pulses to /dev/lirc*.
        f.set_value("d.ir.decoders_enabled", v, |i| {
            json!(
                i.protocols_enabled
                    .iter()
                    .filter(|p| *p != "lirc")
                    .collect::<Vec<_>>()
            )
        });
    }
    if let Some(v) = &d.drift {
        f.set_value("d.drift.axes", v, |axes| {
            json!(
                axes.iter()
                    .filter(|a| a.drifting)
                    .map(|a| &a.axis)
                    .collect::<Vec<_>>()
            )
        });
        f.set_value("d.drift.offset_percent", v, |axes| {
            json!(axes.iter().map(|a| a.offset_percent).max().unwrap_or(0))
        });
    }
    f
}

/// Computes findings for what the snapshot's scope asks for.
pub fn analyze(s: &mut Snapshot, rules: &RuleSet) {
    if !s.scope.fields.includes(&FieldGroup::Findings) {
        return;
    }
    let g = global_facts(s);
    let family = s
        .environment
        .as_ref()
        .and_then(|e| e.os.known())
        .map(|o| o.family);
    let at = s.taken_at_ms;
    let per_device: Vec<(DeviceId, Facts, Vec<DeviceId>)> = s
        .devices
        .iter()
        .map(|d| {
            let mut f = g.clone();
            f.extend(&device_facts(s, d));
            let related = shadows_of(s, d).iter().map(|x| x.id.clone()).collect();
            (d.id.clone(), f, related)
        })
        .collect();
    let mut findings = vec![];
    for (rule, _) in &rules.rules {
        if rule.scope == RuleScope::System {
            if let Some(f) = engine::apply(rule, &g, family, at) {
                findings.push(f);
            }
            continue;
        }
        for (id, facts, related) in &per_device {
            if let Some(mut x) = engine::apply(rule, facts, family, at) {
                x.device = Some(id.clone());
                if rule.layer == LayerKind::Remapper {
                    x.related = related.clone();
                }
                findings.push(x);
                if rule.once {
                    break;
                }
            }
        }
    }
    findings.sort_by(|a, b| {
        (std::cmp::Reverse(a.severity), &a.code.0, &a.device).cmp(&(
            std::cmp::Reverse(b.severity),
            &b.code.0,
            &b.device,
        ))
    });
    s.findings = findings;
}

/// What a finding at `layer` means for input on its way to the app.
fn loss_kind(code: &str, layer: LayerKind) -> LossKind {
    match code {
        "DUPLICATE_INPUT" => LossKind::Duplicated,
        "UNMAPPED_CONTROLLER" | "FALLBACK_DRIVER" => LossKind::Relabelled,
        "SLOW_LINK" | "STICK_DRIFT" | "LOW_BATTERY" => LossKind::Degraded,
        "IR_PROTOCOL_OFF" | "CEC_KEYS_NOT_FORWARDED" => LossKind::Blocked,
        _ => match layer {
            LayerKind::Mapping => LossKind::Relabelled,
            LayerKind::Transport => LossKind::Degraded,
            _ => LossKind::Blocked,
        },
    }
}

/// The input paths of each device (the `paths` field group): one per app API that can see it,
/// each hop a layer with its state and the losses the findings name there.
pub fn paths(s: &mut Snapshot) {
    let findings = s.findings.clone();
    let env_layer = s
        .layers
        .iter()
        .find(|l| l.layer == LayerKind::Environment)
        .map(|l| l.availability.clone());
    let shadows: Vec<Vec<DeviceId>> = s
        .devices
        .iter()
        .map(|d| shadows_of(s, d).iter().map(|x| x.id.clone()).collect())
        .collect();
    for (i, d) in s.devices.iter_mut().enumerate() {
        let apis: &[AppApi] = match d.class.known() {
            Some(DeviceClass::Gamepad | DeviceClass::Joystick) => &[AppApi::Sdl, AppApi::Evdev],
            Some(DeviceClass::Remote) => &[AppApi::Evdev, AppApi::Lirc],
            Some(_) => &[AppApi::Compositor, AppApi::Evdev],
            None => &[AppApi::Evdev],
        };
        // A device's own findings, and the system findings that concern it: the environment's
        // for every device, CEC's (transport) for remotes only.
        let remote = matches!(d.class.known(), Some(DeviceClass::Remote));
        let mine: Vec<_> = findings
            .iter()
            .filter(|f| match &f.device {
                Some(id) => id == &d.id,
                None => {
                    f.layer == LayerKind::Environment || (remote && f.layer == LayerKind::Transport)
                }
            })
            .collect();
        let label = |l: LayerKind, d: &Device| -> String {
            match l {
                LayerKind::Device => d.id.0.clone(),
                LayerKind::Transport => d
                    .transport
                    .known()
                    .map(|t| snake(t).as_str().unwrap_or("").to_string())
                    .unwrap_or_else(|| "transport".into()),
                LayerKind::KernelDriver => d
                    .driver
                    .as_ref()
                    .and_then(|v| v.known())
                    .map(|x| x.name.clone())
                    .unwrap_or_else(|| "driver".into()),
                LayerKind::Nodes => d
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Evdev)
                    .map(|n| n.path.clone())
                    .unwrap_or_else(|| "nodes".into()),
                LayerKind::Mapping => d
                    .mapping
                    .as_ref()
                    .and_then(|v| v.known())
                    .map(|m| format!("SDL mapping: {}", snake(&m.state).as_str().unwrap_or("")))
                    .unwrap_or_else(|| "SDL mapping".into()),
                LayerKind::Remapper => match (&d.origin, &d.shadow_of) {
                    (_, Some(l)) => format!("shadow of {}", l.device.0),
                    (
                        Origin::Virtual {
                            creator: Some(c), ..
                        },
                        None,
                    ) => format!(
                        "created by {}",
                        c.known()
                            .map(snake)
                            .and_then(|j| j.as_str().map(String::from))
                            .unwrap_or_default()
                    ),
                    _ => "remappers".into(),
                },
                LayerKind::Seat => "seat (udev, logind)".into(),
                LayerKind::Environment => "environment (sandbox)".into(),
            }
        };
        let mut out = vec![];
        for &api in apis {
            let layers: Vec<LayerKind> = LayerKind::ALL
                .iter()
                .copied()
                .filter(|l| *l != LayerKind::Mapping || api == AppApi::Sdl)
                .filter(|l| d.layers.iter().any(|x| x.layer == *l) || *l == LayerKind::Environment)
                .collect();
            let mut hops = vec![];
            for l in layers {
                let availability = if l == LayerKind::Environment {
                    match &env_layer {
                        Some(a) => a.clone(),
                        None => continue,
                    }
                } else {
                    d.layers
                        .iter()
                        .find(|x| x.layer == l)
                        .map(|x| x.availability.clone())
                        .unwrap_or(Availability::Partial)
                };
                let losses = mine
                    .iter()
                    .filter(|f| f.layer == l)
                    .filter(|f| api == AppApi::Sdl || f.code.0 != "UNMAPPED_CONTROLLER")
                    .map(|f| Loss {
                        kind: loss_kind(&f.code.0, l),
                        detail: f
                            .hint
                            .as_ref()
                            .map(|h| h.text.clone())
                            .unwrap_or_else(|| f.code.0.clone()),
                        finding: Some(f.code.clone()),
                    })
                    .collect();
                hops.push(Hop {
                    layer: l,
                    label: label(l, d),
                    availability,
                    losses,
                });
            }
            let blocked = hops
                .iter()
                .flat_map(|h| &h.losses)
                .any(|x| x.kind == LossKind::Blocked);
            let reaches_app = if blocked {
                Availability::Unknown {
                    reason: UnknownReason::NotGranted,
                    detail: Some("a layer blocks this device's input; see the losses".into()),
                }
            } else {
                match readable(d) {
                    Some(true) => Availability::Read,
                    Some(false) => Availability::Unknown {
                        reason: UnknownReason::PermissionDenied,
                        detail: Some("no event node can be read".into()),
                    },
                    None => Availability::Partial,
                }
            };
            out.push(InputPath {
                app_api: api,
                hops,
                reaches_app,
                duplicates: shadows[i].clone(),
            });
        }
        d.paths = out;
    }
}

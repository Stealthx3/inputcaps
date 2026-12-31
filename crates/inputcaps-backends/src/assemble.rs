// SPDX-License-Identifier: LGPL-2.1-or-later
//! Assembly: enumerated groups become model [`Device`]s, with provenance, classes, node roles,
//! transport, origin, a stable id and what the event nodes said.

use inputcaps_model::{
    AbsInfo, Availability, Confidence, CorrelationId, CorrelationKey, Device, DeviceClass,
    DeviceId, DeviceIdentity, DeviceName, DriverInfo, EvdevCapabilities, FieldGroup, KeyRepeat,
    LayerKind, LayerState, Node, NodeKind, NodeRole, Origin, ProbeScope, Provenance, Remapper,
    Source, Transport, UnknownReason, Value, VirtualVia,
};
use inputcaps_parse::evdev::{self as ev, Bitmap};

use crate::depth;
use crate::enumerate::{Enumeration, Group, InputDev, is_address};
use crate::evdev::{EvdevDump, NodeDump};
use crate::root::SystemRoot;

fn prov(layer: LayerKind, source: Source, at: u64) -> Provenance {
    Provenance {
        layer,
        source,
        read_at_ms: at,
    }
}

fn file(layer: LayerKind, path: String, at: u64) -> Provenance {
    prov(layer, Source::file(path), at)
}

/// Class of one input device and how it was decided: udev's `ID_INPUT_*` (measured) or the
/// capability bits (inferred, when the udev database can't be read).
pub(crate) fn input_class(d: &InputDev, g: &Group) -> (DeviceClass, Confidence) {
    if g.rc_protocols.is_some() || d.sys.contains("/rc/rc") {
        return (DeviceClass::Remote, Confidence::Measured);
    }
    let gamepad_buttons = d.key.as_ref().is_some_and(|k| k.has(ev::BTN_SOUTH));
    let udev = d
        .nodes
        .iter()
        .find(|n| n.kind == "event")
        .and_then(|n| n.udev.as_ref())
        .or(d.udev.as_ref());
    if let Some(u) = udev {
        let has = |k: &str| u.properties.get(k).is_some_and(|v| v == "1");
        let c = if has("ID_INPUT_ACCELEROMETER") {
            Some(DeviceClass::Sensor)
        } else if has("ID_INPUT_JOYSTICK") {
            Some(if gamepad_buttons {
                DeviceClass::Gamepad
            } else {
                DeviceClass::Joystick
            })
        } else if has("ID_INPUT_TOUCHPAD") {
            Some(DeviceClass::Touchpad)
        } else if has("ID_INPUT_TOUCHSCREEN") {
            Some(DeviceClass::Touchscreen)
        } else if has("ID_INPUT_TABLET") {
            Some(DeviceClass::Tablet)
        } else if has("ID_INPUT_MOUSE") || has("ID_INPUT_POINTINGSTICK") {
            Some(DeviceClass::Mouse)
        } else if has("ID_INPUT_KEYBOARD") {
            Some(DeviceClass::Keyboard)
        } else if u.properties.contains_key("ID_INPUT") {
            Some(DeviceClass::Other)
        } else {
            None
        };
        if let Some(c) = c {
            return (c, Confidence::Measured);
        }
    }
    (bits_class(d, gamepad_buttons), Confidence::Inferred)
}

/// The class from capability bits alone, after udev's input_id rules in outline.
fn bits_class(d: &InputDev, gamepad_buttons: bool) -> DeviceClass {
    let props = |p: u32| d.props.as_ref().is_some_and(|b| b.has(p));
    let abs = |a: u32| d.abs.as_ref().is_some_and(|b| b.has(a));
    let rel = |r: u32| d.rel.as_ref().is_some_and(|b| b.has(r));
    let key = |k: u32| d.key.as_ref().is_some_and(|b| b.has(k));
    if props(ev::PROP_ACCELEROMETER) {
        DeviceClass::Sensor
    } else if gamepad_buttons {
        DeviceClass::Gamepad
    } else if key(ev::BTN_JOYSTICK) && abs(0) {
        DeviceClass::Joystick
    } else if key(0x145) && abs(0) {
        // BTN_TOOL_FINGER with absolute X: a touchpad
        DeviceClass::Touchpad
    } else if props(1) && abs(0) {
        DeviceClass::Touchscreen
    } else if key(0x140) && abs(0) {
        // BTN_TOOL_PEN with absolute X: a drawing tablet
        DeviceClass::Tablet
    } else if key(0x110) && (rel(0) || (abs(0) && abs(1) && !key(0x14a))) {
        // BTN_LEFT with relative motion, or with absolute X/Y and no BTN_TOUCH: udev's
        // input_id calls the absolute kind (virtual machines' tablets) a mouse too.
        DeviceClass::Mouse
    } else if (1..=88).filter(|k| key(*k)).count() >= 30 {
        DeviceClass::Keyboard
    } else {
        DeviceClass::Other
    }
}

/// The role of each input device in its group, and the index of the primary one.
fn roles(g: &Group, classes: &[(DeviceClass, Confidence)]) -> (Vec<NodeRole>, usize) {
    let main = |c: DeviceClass| matches!(c, DeviceClass::Gamepad | DeviceClass::Joystick);
    let has_main = classes.iter().any(|(c, _)| main(*c));
    let roles: Vec<NodeRole> = classes
        .iter()
        .map(|(c, _)| match c {
            DeviceClass::Sensor if g.inputs.len() > 1 => NodeRole::Motion,
            DeviceClass::Touchpad if has_main => NodeRole::Touchpad,
            DeviceClass::Other if g.inputs.len() > 1 => NodeRole::Keys,
            _ => NodeRole::Primary,
        })
        .collect();
    let rank = |c: DeviceClass| match c {
        DeviceClass::Gamepad => 0,
        DeviceClass::Joystick => 1,
        DeviceClass::Remote => 2,
        DeviceClass::Keyboard => 3,
        DeviceClass::Touchscreen | DeviceClass::Tablet => 4,
        DeviceClass::Touchpad | DeviceClass::Mouse => 5,
        DeviceClass::Sensor => 6,
        DeviceClass::Other => 7,
    };
    let primary = (0..classes.len())
        .min_by_key(|i| (rank(classes[*i].0), *i))
        .unwrap_or(0);
    (roles, primary)
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

/// Whether this is a Bluetooth device that BlueZ carries over uhid: Bluetooth LE always, classic
/// Bluetooth by default in recent versions (5.74 has it on, 5.72 off). It then sits under
/// `/sys/devices/virtual/misc/uhid/` like a program's virtual device.
fn bluez_uhid(g: &Group, d: &InputDev) -> bool {
    bluez_pattern(&g.key, d.ids[0], d.uniq.as_deref(), d.phys.as_deref())
}

/// How BlueZ creates such a device: bus type 5, the device's address in `uniq` and the adapter's in
/// `phys`. All of it is asked for, because a remapper's uhid pad can match a part: InputPlumber's
/// Bluetooth DualSense has bus type 5 and a made-up address in `uniq`, but an empty `phys`. The
/// kernel doesn't say who created a uhid device, so what follows from this is inferred.
fn bluez_pattern(key: &str, bus: Option<u16>, uniq: Option<&str>, phys: Option<&str>) -> bool {
    let (Some(uniq), Some(phys)) = (uniq, phys) else {
        return false;
    };
    key.starts_with("/sys/devices/virtual/misc/uhid/")
        && bus == Some(5)
        && is_address(uniq)
        && is_address(phys)
        && !uniq.eq_ignore_ascii_case(phys)
}

/// What stands for a Bluetooth device in its id: the hash of its address or serial. A capture's number stays
/// readable, so an id from a replay shows that it names the device within that capture only.
fn bluetooth_unit(uniq: &str) -> String {
    if crate::is_masked(uniq) || crate::is_masked_address(uniq) {
        return sanitize(&uniq.to_ascii_lowercase());
    }
    let h = inputcaps_model::redact::stable_hash(uniq);
    h["sha256:".len()..].to_string()
}

/// The stable id: where the device is, plus its ids; never a serial or an address in the clear.
fn device_id(g: &Group, d: &InputDev) -> String {
    let ids = format!(
        "{:04x}:{:04x}",
        d.ids[1].unwrap_or(0),
        d.ids[2].unwrap_or(0)
    );
    let rc = g
        .key
        .split('/')
        .find(|c| c.len() > 2 && c.starts_with("rc") && c[2..].chars().all(|x| x.is_ascii_digit()));
    let loc = if let Some(rc) = rc {
        format!("rc-{rc}")
    } else if bluez_uhid(g, d) {
        // The same id a pad gets through the kernel's HIDP, stable across reconnects.
        format!(
            "bluetooth-{}",
            bluetooth_unit(d.uniq.as_deref().unwrap_or(&g.key))
        )
    } else if g.key.starts_with("/sys/devices/virtual/") {
        format!("virtual-{}", g.inputs[0].name_in_class)
    } else if g.key.contains("/bluetooth/") || d.ids[0] == Some(5) {
        format!(
            "bluetooth-{}",
            bluetooth_unit(d.uniq.as_deref().unwrap_or(&g.key))
        )
    } else if let Some(u) = &g.usb {
        format!("usb-{}", last(u))
    } else if let Some((p, _)) = d.phys.as_deref().and_then(|p| p.rsplit_once('/')) {
        format!("platform-{}", sanitize(p))
    } else {
        let parent = g
            .key
            .rsplit_once("/input/")
            .map_or(g.key.as_str(), |(p, _)| p);
        format!("platform-{}", sanitize(last(parent)))
    };
    format!("input:{loc}/{ids}")
}

fn last(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn transport(g: &Group, d: &InputDev) -> Transport {
    if bluez_uhid(g, d) {
        Transport::Bluetooth
    } else if g.key.starts_with("/sys/devices/virtual/") && g.rc_protocols.is_none() {
        Transport::Virtual
    } else if let Some(p) = &g.rc_protocols {
        if p.contains("cec") {
            Transport::Cec
        } else {
            Transport::Infrared
        }
    } else if g.key.contains("/bluetooth/") || d.ids[0] == Some(5) {
        Transport::Bluetooth
    } else if g.usb.is_some() || d.ids[0] == Some(3) {
        Transport::Usb
    } else if d.ids[0] == Some(0x18) {
        Transport::I2c
    } else {
        Transport::Platform
    }
}

fn origin(g: &Group, d: &InputDev, at: u64) -> Origin {
    if bluez_uhid(g, d) {
        // A real device that BlueZ carries over uhid (transport says why, as inferred).
        Origin::Physical
    } else if g.key.starts_with("/sys/devices/virtual/misc/uhid/") {
        Origin::Virtual {
            via: VirtualVia::Uhid,
            creator: None,
        }
    } else if g.key.starts_with("/sys/devices/virtual/input/") {
        // Steam's virtual pad has Valve's vendor id and product 11ff.
        let steam = d.ids[1] == Some(0x28de) && d.ids[2] == Some(0x11ff);
        Origin::Virtual {
            via: VirtualVia::Uinput,
            creator: steam.then(|| {
                Value::inferred(
                    Remapper::SteamInput,
                    prov(
                        LayerKind::Remapper,
                        Source::derived("vendor 28de, product 11ff: Steam's virtual pad"),
                        at,
                    ),
                )
            }),
        }
    } else {
        Origin::Physical
    }
}

/// Access to a node: what the evdev dump says (a fixture, or a live read), else unknown.
fn access(dump: Option<&NodeDump>) -> Availability {
    match dump.map(|n| n.open.as_str()) {
        Some("ok") => Availability::Read,
        Some("permission_denied") => Availability::Unknown {
            reason: UnknownReason::PermissionDenied,
            detail: Some(
                "no read access to the node (no uaccess ACL, not in the input group)".into(),
            ),
        },
        Some("timeout") => Availability::Unknown {
            reason: UnknownReason::Timeout,
            detail: Some("the evdev layer's deadline passed before this node".into()),
        },
        Some("sandbox_denied") => Availability::Unknown {
            reason: UnknownReason::NotGranted,
            detail: Some(
                "file permissions allow reading but the sandbox refuses the open (a Snap plug is missing)"
                    .into(),
            ),
        },
        Some("not_visible") => Availability::Unknown {
            reason: UnknownReason::NotGranted,
            detail: Some("the sandbox hides /dev/input".into()),
        },
        Some(other) => Availability::Unknown {
            reason: UnknownReason::ReadError,
            detail: Some(other.to_string()),
        },
        None => Availability::Unknown {
            reason: UnknownReason::NotRequested,
            detail: Some("node not checked (outside the probe scope)".into()),
        },
    }
}

fn capabilities(d: &InputDev, dump: Option<&NodeDump>, at: u64) -> Value<EvdevCapabilities> {
    let (Some(evb), Some(key)) = (&d.ev, &d.key) else {
        return Value::unknown(
            UnknownReason::ReadError,
            Some("capabilities not readable".into()),
        );
    };
    let empty = Bitmap::default();
    let abs = d.abs.as_ref().unwrap_or(&empty);
    let mut caps = EvdevCapabilities {
        event_types: ev::names(evb, ev::event_type_name),
        keys: key.count(),
        abs_axes: ev::names(abs, ev::abs_name),
        rel_axes: ev::names(d.rel.as_ref().unwrap_or(&empty), ev::rel_name),
        ff_effects: ev::names(d.ff.as_ref().unwrap_or(&empty), ev::ff_name),
        properties: ev::names(d.props.as_ref().unwrap_or(&empty), ev::prop_name),
        abs_info: vec![],
        repeat: None,
    };
    if let Some(n) = dump {
        caps.abs_info = n
            .abs
            .iter()
            .map(|(code, [min, max, fuzz, flat, res])| AbsInfo {
                axis: ev::abs_name(*code)
                    .map_or_else(|| format!("CODE_0x{code:02x}"), String::from),
                min: *min,
                max: *max,
                fuzz: *fuzz,
                flat: *flat,
                resolution: *res,
            })
            .collect();
        caps.repeat = n.repeat.map(|[delay_ms, period_ms]| KeyRepeat {
            delay_ms,
            period_ms,
        });
    }
    Value::measured(
        caps,
        file(LayerKind::Nodes, format!("{}/capabilities", d.sys), at),
    )
}

/// What the evdev layer should read for one input device: its event node, axes and repeat.
pub(crate) fn evdev_request(d: &InputDev) -> Option<(String, Vec<u32>, bool)> {
    let node = d.nodes.iter().find(|n| n.kind == "event")?;
    let axes = d
        .abs
        .as_ref()
        .map(|b| b.bits().collect())
        .unwrap_or_default();
    let repeat = d.ev.as_ref().is_some_and(|b| b.has(0x14));
    Some((node.path.clone(), axes, repeat))
}

/// The groups whose device is in scope (by class and id), in the order [`devices`] builds them.
pub(crate) fn scoped_groups<'a>(
    en: &'a Enumeration,
    scope: &ProbeScope,
) -> Vec<(&'a Group, DeviceId)> {
    let mut ids: Vec<String> = vec![];
    let mut out = vec![];
    for g in &en.groups {
        let (class, _, id) = head(g, &ids);
        ids.push(id.clone());
        let id = DeviceId(id);
        if scope.includes_device(class, &id) {
            out.push((g, id));
        }
    }
    out
}

/// What a previous snapshot read from a node, as a dump entry (so a re-probe needn't open it
/// again). `None` when it read nothing usable.
pub(crate) fn reuse(node: &Node) -> Option<NodeDump> {
    if node.access != Availability::Read {
        return None;
    }
    let mut n = NodeDump {
        open: "ok".into(),
        ..NodeDump::default()
    };
    if let Some(Value::Known { value: caps, .. }) = &node.capabilities {
        for a in &caps.abs_info {
            let code = (0..0x40u32).find(|c| ev::abs_name(*c) == Some(a.axis.as_str()))?;
            n.abs
                .insert(code, [a.min, a.max, a.fuzz, a.flat, a.resolution]);
        }
        n.repeat = caps.repeat.map(|r| [r.delay_ms, r.period_ms]);
    } else if node.kind == NodeKind::Evdev {
        return None;
    }
    Some(n)
}

/// A group's class, how sure it is, and its id (made unique against `taken`).
fn head(g: &Group, taken: &[String]) -> (DeviceClass, Confidence, String) {
    let classes: Vec<_> = g.inputs.iter().map(|d| input_class(d, g)).collect();
    let (_, primary) = roles(g, &classes);
    let mut id = device_id(g, &g.inputs[primary]);
    if taken.contains(&id) {
        let n = taken.iter().filter(|x| x.starts_with(&id)).count() + 1;
        id = format!("{id}#{n}");
    }
    (classes[primary].0, classes[primary].1, id)
}

/// Builds the devices in scope.
pub(crate) fn devices(
    root: &SystemRoot,
    en: &Enumeration,
    scope: &ProbeScope,
    dump: &EvdevDump,
    ctx: &depth::Context,
    at: u64,
) -> Vec<Device> {
    let layer = |l| scope.layers.includes(&l);
    let field = |f| scope.fields.includes(&f);
    let mut out: Vec<Device> = vec![];
    let mut taken: Vec<String> = vec![];
    for g in &en.groups {
        let classes: Vec<_> = g.inputs.iter().map(|d| input_class(d, g)).collect();
        let (roles, primary) = roles(g, &classes);
        let d = &g.inputs[primary];
        let (class, class_conf, id) = head(g, &taken);
        taken.push(id.clone());
        let id = DeviceId(id);
        if !scope.includes_device(class, &id) {
            continue;
        }
        let class_prov = match class_conf {
            Confidence::Measured => prov(
                LayerKind::Device,
                Source::UdevProperty {
                    syspath: d.sys.clone(),
                    key: "ID_INPUT_*".into(),
                },
                at,
            ),
            Confidence::Inferred => prov(
                LayerKind::Device,
                Source::derived("capability bits (udev database not readable)"),
                at,
            ),
        };
        let idv = |i: usize, a: &str| match d.ids[i] {
            Some(v) => Value::measured(v, file(LayerKind::Device, format!("{}/id/{a}", d.sys), at)),
            None => Value::unknown(UnknownReason::ReadError, None),
        };
        let identity = DeviceIdentity {
            bustype: idv(0, "bustype"),
            vendor: idv(1, "vendor"),
            product: idv(2, "product"),
            version: idv(3, "version"),
            name: match &d.name {
                Some(n) => Value::measured(
                    DeviceName::Plain(n.clone()),
                    file(LayerKind::Device, format!("{}/name", d.sys), at),
                ),
                None => Value::unknown(UnknownReason::ReadError, None),
            },
            uniq: d.uniq.as_ref().map(|u| {
                let mac = u.len() == 17 && u.chars().filter(|c| *c == ':').count() == 5;
                if mac {
                    crate::address(u)
                } else {
                    crate::serial(u)
                }
            }),
            sdl_guid: None,
        };
        let controller = matches!(class, DeviceClass::Gamepad | DeviceClass::Joystick);
        // SDL computes a GUID for joysticks (pads included) only.
        let guid = controller.then(|| depth::guid(d)).flatten();
        let mut identity = identity;
        if field(FieldGroup::Identity) {
            identity.sdl_guid = guid.map(|g| g.to_string());
        }
        let quirks = if (layer(LayerKind::KernelDriver) && field(FieldGroup::Driver))
            || (layer(LayerKind::Device) && field(FieldGroup::Keyboard))
        {
            depth::applied(ctx, g, d)
        } else {
            vec![]
        };
        let specific = depth::specific_driver(&quirks).map(str::to_string);
        let transport_v = if bluez_uhid(g, d) {
            Value::inferred(
                transport(g, d),
                prov(
                    LayerKind::Transport,
                    Source::derived(
                        "uhid device with bus type 5, the device's address in uniq and the \
                         adapter's in phys: how BlueZ creates a Bluetooth input device",
                    ),
                    at,
                ),
            )
        } else {
            Value::measured(
                transport(g, d),
                file(LayerKind::Transport, g.key.clone(), at),
            )
        };
        let nodes = if layer(LayerKind::Nodes) && field(FieldGroup::Nodes) {
            g.inputs
                .iter()
                .zip(&roles)
                .flat_map(|(inp, role)| inp.nodes.iter().map(move |n| (inp, role, n)))
                .map(|(inp, role, n)| {
                    let dn = dump.nodes.get(&n.path);
                    let kind = match n.kind.as_str() {
                        "event" => NodeKind::Evdev,
                        _ => NodeKind::Joystick,
                    };
                    Node {
                        kind,
                        path: n.path.clone(),
                        role: *role,
                        access: access(dn),
                        capabilities: (n.kind == "event" && field(FieldGroup::Capabilities))
                            .then(|| capabilities(inp, dn, at)),
                    }
                })
                .filter(|n| n.kind == NodeKind::Evdev || n.path.contains("/js"))
                .collect()
        } else {
            vec![]
        };
        let driver = (layer(LayerKind::KernelDriver) && field(FieldGroup::Driver)).then(|| {
            match &g.driver {
                Some(name) => Value::measured(
                    DriverInfo {
                        name: name.clone(),
                        module: None,
                        version: None,
                        // A fallback when the quirk pack names another driver for this id; a
                        // specific driver otherwise; unknown for hid-generic on an id the pack
                        // doesn't know.
                        // A fallback is hid-generic on an id the pack names a driver for; any
                        // other driver is a specific one (perhaps not the pack's, e.g. hid-sony
                        // before 6.2); hid-generic on an unknown id is unknown.
                        fallback: if name == "hid-generic" {
                            specific.as_ref().map(|_| true)
                        } else {
                            Some(false)
                        },
                    },
                    file(LayerKind::KernelDriver, format!("{}/driver", g.key), at),
                ),
                None => Value::unknown(
                    UnknownReason::NotExposed,
                    Some("no driver bound (a virtual device)".into()),
                ),
            }
        });
        let mut correlation = vec![];
        if field(FieldGroup::Identity) {
            correlation.push(CorrelationKey {
                id: CorrelationId::Sysfs {
                    path: g.key.clone(),
                },
                confidence: Confidence::Measured,
            });
            if let Some(h) = &g.hid {
                correlation.push(CorrelationKey {
                    id: CorrelationId::Hid {
                        name: h.rsplit('/').next().unwrap_or(h).to_string(),
                    },
                    confidence: Confidence::Measured,
                });
            }
            if let Some(u) = &g.usb {
                correlation.push(CorrelationKey {
                    id: CorrelationId::Usb {
                        port: u.rsplit('/').next().unwrap_or(u).to_string(),
                    },
                    confidence: Confidence::Measured,
                });
            }
            if let Some(u) = d.uniq.as_ref().filter(|_| d.ids[0] == Some(5)) {
                correlation.push(CorrelationKey {
                    id: CorrelationId::Bluetooth {
                        address: crate::address(u),
                    },
                    confidence: Confidence::Measured,
                });
            }
        }
        let nodes_avail = if !layer(LayerKind::Nodes) {
            None
        } else if nodes.iter().all(|n: &Node| n.access == Availability::Read) {
            Some(Availability::Read)
        } else {
            Some(Availability::Partial)
        };
        let mut layers = vec![];
        for l in LayerKind::ALL.iter().copied().filter(|l| layer(*l)) {
            let availability = match l {
                LayerKind::Device | LayerKind::Transport => Availability::Read,
                LayerKind::KernelDriver => Availability::Read,
                LayerKind::Nodes => nodes_avail.clone().unwrap_or(Availability::Read),
                LayerKind::Seat => {
                    if en.udev_readable {
                        Availability::Read
                    } else {
                        Availability::Partial
                    }
                }
                LayerKind::Mapping if controller && field(FieldGroup::Mapping) => {
                    Availability::Read
                }
                LayerKind::Mapping if controller => Availability::Unknown {
                    reason: UnknownReason::NotRequested,
                    detail: Some("the mapping field group isn't in scope".into()),
                },
                LayerKind::Mapping => Availability::Unknown {
                    reason: UnknownReason::NotExposed,
                    detail: Some("SDL maps joysticks and gamepads only".into()),
                },
                // Set by the remapper layer (remappers::link) once every device is assembled.
                LayerKind::Remapper => Availability::Unknown {
                    reason: UnknownReason::NotRequested,
                    detail: None,
                },
                LayerKind::Environment => continue,
            };
            layers.push(LayerState {
                layer: l,
                availability,
            });
        }
        out.push(Device {
            id,
            class: Value::Known {
                value: class,
                confidence: class_conf,
                provenance: class_prov,
            },
            other_classes: vec![],
            origin: origin(g, d, at),
            identity,
            transport: transport_v,
            nodes,
            driver,
            hid: (layer(LayerKind::Device) && field(FieldGroup::Capabilities))
                .then(|| depth::hid_descriptor(root, g, at))
                .flatten(),
            mapping: (controller && layer(LayerKind::Mapping) && field(FieldGroup::Mapping))
                .then(|| depth::mapping(ctx, d, guid, at)),
            leds: (layer(LayerKind::Device) && field(FieldGroup::Leds))
                .then(|| depth::leds(root, g, at))
                .flatten(),
            battery: (layer(LayerKind::Device) && field(FieldGroup::Battery))
                .then(|| depth::battery(root, g, at))
                .flatten(),
            link: (layer(LayerKind::Transport) && field(FieldGroup::Link))
                .then(|| depth::link(root, g, d.ids[0], at))
                .flatten(),
            keyboard: (class == DeviceClass::Keyboard
                && layer(LayerKind::Device)
                && field(FieldGroup::Keyboard))
            .then(|| inputcaps_model::KeyboardInfo {
                layout: ctx
                    .layout
                    .clone()
                    .unwrap_or_else(|| Value::unknown(UnknownReason::NotRequested, None)),
                analogue_switches: depth::analogue(&quirks, at),
            }),
            ir: (layer(LayerKind::KernelDriver) && field(FieldGroup::Remotes))
                .then(|| crate::remotes::ir(root, g, at))
                .flatten(),
            drift: None,
            quirks: if field(FieldGroup::Identity) {
                quirks
            } else {
                vec![]
            },
            shadow_of: None,
            correlation,
            layers,
            paths: vec![],
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::{bluetooth_unit, bluez_pattern};

    const UHID: &str = "/sys/devices/virtual/misc/uhid/0005:054C:0CE6.0007";
    const PAD: Option<&str> = Some("00:00:5E:00:53:21");
    const ADAPTER: Option<&str> = Some("00:00:5e:00:53:01");

    #[test]
    fn a_replayed_bluetooth_device_shows_the_captures_number() {
        assert_eq!(bluetooth_unit("00:00:5E:00:53:01"), "00-00-5e-00-53-01");
        assert_eq!(bluetooth_unit("redacted-serial-2"), "redacted-serial-2");
        // A device of this computer keeps the id it had.
        for real in ["AA:BB:CC:00:00:01", "ABC123"] {
            let hash = inputcaps_model::redact::stable_hash(real);
            assert_eq!(format!("sha256:{}", bluetooth_unit(real)), hash);
        }
    }

    #[test]
    fn bluez_devices_match_the_whole_pattern() {
        assert!(bluez_pattern(UHID, Some(5), PAD, ADAPTER));
    }

    #[test]
    fn other_uhid_devices_stay_virtual() {
        // InputPlumber's Bluetooth DualSense: a made-up address in uniq, an empty phys.
        assert!(!bluez_pattern(
            UHID,
            Some(5),
            Some("00:00:5E:00:53:31"),
            None
        ));
        // The same address twice, a phys that is no address, a pad that claims USB, a serial.
        assert!(!bluez_pattern(
            UHID,
            Some(5),
            PAD,
            Some("00:00:5e:00:53:21")
        ));
        assert!(!bluez_pattern(
            UHID,
            Some(5),
            PAD,
            Some("usb-0000:00:14.0-1/input0")
        ));
        assert!(!bluez_pattern(UHID, Some(3), PAD, ADAPTER));
        assert!(!bluez_pattern(UHID, Some(5), Some("ABC123"), ADAPTER));
        // Only uhid devices: a uinput one is always a program's.
        assert!(!bluez_pattern(
            "/sys/devices/virtual/input/input9",
            Some(5),
            PAD,
            ADAPTER
        ));
    }
}

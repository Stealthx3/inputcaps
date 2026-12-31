// SPDX-License-Identifier: LGPL-2.1-or-later
//! Devices in snapshots on Windows, from Raw Input's facts (PLAN 7.4, part 1).
//!
//! One physical unit shows up in Raw Input as several interfaces (a pad's HID collection, a
//! keyboard's keys and its media keys). Plug and Play puts a unit's interfaces in one container,
//! so the container id groups them into one [`Device`]. Parts of the computer itself share the
//! null container; those are grouped by their outermost device instead.
//!
//! Raw Input makes the devices. XInput and Windows.Gaming.Input don't make devices of their own:
//! they show up in a device's input paths (PLAN 7.4, part 2), one per API that can reach it. XInput
//! names no ids, so its slot is told only when one Xbox-style unit and one connected slot leave no
//! doubt; Windows.Gaming.Input is matched by vendor and product id, so units of the same model are
//! told apart only by count.
//!
//! Built on every system from the facts, so it is tested everywhere; the reads are in `live`.

use inputcaps_model::redact::stable_hash;
use inputcaps_model::{
    AppApi, Availability, Battery, Confidence, CorrelationId, CorrelationKey, Device, DeviceClass,
    DeviceId, DeviceIdentity, DeviceName, DriverInfo, FieldGroup, HidDescriptor, HidReport,
    HidReportKind, Hop, InputPath, LayerKind, LayerState, Origin, ProbeScope, Provenance,
    Sensitive, SensitiveKind, Source, Transport, UnknownReason, Value, VirtualVia,
};

use super::{
    Answer, GameInputAnswer, GamingInputFacts, HidCaps, NULL_CONTAINER, RawDevice, RawKind,
    XInputFacts, hex4, software_enumerator,
};

/// What the controller APIs answered, when they were asked (only for a pad's paths and battery).
#[derive(Debug, Clone, Copy, Default)]
pub struct ControllerApis<'a> {
    /// XInput's slots.
    pub xinput: Option<&'a Answer<XInputFacts>>,
    /// Windows.Gaming.Input's controllers.
    pub gaming_input: Option<&'a Answer<GamingInputFacts>>,
    /// GameInput's controllers, or why it wasn't asked.
    pub gameinput: Option<&'a GameInputAnswer>,
}

/// Whether the controller APIs are worth asking: paths are in scope and Raw Input lists a pad or
/// joystick. Windows.Gaming.Input takes up to two seconds to answer, so it isn't asked otherwise.
pub fn wants_controller_apis(raw: &[RawDevice], scope: &ProbeScope) -> bool {
    scope.fields.includes(&FieldGroup::Paths)
        && raw.iter().any(|d| {
            matches!(
                interface_class(d),
                DeviceClass::Gamepad | DeviceClass::Joystick
            )
        })
}

/// Whether XInput is worth asking: a unit has an XInput interface, and its paths or its battery are
/// in scope. XInput answers at once, so a battery alone doesn't wait for Windows.Gaming.Input.
pub fn wants_xinput(raw: &[RawDevice], scope: &ProbeScope) -> bool {
    wants_controller_apis(raw, scope)
        || (scope.layers.includes(&LayerKind::Device)
            && scope.fields.includes(&FieldGroup::Battery)
            && raw.iter().any(|d| d.xinput_interface))
}

fn transport_label(t: Option<&Transport>) -> String {
    match t {
        Some(Transport::Usb) => "usb".into(),
        Some(Transport::Bluetooth) => "bluetooth".into(),
        Some(Transport::Dongle) => "dongle".into(),
        Some(Transport::I2c) => "i2c".into(),
        Some(Transport::Platform) => "platform".into(),
        Some(Transport::Infrared) => "infrared".into(),
        Some(Transport::Cec) => "cec".into(),
        Some(Transport::Virtual) => "virtual".into(),
        Some(Transport::Other(o)) => o.clone(),
        None => "transport".into(),
    }
}

fn not_exposed(detail: String) -> Availability {
    Availability::Unknown {
        reason: UnknownReason::NotExposed,
        detail: Some(detail),
    }
}

/// One unit, as the paths need to see every unit (not only those in scope).
struct Unit {
    ids: Option<(u16, u16)>,
    container: Option<String>,
    xinput: bool,
}

/// XInput's reach for an Xbox-style unit, and the hop's label.
fn xinput_reach(apis: &ControllerApis, units: &[Unit]) -> (Availability, String) {
    let label = "XInput".to_string();
    let facts = match apis.xinput {
        None => {
            return (
                Availability::Unknown {
                    reason: UnknownReason::NotRequested,
                    detail: Some("XInput wasn't asked".into()),
                },
                label,
            );
        }
        Some(Answer::Unavailable { detail }) => {
            return (
                Availability::Unknown {
                    reason: UnknownReason::ReadError,
                    detail: Some(detail.clone()),
                },
                label,
            );
        }
        Some(Answer::Read { facts }) => facts,
    };
    let slots: Vec<u32> = facts
        .slots
        .iter()
        .filter(|s| s.connected)
        .map(|s| s.slot)
        .collect();
    let units = units.iter().filter(|u| u.xinput).count();
    match (units, slots.len()) {
        (_, 0) => (
            not_exposed(
                "no XInput slot is connected, though the unit has an XInput interface".into(),
            ),
            label,
        ),
        (1, 1) => (Availability::Read, format!("XInput slot {}", slots[0])),
        (u, s) if u <= s => {
            let list: Vec<String> = slots.iter().map(u32::to_string).collect();
            (
                Availability::Read,
                format!(
                    "XInput, one of slots {} (XInput names no ids)",
                    list.join(", ")
                ),
            )
        }
        (u, s) => (
            not_exposed(format!(
                "{u} Xbox-style units and {s} connected XInput slots (XInput has four): which ones \
                 reach the app can't be told"
            )),
            label,
        ),
    }
}

/// Windows.Gaming.Input's reach for a unit, matched by vendor and product id, and the hop's label.
fn gaming_reach(
    apis: &ControllerApis,
    units: &[Unit],
    ids: Option<(u16, u16)>,
) -> (Availability, String) {
    let label = "Windows.Gaming.Input".to_string();
    let facts = match apis.gaming_input {
        None => {
            return (
                Availability::Unknown {
                    reason: UnknownReason::NotRequested,
                    detail: Some("Windows.Gaming.Input wasn't asked".into()),
                },
                label,
            );
        }
        Some(Answer::Unavailable { detail }) => {
            return (
                Availability::Unknown {
                    reason: UnknownReason::ReadError,
                    detail: Some(detail.clone()),
                },
                label,
            );
        }
        Some(Answer::Read { facts }) => facts,
    };
    let Some((v, p)) = ids else {
        return (
            not_exposed("the unit has no vendor and product id to match".into()),
            label,
        );
    };
    let (vh, ph) = (hex4(v), hex4(p));
    let seen: Vec<_> = facts
        .controllers
        .iter()
        .filter(|c| {
            c.vendor_id.as_deref() == Some(vh.as_str())
                && c.product_id.as_deref() == Some(ph.as_str())
        })
        .collect();
    let same_model = units.iter().filter(|u| u.ids == Some((v, p))).count();
    if facts.cut_short && seen.len() < same_model {
        return (
            Availability::Unknown {
                reason: UnknownReason::Timeout,
                detail: Some(format!(
                    "Windows.Gaming.Input's list hadn't settled at the probe's deadline ({} ms); \
                     it can take up to 2 s (the GamingInput backend's deadline)",
                    facts.watched_ms
                )),
            },
            label,
        );
    }
    match seen.len() {
        0 => (
            not_exposed(format!(
                "Windows.Gaming.Input listed no controller {vh}:{ph} in {} ms",
                facts.watched_ms
            )),
            label,
        ),
        // The controller's display name stays out of the label: labels are plain text, and a
        // user can rename a Bluetooth pad (a personal name, as Linux's aliases).
        n if n >= same_model => (Availability::Read, label),
        n => (
            not_exposed(format!(
                "Windows.Gaming.Input listed {n} of the {same_model} units {vh}:{ph}; which ones \
                 can't be told"
            )),
            label,
        ),
    }
}

/// GameInput's reach for a unit, matched by container id and, where GameInput names a container no
/// unit has, by vendor and product id; and the hop's label.
fn gameinput_reach(apis: &ControllerApis, units: &[Unit], unit: &Unit) -> (Availability, String) {
    let mut label = "GameInput".to_string();
    let unknown = |reason, detail: String| Availability::Unknown {
        reason,
        detail: Some(detail),
    };
    // What an app should know before it brings a runtime.
    let terms = "loading GameInput may start its service, and whoever ships it answers for \
                 Microsoft's licence terms";
    let list = match apis.gameinput {
        Some(GameInputAnswer::Read { controllers }) => controllers,
        other => {
            let a = match other {
                None | Some(GameInputAnswer::Read { .. }) => {
                    unknown(UnknownReason::NotRequested, "GameInput wasn't asked".into())
                }
                Some(GameInputAnswer::Off) => unknown(
                    UnknownReason::NotRequested,
                    format!("the app turned GameInput off for this probe ({terms})"),
                ),
                Some(GameInputAnswer::NotBrought { detail }) => {
                    unknown(UnknownReason::LibraryMissing, format!("{detail} ({terms})"))
                }
                Some(GameInputAnswer::TooOld { detail }) => unknown(
                    UnknownReason::NotExposed,
                    format!("GameInput's runtime is too old for version 3 of its API: {detail}"),
                ),
                Some(GameInputAnswer::TimedOut { detail }) => {
                    unknown(UnknownReason::Timeout, detail.clone())
                }
                Some(GameInputAnswer::Failed { detail }) => {
                    unknown(UnknownReason::ReadError, detail.clone())
                }
            };
            return (a, label);
        }
    };
    let listed = |u: &Unit| {
        u.container
            .as_ref()
            .is_some_and(|c| list.iter().any(|g| g.container_id == *c))
    };
    if listed(unit) {
        return (Availability::Read, label);
    }
    let Some((v, p)) = unit.ids else {
        return (
            not_exposed(
                "GameInput lists no controller in the unit's container, and the unit has no \
                         vendor and product id to match"
                    .into(),
            ),
            label,
        );
    };
    // Controllers of this model that belong to no unit's container, for units not found by theirs.
    let loose = list
        .iter()
        .filter(|g| (g.vendor_id, g.product_id) == (v, p))
        .filter(|g| {
            !units
                .iter()
                .any(|u| u.container.as_deref() == Some(g.container_id.as_str()))
        })
        .count();
    let open = units
        .iter()
        .filter(|u| u.ids == unit.ids && !listed(u))
        .count();
    // Nameless ones could be any unit.
    let nameless = list
        .iter()
        .filter(|g| (g.vendor_id, g.product_id) == (0, 0))
        .count();
    let a = if loose == 0 && nameless > 0 {
        not_exposed(format!(
            "GameInput gave no vendor and product id for {nameless} of its controllers, so whether \
             it lists {}:{} can't be told",
            hex4(v),
            hex4(p)
        ))
    } else if loose == 0 {
        not_exposed(format!(
            "GameInput listed no controller {}:{}",
            hex4(v),
            hex4(p)
        ))
    } else if loose >= open {
        // Weaker than a match by container, so the hop says it.
        label = format!("GameInput (matched by model and count: {loose} listed, {open} present)");
        Availability::Read
    } else {
        not_exposed(format!(
            "GameInput listed {loose} of the {open} units {}:{}; which ones can't be told",
            hex4(v),
            hex4(p)
        ))
    };
    (a, label)
}

/// A device's paths: Raw Input for every device; for a pad or joystick also XInput (Xbox-style
/// units only), Windows.Gaming.Input and GameInput. Hops: the transport, then the API.
fn paths(
    d: &Device,
    unit: &Unit,
    units: &[Unit],
    apis: &ControllerApis,
    scope: &ProbeScope,
) -> Vec<InputPath> {
    let transport_hop = Hop {
        layer: LayerKind::Transport,
        label: transport_label(d.transport.known()),
        availability: d
            .layers
            .iter()
            .find(|l| l.layer == LayerKind::Transport)
            .map_or(Availability::Partial, |l| l.availability.clone()),
        losses: vec![],
    };
    let path = |app_api, (reaches_app, label): (Availability, String)| InputPath {
        app_api,
        hops: vec![
            transport_hop.clone(),
            Hop {
                layer: LayerKind::Device,
                label,
                availability: reaches_app.clone(),
                losses: vec![],
            },
        ],
        reaches_app,
        duplicates: vec![],
    };
    let pad = matches!(
        d.class.known(),
        Some(DeviceClass::Gamepad | DeviceClass::Joystick)
    );
    let mut out = vec![];
    if scope.app_apis.includes(&AppApi::RawInput) {
        out.push(path(
            AppApi::RawInput,
            (Availability::Read, "Raw Input".into()),
        ));
    }
    if pad && unit.xinput && scope.app_apis.includes(&AppApi::XInput) {
        out.push(path(AppApi::XInput, xinput_reach(apis, units)));
    }
    if pad && scope.app_apis.includes(&AppApi::GamingInput) {
        out.push(path(
            AppApi::GamingInput,
            gaming_reach(apis, units, unit.ids),
        ));
    }
    if pad && scope.app_apis.includes(&AppApi::GameInput) {
        out.push(path(AppApi::GameInput, gameinput_reach(apis, units, unit)));
    }
    out
}

/// The layers a Windows device answers itself; the rest say why they aren't read.
fn layer_state(
    layer: LayerKind,
    transport_known: bool,
    partial: bool,
    driver: &Value<DriverInfo>,
) -> Option<Availability> {
    let not_yet = |what: &str| Availability::Unknown {
        reason: UnknownReason::NotImplemented,
        detail: Some(format!("{what} isn't read on Windows yet")),
    };
    Some(match layer {
        // A failed read leaves the reason and code in the device's unknown fields.
        LayerKind::Device | LayerKind::Transport if partial => Availability::Partial,
        LayerKind::Device => Availability::Read,
        LayerKind::Transport if transport_known => Availability::Read,
        LayerKind::Transport => Availability::Partial,
        // The field's own reason, so the two always say the same.
        LayerKind::KernelDriver => match driver {
            Value::Known { .. } => Availability::Read,
            Value::Unknown { reason, detail } => Availability::Unknown {
                reason: *reason,
                detail: detail.clone(),
            },
        },
        LayerKind::Nodes => Availability::Unknown {
            reason: UnknownReason::NotExposed,
            detail: Some("Windows has no device nodes; each API reaches the device itself".into()),
        },
        LayerKind::Mapping => not_yet("the controller mapping"),
        LayerKind::Seat => Availability::Unknown {
            reason: UnknownReason::NotExposed,
            detail: Some("seats are Linux's".into()),
        },
        LayerKind::Remapper => not_yet("the remapper layer"),
        LayerKind::Environment => return None,
    })
}

/// What one interface says its device is, from the HID usage of its top-level collection, the
/// Raw Input kind, or the `IG_` mark of an XInput controller.
fn interface_class(d: &RawDevice) -> DeviceClass {
    if d.xinput_interface {
        return DeviceClass::Gamepad;
    }
    match d.kind {
        RawKind::Keyboard => return DeviceClass::Keyboard,
        RawKind::Mouse => return DeviceClass::Mouse,
        RawKind::Hid => {}
    }
    match (d.usage_page, d.usage) {
        (Some(0x01), Some(0x05)) => DeviceClass::Gamepad,
        (Some(0x01), Some(0x04 | 0x08)) => DeviceClass::Joystick,
        (Some(0x01), Some(0x06 | 0x07)) => DeviceClass::Keyboard,
        (Some(0x01), Some(0x02)) => DeviceClass::Mouse,
        (Some(0x0d), Some(0x04)) => DeviceClass::Touchscreen,
        (Some(0x0d), Some(0x05)) => DeviceClass::Touchpad,
        (Some(0x0d), Some(0x01 | 0x02)) => DeviceClass::Tablet,
        _ => DeviceClass::Other,
    }
}

/// Which interface decides the device's class when they differ: a keyboard's media keys don't
/// make it "other", and a pad that also shows a mouse interface stays a pad.
const PRIORITY: [DeviceClass; 8] = [
    DeviceClass::Gamepad,
    DeviceClass::Joystick,
    DeviceClass::Touchscreen,
    DeviceClass::Touchpad,
    DeviceClass::Tablet,
    DeviceClass::Keyboard,
    DeviceClass::Mouse,
    DeviceClass::Other,
];

/// How the unit reaches the computer, from its outermost enumerator.
fn transport(enumerator: Option<&str>, bluetooth: bool) -> Option<Transport> {
    if bluetooth {
        return Some(Transport::Bluetooth);
    }
    Some(match enumerator?.to_ascii_uppercase().as_str() {
        "USB" => Transport::Usb,
        "BTHENUM" | "BTHLEDEVICE" | "BTHLE" => Transport::Bluetooth,
        "ACPI" | "ACPI_HAL" => Transport::Platform,
        "ROOT" | "SWD" => Transport::Virtual,
        other => Transport::Other(other.to_ascii_lowercase()),
    })
}

/// The key that groups an interface with the others of its unit, and the id's location part.
fn unit_key(d: &RawDevice) -> String {
    let pnp = d.pnp.as_ref();
    match pnp.and_then(|p| p.container_id.as_deref()) {
        // A capture's number, which names the unit within that capture only.
        Some(c) if crate::is_masked(c) => format!("win-{c}"),
        // The container id stands for the unit like a serial, so ids carry its hash only.
        Some(c) if c != NULL_CONTAINER => {
            format!("win-{}", stable_hash(c).trim_start_matches("sha256:"))
        }
        _ => match pnp.and_then(|p| p.unit_hash.as_deref()) {
            Some(h) => format!("win-unit-{}", h.trim_start_matches("sha256:")),
            // Nothing in Plug and Play: the interface on its own (never merged with another).
            None => {
                let h = stable_hash(d.interface.as_deref().unwrap_or("?"));
                format!("win-if-{}", h.trim_start_matches("sha256:"))
            }
        },
    }
}

fn hex(s: Option<&str>) -> Option<u16> {
    u16::from_str_radix(s?, 16).ok()
}

/// An Xbox-style unit's battery, from XInput. XInput names no ids, so a slot's battery is this
/// unit's only when there is one such unit and one connected slot, and even then that is inferred.
/// `None` when the slot has no battery (a cabled pad), as on Linux; a failed call is unknown.
fn xinput_battery_of(
    apis: &ControllerApis,
    units: &[Unit],
    provenance: Provenance,
) -> Option<Value<Battery>> {
    let facts = match apis.xinput? {
        Answer::Read { facts } => facts,
        Answer::Unavailable { detail } => {
            return Some(Value::unknown(
                UnknownReason::ReadError,
                Some(detail.clone()),
            ));
        }
    };
    let xbox = units.iter().filter(|u| u.xinput).count();
    let slots: Vec<_> = facts.slots.iter().filter(|s| s.connected).collect();
    let slot = match (xbox, slots.as_slice()) {
        (1, [slot]) => slot,
        (_, []) => {
            return Some(Value::unknown(
                UnknownReason::NotExposed,
                Some("no XInput slot is connected for this unit".to_string()),
            ));
        }
        (u, s) => {
            return Some(Value::unknown(
                UnknownReason::NotExposed,
                Some(format!(
                    "{u} Xbox-style units and {} connected XInput slots: XInput names no ids, so \
                     whose battery is whose can't be told",
                    s.len()
                )),
            ));
        }
    };
    let pad = slot.controller.as_ref()?;
    if let Some(e) = &pad.battery_error {
        return Some(Value::unknown(UnknownReason::ReadError, Some(e.clone())));
    }
    let Some(b) = &pad.battery else {
        // A cabled pad has none. A wireless one runs on something, whatever XInput says.
        return pad.wireless.then(|| {
            Value::unknown(
                UnknownReason::NotExposed,
                Some("XInput names no battery for this wireless pad".to_string()),
            )
        });
    };
    if b.kind == "wired" {
        return None;
    }
    // The kernel's words, so a level means the same on both systems (and to the rules).
    let level = match b.level.as_deref() {
        Some("empty") => "Critical",
        Some("low") => "Low",
        Some("medium") => "Normal",
        Some("full") => "Full",
        _ => {
            return Some(Value::unknown(
                UnknownReason::NotExposed,
                Some("XInput knows the pad has a battery, but not its level".to_string()),
            ));
        }
    };
    Some(Value::inferred(
        Battery {
            capacity_percent: None,
            capacity_level: Some(level.to_string()),
            status: None,
            present: Some(true),
        },
        provenance,
    ))
}

/// A unit's HID summary from its collections' capabilities, in Linux's terms. Windows gives one
/// size per report kind, so with several report ids of one kind each gets that largest size and
/// the summary is inferred; with one report per kind it is what the device declares.
fn hid_descriptor(caps: &[&HidCaps], provenance: Provenance) -> Value<HidDescriptor> {
    let mut reports = vec![];
    let mut several = false;
    for c in caps {
        for (kind, bytes, ids) in [
            (HidReportKind::Input, c.input_bytes, &c.input_ids),
            (HidReportKind::Output, c.output_bytes, &c.output_ids),
            (HidReportKind::Feature, c.feature_bytes, &c.feature_ids),
        ] {
            if bytes == 0 {
                continue;
            }
            several |= ids.len() > 1;
            // The length counts the report id byte, used or not.
            let payload = u32::from(bytes).saturating_sub(1);
            let ids: Vec<u8> = if ids.is_empty() { vec![0] } else { ids.clone() };
            for id in ids {
                let r = HidReport {
                    kind,
                    id,
                    bytes: payload,
                };
                if !reports.contains(&r) {
                    reports.push(r);
                }
            }
        }
    }
    let summary = HidDescriptor {
        applications: caps
            .iter()
            .map(|c| {
                inputcaps_parse::hid::application_name(&inputcaps_parse::hid::Application {
                    usage_page: c.usage_page,
                    usage: c.usage,
                })
                .to_string()
            })
            .collect(),
        reports,
        vendor_defined: caps.iter().any(|c| c.vendor_defined),
    };
    if several {
        Value::inferred(summary, provenance)
    } else {
        Value::measured(summary, provenance)
    }
}

/// Builds the devices in scope from Raw Input's entries, sorted by id.
pub fn devices(
    raw: &[RawDevice],
    apis: &ControllerApis,
    scope: &ProbeScope,
    at: u64,
) -> Vec<Device> {
    let prov = |layer, api: &str, call: &str| Provenance {
        layer,
        source: Source::api(api, call),
        read_at_ms: at,
    };
    let raw_info = "GetRawInputDeviceInfo(RIDI_DEVICEINFO)";
    let cm = |key: &str| format!("CM_Get_DevNode_PropertyW({key})");
    let enum_prov = || {
        prov(
            LayerKind::Transport,
            "CfgMgr32",
            &cm("DEVPKEY_Device_EnumeratorName"),
        )
    };

    // Group by unit, keeping Raw Input's order inside each group.
    let mut groups: Vec<(String, Vec<&RawDevice>)> = vec![];
    for d in raw {
        let key = unit_key(d);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(d),
            None => groups.push((key, vec![d])),
        }
    }

    // Every unit's ids and XInput interface, for the paths' counts (units out of scope count too).
    let units: Vec<Unit> = groups
        .iter()
        .map(|(_, g)| {
            let with_ids = g
                .iter()
                .find(|d| d.kind == RawKind::Hid && d.vendor_id.is_some())
                .or_else(|| g.iter().find(|d| d.vendor_id.is_some()));
            Unit {
                ids: with_ids.and_then(|d| {
                    Some((hex(d.vendor_id.as_deref())?, hex(d.product_id.as_deref())?))
                }),
                container: g
                    .iter()
                    .find_map(|d| d.pnp.as_ref()?.container_id.clone())
                    .filter(|c| c != NULL_CONTAINER),
                xinput: g.iter().any(|d| d.xinput_interface),
            }
        })
        .collect();

    let mut out = vec![];
    for (n, (key, g)) in groups.into_iter().enumerate() {
        let classes: Vec<DeviceClass> = g.iter().map(|d| interface_class(d)).collect();
        let class = *PRIORITY
            .iter()
            .find(|c| classes.contains(c))
            .unwrap_or(&DeviceClass::Other);
        // One usage for the whole unit is what the device states; a choice among several is ours.
        let class_conf = if classes.iter().all(|c| *c == class) {
            Confidence::Measured
        } else {
            Confidence::Inferred
        };
        // The unit's other classes (a receiver's mouse beside its keyboard): Windows gives no
        // reliable sign to split such a unit, so it stays one device that names them all.
        // `other` is left out: media and system keys are part of most keyboards.
        let other_classes: Vec<DeviceClass> = PRIORITY
            .iter()
            .copied()
            .filter(|c| *c != class && *c != DeviceClass::Other && classes.contains(c))
            .collect();
        // Ids: the HID attributes where there are any, else what an interface name says.
        let with_ids = g
            .iter()
            .find(|d| d.kind == RawKind::Hid && d.vendor_id.is_some())
            .or_else(|| g.iter().find(|d| d.vendor_id.is_some()));
        let vendor = with_ids.and_then(|d| hex(d.vendor_id.as_deref()));
        let product = with_ids.and_then(|d| hex(d.product_id.as_deref()));
        let version = g.iter().find_map(|d| hex(d.version.as_deref()));
        let ids = format!("{:04x}:{:04x}", vendor.unwrap_or(0), product.unwrap_or(0));
        let id = DeviceId(format!("input:{key}/{ids}"));
        if !std::iter::once(class)
            .chain(other_classes.iter().copied())
            .any(|c| scope.includes_device(c, &id))
        {
            continue;
        }
        // What failed to be read, with its code: the device is then only partly read.
        let raw_error = g.iter().find_map(|d| d.error.clone());
        let pnp_error = g.iter().find_map(|d| d.pnp.as_ref()?.error.clone());
        let pnp = g.iter().find_map(|d| d.pnp.as_ref());
        let enumerator = pnp.and_then(|p| p.enumerator.as_deref());
        let software = enumerator.is_some_and(software_enumerator)
            || pnp
                .and_then(|p| p.parent_enumerator.as_deref())
                .is_some_and(software_enumerator);
        let bluetooth = g.iter().any(|d| d.bluetooth);
        // A unit on a software bus is virtual whatever it says it is (a ViGEm pad is USB).
        let transport_v = if software {
            Some(Transport::Virtual)
        } else {
            transport(enumerator, bluetooth)
        };
        let idv = |v: Option<u16>, what: &str| match (v, &raw_error) {
            (Some(v), _) => Value::measured(v, prov(LayerKind::Device, "Raw Input", raw_info)),
            (None, Some(e)) => Value::unknown(UnknownReason::ReadError, Some(e.clone())),
            (None, None) => Value::unknown(
                UnknownReason::NotExposed,
                Some(format!("Raw Input names no {what}")),
            ),
        };
        let field = |f| scope.fields.includes(&f);
        let layer = |l| scope.layers.includes(&l);
        fn pnp_unknown<T>(error: &Option<String>, none: &str) -> Value<T> {
            match error {
                Some(e) => Value::unknown(UnknownReason::ReadError, Some(e.clone())),
                None => Value::unknown(UnknownReason::NotExposed, Some(none.to_string())),
            }
        }
        let identity = DeviceIdentity {
            // Linux's bus numbers, so a bundle compares them across systems (BUS_USB, BUS_BLUETOOTH).
            bustype: match transport_v {
                Some(Transport::Usb) => Value::measured(3, enum_prov()),
                Some(Transport::Bluetooth) => Value::measured(5, enum_prov()),
                _ => pnp_unknown(&pnp_error, "no Linux bus number for this enumerator"),
            },
            vendor: idv(vendor, "vendor id"),
            product: idv(product, "product id"),
            version: idv(version, "version"),
            name: match g.iter().find_map(|d| d.pnp.as_ref()?.bus_name.as_deref()) {
                Some(n) if field(FieldGroup::Identity) => Value::measured(
                    DeviceName::Plain(n.to_string()),
                    prov(
                        LayerKind::Device,
                        "CfgMgr32",
                        &cm("DEVPKEY_Device_BusReportedDeviceDesc"),
                    ),
                ),
                Some(_) => Value::unknown(
                    UnknownReason::NotRequested,
                    Some("the identity field group isn't in scope".to_string()),
                ),
                None => pnp_unknown(&pnp_error, "the device reports no name on its bus"),
            },
            // The serial or address, as Linux's `uniq`: sensitive, for the app to censor.
            uniq: pnp.and_then(|p| match (&p.bluetooth_address, &p.serial) {
                (Some(a), _) => Some(Sensitive::new(SensitiveKind::BluetoothAddress, a.clone())),
                (None, Some(s)) => Some(crate::serial(s)),
                (None, None) => None,
            }),
            sdl_guid: None,
        };
        let origin = if software {
            Origin::Virtual {
                via: VirtualVia::Software,
                creator: None,
            }
        } else {
            Origin::Physical
        };
        let mut correlation: Vec<CorrelationKey> = pnp
            .and_then(|p| p.container_id.as_deref())
            .filter(|c| *c != NULL_CONTAINER)
            .map(|c| CorrelationKey {
                id: CorrelationId::PnpContainer {
                    id: crate::serial(c),
                },
                confidence: Confidence::Measured,
            })
            .into_iter()
            .collect();
        if let Some(a) = pnp.and_then(|p| p.bluetooth_address.as_ref()) {
            correlation.push(CorrelationKey {
                id: CorrelationId::Bluetooth {
                    address: Sensitive::new(SensitiveKind::BluetoothAddress, a.clone()),
                },
                confidence: Confidence::Measured,
            });
        }
        let partial = raw_error.is_some() || pnp_error.is_some();
        // The driver: the HID collection's, else any interface's.
        let driver = match g
            .iter()
            .filter(|d| d.kind == RawKind::Hid)
            .chain(g.iter())
            .find_map(|d| d.pnp.as_ref().filter(|p| p.driver.is_some()))
        {
            Some(p) => Value::measured(
                DriverInfo {
                    name: p.driver.clone().unwrap_or_default(),
                    module: None,
                    // Windows has no generic fallback the way Linux's hid-generic is one.
                    fallback: None,
                    version: p.driver_version.clone(),
                },
                prov(
                    LayerKind::KernelDriver,
                    "CfgMgr32",
                    &cm("DEVPKEY_Device_Service"),
                ),
            ),
            None => pnp_unknown(&pnp_error, "Plug and Play names no driver service"),
        };
        let hid_caps: Vec<&HidCaps> = g.iter().filter_map(|d| d.hid_caps.as_ref()).collect();
        // A HID collection whose capabilities couldn't be read, with the call that failed.
        let hid_error = g
            .iter()
            .filter(|d| d.kind == RawKind::Hid && d.hid_caps.is_none())
            .map(|d| {
                d.hid_caps_error
                    .clone()
                    .or_else(|| d.error.clone())
                    .unwrap_or_else(|| "the collection's HID capabilities weren't read".into())
            })
            .next();
        let hid_partial = hid_error.is_some() && field(FieldGroup::Capabilities);
        let layers = LayerKind::ALL
            .iter()
            .copied()
            .filter(|l| layer(*l))
            .filter_map(|l| {
                let partial = partial || (l == LayerKind::Device && hid_partial);
                layer_state(l, transport_v.is_some(), partial, &driver).map(|availability| {
                    LayerState {
                        layer: l,
                        availability,
                    }
                })
            })
            .collect();
        out.push(Device {
            id,
            class: Value::Known {
                value: class,
                confidence: class_conf,
                provenance: prov(LayerKind::Device, "Raw Input", raw_info),
            },
            other_classes,
            origin,
            identity,
            transport: match transport_v {
                Some(t) => Value::measured(t, enum_prov()),
                None => pnp_unknown(&pnp_error, "Plug and Play names no enumerator"),
            },
            nodes: vec![],
            driver: (layer(LayerKind::KernelDriver) && field(FieldGroup::Driver)).then_some(driver),
            hid: (layer(LayerKind::Device) && field(FieldGroup::Capabilities)).then(|| {
                match (hid_caps.as_slice(), hid_error) {
                    ([], Some(e)) => Value::unknown(UnknownReason::ReadError, Some(e)),
                    ([], None) => Value::unknown(
                        UnknownReason::NotExposed,
                        Some(
                            "Raw Input keeps HID capabilities for HID collections only; this \
                             unit's keyboard or mouse comes through its own driver"
                                .to_string(),
                        ),
                    ),
                    (caps, None) => {
                        hid_descriptor(caps, prov(LayerKind::Device, "hid.dll", "HidP_GetCaps"))
                    }
                    // Another collection of the unit failed: what was read, never as the whole.
                    (caps, Some(e)) => {
                        let call = format!("HidP_GetCaps (incomplete, one collection failed: {e})");
                        let p = prov(LayerKind::Device, "hid.dll", &call);
                        match hid_descriptor(caps, p.clone()) {
                            Value::Known { value, .. } => Value::inferred(value, p),
                            unknown => unknown,
                        }
                    }
                }
            }),
            mapping: None,
            leds: None,
            battery: (layer(LayerKind::Device) && field(FieldGroup::Battery))
                .then(|| {
                    if units[n].xinput {
                        xinput_battery_of(
                            apis,
                            &units,
                            prov(LayerKind::Device, "XInput", "XInputGetBatteryInformation"),
                        )
                    } else {
                        // Bluetooth runs on a battery. A USB pad may be a cabled one, or a wireless
                        // one behind a dongle; an absent battery would claim it has none.
                        let pad = matches!(class, DeviceClass::Gamepad | DeviceClass::Joystick);
                        let usb =
                            !software && enumerator.is_some_and(|e| e.eq_ignore_ascii_case("USB"));
                        let why = if bluetooth {
                            Some(
                                "Windows gives a battery level only for XInput pads without \
                                 talking to the device",
                            )
                        } else if pad && usb {
                            Some(
                                "a cable or a wireless dongle: Windows doesn't say which, nor \
                                 whether the pad has a battery",
                            )
                        } else {
                            None
                        };
                        why.map(|w| Value::unknown(UnknownReason::NotExposed, Some(w.to_string())))
                    }
                })
                .flatten(),
            link: None,
            keyboard: None,
            ir: None,
            drift: None,
            quirks: vec![],
            shadow_of: None,
            correlation,
            layers,
            paths: vec![],
        });
        if field(FieldGroup::Paths)
            && let Some(d) = out.last_mut()
        {
            d.paths = paths(d, &units[n], &units, apis, scope);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::PnpPlace;

    const PAD_CONTAINER: &str = "6f5c3a2e-1b4d-4c8e-9a7f-2d3e4f5a6b7c";
    const KBD_CONTAINER: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

    /// The id's location part for a container: its hash.
    fn win(container: &str) -> String {
        format!(
            "win-{}",
            stable_hash(container).trim_start_matches("sha256:")
        )
    }

    fn place(container: &str, enumerator: &str, name: Option<&str>) -> Option<PnpPlace> {
        Some(PnpPlace {
            container_id: Some(container.into()),
            enumerator: Some(enumerator.into()),
            bus_name: name.map(str::to_string),
            unit_hash: Some(stable_hash(&format!("{enumerator}-unit"))),
            parent_enumerator: Some("USB".into()),
            ..PnpPlace::default()
        })
    }

    fn hid(page: u16, usage: u16, vid: &str, pid: &str, pnp: Option<PnpPlace>) -> RawDevice {
        let mut d = RawDevice::from_interface(RawKind::Hid, None);
        d.usage_page = Some(page);
        d.usage = Some(usage);
        d.vendor_id = Some(vid.into());
        d.product_id = Some(pid.into());
        d.version = Some("0100".into());
        d.pnp = pnp;
        d
    }

    /// A made-up machine: a USB pad (XInput too), a USB keyboard with media keys, the laptop's
    /// own keyboard in the null container, a remote-desktop mouse, and one entry with no place.
    fn machine() -> Vec<RawDevice> {
        let mut pad = hid(
            0x01,
            0x05,
            "045e",
            "028e",
            place(PAD_CONTAINER, "USB", Some("Controller")),
        );
        pad.xinput_interface = true;
        let mut kbd = RawDevice::from_interface(
            RawKind::Keyboard,
            Some(r"\\?\HID#VID_046D&PID_C31C&MI_00#7&1&0&0000#{884b96c3}"),
        );
        kbd.pnp = place(KBD_CONTAINER, "USB", Some("USB Keyboard"));
        let media = hid(
            0x0c,
            0x01,
            "046d",
            "c31c",
            place(KBD_CONTAINER, "USB", None),
        );
        let mut laptop = RawDevice::from_interface(
            RawKind::Keyboard,
            Some(r"\\?\ACPI#PNP0303#4&1&0#{884b96c3}"),
        );
        laptop.pnp = place(NULL_CONTAINER, "ACPI", None);
        let mut rdp =
            RawDevice::from_interface(RawKind::Mouse, Some(r"\\?\Root#RDP_MOU#0000#{378de44c}"));
        rdp.pnp = Some(PnpPlace {
            container_id: Some("11111111-2222-4333-8444-555555555555".into()),
            enumerator: Some("ROOT".into()),
            ..PnpPlace::default()
        });
        let lone = RawDevice::from_interface(RawKind::Mouse, Some(r"\\?\HID#lone#{378de44c}"));
        vec![pad, kbd, media, laptop, rdp, lone]
    }

    fn by_class(devs: &[Device], c: DeviceClass) -> Vec<&Device> {
        devs.iter()
            .filter(|d| d.class.known() == Some(&c))
            .collect()
    }

    #[test]
    fn interfaces_of_one_unit_are_one_device() {
        let devs = devices(
            &machine(),
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        assert_eq!(
            devs.len(),
            5,
            "{:#?}",
            devs.iter().map(|d| &d.id).collect::<Vec<_>>()
        );
        let kbds = by_class(&devs, DeviceClass::Keyboard);
        assert_eq!(kbds.len(), 2);
        let usb = kbds
            .iter()
            .find(|d| d.id.0.contains(&win(KBD_CONTAINER)))
            .unwrap();
        assert_eq!(usb.id.0, format!("input:{}/046d:c31c", win(KBD_CONTAINER)));
        // The container id itself is never in the clear in an id.
        assert!(!usb.id.0.contains(KBD_CONTAINER));
        // Keys and media keys disagree, so the keyboard class is our choice, not the device's word.
        assert!(matches!(
            usb.class,
            Value::Known {
                confidence: Confidence::Inferred,
                ..
            }
        ));
        assert_eq!(usb.transport.known(), Some(&Transport::Usb));
        assert_eq!(usb.identity.bustype.known(), Some(&3));
        assert_eq!(
            usb.identity.name.known(),
            Some(&DeviceName::Plain("USB Keyboard".into()))
        );
        assert_eq!(
            usb.correlation,
            vec![CorrelationKey {
                id: CorrelationId::PnpContainer {
                    id: Sensitive::new(SensitiveKind::Serial, KBD_CONTAINER)
                },
                confidence: Confidence::Measured
            }]
        );
    }

    #[test]
    fn a_captures_numbers_are_passed_on_as_they_are() {
        use inputcaps_model::redact::Redact;
        use inputcaps_model::{RedactionPolicy, SensitiveValue};
        let mut facts = machine();
        let kbd = |d: &&mut RawDevice| {
            d.pnp.as_ref().and_then(|p| p.container_id.as_deref()) == Some(KBD_CONTAINER)
        };
        for d in facts.iter_mut().filter(kbd) {
            let p = d.pnp.as_mut().unwrap();
            p.container_id = Some("container1".into());
            p.serial = Some("redacted-serial-1".into());
        }
        let mut devs = devices(
            &facts,
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let d = devs
            .iter_mut()
            .find(|d| d.id.0 == "input:win-container1/046d:c31c")
            .expect("the number stands in the id");
        // The default policy hashes serials; a hash of `container1` would match everyone's.
        d.identity.uniq.redact(&RedactionPolicy::default());
        let uniq = d.identity.uniq.as_ref().unwrap();
        assert_eq!(
            uniq.value,
            SensitiveValue::Redacted("redacted-serial-1".into())
        );
        let CorrelationId::PnpContainer { id } = &d.correlation[0].id else {
            panic!("{:?}", d.correlation);
        };
        assert_eq!(id.value, SensitiveValue::Redacted("container1".into()));
        // Only a capture's own form counts.
        assert!(!crate::is_masked("container") && !crate::is_masked("container1a"));
        assert!(!crate::is_masked(KBD_CONTAINER));
    }

    #[test]
    fn a_pad_is_a_gamepad_with_its_ids() {
        let devs = devices(
            &machine(),
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let pad = by_class(&devs, DeviceClass::Gamepad)[0];
        assert!(matches!(
            pad.class,
            Value::Known {
                confidence: Confidence::Measured,
                ..
            }
        ));
        assert_eq!(pad.identity.vendor.known(), Some(&0x045e));
        assert_eq!(pad.identity.product.known(), Some(&0x028e));
        assert_eq!(pad.identity.version.known(), Some(&0x0100));
        assert_eq!(pad.origin, Origin::Physical);
    }

    #[test]
    fn the_null_container_and_software_devices() {
        let devs = devices(
            &machine(),
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let laptop = devs
            .iter()
            .find(|d| d.id.0.starts_with("input:win-unit-"))
            .unwrap();
        assert_eq!(laptop.transport.known(), Some(&Transport::Platform));
        assert!(
            laptop.correlation.is_empty(),
            "the null container joins nothing"
        );
        assert!(laptop.identity.bustype.known().is_none());
        let rdp = devs
            .iter()
            .find(|d| d.transport.known() == Some(&Transport::Virtual))
            .unwrap();
        assert!(matches!(
            rdp.origin,
            Origin::Virtual {
                via: VirtualVia::Software,
                ..
            }
        ));
        let lone = devs
            .iter()
            .find(|d| d.id.0.starts_with("input:win-if-"))
            .unwrap();
        assert!(lone.transport.known().is_none());
        assert!(lone.layers.iter().any(|l| l.layer == LayerKind::Transport && l.availability == Availability::Partial));
    }

    #[test]
    fn scope_filters_by_class_and_fields() {
        let mut scope = ProbeScope::everything();
        scope.device_classes = inputcaps_model::Selection::Only(vec![DeviceClass::Gamepad]);
        let devs = devices(&machine(), &ControllerApis::default(), &scope, 9);
        assert_eq!(devs.len(), 1);
        let mut scope = ProbeScope::everything();
        scope.fields = inputcaps_model::Selection::Only(vec![]);
        let devs = devices(&machine(), &ControllerApis::default(), &scope, 9);
        assert!(devs.iter().all(|d| d.identity.name.known().is_none()));
    }

    /// What GitHub's Windows runner listed on its signed-in desktop (31 Dec 2026): Hyper-V's
    /// synthetic mouse and keyboard, both in the null container on VMBus, no ids and no bus name.
    #[test]
    fn the_runners_hyper_v_keyboard_and_mouse_are_two_devices() {
        let vmbus = |hash: &str| {
            Some(PnpPlace {
                container_id: Some(NULL_CONTAINER.into()),
                enumerator: Some("VMBUS".into()),
                unit_hash: Some(format!("sha256:{hash}")),
                parent_enumerator: Some("ACPI".into()),
                ..PnpPlace::default()
            })
        };
        let mut mouse = RawDevice::from_interface(
            RawKind::Mouse,
            Some(
                r"\\?\HID#{cfa8b69e-5b4a-4cc0-b98b-8ba1a1f3f95a}#5&1a8c06af&0&0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd}",
            ),
        );
        mouse.pnp = vmbus("a514f6c5411f9125");
        let mut kbd = RawDevice::from_interface(
            RawKind::Keyboard,
            Some(
                r"\\?\VMBUS#{f912ad6d-2b17-48ea-bd65-f927a61c7684}#{d34b2567-b9b6-42b9-8778-0a4ec0b955bf}#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}",
            ),
        );
        kbd.pnp = vmbus("e0870d391765db97");
        let devs = devices(
            &[mouse, kbd],
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let ids: Vec<_> = devs.iter().map(|d| d.id.0.as_str()).collect();
        assert_eq!(
            ids,
            [
                "input:win-unit-a514f6c5411f9125/0000:0000",
                "input:win-unit-e0870d391765db97/0000:0000"
            ]
        );
        assert_eq!(devs[0].class.known(), Some(&DeviceClass::Mouse));
        assert_eq!(devs[1].class.known(), Some(&DeviceClass::Keyboard));
        for d in &devs {
            assert_eq!(d.transport.known(), Some(&Transport::Other("vmbus".into())));
            assert_eq!(d.origin, Origin::Physical);
            assert!(d.identity.name.known().is_none() && d.correlation.is_empty());
        }
    }

    fn xinput(connected: &[u32]) -> Answer<XInputFacts> {
        Answer::Read {
            facts: XInputFacts {
                library: "xinput1_4.dll".into(),
                slots: (0..4)
                    .map(|slot| crate::windows::XInputSlot {
                        slot,
                        connected: connected.contains(&slot),
                        ..Default::default()
                    })
                    .collect(),
            },
        }
    }

    fn gaming(models: &[(&str, &str)]) -> Answer<GamingInputFacts> {
        Answer::Read {
            facts: GamingInputFacts {
                controllers: models
                    .iter()
                    .map(|(v, p)| crate::windows::GamingController {
                        name: Some("Controller (Xbox 360)".into()),
                        vendor_id: Some((*v).into()),
                        product_id: Some((*p).into()),
                        ..Default::default()
                    })
                    .collect(),
                watched_ms: 2000,
                cut_short: false,
            },
        }
    }

    fn reach(d: &Device, api: AppApi) -> Option<&InputPath> {
        d.paths.iter().find(|p| p.app_api == api)
    }

    #[test]
    fn a_pad_has_a_path_per_api_and_a_keyboard_raw_input_only() {
        let (x, g) = (xinput(&[0]), gaming(&[("045e", "028e")]));
        let apis = ControllerApis {
            xinput: Some(&x),
            gaming_input: Some(&g),
            gameinput: None,
        };
        let devs = devices(&machine(), &apis, &ProbeScope::everything(), 9);
        let pad = by_class(&devs, DeviceClass::Gamepad)[0];
        let apis_of = |d: &Device| d.paths.iter().map(|p| p.app_api).collect::<Vec<_>>();
        assert_eq!(
            apis_of(pad),
            [
                AppApi::RawInput,
                AppApi::XInput,
                AppApi::GamingInput,
                AppApi::GameInput
            ]
        );
        for p in pad.paths.iter().filter(|p| p.app_api != AppApi::GameInput) {
            assert_eq!(p.reaches_app, Availability::Read, "{p:?}");
            assert_eq!(p.hops[0].label, "usb");
        }
        assert_eq!(
            reach(pad, AppApi::XInput).unwrap().hops[1].label,
            "XInput slot 0"
        );
        // The controller's display name, which a user may have chosen, isn't in the label.
        assert_eq!(
            reach(pad, AppApi::GamingInput).unwrap().hops[1].label,
            "Windows.Gaming.Input"
        );
        for k in by_class(&devs, DeviceClass::Keyboard) {
            assert_eq!(apis_of(k), [AppApi::RawInput]);
        }
    }

    #[test]
    fn two_pads_of_one_model_are_told_apart_only_by_count() {
        let mut raw = machine();
        let mut second = raw[0].clone();
        second.pnp.as_mut().unwrap().container_id =
            Some("99999999-8888-4777-8666-555555555555".into());
        raw.push(second);
        let (x, g) = (xinput(&[1]), gaming(&[("045e", "028e")]));
        let apis = ControllerApis {
            xinput: Some(&x),
            gaming_input: Some(&g),
            gameinput: None,
        };
        let devs = devices(&raw, &apis, &ProbeScope::everything(), 9);
        let pads = by_class(&devs, DeviceClass::Gamepad);
        assert_eq!(pads.len(), 2);
        for pad in pads {
            let xi = reach(pad, AppApi::XInput).unwrap();
            assert!(
                matches!(&xi.reaches_app, Availability::Unknown { reason: UnknownReason::NotExposed, detail: Some(d) } if d.contains("2 Xbox-style units and 1")),
                "{xi:?}"
            );
            let gi = reach(pad, AppApi::GamingInput).unwrap();
            assert!(
                matches!(&gi.reaches_app, Availability::Unknown { detail: Some(d), .. } if d.contains("1 of the 2")),
                "{gi:?}"
            );
        }
        // Two slots for two units: both reach the app, but which slot is whose isn't known.
        let x = xinput(&[0, 2]);
        let apis = ControllerApis {
            xinput: Some(&x),
            gaming_input: Some(&g),
            gameinput: None,
        };
        let devs = devices(&raw, &apis, &ProbeScope::everything(), 9);
        let xi = reach(by_class(&devs, DeviceClass::Gamepad)[0], AppApi::XInput).unwrap();
        assert_eq!(xi.reaches_app, Availability::Read);
        assert!(xi.hops[1].label.contains("one of slots 0, 2"), "{xi:?}");
    }

    #[test]
    fn unasked_or_unreadable_apis_say_why() {
        let devs = devices(
            &machine(),
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let pad = by_class(&devs, DeviceClass::Gamepad)[0];
        for api in [AppApi::XInput, AppApi::GamingInput, AppApi::GameInput] {
            assert!(matches!(
                reach(pad, api).unwrap().reaches_app,
                Availability::Unknown {
                    reason: UnknownReason::NotRequested,
                    ..
                }
            ));
        }
        let broken = Answer::Unavailable {
            detail: "RoInitialize failed".into(),
        };
        let g = gaming(&[]);
        let apis = ControllerApis {
            xinput: Some(&broken),
            gaming_input: Some(&g),
            gameinput: None,
        };
        let devs = devices(&machine(), &apis, &ProbeScope::everything(), 9);
        let pad = by_class(&devs, DeviceClass::Gamepad)[0];
        assert!(matches!(
            reach(pad, AppApi::XInput).unwrap().reaches_app,
            Availability::Unknown {
                reason: UnknownReason::ReadError,
                ..
            }
        ));
        assert!(
            matches!(&reach(pad, AppApi::GamingInput).unwrap().reaches_app, Availability::Unknown { reason: UnknownReason::NotExposed, detail: Some(d) } if d.contains("045e:028e"))
        );
    }

    #[test]
    fn a_list_cut_short_by_the_deadline_is_a_timeout() {
        let x = xinput(&[0]);
        let g = Answer::Read {
            facts: GamingInputFacts {
                controllers: vec![],
                watched_ms: 150,
                cut_short: true,
            },
        };
        let apis = ControllerApis {
            xinput: Some(&x),
            gaming_input: Some(&g),
            gameinput: None,
        };
        let devs = devices(&machine(), &apis, &ProbeScope::everything(), 9);
        let pad = by_class(&devs, DeviceClass::Gamepad)[0];
        let gi = reach(pad, AppApi::GamingInput).unwrap();
        assert!(
            matches!(&gi.reaches_app, Availability::Unknown { reason: UnknownReason::Timeout, detail: Some(d) } if d.contains("150 ms")),
            "{gi:?}"
        );
        // The other paths don't wait for it.
        assert_eq!(
            reach(pad, AppApi::XInput).unwrap().reaches_app,
            Availability::Read
        );
    }

    fn gameinput_paths(raw: &[RawDevice], a: &GameInputAnswer) -> Vec<Availability> {
        let apis = ControllerApis {
            gameinput: Some(a),
            ..Default::default()
        };
        by_class(
            &devices(raw, &apis, &ProbeScope::everything(), 9),
            DeviceClass::Gamepad,
        )
        .iter()
        .map(|d| reach(d, AppApi::GameInput).unwrap().reaches_app.clone())
        .collect()
    }

    #[test]
    fn each_reason_gameinput_gives_nothing_is_its_own() {
        let detail = || "why".to_string();
        for (a, want) in [
            (GameInputAnswer::Off, UnknownReason::NotRequested),
            (
                GameInputAnswer::NotBrought { detail: detail() },
                UnknownReason::LibraryMissing,
            ),
            (
                GameInputAnswer::TooOld { detail: detail() },
                UnknownReason::NotExposed,
            ),
            (
                GameInputAnswer::TimedOut { detail: detail() },
                UnknownReason::Timeout,
            ),
            (
                GameInputAnswer::Failed { detail: detail() },
                UnknownReason::ReadError,
            ),
        ] {
            let got = gameinput_paths(&machine(), &a);
            assert!(
                matches!(&got[0], Availability::Unknown { reason, detail: Some(_) } if *reason == want),
                "{a:?}: {got:?}"
            );
        }
    }

    #[test]
    fn gameinput_tells_units_apart_by_their_container() {
        let mut raw = machine();
        let first = raw[0].pnp.as_ref().unwrap().container_id.clone().unwrap();
        let other = "99999999-8888-4777-8666-555555555555";
        let mut second = raw[0].clone();
        second.pnp.as_mut().unwrap().container_id = Some(other.into());
        raw.push(second);
        let listed = |containers: &[&str]| GameInputAnswer::Read {
            controllers: containers
                .iter()
                .map(|c| crate::windows::GameInputController {
                    vendor_id: 0x045e,
                    product_id: 0x028e,
                    container_id: (*c).into(),
                })
                .collect(),
        };
        let read = |a: &GameInputAnswer| {
            gameinput_paths(&raw, a)
                .iter()
                .filter(|r| **r == Availability::Read)
                .count()
        };
        assert_eq!(read(&listed(&[&first, other])), 2);
        // One of two units of a model: its container says which.
        assert_eq!(read(&listed(&[other])), 1);
        assert_eq!(read(&listed(&[])), 0);
        // Containers no unit has: by count, as Windows.Gaming.Input.
        let strange = "77777777-6666-4555-8444-333333333333";
        assert_eq!(read(&listed(&[strange])), 0);
        assert_eq!(read(&listed(&[strange, NULL_CONTAINER])), 2);
        assert_eq!(read(&listed(&[&first, strange])), 2);
        // Which way it was matched shows in the hop.
        let labels = |a: &GameInputAnswer| -> Vec<String> {
            let apis = ControllerApis {
                gameinput: Some(a),
                ..Default::default()
            };
            by_class(
                &devices(&raw, &apis, &ProbeScope::everything(), 9),
                DeviceClass::Gamepad,
            )
            .iter()
            .flat_map(|d| reach(d, AppApi::GameInput).unwrap().hops.clone())
            .map(|h| h.label)
            .filter(|l| l.starts_with("GameInput"))
            .collect()
        };
        assert_eq!(labels(&listed(&[&first, other])), ["GameInput"; 2]);
        let by_count = labels(&listed(&[&first, strange]));
        assert_eq!(
            by_count.iter().filter(|l| l.contains("by model")).count(),
            1,
            "{by_count:?}"
        );
        // One without ids could be either unit: not "not listed".
        let nameless = GameInputAnswer::Read {
            controllers: vec![crate::windows::GameInputController {
                vendor_id: 0,
                product_id: 0,
                container_id: strange.into(),
            }],
        };
        assert!(gameinput_paths(&raw, &nameless).iter().all(|a| matches!(
            a,
            Availability::Unknown { detail: Some(d), .. } if d.contains("can't be told")
        )));
    }

    #[test]
    fn paths_follow_the_scope() {
        let mut scope = ProbeScope::everything();
        scope.app_apis = inputcaps_model::Selection::Only(vec![AppApi::GamingInput]);
        let devs = devices(&machine(), &ControllerApis::default(), &scope, 9);
        let pad = by_class(&devs, DeviceClass::Gamepad)[0];
        assert_eq!(pad.paths.len(), 1);
        assert!(
            by_class(&devs, DeviceClass::Keyboard)
                .iter()
                .all(|k| k.paths.is_empty())
        );
        assert!(wants_controller_apis(&machine(), &ProbeScope::everything()));
        let no_pads: Vec<_> = machine().into_iter().skip(1).collect();
        assert!(!wants_controller_apis(&no_pads, &ProbeScope::everything()));
    }

    #[test]
    fn a_receiver_with_a_keyboard_and_a_mouse_names_both() {
        // One container, no reliable sign to split: one device that lists both classes.
        let rx = "0b0b0b0b-1c1c-4d4d-8e8e-9f9f9f9f9f9f";
        let mut kbd = hid(
            0x01,
            0x06,
            "046d",
            "c52b",
            place(rx, "USB", Some("USB Receiver")),
        );
        kbd.kind = RawKind::Keyboard;
        let mut mouse = hid(0x01, 0x02, "046d", "c52b", place(rx, "USB", None));
        mouse.kind = RawKind::Mouse;
        let raw = [kbd, mouse];
        let devs = devices(
            &raw,
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].class.known(), Some(&DeviceClass::Keyboard));
        assert_eq!(devs[0].other_classes, [DeviceClass::Mouse]);
        // A scope asking for mice only still gets the receiver.
        let mut scope = ProbeScope::everything();
        scope.device_classes = inputcaps_model::Selection::Only(vec![DeviceClass::Mouse]);
        assert_eq!(
            devices(&raw, &ControllerApis::default(), &scope, 9).len(),
            1
        );
    }

    #[test]
    fn a_pad_on_a_software_bus_is_virtual() {
        // A ViGEm pad: USB-enumerated, under ViGEmBus, which is ROOT-enumerated.
        let mut p = place(PAD_CONTAINER, "USB", Some("Controller")).unwrap();
        p.parent_enumerator = Some("ROOT".into());
        let mut pad = hid(0x01, 0x05, "045e", "028e", Some(p));
        pad.xinput_interface = true;
        let devs = devices(
            &[pad],
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let d = &devs[0];
        assert!(matches!(
            d.origin,
            Origin::Virtual {
                via: VirtualVia::Software,
                ..
            }
        ));
        assert_eq!(d.transport.known(), Some(&Transport::Virtual));
        assert!(d.identity.bustype.known().is_none());
    }

    #[test]
    fn failed_reads_are_partial_with_the_code() {
        let mut lost = RawDevice::from_interface(RawKind::Mouse, Some(r"\\?\HID#lost#{378de44c}"));
        lost.pnp = Some(PnpPlace {
            error: Some("CM_Locate_DevNodeW: CONFIGRET 0xd".into()),
            ..PnpPlace::default()
        });
        let mut half = hid(
            0x01,
            0x05,
            "045e",
            "028e",
            place(PAD_CONTAINER, "USB", None),
        );
        half.vendor_id = None;
        half.product_id = None;
        half.error = Some("GetRawInputDeviceInfo: Access is denied. (0x80070005)".into());
        let devs = devices(
            &[lost, half],
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let state = |d: &Device, l| {
            d.layers
                .iter()
                .find(|x| x.layer == l)
                .unwrap()
                .availability
                .clone()
        };
        for d in &devs {
            assert_eq!(
                state(d, LayerKind::Device),
                Availability::Partial,
                "{}",
                d.id.0
            );
        }
        let lost = devs
            .iter()
            .find(|d| d.id.0.starts_with("input:win-if-"))
            .unwrap();
        assert!(
            matches!(&lost.transport, Value::Unknown { reason: UnknownReason::ReadError, detail: Some(x) } if x.contains("0xd"))
        );
        let half = devs
            .iter()
            .find(|d| d.id.0.contains(&win(PAD_CONTAINER)))
            .unwrap();
        assert!(
            matches!(&half.identity.vendor, Value::Unknown { reason: UnknownReason::ReadError, detail: Some(x) } if x.contains("0x80070005"))
        );
    }

    #[test]
    fn serials_and_addresses_are_kept_as_sensitive() {
        let mut p = place(KBD_CONTAINER, "USB", None).unwrap();
        p.serial = Some("SN1234".into());
        let usb = hid(0x01, 0x06, "046d", "c31c", Some(p));
        let mut p = place(PAD_CONTAINER, "BTHENUM", None).unwrap();
        p.bluetooth_address = Some("00:00:5e:00:53:03".into());
        let mut bt = hid(0x01, 0x05, "054c", "0ce6", Some(p));
        bt.bluetooth = true;
        let devs = devices(
            &[usb, bt],
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let kbd = devs
            .iter()
            .find(|d| d.id.0.contains(&win(KBD_CONTAINER)))
            .unwrap();
        let uniq = kbd.identity.uniq.as_ref().unwrap();
        assert_eq!(uniq.kind, SensitiveKind::Serial);
        let pad = devs
            .iter()
            .find(|d| d.id.0.contains(&win(PAD_CONTAINER)))
            .unwrap();
        assert_eq!(
            pad.identity.uniq.as_ref().unwrap().kind,
            SensitiveKind::BluetoothAddress
        );
        assert!(
            pad.correlation
                .iter()
                .any(|k| matches!(k.id, CorrelationId::Bluetooth { .. }))
        );
        assert_eq!(pad.transport.known(), Some(&Transport::Bluetooth));
    }

    #[test]
    fn driver_and_hid_summary_from_the_facts() {
        let mut p = place(PAD_CONTAINER, "USB", Some("Controller")).unwrap();
        p.driver = Some("HidUsb".into());
        p.driver_version = Some("10.0.26100.1".into());
        let mut pad = hid(0x01, 0x05, "054c", "0ce6", Some(p));
        pad.hid_caps = Some(HidCaps {
            usage_page: 0x01,
            usage: 0x05,
            input_bytes: 64,
            output_bytes: 48,
            ..HidCaps::default()
        });
        let mut kbd =
            RawDevice::from_interface(RawKind::Keyboard, Some(r"\\?\HID#VID_046D&PID_C31C#1"));
        kbd.pnp = place(KBD_CONTAINER, "USB", None);
        let devs = devices(
            &[pad, kbd],
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let pad = by_class(&devs, DeviceClass::Gamepad)[0];
        let drv = pad.driver.as_ref().unwrap().known().unwrap();
        assert_eq!(
            (drv.name.as_str(), drv.version.as_deref()),
            ("HidUsb", Some("10.0.26100.1"))
        );
        let state = |d: &Device, l| {
            d.layers
                .iter()
                .find(|x| x.layer == l)
                .unwrap()
                .availability
                .clone()
        };
        assert_eq!(state(pad, LayerKind::KernelDriver), Availability::Read);
        let hid = pad.hid.as_ref().unwrap();
        assert!(matches!(
            hid,
            Value::Known {
                confidence: Confidence::Measured,
                ..
            }
        ));
        let hid = hid.known().unwrap();
        assert_eq!(hid.applications, ["gamepad"]);
        assert_eq!(
            hid.reports,
            [
                HidReport {
                    kind: HidReportKind::Input,
                    id: 0,
                    bytes: 63
                },
                HidReport {
                    kind: HidReportKind::Output,
                    id: 0,
                    bytes: 47
                },
            ]
        );
        // A keyboard: no HID caps from Raw Input, and no driver named.
        let kbd = by_class(&devs, DeviceClass::Keyboard)[0];
        assert!(matches!(
            kbd.hid,
            Some(Value::Unknown {
                reason: UnknownReason::NotExposed,
                ..
            })
        ));
        assert!(matches!(
            state(kbd, LayerKind::KernelDriver),
            Availability::Unknown { .. }
        ));
    }

    fn layer_of(d: &Device, l: LayerKind) -> Availability {
        d.layers
            .iter()
            .find(|x| x.layer == l)
            .unwrap()
            .availability
            .clone()
    }

    #[test]
    fn a_failed_hid_read_names_the_call_and_not_a_keyboard_driver() {
        let failed = "HidP_GetCaps: 0xc0110001";
        let mut pad = hid(
            0x01,
            0x05,
            "054c",
            "0ce6",
            place(PAD_CONTAINER, "USB", None),
        );
        pad.hid_caps_error = Some(failed.into());
        let one = |raw: &[RawDevice]| {
            devices(
                raw,
                &ControllerApis::default(),
                &ProbeScope::everything(),
                9,
            )
            .remove(0)
        };
        let d = one(&[pad.clone()]);
        assert_eq!(
            d.hid,
            Some(Value::unknown(
                UnknownReason::ReadError,
                Some(failed.to_string())
            ))
        );
        assert_eq!(layer_of(&d, LayerKind::Device), Availability::Partial);
        assert_eq!(layer_of(&d, LayerKind::Transport), Availability::Read);
        // A second collection that was read: its summary, but never as the whole unit's.
        let mut other = hid(
            0xFF00,
            0x01,
            "054c",
            "0ce6",
            place(PAD_CONTAINER, "USB", None),
        );
        other.hid_caps = Some(HidCaps {
            usage_page: 0xFF00,
            usage: 0x01,
            input_bytes: 64,
            vendor_defined: true,
            ..HidCaps::default()
        });
        let d = one(&[pad, other]);
        assert!(matches!(
            d.hid,
            Some(Value::Known {
                confidence: Confidence::Inferred,
                ..
            })
        ));
        assert_eq!(layer_of(&d, LayerKind::Device), Availability::Partial);
    }

    #[test]
    fn the_driver_layer_and_field_give_the_same_reason() {
        let failed = "CM_Locate_DevNodeW: CONFIGRET 0xd";
        let mut mouse = RawDevice::from_interface(RawKind::Mouse, Some(r"\\?\HID#lost#1"));
        mouse.pnp = Some(PnpPlace {
            error: Some(failed.into()),
            ..PnpPlace::default()
        });
        let mut kbd = RawDevice::from_interface(RawKind::Keyboard, Some(r"\\?\HID#kbd#1"));
        kbd.pnp = place(KBD_CONTAINER, "USB", None);
        for (raw, why, text) in [
            (mouse, UnknownReason::ReadError, failed),
            (kbd, UnknownReason::NotExposed, "names no driver service"),
        ] {
            let d = devices(
                &[raw],
                &ControllerApis::default(),
                &ProbeScope::everything(),
                9,
            )
            .remove(0);
            let Some(Value::Unknown { reason, detail }) = d.driver.clone() else {
                panic!("{:?}", d.driver);
            };
            assert_eq!(reason, why);
            assert!(detail.as_deref().unwrap().contains(text));
            assert_eq!(
                layer_of(&d, LayerKind::KernelDriver),
                Availability::Unknown { reason, detail }
            );
        }
    }

    #[test]
    fn several_report_ids_make_the_summary_inferred() {
        let mut pad = hid(
            0x01,
            0x05,
            "054c",
            "0ce6",
            place(PAD_CONTAINER, "USB", None),
        );
        pad.hid_caps = Some(HidCaps {
            usage_page: 0x01,
            usage: 0x05,
            input_bytes: 78,
            input_ids: vec![0x01, 0x31],
            feature_bytes: 64,
            feature_ids: vec![0x05],
            vendor_defined: true,
            ..HidCaps::default()
        });
        let devs = devices(
            &[pad],
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        );
        let hid = devs[0].hid.as_ref().unwrap();
        assert!(matches!(
            hid,
            Value::Known {
                confidence: Confidence::Inferred,
                ..
            }
        ));
        let hid = hid.known().unwrap();
        assert!(hid.vendor_defined);
        let ids: Vec<(HidReportKind, u8)> = hid.reports.iter().map(|r| (r.kind, r.id)).collect();
        assert_eq!(
            ids,
            [
                (HidReportKind::Input, 0x01),
                (HidReportKind::Input, 0x31),
                (HidReportKind::Feature, 0x05)
            ]
        );
    }

    /// One slot connected, with this battery.
    fn slot_with(kind: &str, level: Option<&str>) -> Answer<XInputFacts> {
        let mut a = xinput(&[0]);
        if let Answer::Read { facts } = &mut a {
            facts.slots[0].controller = Some(crate::windows::XInputController {
                battery: Some(crate::windows::XInputBattery {
                    kind: kind.into(),
                    level: level.map(String::from),
                }),
                ..Default::default()
            });
        }
        a
    }

    fn pad_battery(raw: &[RawDevice], x: &Answer<XInputFacts>) -> Option<Value<Battery>> {
        let apis = ControllerApis {
            xinput: Some(x),
            gaming_input: None,
            gameinput: None,
        };
        let devs = devices(raw, &apis, &ProbeScope::everything(), 9);
        by_class(&devs, DeviceClass::Gamepad)[0].battery.clone()
    }

    #[test]
    fn a_lone_xbox_pad_gets_its_slots_battery_as_inferred() {
        for (xinput_level, ours) in [
            ("empty", "Critical"),
            ("low", "Low"),
            ("medium", "Normal"),
            ("full", "Full"),
        ] {
            let b = pad_battery(&machine(), &slot_with("nimh", Some(xinput_level))).unwrap();
            assert!(matches!(
                b,
                Value::Known {
                    confidence: Confidence::Inferred,
                    ..
                }
            ));
            assert_eq!(b.known().unwrap().capacity_level.as_deref(), Some(ours));
        }
    }

    #[test]
    fn no_battery_is_none_and_no_level_is_unknown() {
        assert!(pad_battery(&machine(), &slot_with("wired", None)).is_none());
        assert!(pad_battery(&machine(), &xinput(&[0])).is_none());
        fn unknown(x: &Answer<XInputFacts>) -> bool {
            pad_battery(&machine(), x).unwrap().known().is_none()
        }
        assert!(unknown(&slot_with("unknown", None)));
        assert!(unknown(&xinput(&[])));
        assert!(unknown(&Answer::Unavailable {
            detail: "no XInput".into()
        }));
    }

    #[test]
    fn a_bluetooth_device_without_xinput_says_why_it_has_no_level() {
        let mut pad = hid(
            0x01,
            0x05,
            "054c",
            "0ce6",
            place(PAD_CONTAINER, "BTHENUM", None),
        );
        pad.bluetooth = true;
        let of = |raw: RawDevice| {
            devices(
                &[raw],
                &ControllerApis::default(),
                &ProbeScope::everything(),
                9,
            )
            .remove(0)
            .battery
        };
        assert!(matches!(
            of(pad.clone()),
            Some(Value::Unknown {
                reason: UnknownReason::NotExposed,
                ..
            })
        ));
        // By USB it may be a cable or a dongle, and that is what it says.
        pad.bluetooth = false;
        pad.pnp = place(PAD_CONTAINER, "USB", None);
        let Some(Value::Unknown { reason, detail }) = of(pad.clone()) else {
            panic!("a USB pad's battery isn't known to be absent");
        };
        assert_eq!(reason, UnknownReason::NotExposed);
        assert!(detail.unwrap().contains("a cable or a wireless dongle"));
        // A cabled keyboard, and a program's virtual pad, have none.
        let mut kbd = RawDevice::from_interface(RawKind::Keyboard, Some(r"\\?\HID#kbd#1"));
        kbd.pnp = place(KBD_CONTAINER, "USB", None);
        assert_eq!(of(kbd), None);
        pad.pnp.as_mut().unwrap().parent_enumerator = Some("ROOT".into());
        assert_eq!(of(pad), None);
    }

    /// Findings for these Windows devices, through the bundled rules. A Linux fixture lends the
    /// rest of the snapshot; its paths contain `:`, which Windows can't check out.
    #[cfg(not(windows))]
    fn findings(raw: &[RawDevice], x: &Answer<XInputFacts>) -> Vec<inputcaps_model::Finding> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/lab-base");
        let root = crate::SystemRoot::fixture(dir).unwrap();
        let mut snap = crate::probe(&root, &ProbeScope::everything());
        let apis = ControllerApis {
            xinput: Some(x),
            gaming_input: None,
            gameinput: None,
        };
        snap.devices = devices(raw, &apis, &ProbeScope::everything(), 9);
        snap.findings.clear();
        inputcaps_rules::analyze(&mut snap, &inputcaps_rules::RuleSet::bundled());
        snap.findings
    }

    #[cfg(not(windows))]
    #[test]
    fn double_input_is_found_on_the_xbox_pad_only() {
        let pad = devices(
            &machine(),
            &ControllerApis::default(),
            &ProbeScope::everything(),
            9,
        )
        .into_iter()
        .find(|d| d.class.known() == Some(&DeviceClass::Gamepad))
        .unwrap()
        .id;
        let on_devices = |x| -> Vec<(String, Option<DeviceId>)> {
            findings(&machine(), &x)
                .into_iter()
                .filter(|f| f.device.is_some())
                .map(|f| (f.code.0, f.device))
                .collect()
        };
        assert_eq!(
            on_devices(xinput(&[0])),
            [("SEVERAL_INPUT_APIS".to_string(), Some(pad))]
        );
        // No slot connected: XInput doesn't reach the app, so nothing comes twice.
        assert_eq!(on_devices(xinput(&[])), []);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_fifth_xbox_pad_is_one_too_many_for_xinput() {
        let pads = |n: usize| -> Vec<RawDevice> {
            (0..n)
                .map(|i| {
                    let mut pad = machine()[0].clone();
                    pad.pnp.as_mut().unwrap().container_id =
                        Some(format!("99999999-8888-4777-8666-55555555555{i}"));
                    pad
                })
                .collect()
        };
        let all_four = xinput(&[0, 1, 2, 3]);
        let hint = |n| {
            findings(&pads(n), &all_four)
                .into_iter()
                .find(|f| f.code.0 == "XINPUT_SLOTS_EXCEEDED")
                .map(|f| f.hint.unwrap().text)
        };
        assert_eq!(hint(4), None);
        assert!(hint(5).unwrap().starts_with("5 Xbox-style pads"));
    }

    #[test]
    fn a_failed_battery_call_is_not_a_missing_battery() {
        // The pad answered XInputGetCapabilities and was gone for the battery call.
        let gone = "XInputGetBatteryInformation: error 1167, the controller went away meanwhile";
        let with = |wireless: bool, error: Option<&str>| {
            let mut a = xinput(&[0]);
            if let Answer::Read { facts } = &mut a {
                facts.slots[0].controller = Some(crate::windows::XInputController {
                    wireless,
                    battery_error: error.map(String::from),
                    ..Default::default()
                });
            }
            pad_battery(&machine(), &a)
        };
        assert_eq!(
            with(true, Some(gone)),
            Some(Value::unknown(
                UnknownReason::ReadError,
                Some(gone.to_string())
            ))
        );
        // XInput's own "no battery": none for a cabled pad, not believed for a wireless one.
        assert_eq!(with(false, None), None);
        assert!(matches!(
            with(true, None),
            Some(Value::Unknown {
                reason: UnknownReason::NotExposed,
                ..
            })
        ));
    }

    #[test]
    fn a_battery_never_has_a_percentage() {
        for level in ["empty", "low", "medium", "full"] {
            let b = pad_battery(&machine(), &slot_with("alkaline", Some(level))).unwrap();
            assert_eq!(b.known().unwrap().capacity_percent, None);
        }
    }

    #[test]
    fn a_battery_is_never_guessed_between_two_pads() {
        let x = slot_with("nimh", Some("low"));
        let mut raw = machine();
        let mut second = raw[0].clone();
        second.pnp.as_mut().unwrap().container_id =
            Some("99999999-8888-4777-8666-555555555555".into());
        raw.push(second);
        assert!(pad_battery(&raw, &x).unwrap().known().is_none());
        // One pad, but a second slot that some other program's virtual pad could hold.
        let mut two = x.clone();
        if let Answer::Read { facts } = &mut two {
            facts.slots[1].connected = true;
        }
        assert!(pad_battery(&machine(), &two).unwrap().known().is_none());
    }

    #[test]
    fn a_battery_alone_asks_xinput_but_not_gaming_input() {
        let mut scope = ProbeScope::everything();
        scope.fields = inputcaps_model::Selection::Only(vec![FieldGroup::Battery]);
        assert!(wants_xinput(&machine(), &scope));
        assert!(!wants_controller_apis(&machine(), &scope));
        scope.fields = inputcaps_model::Selection::Only(vec![FieldGroup::Identity]);
        assert!(!wants_xinput(&machine(), &scope));
    }

    #[test]
    fn ids_are_stable_and_unique() {
        let a = devices(
            &machine(),
            &ControllerApis::default(),
            &ProbeScope::everything(),
            1,
        );
        let b = devices(
            &machine(),
            &ControllerApis::default(),
            &ProbeScope::everything(),
            2,
        );
        let ids: Vec<_> = a.iter().map(|d| &d.id).collect();
        assert_eq!(ids, b.iter().map(|d| &d.id).collect::<Vec<_>>());
        let mut uniq = ids.clone();
        uniq.dedup();
        assert_eq!(uniq.len(), ids.len());
    }
}

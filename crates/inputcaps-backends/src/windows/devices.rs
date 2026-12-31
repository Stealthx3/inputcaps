// SPDX-License-Identifier: LGPL-2.1-or-later
//! Devices in snapshots on Windows, from Raw Input's facts (PLAN 7.4, part 1).
//!
//! One physical unit shows up in Raw Input as several interfaces (a pad's HID collection, a
//! keyboard's keys and its media keys). Plug and Play puts a unit's interfaces in one container,
//! so the container id groups them into one [`Device`]. Parts of the computer itself share the
//! null container; those are grouped by their outermost device instead.
//!
//! Only Raw Input is joined here. XInput's slots carry no id to match, and Windows.Gaming.Input's
//! controllers are joined in a later part; until then neither API makes a device of its own.
//!
//! Built on every system from the facts, so it is tested everywhere; the reads are in `live`.

use inputcaps_model::redact::stable_hash;
use inputcaps_model::{
    Availability, Confidence, CorrelationId, CorrelationKey, Device, DeviceClass, DeviceId,
    DeviceIdentity, DeviceName, FieldGroup, LayerKind, LayerState, Origin, ProbeScope, Provenance,
    Source, Transport, UnknownReason, Value, VirtualVia,
};

use super::{NULL_CONTAINER, RawDevice, RawKind};

/// The layers a Windows device answers itself; the rest say why they aren't read.
fn layer_state(layer: LayerKind, transport_known: bool) -> Option<Availability> {
    let not_yet = |what: &str| Availability::Unknown {
        reason: UnknownReason::NotImplemented,
        detail: Some(format!("{what} isn't read on Windows yet")),
    };
    Some(match layer {
        LayerKind::Device => Availability::Read,
        LayerKind::Transport if transport_known => Availability::Read,
        LayerKind::Transport => Availability::Partial,
        LayerKind::KernelDriver => not_yet("the driver"),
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
        Some(c) if c != NULL_CONTAINER => format!("win-{c}"),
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

/// Builds the devices in scope from Raw Input's entries, sorted by id.
pub fn devices(raw: &[RawDevice], scope: &ProbeScope, at: u64) -> Vec<Device> {
    let prov = |layer, api: &str, call: &str| Provenance {
        layer,
        source: Source::api(api, call),
        read_at_ms: at,
    };
    let raw_info = "GetRawInputDeviceInfo(RIDI_DEVICEINFO)";
    let cm = |key: &str| format!("CM_Get_DevNode_PropertyW({key})");

    // Group by unit, keeping Raw Input's order inside each group.
    let mut groups: Vec<(String, Vec<&RawDevice>)> = vec![];
    for d in raw {
        let key = unit_key(d);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(d),
            None => groups.push((key, vec![d])),
        }
    }

    let mut out = vec![];
    for (key, g) in groups {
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
        if !scope.includes_device(class, &id) {
            continue;
        }
        let pnp = g.iter().find_map(|d| d.pnp.as_ref());
        let enumerator = pnp.and_then(|p| p.enumerator.as_deref());
        let bluetooth = g.iter().any(|d| d.bluetooth);
        let transport_v = transport(enumerator, bluetooth);
        let idv = |v: Option<u16>, what: &str| match v {
            Some(v) => Value::measured(v, prov(LayerKind::Device, "Raw Input", raw_info)),
            None => Value::unknown(
                UnknownReason::NotExposed,
                Some(format!("Raw Input names no {what}")),
            ),
        };
        let field = |f| scope.fields.includes(&f);
        let layer = |l| scope.layers.includes(&l);
        let identity = DeviceIdentity {
            // Linux's bus numbers, so a bundle compares them across systems (BUS_USB, BUS_BLUETOOTH).
            bustype: match transport_v {
                Some(Transport::Usb) => Value::measured(
                    3,
                    prov(
                        LayerKind::Transport,
                        "CfgMgr32",
                        &cm("DEVPKEY_Device_EnumeratorName"),
                    ),
                ),
                Some(Transport::Bluetooth) => Value::measured(
                    5,
                    prov(
                        LayerKind::Transport,
                        "CfgMgr32",
                        &cm("DEVPKEY_Device_EnumeratorName"),
                    ),
                ),
                _ => Value::unknown(
                    UnknownReason::NotExposed,
                    Some("no Linux bus number for this enumerator".to_string()),
                ),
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
                None => Value::unknown(
                    UnknownReason::NotExposed,
                    Some("the device reports no name on its bus".to_string()),
                ),
            },
            uniq: None,
            sdl_guid: None,
        };
        let origin = match enumerator.map(str::to_ascii_uppercase).as_deref() {
            Some("ROOT" | "SWD") => Origin::Virtual {
                via: VirtualVia::Software,
                creator: None,
            },
            _ => Origin::Physical,
        };
        let correlation = pnp
            .and_then(|p| p.container_id.as_deref())
            .filter(|c| *c != NULL_CONTAINER)
            .map(|c| CorrelationKey {
                id: CorrelationId::PnpContainer { id: c.to_string() },
                confidence: Confidence::Measured,
            })
            .into_iter()
            .collect();
        let layers = LayerKind::ALL
            .iter()
            .copied()
            .filter(|l| layer(*l))
            .filter_map(|l| {
                layer_state(l, transport_v.is_some()).map(|availability| LayerState {
                    layer: l,
                    availability,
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
            origin,
            identity,
            transport: match transport_v {
                Some(t) => Value::measured(
                    t,
                    prov(
                        LayerKind::Transport,
                        "CfgMgr32",
                        &cm("DEVPKEY_Device_EnumeratorName"),
                    ),
                ),
                None => Value::unknown(
                    UnknownReason::NotExposed,
                    Some("Plug and Play names no enumerator".to_string()),
                ),
            },
            nodes: vec![],
            driver: None,
            hid: None,
            mapping: None,
            leds: None,
            battery: None,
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

    fn place(container: &str, enumerator: &str, name: Option<&str>) -> Option<PnpPlace> {
        Some(PnpPlace {
            container_id: Some(container.into()),
            enumerator: Some(enumerator.into()),
            bus_name: name.map(str::to_string),
            unit_hash: Some(stable_hash(&format!("{enumerator}-unit"))),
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
        let devs = devices(&machine(), &ProbeScope::everything(), 9);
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
            .find(|d| d.id.0.contains(KBD_CONTAINER))
            .unwrap();
        assert_eq!(usb.id.0, format!("input:win-{KBD_CONTAINER}/046d:c31c"));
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
                    id: KBD_CONTAINER.into()
                },
                confidence: Confidence::Measured
            }]
        );
    }

    #[test]
    fn a_pad_is_a_gamepad_with_its_ids() {
        let devs = devices(&machine(), &ProbeScope::everything(), 9);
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
        let devs = devices(&machine(), &ProbeScope::everything(), 9);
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
        let devs = devices(&machine(), &scope, 9);
        assert_eq!(devs.len(), 1);
        let mut scope = ProbeScope::everything();
        scope.fields = inputcaps_model::Selection::Only(vec![]);
        let devs = devices(&machine(), &scope, 9);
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
                bus_name: None,
                unit_hash: Some(format!("sha256:{hash}")),
            })
        };
        let mut mouse = RawDevice::from_interface(
            RawKind::Mouse,
            Some(r"\\?\HID#{cfa8b69e-5b4a-4cc0-b98b-8ba1a1f3f95a}#5&1a8c06af&0&0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd}"),
        );
        mouse.pnp = vmbus("a514f6c5411f9125");
        let mut kbd = RawDevice::from_interface(
            RawKind::Keyboard,
            Some(r"\\?\VMBUS#{f912ad6d-2b17-48ea-bd65-f927a61c7684}#{d34b2567-b9b6-42b9-8778-0a4ec0b955bf}#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}"),
        );
        kbd.pnp = vmbus("e0870d391765db97");
        let devs = devices(&[mouse, kbd], &ProbeScope::everything(), 9);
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

    #[test]
    fn ids_are_stable_and_unique() {
        let a = devices(&machine(), &ProbeScope::everything(), 1);
        let b = devices(&machine(), &ProbeScope::everything(), 2);
        let ids: Vec<_> = a.iter().map(|d| &d.id).collect();
        assert_eq!(ids, b.iter().map(|d| &d.id).collect::<Vec<_>>());
        let mut uniq = ids.clone();
        uniq.dedup();
        assert_eq!(uniq.len(), ids.len());
    }
}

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
    Sensitive, SensitiveKind, Source, Transport, UnknownReason, Value, VirtualVia,
};

use super::{NULL_CONTAINER, RawDevice, RawKind, software_enumerator};

/// The layers a Windows device answers itself; the rest say why they aren't read.
fn layer_state(layer: LayerKind, transport_known: bool, partial: bool) -> Option<Availability> {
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

/// Builds the devices in scope from Raw Input's entries, sorted by id.
pub fn devices(raw: &[RawDevice], scope: &ProbeScope, at: u64) -> Vec<Device> {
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
                (None, Some(s)) => Some(Sensitive::new(SensitiveKind::Serial, s.clone())),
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
                    id: Sensitive::new(SensitiveKind::Serial, c.to_string()),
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
        let layers = LayerKind::ALL
            .iter()
            .copied()
            .filter(|l| layer(*l))
            .filter_map(|l| {
                layer_state(l, transport_v.is_some(), partial).map(|availability| LayerState {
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
            other_classes,
            origin,
            identity,
            transport: match transport_v {
                Some(t) => Value::measured(t, enum_prov()),
                None => pnp_unknown(&pnp_error, "Plug and Play names no enumerator"),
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
        let devs = devices(&raw, &ProbeScope::everything(), 9);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].class.known(), Some(&DeviceClass::Keyboard));
        assert_eq!(devs[0].other_classes, [DeviceClass::Mouse]);
        // A scope asking for mice only still gets the receiver.
        let mut scope = ProbeScope::everything();
        scope.device_classes = inputcaps_model::Selection::Only(vec![DeviceClass::Mouse]);
        assert_eq!(devices(&raw, &scope, 9).len(), 1);
    }

    #[test]
    fn a_pad_on_a_software_bus_is_virtual() {
        // A ViGEm pad: USB-enumerated, under ViGEmBus, which is ROOT-enumerated.
        let mut p = place(PAD_CONTAINER, "USB", Some("Controller")).unwrap();
        p.parent_enumerator = Some("ROOT".into());
        let mut pad = hid(0x01, 0x05, "045e", "028e", Some(p));
        pad.xinput_interface = true;
        let devs = devices(&[pad], &ProbeScope::everything(), 9);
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
        let devs = devices(&[lost, half], &ProbeScope::everything(), 9);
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
        let devs = devices(&[usb, bt], &ProbeScope::everything(), 9);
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

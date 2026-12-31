// SPDX-License-Identifier: LGPL-2.1-or-later
//! Devices: the physical or virtual input devices an app can receive input from.
//!
//! One physical device is one [`Device`], however many nodes its driver creates (a DualSense gives
//! a pad, a motion sensor and a touchpad node). A virtual device that mirrors a physical one, such
//! as Steam's virtual pad, is its own [`Device`] whose [`Device::shadow_of`] names the original:
//! that link is how duplicate input is found.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::depth::{
    AppliedQuirk, Battery, ControllerMapping, HidDescriptor, KeyboardInfo, Led, LinkInfo,
};
use crate::path::InputPath;
use crate::redact::{Redact, RedactionPolicy, Sensitive};
use crate::remotes::IrReceiver;
use crate::scope::LayerKind;
use crate::value::{Confidence, UnknownReason, Value};

/// Stable device identifier, e.g. `input:usb-0000:00:14.0-2/054c:0ce6`. Built from the device's
/// physical location and ids, so it stays the same across probes while the device stays plugged
/// into the same port; never from a serial or address.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct DeviceId(pub String);

/// What kind of input device this is, by the evidence of its capabilities and udev tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceClass {
    /// A gamepad or controller with a standard layout (sticks, face buttons, triggers).
    Gamepad,
    /// A joystick, wheel, flight stick or other axis device without a gamepad layout.
    Joystick,
    /// A keyboard.
    Keyboard,
    /// A mouse or trackball.
    Mouse,
    /// A touchpad.
    Touchpad,
    /// A touchscreen.
    Touchscreen,
    /// A remote control: IR (rc-core, LIRC) or HDMI-CEC.
    Remote,
    /// A motion sensor or accelerometer node of its own.
    Sensor,
    /// A pen tablet.
    Tablet,
    /// Anything else with input nodes (power buttons, lid switches, consumer-control keys).
    Other,
}

/// The link between the device and the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    /// USB, wired.
    Usb,
    /// Bluetooth (classic or LE).
    Bluetooth,
    /// A 2.4 GHz wireless dongle (a USB receiver for a wireless device).
    Dongle,
    /// I2C or SPI (built-in touchpads, the Steam Deck's controls).
    I2c,
    /// A legacy or platform bus (PS/2, ACPI buttons, the platform bus).
    Platform,
    /// Infrared, through an rc-core receiver.
    Infrared,
    /// HDMI-CEC.
    Cec,
    /// A virtual device created in software (uinput, uhid).
    Virtual,
    /// Something else, named.
    Other(String),
}

/// Who created a virtual device, when it is one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// A physical device, bound by a kernel driver.
    Physical,
    /// A device created in software.
    Virtual {
        /// Through which kernel interface.
        via: VirtualVia,
        /// The program that created it, when it can be told.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        creator: Option<Value<crate::snapshot::Remapper>>,
    },
}

/// Kernel interfaces that create virtual input devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VirtualVia {
    /// `/dev/uinput`: an evdev device with no HID layer.
    Uinput,
    /// `/dev/uhid`: a HID device that real HID drivers bind to.
    Uhid,
    /// A device a program enumerates in software (Windows' `ROOT` and `SWD` enumerators, e.g.
    /// remote-desktop input or a virtual controller driver). Added in 1.2.
    Software,
}

/// One device with everything reported about it (within the probe scope).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
    /// Stable identifier.
    pub id: DeviceId,
    /// Class, with how it was decided.
    pub class: Value<DeviceClass>,
    /// Other classes the same unit holds, when one device stands for several that can't be told
    /// apart (Windows: a wireless receiver whose keyboard and mouse share one Plug and Play
    /// container). A scope that asks for any of them includes the device. Added in 1.2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_classes: Vec<DeviceClass>,
    /// Physical or virtual, and who made it.
    pub origin: Origin,
    /// Identity: ids, name, serial.
    pub identity: DeviceIdentity,
    /// The link to the host.
    pub transport: Value<Transport>,
    /// The device's nodes, when the nodes field group is in scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<Node>,
    /// The kernel driver, when the driver field group is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<Value<DriverInfo>>,
    /// The HID report descriptor's summary, for HID devices when capabilities are in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hid: Option<Value<HidDescriptor>>,
    /// The controller mapping, for gamepads and joysticks when the mapping layer is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping: Option<Value<ControllerMapping>>,
    /// LEDs, when the LEDs field group is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leds: Option<Value<Vec<Led>>>,
    /// The device's own battery, when the battery field group is in scope and it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<Value<Battery>>,
    /// The link's polling interval, for USB devices when the link field group is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Value<LinkInfo>>,
    /// Keyboard layout and analogue switches, for keyboards when the keyboard field group is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<KeyboardInfo>,
    /// The IR receiver (rc-core), for remotes when the remotes field group is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ir: Option<Value<IrReceiver>>,
    /// Stick rest positions against the deadzone (opt-in: `ProbeOptions::drift_sample`), for pads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<Value<Vec<crate::depth::StickRest>>>,
    /// Quirk-pack entries that applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quirks: Vec<AppliedQuirk>,
    /// The physical device this virtual one mirrors, when it is a shadow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_of: Option<ShadowLink>,
    /// Keys that join this device across layers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub correlation: Vec<CorrelationKey>,
    /// Whether each layer could be read for this device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<LayerState>,
    /// Input paths per app API, when in scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<InputPath>,
}

/// A device's identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceIdentity {
    /// Bus type as the kernel reports it (`BUS_USB` is 3, `BUS_BLUETOOTH` 5).
    pub bustype: Value<u16>,
    /// Vendor id.
    pub vendor: Value<u16>,
    /// Product id.
    pub product: Value<u16>,
    /// Version.
    pub version: Value<u16>,
    /// Name the device or driver reports. Redacted only when it is a user-chosen name.
    pub name: Value<DeviceName>,
    /// The `uniq` string (often a serial or a Bluetooth address); always sensitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uniq: Option<Sensitive>,
    /// The SDL GUID built from the ids, as SDL computes it for its mapping database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdl_guid: Option<String>,
}

/// A device name: a product or driver name in the clear, or a user-chosen name that is sensitive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceName {
    /// A product or driver name, not personal.
    Plain(String),
    /// A user-chosen name (e.g. a Bluetooth alias).
    Personal(Sensitive),
}

/// Kinds of device node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    /// `/dev/input/eventN`.
    Evdev,
    /// `/dev/input/jsN` (the legacy joystick interface).
    Joystick,
    /// `/dev/hidrawN`.
    Hidraw,
    /// `/dev/lircN`.
    Lirc,
    /// `/dev/cecN`.
    Cec,
}

/// What an evdev node is for, among a device's several nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeRole {
    /// The main buttons and axes.
    Primary,
    /// Accelerometer and gyroscope (`INPUT_PROP_ACCELEROMETER`).
    Motion,
    /// A touchpad surface on a controller.
    Touchpad,
    /// Extra keys (consumer control, system control).
    Keys,
    /// Not decided.
    Unknown,
}

/// One device node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    /// Kind.
    pub kind: NodeKind,
    /// Path as seen by the probed system, e.g. `/dev/input/event3`.
    pub path: String,
    /// Role among the device's nodes.
    pub role: NodeRole,
    /// Whether this process may open it, and if not, why.
    pub access: Availability,
    /// Capabilities, for evdev nodes when the capabilities field group is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Value<EvdevCapabilities>>,
}

/// What an evdev node exposes, from read-only ioctls (never from its event stream).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EvdevCapabilities {
    /// Event types (`EV_KEY`, `EV_ABS`, …) by name.
    pub event_types: Vec<String>,
    /// Number of keys and buttons.
    pub keys: u32,
    /// Absolute axes by name (`ABS_X`, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abs_axes: Vec<String>,
    /// Relative axes by name (`REL_X`, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rel_axes: Vec<String>,
    /// Force-feedback effects by name (`FF_RUMBLE`, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ff_effects: Vec<String>,
    /// Input properties by name (`INPUT_PROP_ACCELEROMETER`, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<String>,
    /// Ranges of the absolute axes, from the node (`EVIOCGABS`); empty when the node can't be
    /// opened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abs_info: Vec<AbsInfo>,
    /// Key repeat, from the node (`EVIOCGREP`), for devices that repeat keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<KeyRepeat>,
}

/// One absolute axis's range (`struct input_absinfo`, without the current value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AbsInfo {
    /// Axis name, e.g. `ABS_X`.
    pub axis: String,
    /// Minimum.
    pub min: i32,
    /// Maximum.
    pub max: i32,
    /// Noise filter: changes smaller than this are dropped.
    pub fuzz: i32,
    /// Dead zone around the centre.
    pub flat: i32,
    /// Units per millimetre (or per radian for rotation axes).
    pub resolution: i32,
}

/// Key repeat settings of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyRepeat {
    /// Delay before the first repeat, in milliseconds.
    pub delay_ms: u32,
    /// Time between repeats, in milliseconds.
    pub period_ms: u32,
}

/// The kernel driver bound to a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriverInfo {
    /// Driver name, e.g. `playstation` or `hid-generic`.
    pub name: String,
    /// Kernel module, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// Whether this is a generic fallback driver (`hid-generic`) for a device that has a specific
    /// one; `None` when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<bool>,
    /// The driver's version, where the system states one (Windows: the driver package's
    /// `DriverVersion`). Added in 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// The link from a virtual device to the physical one it mirrors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShadowLink {
    /// The physical device.
    pub device: DeviceId,
    /// Measured when the remapper says so; inferred when matched by ids, name or timing.
    pub confidence: Confidence,
    /// What matched, e.g. `steam virtual pad 28de:11ff; physical pad grabbed by steam`.
    pub evidence: String,
}

/// A key that identifies this device in one layer, with how sure the join is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CorrelationKey {
    /// The key.
    pub id: CorrelationId,
    /// Measured when the layer states the key directly; inferred when matched heuristically.
    pub confidence: Confidence,
}

/// Identifiers used to join a device across layers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CorrelationId {
    /// The sysfs path of the input device (`/sys/devices/…/input/inputN`).
    Sysfs {
        /// The path.
        path: String,
    },
    /// The HID device (`/sys/bus/hid/devices/<bus>:<vendor>:<product>.<number>`).
    Hid {
        /// The HID device name.
        name: String,
    },
    /// The USB device (`bus-port` path, e.g. `3-2`).
    Usb {
        /// Bus and port path.
        port: String,
    },
    /// A Bluetooth device by address.
    Bluetooth {
        /// The address (sensitive).
        address: Sensitive,
    },
    /// A CEC device by physical address (e.g. `1.0.0.0`).
    Cec {
        /// Physical address.
        physical_address: String,
    },
    /// The Plug and Play container that groups one physical unit's interfaces on Windows
    /// (`DEVPKEY_Device_ContainerId`, lower case without braces; the null container is never a
    /// key). The form the caps libraries share. Sensitive with the serial kind: a USB container
    /// id is usually derived from the unit's serial number, the same on every PC. Added in 1.2.
    PnpContainer {
        /// The container's GUID (sensitive).
        id: Sensitive,
    },
}

/// One layer's state for a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerState {
    /// The layer.
    pub layer: LayerKind,
    /// Whether it could be read.
    pub availability: Availability,
}

/// Whether a layer could be read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Availability {
    /// Fully read.
    Read,
    /// Partly read; see the unknown fields.
    Partial,
    /// Not readable.
    Unknown {
        /// Why.
        reason: UnknownReason,
        /// Detail, e.g. the missing permission.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
}

impl Redact for Device {
    fn redact(&mut self, policy: &RedactionPolicy) {
        self.identity.redact(policy);
        self.correlation.redact(policy);
    }
}

impl Redact for DeviceIdentity {
    fn redact(&mut self, policy: &RedactionPolicy) {
        self.name.redact(policy);
        self.uniq.redact(policy);
    }
}

impl Redact for DeviceName {
    fn redact(&mut self, policy: &RedactionPolicy) {
        if let Self::Personal(s) = self {
            s.redact(policy);
        }
    }
}

impl Redact for CorrelationKey {
    fn redact(&mut self, policy: &RedactionPolicy) {
        match &mut self.id {
            CorrelationId::Bluetooth { address } => address.redact(policy),
            CorrelationId::PnpContainer { id } => id.redact(policy),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redact::{SensitiveKind, SensitiveValue};
    use crate::value::{Provenance, Source};

    fn prov() -> Provenance {
        Provenance {
            layer: LayerKind::Device,
            source: Source::file("/sys/class/input/input3/name"),
            read_at_ms: 0,
        }
    }

    #[test]
    fn redaction_reaches_uniq_names_and_addresses() {
        let mut d = DeviceIdentity {
            bustype: Value::measured(5, prov()),
            vendor: Value::measured(0x054c, prov()),
            product: Value::measured(0x0ce6, prov()),
            version: Value::measured(0x8100, prov()),
            name: Value::measured(
                DeviceName::Personal(Sensitive::new(SensitiveKind::DeviceName, "Alex's pad")),
                prov(),
            ),
            uniq: Some(Sensitive::new(
                SensitiveKind::BluetoothAddress,
                "00:00:5e:00:53:01",
            )),
            sdl_guid: None,
        };
        d.redact(&RedactionPolicy::default());
        let Some(DeviceName::Personal(n)) = d.name.known() else {
            panic!("name kept its kind")
        };
        assert_eq!(n.value, SensitiveValue::Redacted("redacted".into()));
        assert!(matches!(
            &d.uniq.as_ref().unwrap().value,
            SensitiveValue::Redacted(h) if h.starts_with("sha256:")
        ));
    }
}

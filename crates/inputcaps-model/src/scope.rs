// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-model/src/scope.rs;
// layers, field groups and selections adapted to input devices.
//! Probe scope: what the application asks for. Information on-demand is built into the API shape:
//! every probe takes a [`ProbeScope`], and nothing outside it is read, cached or reported.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::device::{DeviceClass, DeviceId};
use crate::path::AppApi;

/// A selection of items: everything, or only the listed ones. An empty `Only` selects nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "select", content = "items", rename_all = "snake_case")]
pub enum Selection<T> {
    /// Every item.
    All,
    /// Only these items.
    Only(Vec<T>),
}

impl<T: PartialEq> Selection<T> {
    /// Whether `item` is selected.
    pub fn includes(&self, item: &T) -> bool {
        match self {
            Self::All => true,
            Self::Only(items) => items.contains(item),
        }
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Only(items) if items.is_empty())
    }
}

/// The layers InputCaps reads, from the device to the app's sandbox.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    /// The device itself: identity, HID report descriptor, battery, LEDs.
    Device,
    /// The link to the host: USB, Bluetooth, a 2.4 GHz dongle, i2c, IR or CEC.
    Transport,
    /// The kernel driver bound to the device (`hid-playstation`, `xpad`, `hid-generic`, rc-core).
    KernelDriver,
    /// evdev, joystick, hidraw, lirc and CEC nodes and what each exposes.
    Nodes,
    /// Button and axis mapping: the SDL mapping database, the kernel's defaults.
    Mapping,
    /// Software between device and app: Steam Input, InputPlumber, other uinput devices, grabs.
    Remapper,
    /// The seat: logind, udev ACLs (`uaccess`), groups and node permissions.
    Seat,
    /// Environment: sandbox, permissions, distro, kernel.
    Environment,
}

impl LayerKind {
    /// Every layer, in order from device to app.
    pub const ALL: [LayerKind; 8] = [
        Self::Device,
        Self::Transport,
        Self::KernelDriver,
        Self::Nodes,
        Self::Mapping,
        Self::Remapper,
        Self::Seat,
        Self::Environment,
    ];
}

/// Groups of fields an application can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldGroup {
    /// Device identity: ids, names, transport, correlation keys.
    Identity,
    /// The device's nodes (evdev, joystick, hidraw, lirc, CEC).
    Nodes,
    /// Capabilities: keys, buttons, axes, properties.
    Capabilities,
    /// Kernel driver in use and whether it is the specific one.
    Driver,
    /// Controller mapping (SDL database, kernel default).
    Mapping,
    /// Force feedback (rumble).
    ForceFeedback,
    /// Motion sensors.
    Motion,
    /// Touchpads and touch surfaces.
    Touch,
    /// LEDs (player indicators, light bars).
    Leds,
    /// Battery level and charging state.
    Battery,
    /// Keyboard layout and key repeat (never key contents).
    Keyboard,
    /// Link quality: USB polling interval, Bluetooth, dongles.
    Link,
    /// IR protocols and keymaps; CEC addresses and forwarding.
    Remotes,
    /// Virtual devices that mirror a physical one (Steam, InputPlumber).
    Shadows,
    /// Input paths per app API.
    Paths,
    /// Diagnostic findings.
    Findings,
}

/// What a probe may read and report. Build it with [`ProbeScope::nothing`] and the `with_*`
/// methods, or start from [`ProbeScope::everything`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProbeScope {
    /// Device classes to consider.
    pub device_classes: Selection<DeviceClass>,
    /// Specific devices (by id) to consider.
    pub devices: Selection<DeviceId>,
    /// Layers to read.
    pub layers: Selection<LayerKind>,
    /// Field groups to report.
    pub fields: Selection<FieldGroup>,
    /// App APIs to compute input paths for.
    pub app_apis: Selection<AppApi>,
}

impl ProbeScope {
    /// Selects nothing. Add what the application needs with the `with_*` methods.
    pub fn nothing() -> Self {
        Self {
            device_classes: Selection::Only(vec![]),
            devices: Selection::All,
            layers: Selection::Only(vec![]),
            fields: Selection::Only(vec![]),
            app_apis: Selection::Only(vec![]),
        }
    }

    /// Selects everything the library can read (passive probes only; opt-ins stay separate calls).
    pub fn everything() -> Self {
        Self {
            device_classes: Selection::All,
            devices: Selection::All,
            layers: Selection::All,
            fields: Selection::All,
            app_apis: Selection::All,
        }
    }

    /// Adds a device class.
    pub fn with_class(mut self, class: DeviceClass) -> Self {
        push(&mut self.device_classes, class);
        self
    }

    /// Restricts to one more specific device.
    pub fn with_device(mut self, id: DeviceId) -> Self {
        match &mut self.devices {
            Selection::All => self.devices = Selection::Only(vec![id]),
            Selection::Only(v) => v.push(id),
        }
        self
    }

    /// Adds a layer.
    pub fn with_layer(mut self, layer: LayerKind) -> Self {
        push(&mut self.layers, layer);
        self
    }

    /// Adds a field group.
    pub fn with_field(mut self, field: FieldGroup) -> Self {
        push(&mut self.fields, field);
        self
    }

    /// Adds an app API.
    pub fn with_app_api(mut self, api: AppApi) -> Self {
        push(&mut self.app_apis, api);
        self
    }

    /// Whether a device of this class and id is in scope.
    pub fn includes_device(&self, class: DeviceClass, id: &DeviceId) -> bool {
        self.device_classes.includes(&class) && self.devices.includes(id)
    }
}

fn push<T: PartialEq>(sel: &mut Selection<T>, item: T) {
    if let Selection::Only(items) = sel
        && !items.contains(&item)
    {
        items.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_selects_nothing() {
        let s = ProbeScope::nothing();
        assert!(!s.layers.includes(&LayerKind::Device));
        assert!(!s.includes_device(DeviceClass::Gamepad, &DeviceId("input:usb/1".into())));
    }

    #[test]
    fn builder_adds_only_what_was_asked() {
        let s = ProbeScope::nothing()
            .with_class(DeviceClass::Gamepad)
            .with_layer(LayerKind::Mapping)
            .with_field(FieldGroup::Battery);
        assert!(s.layers.includes(&LayerKind::Mapping));
        assert!(!s.layers.includes(&LayerKind::Remapper));
        assert!(s.fields.includes(&FieldGroup::Battery));
        assert!(!s.fields.includes(&FieldGroup::Keyboard));
        assert!(!s.includes_device(DeviceClass::Keyboard, &DeviceId("input:x".into())));
    }

    #[test]
    fn device_restriction() {
        let id = DeviceId("input:usb/1".into());
        let s = ProbeScope::everything().with_device(id.clone());
        assert!(s.includes_device(DeviceClass::Gamepad, &id));
        assert!(!s.includes_device(DeviceClass::Gamepad, &DeviceId("input:usb/2".into())));
    }
}

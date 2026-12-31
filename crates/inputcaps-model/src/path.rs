// SPDX-License-Identifier: LGPL-2.1-or-later
//! Input paths: how input from one device reaches an app through one API, layer by layer.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::device::{Availability, DeviceId};
use crate::finding::FindingCode;
use crate::scope::LayerKind;

/// The API an app reads input through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppApi {
    /// SDL's gamepad and joystick APIs (evdev underneath, with the mapping database).
    Sdl,
    /// evdev nodes read directly (or through libevdev).
    Evdev,
    /// libinput, through the compositor (keyboards, mice, touch).
    Compositor,
    /// The browser Gamepad API (Chromium, Firefox, embedded web views).
    BrowserGamepad,
    /// hidraw read directly (vendor features, Steam's own driver).
    Hidraw,
    /// LIRC's socket or `/dev/lirc*`.
    Lirc,
    /// The CEC framework (`/dev/cec*`, libcec).
    Cec,
    /// Windows' Raw Input (`WM_INPUT`): keyboards, mice and HID collections. Added in 1.2.
    RawInput,
    /// XInput: up to four Xbox-style controllers, without ids. Added in 1.2.
    #[serde(rename = "xinput")]
    XInput,
    /// Windows.Gaming.Input (`RawGameController`, `Gamepad`). Added in 1.2.
    GamingInput,
    /// GameInput, when the app has brought its runtime. Added in 1.2.
    #[serde(rename = "gameinput")]
    GameInput,
}

/// One device's path to the app through one API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InputPath {
    /// The API.
    pub app_api: AppApi,
    /// Hops in order, device first.
    pub hops: Vec<Hop>,
    /// Whether input from this device reaches the app at all through this API.
    pub reaches_app: Availability,
    /// Other devices whose input the app would also receive for the same presses (duplicates).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub duplicates: Vec<DeviceId>,
}

/// One hop in an input path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hop {
    /// The layer.
    pub layer: LayerKind,
    /// Short label, e.g. `hid-playstation`, `/dev/input/event5`, `steam virtual pad`.
    pub label: String,
    /// Whether this hop could be read.
    pub availability: Availability,
    /// What is lost, duplicated or relabelled here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub losses: Vec<Loss>,
}

/// Something lost at a hop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Loss {
    /// Kind of loss.
    pub kind: LossKind,
    /// Detail, e.g. `touchpad node not mapped`.
    pub detail: String,
    /// The finding that explains it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<FindingCode>,
}

/// Kinds of loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LossKind {
    /// Input doesn't arrive (no access, grabbed, hidden).
    Blocked,
    /// Input arrives twice (a shadow device and the original).
    Duplicated,
    /// Buttons or axes arrive under other names (no mapping, a fallback driver).
    Relabelled,
    /// A feature is missing (motion, touchpad, rumble, LEDs, battery).
    FeatureMissing,
    /// Latency or polling worse than the device can do.
    Degraded,
}

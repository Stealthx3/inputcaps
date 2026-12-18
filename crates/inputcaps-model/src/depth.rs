// SPDX-License-Identifier: MIT OR Apache-2.0
//! Device depth (phase 3): what a device can really do beyond its nodes. The HID report descriptor
//! summary, LEDs, battery, the controller mapping, the link's polling interval, keyboard facts, and
//! the quirk entries that applied. Every part is read passively (sysfs and files); none writes to a
//! device or reads its event stream.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::value::Value;

/// A summary of the HID report descriptor (sysfs `report_descriptor`). Never report contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HidDescriptor {
    /// Top-level application collections, e.g. `gamepad`, `keyboard`, `consumer_control`, `vendor`.
    pub applications: Vec<String>,
    /// Reports the descriptor declares, with their payload sizes.
    pub reports: Vec<HidReport>,
    /// Whether any vendor-defined usage page appears (drivers talk to such devices in raw reports).
    pub vendor_defined: bool,
}

/// Direction of a HID report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HidReportKind {
    /// Device to host.
    Input,
    /// Host to device.
    Output,
    /// Either way, on request.
    Feature,
}

/// One HID report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HidReport {
    /// Direction.
    pub kind: HidReportKind,
    /// Report id; 0 when the descriptor uses none.
    pub id: u8,
    /// Payload size in bytes, the id byte excluded.
    pub bytes: u32,
}

/// One LED the kernel driver exposes (`/sys/class/leds`). Its state is never written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Led {
    /// The LED's name without the input-device prefix, e.g. `white:player-1` or `capslock`.
    pub name: String,
    /// Colour from the name (`white`, `rgb`), when the name carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Function from the name: `player-1`, `indicator`, `capslock`.
    pub function: String,
    /// Highest brightness the driver accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_brightness: Option<u32>,
}

/// A device's own battery (`power_supply` with scope `Device`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Battery {
    /// Charge in percent, when the driver gives a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_percent: Option<u8>,
    /// Charge as a level (`Low`, `Normal`, `Full`, …) when the driver gives only that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_level: Option<String>,
    /// `Charging`, `Discharging`, `Full`, `Not charging` or `Unknown`, as the kernel reports it;
    /// absent when the driver has no status attribute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Whether a battery is present, when the driver says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub present: Option<bool>,
}

/// One stick axis at rest, against the deadzone the driver declares (`EVIOCGABS` flat and fuzz).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StickRest {
    /// The axis (`ABS_X`, `ABS_Y`, `ABS_RX`, `ABS_RY`).
    pub axis: String,
    /// The middle of the axis' range.
    pub center: i32,
    /// The position at rest: the kernel's last value (`EVIOCGABS`), or the mean of a sample.
    pub rest: i32,
    /// The driver's deadzone (`flat`).
    pub flat: i32,
    /// The driver's noise filter (`fuzz`).
    pub fuzz: i32,
    /// Distance from the centre in per cent of half the range (rounded).
    pub offset_percent: u8,
    /// Whether `rest` comes from a sample of the axis' events rather than the kernel's last value.
    pub sampled: bool,
    /// Whether the offset passes the drift threshold (beyond `flat` and twice `fuzz`, and at least
    /// 8 % of half the range).
    pub drifting: bool,
}

/// How a controller's buttons and axes reach an app that uses SDL's mapping database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ControllerMapping {
    /// Mapped, unmapped, or left to the kernel's standard layout.
    pub state: MappingState,
    /// The source whose entry matched, when mapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<MappingSource>,
    /// How the entry's GUID matched the device's, when mapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched: Option<GuidMatch>,
    /// The entry's name, when mapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The mapping as SDL would return it for this GUID, when mapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping: Option<String>,
}

/// Mapping states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingState {
    /// An entry in the mapping database matches.
    Mapped,
    /// No entry matches, and the kernel's layout isn't the standard gamepad one.
    Unmapped,
    /// No entry matches, but the kernel exposes the standard gamepad layout (`BTN_SOUTH`, two
    /// sticks), from which SDL builds a mapping of its own.
    KernelDefault,
}

/// Where a mapping came from, highest priority first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingSource {
    /// The application (`ProbeOptions::mappings`).
    App,
    /// `SDL_GAMECONTROLLERCONFIG` or `SDL_GAMECONTROLLERCONFIG_FILE`.
    Environment,
    /// A system copy of the database.
    System,
    /// The database snapshot bundled with InputCaps.
    Bundled,
}

/// How a database GUID matched the device's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GuidMatch {
    /// All sixteen bytes, the name CRC included.
    Exact,
    /// The entry carries no name CRC (SDL before 2.26).
    CrcIgnored,
    /// Matched with the version ignored.
    VersionIgnored,
}

/// The link's timing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinkInfo {
    /// USB speed in Mbit/s as sysfs prints it (`1.5`, `12`, `480`, `5000`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_speed_mbps: Option<String>,
    /// The fastest interrupt-in endpoint's polling interval in microseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polling_interval_us: Option<u32>,
    /// The report rate that interval allows, in Hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_report_rate_hz: Option<u32>,
}

/// Keyboard facts. Never key contents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyboardInfo {
    /// The keyboard layout (XKB layout names, comma-separated as XKB writes them).
    pub layout: Value<String>,
    /// Whether the keys are analogue (Hall-effect or optical with travel), from the quirk pack.
    pub analogue_switches: Value<bool>,
}

/// A quirk-pack entry that applied to a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AppliedQuirk {
    /// The entry's id.
    pub id: String,
    /// What it says.
    pub description: String,
    /// The pack it came from (`bundled`, or a directory).
    pub origin: String,
    /// Where its facts come from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Its effects.
    pub effects: Vec<QuirkEffect>,
}

/// One fact a quirk entry adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum QuirkEffect {
    /// The kernel has a driver for this device; binding anything else is a fallback.
    SpecificDriver {
        /// Driver name as sysfs shows it (`playstation`, `nintendo`, `xpad`).
        driver: String,
        /// Its module (`hid_playstation`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        module: Option<String>,
    },
    /// The keyboard has analogue switches.
    AnalogueSwitches,
    /// A 2.4 GHz dongle: the device behind it, which the dongle's ids don't name.
    WirelessDongle {
        /// What is behind the dongle.
        device: String,
    },
    /// A note for people.
    Note {
        /// The text.
        text: String,
    },
}

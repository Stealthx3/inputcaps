// SPDX-License-Identifier: LGPL-2.1-or-later
//! What Windows' input APIs report, one API at a time.
//!
//! Windows has several input APIs that see different devices and say different things about them.
//! None is taken as the primary one: each [`Source`] is asked on its own, and its answer is kept
//! apart from the others'. [`Sightings`] only counts where the same model (vendor and product id)
//! turns up; it never claims that two entries are the same unit, because no id shared by the APIs
//! says so.
//!
//! Passive, as everywhere in InputCaps: device lists and capabilities only. No raw input is
//! registered for, no controller state, key or mouse event is read, and nothing is sent to a device
//! (rumble, LEDs, output reports).
//!
//! The types and the parsing build on every system, so they are tested on every system; the reads
//! run on Windows only.

use serde::{Deserialize, Serialize};

pub mod devices;
pub(crate) mod events;
// Built everywhere, so that the layout checks run everywhere; used on Windows only, and some of its
// fields only hold a place.
#[allow(dead_code)]
mod gameinput_abi;
// Likewise, so that the calls are tested everywhere.
#[cfg_attr(not(windows), allow(dead_code))]
mod gameinput_call;
#[cfg(windows)]
mod gameinput_live;
#[cfg(windows)]
mod live;

/// The devices in scope on the running Windows system, and whether they could be read.
/// The options bound Windows.Gaming.Input's watch and GameInput's answer (their backends' deadlines),
/// and say whether GameInput may be loaded.
#[cfg(windows)]
pub(crate) fn live_devices(
    scope: &inputcaps_model::ProbeScope,
    at: u64,
    opts: &crate::ProbeOptions,
) -> (Vec<inputcaps_model::Device>, inputcaps_model::Availability) {
    live::devices(scope, at, opts)
}

/// The devices of a Windows capture, as [`live_devices`] would describe them. A capture never asks
/// GameInput for controllers, so its path says that it wasn't asked.
pub(crate) fn captured_devices(
    captured: &Result<WindowsFacts, String>,
    scope: &inputcaps_model::ProbeScope,
    at: u64,
) -> (Vec<inputcaps_model::Device>, inputcaps_model::Availability) {
    use inputcaps_model::{Availability, UnknownReason};
    let unread = |reason, detail: &str| {
        let detail = Some(detail.to_string());
        (vec![], Availability::Unknown { reason, detail })
    };
    let facts = match captured {
        Ok(f) => f,
        Err(e) => return unread(UnknownReason::ReadError, e),
    };
    let raw = match &facts.raw_input {
        Some(Answer::Read { facts }) => &facts.devices,
        Some(Answer::Unavailable { detail }) => {
            let hidden = raw_list_hidden(0, Some(0)).as_ref() == Some(detail);
            let reason = if hidden {
                UnknownReason::NoSession
            } else {
                UnknownReason::ReadError
            };
            return unread(reason, detail);
        }
        None => {
            return unread(
                UnknownReason::NotExposed,
                "the capture has no Raw Input list",
            );
        }
    };
    let apis = devices::ControllerApis {
        xinput: facts
            .xinput
            .as_ref()
            .filter(|_| devices::wants_xinput(raw, scope)),
        gaming_input: facts
            .gaming_input
            .as_ref()
            .filter(|_| devices::wants_controller_apis(raw, scope)),
        gameinput: None,
    };
    (devices::devices(raw, &apis, scope, at), Availability::Read)
}

/// The capture entry (`commands/<name>.json`) that holds [`WindowsFacts`].
pub const CAPTURED: &str = "inputcaps-windows";

/// The facts of a Windows capture, or why they can't be used; `None` for the running system and for
/// captures of other systems. Plain data, so a Windows capture replays on every system.
pub(crate) fn captured(root: &crate::SystemRoot) -> Option<Result<WindowsFacts, String>> {
    let (cmd, out) = root.captured_command(CAPTURED)?;
    let Some(bytes) = out else {
        let why = cmd.skipped;
        return Some(Err(why.unwrap_or_else(|| "the capture has no facts".into())));
    };
    Some(match serde_json::from_slice::<WindowsFacts>(&bytes) {
        Ok(f) if f.format == FACTS_FORMAT => Ok(f),
        Ok(f) => Err(format!("{CAPTURED}.json: unknown format {}", f.format)),
        Err(e) => Err(format!("{CAPTURED}.json: {e}")),
    })
}

/// Identifies this document's layout.
pub const FACTS_FORMAT: &str = "inputcaps-windows-facts-v1";

/// One of Windows' input APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Raw Input: every keyboard, mouse and HID collection.
    RawInput,
    /// XInput: up to four Xbox-style controllers, without vendor or product ids.
    XInput,
    /// Windows.Gaming.Input (`RawGameController`): every game controller Windows recognises.
    GamingInput,
    /// GameInput: only whether its runtime is there.
    GameInput,
}

impl Source {
    /// Every source.
    pub const ALL: [Self; 4] = [
        Self::RawInput,
        Self::XInput,
        Self::GamingInput,
        Self::GameInput,
    ];

    /// The name used in the facts and by `inputcaps windows-facts --source`.
    pub fn name(self) -> &'static str {
        match self {
            Self::RawInput => "raw_input",
            Self::XInput => "xinput",
            Self::GamingInput => "gaming_input",
            Self::GameInput => "gameinput",
        }
    }

    /// The source of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// What one source answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Answer<T> {
    /// It was read.
    Read {
        /// What it said.
        facts: T,
    },
    /// It couldn't be read; that says nothing about which devices exist.
    Unavailable {
        /// Why.
        detail: String,
    },
}

impl<T> Answer<T> {
    /// The facts, when read.
    pub fn facts(&self) -> Option<&T> {
        match self {
            Self::Read { facts } => Some(facts),
            Self::Unavailable { .. } => None,
        }
    }
}

/// Everything asked for. A source that wasn't asked is absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsFacts {
    /// [`FACTS_FORMAT`].
    pub format: String,
    /// The system and this process.
    pub system: SystemFacts,
    /// Raw Input's device list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Answer<RawInputFacts>>,
    /// XInput's slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xinput: Option<Answer<XInputFacts>>,
    /// Windows.Gaming.Input's controllers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gaming_input: Option<Answer<GamingInputFacts>>,
    /// GameInput's runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gameinput: Option<Answer<GameInputFacts>>,
    /// Where the same model turns up.
    pub sightings: Sightings,
}

/// The system and this process.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemFacts {
    /// Windows' version, when it could be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<OsVersion>,
    /// Whether the process runs in an AppContainer (an MSIX or UWP app), when it could be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_container: Option<bool>,
}

/// Windows' version numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OsVersion {
    /// Major version (10 for Windows 10 and 11).
    pub major: u32,
    /// Minor version.
    pub minor: u32,
    /// Build, e.g. 26200.
    pub build: u32,
}

/// Raw Input's device list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawInputFacts {
    /// One entry per interface; one physical device often has several.
    pub devices: Vec<RawDevice>,
}

/// What Raw Input calls a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawKind {
    /// A mouse.
    Mouse,
    /// A keyboard.
    Keyboard,
    /// Any other HID collection: gamepads, joysticks, media keys and so on.
    Hid,
}

/// One Raw Input device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawDevice {
    /// Kind.
    pub kind: RawKind,
    /// The device interface's name, as Windows gives it. It can hold a Bluetooth address: the
    /// library collects and the app censors (owner, 30 Dec), as `windows-facts` does with
    /// [`mask_addresses`] before printing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    /// Vendor id, four hex digits. From the HID attributes, or for keyboards and mice from the
    /// interface name (absent when it names none, as for PS/2 and remote-desktop devices).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_id: Option<String>,
    /// Product id, likewise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_id: Option<String>,
    /// HID version number, four hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// HID usage page of the top-level collection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_page: Option<u16>,
    /// HID usage of the top-level collection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<u16>,
    /// What that usage means, for the ones that matter to input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_name: Option<String>,
    /// The interface name carries `IG_`: the device is an XInput controller too, so an app that
    /// reads both APIs gets its input twice.
    pub xinput_interface: bool,
    /// The interface name shows a Bluetooth HID service.
    pub bluetooth: bool,
    /// For mice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouse: Option<MouseFacts>,
    /// For keyboards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<KeyboardFacts>,
    /// Where the interface sits in Plug and Play, which groups it with the others of its unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pnp: Option<PnpPlace>,
    /// A HID collection's capabilities (HID entries only: Raw Input has no preparsed data for
    /// its keyboard and mouse entries).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hid_caps: Option<HidCaps>,
    /// Why a HID collection's capabilities are missing: the call that failed, with its code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hid_caps_error: Option<String>,
    /// Why details are missing, when a call failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where a Raw Input interface sits in Plug and Play (Configuration Manager).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PnpPlace {
    /// `DEVPKEY_Device_ContainerId`, lower case without braces: one physical unit's interfaces
    /// share it. Absent, or [`NULL_CONTAINER`] for parts of the computer itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    /// The enumerator of the outermost device in the same container (`USB`, `BTHENUM`,
    /// `BTHLEDEVICE`, `ACPI`, `ROOT`, `SWD`, …): how the unit reaches the computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enumerator: Option<String>,
    /// The name the device reports on its bus (`DEVPKEY_Device_BusReportedDeviceDesc`), from the
    /// nearest device in the container that has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus_name: Option<String>,
    /// A hash of the outermost device's instance id, so a unit with no container of its own (the
    /// computer's keyboard, touchpad) still gets a stable id. The instance id itself isn't kept;
    /// the serial or address in it is, below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_hash: Option<String>,
    /// The enumerator of the device above the unit: the bus it hangs on. A software bus (`ROOT`,
    /// `SWD`) means the unit is virtual, as a ViGEm pad under ViGEmBus is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_enumerator: Option<String>,
    /// A USB unit's serial number, from its instance id ([`serial_in_instance`]). Sensitive: the
    /// library collects it and the app censors it, as Linux's `uniq`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// A Bluetooth unit's address, six lower-case hex pairs joined by `:`, as Linux writes it in `uniq`
    /// ([`bluetooth_address_in_instance`]). Sensitive, likewise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bluetooth_address: Option<String>,
    /// The driver service nearest the interface, walking up the unit (`HidUsb`, `HidBth`,
    /// `xusb22`, `i8042prt`, a vendor's), past the generic keyboard and mouse class drivers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// That driver's `DriverVersion`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
    /// Why the place is incomplete, with Configuration Manager's code, when a call failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The HID class's own keyboard and mouse drivers: generic layers over every HID keyboard and
/// mouse, not the driver that makes the device work.
pub const GENERIC_HID_SERVICES: [&str; 2] = ["kbdhid", "mouhid"];

/// What a HID collection's preparsed data says (`HidP_GetCaps` and the button and value caps),
/// from Raw Input (`RIDI_PREPARSEDDATA`): no device is opened for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HidCaps {
    /// Top-level collection's usage page.
    pub usage_page: u16,
    /// Top-level collection's usage.
    pub usage: u16,
    /// The largest input, output and feature report, in bytes, report id byte included (Windows
    /// gives one size per kind).
    pub input_bytes: u16,
    /// As above, output.
    pub output_bytes: u16,
    /// As above, feature.
    pub feature_bytes: u16,
    /// Report ids the input, output and feature caps name (empty: no ids, one report).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_ids: Vec<u8>,
    /// As above, output.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_ids: Vec<u8>,
    /// As above, feature.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feature_ids: Vec<u8>,
    /// Whether any cap's usage page is vendor-defined (`0xFF00..`).
    pub vendor_defined: bool,
}

/// Whether an enumerator is a software bus: devices on it are made by a program, not plugged in.
pub fn software_enumerator(e: &str) -> bool {
    e.eq_ignore_ascii_case("ROOT") || e.eq_ignore_ascii_case("SWD")
}

/// A USB unit's serial number from its instance id (`USB\VID_046D&PID_C31C\<serial>`). Windows
/// makes up the last part for a device without a serial, and that part always holds `&`.
pub fn serial_in_instance(enumerator: &str, instance: &str) -> Option<String> {
    if !enumerator.eq_ignore_ascii_case("USB") {
        return None;
    }
    let last = instance.rsplit('\\').next()?;
    (!last.is_empty() && !last.contains('&') && instance.contains('\\')).then(|| last.to_string())
}

/// A Bluetooth unit's address from its instance id: the twelve-hex-digit part
/// (`BTHENUM\{…}_VID&…\8&…&0&<address>_C00000000`, `BTHLE\Dev_<address>\…`), as six
/// lower-case hex pairs joined by `:` (`00:00:5e:00:53:01` for `00005E005301`).
pub fn bluetooth_address_in_instance(instance: &str) -> Option<String> {
    let part = instance.split(['\\', '&', '_', '#']).find(|p| {
        p.len() == 12 && p.bytes().all(|b| b.is_ascii_hexdigit()) && p.bytes().any(|b| b != b'0')
    })?;
    let lower = part.to_ascii_lowercase();
    let pairs: Vec<&str> = (0..6).map(|i| &lower[i * 2..i * 2 + 2]).collect();
    Some(pairs.join(":"))
}

/// The container Windows gives devices that are part of the computer itself.
pub const NULL_CONTAINER: &str = "00000000-0000-0000-ffff-ffffffffffff";

impl RawDevice {
    /// An entry with what its interface name says.
    pub fn from_interface(kind: RawKind, name: Option<&str>) -> Self {
        let ids = name.and_then(ids_in_interface);
        let upper = name.map(str::to_ascii_uppercase).unwrap_or_default();
        Self {
            kind,
            interface: name.map(str::to_owned),
            vendor_id: ids.map(|i| hex4(i.0)),
            product_id: ids.map(|i| hex4(i.1)),
            version: None,
            usage_page: None,
            usage: None,
            usage_name: None,
            xinput_interface: upper.contains("&IG_"),
            bluetooth: BLUETOOTH_HID.iter().any(|s| upper.contains(s)),
            mouse: None,
            keyboard: None,
            pnp: None,
            hid_caps: None,
            hid_caps_error: None,
            error: None,
        }
    }
}

/// What Raw Input says about a mouse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MouseFacts {
    /// Number of buttons.
    pub buttons: u32,
    /// Data points per second, when the driver states them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// Whether it has a horizontal wheel.
    pub horizontal_wheel: bool,
}

/// What Raw Input says about a keyboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyboardFacts {
    /// Keyboard type.
    pub kind: u32,
    /// Vendor-specific subtype.
    pub subtype: u32,
    /// Number of function keys.
    pub function_keys: u32,
    /// Number of indicators (LEDs).
    pub indicators: u32,
    /// Number of keys.
    pub keys: u32,
}

/// XInput's slots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct XInputFacts {
    /// The DLL asked.
    pub library: String,
    /// All four slots. XInput has no more, so a fifth controller is invisible to it.
    pub slots: Vec<XInputSlot>,
}

/// One XInput slot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct XInputSlot {
    /// 0 to 3.
    pub slot: u32,
    /// Whether a controller is in it.
    pub connected: bool,
    /// What it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<XInputController>,
    /// Why the slot couldn't be read, when the answer was neither yes nor no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What XInput says about a controller. It gives no name and no ids.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct XInputController {
    /// Subtype, e.g. `gamepad`, `wheel`.
    pub subtype: String,
    /// The driver calls it wireless.
    pub wireless: bool,
    /// Force feedback is supported (`XINPUT_CAPS_FFB_SUPPORTED`; not set for plain rumble).
    pub force_feedback: bool,
    /// Which of the two rumble motors exist: left, right.
    pub rumble_motors: [bool; 2],
    /// The buttons it has, as `XINPUT_GAMEPAD_*` bits.
    pub buttons: u16,
    /// Battery, when it states one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<XInputBattery>,
    /// Why the battery wasn't read: the call that failed, with its code. Without it, an absent
    /// battery is XInput's own answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_error: Option<String>,
}

/// XInput's battery answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XInputBattery {
    /// `wired`, `alkaline`, `nimh` or `unknown`.
    pub kind: String,
    /// `empty`, `low`, `medium` or `full`; absent when wired or unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
}

/// Windows.Gaming.Input's controllers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamingInputFacts {
    /// `RawGameController.RawGameControllers`.
    pub controllers: Vec<GamingController>,
    /// How long the list was watched, in milliseconds. It starts out empty and fills by itself
    /// within a second or two, so an empty list means none appeared in that time.
    pub watched_ms: u64,
    /// The watch stopped at the probe's deadline before the list had settled: a controller missing
    /// from it may still have been on its way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut_short: bool,
}

/// One Windows.Gaming.Input controller.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamingController {
    /// Display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Vendor id, four hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_id: Option<String>,
    /// Product id, four hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_id: Option<String>,
    /// Number of axes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<i32>,
    /// Number of buttons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buttons: Option<i32>,
    /// Number of switches (hats).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switches: Option<i32>,
    /// Whether it is connected without a wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wireless: Option<bool>,
    /// Number of force-feedback motors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force_feedback_motors: Option<u32>,
}

/// GameInput's runtime: which copies are there, read from the files. Nothing is loaded for this: an
/// app that wants GameInput has to ship or install Microsoft's redistributable, and InputCaps must
/// run without one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameInputFacts {
    /// `GameInput.dll` is in the system directory: the runtime that comes with Windows.
    pub inbox_runtime: bool,
    /// `GameInputRedist.dll` is in the system directory. The redistributable can also be installed
    /// elsewhere, so `false` doesn't prove that it is missing.
    pub redistributable_in_system_directory: bool,
    /// Every copy found: in the system directory, in the redistributable's folder, beside the app's
    /// executable, or loaded in this process. Copies elsewhere aren't searched for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtimes: Vec<GameInputRuntime>,
    /// Copies that weren't loaded before the other APIs were asked and were afterwards: one of them
    /// loaded it. Only when others were asked in the same call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loaded_by_other_apis: Option<Vec<String>>,
}

/// A controller GameInput listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInputController {
    /// Vendor id.
    pub vendor_id: u16,
    /// Product id.
    pub product_id: u16,
    /// The Plug and Play container id, lower case without braces.
    pub container_id: String,
}

/// What came of asking GameInput for its controllers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameInputAnswer {
    /// It answered.
    Read {
        /// The connected controllers.
        controllers: Vec<GameInputController>,
    },
    /// The app turned it off.
    Off,
    /// The app hasn't brought a runtime, so none was asked.
    NotBrought {
        /// What was found instead.
        detail: String,
    },
    /// The runtime doesn't know version 3 of the API.
    TooOld {
        /// How it showed.
        detail: String,
    },
    /// It didn't answer in time.
    TimedOut {
        /// How long it was given.
        detail: String,
    },
    /// Loading or asking it failed.
    Failed {
        /// The call and its code.
        detail: String,
    },
}

#[cfg(windows)]
pub(crate) use live::keep_own_code;

/// Which copy of GameInput a probe may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Brought {
    /// This copy, which the process already has loaded.
    Loaded(usize),
    /// This copy, to be loaded.
    ToLoad(usize),
    /// None.
    No {
        /// Why.
        detail: String,
    },
}

/// Which of `copies` a probe may use. `by_app` says of each whether the process had it loaded before
/// InputCaps asked any controller API, `too_old` whether it was tried and lacks what InputCaps calls;
/// `said` is whether the app says that it brings GameInput. One that is too old is passed over, so
/// that Windows' own copy, loaded by something else, can't hide the app's.
///
/// - Without the app's word only a copy it loaded itself counts. One that turned up later may have come
///   with another API, and so may Windows' own copy at any time.
/// - With it, any loaded copy will do, so that no second one is loaded. If none is left, the choice is
///   that of Microsoft's own loader (`lib/GameInput.cpp`, v3.5.283): the highest version, and at a tie
///   the redistributable's before Windows' own and the one beside the app before both. A
///   `GameInput.dll` beside the app is never loaded.
pub fn brought(
    copies: &[GameInputRuntime],
    by_app: &[bool],
    too_old: &[bool],
    said: bool,
) -> Brought {
    use RuntimePlace::{App, Redistributable, System};
    let [inbox, redist] = GAMEINPUT_FILES;
    let is = |r: &GameInputRuntime, file: &str, place| r.file == file && r.place == place;
    // The last of the highest versions, as the loader takes it.
    let newest = |of: Vec<usize>| {
        of.into_iter()
            .max_by_key(|i| version_key(copies[*i].version.as_deref()))
    };
    let loaded = (0..copies.len())
        .filter(|i| copies[*i].loaded && too_old.get(*i) != Some(&true))
        .filter(|i| said || (by_app.get(*i) == Some(&true) && !is(&copies[*i], inbox, System)))
        .collect();
    if let Some(i) = newest(loaded) {
        return Brought::Loaded(i);
    }
    let detail = if said {
        let find = |file: &str, place| {
            (0..copies.len())
                .find(|i| is(&copies[*i], file, place) && too_old.get(*i) != Some(&true))
        };
        // The redistributable's own folder only when the system directory has none.
        let places = [
            find(inbox, System),
            find(redist, System).or_else(|| find(redist, Redistributable)),
            find(redist, App),
        ];
        if let Some(i) = newest(places.into_iter().flatten().collect()) {
            return Brought::ToLoad(i);
        }
        "the app says it brings GameInput, but no copy is where Microsoft's loader looks"
    } else if copies.iter().any(|r| r.loaded) {
        "GameInput is loaded, but whether the app or another API loaded it can't be told; an app \
         that brings it says so with the option `gameinput`"
    } else if copies.is_empty() {
        "no GameInput runtime was found, and the app doesn't say that it brings one"
    } else {
        "a copy of GameInput is installed, but the app hasn't loaded it and doesn't say, with the \
         option `gameinput`, that it brings it"
    };
    Brought::No {
        detail: detail.into(),
    }
}

/// A file version as numbers to compare; one that can't be read counts as 0, as for Microsoft's loader.
fn version_key(version: Option<&str>) -> [u16; 4] {
    let mut key = [0; 4];
    for (k, part) in key.iter_mut().zip(version.unwrap_or_default().split('.')) {
        *k = part.parse().unwrap_or(0);
    }
    key
}

/// GameInput's runtime libraries: the one that comes with Windows, and the redistributable's.
pub const GAMEINPUT_FILES: [&str; 2] = ["GameInput.dll", "GameInputRedist.dll"];

/// One copy of GameInput's runtime. Its folder isn't given, as an app's path can hold a user name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameInputRuntime {
    /// One of [`GAMEINPUT_FILES`].
    pub file: String,
    /// Where it is.
    pub place: RuntimePlace,
    /// Whether this process had it loaded when it was asked. InputCaps didn't load it.
    pub loaded: bool,
    /// The file's version (`a.b.c.d`), from its version resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Why there is no version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_error: Option<String>,
}

/// Where a copy of GameInput's runtime is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimePlace {
    /// In the folder of the running executable.
    App,
    /// In the system directory.
    System,
    /// In the folder that the redistributable's installer has registered.
    Redistributable,
    /// Somewhere else; known only because this process has it loaded.
    Elsewhere,
}

/// The place of a file in `folder`. Windows' paths don't tell upper from lower case.
pub fn runtime_place(
    folder: &str,
    app: Option<&str>,
    system: &str,
    redistributable: Option<&str>,
) -> RuntimePlace {
    let same = |other: &str| {
        folder.trim_end_matches('\\').to_lowercase() == other.trim_end_matches('\\').to_lowercase()
    };
    // The system directory first: an executable there didn't bring what else is in it.
    if same(system) {
        RuntimePlace::System
    } else if app.is_some_and(same) {
        RuntimePlace::App
    } else if redistributable.is_some_and(same) {
        RuntimePlace::Redistributable
    } else {
        RuntimePlace::Elsewhere
    }
}

/// A file version from the two halves of a version resource.
pub fn file_version(high: u32, low: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        high >> 16,
        high & 0xffff,
        low >> 16,
        low & 0xffff
    )
}

/// Where the same model turns up in the sources that were read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sightings {
    /// One entry per vendor and product id, in order.
    pub models: Vec<ModelSighting>,
    /// XInput slots in use. XInput gives no ids, so they can't be matched to a model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xinput_slots_in_use: Option<usize>,
}

/// One model and how often each source lists it. Two counts of 1 suggest the same unit; they don't
/// prove it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSighting {
    /// Vendor id, four hex digits.
    pub vendor_id: String,
    /// Product id, four hex digits.
    pub product_id: String,
    /// Raw Input interfaces (several per device are normal).
    pub raw_input_interfaces: usize,
    /// Of those, the ones that are XInput controllers too.
    pub xinput_interfaces: usize,
    /// Windows.Gaming.Input controllers.
    pub gaming_input_controllers: usize,
}

/// Counts where each model turns up.
pub fn sightings(
    raw: Option<&RawInputFacts>,
    xinput: Option<&XInputFacts>,
    gaming: Option<&GamingInputFacts>,
) -> Sightings {
    use std::collections::BTreeMap;
    let mut models: BTreeMap<(String, String), ModelSighting> = BTreeMap::new();
    let mut at = |v: &Option<String>, p: &Option<String>, add: &dyn Fn(&mut ModelSighting)| {
        if let (Some(v), Some(p)) = (v, p) {
            add(models
                .entry((v.clone(), p.clone()))
                .or_insert_with(|| ModelSighting {
                    vendor_id: v.clone(),
                    product_id: p.clone(),
                    raw_input_interfaces: 0,
                    xinput_interfaces: 0,
                    gaming_input_controllers: 0,
                }));
        }
    };
    for d in raw.iter().flat_map(|r| &r.devices) {
        at(&d.vendor_id, &d.product_id, &|m| {
            m.raw_input_interfaces += 1;
            m.xinput_interfaces += usize::from(d.xinput_interface);
        });
    }
    for c in gaming.iter().flat_map(|g| &g.controllers) {
        at(&c.vendor_id, &c.product_id, &|m| {
            m.gaming_input_controllers += 1;
        });
    }
    Sightings {
        models: models.into_values().collect(),
        xinput_slots_in_use: xinput.map(|x| x.slots.iter().filter(|s| s.connected).count()),
    }
}

/// The class ids of the Bluetooth HID services (classic and low energy) in interface names.
const BLUETOOTH_HID: [&str; 2] = ["{00001124-", "{00001812-"];

/// Why an empty Raw Input list can't be taken as "no devices": Windows lists raw-input devices only
/// to processes of an interactive session, so in session 0 (services, and SSH logins) the list comes
/// back empty with a keyboard and mouse attached. `None` when an empty list can be believed.
pub fn raw_list_hidden(devices: usize, session: Option<u32>) -> Option<String> {
    (devices == 0 && session == Some(0)).then(|| {
        "the list is empty in session 0 (a service or SSH login): Raw Input lists devices only to \
         processes of a signed-in desktop session"
            .into()
    })
}

/// An id as four hex digits.
pub fn hex4(id: u16) -> String {
    format!("{id:04x}")
}

/// The vendor and product id an interface name carries: `VID_045E&PID_028E` on USB,
/// `VID&0002054C_PID&05C4` on Bluetooth, where the digits before the last four say who assigned the
/// vendor id.
pub fn ids_in_interface(name: &str) -> Option<(u16, u16)> {
    let upper = name.to_ascii_uppercase();
    let id = |key: &str| {
        let after = upper.split_once(key)?.1.strip_prefix(['_', '&'])?;
        let end = after
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(after.len());
        let digits = &after[..end];
        u16::from_str_radix(digits.get(digits.len().checked_sub(4)?..)?, 16).ok()
    };
    Some((id("VID")?, id("PID")?))
}

/// An interface name with Bluetooth addresses masked. Low-energy devices carry theirs as a part of
/// twelve hex digits (`…_REV&0509_AABBCC000001#…`).
pub fn mask_addresses(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for part in name.split_inclusive(['_', '&', '#']) {
        let body = part.trim_end_matches(['_', '&', '#']);
        if body.len() == 12 && body.bytes().all(|b| b.is_ascii_hexdigit()) {
            out.push_str("XXXXXXXXXXXX");
            out.push_str(&part[body.len()..]);
        } else {
            out.push_str(part);
        }
    }
    out
}

/// The usages that matter to input, by name.
pub fn usage_name(page: u16, usage: u16) -> Option<&'static str> {
    Some(match (page, usage) {
        (0x01, 0x02) => "mouse",
        (0x01, 0x04) => "joystick",
        (0x01, 0x05) => "gamepad",
        (0x01, 0x06) => "keyboard",
        (0x01, 0x07) => "keypad",
        (0x01, 0x08) => "multi-axis controller",
        (0x01, 0x80) => "system control",
        (0x02, _) => "simulation control",
        (0x0c, 0x01) => "consumer control",
        (0x0d, 0x01 | 0x02) => "pen",
        (0x0d, 0x04) => "touch screen",
        (0x0d, 0x05) => "touch pad",
        _ => return None,
    })
}

/// XInput's name for a controller subtype.
pub fn xinput_subtype(subtype: u8) -> &'static str {
    match subtype {
        1 => "gamepad",
        2 => "wheel",
        3 => "arcade stick",
        4 => "flight stick",
        5 => "dance pad",
        6 => "guitar",
        7 => "guitar alternate",
        8 => "drum kit",
        11 => "guitar bass",
        19 => "arcade pad",
        _ => "unknown",
    }
}

/// XInput's battery answer; `None` when there is no battery device.
pub fn xinput_battery(kind: u8, level: u8) -> Option<XInputBattery> {
    let (kind, has_level) = match kind {
        0 => return None,
        1 => ("wired", false),
        2 => ("alkaline", true),
        3 => ("nimh", true),
        _ => ("unknown", false),
    };
    let level = match level {
        0 => Some("empty"),
        1 => Some("low"),
        2 => Some("medium"),
        3 => Some("full"),
        _ => None,
    };
    Some(XInputBattery {
        kind: kind.into(),
        level: level.filter(|_| has_level).map(String::from),
    })
}

/// What the system says about itself; empty on anything but Windows.
pub fn system() -> SystemFacts {
    #[cfg(windows)]
    return live::system();
    #[cfg(not(windows))]
    SystemFacts::default()
}

/// Asks the given sources. `Err` on anything but Windows.
pub fn read_live(sources: &[Source]) -> Result<WindowsFacts, String> {
    #[cfg(windows)]
    {
        let ask = |s| sources.contains(&s);
        // First: another API may load GameInput's runtime into the process while it is asked.
        let mut gameinput = ask(Source::GameInput).then(live::gameinput);
        let raw_input = ask(Source::RawInput).then(live::raw_input);
        let xinput = ask(Source::XInput).then(live::xinput);
        let gaming_input = ask(Source::GamingInput).then(|| live::gaming_input(None));
        if let Some(Answer::Read { facts }) = &mut gameinput
            && sources.len() > 1
        {
            facts.loaded_by_other_apis = live::newly_loaded(&facts.runtimes);
        }
        Ok(WindowsFacts {
            format: FACTS_FORMAT.into(),
            system: system(),
            sightings: sightings(
                raw_input.as_ref().and_then(Answer::facts),
                xinput.as_ref().and_then(Answer::facts),
                gaming_input.as_ref().and_then(Answer::facts),
            ),
            raw_input,
            xinput,
            gaming_input,
            gameinput,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = sources;
        Err("Windows' input APIs exist on Windows only".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn serials_and_addresses_in_instance_ids() {
        use super::{bluetooth_address_in_instance as bt, serial_in_instance as serial};
        assert_eq!(
            serial("USB", r"USB\VID_046D&PID_C31C\SN1234").as_deref(),
            Some("SN1234")
        );
        // Windows' own last part (no serial) holds `&`.
        assert_eq!(serial("USB", r"USB\VID_046D&PID_C31C\5&1a2b3c4d&0&2"), None);
        assert_eq!(serial("HID", r"HID\VID_046D&PID_C31C\SN1234"), None);
        assert_eq!(
            bt(r"BTHENUM\{00001124-0000-1000-8000-00805f9b34fb}_VID&0002054c_PID&05c4\8&1a2b3c4d&0&00005E005304_C00000000").as_deref(),
            Some("00:00:5e:00:53:04")
        );
        assert_eq!(
            bt(r"BTHLE\Dev_00005e005305\8&1a2b3c4d&0&00005e005305").as_deref(),
            Some("00:00:5e:00:53:05")
        );
        assert_eq!(bt(r"USB\VID_046D&PID_C31C\5&1a2b3c4d&0&2"), None);
        assert!(super::software_enumerator("ROOT") && super::software_enumerator("swd"));
        assert!(!super::software_enumerator("USB"));
    }

    #[test]
    fn an_empty_raw_list_in_session_0_is_unavailable() {
        assert!(super::raw_list_hidden(0, Some(0)).is_some());
        assert!(super::raw_list_hidden(0, Some(1)).is_none());
        assert!(super::raw_list_hidden(3, Some(0)).is_none());
        assert!(super::raw_list_hidden(0, None).is_none());
    }

    use super::*;

    const USB_PAD: &str =
        r"\\?\HID#VID_045E&PID_028E&IG_00#7&1a2b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    const BT_PAD: &str = r"\\?\HID#{00001124-0000-1000-8000-00805f9b34fb}_VID&0002054c_PID&05c4#8&1a2b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    const BLE_PAD: &str = r"\\?\HID#{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&02045e_PID&0b13_REV&0509_aabbcc000001&IG_00#9&1a2b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    const CLASSIC_BTHENUM: &str = r"\\?\BTHENUM#{00001124-0000-1000-8000-00805f9b34fb}_VID&0002054c_PID&05c4#8&1a2b3c4d&0&AABBCC000002_C00000000#{00001124-0000-1000-8000-00805f9b34fb}";
    const REMOTE_DESKTOP: &str = r"\\?\ROOT#RDP_KBD#0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";

    #[test]
    fn ids_come_from_usb_and_bluetooth_names() {
        assert_eq!(ids_in_interface(USB_PAD), Some((0x045e, 0x028e)));
        assert_eq!(ids_in_interface(BT_PAD), Some((0x054c, 0x05c4)));
        assert_eq!(ids_in_interface(BLE_PAD), Some((0x045e, 0x0b13)));
        assert_eq!(ids_in_interface(REMOTE_DESKTOP), None);
        for odd in ["", "VID", "VID_", "VID_12", "VID_045E", "VID_04é5&PID_1234"] {
            assert_eq!(ids_in_interface(odd), None, "{odd}");
        }
    }

    #[test]
    fn bluetooth_addresses_are_masked_and_nothing_else() {
        assert_eq!(mask_addresses(USB_PAD), USB_PAD);
        assert_eq!(mask_addresses(BT_PAD), BT_PAD);
        let masked = mask_addresses(BLE_PAD);
        assert!(!masked.contains("aabbcc000001"), "{masked}");
        assert!(
            masked.contains("_REV&0509_XXXXXXXXXXXX&IG_00#9&"),
            "{masked}"
        );
        // Classic Bluetooth: the HID interface (BT_PAD) names no address, only an instance hash;
        // where one is named, on the BTHENUM device, it is a 12-digit part too.
        let masked = mask_addresses(CLASSIC_BTHENUM);
        assert!(!masked.contains("AABBCC000002"), "{masked}");
        assert!(masked.contains("&0&XXXXXXXXXXXX_C00000000#"), "{masked}");
    }

    #[test]
    fn interface_names_say_what_a_device_is() {
        let d = RawDevice::from_interface(RawKind::Hid, Some(BLE_PAD));
        assert!(d.xinput_interface && d.bluetooth);
        assert_eq!(d.vendor_id.as_deref(), Some("045e"));
        let d = RawDevice::from_interface(RawKind::Keyboard, Some(REMOTE_DESKTOP));
        assert!(!d.xinput_interface && !d.bluetooth && d.vendor_id.is_none());
        let d = RawDevice::from_interface(RawKind::Hid, None);
        assert!(d.interface.is_none());
    }

    #[test]
    fn one_model_in_two_sources_is_counted_not_merged() {
        let raw = RawInputFacts {
            devices: vec![
                RawDevice::from_interface(RawKind::Hid, Some(USB_PAD)),
                RawDevice::from_interface(RawKind::Hid, Some(USB_PAD)),
                RawDevice::from_interface(RawKind::Hid, Some(BT_PAD)),
                RawDevice::from_interface(RawKind::Keyboard, Some(REMOTE_DESKTOP)),
            ],
        };
        let gaming = GamingInputFacts {
            controllers: vec![GamingController {
                vendor_id: Some("045e".into()),
                product_id: Some("028e".into()),
                ..GamingController::default()
            }],
            watched_ms: 300,
            cut_short: false,
        };
        let xinput = XInputFacts {
            library: "xinput1_4.dll".into(),
            slots: vec![
                XInputSlot {
                    slot: 0,
                    connected: true,
                    ..XInputSlot::default()
                },
                XInputSlot {
                    slot: 1,
                    ..XInputSlot::default()
                },
            ],
        };
        let s = sightings(Some(&raw), Some(&xinput), Some(&gaming));
        assert_eq!(s.xinput_slots_in_use, Some(1));
        assert_eq!(s.models.len(), 2, "{s:?}");
        let pad = &s.models[0];
        assert_eq!(
            (pad.vendor_id.as_str(), pad.product_id.as_str()),
            ("045e", "028e")
        );
        assert_eq!(
            (
                pad.raw_input_interfaces,
                pad.xinput_interfaces,
                pad.gaming_input_controllers
            ),
            (2, 2, 1)
        );
        assert_eq!(s.models[1].gaming_input_controllers, 0);
        // A source that wasn't read leaves no count behind that looks like "none".
        assert_eq!(sightings(None, None, None), Sightings::default());
    }

    #[test]
    fn batteries_and_names() {
        assert_eq!(xinput_battery(0, 3), None);
        assert_eq!(xinput_battery(1, 3).unwrap().level, None);
        assert_eq!(xinput_battery(3, 1).unwrap().level.as_deref(), Some("low"));
        assert_eq!(xinput_battery(255, 0).unwrap().kind, "unknown");
        assert_eq!(xinput_subtype(1), "gamepad");
        assert_eq!(xinput_subtype(200), "unknown");
        assert_eq!(usage_name(1, 5), Some("gamepad"));
        assert_eq!(usage_name(0xff00, 1), None);
        for s in Source::ALL {
            assert_eq!(Source::from_name(s.name()), Some(s));
        }
        assert_eq!(Source::from_name("dinput"), None);
    }

    #[test]
    fn facts_round_trip_and_say_what_was_not_asked() {
        let f = WindowsFacts {
            format: FACTS_FORMAT.into(),
            system: SystemFacts::default(),
            raw_input: Some(Answer::Read {
                facts: RawInputFacts::default(),
            }),
            xinput: Some(Answer::Unavailable {
                detail: "no XInput".into(),
            }),
            gaming_input: None,
            gameinput: None,
            sightings: Sightings::default(),
        };
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["raw_input"]["status"], "read");
        assert_eq!(v["xinput"]["status"], "unavailable");
        assert!(v.get("gaming_input").is_none());
        assert_eq!(serde_json::from_value::<WindowsFacts>(v).unwrap(), f);
    }

    #[test]
    fn gameinput_places_and_versions() {
        let system = r"C:\Windows\system32";
        let app = Some(r"C:\Games\Example");
        let redist = Some(r"C:\Program Files (x86)\Microsoft GameInput\x64\");
        assert_eq!(
            runtime_place(r"C:\WINDOWS\System32\", app, system, redist),
            RuntimePlace::System
        );
        assert_eq!(
            runtime_place(r"c:\games\example", app, system, redist),
            RuntimePlace::App
        );
        // A folder below the app's isn't the app's own, and one that only starts alike isn't either.
        for other in [r"C:\Games\Example\bin", r"C:\Games\Example2"] {
            assert_eq!(
                runtime_place(other, app, system, redist),
                RuntimePlace::Elsewhere
            );
        }
        assert_eq!(
            runtime_place(r"C:\Games\Example", None, system, redist),
            RuntimePlace::Elsewhere
        );
        // An executable in the system directory brings nothing.
        assert_eq!(
            runtime_place(system, Some(system), system, redist),
            RuntimePlace::System
        );
        assert_eq!(
            runtime_place(
                r"C:\Program Files (x86)\Microsoft GameInput\x64",
                app,
                system,
                redist
            ),
            RuntimePlace::Redistributable
        );
        assert_eq!(file_version(0x0003_0005, 0x011b_0001), "3.5.283.1");
        assert_eq!(version_key(Some("3.5.283.1")), [3, 5, 283, 1]);
        assert!(version_key(Some("3.10.300.0")) > version_key(Some("3.9.999.0")));
        assert_eq!(version_key(None), [0; 4]);
    }

    #[test]
    fn which_copy_of_gameinput_is_used() {
        use RuntimePlace::{App, Elsewhere, Redistributable, System};
        let copy = |file: usize, place, version: &str| GameInputRuntime {
            file: GAMEINPUT_FILES[file].into(),
            place,
            loaded: false,
            version: Some(version.into()),
            version_error: None,
        };
        let loaded = |file, place, version| GameInputRuntime {
            loaded: true,
            ..copy(file, place, version)
        };
        // None is known to be too old, unless a case says so.
        let brought =
            |c: &[GameInputRuntime], by_app: &[bool], said| super::brought(c, by_app, &[], said);
        let no = |b: Brought| matches!(b, Brought::No { .. });
        let inbox = copy(0, System, "0.2309.26100.5074");
        assert!(no(brought(&[], &[], false)) && no(brought(&[], &[], true)));

        // Without the app's word nothing is loaded, whatever lies beside the app.
        let beside = [
            inbox.clone(),
            copy(1, App, "3.5.283.0"),
            copy(0, App, "9.0.0.0"),
        ];
        assert!(no(brought(&beside, &[false; 3], false)));
        // With it, the highest version; but never a GameInput.dll beside the app.
        assert_eq!(brought(&beside, &[false; 3], true), Brought::ToLoad(1));
        assert!(no(brought(&beside[2..], &[false], true)));
        let old = [copy(1, App, "0.1.300.0"), inbox.clone()];
        assert_eq!(brought(&old, &[false; 2], true), Brought::ToLoad(1));
        // At a tie the one beside the app, then the redistributable's, whatever the order found.
        let tie = [
            copy(1, App, "3.0.0.0"),
            copy(1, System, "3.0.0.0"),
            copy(0, System, "3.0.0.0"),
        ];
        assert_eq!(brought(&tie, &[false; 3], true), Brought::ToLoad(0));
        assert_eq!(brought(&tie[1..], &[false; 2], true), Brought::ToLoad(0));
        // The redistributable's folder counts only when the system directory has none.
        let both = [
            copy(1, Redistributable, "4.0.0.0"),
            copy(1, System, "3.0.0.0"),
        ];
        assert_eq!(brought(&both, &[false; 2], true), Brought::ToLoad(1));
        assert_eq!(brought(&both[..1], &[false], true), Brought::ToLoad(0));
        // A version that can't be read is the lowest.
        let mut unread = [copy(1, App, ""), inbox.clone()];
        unread[0].version = None;
        assert_eq!(brought(&unread, &[false; 2], true), Brought::ToLoad(1));

        // Loaded by the app before anything was asked, wherever it lies.
        for place in [App, System, Redistributable, Elsewhere] {
            let r = [inbox.clone(), loaded(1, place, "3.0.0.0")];
            assert_eq!(brought(&r, &[false, true], false), Brought::Loaded(1));
            // It turned up only after other APIs were asked: the app's word decides.
            assert!(no(brought(&r, &[false; 2], false)));
            assert_eq!(brought(&r, &[false; 2], true), Brought::Loaded(1));
        }
        // Windows' own copy, loaded: another of its APIs may have done that.
        let own = [loaded(0, System, "3.0.0.0")];
        assert!(no(brought(&own, &[true], false)));
        assert_eq!(brought(&own, &[true], true), Brought::Loaded(0));
        // A loaded copy wins over a newer one that would have to be loaded: never two.
        let two = [copy(1, App, "4.0.0.0"), loaded(1, Elsewhere, "3.0.0.0")];
        assert_eq!(brought(&two, &[false, true], true), Brought::Loaded(1));
        // Two loaded copies of the same name are told apart.
        let same = [
            loaded(1, Elsewhere, "4.0.0.0"),
            loaded(1, Elsewhere, "3.0.0.0"),
        ];
        assert_eq!(brought(&same, &[false, true], false), Brought::Loaded(1));
        assert_eq!(brought(&same, &[true; 2], false), Brought::Loaded(0));

        // Windows' own copy, loaded by something else and with the higher version, is too old: the
        // app's loaded one is next.
        let own_newer = [
            loaded(0, System, "10.0.26100.1"),
            loaded(1, Elsewhere, "3.5.283.0"),
        ];
        let by_app = [false, true];
        assert_eq!(brought(&own_newer, &by_app, true), Brought::Loaded(0));
        let next = |c: &[GameInputRuntime], old: &[bool]| super::brought(c, &by_app, old, true);
        assert_eq!(next(&own_newer, &[true, false]), Brought::Loaded(1));
        assert!(no(next(&own_newer, &[true, true])));
        // The app's isn't loaded yet: then it is chosen among the files.
        let to_load = [loaded(0, System, "10.0.26100.1"), copy(1, App, "3.5.283.0")];
        assert_eq!(next(&to_load, &[true, false]), Brought::ToLoad(1));
        assert!(no(next(&to_load, &[true, true])));
        // The redistributable in the system directory is too old: its own folder is next.
        assert_eq!(next(&both, &[false, true]), Brought::ToLoad(0));
    }

    #[test]
    fn older_gameinput_facts_still_read() {
        let old = r#"{"inbox_runtime":true,"redistributable_in_system_directory":false}"#;
        let f: GameInputFacts = serde_json::from_str(old).unwrap();
        assert!(f.inbox_runtime && f.runtimes.is_empty());
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_nothing_is_read() {
        assert!(read_live(&Source::ALL).is_err());
        assert_eq!(system(), SystemFacts::default());
    }

    #[cfg(windows)]
    #[test]
    fn every_source_answers_on_its_own() {
        let all = read_live(&Source::ALL).unwrap();
        assert!(all.system.version.as_ref().is_some_and(|v| v.build > 0));
        assert!(all.raw_input.is_some() && all.xinput.is_some());
        assert!(all.gaming_input.is_some() && all.gameinput.is_some());
        if let Some(x) = all.xinput.as_ref().and_then(Answer::facts) {
            assert_eq!(x.slots.len(), 4);
        }
        // The list of copies and the two older fields agree, and a copy without a version says why.
        let before = all.gameinput.as_ref().and_then(Answer::facts).unwrap();
        for r in &before.runtimes {
            assert!(r.version.is_some() != r.version_error.is_some(), "{r:?}");
        }
        let system = |file: &str| {
            before
                .runtimes
                .iter()
                .any(|r| r.file == file && r.place == RuntimePlace::System)
        };
        assert_eq!(system(GAMEINPUT_FILES[0]), before.inbox_runtime);
        assert_eq!(
            system(GAMEINPUT_FILES[1]),
            before.redistributable_in_system_directory
        );
        let one = read_live(&[Source::XInput]).unwrap();
        assert!(one.xinput.is_some());
        assert!(one.raw_input.is_none() && one.gaming_input.is_none() && one.gameinput.is_none());
    }
}

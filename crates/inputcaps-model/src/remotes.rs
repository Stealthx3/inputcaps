// SPDX-License-Identifier: LGPL-2.1-or-later
//! Remotes (phase 4): IR receivers (rc-core), a running LIRC daemon and its remotes, and HDMI-CEC
//! adapters with what is on their bus. rc-core and LIRC are read from sysfs and files; CEC is an
//! opt-in that sends query messages only (see the CEC backend's rules).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::value::Value;

/// An rc-core receiver (`/sys/class/rc/rcN`): an IR receiver, or a CEC adapter's remote-control
/// pass-through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IrReceiver {
    /// The rc device, e.g. `rc0`.
    pub rc: String,
    /// The rc driver (`rc-loopback`, `mceusb`, `cec`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// The keymap the driver loaded by default (`rc-rc6-mce`), as the kernel names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keymap: Option<String>,
    /// Protocols the receiver can decode (`lirc` is raw pulses for LIRC).
    pub protocols_available: Vec<String>,
    /// Protocols turned on; a remote whose protocol is off sends nothing.
    pub protocols_enabled: Vec<String>,
    /// The LIRC node for raw access (`/dev/lirc0`), when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lirc_node: Option<String>,
}

/// The LIRC daemon and its configuration (read-only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LircInfo {
    /// Whether `lircd` is running: its pidfile names a live process called `lircd`.
    pub running: bool,
    /// The socket apps connect to, when it exists (with socket activation it exists before lircd
    /// runs, and lircd starts on the first connection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket: Option<String>,
    /// The LIRC driver from `lirc_options.conf` (`devinput`, `default`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// The device it reads (`auto`, `/dev/lirc0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Remotes in its configuration.
    pub remotes: Vec<LircRemote>,
}

/// One remote in LIRC's configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LircRemote {
    /// Its name.
    pub name: String,
    /// Number of keys it defines.
    pub codes: u32,
    /// The file it is defined in.
    pub file: String,
}

/// One HDMI-CEC adapter (`/dev/cecN`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CecAdapter {
    /// Device node name (`cec0`).
    pub node: String,
    /// Driver (`vivid`, `dw_hdmi`, `pulse8-cec`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// Its own physical address as a 16-bit number, as AudioCaps and DisplayCaps give it (`4096`,
    /// `0x1000`, is the root device's input 1, written `1.0.0.0` in CEC's notation); absent when not
    /// connected (`0xffff`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_address: Option<u16>,
    /// Its own logical addresses; empty when the adapter isn't configured.
    pub logical_addresses: Vec<CecLogical>,
    /// Whether the adapter passes remote-control keys (`<User Control Pressed>`) to an rc device.
    pub rc_capable: bool,
    /// Whether pass-through is allowed by its configuration (`CEC_LOG_ADDRS_FL_ALLOW_RC_PASSTHRU`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rc_passthrough: Option<bool>,
    /// The rc device that delivers its remote keys, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rc_device: Option<String>,
    /// Devices that answered a poll.
    pub devices: Vec<CecDevice>,
    /// Why the bus wasn't queried, when it wasn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// A logical address with the device type it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CecLogical {
    /// 0–15.
    pub address: u8,
    /// `tv`, `playback`, `audio_system`, …
    pub device_type: String,
}

/// A device on the CEC bus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CecDevice {
    /// Its logical address and type.
    pub logical: CecLogical,
    /// Physical address as a 16-bit number (`0x1000` is `1.0.0.0`); absent when it didn't answer or
    /// reported `0xffff`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_address: Option<u16>,
    /// Its OSD name, as the device reports it (a product name, though a user can set some), in plain
    /// text under every redaction policy: InputCaps collects what the app asks for and leaves
    /// censoring to the app or icereport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub osd_name: Option<String>,
    /// Vendor id (IEEE OUI, hex).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_id: Option<String>,
    /// Vendor name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
}

/// The system-wide remote layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RemotesInfo {
    /// The LIRC daemon, when the remotes field group is in scope.
    pub lirc: Value<LircInfo>,
    /// CEC adapters: read only when the application opts in.
    pub cec: Value<Vec<CecAdapter>>,
}

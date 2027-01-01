// SPDX-License-Identifier: LGPL-2.1-or-later
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-model/src/snapshot.rs;
// devices instead of endpoints; sound servers and realtime dropped.
//! Snapshots: the immutable result of one scoped probe, and the top-level JSON export.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::device::Device;
use crate::finding::Finding;
use crate::redact::{Redact, RedactionPolicy};
use crate::remotes::RemotesInfo;
use crate::scope::ProbeScope;
use crate::value::Value;

/// The result of one probe. Contains only what the scope asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(title = "InputCaps snapshot")]
pub struct Snapshot {
    /// Schema version, e.g. `1.0.0`.
    pub schema_version: String,
    /// The InputCaps version that made it, e.g. `1.1.0` (absent in snapshots from 1.0). Added in 1.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_version: Option<String>,
    /// Generation number; increases with each new snapshot from the same probe context.
    pub generation: u64,
    /// When the probe ran, in milliseconds since the Unix epoch (capture time for fixtures).
    pub taken_at_ms: u64,
    /// What was probed.
    pub source: SnapshotSource,
    /// The scope that was asked for.
    pub scope: ProbeScope,
    /// Whether sensitive values have been redacted, and how.
    pub redaction: RedactionPolicy,
    /// System-wide availability of each layer in scope.
    pub layers: Vec<SystemLayer>,
    /// Environment layer, when in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentInfo>,
    /// Remappers and services seen, when the remapper layer is in scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remappers: Vec<RemapperPresence>,
    /// LIRC and CEC, when the remotes field group is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remotes: Option<RemotesInfo>,
    /// Devices in scope, sorted by id.
    pub devices: Vec<Device>,
    /// Findings, when in scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
}

impl Snapshot {
    /// Applies `policy` to every sensitive value and records it.
    pub fn redact(&mut self, policy: &RedactionPolicy) {
        self.devices.redact(policy);
        self.redaction = policy.clone();
    }

    /// What changed from `older` to this snapshot, by device. Read times are ignored, so a
    /// re-read of the same state is no change.
    pub fn diff(&self, older: &Snapshot) -> SnapshotDiff {
        use std::collections::BTreeMap;
        let old: BTreeMap<_, _> = older.devices.iter().map(|e| (&e.id, e)).collect();
        let new: BTreeMap<_, _> = self.devices.iter().map(|e| (&e.id, e)).collect();
        let strip = |e: &Device| {
            let mut v = serde_json::to_value(e).unwrap_or_default();
            strip_read_times(&mut v);
            v
        };
        let mut diff = SnapshotDiff {
            from_generation: older.generation,
            to_generation: self.generation,
            ..SnapshotDiff::default()
        };
        for (id, e) in &new {
            match old.get(id) {
                None => diff.added.push((*id).clone()),
                Some(o) if strip(o) != strip(e) => diff.changed.push((*id).clone()),
                Some(_) => {}
            }
        }
        diff.removed = old
            .keys()
            .filter(|id| !new.contains_key(*id))
            .map(|id| (*id).clone())
            .collect();
        let sys = |s: &Snapshot| {
            let mut v = serde_json::json!([s.layers, s.environment, s.remappers]);
            strip_read_times(&mut v);
            v
        };
        diff.system_changed = sys(self) != sys(older);
        diff
    }
}

fn strip_read_times(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            m.remove("read_at_ms");
            m.values_mut().for_each(strip_read_times);
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(strip_read_times),
        _ => {}
    }
}

/// Changes between two snapshots of the same probe context.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotDiff {
    /// Generation of the older snapshot.
    pub from_generation: u64,
    /// Generation of the newer snapshot.
    pub to_generation: u64,
    /// Devices that appeared.
    pub added: Vec<crate::device::DeviceId>,
    /// Devices that disappeared.
    pub removed: Vec<crate::device::DeviceId>,
    /// Devices whose reported values changed.
    pub changed: Vec<crate::device::DeviceId>,
    /// System-wide parts (layers, environment, remappers) changed.
    pub system_changed: bool,
    /// Why the watch ended, in its last update: nothing follows it. Absent otherwise. Added in 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_ended: Option<String>,
}

impl SnapshotDiff {
    /// Whether nothing changed.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && !self.system_changed
            && self.watch_ended.is_none()
    }
}

/// Whether a layer could be read on this system at all (independent of endpoints).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SystemLayer {
    /// The layer.
    pub layer: crate::scope::LayerKind,
    /// Whether it could be read.
    pub availability: crate::device::Availability,
}

/// What a snapshot was taken from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SnapshotSource {
    /// The running system.
    Live,
    /// A captured fixture tree.
    Fixture {
        /// Fixture name.
        name: String,
    },
}

/// The environment the library runs in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EnvironmentInfo {
    /// Operating system release.
    pub os: Value<OsInfo>,
    /// Kernel version string.
    pub kernel: Value<String>,
    /// Sandbox the app runs in.
    pub sandbox: Value<Sandbox>,
    /// The session the process runs in (seat, graphical session type), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Value<SessionInfo>>,
}

/// The login session the process runs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionInfo {
    /// Seat, e.g. `seat0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// `wayland`, `x11`, `tty` or another `XDG_SESSION_TYPE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_type: Option<String>,
    /// Whether the session is the seat's active one (udev `uaccess` ACLs follow it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    /// Whether the process runs under Steam's Gamescope session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamescope: Option<bool>,
}

/// Operating system release (from os-release on Linux; `windows` and the build on Windows).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OsInfo {
    /// `ID`, e.g. `debian`.
    pub id: String,
    /// `VERSION_ID`, e.g. `13`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    /// Distro family, used to pick remediation hints.
    pub family: DistroFamily,
}

/// Distro families for remediation hints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DistroFamily {
    /// Debian, Ubuntu and derivatives.
    Debian,
    /// Fedora, RHEL and derivatives.
    Fedora,
    /// Arch and derivatives.
    Arch,
    /// openSUSE and SUSE.
    Suse,
    /// Microsoft Windows (schema 1.2).
    Windows,
    /// Anything else (generic hints).
    Other,
}

/// Sandbox type and what it grants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Sandbox {
    /// Not sandboxed.
    None,
    /// Flatpak.
    Flatpak {
        /// Granted permissions relevant to input, as written in `/.flatpak-info`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        granted: Vec<String>,
        /// Permissions the app lacks, with the layers they hide and the fix.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        missing: Vec<PermissionGap>,
    },
    /// Snap.
    Snap {
        /// Connected plugs relevant to input (inferred from what the snap can reach).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        connected: Vec<String>,
        /// Plugs the snap lacks, with the layers they hide and the fix.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        missing: Vec<PermissionGap>,
    },
    /// A Windows AppContainer: an MSIX or UWP app (schema 1.2).
    AppContainer,
}

/// A permission the sandbox lacks, what it hides and how to grant it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PermissionGap {
    /// The permission or plug, e.g. `--device=input` or `joystick`.
    pub permission: String,
    /// Layers it hides.
    pub layers: Vec<crate::scope::LayerKind>,
    /// How to grant it, e.g. `flatpak override --user --device=input <app-id>`.
    pub fix: String,
    /// Whether input is unusable without it (as opposed to a layer reported as unknown).
    pub required: bool,
    /// Devices whose nodes it hides from the app (found in sysfs, refused or absent in
    /// `/dev/input`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hides: Vec<crate::device::DeviceId>,
}

/// Software that can sit between a device and the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Remapper {
    /// Steam Input (Steam's virtual pads).
    SteamInput,
    /// InputPlumber.
    InputPlumber,
    /// `lircd`, the LIRC daemon.
    Lircd,
    /// Another program feeding a uinput device.
    Uinput,
}

/// Whether a remapper is present, and what it reports about itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RemapperPresence {
    /// The remapper.
    pub remapper: Remapper,
    /// Whether it runs, and its version when known.
    pub info: Value<RemapperInfo>,
}

/// What a remapper reports about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemapperInfo {
    /// Whether it is running.
    pub running: bool,
    /// Version, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

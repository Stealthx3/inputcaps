// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-backends/src/cec.rs; short audio
// descriptors dropped, remote-control capability and pass-through state added, the rc device found.
//! CEC (opt-in): adapters, their addresses, remote-control pass-through, and who is on the bus.
//!
//! Runs only when the application asks (`ProbeOptions::cec`). Rules (AudioCaps'):
//! - only adapters the system already configured are used: an adapter without a claimed logical
//!   address is reported, never configured (claiming an address changes the bus);
//! - the file handle stays in the default mode (initiator, no follower), so nothing that other
//!   CEC users receive is taken away;
//! - only query messages are sent: polls, `<Give Physical Address>`, `<Give OSD Name>` and
//!   `<Give Device Vendor ID>`. Nothing that switches inputs, changes power or volume, or sends a
//!   key is sent.
//!
//! `/dev/cecN` is opened directly here; it is the one device node besides the evdev layer's that
//! the library may open, and only on this opt-in path.

use serde::{Deserialize, Serialize};

use inputcaps_model::{CecAdapter, UnknownReason};
#[cfg(target_os = "linux")]
use inputcaps_model::{CecDevice, CecLogical};
use inputcaps_parse::uevent;
#[cfg(target_os = "linux")]
use inputcaps_parse::{cec as pcec, ids};

use crate::root::SystemRoot;

/// Name of the captured command entry and output file.
pub const CAPTURE_NAME: &str = "cec";

/// `CEC_LOG_ADDRS_FL_ALLOW_RC_PASSTHRU` (linux/cec.h).
#[cfg(target_os = "linux")]
const ALLOW_RC_PASSTHRU: u32 = 1 << 1;

/// What the CEC reader found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CecDump {
    /// Adapters.
    pub adapters: Vec<CecAdapter>,
}

/// CEC adapters the kernel lists (`/sys/bus/cec/devices`), without opening them.
pub(crate) fn nodes(root: &SystemRoot) -> Vec<String> {
    let mut v: Vec<String> = root
        .read_dir("/sys/bus/cec/devices")
        .map(|rd| {
            rd.into_iter()
                .map(|e| e.name)
                .filter(|n| {
                    n.strip_prefix("cec")
                        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The rc device that carries an adapter's remote keys: driver `cec`, on the same parent device
/// as the adapter and named after it (two controllers of one driver can share a name, and one
/// device can hold several adapters, as vivid does).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn rc_device(root: &SystemRoot, node: &str, adapter_name: &str) -> Option<String> {
    use crate::enumerate::resolve_link;
    // The adapter sits in its parent device's directory (`…/vivid.0/cec0`); the rc device under
    // the same parent's `rc/` (`…/vivid.0/rc/rc1`).
    let cec = resolve_link(root, &format!("/sys/bus/cec/devices/{node}"))?;
    let parent = cec.rsplit_once('/')?.0.to_string();
    let mut rcs = root.read_dir("/sys/class/rc").ok()?;
    rcs.sort_by(|a, b| a.name.cmp(&b.name));
    rcs.into_iter().map(|e| e.name).find(|rc| {
        let dir = format!("/sys/class/rc/{rc}");
        let ue = uevent::parse(
            &root
                .read_string(&format!("{dir}/uevent"))
                .unwrap_or_default(),
        );
        ue.get("DRV_NAME").map(String::as_str) == Some("cec")
            && ue.get("DEV_NAME").map(String::as_str) == Some(adapter_name)
            && resolve_link(root, &dir).as_deref() == Some(format!("{parent}/rc/{rc}").as_str())
    })
}

/// Why there is nothing to read, when there are no adapters.
pub(crate) fn none() -> (UnknownReason, String) {
    (
        UnknownReason::NotExposed,
        if cfg!(target_os = "linux") {
            "no CEC adapter (/sys/bus/cec/devices); most desktop GPUs have none".into()
        } else {
            "CEC is read through Linux's CEC devices; this system has no such interface".into()
        },
    )
}

/// Reads every CEC adapter (the capture's path; a probe reads one adapter per runtime step).
pub fn read_live(root: &SystemRoot) -> Result<CecDump, (UnknownReason, String)> {
    let nodes = nodes(root);
    if nodes.is_empty() {
        return Err(none());
    }
    Ok(CecDump {
        adapters: nodes.iter().map(|n| read_adapter(root, n)).collect(),
    })
}

/// An adapter the deadline didn't leave time for.
pub(crate) fn not_reached(node: &str) -> CecAdapter {
    CecAdapter {
        node: node.to_string(),
        driver: None,
        physical_address: None,
        logical_addresses: vec![],
        rc_capable: false,
        rc_passthrough: None,
        rc_device: None,
        devices: vec![],
        skipped: Some("the CEC deadline passed before this adapter was read".into()),
    }
}

#[cfg(target_os = "linux")]
fn logical(la: u8) -> CecLogical {
    CecLogical {
        address: la,
        device_type: pcec::device_type(la).into(),
    }
}

/// The kernel's CEC devices exist on Linux only, so there is no node to read elsewhere.
#[cfg(not(target_os = "linux"))]
pub(crate) fn read_adapter(_: &SystemRoot, node: &str) -> CecAdapter {
    CecAdapter {
        skipped: Some("CEC devices exist on Linux only".into()),
        ..not_reached(node)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn read_adapter(root: &SystemRoot, node: &str) -> CecAdapter {
    use cec_linux::{Capabilities, CecDevice as Dev, CecLogicalAddress as La, CecOpcode as Op};
    let mut a = CecAdapter {
        node: node.to_string(),
        driver: None,
        physical_address: None,
        logical_addresses: vec![],
        rc_capable: false,
        rc_passthrough: None,
        rc_device: None,
        devices: vec![],
        skipped: None,
    };
    let dev = match Dev::open(format!("/dev/{node}")) {
        Ok(d) => d,
        Err(e) => {
            a.skipped = Some(format!("open failed: {e}"));
            return a;
        }
    };
    if let Ok(c) = dev.get_capas() {
        a.driver = Some(c.driver().to_string()).filter(|d| !d.is_empty());
        a.rc_capable = c.capabilities().contains(Capabilities::RC);
        if a.rc_capable {
            a.rc_device = rc_device(root, node, c.name());
        }
    }
    a.physical_address = dev
        .get_phys()
        .ok()
        .map(|p| p.to_num())
        .filter(|&p| p != pcec::NOT_CONNECTED);
    let log = match dev.get_log() {
        Ok(l) => l,
        Err(e) => {
            a.skipped = Some(format!("no logical addresses: {e}"));
            return a;
        }
    };
    a.logical_addresses = log.addresses().iter().map(|l| logical(*l as u8)).collect();
    let Some(&from) = log.addresses().first() else {
        a.skipped = Some(
            "the adapter has no logical address; not configuring it (that would change the bus)"
                .into(),
        );
        return a;
    };
    // The pass-through flag is part of a configuration; an unconfigured adapter has none.
    a.rc_passthrough = Some(log.flags.bits() & ALLOW_RC_PASSTHRU != 0);
    const ALL: [La; 15] = [
        La::Tv,
        La::Record1,
        La::Record2,
        La::Tuner1,
        La::Playback1,
        La::Audiosystem,
        La::Tuner2,
        La::Tuner3,
        La::Playback2,
        La::Record3,
        La::Tuner4,
        La::Playback3,
        La::Backup1,
        La::Backup2,
        La::Specific,
    ];
    for to in ALL {
        if log.addresses().contains(&to) || dev.transmit_poll(from, to).is_err() {
            continue;
        }
        let ask = |op: Op, reply: Op| dev.request_data(from, to, op, b"", reply).ok();
        let phys = ask(Op::GivePhysicalAddr, Op::ReportPhysicalAddr)
            .and_then(|p| pcec::physical_address(&p))
            .filter(|&p| p != pcec::NOT_CONNECTED);
        let osd = ask(Op::GiveOsdName, Op::SetOsdName).and_then(|p| pcec::osd_name(&p));
        let vendor =
            ask(Op::GiveDeviceVendorId, Op::DeviceVendorId).and_then(|p| pcec::vendor_id(&p));
        a.devices.push(CecDevice {
            logical: logical(to as u8),
            physical_address: phys,
            osd_name: osd.filter(|o| !o.is_empty()),
            vendor_id: vendor.map(|v| format!("{v:06x}")),
            vendor: vendor.and_then(ids::cec_vendor).map(String::from),
        });
    }
    a
}

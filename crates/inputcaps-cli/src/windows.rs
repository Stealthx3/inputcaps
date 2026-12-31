// SPDX-License-Identifier: LGPL-2.1-or-later
// Adapted from DisplayCaps main (commit 09f0721) crates/displaycaps-cli/src/windows.rs: input facts.
//! The Windows side of `inputcaps capture`: this library's facts, masked before they are written.
//! Plain data, so it is tested on every system.
//!
//! Masked, on top of the rules in [`crate::redact`]:
//! - the part of an interface name that Plug and Play makes up for this machine and port → `id1`,
//!   `id2`, …; Bluetooth addresses in it → `X`; ids that name no standard service → zeros;
//! - container ids and the hashes of units' instance ids → `container1`, `unit1`, …. The null
//!   container, which says "part of the computer", stays;
//! - serials and Bluetooth addresses → the placeholders every capture uses;
//! - names the user can give a device: the bus name of a Bluetooth unit, and every name
//!   Windows.Gaming.Input shows → `redacted-name`;
//! - the names of the computer, its domain, the account and the profile folder, in any case.
//!
//! All numbers are per capture and in the order found: they keep a unit's parts together and link no
//! two captures. The finished document is then searched for every original and for what looks like
//! one ([`leaks`]). If something is found, it is left out, so nobody sends it unknowingly.

use std::collections::HashMap;
use std::sync::LazyLock;

use inputcaps_backends::windows::{
    Answer, NULL_CONTAINER, RawDevice, WindowsFacts, mask_addresses,
};
use regex::Regex;
use serde_json::Value as Json;

use crate::redact::{Redactor, leaks, strings};

/// The Windows rules, one line each, for the manifest.
pub const RULES: &[&str] = &[
    "Windows device instance ids, container ids and unit hashes numbered per capture; on purpose, so \
     that no two captures can be joined by them",
    "names of Bluetooth units and of Windows.Gaming.Input's controllers replaced",
    "computer, domain, account and profile folder names replaced, in any case",
];

/// Keys whose values are this library's or Windows' fixed words. They are left as they are: a user
/// called `mouse` would otherwise break the document.
const FIXED: &[&str] = &[
    "enumerator",
    "file",
    "format",
    "kind",
    "level",
    "library",
    "loaded_by_other_apis",
    "parent_enumerator",
    "place",
    "status",
    "subtype",
    "usage_name",
];

static GUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}").expect("regex")
});
static SUBSYS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)SUBSYS_[0-9a-f]{8}").expect("regex"));

/// What was masked: the numbers given, and the originals to search for afterwards.
#[derive(Default)]
struct Masked {
    numbers: HashMap<(&'static str, String), usize>,
    originals: Vec<(&'static str, String)>,
}

impl Masked {
    /// The placeholder for `id`: `kind` and a number, the same for the same id in any case.
    fn number(&mut self, kind: &'static str, id: &str) -> String {
        let next = self.numbers.keys().filter(|(k, _)| *k == kind).count() + 1;
        let n = self
            .numbers
            .entry((kind, id.to_ascii_uppercase()))
            .or_insert(next);
        format!("{kind}{n}")
    }

    /// Notes an original to search for. Short ones and one digit repeated (`0000`) name nothing.
    fn original(&mut self, what: &'static str, s: &str) {
        let s = s.trim().to_lowercase();
        let first = s.chars().next();
        if s.len() > 4 && s.chars().any(|c| Some(c) != first) {
            self.originals.push((what, s));
        }
    }

    /// An interface name: `\\?\<bus>#<device>#<instance>#{<class>}`. One of another form is replaced
    /// whole, as what it holds isn't known.
    fn interface(&mut self, name: &str) -> String {
        let id = self.number("id", name);
        let parts: Vec<&str> = name.split('#').collect();
        let [bus, device, instance, class] = parts[..] else {
            self.original("interface name", name);
            return id;
        };
        self.original("device instance", instance);
        let class = GUID.find(class).map_or("", |m| m.as_str());
        let masked = mask_addresses(device);
        for (a, b) in device.split(['_', '&']).zip(masked.split(['_', '&'])) {
            if a != b {
                self.original("Bluetooth address", a);
            }
        }
        // Bluetooth's own service ids say what a device is; another id may be this device's own.
        let device = GUID.replace_all(&masked, |c: &regex::Captures<'_>| {
            let standard = "-0000-1000-8000-00805f9b34fb";
            if c[0].to_ascii_lowercase().ends_with(standard) {
                c[0].to_string()
            } else {
                "00000000-0000-0000-0000-000000000000".to_string()
            }
        });
        let device = SUBSYS.replace_all(&device, "SUBSYS_00000000");
        format!("{bus}#{device}#{id}#{{{class}}}")
    }

    fn device(&mut self, d: &mut RawDevice, redactor: &Redactor) {
        d.interface = d.interface.as_deref().map(|n| self.interface(n));
        let bluetooth = d.bluetooth;
        let Some(p) = &mut d.pnp else { return };
        if let Some(c) = p.container_id.as_mut().filter(|c| *c != NULL_CONTAINER) {
            self.original("container id", c);
            *c = self.number("container", c);
        }
        if let Some(h) = &mut p.unit_hash {
            self.original("unit hash", h);
            *h = self.number("unit", h);
        }
        if let Some(s) = &mut p.serial {
            // A serial that is only a word ("Controller") names no unit and may stand elsewhere.
            if s.bytes().any(|b| b.is_ascii_digit()) {
                self.original("serial", s);
            }
            *s = redactor.serial(s);
        }
        // The common rules replace the address itself.
        if let Some(a) = &p.bluetooth_address {
            self.original("Bluetooth address", a);
            self.original("Bluetooth address", &a.replace(':', ""));
        }
        let on_bluetooth = |e: &String| e.to_ascii_uppercase().starts_with("BTH");
        if bluetooth || p.enumerator.as_ref().is_some_and(on_bluetooth) {
            p.bus_name = p.bus_name.as_ref().map(|_| "redacted-name".into());
        }
    }

    /// Applies the common rules to every string but the fixed words, and takes the originals out of
    /// error texts.
    fn walk(&self, key: &str, v: &mut Json, redactor: &Redactor) {
        match v {
            Json::Array(a) => a.iter_mut().for_each(|x| self.walk(key, x, redactor)),
            Json::Object(m) => m.iter_mut().for_each(|(k, x)| self.walk(k, x, redactor)),
            Json::String(_) if FIXED.contains(&key) => {}
            Json::String(s) if is_version(key, s) => {}
            Json::String(s) => {
                if key.ends_with("error") || key == "detail" {
                    for (_, o) in &self.originals {
                        let find = Regex::new(&format!("(?i){}", regex::escape(o))).expect("regex");
                        *s = find.replace_all(s, "redacted").into_owned();
                    }
                }
                *s = redactor.text(s);
            }
            _ => {}
        }
    }

    /// The kinds of originals still in the finished text, as words of their own.
    fn left(&self, text: &str) -> Vec<String> {
        let text = text.to_lowercase();
        let stands = |o: &str| {
            text.match_indices(o).any(|(at, _)| {
                let before = text[..at].chars().next_back();
                let after = text[at + o.len()..].chars().next();
                !before.is_some_and(char::is_alphanumeric)
                    && !after.is_some_and(char::is_alphanumeric)
            })
        };
        self.originals
            .iter()
            .filter(|(_, o)| stands(o))
            .map(|(what, _)| what.to_string())
            .collect()
    }
}

/// Whether this is a version, which can look like an address or a serial.
fn is_version(key: &str, s: &str) -> bool {
    key.ends_with("version") && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'.')
}

/// Whether a string besides the fixed words still holds a name of the computer or its user.
fn named(key: &str, v: &Json, redactor: &Redactor) -> bool {
    match v {
        Json::Array(a) => a.iter().any(|x| named(key, x, redactor)),
        Json::Object(m) => m.iter().any(|(k, x)| named(k, x, redactor)),
        Json::String(s) => !FIXED.contains(&key) && redactor.windows_names(s) != *s,
        _ => false,
    }
}

/// The facts as the capture saves them: masked, searched, as JSON. The reason for leaving them out
/// names the kind of thing found, never the thing.
pub fn document(mut facts: WindowsFacts, redactor: &Redactor) -> Result<String, String> {
    let mut masked = Masked::default();
    if let Some(Answer::Read { facts }) = &mut facts.raw_input {
        for d in &mut facts.devices {
            masked.device(d, redactor);
        }
    }
    if let Some(Answer::Read { facts }) = &mut facts.gaming_input {
        for c in &mut facts.controllers {
            c.name = c.name.as_ref().map(|_| "redacted-name".into());
        }
    }
    let mut v = serde_json::to_value(&facts).map_err(|e| e.to_string())?;
    masked.walk("", &mut v, redactor);
    checked(&v, &masked, redactor)
}

/// The finished document, unless the search still finds something in it.
fn checked(v: &Json, masked: &Masked, redactor: &Redactor) -> Result<String, String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    // Originals are searched for in strings only: a serial of digits can equal a number, or a version.
    let strings = strings(v, &|key, s| !is_version(key, s)).join("\n");
    let mut kinds = masked.left(&strings);
    // A leak is its kind, a space and the thing itself; the thing is never repeated.
    kinds.extend(leaks(&text).iter().map(|l| {
        let kind = l.rsplit_once(' ').map_or("something", |(kind, _)| kind);
        kind.to_string()
    }));
    if named("", v, redactor) {
        kinds.push("a name of the computer or its user".into());
    }
    kinds.sort();
    kinds.dedup();
    if kinds.is_empty() {
        return Ok(text);
    }
    Err(format!(
        "left out: the masking missed something that can identify this machine ({}). Please report \
         this, without the data",
        kinds.join(", ")
    ))
}

/// The names to replace: the computer's and its domain's, and the user's account and profile folder.
pub fn redactor(var: impl Fn(&str) -> Option<String>) -> Redactor {
    let profile = var("USERPROFILE").and_then(|p| {
        p.rsplit(['\\', '/'])
            .find(|x| !x.is_empty())
            .map(String::from)
    });
    let computer: Vec<String> = ["COMPUTERNAME", "USERDOMAIN"]
        .into_iter()
        .filter_map(&var)
        .collect();
    let user: Vec<String> = var("USERNAME").into_iter().chain(profile).collect();
    Redactor::for_windows(&computer, &user)
}

#[cfg(test)]
mod tests {
    use super::*;
    use inputcaps_backends::windows::{
        FACTS_FORMAT, GamingController, GamingInputFacts, OsVersion, PnpPlace, RawInputFacts,
        RawKind, Sightings, SystemFacts,
    };
    use inputcaps_backends::{SystemRoot, probe};
    use inputcaps_model::{AppApi, DeviceClass, ProbeScope};

    /// Made-up originals, each of which must be gone from the document.
    const COMPUTER: &str = "DESK-7Q2XK";
    const DOMAIN: &str = "SAMPLECORP";
    const ACCOUNT: &str = "Jo.Sample";
    const FOLDER: &str = "josam";
    const USB_INSTANCE: &str = "8&1F2E3D4C&0&0000";
    const BLE_INSTANCE: &str = "9&2A3B4C5D&0&0000";
    const SERIAL: &str = "QX7731Z";
    const ADDRESS: &str = "AABBCC000001";
    const USB_CONTAINER: &str = "6f5c3a2e-1b4d-4c8e-9a7f-2d3e4f5a6b7c";
    const BLE_CONTAINER: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
    const UNIT: &str = "sha256:9b1c5e7d20f3a864";
    const GIVEN_NAME: &str = "Robin's pad";
    /// Kept: a driver version that looks like an address.
    const VERSION: &str = "10.18.10.4"; // pii-scan: allow (a version string in a redaction test)

    fn colons(address: &str) -> String {
        let pairs: Vec<&str> = (0..6).map(|i| &address[i * 2..i * 2 + 2]).collect();
        pairs.join(":").to_ascii_lowercase()
    }

    fn pad(interface: &str, vid: &str, pid: &str, pnp: PnpPlace) -> RawDevice {
        let mut d = RawDevice::from_interface(RawKind::Hid, Some(interface));
        d.vendor_id = Some(vid.into());
        d.product_id = Some(pid.into());
        d.usage_page = Some(1);
        d.usage = Some(5);
        d.pnp = Some(pnp);
        d
    }

    fn facts() -> WindowsFacts {
        let class = "{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let usb = pad(
            &format!(r"\\?\HID#VID_1209&PID_0005#{USB_INSTANCE}#{class}"),
            "1209",
            "0005",
            PnpPlace {
                container_id: Some(USB_CONTAINER.into()),
                enumerator: Some("USB".into()),
                bus_name: Some("Sample Pad".into()),
                unit_hash: Some(UNIT.into()),
                parent_enumerator: Some("USB".into()),
                serial: Some(SERIAL.into()),
                driver: Some("HidUsb".into()),
                driver_version: Some(VERSION.into()),
                ..PnpPlace::default()
            },
        );
        let ble = pad(
            &format!(
                r"\\?\HID#{{00001812-0000-1000-8000-00805f9b34fb}}_Dev_VID&02045e_PID&0b13_REV&0509_{}#{BLE_INSTANCE}#{class}",
                ADDRESS.to_ascii_lowercase()
            ),
            "045e",
            "0b13",
            PnpPlace {
                container_id: Some(BLE_CONTAINER.into()),
                enumerator: Some("BTHLE".into()),
                bus_name: Some(GIVEN_NAME.into()),
                bluetooth_address: Some(colons(ADDRESS)),
                ..PnpPlace::default()
            },
        );
        let mut mouse = RawDevice::from_interface(
            RawKind::Mouse,
            Some(r"\\?\ROOT#RDP_MOU#0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd}"),
        );
        mouse.pnp = Some(PnpPlace {
            container_id: Some(NULL_CONTAINER.into()),
            enumerator: Some("ROOT".into()),
            // Names and an instance id in an error's text.
            error: Some(format!(
                r"C:\Users\{FOLDER}\x on {} in {DOMAIN} for {}: HID\{USB_INSTANCE}",
                COMPUTER.to_ascii_lowercase(),
                ACCOUNT.to_ascii_uppercase()
            )),
            ..PnpPlace::default()
        });
        let named = |name: &str, vid: &str, pid: &str| GamingController {
            name: Some(name.into()),
            vendor_id: Some(vid.into()),
            product_id: Some(pid.into()),
            ..GamingController::default()
        };
        WindowsFacts {
            format: FACTS_FORMAT.into(),
            system: SystemFacts {
                version: Some(OsVersion {
                    major: 10,
                    minor: 0,
                    build: 26200,
                }),
                app_container: Some(false),
            },
            raw_input: Some(Answer::Read {
                facts: RawInputFacts {
                    devices: vec![usb, ble, mouse],
                },
            }),
            xinput: None,
            gaming_input: Some(Answer::Read {
                facts: GamingInputFacts {
                    controllers: vec![
                        named("Sample Pad", "1209", "0005"),
                        named(GIVEN_NAME, "045e", "0b13"),
                    ],
                    watched_ms: 600,
                    cut_short: false,
                },
            }),
            gameinput: None,
            sightings: Sightings::default(),
        }
    }

    fn redactor_for(user: &str) -> Redactor {
        redactor(|k| match k {
            "COMPUTERNAME" => Some(COMPUTER.into()),
            "USERDOMAIN" => Some(DOMAIN.into()),
            "USERNAME" => Some(user.into()),
            "USERPROFILE" => Some(format!(r"C:\Users\{FOLDER}")),
            _ => None,
        })
    }

    /// Windows' build number and a driver's version, met by a serial of the same digits.
    #[test]
    fn a_serial_that_equals_a_number_doesnt_stop_the_capture() {
        for serial in ["26200", "18362"] {
            let mut facts = facts();
            let Some(Answer::Read { facts: raw }) = &mut facts.raw_input else {
                panic!("no Raw Input facts");
            };
            let place = raw.devices[0].pnp.as_mut().unwrap();
            place.serial = Some(serial.into());
            place.driver_version = Some("10.0.18362.1".into());
            let text = document(facts.clone(), &redactor_for(ACCOUNT)).unwrap();
            assert!(text.contains("10.0.18362.1"), "{text}");
            assert!(text.contains("26200"), "{text}");
            assert!(text.contains(r#""serial": "redacted-serial-1""#), "{text}");
            // In any other string it still stops it.
            let Some(Answer::Read { facts: raw }) = &mut facts.raw_input else {
                panic!("no Raw Input facts");
            };
            raw.devices[0].pnp.as_mut().unwrap().bus_name = Some(format!("Pad {serial}"));
            assert!(document(facts, &redactor_for(ACCOUNT)).is_err());
        }
    }

    #[test]
    fn nothing_that_names_the_person_or_the_machine_is_left() {
        let originals = [
            COMPUTER.to_string(),
            DOMAIN.to_string(),
            ACCOUNT.to_string(),
            FOLDER.to_string(),
            USB_INSTANCE.to_string(),
            BLE_INSTANCE.to_string(),
            SERIAL.to_string(),
            ADDRESS.to_string(),
            colons(ADDRESS),
            USB_CONTAINER.to_string(),
            BLE_CONTAINER.to_string(),
            UNIT.to_string(),
            GIVEN_NAME.to_string(),
        ];
        let search = |text: &str| -> Vec<String> {
            let text = text.to_ascii_lowercase();
            originals
                .iter()
                .filter(|o| text.contains(&o.to_ascii_lowercase()))
                .cloned()
                .collect()
        };
        // The search itself works: every original is in the facts as read.
        let raw = serde_json::to_string_pretty(&facts()).unwrap();
        assert_eq!(search(&raw), originals);
        assert!(!leaks(&raw).is_empty());

        let masked = document(facts(), &redactor_for(ACCOUNT)).unwrap();
        assert_eq!(search(&masked), Vec::<String>::new(), "{masked}");
        assert_eq!(leaks(&masked), Vec::<String>::new(), "{masked}");
        // What says which device it is, and the driver, stays.
        for kept in [
            "VID_1209&PID_0005",
            "Sample Pad",
            "HidUsb",
            VERSION,
            "REV&0509",
        ] {
            assert!(masked.contains(kept), "{kept}: {masked}");
        }
    }

    #[test]
    fn a_document_that_still_names_the_machine_is_left_out() {
        // An instance id in a place no rule knows.
        let stray = r"USB\VID_0000&PID_0000\7&1A2B3C4D&0&2";
        let mut f = facts();
        if let Some(Answer::Read { facts }) = &mut f.raw_input {
            facts.devices[0].pnp.as_mut().unwrap().driver = Some(stray.into());
        }
        let why = document(f, &redactor_for(ACCOUNT)).unwrap_err();
        assert!(why.contains("device instance"), "{why}");
        assert!(!why.contains("1A2B3C4D"), "{why}");

        // An original that the masking knows, in a field it leaves alone.
        let mut f = facts();
        if let Some(Answer::Read { facts }) = &mut f.raw_input {
            facts.devices[0].pnp.as_mut().unwrap().enumerator = Some(SERIAL.into());
        }
        let why = document(f, &redactor_for(ACCOUNT)).unwrap_err();
        assert!(why.contains("serial") && !why.contains(SERIAL), "{why}");
    }

    #[test]
    fn a_user_named_like_a_fixed_word_breaks_nothing() {
        let text = document(facts(), &redactor_for("mouse")).unwrap();
        let f: WindowsFacts = serde_json::from_str(&text).unwrap();
        let devices = &f.raw_input.as_ref().unwrap().facts().unwrap().devices;
        assert_eq!(devices[2].kind, RawKind::Mouse);
    }

    #[test]
    fn an_interface_name_of_another_form_is_replaced_whole() {
        assert_eq!(Masked::default().interface(r"\\?\odd"), "id1");
    }

    #[test]
    fn placeholders_are_the_same_for_the_same_id() {
        let mut m = Masked::default();
        assert_eq!(m.number("container", "ab"), "container1");
        assert_eq!(m.number("container", "cd"), "container2");
        assert_eq!(m.number("container", "AB"), "container1");
        assert_eq!(m.number("unit", "ab"), "unit1");
    }

    /// Writes `text` as a capture and opens it.
    fn fixture(name: &str, text: &str) -> (std::path::PathBuf, SystemRoot) {
        use inputcaps_backends::windows::CAPTURED;
        let dir = std::env::temp_dir().join(format!("inputcaps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root")).unwrap();
        std::fs::create_dir_all(dir.join("commands")).unwrap();
        std::fs::write(dir.join(format!("commands/{CAPTURED}.json")), text).unwrap();
        let manifest = serde_json::json!({
            "format": 1, "tool_version": "0", "captured_at_ms": 7, "file_count": 0,
            "commands": [{"name": CAPTURED, "argv": [], "output_file": format!("{CAPTURED}.json")}],
            "redaction": []
        });
        std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
        let root = SystemRoot::fixture(&dir).unwrap();
        (dir, root)
    }

    #[test]
    fn a_masked_capture_replays_on_every_system() {
        let text = document(facts(), &redactor_for(ACCOUNT)).unwrap();
        let (dir, root) = fixture("replay", &text);
        let s = probe(&root, &ProbeScope::everything());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(s.environment.unwrap().os.known().unwrap().id, "windows");
        // Three units, still told apart by their containers.
        assert_eq!(s.devices.len(), 3, "{:?}", s.devices);
        let pads: Vec<_> = s
            .devices
            .iter()
            .filter(|d| d.class.known() == Some(&DeviceClass::Gamepad))
            .collect();
        assert_eq!(pads.len(), 2);
        for p in pads {
            let api = |a| p.paths.iter().find(|x| x.app_api == a).unwrap();
            for a in [AppApi::RawInput, AppApi::GamingInput] {
                assert_eq!(api(a).reaches_app, inputcaps_model::Availability::Read);
            }
            assert!(p.identity.uniq.is_some());
        }
    }

    #[test]
    fn a_capture_without_its_facts_says_why() {
        let (dir, root) = fixture("broken", "{}");
        let s = probe(&root, &ProbeScope::everything());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(s.devices.is_empty());
        let layer =
            |l: &&inputcaps_model::SystemLayer| l.layer == inputcaps_model::LayerKind::Device;
        let device = s.layers.iter().find(layer).unwrap();
        assert!(
            matches!(&device.availability,
                inputcaps_model::Availability::Unknown { detail: Some(d), .. } if d.contains("inputcaps-windows")),
            "{device:?}"
        );
    }
}

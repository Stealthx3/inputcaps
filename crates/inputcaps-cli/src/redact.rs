// SPDX-License-Identifier: LGPL-2.1-or-later
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-cli/src/redact.rs;
// adds the serial-bearing keys of input devices (udev ID_SERIAL, evdev uniq), numbered per capture.
//! Redaction of captured text and JSON before anything is written to disk.
//!
//! Rules (also recorded in each capture's manifest):
//! - MAC / Bluetooth addresses (`:`, `_` or `-` separated) → documentation addresses
//!   `00:00:5E:00:53:xx` (RFC 7042), numbered in order of first appearance within one capture
//! - IPv4 addresses other than loopback and 0.0.0.0 → `redacted-ipv4`; IPv6 with `::` → `redacted-ipv6`
//! - The host name and user name of the capturing machine → `redacted-host`, `redacted-user`
//! - JSON keys containing `serial` → `redacted-serial-N`; machine and session ids
//!   (`machine-id`, `machine_id`, `session-id`, `session_id`) → `redacted`
//! - Bluetooth device names and aliases → `redacted-name`
//! - Serial-bearing keys of input devices in text (`ID_SERIAL_SHORT=`, `ID_USB_SERIAL_SHORT=`, `UNIQ=`,
//!   `HID_UNIQ=`, `Uniq=`, `POWER_SUPPLY_SERIAL_NUMBER=`) and sysfs `uniq` files → `redacted-serial-N`,
//!   numbered in order of first appearance within one capture
//! - Serials inside names: udev's `ID_SERIAL=<maker>_<product>_<serial>` and the `/dev/input/by-id` links
//!   made from it, and every serial a capture has read before it starts ([`Redactor::learn`]), wherever it
//!   stands → the same `redacted-serial-N`; maker and product stay
//! - Windows captures: see [`crate::windows`]

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use serde_json::Value as Json;

static MAC: LazyLock<Regex> = LazyLock::new(|| {
    // No \b: addresses often follow `_` (BlueZ `dev_AA_BB_…`), which is a word character.
    // Boundaries are checked by hand in `mac_spans`.
    // One kind of separator: in `Pad_AA:BB:…` the `ad_` isn't part of the address.
    Regex::new(r"(?i)[0-9a-f]{2}(?:(?::[0-9a-f]{2}){5}|(?:_[0-9a-f]{2}){5}|(?:-[0-9a-f]{2}){5})")
        .expect("regex")
});
static SERIAL_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)\b(ID_SERIAL|ID_SERIAL_SHORT|ID_USB_SERIAL|ID_USB_SERIAL_SHORT|UNIQ|HID_UNIQ|Uniq|POWER_SUPPLY_SERIAL_NUMBER)=("?)([^"\n]*)"#)
        .expect("regex")
});
/// A line that holds only numbers, by the format of its file: udev's time stamp, and the bitmaps in an input
/// device's uevent and in /proc/bus/input/devices. A serial of digits can equal one of them by chance.
static NUMBERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:I:[0-9]+|E:USEC_INITIALIZED=[0-9]+|(?:B: |E:)?(?:PROP|EV|KEY|REL|ABS|MSC|SW|LED|SND|FF)=[0-9a-f ]+)\s*$",
    )
    .expect("regex")
});
/// A PCI address: what a USB root hub gives as its serial.
static PCI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{4}:[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]$").expect("regex")
});

/// The value of `key` in udev or uevent text.
fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        let l = l.strip_prefix("E:").unwrap_or(l);
        l.strip_prefix(key)?.strip_prefix('=').map(str::trim)
    })
}

/// Whether the value of a serial-bearing key may stay: nothing, a placeholder, udev's word for "none", or
/// an `ID_SERIAL` that is only maker and product, which udev writes for a device without a serial.
fn may_stay(text: &str, key: &str, v: &str) -> bool {
    let v = v.trim();
    let masked = |v: &str| {
        v.starts_with("redacted-serial-") || is_doc_mac(v) || v.is_empty() || v == "noserial"
    };
    if masked(v) {
        return true;
    }
    let Some(prefix) = key.strip_suffix("SERIAL").filter(|p| p.starts_with("ID_")) else {
        return false;
    };
    if value(text, &format!("{key}_SHORT")).is_some_and(|s| !s.is_empty() && s != "noserial") {
        // With a serial of its own, only a masked one may stand at the end of the name.
        let end = v.rfind("redacted-serial-").map(|at| &v[at + 16..]);
        return end.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            || v.get(v.len().saturating_sub(17)..).is_some_and(is_doc_mac);
    }
    let part = |k: &str| value(text, &format!("{prefix}{k}"));
    matches!((part("VENDOR"), part("MODEL")), (Some(a), Some(b)) if v == format!("{a}_{b}"))
}

/// A serial as udev writes it into names: other characters than its safe ones become `_`.
fn in_names(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join("_");
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || "#+-.:=@_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Replaces `what` by `with` where no letter or digit touches it.
fn replace_whole(s: &str, what: &str, with: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (at, m) in s.match_indices(what) {
        let touches = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        if touches(s[..at].chars().next_back()) || touches(s[at + m.len()..].chars().next()) {
            continue;
        }
        out.push_str(&s[last..at]);
        out.push_str(with);
        last = at + m.len();
    }
    out.push_str(&s[last..]);
    out
}
static IPV4: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:25[0-5]|2[0-4]\d|1?\d?\d)(?:\.(?:25[0-5]|2[0-4]\d|1?\d?\d)){3}\b")
        .expect("regex")
});
/// Email addresses (LIRC remote files credit their contributors), except documentation domains.
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,24}\b")
        .expect("regex")
});

/// Documentation addresses, and systemd unit names (`getty@tty1.service`), which look like emails.
fn is_doc_email(m: &str) -> bool {
    [
        "@example.org",
        "@example.com",
        "@example.net",
        ".service",
        ".socket",
        ".target",
        ".mount",
        ".slice",
        ".timer",
        ".device",
        ".path",
        ".scope",
    ]
    .iter()
    .any(|s| m.ends_with(s))
}

/// The last part of a Windows device instance id as Plug and Play makes it up (`8&1a2b3c4d&0&0000`),
/// after `\` or, in an interface name, `#`.
static PNP_INSTANCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[\\#][0-9a-f]+&[0-9a-f]{1,8}&[0-9a-f]+").expect("regex"));
/// A Bluetooth address as Windows writes it in an interface name.
static PNP_ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:\bDev_|_REV&[0-9a-f]{4}_)[0-9a-f]{12}\b").expect("regex"));

static IPV6: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:[0-9a-f]{1,4}:){1,7}:(?:[0-9a-f]{1,4}(?::[0-9a-f]{1,4}){0,6})?\b|(?i)\b(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}\b")
        .expect("regex")
});

/// Byte spans of MAC-like addresses that are not part of a longer hex/colon run.
fn mac_spans(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let edge = |c: u8| c.is_ascii_hexdigit() || c == b':';
    let mut spans = vec![];
    let mut from = 0;
    while let Some(m) = MAC.find_at(s, from) {
        let before = m.start().checked_sub(1).map(|i| b[i]);
        let after = b.get(m.end()).copied();
        // In `Pad_AA_BB_…` the address starts one pair later than the first match.
        let later = before.is_some_and(|c| c.is_ascii_alphanumeric())
            && MAC
                .find_at(s, m.start() + 3)
                .is_some_and(|n| n.start() == m.start() + 3);
        if later || before.is_some_and(edge) || after.is_some_and(edge) {
            from = m.start() + 1;
        } else {
            spans.push((m.start(), m.end()));
            from = m.end();
        }
    }
    spans
}

/// Whether a MAC-like match is in the documentation range `00:00:5E:00:53:xx` (any separator).
fn is_doc_mac(m: &str) -> bool {
    m.len() == 17
        && m[..15]
            .replace(['_', '-'], ":")
            .eq_ignore_ascii_case("00:00:5e:00:53:")
}

/// Identity of the capturing machine, replaced wherever it appears.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    host: Option<Regex>,
    user: Option<Regex>,
    /// On Windows: the computer's and the user's names in any case, and what stands for each.
    windows: Vec<(Regex, &'static str)>,
    /// Leave documentation addresses alone (when re-redacting an already redacted fixture).
    keep_pseudo: bool,
    /// Addresses seen so far, in order: each gets the next documentation address. Numbering
    /// instead of hashing keeps one device stable within a capture without making it linkable
    /// across captures.
    seen: Arc<Mutex<HashMap<String, u8>>>,
    /// Serials seen so far, numbered the same way.
    serials: Arc<Mutex<HashMap<String, u32>>>,
    /// Serials to replace wherever they stand, the longest first.
    known: Arc<Mutex<Vec<String>>>,
}

fn word(s: &str) -> Option<Regex> {
    let s = s.trim();
    (s.len() >= 2).then(|| Regex::new(&format!(r"\b{}\b", regex::escape(s))).expect("regex"))
}

/// The rules, one line each, for the manifest.
pub const RULES: &[&str] = &[
    "MAC and Bluetooth addresses replaced by documentation addresses (00:00:5E:00:53:xx), numbered per capture",
    "IPv4 (except loopback) and IPv6 addresses replaced",
    "host name and user name of the capturing machine replaced",
    "JSON values under keys containing 'serial' numbered per capture; machine and session ids removed",
    "Bluetooth device names and aliases replaced",
    "serials in udev values, in names made from them (/dev/input/by-id), in uniq strings and in battery names replaced by redacted-serial-N, numbered per capture; maker and product stay",
    "DMI data, power-supply model and serial strings and USB serial attributes are never stored; serials are read only to find them elsewhere",
];

impl Redactor {
    /// A redactor for this host and user.
    pub fn new(host: Option<&str>, user: Option<&str>) -> Self {
        Self {
            host: host.and_then(word),
            user: user.and_then(word),
            ..Self::default()
        }
    }

    /// A redactor for a Windows computer and its user, whose names Windows writes in different
    /// cases. Each can have several: an account's name and its profile folder's can differ.
    pub fn for_windows(computer: &[String], user: &[String]) -> Self {
        let find = |names: &[String], with: &'static str| -> Vec<(Regex, &'static str)> {
            let names = names.iter().map(|n| n.trim()).filter(|n| n.len() >= 2);
            names
                .map(|n| Regex::new(&format!("(?i){}", regex::escape(n))).expect("regex"))
                .map(|r| (r, with))
                .collect()
        };
        let mut windows = find(computer, "redacted-host");
        windows.extend(find(user, "redacted-user"));
        // The longest first: one name can be part of another.
        windows.sort_by_key(|(r, _)| std::cmp::Reverse(r.as_str().len()));
        Self {
            windows,
            ..Self::default()
        }
    }

    /// Replaces the Windows computer's and user's names where they stand as words of their own.
    pub fn windows_names(&self, s: &str) -> String {
        let mut out = s.to_string();
        for (name, with) in &self.windows {
            let src = out;
            out = String::with_capacity(src.len());
            let mut last = 0;
            for m in name.find_iter(&src) {
                let before = src[..m.start()].chars().next_back();
                let after = src[m.end()..].chars().next();
                if before.is_some_and(char::is_alphanumeric)
                    || after.is_some_and(char::is_alphanumeric)
                {
                    continue;
                }
                out.push_str(&src[last..m.start()]);
                out.push_str(with);
                last = m.end();
            }
            out.push_str(&src[last..]);
        }
        out
    }

    /// A redactor for fixtures that were already redacted: pseudo addresses stay as they are.
    pub fn for_redacted_fixture() -> Self {
        Self {
            keep_pseudo: true,
            ..Self::default()
        }
    }

    fn macs(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        for (a, z) in mac_spans(s) {
            let m = &s[a..z];
            out.push_str(&s[last..a]);
            if self.keep_pseudo && is_doc_mac(m) {
                out.push_str(m);
            } else {
                let sep = &m[2..3];
                let key = m.replace(['_', '-'], ":").to_ascii_lowercase();
                let n = {
                    let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
                    let next = seen.len() as u8; // wraps after 256 devices; never reached in practice
                    *seen.entry(key).or_insert(next)
                };
                out.push_str(&["00", "00", "5E", "00", "53", &format!("{n:02X}")].join(sep));
            }
            last = z;
        }
        out.push_str(&s[last..]);
        out
    }

    /// The placeholder for one serial: `redacted-serial-N`, the same N for the same serial within
    /// one capture. An empty value stays empty; an already redacted one is kept.
    pub fn serial(&self, v: &str) -> String {
        let v = v.trim();
        if v.is_empty() || v.starts_with("redacted-serial-") {
            return v.to_string();
        }
        let mut seen = self.serials.lock().unwrap_or_else(|e| e.into_inner());
        let next = seen.len() as u32 + 1;
        format!(
            "redacted-serial-{}",
            *seen.entry(in_names(v)).or_insert(next)
        )
    }

    /// Remembers a serial that this machine's devices have, to replace it wherever it stands. Not one that
    /// could be any other text (short, without a digit, one digit repeated), nor a root hub's, which is its
    /// PCI address; those are still replaced under the keys that hold serials. Addresses have their own rule.
    pub fn learn(&self, v: &str) {
        let v = v.trim();
        let first = v.chars().next();
        if v.len() <= 4
            || !v.bytes().any(|b| b.is_ascii_digit())
            || v.chars().all(|c| Some(c) == first)
            || PCI.is_match(v)
            || mac_spans(v) == [(0, v.len())]
        {
            return;
        }
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        for form in [v.to_string(), in_names(v)] {
            if !known.contains(&form) {
                known.push(form);
            }
        }
        known.sort_by_key(|k| std::cmp::Reverse(k.len()));
    }

    /// Replaces the serials in names: the one udev's `ID_SERIAL` ends with, there and in the links made
    /// from it, however short it is; then every learned one.
    fn names(&self, s: &str) -> String {
        let mut out = s.to_string();
        for key in ["ID_SERIAL", "ID_USB_SERIAL"] {
            let (Some(full), Some(short)) = (value(s, key), value(s, &format!("{key}_SHORT")))
            else {
                continue;
            };
            let named = full.strip_suffix(short).filter(|p| p.ends_with('_'));
            if let Some(named) = named
                && !may_stay("", "ID_SERIAL_SHORT", short)
                && mac_spans(short) != [(0, short.len())]
            {
                out = replace_whole(&out, full, &format!("{named}{}", self.serial(short)));
            }
        }
        let known = self.known.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for k in known {
            if out.contains(&k) {
                let with = self.serial(&k);
                out = out
                    .split_inclusive('\n')
                    .map(|line| match NUMBERS.is_match(line) {
                        true => line.to_string(),
                        false => replace_whole(line, &k, &with),
                    })
                    .collect();
            }
        }
        out
    }

    /// What a finished text still holds that must not leave this machine: the kinds, never the things.
    pub fn left(&self, text: &str) -> Vec<String> {
        self.found(text, text)
    }

    /// The same for finished JSON. Learned serials are searched for in its strings only: a number that equals
    /// one is a number, and the masking leaves it alone.
    pub fn left_in_json(&self, v: &Json) -> Vec<String> {
        self.found(&v.to_string(), &strings(v, &|_, _| true).join("\n"))
    }

    fn found(&self, text: &str, serials_in: &str) -> Vec<String> {
        let mut kinds: Vec<String> = leaks(text)
            .iter()
            .map(|l| {
                l.rsplit_once(' ')
                    .map_or("something", |(k, _)| k)
                    .to_string()
            })
            .collect();
        if self.names(serials_in) != serials_in {
            kinds.push("serial".into());
        }
        kinds.sort();
        kinds.dedup();
        kinds
    }

    /// Redacts the contents of a sysfs `uniq` file (a serial or a Bluetooth address).
    pub fn uniq(&self, s: &str) -> String {
        let v = s.trim();
        if v.is_empty() {
            return s.to_string();
        }
        let redacted = self.macs(v);
        if redacted != v || (self.keep_pseudo && is_doc_mac(v)) {
            format!("{redacted}\n")
        } else {
            format!("{}\n", self.serial(v))
        }
    }

    /// Redacts free text.
    pub fn text(&self, s: &str) -> String {
        let mut out = self.macs(&self.names(s));
        let src = out;
        out = SERIAL_KEY
            .replace_all(&src, |c: &regex::Captures<'_>| {
                let v = &c[3];
                // A Bluetooth address in UNIQ= was already replaced by the MAC rule.
                if may_stay(&src, &c[1], v) {
                    return c[0].to_string();
                }
                format!("{}={}{}", &c[1], &c[2], self.serial(v))
            })
            .into_owned();
        out = EMAIL
            .replace_all(&out, |c: &regex::Captures<'_>| {
                if is_doc_email(&c[0]) {
                    c[0].to_string()
                } else {
                    "redacted@example.org".to_string()
                }
            })
            .into_owned();
        let src = out.clone();
        out = IPV4
            .replace_all(&src, |c: &regex::Captures<'_>| match &c[0] {
                "127.0.0.1" | "0.0.0.0" => c[0].to_string(),
                _ => "redacted-ipv4".to_string(),
            })
            .into_owned();
        out = IPV6
            .replace_all(&out, |c: &regex::Captures<'_>| match &c[0] {
                "::1" | "::" => c[0].to_string(),
                _ => "redacted-ipv6".to_string(),
            })
            .into_owned();
        if let Some(h) = &self.host {
            out = h.replace_all(&out, "redacted-host").into_owned();
        }
        if let Some(u) = &self.user {
            out = u.replace_all(&out, "redacted-user").into_owned();
        }
        self.windows_names(&out)
    }

    /// Redacts a JSON document in place.
    pub fn json(&self, v: &mut Json) {
        self.walk(v, false);
    }

    fn walk(&self, v: &mut Json, bluetooth: bool) {
        match v {
            Json::String(s) => *s = self.text(s),
            Json::Array(a) => a.iter_mut().for_each(|x| self.walk(x, bluetooth)),
            Json::Object(map) => {
                let bt = bluetooth
                    || map
                        .keys()
                        .any(|k| k.starts_with("api.bluez5.") || k == "org.bluez.Device1");
                // Keys can carry addresses too (BlueZ object paths), so the map is rebuilt.
                let entries = std::mem::take(map);
                for (k, mut val) in entries {
                    self.entry(&k, &mut val, bt);
                    map.insert(self.text(&k), val);
                }
            }
            _ => {}
        }
    }

    fn entry(&self, k: &str, val: &mut Json, bt: bool) {
        let kl = k.to_ascii_lowercase();
        if kl.contains("serial")
            && let Json::String(s) = val
        {
            *s = self.serial(s);
            return;
        }
        if kl.contains("machine-id")
            || kl.contains("machine_id")
            || kl.contains("session-id")
            || kl.contains("session_id")
            || kl == "host_name"
            || kl == "user_name"
        {
            *val = Json::String("redacted".into());
            return;
        }
        let name_key = matches!(
            k,
            "Name"
                | "Alias"
                | "device.description"
                | "device.alias"
                | "device.nick"
                | "node.description"
                | "node.nick"
                | "media.name"
                | "description"
        );
        if bt && name_key {
            match val {
                Json::String(_) => {
                    *val = Json::String("redacted-name".into());
                    return;
                }
                // busctl --json: {"type":"s","data":"..."}
                Json::Object(o) if o.contains_key("data") => {
                    o.insert("data".into(), Json::String("redacted-name".into()));
                    return;
                }
                _ => {}
            }
        }
        self.walk(val, bt);
    }
}

/// The keys and the strings in `v` for which `wanted` (the key it stands under, the string) holds.
pub fn strings<'a>(v: &'a Json, wanted: &dyn Fn(&str, &str) -> bool) -> Vec<&'a str> {
    fn walk<'a>(k: &str, v: &'a Json, w: &dyn Fn(&str, &str) -> bool, out: &mut Vec<&'a str>) {
        match v {
            Json::String(s) if w(k, s) => out.push(s),
            Json::Array(a) => a.iter().for_each(|x| walk(k, x, w, out)),
            Json::Object(m) => m.iter().for_each(|(k, x)| {
                out.push(k);
                walk(k, x, w, out);
            }),
            _ => {}
        }
    }
    let mut out = vec![];
    walk("", v, wanted, &mut out);
    out
}

/// Whether the contents of a `uniq` file are empty or already a placeholder.
pub fn uniq_is_redacted(s: &str) -> bool {
    let v = s.trim();
    v.is_empty() || v.starts_with("redacted-serial-") || is_doc_mac(v)
}

/// Patterns that must never appear in a redacted capture. Returns the offending matches.
pub fn leaks(text: &str) -> Vec<String> {
    let serials = SERIAL_KEY
        .captures_iter(text)
        .filter_map(|c| (!may_stay(text, &c[1], &c[3])).then(|| format!("serial {}=…", &c[1])));
    let mut out: Vec<String> = serials.collect();
    // The links of a device with a serial are made from its name, so they must hold the placeholder too.
    let short = value(text, "ID_SERIAL_SHORT").filter(|s| !s.is_empty() && *s != "noserial");
    if short.is_some() {
        let links = text.lines().filter(|l| l.contains("/by-id/"));
        out.extend(
            links
                .filter(|l| {
                    !l.contains("redacted-serial-")
                        && !mac_spans(l).iter().any(|(a, z)| is_doc_mac(&l[*a..*z]))
                })
                .map(|_| "serial by-id/…".to_string()),
        );
    }
    out.extend(
        mac_spans(text)
            .into_iter()
            .map(|(a, z)| &text[a..z])
            .filter(|m| !is_doc_mac(m))
            .map(|m| format!("mac {m}")),
    );
    out.extend(
        EMAIL
            .find_iter(text)
            .map(|m| m.as_str())
            .filter(|m| !is_doc_email(m))
            .map(|m| format!("email {m}")),
    );
    out.extend(
        IPV4.find_iter(text)
            // In this library's own facts a driver's version can look like an address.
            .filter(|m| !text[..m.start()].ends_with(r#"version": ""#))
            .map(|m| m.as_str())
            .filter(|m| *m != "127.0.0.1" && *m != "0.0.0.0")
            .map(|m| format!("ipv4 {m}")),
    );
    for (what, find) in [
        ("device instance", &PNP_INSTANCE),
        ("Bluetooth address", &PNP_ADDRESS),
    ] {
        out.extend(
            find.find_iter(text)
                .map(|m| format!("{what} {}", m.as_str())),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macs_are_stable_pseudo_addresses() {
        let r = Redactor::default();
        let a = r.text("dev AA:BB:CC:00:00:01 and bluez_card.AA_BB_CC_00_00_01");
        assert!(!a.contains("AA:BB:CC"));
        assert!(!a.contains("AA_BB_CC"));
        let colon = a.split_whitespace().nth(1).unwrap();
        assert_eq!(colon, "00:00:5E:00:53:00");
        // Same address, different separators, same pseudo address.
        assert!(a.contains(&colon.replace(':', "_")));
        assert!(leaks(&a).is_empty());
    }

    #[test]
    fn addresses_after_underscores_and_in_keys() {
        let r = Redactor::default();
        let mut v: Json = serde_json::json!({"/org/bluez/hci0/dev_AA_BB_CC_00_00_01": {"x": "dev_AA_BB_CC_00_00_01"}});
        r.json(&mut v);
        let s = v.to_string();
        assert!(!s.contains("AA_BB_CC"), "{s}");
        assert!(leaks(&s).is_empty());
        assert_eq!(leaks("path dev_AA_BB_CC_00_00_01").len(), 1);
        // After a word that ends in hex digits.
        for sep in [":", "_", "-"] {
            let name = format!(
                "Vendor_Pad_{}-event",
                ["AA", "BB", "CC", "00", "00", "01"].join(sep)
            );
            assert_eq!(leaks(&name).len(), 1, "{name}");
            let masked = Redactor::default().text(&name);
            let doc = ["00", "00", "5E", "00", "53", "00"].join(sep);
            assert_eq!(masked, format!("Vendor_Pad_{doc}-event"));
            assert!(leaks(&masked).is_empty(), "{masked}");
        }
        // Not an address: part of a longer hex/colon run.
        assert!(leaks("aa:bb:cc:00:00:01:77").is_empty());
    }

    #[test]
    fn addresses_are_numbered_per_capture() {
        let r = Redactor::default();
        let t = r.text("AA:BB:CC:00:00:02 AA:BB:CC:00:00:03 aa-bb-cc-00-00-02");
        assert_eq!(t, "00:00:5E:00:53:00 00:00:5E:00:53:01 00-00-5E-00-53-00");
        // A new capture starts again: nothing links devices across captures.
        assert_eq!(
            Redactor::default().text("AA:BB:CC:00:00:03"),
            "00:00:5E:00:53:00"
        );
    }

    #[test]
    fn re_redaction_keeps_pseudo_addresses() {
        let once = Redactor::default().text("a AA:BB:CC:00:00:01");
        let twice = Redactor::for_redacted_fixture().text(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn ips_host_user() {
        let r = Redactor::new(Some("studio-desk"), Some("alex"));
        let t = r
            .text("raop 192.0.2.12 on studio-desk by alex; lo 127.0.0.1; fe80::200:5eff:fe00:5300"); // pii-scan: allow (test input)
        assert_eq!(
            t,
            "raop redacted-ipv4 on redacted-host by redacted-user; lo 127.0.0.1; redacted-ipv6"
        );
    }

    #[test]
    fn cec_physical_addresses_are_numbers() {
        // Snapshots carry the CEC physical address as a number, so no dotted form needs an exception.
        let r = Redactor::default();
        let mut v: Json = serde_json::json!({"physical_address": 4096, "ip": "192.0.2.7"});
        r.json(&mut v);
        assert_eq!(v["physical_address"], 4096);
        assert_eq!(v["ip"], "redacted-ipv4");
        assert!(!leaks(r#""address": "192.0.2.9""#).is_empty());
        assert!(!leaks(r#""physical_address": "1.1.1.1""#).is_empty());
        // Contributors' emails in LIRC remote files.
        assert_eq!(
            r.text("by A. Person <someone@isp.invalid>"),
            "by A. Person <redacted@example.org>"
        );
        assert!(!leaks("someone@isp.invalid").is_empty() && leaks("x@example.org").is_empty());
        assert_eq!(r.text("getty@tty1.service"), "getty@tty1.service");
    }

    #[test]
    fn a_number_that_equals_a_serial_stays_a_number() {
        let r = Redactor::default();
        r.learn("120013");
        // Numbers by the format of their file.
        for line in [
            "I:120013\n",
            "E:USEC_INITIALIZED=120013\n",
            "B: EV=120013\n",
            "EV=120013\n",
            "KEY=402000002 120013 fffffffffffffffe\n",
        ] {
            assert_eq!(r.text(line), line);
            assert!(r.left(line).is_empty(), "{line}");
        }
        // Anywhere else it is the serial, also next to such a line.
        let t = r.text("I:120013\nS:input/by-id/usb-Pad_120013-event\nHID_UNIQ=120013\n");
        assert_eq!(
            t,
            "I:120013\nS:input/by-id/usb-Pad_redacted-serial-1-event\nHID_UNIQ=redacted-serial-1\n"
        );
        // In JSON the numbers stay, and the search doesn't take them for the serial; a string is one.
        let mut v = serde_json::json!({"axis": {"value": 120013}, "name": "Pad 120013"});
        assert_eq!(r.left_in_json(&v), ["serial"]);
        r.json(&mut v);
        assert_eq!(v["axis"]["value"], 120013);
        assert_eq!(v["name"], "Pad redacted-serial-1");
        assert!(r.left_in_json(&v).is_empty());
        let key = serde_json::json!({"120013": 1});
        assert_eq!(r.left_in_json(&key), ["serial"]);
    }

    #[test]
    fn json_serials_and_bt_names() {
        let r = Redactor::default();
        let mut v: Json = serde_json::json!([
            {"info": {"props": {"device.serial": "ABC123", "device.name": "alsa_card.pci"}}},
            {"info": {"props": {"api.bluez5.address": "AA:BB:CC:00:00:01", "device.description": "Alex's WH-1000XM4"}}},
            {"/org/bluez/hci0/dev_AA_BB_CC_00_00_01": {"org.bluez.Device1": {"Name": {"type": "s", "data": "Alex phone"}}}}
        ]);
        r.json(&mut v);
        let s = v.to_string();
        assert!(!s.contains("ABC123"));
        assert!(s.contains("redacted-serial-1"));
        assert!(!s.contains("Alex"));
        assert!(s.contains("alsa_card.pci"));
        assert!(leaks(&s).is_empty());
    }

    #[test]
    fn machine_and_session_ids_removed() {
        let r = Redactor::default();
        let mut v: Json = serde_json::json!({
            "application.process.machine_id": "0123456789abcdef0123456789abcdef",
            "application.process.session_id": "4",
            "machine-id": "fedcba9876543210fedcba9876543210"
        });
        r.json(&mut v);
        let s = v.to_string();
        assert!(!s.contains("0123456789abcdef"), "{s}");
        assert!(!s.contains("fedcba98"), "{s}");
        assert!(!s.contains(r#""4""#), "{s}");
    }

    #[test]
    fn leak_scan_flags_real_addresses() {
        assert_eq!(leaks("x AA:BB:CC:00:00:01 y 198.51.100.4").len(), 2);
        assert!(leaks("x 00:00:5E:00:53:07").is_empty());
        assert!(leaks("version 0000:00:1f.3 1.4.2").is_empty());
    }

    #[test]
    fn input_serials_are_numbered_per_capture() {
        let r = Redactor::default();
        let t = r.text("E:ID_SERIAL=Vendor_Pad_0123ABCD\nE:ID_SERIAL_SHORT=0123ABCD\nE:ID_SERIAL=Vendor_Pad_0123ABCD\nU: Uniq=\nUNIQ=\"0123ABCD\"\n");
        assert!(!t.contains("0123ABCD"), "{t}");
        assert!(t.contains("E:ID_SERIAL=Vendor_Pad_redacted-serial-1\nE:ID_SERIAL_SHORT=redacted-serial-1\nE:ID_SERIAL=Vendor_Pad_redacted-serial-1"), "{t}");
        assert!(t.contains("U: Uniq=\n"), "{t}");
        assert!(t.contains("UNIQ=\"redacted-serial-1\""), "{t}");
        assert!(leaks(&t).is_empty(), "{:?}", leaks(&t));
        assert_eq!(leaks("E:ID_SERIAL=abc").len(), 1);
    }

    #[test]
    fn serials_in_names() {
        let entry = |serial: &str| {
            format!(
                "S:input/by-id/usb-Vendor_Pad_{serial}-event-joystick\nE:ID_VENDOR=Vendor\nE:ID_MODEL=Pad\nE:ID_SERIAL=Vendor_Pad_{serial}\nE:ID_SERIAL_SHORT={serial}\n"
            )
        };
        // However short it is: the link is made from the name next to it.
        for serial in ["0123ABCD", "7", "28754-0000:00:02.1:00.0-1"] {
            let raw = entry(serial);
            assert!(leaks(&raw).iter().any(|l| l.contains("by-id")), "{raw}");
            let r = Redactor::default();
            let t = r.text(&raw);
            assert_eq!(t, entry("redacted-serial-1"));
            assert!(r.left(&t).is_empty(), "{:?}", r.left(&t));
            // Masked twice is masked once.
            assert_eq!(Redactor::for_redacted_fixture().text(&t), t);
        }
        // A serial that is an address: the address rule, in the link as well.
        let t = Redactor::default().text(&entry("AA:BB:CC:00:00:01"));
        assert_eq!(t, entry("00:00:5E:00:53:00"));
        assert!(leaks(&t).is_empty(), "{:?}", leaks(&t));
        // Without a serial the name is maker and product, and stays.
        let none = "S:input/by-id/usb-Vendor_Pad-event-joystick\nE:ID_VENDOR=Vendor\nE:ID_MODEL=Pad\nE:ID_SERIAL=Vendor_Pad\n";
        assert_eq!(Redactor::default().text(none), none);
        assert!(leaks(none).is_empty());
        assert_eq!(
            Redactor::default().text("E:ID_SERIAL=noserial"),
            "E:ID_SERIAL=noserial"
        );
    }

    #[test]
    fn learned_serials_are_replaced_wherever_they_stand() {
        let r = Redactor::default();
        r.learn("FXA 91-23\n");
        assert_eq!(
            r.text("steam-controller-FXA_91-23-battery HID_UNIQ=FXA 91-23"),
            "steam-controller-redacted-serial-1-battery HID_UNIQ=redacted-serial-1"
        );
        assert_eq!(r.uniq("FXA 91-23\n"), "redacted-serial-1\n");
        // Part of something longer is something else.
        assert_eq!(r.text("XFXA_91-234"), "XFXA_91-234");
        assert_eq!(r.left("a FXA_91-23 b"), ["serial"]);
        // Never learned: what could be other text, and a root hub's PCI address.
        for v in [
            "1",
            "0000",
            "00000000",
            "Controller",
            "0000:02:00.0",
            "AA:BB:CC:00:00:01",
        ] {
            r.learn(v);
        }
        let path = "devices/pci0000:00/0000:02:00.0/usb1/1-1 Controller 00000000";
        assert_eq!(r.text(path), path);
        // Batteries name a serial under a key of their own.
        assert_eq!(leaks("POWER_SUPPLY_SERIAL_NUMBER=ab-1").len(), 1);
        assert_eq!(leaks("HID_UNIQ=ab-1").len(), 1);
    }

    #[test]
    fn uniq_files() {
        let r = Redactor::default();
        assert_eq!(r.uniq("aa:bb:cc:00:00:07\n"), "00:00:5E:00:53:00\n");
        assert_eq!(r.uniq("SN-42\n"), "redacted-serial-1\n");
        assert_eq!(r.uniq("\n"), "\n");
        assert_eq!(
            r.text("UNIQ=\"aa:bb:cc:00:00:07\""),
            "UNIQ=\"00:00:5E:00:53:00\""
        );
    }
}

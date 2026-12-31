// SPDX-License-Identifier: LGPL-2.1-or-later
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-cli/src/capture.rs;
// collects input devices (sysfs input, hidraw, power_supply, leds, rc, the udev database) instead of sound.
//! `inputcaps capture`: saves the files that InputCaps reads into a redacted tarball. Read-only and
//! passive:
//! - only regular files under `/proc`, `/sys`, `/run/udev/data` and `/etc` are read, never `/dev`:
//!   no device node is opened and no input event is read;
//! - no external command is run; the library's own evdev reader runs in-process and opens event
//!   nodes read-only for two ioctls (axis ranges, key repeat), never reading an event;
//! - serials never leave the machine: udev `ID_SERIAL` values and evdev `uniq` strings are replaced,
//!   USB `serial` attributes are never collected, and HID report descriptors carry no strings.
//!
//! On Windows it saves this library's own facts (`inputcaps-windows.json`) instead, masked and
//! searched by [`crate::windows`].

// Most of this copies Linux's files.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use inputcaps_backends::manifest::{CAPTURE_FORMAT, CapturedCommand, CapturedSandbox, Manifest};

use crate::redact::{RULES, Redactor};

/// Creates a symbolic link (captures keep sysfs' links).
pub(crate) fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link);
    #[cfg(not(unix))]
    {
        let _ = (target, link);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "captures hold symbolic links and are imported on Linux",
        ))
    }
}

const MAX_FILE: u64 = 1 << 20;

/// Kernel modules whose state a capture records (initstate and parameters, never the full module
/// list, which would describe the machine).
const INPUT_MODULES: &[&str] = &[
    "evdev",
    "joydev",
    "uhid",
    "uinput",
    "hid",
    "hid_generic",
    "usbhid",
    "hid_playstation",
    "hid_sony",
    "hid_nintendo",
    "hid_microsoft",
    "hid_steam",
    "xpad",
    "rc_core",
    "rc_loopback",
    "vivid",
    "ir_rc6_decoder",
    "ir_nec_decoder",
];

/// Attributes copied from input, HID, USB, Bluetooth and I2C device directories and their
/// parents. Serial numbers are deliberately absent; `uniq` is copied redacted.
const DEVICE_ATTRS: &[&str] = &[
    "name",
    "phys",
    "uniq",
    "properties",
    "modalias",
    "uevent",
    "id/bustype",
    "id/vendor",
    "id/product",
    "id/version",
    "capabilities/ev",
    "capabilities/key",
    "capabilities/abs",
    "capabilities/rel",
    "capabilities/msc",
    "capabilities/sw",
    "capabilities/led",
    "capabilities/snd",
    "capabilities/ff",
    // HID: the report descriptor (binary, no strings) and the bound driver.
    "report_descriptor",
    "country",
    // USB device and interface: ids, speed and the polling interval of each endpoint.
    "idVendor",
    "idProduct",
    "bcdDevice",
    "bcdUSB",
    "speed",
    "version",
    "manufacturer",
    "product",
    "bInterfaceClass",
    "bInterfaceSubClass",
    "bInterfaceProtocol",
    "bNumEndpoints",
    "ep_81/bInterval",
    "ep_81/type",
    "ep_82/bInterval",
    "ep_82/type",
    "ep_83/bInterval",
    "ep_83/type",
    "ep_84/bInterval",
    "ep_84/type",
    "ep_85/bInterval",
    "ep_85/type",
    "ep_86/bInterval",
    "ep_86/type",
    "ep_87/bInterval",
    "ep_87/type",
    "ep_88/bInterval",
    "ep_88/type",
    "power/control",
    "power/runtime_status",
];

/// Attributes of a power supply (controller batteries). Model, manufacturer and serial strings
/// are left out.
const SUPPLY_ATTRS: &[&str] = &[
    "type",
    "scope",
    "present",
    "online",
    "status",
    "capacity",
    "capacity_level",
    "uevent",
];

/// Options for a capture.
#[derive(Debug, Clone)]
pub struct Options {
    /// Directory to write the tarball into.
    pub out_dir: PathBuf,
    /// Label for the tarball name, e.g. `lab`.
    pub label: String,
    /// Opt-in: query the CEC bus (query messages only) and store what answered.
    pub cec: bool,
}

/// Whether this is one of an input device's bitmap files, which the kernel writes as hex numbers.
fn is_bitmap(path: &Path, data: &[u8]) -> bool {
    let named = |p: Option<&Path>, n: &str| p.and_then(Path::file_name).is_some_and(|x| x == n);
    (named(path.parent(), "capabilities") || named(Some(path), "properties"))
        && data
            .iter()
            .all(|b| b.is_ascii_hexdigit() || matches!(b, b' ' | b'\n'))
}

struct Staging {
    dir: PathBuf,
    redactor: Redactor,
    files: usize,
    seen: BTreeSet<PathBuf>,
    notes: Vec<String>,
}

impl Staging {
    /// Where `live` goes in the staging tree. Path names are redacted like file contents: sysfs
    /// names some devices by their address (`ps-controller-battery-<address>`).
    fn dest(&self, live: &Path) -> PathBuf {
        let rel = live.strip_prefix("/").unwrap_or(live);
        self.dir
            .join("root")
            .join(self.redactor.text(&rel.to_string_lossy()))
    }

    /// Copies one regular file (redacting it), or recreates one symlink with the same target.
    fn copy(&mut self, live: &Path) {
        if !self.seen.insert(live.to_path_buf()) || live.starts_with("/dev") {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(live) else {
            return;
        };
        let dest = self.dest(live);
        if let Some(p) = dest.parent() {
            let _ = fs::create_dir_all(p);
        }
        if meta.file_type().is_symlink() {
            if let Ok(target) = fs::read_link(live) {
                let _ = symlink(self.redactor.text(&target.to_string_lossy()), &dest);
            }
            return;
        }
        if !meta.is_file() {
            return;
        }
        let mut buf = Vec::new();
        // procfs/sysfs report size 0 or 4096, so read with a cap instead of trusting the size.
        match fs::File::open(live).and_then(|f| f.take(MAX_FILE).read_to_end(&mut buf)) {
            Ok(_) => {}
            Err(e) => {
                if e.kind() != io::ErrorKind::PermissionDenied {
                    self.notes
                        .push(format!("unreadable: {} ({})", live.display(), e.kind()));
                }
                return;
            }
        }
        let name = live.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let data = if name == "report_descriptor" || name == "descriptors" {
            // HID report descriptors and USB descriptors carry string indexes only, never the
            // serial string itself.
            buf
        } else if name == "uniq" {
            self.redactor
                .uniq(&String::from_utf8_lossy(&buf))
                .into_bytes()
        } else if is_bitmap(live, &buf) {
            // Only numbers: a serial of digits can equal one of them by chance.
            buf
        } else if let Ok(text) = std::str::from_utf8(&buf) {
            let text = self.redactor.text(text);
            let left = self.redactor.left(&text);
            if !left.is_empty() {
                self.notes.push(format!(
                    "left out, the masking missed something in it ({}): {}",
                    left.join(", "),
                    live.display()
                ));
                return;
            }
            text.into_bytes()
        } else {
            self.notes.push(format!(
                "binary file not redacted, skipped: {}",
                live.display()
            ));
            return;
        };
        if fs::write(&dest, data).is_ok() {
            self.files += 1;
        }
    }

    /// Reads the serials of input devices, hidraw devices and batteries, so that the masking finds them inside
    /// names too. They are only remembered, never stored.
    fn learn_serials(&self) {
        let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default();
        for class in ["/sys/class/input", "/sys/class/hidraw"] {
            for entry in class_entries(class) {
                let Ok(real) = fs::canonicalize(entry) else {
                    continue;
                };
                for dir in real
                    .ancestors()
                    .take_while(|d| d.starts_with("/sys/devices"))
                {
                    self.redactor.learn(&read(dir.join("uniq")));
                    if let Some(v) = read(dir.join("uevent"))
                        .lines()
                        .find_map(|l| l.strip_prefix("HID_UNIQ="))
                    {
                        self.redactor.learn(v);
                    }
                    // The USB device itself; above it are only hubs.
                    if dir.join("idVendor").is_file() {
                        self.redactor.learn(&read(dir.join("serial")));
                        break;
                    }
                }
            }
        }
        for p in class_entries("/sys/class/power_supply") {
            self.redactor.learn(&read(p.join("serial_number")));
        }
    }

    /// Stores a command's output as JSON, masked and searched; left out with the reason if the search still
    /// finds something.
    fn store(&self, rec: &mut CapturedCommand, mut v: serde_json::Value) {
        self.redactor.json(&mut v);
        let mut s = serde_json::to_string_pretty(&v).unwrap_or_default();
        s.push('\n');
        let left = self.redactor.left_in_json(&v);
        if !left.is_empty() {
            rec.exit_code = None;
            rec.skipped = Some(format!(
                "left out, the masking missed something in it ({})",
                left.join(", ")
            ));
            return;
        }
        let file = format!("{}.json", rec.name);
        if fs::write(self.dir.join("commands").join(&file), s).is_ok() {
            rec.output_file = Some(file);
        }
    }

    /// Copies a directory tree of regular files and symlinks (not following links).
    fn copy_tree(&mut self, live: &Path, depth: u32) {
        if depth == 0 {
            return;
        }
        let Ok(entries) = fs::read_dir(live) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                self.copy_tree(&p, depth - 1);
            } else if ft.is_file() || ft.is_symlink() {
                self.copy(&p);
            }
        }
    }

    /// Records a /sys/class/<class>/<entry> link and copies `attrs` from the target and up to
    /// `parents` parent devices.
    fn copy_device(&mut self, class_entry: &Path, parents: u32, attrs: &[&str]) {
        self.copy(class_entry);
        let Ok(real) = fs::canonicalize(class_entry) else {
            return;
        };
        let mut dir = real;
        for level in 0..=parents {
            self.link_chain(&dir);
            for a in attrs {
                let p = dir.join(a);
                if p.is_file() {
                    self.copy(&p);
                }
            }
            for l in ["driver", "subsystem", "device"] {
                let p = dir.join(l);
                if p.is_symlink() {
                    self.copy(&p);
                }
            }
            if level == parents {
                break;
            }
            // The `device` link points at the parent device (the HID device, USB interface, …).
            let next = dir.join("device");
            dir = match fs::canonicalize(&next) {
                Ok(d) if next.is_symlink() => d,
                _ => match dir.parent() {
                    Some(p) if p.starts_with("/sys/devices/") => p.to_path_buf(),
                    _ => break,
                },
            };
        }
    }

    /// Ensures intermediate symlinks on the way to `dir` don't exist (sysfs device paths are real
    /// directories), so the fixture tree mirrors the real layout.
    fn link_chain(&mut self, dir: &Path) {
        let _ = fs::create_dir_all(self.dest(dir));
    }
}

/// Commands a capture runs: the library's evdev reader, in-process, and, opt-in, its CEC reader.
fn commands(st: &mut Staging, cec: bool) -> Vec<CapturedCommand> {
    let mut v = vec![evdev_dump(st)];
    if cec {
        v.push(cec_dump(st));
    }
    v
}

/// Runs the library's CEC reader in-process (query messages only; adapters the system configured)
/// and stores its redacted dump.
fn cec_dump(st: &mut Staging) -> CapturedCommand {
    use inputcaps_backends::{cec, root::SystemRoot};
    let mut rec = CapturedCommand {
        name: cec::CAPTURE_NAME.into(),
        argv: vec!["(in-process)".into(), "inputcaps cec reader".into()],
        exit_code: Some(0),
        output_file: None,
        skipped: None,
    };
    match cec::read_live(&SystemRoot::Live) {
        Ok(d) => st.store(&mut rec, serde_json::to_value(d).unwrap_or_default()),
        Err((_, why)) => {
            rec.exit_code = None;
            rec.skipped = Some(why);
        }
    }
    rec
}

/// Records a socket as an empty file at its path (a fixture only needs to know it exists).
/// The path is checked as given (as in 1.1: a LIRC socket can sit under `/dev`, or be named
/// relative to the working directory, which `SystemRoot` refuses). Captures run on Linux only.
fn socket(st: &mut Staging, live: &str) {
    #[cfg(unix)]
    let is_socket = {
        use std::os::unix::fs::FileTypeExt;
        fs::metadata(live).is_ok_and(|m| m.file_type().is_socket())
    };
    #[cfg(not(unix))]
    let is_socket = false;
    if is_socket {
        let dest = st.dir.join("root").join(live.trim_start_matches('/'));
        if let Some(parent) = dest.parent()
            && fs::create_dir_all(parent).is_ok()
            && fs::write(&dest, b"").is_ok()
        {
            st.files += 1;
        }
    }
}

/// Runs the library's evdev reader in-process (the same passive rules as a probe) and stores its
/// redacted dump.
fn evdev_dump(st: &mut Staging) -> CapturedCommand {
    use inputcaps_backends::evdev;
    let mut rec = CapturedCommand {
        name: evdev::CAPTURE_NAME.into(),
        argv: vec!["(in-process)".into(), "inputcaps evdev reader".into()],
        exit_code: Some(0),
        output_file: None,
        skipped: None,
    };
    match serde_json::to_value(evdev::dump_all()) {
        Ok(v) => st.store(&mut rec, v),
        Err(e) => {
            rec.exit_code = None;
            rec.skipped = Some(format!("dump failed: {e}"));
        }
    }
    rec
}

/// The class entries of `class`, sorted.
fn class_entries(class: &str) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(class)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Runs a capture and returns the tarball path.
pub fn capture(opts: &Options) -> io::Result<PathBuf> {
    if !cfg!(any(target_os = "linux", windows)) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "capture works on Linux and Windows only so far",
        ));
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let stamp = crate::timefmt::stamp(now_ms / 1000);
    let base = format!("inputcaps-capture-{}-{stamp}", sanitize(&opts.label));
    fs::create_dir_all(&opts.out_dir)?;
    let dir = opts.out_dir.join(format!(".{base}.staging"));
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(dir.join("root"))?;
    fs::create_dir_all(dir.join("commands"))?;

    if cfg!(windows) {
        let mut st = Staging {
            dir,
            redactor: crate::windows::redactor(|k| std::env::var(k).ok()),
            files: 0,
            seen: BTreeSet::new(),
            notes: vec![],
        };
        let commands = vec![windows_facts(&st)];
        if opts.cec {
            st.notes
                .push("--cec was asked for: Windows has no CEC interface".into());
        }
        return finish(opts, &st, &base, now_ms, commands, crate::windows::RULES);
    }

    let host = fs::read_to_string("/proc/sys/kernel/hostname").ok();
    let user = std::env::var("USER")
        .ok()
        .or_else(|| std::env::var("LOGNAME").ok());
    let mut st = Staging {
        dir: dir.clone(),
        redactor: Redactor::new(host.as_deref(), user.as_deref()),
        files: 0,
        seen: BTreeSet::new(),
        notes: vec![],
    };
    st.learn_serials();

    for f in [
        "/proc/sys/kernel/osrelease",
        "/etc/os-release",
        "/usr/lib/os-release",
        "/.flatpak-info",
        "/proc/bus/input/devices",
        "/proc/bus/input/handlers",
        // The system's default keyboard layout and system copies of the SDL mapping database.
        "/etc/X11/xorg.conf.d/00-keyboard.conf",
        "/etc/default/keyboard",
        "/usr/share/inputcaps/gamecontrollerdb.txt",
        "/etc/inputcaps/gamecontrollerdb.txt",
        // LIRC's options and remotes (read-only; its socket is recorded below, never opened).
        "/etc/lirc/lirc_options.conf",
        "/etc/lirc/lircd.conf",
    ] {
        st.copy(Path::new(f));
    }
    for p in class_entries("/etc/lirc/lircd.conf.d") {
        if p.extension().is_some_and(|x| x == "conf") {
            st.copy(&p);
        }
    }
    // lircd's socket and pidfile (where its options say, /run/lirc otherwise; /var/run is a link to
    // /run), and the comm of the process the pidfile names, so a fixture knows whether it ran.
    let lopts = fs::read_to_string("/etc/lirc/lirc_options.conf")
        .map(|t| inputcaps_parse::lirc::options(&t))
        .unwrap_or_default();
    let run = |p: Option<String>, d: &str| {
        p.map_or(d.to_string(), |p| p.replacen("/var/run/", "/run/", 1))
    };
    socket(&mut st, &run(lopts.output, "/run/lirc/lircd"));
    let pidfile = run(lopts.pidfile, "/run/lirc/lircd.pid");
    st.copy(Path::new(&pidfile));
    if let Some(pid) = fs::read_to_string(&pidfile)
        .ok()
        .and_then(|p| p.trim().parse::<u32>().ok())
    {
        st.copy(Path::new(&format!("/proc/{pid}/comm")));
    }
    // CEC adapters as the kernel lists them (their nodes are opened only by the opt-in reader).
    for p in class_entries("/sys/bus/cec/devices") {
        st.copy_device(&p, 0, &["uevent"]);
    }
    // Input devices and their nodes, up to the USB device or Bluetooth connection above them.
    for p in class_entries("/sys/class/input") {
        st.copy_device(&p, 4, DEVICE_ATTRS);
    }
    for p in class_entries("/sys/class/hidraw") {
        st.copy_device(&p, 3, DEVICE_ATTRS);
    }
    // Controller batteries (scope "Device"); the machine's own batteries and chargers are skipped.
    for p in class_entries("/sys/class/power_supply") {
        let scope = fs::read_to_string(p.join("scope")).unwrap_or_default();
        if scope.trim() == "Device" {
            st.copy_device(&p, 0, SUPPLY_ATTRS);
        }
    }
    // LEDs of input devices (player indicators, light bars, keyboard locks).
    for p in class_entries("/sys/class/leds") {
        st.copy_device(
            &p,
            0,
            &["brightness", "max_brightness", "multi_index", "uevent"],
        );
    }
    // rc-core receivers (IR) and their LIRC nodes.
    for p in class_entries("/sys/class/rc") {
        st.copy_device(&p, 1, &["protocols", "uevent", "name"]);
    }
    for p in class_entries("/sys/class/lirc") {
        st.copy_device(&p, 0, &["uevent"]);
    }
    // The udev database entries of input, HID and hidraw devices (ID_INPUT_*, tags, uaccess).
    let mut db: Vec<_> = fs::read_dir("/run/udev/data")
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    db.sort();
    let hidraw_major = fs::read_to_string("/proc/devices").ok().and_then(|t| {
        t.lines()
            .find(|l| l.trim_end().ends_with(" hidraw"))
            .and_then(|l| l.split_whitespace().next().map(String::from))
    });
    for p in db {
        let n = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let hidraw = hidraw_major
            .as_deref()
            .is_some_and(|m| n.starts_with(&format!("c{m}:")));
        if n.starts_with("c13:") || n.starts_with("+input:") || n.starts_with("+hid:") || hidraw {
            st.copy(&p);
        }
    }
    // Whether the input modules are loaded, and their parameters.
    for m in INPUT_MODULES {
        let dir = Path::new("/sys/module").join(m);
        st.copy(&dir.join("initstate"));
        st.copy_tree(&dir.join("parameters"), 1);
    }

    let cmds = commands(&mut st, opts.cec);
    finish(opts, &st, &base, now_ms, cmds, &[])
}

/// What a Windows capture holds: this library's facts, masked and searched. A document that can't
/// be made safe is left out, with the reason.
fn windows_facts(st: &Staging) -> CapturedCommand {
    use inputcaps_backends::windows::{CAPTURED, Source, read_live};
    let file = format!("{CAPTURED}.json");
    let written = read_live(&Source::ALL)
        .and_then(|f| crate::windows::document(f, &st.redactor))
        .and_then(|text| {
            fs::write(st.dir.join("commands").join(&file), text + "\n")
                .map_err(|e| format!("could not write {file}: {e}"))
        });
    if let Err(e) = &written {
        eprintln!("inputcaps: {CAPTURED}: {e}");
    }
    CapturedCommand {
        name: CAPTURED.into(),
        argv: vec!["(in-process)".into(), "inputcaps windows-facts".into()],
        exit_code: Some(i32::from(written.is_err())),
        output_file: written.is_ok().then_some(file),
        skipped: written.err(),
    }
}

/// Writes the manifest (`rules`: the redaction rules besides the common ones) and the tarball.
fn finish(
    opts: &Options,
    st: &Staging,
    base: &str,
    now_ms: u64,
    commands: Vec<CapturedCommand>,
    rules: &[&str],
) -> io::Result<PathBuf> {
    let dir = &st.dir;
    let manifest = Manifest {
        format: CAPTURE_FORMAT,
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        captured_at_ms: now_ms,
        sandbox: CapturedSandbox {
            snap: std::env::var_os("SNAP_NAME").is_some(),
            flatpak: Path::new("/.flatpak-info").exists(),
        },
        file_count: st.files,
        commands,
        redaction: RULES.iter().chain(rules).map(|s| s.to_string()).collect(),
        // They name paths, and a path can hold an address or a serial.
        notes: st.notes.iter().map(|n| st.redactor.text(n)).collect(),
    };
    let mut m = serde_json::to_string_pretty(&manifest).map_err(io::Error::other)?;
    m.push('\n');
    fs::write(dir.join("manifest.json"), m)?;

    let tarball = opts.out_dir.join(format!("{base}.tar.gz"));
    crate::archive::write(dir, base, &tarball)?;
    fs::remove_dir_all(dir)?;
    Ok(tarball)
}

fn sanitize(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    if s.is_empty() { "system".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device whose serial is digits that also stand as ordinary numbers: nothing is left out for it, and no
    /// number is overwritten.
    #[test]
    fn a_serial_that_equals_a_number_costs_no_data() {
        let dir = std::env::temp_dir().join(format!("inputcaps-numbers-{}", std::process::id()));
        let live = dir.join("live");
        fs::create_dir_all(live.join("capabilities")).unwrap();
        fs::create_dir_all(dir.join("commands")).unwrap();
        let mut st = Staging {
            dir: dir.clone(),
            redactor: Redactor::default(),
            files: 0,
            seen: BTreeSet::new(),
            notes: vec![],
        };
        st.redactor.learn("120013");
        let mut copied = |name: &str, text: &str| {
            fs::write(live.join(name), text).unwrap();
            st.copy(&live.join(name));
            fs::read_to_string(st.dest(&live.join(name))).unwrap()
        };
        assert_eq!(copied("capabilities/ev", "120013\n"), "120013\n");
        assert_eq!(copied("name", "Pad 120013\n"), "Pad redacted-serial-1\n");
        assert!(st.notes.is_empty(), "{:?}", st.notes);

        let mut rec = CapturedCommand {
            name: "evdev".into(),
            argv: vec![],
            exit_code: Some(0),
            output_file: None,
            skipped: None,
        };
        st.store(
            &mut rec,
            serde_json::json!({"abs": {"value": 120013}, "name": "Pad 120013"}),
        );
        assert_eq!(rec.skipped, None);
        let stored = fs::read_to_string(dir.join("commands/evdev.json")).unwrap();
        assert!(stored.contains("120013"), "{stored}");
        assert!(stored.contains("Pad redacted-serial-1"), "{stored}");
        fs::remove_dir_all(&dir).unwrap();
    }
}

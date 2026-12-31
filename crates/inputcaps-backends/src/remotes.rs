// SPDX-License-Identifier: LGPL-2.1-or-later
//! Remotes (phase 4): rc-core receivers and the LIRC daemon, read from sysfs and files through
//! [`SystemRoot`]. Nothing is written: protocols are reported, never switched; LIRC's socket is only
//! checked for, never connected to. CEC is in [`crate::cec`] (opt-in).

use inputcaps_model::{
    IrReceiver, LayerKind, LircInfo, LircRemote, Provenance, Source, UnknownReason, Value,
};
use inputcaps_parse::{lirc, rc, uevent};

use crate::enumerate::Group;
use crate::root::SystemRoot;

fn file(layer: LayerKind, path: impl Into<String>, at: u64) -> Provenance {
    Provenance {
        layer,
        source: Source::file(path),
        read_at_ms: at,
    }
}

/// The rc device directory above a group's input devices (`…/rc/rc0`).
fn rc_dir(g: &Group) -> Option<String> {
    g.inputs.iter().find_map(|i| {
        let at = i.sys.find("/rc/rc")?;
        let rest = i.sys.get(at + 4..)?;
        let end = rest.find('/').unwrap_or(rest.len());
        Some(format!("{}{}", i.sys.get(..at + 4)?, rest.get(..end)?))
    })
}

/// The group's rc-core receiver; `None` when it isn't one.
pub(crate) fn ir(root: &SystemRoot, g: &Group, at: u64) -> Option<Value<IrReceiver>> {
    let dir = rc_dir(g)?;
    let name = dir.rsplit('/').next().unwrap_or(&dir).to_string();
    let Ok(text) = root.read_string(&format!("{dir}/protocols")) else {
        return Some(Value::unknown(
            UnknownReason::ReadError,
            Some(format!("{dir}/protocols")),
        ));
    };
    let p = rc::protocols(&text);
    let ue = uevent::parse(
        &root
            .read_string(&format!("{dir}/uevent"))
            .unwrap_or_default(),
    );
    let lirc_node = root.read_dir(&dir).ok().and_then(|es| {
        es.into_iter()
            .map(|e| e.name)
            .find(|n| {
                n.strip_prefix("lirc")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            })
            .map(|n| format!("/dev/{n}"))
    });
    Some(Value::measured(
        IrReceiver {
            rc: name,
            driver: ue.get("DRV_NAME").cloned(),
            keymap: ue.get("NAME").cloned(),
            protocols_available: p.available,
            protocols_enabled: p.enabled,
            lirc_node,
        },
        file(LayerKind::KernelDriver, format!("{dir}/protocols"), at),
    ))
}

const LIRC_OPTIONS: &str = "/etc/lirc/lirc_options.conf";
const LIRCD_CONF: &str = "/etc/lirc/lircd.conf";
/// Where lircd puts its socket when the options don't say.
const LIRC_SOCKETS: [&str; 2] = ["/run/lirc/lircd", "/var/run/lirc/lircd"];

/// Resolves an `include` against the directory of the file it is in; `*.conf` globs in the last
/// component are expanded (sorted), as lircd does.
fn included(root: &SystemRoot, base: &str, inc: &str) -> Vec<String> {
    let path = if inc.starts_with('/') {
        inc.to_string()
    } else {
        format!("{}/{inc}", base.rsplit_once('/').map_or("", |(d, _)| d))
    };
    let Some((dir, last)) = path.rsplit_once('/') else {
        return vec![];
    };
    if let Some((pre, suf)) = last.split_once('*') {
        let mut v: Vec<String> = root
            .read_dir(dir)
            .map(|es| {
                es.into_iter()
                    .map(|e| e.name)
                    .filter(|n| {
                        n.starts_with(pre) && n.ends_with(suf) && n.len() >= pre.len() + suf.len()
                    })
                    .map(|n| format!("{dir}/{n}"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    } else {
        vec![path]
    }
}

/// The LIRC daemon: whether it runs, its options and the remotes it knows.
pub(crate) fn lirc(root: &SystemRoot, at: u64) -> Value<LircInfo> {
    let options = root
        .read_string(LIRC_OPTIONS)
        .ok()
        .map(|t| lirc::options(&t));
    let main = root.read_string(LIRCD_CONF).ok();
    if options.is_none() && main.is_none() {
        return Value::unknown(
            UnknownReason::NotExposed,
            Some(
                if matches!(root, SystemRoot::Live) && !cfg!(target_os = "linux") {
                    "LIRC is read on Linux only"
                } else {
                    "LIRC isn't installed (no /etc/lirc)"
                }
                .into(),
            ),
        );
    }
    let options = options.unwrap_or_default();
    let socket = options
        .output
        .clone()
        .map(|o| o.replacen("/var/run/", "/run/", 1))
        .into_iter()
        .chain(LIRC_SOCKETS.iter().map(|s| s.to_string()))
        .find(|s| root.is_socket(s));
    // Running: the pidfile names a live process called lircd (a stale socket or pidfile isn't).
    let pidfile = options
        .pidfile
        .clone()
        .map(|p| p.replacen("/var/run/", "/run/", 1))
        .unwrap_or_else(|| "/run/lirc/lircd.pid".into());
    let running = root
        .read_string(&pidfile)
        .ok()
        .and_then(|p| p.trim().parse::<u32>().ok())
        .and_then(|pid| root.read_string(&format!("/proc/{pid}/comm")).ok())
        .is_some_and(|c| c.trim() == "lircd");
    let mut remotes = vec![];
    // lircd.conf and what it includes, one level of includes deep (the usual layout).
    let mut files = vec![(LIRCD_CONF.to_string(), main)];
    if let Some((_, Some(t))) = files.first() {
        for inc in lirc::includes(t) {
            for f in included(root, LIRCD_CONF, &inc).into_iter().take(256) {
                let text = root.read_string(&f).ok();
                files.push((f, text));
            }
        }
    }
    for (f, text) in files {
        for r in text.as_deref().map(lirc::remotes).unwrap_or_default() {
            remotes.push(LircRemote {
                name: r.name,
                codes: r.codes,
                file: f.clone(),
            });
        }
    }
    Value::measured(
        LircInfo {
            running,
            socket,
            driver: options.driver,
            device: options.device,
            remotes,
        },
        file(LayerKind::KernelDriver, LIRC_OPTIONS, at),
    )
}

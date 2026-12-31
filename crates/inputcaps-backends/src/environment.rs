// SPDX-License-Identifier: LGPL-2.1-or-later
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-backends/src/environment.rs;
// the login session instead of sound servers.
//! The environment layer: os-release, kernel, sandbox and the login session.
//!
//! The session comes from the process environment (`XDG_SEAT`, `XDG_SESSION_TYPE`,
//! `XDG_SESSION_ID`, Gamescope's variables) and logind's state file for the session; a fixture
//! has no process environment, so there it is left out.

use inputcaps_model::{
    DistroFamily, EnvironmentInfo, LayerKind, OsInfo, Provenance, Sandbox, SessionInfo, Source,
    UnknownReason, Value,
};
use inputcaps_parse::os_release;

use crate::root::SystemRoot;
use crate::windows::SystemFacts;

fn prov(layer: LayerKind, source: Source, at: u64) -> Provenance {
    Provenance {
        layer,
        source,
        read_at_ms: at,
    }
}

/// Reads the environment layer.
pub(crate) fn environment(root: &SystemRoot, now: u64) -> EnvironmentInfo {
    if cfg!(windows) && matches!(root, SystemRoot::Live) {
        return windows(&crate::windows::system(), now);
    }
    if let Some(facts) = crate::windows::captured(root) {
        return windows(&facts.map(|f| f.system).unwrap_or_default(), now);
    }
    // Inside Flatpak, /etc/os-release describes the runtime; the host's is at /run/host (as in
    // DisplayCaps), and the per-distribution hints need the host's.
    let candidates: &[&str] = if root.exists("/.flatpak-info") {
        &[
            "/run/host/os-release",
            "/etc/os-release",
            "/usr/lib/os-release",
        ]
    } else {
        &["/etc/os-release", "/usr/lib/os-release"]
    };
    let os = candidates
        .iter()
        .find_map(|p| root.read_string(p).ok().map(|t| (p, t)))
        .map(|(p, text)| {
            let kv = os_release::parse(&text);
            let id = os_release::get(&kv, "ID").unwrap_or("linux").to_string();
            let like = os_release::get(&kv, "ID_LIKE").unwrap_or("");
            let family = family_of(&id, like);
            Value::measured(
                OsInfo {
                    id,
                    version_id: os_release::get(&kv, "VERSION_ID").map(String::from),
                    family,
                },
                prov(LayerKind::Environment, Source::file(*p), now),
            )
        })
        .unwrap_or_else(|| Value::unknown(UnknownReason::NotExposed, Some("no os-release".into())));

    let kernel = match root.read_string("/proc/sys/kernel/osrelease") {
        Ok(k) => Value::measured(
            k.trim().to_string(),
            prov(
                LayerKind::Environment,
                Source::file("/proc/sys/kernel/osrelease"),
                now,
            ),
        ),
        Err(e) => Value::unknown(UnknownReason::ReadError, Some(e.to_string())),
    };

    let sandbox = sandbox(root, now);
    EnvironmentInfo {
        os,
        kernel,
        sandbox,
        session: session(root, now),
    }
}

/// The environment on Windows, from what the system says about itself. There is no login session
/// entry: seats, session types and Gamescope are Linux's.
fn windows(sys: &SystemFacts, now: u64) -> EnvironmentInfo {
    let api = |call: &str| prov(LayerKind::Environment, Source::api("Win32", call), now);
    let not_read = |call: &str| Some(format!("{call} gave no answer"));
    let (os, kernel) = match &sys.version {
        Some(v) => (
            Value::measured(
                OsInfo {
                    id: "windows".into(),
                    version_id: Some(v.build.to_string()),
                    family: DistroFamily::Windows,
                },
                api("RtlGetVersion"),
            ),
            Value::measured(
                format!("{}.{}.{}", v.major, v.minor, v.build),
                api("RtlGetVersion"),
            ),
        ),
        None => (
            Value::unknown(UnknownReason::ReadError, not_read("RtlGetVersion")),
            Value::unknown(UnknownReason::ReadError, not_read("RtlGetVersion")),
        ),
    };
    let token = "GetTokenInformation(TokenIsAppContainer)";
    let sandbox = match sys.app_container {
        Some(true) => Value::measured(Sandbox::AppContainer, api(token)),
        Some(false) => Value::measured(Sandbox::None, api(token)),
        None => Value::unknown(UnknownReason::ReadError, not_read(token)),
    };
    EnvironmentInfo {
        os,
        kernel,
        sandbox,
        session: None,
    }
}

fn family_of(id: &str, like: &str) -> DistroFamily {
    let all: Vec<&str> = std::iter::once(id).chain(like.split_whitespace()).collect();
    let has = |x: &str| all.contains(&x);
    if has("debian") || has("ubuntu") {
        DistroFamily::Debian
    } else if has("fedora") || has("rhel") || has("centos") {
        DistroFamily::Fedora
    } else if has("arch") {
        DistroFamily::Arch
    } else if all.iter().any(|x| x.contains("suse")) {
        DistroFamily::Suse
    } else {
        DistroFamily::Other
    }
}

fn sandbox(root: &SystemRoot, now: u64) -> Value<Sandbox> {
    let p = prov(LayerKind::Environment, Source::file("/.flatpak-info"), now);
    match root.read_string("/.flatpak-info") {
        Ok(info) => {
            let (granted, missing) = crate::sandbox::flatpak(&info);
            return Value::measured(Sandbox::Flatpak { granted, missing }, p);
        }
        // Present but unreadable: inside a Flatpak all the same, so never "not sandboxed".
        Err(e) if root.exists("/.flatpak-info") => {
            return Value::unknown(
                UnknownReason::ReadError,
                Some(format!(
                    "/.flatpak-info exists but can't be read: {}",
                    e.kind()
                )),
            );
        }
        Err(_) => {}
    }
    let snap = match root {
        SystemRoot::Live => std::env::var_os("SNAP_NAME").is_some(),
        SystemRoot::Fixture(f) => f.manifest().sandbox.snap,
    };
    if snap {
        // Plugs are filled in by sandbox::finish once the evdev layer has run.
        return Value::inferred(
            Sandbox::Snap {
                connected: vec![],
                missing: vec![],
            },
            prov(
                LayerKind::Environment,
                Source::derived("SNAP_NAME and the sockets, devices and files the snap can reach"),
                now,
            ),
        );
    }
    Value::measured(Sandbox::None, p)
}

/// The login session, from the process environment and logind's state file (live system only).
fn session(root: &SystemRoot, now: u64) -> Option<Value<SessionInfo>> {
    if !matches!(root, SystemRoot::Live) {
        return None;
    }
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let id = var("XDG_SESSION_ID").filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric()));
    let state = id.as_ref().and_then(|id| {
        root.read_string(&format!("/run/systemd/sessions/{id}"))
            .ok()
    });
    let field = |k: &str| {
        state.as_deref().and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix(k)?.strip_prefix('=').map(String::from))
        })
    };
    let info = SessionInfo {
        seat: var("XDG_SEAT").or_else(|| field("SEAT")),
        session_type: var("XDG_SESSION_TYPE").or_else(|| field("TYPE")),
        active: field("ACTIVE").map(|a| a == "1"),
        gamescope: Some(var("GAMESCOPE_WAYLAND_DISPLAY").is_some()),
    };
    let source = match &id {
        Some(id) if state.is_some() => Source::file(format!("/run/systemd/sessions/{id}")),
        _ => Source::derived("XDG_SEAT, XDG_SESSION_TYPE and GAMESCOPE_WAYLAND_DISPLAY"),
    };
    Some(Value::measured(
        info,
        prov(LayerKind::Environment, source, now),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::OsVersion;

    #[test]
    fn windows_names_its_build() {
        let mut sys = SystemFacts {
            version: Some(OsVersion {
                major: 10,
                minor: 0,
                build: 26200,
            }),
            app_container: Some(false),
        };
        let e = windows(&sys, 7);
        let os = e.os.known().unwrap();
        assert_eq!(os.id, "windows");
        assert_eq!(os.version_id.as_deref(), Some("26200"));
        assert_eq!(os.family, DistroFamily::Windows);
        assert_eq!(e.kernel.known().unwrap(), "10.0.26200");
        assert_eq!(e.sandbox.known(), Some(&Sandbox::None));
        sys.app_container = Some(true);
        assert_eq!(
            windows(&sys, 7).sandbox.known(),
            Some(&Sandbox::AppContainer)
        );
        let e = windows(&SystemFacts::default(), 7);
        assert!(e.os.known().is_none() && e.sandbox.known().is_none());
    }

    #[test]
    fn unreadable_flatpak_info_is_unknown() {
        let src =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lab-base");
        let dir = std::env::temp_dir().join(format!("inputcaps-fpinfo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A directory where the file should be: it exists, and reading it fails.
        std::fs::create_dir_all(dir.join("root/.flatpak-info")).unwrap();
        std::fs::copy(src.join("manifest.json"), dir.join("manifest.json")).unwrap();
        let root = SystemRoot::fixture(&dir).unwrap();
        let v = sandbox(&root, 0);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            matches!(
                v,
                Value::Unknown {
                    reason: UnknownReason::ReadError,
                    ..
                }
            ),
            "{v:?}"
        );
    }

    #[test]
    fn families() {
        assert_eq!(family_of("ubuntu", "debian"), DistroFamily::Debian);
        assert_eq!(
            family_of("rocky", "rhel centos fedora"),
            DistroFamily::Fedora
        );
        assert_eq!(family_of("opensuse-tumbleweed", "suse"), DistroFamily::Suse);
        assert_eq!(family_of("nixos", ""), DistroFamily::Other);
    }
}

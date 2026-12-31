// SPDX-License-Identifier: LGPL-2.1-or-later
//! Asks GameInput which controllers it sees, but only through a runtime the app has brought (see
//! [`super::brought`]). The device list only: no reading, no rumble, no focus policy.
//!
//! - **Loading.** By full path, with the library's own dependencies looked for in its folder and the
//!   system directory only. A runtime that has been called stays loaded until the process ends, as
//!   with Microsoft's own loader, which never unloads it either. That happens once: later probes use
//!   what is loaded.
//! - **Time.** The listing call has no time limit of its own, so it runs on a thread of its own. Past
//!   the deadline the probe goes on without it, and the thread is left to finish. Until it has, no
//!   other call is started, so a runtime that hangs costs one thread, not one per probe.

#![allow(unsafe_code)]

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCWSTR, s};

use super::gameinput_abi::GameInputInitialize;
use super::gameinput_call::controllers;
use super::live::{described, runtime_files};
use super::{Brought, GameInputAnswer, GameInputRuntime, brought};

/// How long a probe without deadlines waits.
const LONGEST: Duration = Duration::from_secs(5);

/// The runtime's export, once a runtime has been taken. That runtime stays loaded.
static ENTRY: OnceLock<GameInputInitialize> = OnceLock::new();
/// A call is running, perhaps one that a probe has given up on.
static RUNNING: AtomicBool = AtomicBool::new(false);
/// The copies this process had loaded before InputCaps first asked any controller API.
static LOADED_FIRST: OnceLock<Vec<GameInputRuntime>> = OnceLock::new();

/// Notes which copies are loaded before InputCaps asks another API, which might load one by itself.
pub(super) fn note_loaded() -> &'static [GameInputRuntime] {
    LOADED_FIRST.get_or_init(|| {
        runtime_files()
            .unwrap_or_default()
            .into_iter()
            .map(|(r, _)| r)
            .filter(|r| r.loaded)
            .collect()
    })
}

/// A question on its way.
pub(super) enum Asked {
    /// Answered without asking the runtime.
    Settled(GameInputAnswer),
    /// The runtime is being asked.
    Running {
        answer: mpsc::Receiver<GameInputAnswer>,
        since: Instant,
        wait: Duration,
    },
}

/// Starts asking for the controllers, for at most `wait`.
pub(super) fn ask(enabled: bool, wait: Option<Duration>) -> Asked {
    let first = note_loaded();
    if !enabled {
        return Asked::Settled(GameInputAnswer::Off);
    }
    let files = match runtime_files() {
        Ok(f) => f,
        Err(detail) => return Asked::Settled(GameInputAnswer::Failed { detail }),
    };
    let copies: Vec<GameInputRuntime> = files.iter().map(|(r, _)| r.clone()).collect();
    let (path, loaded) = match brought(&copies, first) {
        Brought::Loaded(i) => (files[i].1.clone(), true),
        Brought::Beside(i) => (files[i].1.clone(), false),
        Brought::No { detail } => {
            return Asked::Settled(GameInputAnswer::NotBrought { detail });
        }
    };
    if let Err(detail) = keep_own_code() {
        return Asked::Settled(GameInputAnswer::Failed { detail });
    }
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Asked::Settled(GameInputAnswer::TimedOut {
            detail: "an earlier call to GameInput hasn't returned yet".into(),
        });
    }
    let (tx, answer) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("inputcaps-gameinput".into())
        .spawn(move || {
            let a = match entry(&path, loaded) {
                // SAFETY: the export of that name of a library named as GameInput's runtime.
                Ok(init) => unsafe { controllers(init) },
                Err(a) => a,
            };
            RUNNING.store(false, Ordering::Release);
            let _ = tx.send(a);
        });
    if let Err(e) = spawned {
        RUNNING.store(false, Ordering::Release);
        return Asked::Settled(GameInputAnswer::Failed {
            detail: format!("couldn't start the reader: {e}"),
        });
    }
    Asked::Running {
        answer,
        since: Instant::now(),
        wait: wait.unwrap_or(LONGEST).min(LONGEST),
    }
}

impl Asked {
    /// The answer, waited for until the deadline.
    pub(super) fn answer(self) -> GameInputAnswer {
        match self {
            Self::Settled(a) => a,
            Self::Running {
                answer,
                since,
                wait,
            } => match answer.recv_timeout(wait.saturating_sub(since.elapsed())) {
                Ok(a) => a,
                Err(mpsc::RecvTimeoutError::Timeout) => GameInputAnswer::TimedOut {
                    detail: format!(
                        "GameInput didn't answer within {} ms; its library stays loaded",
                        wait.as_millis()
                    ),
                },
                Err(mpsc::RecvTimeoutError::Disconnected) => GameInputAnswer::Failed {
                    detail: "the reader ended without an answer".into(),
                },
            },
        }
    }
}

/// Keeps the library this code is in (`inputcaps.dll`, or the app itself) loaded until the process
/// ends. The reader's thread may outlast the probe and the app's use of InputCaps, and it must not
/// return into code that is gone.
fn keep_own_code() -> Result<(), String> {
    let here = PCWSTR(keep_own_code as *const u16);
    let mut m = HMODULE::default();
    // SAFETY: with this flag the "name" is an address in the library asked for; it isn't read.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            here,
            &mut m,
        )
    }
    .map_err(|e| format!("GetModuleHandleEx: {}", described(&e)))
}

/// The runtime's export. The library is kept from then on; one without the export is let go.
fn entry(path: &Path, loaded: bool) -> Result<GameInputInitialize, GameInputAnswer> {
    if let Some(e) = ENTRY.get() {
        return Ok(*e);
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let name = PCWSTR(wide.as_ptr());
    let failed = |call: &str, e: &windows::core::Error| GameInputAnswer::Failed {
        detail: format!("{call}: {}", described(e)),
    };
    let module = if loaded {
        let mut m = HMODULE::default();
        // SAFETY: a NUL-terminated path and a handle to fill. Pinned: the app may let go of its
        // own use while the export is kept here.
        unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, name, &mut m) }
            .map_err(|e| failed("GetModuleHandleEx", &e))?;
        m
    } else {
        // SAFETY: a NUL-terminated full path; dependencies come from its folder or the system
        // directory only. The library's own start-up code runs, as for any app that uses it.
        unsafe {
            LoadLibraryExW(
                name,
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|e| failed("LoadLibraryEx", &e))?
    };
    // SAFETY: a loaded module and a terminated name.
    let Some(f) = (unsafe { GetProcAddress(module, s!("GameInputInitialize")) }) else {
        if !loaded {
            // SAFETY: loaded above, and nothing in it was called or kept.
            let _ = unsafe { FreeLibrary(module) };
        }
        return Err(GameInputAnswer::TooOld {
            detail: "the runtime has no GameInputInitialize".into(),
        });
    };
    // SAFETY: the export has this signature in every version that has it (Microsoft's header).
    let f = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, GameInputInitialize>(f)
    };
    Ok(*ENTRY.get_or_init(|| f))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn beside() -> PathBuf {
        std::env::current_exe()
            .unwrap()
            .with_file_name("GameInputRedist.dll")
    }

    /// One test, in order: the steps share the folder of the test's executable.
    #[test]
    fn only_a_runtime_the_app_brought_is_loaded() {
        let _ = std::fs::remove_file(beside());
        let wait = Some(Duration::from_secs(4));
        let loaded = || {
            runtime_files()
                .unwrap()
                .iter()
                .any(|(r, _)| r.loaded && r.place == super::super::RuntimePlace::App)
        };
        // Not installed beside the app: whatever Windows has in its own folder isn't touched.
        let a = ask(true, wait).answer();
        assert!(matches!(a, GameInputAnswer::NotBrought { .. }), "{a:?}");

        // Beside the app, but turned off: present, not loaded.
        let system = super::super::live::system_directory().unwrap();
        std::fs::copy(system.join("version.dll"), beside()).unwrap();
        assert_eq!(ask(false, wait).answer(), GameInputAnswer::Off);
        assert!(!loaded());

        // A stand-in without the export is loaded, found too old and let go.
        let a = ask(true, wait).answer();
        assert!(matches!(a, GameInputAnswer::TooOld { .. }), "{a:?}");
        assert!(!loaded(), "let go again");

        // Not a library at all.
        std::fs::write(beside(), b"not a library").unwrap();
        let a = ask(true, wait).answer();
        assert!(
            matches!(&a, GameInputAnswer::Failed { detail } if detail.starts_with("LoadLibraryEx")),
            "{a:?}"
        );
        std::fs::remove_file(beside()).unwrap();

        // A call that hasn't returned: the next one says so and starts nothing.
        std::fs::copy(system.join("version.dll"), beside()).unwrap();
        RUNNING.store(true, Ordering::Release);
        let a = ask(true, wait).answer();
        RUNNING.store(false, Ordering::Release);
        assert!(matches!(a, GameInputAnswer::TimedOut { .. }), "{a:?}");

        // Windows' own copy, as if the app had brought it. On Windows 11 (build 26200, version
        // 0.2309.26100.5074) it refuses to start outside the system directory: 0x8007045a.
        let inbox = system.join("GameInput.dll");
        let mut real = "none installed".to_string();
        if inbox.exists() {
            std::fs::remove_file(beside()).unwrap();
            let here = beside().with_file_name("GameInput.dll");
            std::fs::copy(&inbox, &here).unwrap();
            let a = ask(true, wait).answer();
            real = format!("{a:?}");
            let told = match &a {
                GameInputAnswer::TooOld { .. } | GameInputAnswer::Read { .. } => true,
                GameInputAnswer::Failed { detail } => detail.starts_with("LoadLibraryEx"),
                _ => false,
            };
            assert!(told, "{a:?}");
            // It stays loaded when its export was used, and then its file can't be removed.
            let _ = std::fs::remove_file(&here);
            std::fs::copy(system.join("version.dll"), beside()).unwrap();
        }
        eprintln!("Windows' own GameInput.dll beside the app: {real}");

        // Once an export has been taken, later probes use it: the file beside the app, which has no
        // such export, isn't loaded again.
        if ENTRY.set(super::super::gameinput_call::tests::init).is_ok() {
            for _ in 0..2 {
                let a = ask(true, wait).answer();
                assert!(
                    matches!(&a, GameInputAnswer::Read { controllers } if controllers.len() == 2),
                    "{a:?}"
                );
                assert!(!loaded(), "nothing new is loaded");
            }
        }
        std::fs::remove_file(beside()).unwrap();
    }
}

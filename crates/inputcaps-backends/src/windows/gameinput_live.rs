// SPDX-License-Identifier: LGPL-2.1-or-later
//! Asks GameInput which controllers it sees, but only through a runtime the app has brought (see
//! [`super::brought`]). The device list only: no reading, no rumble, no focus policy.
//!
//! - **Loading.** By full path, with the library's own dependencies looked for in its folder and the
//!   system directory only. A runtime that has been called stays loaded until the process ends, as
//!   with Microsoft's own loader, which never unloads it either.
//! - **Time.** The listing call has no time limit of its own, so it runs on a thread of its own. Past
//!   the deadline the probe goes on without it, and the thread is left to finish. Until it has, no
//!   other call is started, so a runtime that hangs costs one thread, not one per probe.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW, GetProcAddress,
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCWSTR, s};

use super::gameinput_abi::{
    BLOCKING_ENUMERATION, CONTROLLER_KINDS, E_NOINTERFACE, GameInput, GameInputDevice,
    GameInputInitialize, IID_IGAMEINPUT_V3, STATUS_CONNECTED,
};
use super::live::{described, runtime_files};
use super::{Brought, GameInputAnswer, GameInputController, GameInputRuntime, brought};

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
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Asked::Settled(GameInputAnswer::TimedOut {
            detail: "an earlier call to GameInput hasn't returned yet".into(),
        });
    }
    let (tx, answer) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("inputcaps-gameinput".into())
        .spawn(move || {
            let a = controllers(&path, loaded);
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

/// What the callback collects: the device's own id, to count each once, and what is reported.
type Found = Mutex<Vec<([u8; 32], GameInputController)>>;

/// Called by the runtime once per connected controller. It must not panic.
unsafe extern "system" fn on_device(
    _token: u64,
    context: *mut c_void,
    device: *mut GameInputDevice,
    _timestamp: u64,
    current_status: u32,
    _previous_status: u32,
) {
    if context.is_null() || device.is_null() || current_status & STATUS_CONNECTED == 0 {
        return;
    }
    let mut info = std::ptr::null();
    // SAFETY: the runtime hands over a live device for the length of this call; the information
    // belongs to the device and is copied before returning. `context` is the `Found` given at
    // registration, which outlives it.
    unsafe {
        let hr = ((*(*device).vtbl).get_device_info)(device, &mut info);
        if hr < 0 || info.is_null() {
            return;
        }
        let info = &*info;
        let found = &*context.cast::<Found>();
        let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
        if found.iter().any(|(seen, _)| *seen == info.device_id) {
            return;
        }
        found.push((
            info.device_id,
            GameInputController {
                vendor_id: info.vendor_id,
                product_id: info.product_id,
                container_id: info.container_id.text(),
            },
        ));
    }
}

/// Lists the connected controllers, then lets go of everything but the library.
fn controllers(path: &Path, loaded: bool) -> GameInputAnswer {
    let init = match entry(path, loaded) {
        Ok(f) => f,
        Err(a) => return a,
    };
    let mut out: *mut c_void = std::ptr::null_mut();
    // SAFETY: an interface id and a pointer to fill.
    let hr = unsafe { init(&IID_IGAMEINPUT_V3, &mut out) };
    if hr == E_NOINTERFACE {
        return GameInputAnswer::TooOld {
            detail: format!("GameInputInitialize: {hr:#010x}, no interface of version 3"),
        };
    }
    if hr < 0 || out.is_null() {
        return GameInputAnswer::Failed {
            detail: format!("GameInputInitialize: {hr:#010x}"),
        };
    }
    let input: *mut GameInput = out.cast();
    let context: *mut Found = Box::into_raw(Box::new(Mutex::new(vec![])));
    let mut token = 0u64;
    // SAFETY: a live interface of version 3. The context stays valid until the callback has been
    // unregistered, which waits for calls still running; if that fails it is never freed.
    let (hr, unregistered) = unsafe {
        let vtbl = &*(*input).vtbl;
        let hr = (vtbl.register_device_callback)(
            input,
            std::ptr::null_mut(),
            CONTROLLER_KINDS,
            STATUS_CONNECTED,
            BLOCKING_ENUMERATION,
            context.cast(),
            on_device,
            &mut token,
        );
        let unregistered = hr < 0 || (vtbl.unregister_callback)(input, token) != 0;
        (vtbl.release)(input);
        (hr, unregistered)
    };
    // SAFETY: still valid, see above; only shared access, through the lock.
    let list: Vec<GameInputController> = unsafe { &*context }
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .drain(..)
        .map(|(_, c)| c)
        .collect();
    if unregistered {
        // SAFETY: from Box::into_raw above, and nothing else can reach it any more.
        drop(unsafe { Box::from_raw(context) });
    }
    if hr < 0 {
        return GameInputAnswer::Failed {
            detail: format!("RegisterDeviceCallback: {hr:#010x}"),
        };
    }
    GameInputAnswer::Read { controllers: list }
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
        std::fs::remove_file(beside()).unwrap();
    }
}

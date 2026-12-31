// SPDX-License-Identifier: LGPL-2.1-or-later
//! Asks GameInput which controllers it sees, through a copy the app has loaded or, if the app says that
//! it brings GameInput, one loaded here (see [`super::brought`]). The device list only: no reading, no
//! rumble, no focus policy.
//!
//! - **Loading.** By full path, with the library's own dependencies looked for in its folder and the
//!   system directory only. A runtime that has been called stays loaded until the process ends, as
//!   with Microsoft's own loader, which never unloads it either. That happens once: later probes use
//!   that copy.
//! - **Time.** The listing call has no time limit of its own, so it runs on a thread of its own. Past
//!   the deadline the probe goes on without it, and the thread is left to finish. One call runs at a
//!   time: a probe that finds one running waits for it, then asks itself, within its own deadline. So a
//!   runtime that hangs costs one thread, not one per probe, and no probe gives an older list.

#![allow(unsafe_code)]

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCWSTR, s};

use super::gameinput_abi::GameInputInitialize;
use super::gameinput_call::controllers;
use super::live::{described, runtime_files, same_path};
use super::{Brought, GameInputAnswer, GameInputRuntime, brought};
use crate::runtime::GameInputUse;

/// How long a probe without deadlines waits.
const LONGEST: Duration = Duration::from_secs(5);

/// The runtime's export, once a runtime has been taken. That runtime stays loaded.
static ENTRY: OnceLock<GameInputInitialize> = OnceLock::new();
/// Whether a call is running, perhaps one that a probe has given up on.
static BUSY: Mutex<bool> = Mutex::new(false);
/// The copies found to lack `GameInputInitialize`, by path and version, so that none is loaded and
/// let go again on every probe.
static TOO_OLD: Mutex<Vec<(PathBuf, Option<String>)>> = Mutex::new(vec![]);
/// Told when a call ends.
static FREE: Condvar = Condvar::new();
/// The copies loaded before InputCaps first asked another controller API, which might load one by
/// itself; `None` until then.
static BEFORE_OTHERS: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// To be called right before another controller API is asked.
pub(super) fn note_loaded() {
    let mut before = locked(&BEFORE_OTHERS);
    if before.is_none() {
        let files = runtime_files().unwrap_or_default();
        *before = Some(
            files
                .into_iter()
                .filter(|(r, _)| r.loaded)
                .map(|(_, p)| p)
                .collect(),
        );
    }
}

/// The right to call the runtime; one at a time.
struct Turn;

impl Turn {
    fn take() -> Option<Self> {
        let mut busy = locked(&BUSY);
        if *busy {
            return None;
        }
        // Made only here: one made and dropped again would end the other call's turn.
        *busy = true;
        Some(Self)
    }

    /// Whether the running call, if any, ends by then.
    fn free_by(until: Instant) -> bool {
        let mut busy = locked(&BUSY);
        while *busy {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            busy = FREE
                .wait_timeout(busy, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *locked(&BUSY) = false;
        FREE.notify_all();
    }
}

/// A question on its way.
pub(super) struct Asked {
    state: State,
    allowed: GameInputUse,
    since: Instant,
    wait: Duration,
}

enum State {
    /// Answered without asking the runtime.
    Settled(GameInputAnswer),
    /// The runtime is being asked.
    Running(mpsc::Receiver<GameInputAnswer>),
    /// An earlier probe's call is still running.
    Busy,
}

/// Starts asking for the controllers, for at most `wait`.
pub(super) fn ask(allowed: GameInputUse, wait: Option<Duration>) -> Asked {
    Asked {
        since: Instant::now(),
        state: start(allowed),
        allowed,
        wait: wait.unwrap_or(LONGEST).min(LONGEST),
    }
}

fn start(allowed: GameInputUse) -> State {
    let failed = |detail| State::Settled(GameInputAnswer::Failed { detail });
    if allowed == GameInputUse::Never {
        return State::Settled(GameInputAnswer::Off);
    }
    // One taken earlier is used again, so nothing is chosen any more.
    let said = allowed == GameInputUse::Brought;
    let source = if ENTRY.get().is_some() {
        None
    } else {
        match choose(said) {
            Ok(s) => Some(s),
            Err(a) => return State::Settled(a),
        }
    };
    if let Err(detail) = keep_own_code() {
        return failed(detail);
    }
    let Some(turn) = Turn::take() else {
        return State::Busy;
    };
    let (tx, answer) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("inputcaps-gameinput".into())
        .spawn(move || {
            let a = match first_usable(source, said) {
                // SAFETY: the export of that name of a library named as GameInput's runtime.
                Ok(init) => unsafe { controllers(init) },
                Err(a) => a,
            };
            // Before the answer, so that whoever gets it can ask again at once.
            drop(turn);
            let _ = tx.send(a);
        });
    match spawned {
        Ok(_) => State::Running(answer),
        Err(e) => failed(format!("couldn't start the reader: {e}")),
    }
}

/// A copy to use: its file, and whether the process already has it loaded.
#[derive(Debug)]
struct Chosen {
    path: PathBuf,
    version: Option<String>,
    loaded: bool,
}

/// Looks at the copies as they are now.
fn choose(said: bool) -> Result<Chosen, GameInputAnswer> {
    // Held meanwhile, so that no other API is asked between the two looks.
    let before = locked(&BEFORE_OTHERS);
    let files = runtime_files().map_err(|detail| GameInputAnswer::Failed { detail })?;
    let by_app: Vec<bool> = files
        .iter()
        .map(|(r, p)| {
            r.loaded
                && before
                    .as_ref()
                    .is_none_or(|b| b.iter().any(|b| same_path(b, p)))
        })
        .collect();
    let too_old: Vec<bool> = {
        let known = locked(&TOO_OLD);
        files
            .iter()
            .map(|(r, p)| {
                known
                    .iter()
                    .any(|(k, v)| *v == r.version && same_path(k, p))
            })
            .collect()
    };
    let copies: Vec<GameInputRuntime> = files.iter().map(|(r, _)| r.clone()).collect();
    let (i, loaded) = match brought(&copies, &by_app, &too_old, said) {
        Brought::Loaded(i) => (i, true),
        Brought::ToLoad(i) => (i, false),
        // Nothing but copies that were tried is something else than nothing at all.
        Brought::No { detail } => {
            return Err(match brought(&copies, &by_app, &[], said) {
                Brought::No { .. } => GameInputAnswer::NotBrought { detail },
                _ => no_export(),
            });
        }
    };
    let (runtime, path) = &files[i];
    Ok(Chosen {
        path: path.clone(),
        version: runtime.version.clone(),
        loaded,
    })
}

/// The export of the first copy that has it: one that is too old is noted, and the next one chosen.
fn first_usable(
    mut source: Option<Chosen>,
    said: bool,
) -> Result<GameInputInitialize, GameInputAnswer> {
    loop {
        match (entry(source.as_ref()), source) {
            (Err(GameInputAnswer::TooOld { .. }), Some(tried)) => {
                // Noted, so it isn't chosen again and this ends: each round uses up a copy.
                locked(&TOO_OLD).push((tried.path, tried.version));
                source = Some(choose(said)?);
            }
            (result, _) => return result,
        }
    }
}

fn no_export() -> GameInputAnswer {
    GameInputAnswer::TooOld {
        detail: "the runtime has no GameInputInitialize".into(),
    }
}

impl Asked {
    /// The answer, waited for until the deadline.
    pub(super) fn answer(self) -> GameInputAnswer {
        let until = self.since + self.wait;
        let late = |what: &str| GameInputAnswer::TimedOut {
            detail: format!("{what} within {} ms", self.wait.as_millis()),
        };
        let mut state = self.state;
        loop {
            match state {
                State::Settled(a) => return a,
                State::Running(answer) => {
                    let left = until.saturating_duration_since(Instant::now());
                    return match answer.recv_timeout(left) {
                        Ok(a) => a,
                        Err(mpsc::RecvTimeoutError::Timeout) => late(
                            "GameInput didn't answer (the first call may have to start its service)",
                        ),
                        Err(mpsc::RecvTimeoutError::Disconnected) => GameInputAnswer::Failed {
                            detail: "the reader ended without an answer".into(),
                        },
                    };
                }
                State::Busy => {
                    if !Turn::free_by(until) {
                        return late("an earlier call to GameInput didn't return");
                    }
                    state = start(self.allowed);
                }
            }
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
fn entry(source: Option<&Chosen>) -> Result<GameInputInitialize, GameInputAnswer> {
    if let Some(e) = ENTRY.get() {
        return Ok(*e);
    }
    let Some(Chosen { path, loaded, .. }) = source else {
        return Err(GameInputAnswer::Failed {
            detail: "no runtime was chosen".into(),
        });
    };
    let module = hold(path, *loaded)?;
    // SAFETY: a loaded module and a terminated name.
    let Some(f) = (unsafe { GetProcAddress(module, s!("GameInputInitialize")) }) else {
        // SAFETY: gives back the use taken above; nothing in it was called or kept.
        let _ = unsafe { FreeLibrary(module) };
        return Err(no_export());
    };
    // SAFETY: the export has this signature in every version that has it (Microsoft's header).
    let f = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, GameInputInitialize>(f)
    };
    Ok(*ENTRY.get_or_init(|| f))
}

/// The library at `path` with a use of its own counted, so that it stays until that is given back,
/// even if the app lets go of its own.
fn hold(path: &Path, loaded: bool) -> Result<HMODULE, GameInputAnswer> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let name = PCWSTR(wide.as_ptr());
    let failed = |call: &str, e: &windows::core::Error| GameInputAnswer::Failed {
        detail: format!("{call}: {}", described(e)),
    };
    if loaded {
        let mut m = HMODULE::default();
        // SAFETY: a NUL-terminated path and a handle to fill; loads nothing.
        unsafe { GetModuleHandleExW(0, name, &mut m) }
            .map_err(|e| failed("GetModuleHandleEx", &e))?;
        return Ok(m);
    }
    // SAFETY: a NUL-terminated full path; dependencies come from its folder or the system directory
    // only. The library's own start-up code runs, as for any app that uses it.
    unsafe {
        LoadLibraryExW(
            name,
            None,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    .map_err(|e| failed("LoadLibraryEx", &e))
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::super::RuntimePlace;
    use super::super::gameinput_abi::{Guid, Hresult};
    use super::super::live::system_directory;
    use super::GameInputUse::{Brought, IfLoaded, Never};
    use super::*;

    const WAIT: Option<Duration> = Some(Duration::from_secs(4));

    static SLOW_MS: AtomicU64 = AtomicU64::new(0);

    /// The made-up runtime of the call tests, answering as late as `SLOW_MS` says.
    unsafe extern "system" fn slow_init(iid: *const Guid, out: *mut *mut c_void) -> Hresult {
        std::thread::sleep(Duration::from_millis(SLOW_MS.load(Ordering::Acquire)));
        // SAFETY: the caller's arguments, passed on.
        unsafe { super::super::gameinput_call::tests::init(iid, out) }
    }

    fn beside(file: &str) -> PathBuf {
        std::env::current_exe().unwrap().with_file_name(file)
    }

    fn loaded_beside() -> bool {
        runtime_files()
            .unwrap()
            .iter()
            .any(|(r, _)| r.loaded && r.place == RuntimePlace::App)
    }

    fn forget_too_old() {
        locked(&TOO_OLD).clear();
    }

    #[test]
    fn a_file_has_one_path() {
        let system = system_directory().unwrap();
        let prefixed = PathBuf::from(format!(r"\\?\{}", system.display()));
        assert!(same_path(&system, &prefixed));
        assert!(!same_path(&system, system.parent().unwrap()));
        // Not every volume has short names.
        let short = Path::new(r"C:\PROGRA~1");
        if short.exists() {
            assert!(same_path(short, Path::new(r"c:\program files")));
        }
    }

    /// One test, in order: the steps share the folder of the test's executable and the process.
    #[test]
    fn only_a_runtime_the_app_brought_is_loaded() {
        let [plain, redist] = super::super::GAMEINPUT_FILES.map(beside);
        for f in [&plain, &redist] {
            let _ = std::fs::remove_file(f);
        }
        // A stand-in: a library of Windows without the export, and with a higher version than any
        // GameInput.
        let stand_in = system_directory().unwrap().join("version.dll");
        std::fs::copy(&stand_in, &redist).unwrap();

        // It lies beside the app, but the app hasn't said that it brings it.
        let a = ask(IfLoaded, WAIT).answer();
        assert!(matches!(a, GameInputAnswer::NotBrought { .. }), "{a:?}");
        assert_eq!(ask(Never, WAIT).answer(), GameInputAnswer::Off);
        assert!(!loaded_beside());

        // The app says so: it is loaded, found too old and let go.
        let a = ask(Brought, WAIT).answer();
        assert!(matches!(a, GameInputAnswer::TooOld { .. }), "{a:?}");
        assert!(!loaded_beside(), "let go again");
        // It was passed over for the next one, if Windows has one, and noted: nothing of it is tried
        // again, and the reason stays.
        let known = locked(&TOO_OLD).clone();
        assert!(
            known.iter().any(|(p, _)| same_path(p, &redist)),
            "{known:?}"
        );
        let inbox = system_directory().unwrap().join("GameInput.dll");
        if inbox.exists() && ENTRY.get().is_none() {
            assert!(known.iter().any(|(p, _)| same_path(p, &inbox)), "{known:?}");
        }
        assert!(matches!(choose(true), Err(GameInputAnswer::TooOld { .. })));
        let a = ask(Brought, WAIT).answer();
        assert!(matches!(a, GameInputAnswer::TooOld { .. }), "{a:?}");
        assert_eq!(locked(&TOO_OLD).len(), known.len());

        // Loaded by the app itself, before any other API was asked: used without its word.
        let held = hold(&redist, false).unwrap();
        forget_too_old();
        *locked(&BEFORE_OTHERS) = None;
        let a = ask(IfLoaded, WAIT).answer();
        assert!(matches!(a, GameInputAnswer::TooOld { .. }), "{a:?}");
        assert!(loaded_beside(), "the app's own use stays");
        // Loaded after another API was asked: only with its word.
        *locked(&BEFORE_OTHERS) = Some(vec![]);
        forget_too_old();
        let a = ask(IfLoaded, WAIT).answer();
        assert!(
            matches!(&a, GameInputAnswer::NotBrought { detail } if detail.contains("can't be told")),
            "{a:?}"
        );
        let a = ask(Brought, WAIT).answer();
        assert!(matches!(a, GameInputAnswer::TooOld { .. }), "{a:?}");
        // SAFETY: the use taken above.
        unsafe { FreeLibrary(held) }.unwrap();
        assert!(!loaded_beside());

        // An earlier call still runs: the next probe waits for it, and says so past its deadline.
        forget_too_old();
        let turn = Turn::take().unwrap();
        let a = ask(Brought, Some(Duration::from_millis(50))).answer();
        assert!(
            matches!(&a, GameInputAnswer::TimedOut { detail } if detail.contains("earlier")),
            "{a:?}"
        );
        let waiting = ask(Brought, WAIT);
        assert!(matches!(waiting.state, State::Busy));
        let ends = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(turn);
        });
        let a = waiting.answer();
        assert!(matches!(a, GameInputAnswer::TooOld { .. }), "{a:?}");
        ends.join().unwrap();

        // Not a library at all.
        std::fs::write(&redist, b"not a library").unwrap();
        let a = hold(&redist, false).unwrap_err();
        assert!(
            matches!(&a, GameInputAnswer::Failed { detail } if detail.starts_with("LoadLibraryEx")),
            "{a:?}"
        );
        std::fs::remove_file(&redist).unwrap();

        // A GameInput.dll beside the app is never loaded, not even with the app's word. What Windows
        // has installed is asked instead, if anything; that answer depends on the machine.
        std::fs::copy(&stand_in, &plain).unwrap();
        forget_too_old();
        let a = ask(Brought, WAIT).answer();
        assert!(!loaded_beside());
        eprintln!("the installed GameInput, as if the app brings it: {a:?}");
        std::fs::remove_file(&plain).unwrap();

        // Once an export has been taken, later probes use it and load nothing.
        if ENTRY.set(slow_init).is_ok() {
            std::fs::copy(&stand_in, &redist).unwrap();
            for allowed in [Brought, IfLoaded] {
                let a = ask(allowed, WAIT).answer();
                assert!(
                    matches!(&a, GameInputAnswer::Read { controllers } if controllers.len() == 2),
                    "{a:?}"
                );
                assert!(!loaded_beside(), "nothing new is loaded");
            }
            std::fs::remove_file(&redist).unwrap();

            // A probe that first waits for another's call and then for its own ends by its one
            // deadline: 200 of its 400 ms go to the first, and the second would take 1500.
            SLOW_MS.store(1500, Ordering::Release);
            let turn = Turn::take().unwrap();
            let begun = Instant::now();
            let waiting = ask(Brought, Some(Duration::from_millis(400)));
            let ends = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                drop(turn);
            });
            let a = waiting.answer();
            let took = begun.elapsed().as_millis();
            assert!(
                matches!(&a, GameInputAnswer::TimedOut { detail } if detail.contains("didn't answer")),
                "{a:?}"
            );
            assert!((400..1000).contains(&took), "{took} ms");
            ends.join().unwrap();
            // The call it gave up on ends, and the next probe asks again.
            SLOW_MS.store(0, Ordering::Release);
            let a = ask(Brought, WAIT).answer();
            assert!(matches!(a, GameInputAnswer::Read { .. }), "{a:?}");
        }
    }
}

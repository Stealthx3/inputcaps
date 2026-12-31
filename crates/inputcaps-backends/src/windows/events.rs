// SPDX-License-Identifier: LGPL-2.1-or-later
//! The watch's change source on Windows (PLAN 7.5), after DisplayCaps' (its #38). One thread owns
//! a hidden top-level window that only listens for `WM_DEVICECHANGE` with `DBT_DEVNODES_CHANGED`,
//! `DBT_DEVICEARRIVAL` or `DBT_DEVICEREMOVECOMPLETE`: a device came, went or changed. Windows
//! broadcasts those to top-level windows without any registration, so nothing is asked of a
//! device, and the window is never shown, takes no input and changes nothing. A message-only
//! window would get no broadcasts.
//!
//! The window class is registered under the module that holds this code (the library, not the
//! exe), so two copies of InputCaps in one process (`inputcaps.dll` beside IceCaps, which bundles
//! it) each register their own class and run their own window procedure.
//!
//! [`is_change`] is plain data and is tested on every OS.
#![cfg_attr(not(windows), allow(dead_code))] // tested everywhere, used on Windows

/// `WM_DEVICECHANGE`.
pub(crate) const WM_DEVICECHANGE: u32 = 0x0219;
const DBT_DEVNODES_CHANGED: usize = 0x0007;
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;

/// Whether a window message says that devices changed.
pub(crate) fn is_change(msg: u32, wparam: usize) -> bool {
    msg == WM_DEVICECHANGE
        && matches!(
            wparam,
            DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE
        )
}

#[cfg(windows)]
pub(crate) use imp::start;

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::thread;
    use std::time::Duration;

    use windows::Win32::Foundation::{
        ERROR_CLASS_ALREADY_EXISTS, GetLastError, HMODULE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleHandleExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, MWMO_INPUTAVAILABLE,
        MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW,
        UnregisterClassW, WINDOW_EX_STYLE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_OVERLAPPED,
    };
    use windows::core::{PCWSTR, w};

    use super::is_change;

    const CLASS: PCWSTR = w!("InputCapsWatch");

    thread_local! {
        static TX: RefCell<Option<Sender<()>>> = const { RefCell::new(None) };
    }

    extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if is_change(msg, wp.0) {
            TX.with(|tx| {
                if let Some(tx) = tx.borrow().as_ref() {
                    let _ = tx.send(());
                }
            });
        }
        // SAFETY: the default handling for every message, as Windows expects.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    /// The running source: its thread, and its window for tests that post to it.
    pub(crate) struct Source {
        pub handle: thread::JoinHandle<()>,
        /// The hidden window's handle, as an integer.
        #[cfg_attr(not(test), allow(dead_code))]
        pub hwnd: isize,
    }

    /// Starts the window thread, which sends `()` on `tx` for each change and looks at `stop` at
    /// least every `poll`. `None` when the window can't be made.
    pub(crate) fn start(tx: Sender<()>, stop: Arc<AtomicBool>, poll: Duration) -> Option<Source> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("inputcaps-device-events".into())
            .spawn(move || {
                let mut module = HMODULE::default();
                // SAFETY: looks up the module that holds `wndproc`; no reference is taken.
                if unsafe {
                    GetModuleHandleExW(
                        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                            | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                        PCWSTR(wndproc as *const () as *const u16),
                        &mut module,
                    )
                }
                .is_err()
                {
                    let _ = ready_tx.send(None);
                    return;
                }
                let class = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: module.into(),
                    lpszClassName: CLASS,
                    ..WNDCLASSW::default()
                };
                // SAFETY: a valid class description. Another watch of this copy may have
                // registered it already, which is fine: the class is the same.
                if unsafe { RegisterClassW(&class) } == 0
                    && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
                {
                    let _ = ready_tx.send(None);
                    return;
                }
                // SAFETY: a hidden, unowned top-level window of that class; never shown.
                let hwnd = match unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
                        CLASS,
                        PCWSTR::null(),
                        WS_OVERLAPPED,
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        Some(module.into()),
                        None,
                    )
                } {
                    Ok(h) => h,
                    Err(_) => {
                        let _ = ready_tx.send(None);
                        return;
                    }
                };
                TX.with(|t| *t.borrow_mut() = Some(tx));
                let _ = ready_tx.send(Some(hwnd.0 as isize));
                let ms = u32::try_from(poll.as_millis()).unwrap_or(u32::MAX);
                while !stop.load(Ordering::SeqCst) {
                    // SAFETY: waits for messages to this thread, or the timeout.
                    unsafe {
                        MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                    };
                    let mut msg = MSG::default();
                    // SAFETY: drains this thread's queue; sent messages reach `wndproc` here.
                    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                        // SAFETY: a message just taken from the queue.
                        unsafe { DispatchMessageW(&msg) };
                    }
                }
                TX.with(|t| *t.borrow_mut() = None);
                // SAFETY: the window this thread created; the class goes when no other watch's
                // window still uses it (Windows refuses otherwise, which is fine).
                unsafe {
                    let _ = DestroyWindow(hwnd);
                    let _ = UnregisterClassW(CLASS, Some(module.into()));
                }
            })
            .ok()?;
        match ready_rx.recv() {
            Ok(Some(hwnd)) => Some(Source { handle, hwnd }),
            _ => {
                let _ = handle.join();
                None
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

        /// A device change posted to the source's own window (nothing is broadcast) arrives;
        /// another message doesn't; the source stops when asked.
        #[test]
        fn a_posted_device_change_arrives_and_the_source_stops() {
            let (tx, rx) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            let s = start(tx, stop.clone(), Duration::from_millis(50)).expect("window");
            let hwnd = HWND(s.hwnd as *mut _);
            // SAFETY: posts to the window this test created.
            unsafe {
                PostMessageW(Some(hwnd), 0x0400, WPARAM(0), LPARAM(0)).expect("post");
                PostMessageW(
                    Some(hwnd),
                    super::super::WM_DEVICECHANGE,
                    WPARAM(0x0007),
                    LPARAM(0),
                )
                .expect("post");
            }
            assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
            assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
            stop.store(true, Ordering::SeqCst);
            s.handle.join().expect("stopped");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_changes_are_told_from_other_messages() {
        assert!(is_change(WM_DEVICECHANGE, DBT_DEVNODES_CHANGED));
        assert!(is_change(WM_DEVICECHANGE, DBT_DEVICEARRIVAL));
        assert!(is_change(WM_DEVICECHANGE, DBT_DEVICEREMOVECOMPLETE));
        // DBT_QUERYREMOVE and other device-change events, and other messages, are not.
        assert!(!is_change(WM_DEVICECHANGE, 0x8001));
        assert!(!is_change(0x007E, DBT_DEVNODES_CHANGED));
    }
}

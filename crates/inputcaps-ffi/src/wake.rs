// SPDX-License-Identifier: LGPL-2.1-or-later
//! Dispatch mode's wake-up: tells the app's own event loop that updates wait. On Unix a
//! non-blocking pipe (the app polls the read end), on Windows an auto-reset event (the app waits on
//! its handle).

use std::ffi::c_int;

/// The app's end and the library's end.
pub(crate) fn wake() -> Result<(Waited, Waker), String> {
    system::open()
}

#[cfg(unix)]
mod system {
    use std::os::fd::{AsRawFd, OwnedFd};

    use nix::fcntl::OFlag;
    use nix::unistd::{pipe2, read, write};

    use super::c_int;

    pub(crate) struct Waited(OwnedFd);
    pub(crate) struct Waker(OwnedFd);

    pub(super) fn open() -> Result<(Waited, Waker), String> {
        let (r, w) =
            pipe2(OFlag::O_NONBLOCK | OFlag::O_CLOEXEC).map_err(|e| format!("pipe: {e}"))?;
        Ok((Waited(r), Waker(w)))
    }

    impl Waited {
        pub(crate) fn as_int(&self) -> c_int {
            self.0.as_raw_fd()
        }

        /// Forgets wake-ups so far.
        pub(crate) fn clear(&self) {
            let mut buf = [0u8; 64];
            while matches!(read(&self.0, &mut buf), Ok(n) if n > 0) {}
        }
    }

    impl Waker {
        pub(crate) fn wake(&self) {
            // A full pipe already reads as ready.
            let _ = write(&self.0, &[1u8]);
        }
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::Arc;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};

    use super::c_int;

    pub(crate) struct Waited(Arc<OwnedHandle>);
    pub(crate) struct Waker(Arc<OwnedHandle>);

    pub(super) fn open() -> Result<(Waited, Waker), String> {
        // SAFETY: an unnamed auto-reset event, not set, with default security.
        let event = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|e| format!("CreateEvent: {e}"))?;
        // SAFETY: a new handle that nothing else owns.
        let event = Arc::new(unsafe { OwnedHandle::from_raw_handle(event.0) });
        Ok((Waited(event.clone()), Waker(event)))
    }

    impl Waited {
        /// Windows keeps handles within 32 bits, so 32-bit and 64-bit processes can share them;
        /// `(HANDLE)(intptr_t)value` gives the handle back.
        pub(crate) fn as_int(&self) -> c_int {
            self.0.as_raw_handle() as isize as c_int
        }

        /// Forgets wake-ups so far.
        pub(crate) fn clear(&self) {
            // SAFETY: the handle is open as long as `self`.
            let _ = unsafe { ResetEvent(HANDLE(self.0.as_raw_handle())) };
        }
    }

    impl Waker {
        pub(crate) fn wake(&self) {
            // SAFETY: the handle is open as long as `self`.
            let _ = unsafe { SetEvent(HANDLE(self.0.as_raw_handle())) };
        }
    }
}

pub(crate) use system::{Waited, Waker};

#[cfg(all(test, windows))]
mod tests {
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;

    #[test]
    fn the_int_is_a_waitable_event() {
        let (waited, waker) = super::wake().unwrap();
        let handle = HANDLE(waited.as_int() as isize as *mut _);
        // SAFETY: the event is open until `waited` goes.
        let now = || unsafe { WaitForSingleObject(handle, 0) };
        assert_eq!(now(), WAIT_TIMEOUT);
        waker.wake();
        assert_eq!(now(), WAIT_OBJECT_0);
        waker.wake();
        waited.clear();
        assert_eq!(now(), WAIT_TIMEOUT);
    }
}

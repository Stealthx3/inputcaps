// SPDX-License-Identifier: LGPL-2.1-or-later
//! Hotplug: a watch re-probes its scope when input devices appear or disappear, and delivers the
//! new snapshot with what changed.
//!
//! The source is an inotify watch on `/dev/input` (the directory only: no node is opened); on
//! Windows, a hidden window that hears the device-change broadcasts (`windows::events`). A node
//! appears before udev has finished with it (properties, ACLs), so the watch waits until the
//! directory has been quiet for [`SETTLE`] (at most [`SETTLE_MAX`] after the first event) and only
//! then re-probes. Changes outside the watched scope are dropped.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use inputcaps_model::{ProbeScope, Snapshot, SnapshotDiff};

use crate::root::SystemRoot;
use crate::runtime::{ProbeOptions, Shared};

/// Quiet time after the last directory event before re-probing.
pub const SETTLE: Duration = Duration::from_millis(150);
/// Longest wait from the first event to the re-probe.
pub const SETTLE_MAX: Duration = Duration::from_millis(600);

/// Where the events come from.
#[cfg(target_os = "linux")]
mod source {
    use std::os::fd::AsFd;

    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify};

    /// An inotify watch on `/dev/input`.
    pub(super) struct Changes(Inotify);

    impl Changes {
        pub(super) fn open() -> std::io::Result<Self> {
            let ino = Inotify::init(InitFlags::IN_NONBLOCK | InitFlags::IN_CLOEXEC)?;
            ino.add_watch(
                "/dev/input",
                AddWatchFlags::IN_CREATE | AddWatchFlags::IN_DELETE | AddWatchFlags::IN_ATTRIB,
            )?;
            Ok(Self(ino))
        }

        /// Waits up to 50 ms; whether something changed.
        pub(super) fn wait(&self) -> bool {
            let mut fds = [PollFd::new(self.0.as_fd(), PollFlags::POLLIN)];
            let ready = poll(&mut fds, PollTimeout::from(50u8)).unwrap_or(0) > 0;
            ready && self.0.read_events().is_ok_and(|e| !e.is_empty())
        }
    }
}

/// Windows: a hidden window hears Windows' device-change broadcasts (`windows::events`).
#[cfg(windows)]
mod source {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    pub(super) struct Changes {
        rx: Receiver<()>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl Changes {
        pub(super) fn open() -> std::io::Result<Self> {
            let (tx, rx) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            let s = crate::windows::events::start(tx, stop.clone(), Duration::from_millis(50))
                .ok_or_else(|| {
                    std::io::Error::other("the watch's hidden window couldn't be made")
                })?;
            Ok(Self {
                rx,
                stop,
                handle: Some(s.handle),
            })
        }

        /// Waits up to 50 ms; whether something changed. A burst counts once.
        pub(super) fn wait(&self) -> bool {
            let got = self.rx.recv_timeout(Duration::from_millis(50)).is_ok();
            while self.rx.try_recv().is_ok() {}
            got
        }
    }

    impl Drop for Changes {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

/// Hotplug is read on Linux and Windows only so far.
#[cfg(not(any(target_os = "linux", windows)))]
mod source {
    pub(super) struct Changes(std::convert::Infallible);

    impl Changes {
        pub(super) fn open() -> std::io::Result<Self> {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "hotplug isn't watched on this system yet (Linux and Windows only)",
            ))
        }

        pub(super) fn wait(&self) -> bool {
            match self.0 {}
        }
    }
}

/// One update delivered by a watch.
#[derive(Debug, Clone)]
pub struct Update {
    /// The new snapshot (also published as the context's latest).
    pub snapshot: Arc<Snapshot>,
    /// What changed against the previous snapshot of the watch.
    pub diff: SnapshotDiff,
    /// Time from the first directory event to the new snapshot.
    pub latency: Duration,
}

/// A running watch. Dropping it stops it within about 100 ms.
pub struct Watch {
    stop: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Watch {
    pub(crate) fn start(
        root: SystemRoot,
        scope: ProbeScope,
        opts: ProbeOptions,
        shared: Arc<Shared>,
        initial: bool,
        mut deliver: Box<dyn FnMut(Update) + Send>,
    ) -> std::io::Result<Self> {
        if !matches!(root, SystemRoot::Live) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "a fixture has no hotplug events",
            ));
        }
        let changes = source::Changes::open()?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        thread::Builder::new()
            .name("inputcaps-watch".into())
            .spawn(move || {
                let mut last = {
                    let mut s = crate::probe::probe_inner(&root, &scope, &opts, None);
                    s.generation = shared.next_generation();
                    shared.publish(s)
                };
                if initial {
                    // The first delivery is the starting state: every device added.
                    let diff = SnapshotDiff {
                        from_generation: 0,
                        to_generation: last.generation,
                        added: last.devices.iter().map(|d| d.id.clone()).collect(),
                        system_changed: true,
                        ..SnapshotDiff::default()
                    };
                    deliver(Update {
                        snapshot: last.clone(),
                        diff,
                        latency: Duration::ZERO,
                    });
                }
                let mut first: Option<Instant> = None;
                let mut quiet_since = Instant::now();
                while !thread_stop.load(Ordering::SeqCst) {
                    if changes.wait() {
                        first.get_or_insert_with(Instant::now);
                        quiet_since = Instant::now();
                        continue;
                    }
                    let Some(t0) = first else { continue };
                    if quiet_since.elapsed() < SETTLE && t0.elapsed() < SETTLE_MAX {
                        continue;
                    }
                    first = None;
                    let mut s = crate::probe::probe_inner(&root, &scope, &opts, Some(&last));
                    let diff = s.diff(&last);
                    if diff.is_empty() {
                        continue;
                    }
                    s.generation = shared.next_generation();
                    let snap = shared.publish(s);
                    let mut diff = diff;
                    diff.to_generation = snap.generation;
                    last = snap.clone();
                    deliver(Update {
                        snapshot: snap,
                        diff,
                        latency: t0.elapsed(),
                    });
                }
            })?;
        Ok(Self { stop })
    }
}

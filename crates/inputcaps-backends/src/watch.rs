// SPDX-License-Identifier: LGPL-2.1-or-later
//! Hotplug: a watch re-probes its scope when input devices appear or disappear, and delivers the
//! new snapshot with what changed.
//!
//! The source is an inotify watch on `/dev/input` (the directory only: no node is opened); on
//! Windows, a hidden window that hears the device-change broadcasts (`windows::events`). A node
//! appears before udev has finished with it (properties, ACLs), so the watch waits until the
//! directory has been quiet for [`SETTLE`] (at most [`SETTLE_MAX`] after the first event) and only
//! then re-probes. Changes outside the watched scope are dropped.
//!
//! A look that fails inside the library doesn't end the watch: the app gets an update with the old
//! contents whose layers are unknown (`internal`), and the next change is looked at again. If the
//! watch itself can't go on, its last update says so (`SnapshotDiff::watch_ended`).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use inputcaps_model::{ProbeScope, Snapshot, SnapshotDiff, UnknownReason};

use crate::root::SystemRoot;
use crate::runtime::{ProbeOptions, Shared, panicked, timed_out};

/// Quiet time after the last directory event before re-probing.
pub const SETTLE: Duration = Duration::from_millis(150);
/// Longest wait from the first event to the re-probe.
pub const SETTLE_MAX: Duration = Duration::from_millis(600);

/// Where the events come from.
#[cfg(target_os = "linux")]
mod source {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    use nix::errno::Errno;
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify};

    /// An inotify watch on `/dev/input`.
    pub(super) struct Changes {
        ino: Inotify,
        dir: PathBuf,
        /// Which directory it watches: device and inode number.
        id: (u64, u64),
    }

    fn id(dir: &Path) -> std::io::Result<(u64, u64)> {
        std::fs::metadata(dir).map(|m| (m.dev(), m.ino()))
    }

    impl Changes {
        pub(super) fn open() -> std::io::Result<Self> {
            Self::open_dir(Path::new("/dev/input"))
        }

        pub(super) fn open_dir(dir: &Path) -> std::io::Result<Self> {
            let ino = Inotify::init(InitFlags::IN_NONBLOCK | InitFlags::IN_CLOEXEC)?;
            ino.add_watch(
                dir,
                AddWatchFlags::IN_CREATE | AddWatchFlags::IN_DELETE | AddWatchFlags::IN_ATTRIB,
            )?;
            Ok(Self {
                ino,
                dir: dir.into(),
                id: id(dir)?,
            })
        }

        /// Waits up to 50 ms; whether something changed, or why no change will be heard any more.
        pub(super) fn wait(&self) -> Result<bool, String> {
            let lost = |e: Errno| format!("the watch on {} failed: {e}", self.dir.display());
            let mut fds = [PollFd::new(self.ino.as_fd(), PollFlags::POLLIN)];
            match poll(&mut fds, PollTimeout::from(50u8)) {
                // The kernel doesn't tell that the directory is gone while anything holds one of
                // its deleted nodes open (seen with logind), and a new one isn't watched.
                Ok(0) if id(&self.dir).ok() != Some(self.id) => {
                    return Err(format!("{} is gone", self.dir.display()));
                }
                Ok(0) | Err(Errno::EINTR) => return Ok(false),
                Ok(_) => {}
                Err(e) => return Err(lost(e)),
            }
            match self.ino.read_events() {
                Ok(e) => Ok(!e.is_empty()),
                Err(Errno::EAGAIN | Errno::EINTR) => Ok(false),
                Err(e) => Err(lost(e)),
            }
        }
    }
}

/// Windows: a hidden window hears Windows' device-change broadcasts (`windows::events`).
#[cfg(windows)]
mod source {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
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

        /// Waits up to 50 ms; whether something changed, or why no change will be heard any more.
        /// A burst counts once.
        pub(super) fn wait(&self) -> Result<bool, String> {
            let got = match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(()) => true,
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("the watch's hidden window is gone".into());
                }
            };
            while self.rx.try_recv().is_ok() {}
            Ok(got)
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

        pub(super) fn wait(&self) -> Result<bool, String> {
            match self.0 {}
        }
    }
}

/// One update delivered by a watch.
#[derive(Debug, Clone)]
pub struct Update {
    /// The new snapshot (also published as the context's latest). After a failed look: the previous
    /// one's contents with every layer unknown, and not published.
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
                run(
                    &thread_stop,
                    || changes.wait(),
                    |last| crate::probe::probe_inner(&root, &scope, &opts, last),
                    &scope,
                    &shared,
                    initial,
                    &mut *deliver,
                );
            })?;
        Ok(Self { stop })
    }
}

/// The watch thread's work: follows the changes, and tells the app if it has to end before it is
/// stopped.
fn run(
    stop: &AtomicBool,
    wait: impl Fn() -> Result<bool, String>,
    look: impl Fn(Option<&Snapshot>) -> Snapshot,
    scope: &ProbeScope,
    shared: &Shared,
    initial: bool,
    deliver: &mut dyn FnMut(Update),
) {
    let mut last = None;
    let ended = catch_unwind(AssertUnwindSafe(|| {
        follow(stop, wait, look, scope, shared, initial, &mut last, deliver)
    }))
    .unwrap_or_else(|e| Err(panicked("the watch", e.as_ref())));
    let Err(why) = ended else { return };
    // If it was the app's own code that panicked, it may do so again.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let (mut s, mut diff) = failed(last.as_deref(), scope, &why);
        s.generation = shared.next_generation();
        diff.to_generation = s.generation;
        diff.watch_ended = Some(why);
        deliver(Update {
            snapshot: Arc::new(s),
            diff,
            latency: Duration::ZERO,
        });
    }));
}

/// Looks once, then again after each change, until `stop` or until `wait` can't hear changes any
/// more. `last` is what the app was last told.
#[allow(clippy::too_many_arguments)]
fn follow(
    stop: &AtomicBool,
    wait: impl Fn() -> Result<bool, String>,
    look: impl Fn(Option<&Snapshot>) -> Snapshot,
    scope: &ProbeScope,
    shared: &Shared,
    initial: bool,
    last: &mut Option<Arc<Snapshot>>,
    deliver: &mut dyn FnMut(Update),
) -> Result<(), String> {
    let mut first: Option<Instant> = None;
    let mut quiet_since = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let mut latency = Duration::ZERO;
        if last.is_some() {
            let mut lost = false;
            match wait() {
                Ok(true) => {
                    first.get_or_insert_with(Instant::now);
                    quiet_since = Instant::now();
                }
                Ok(false) => {}
                // What was heard last is still looked at; the next wait fails again.
                Err(_) if first.is_some() => lost = true,
                Err(why) => return Err(why),
            }
            // Checked after an event too: a device that keeps dropping out never leaves it quiet.
            let Some(t0) = first else { continue };
            if quiet_since.elapsed() < SETTLE && t0.elapsed() < SETTLE_MAX {
                if lost {
                    thread::sleep(Duration::from_millis(50));
                }
                continue;
            }
            first = None;
            latency = t0.elapsed();
        }
        let started = Instant::now();
        let before = last.clone();
        let looked = catch_unwind(AssertUnwindSafe(|| {
            let s = look(before.as_deref());
            let diff = changes(&s, before.as_deref());
            (s, diff)
        }));
        let ok = looked.is_ok();
        let (mut s, mut diff) = looked.unwrap_or_else(|e| {
            failed(before.as_deref(), scope, &panicked("the probe", e.as_ref()))
        });
        if diff.is_empty() {
            continue;
        }
        s.generation = shared.next_generation();
        diff.to_generation = s.generation;
        // A failed look isn't the context's latest snapshot, as with a single probe.
        let snapshot = if ok { shared.publish(s) } else { Arc::new(s) };
        *last = Some(snapshot.clone());
        // The starting state goes out if asked for, or if it couldn't be read.
        if before.is_some() {
            latency += started.elapsed();
        } else if ok && !initial {
            continue;
        }
        deliver(Update {
            snapshot,
            diff,
            latency,
        });
    }
    Ok(())
}

/// What changed since `last`; without one, the starting state: every device added.
fn changes(s: &Snapshot, last: Option<&Snapshot>) -> SnapshotDiff {
    match last {
        Some(l) => s.diff(l),
        None => SnapshotDiff {
            added: s.devices.iter().map(|d| d.id.clone()).collect(),
            system_changed: true,
            ..SnapshotDiff::default()
        },
    }
}

/// What the app gets when a look fails: the old contents, with every layer in scope unknown.
fn failed(last: Option<&Snapshot>, scope: &ProbeScope, why: &str) -> (Snapshot, SnapshotDiff) {
    let mut s = timed_out(scope, 0, UnknownReason::Internal, why);
    if let Some(l) = last {
        s = Snapshot {
            layers: s.layers,
            ..l.clone()
        };
    }
    let diff = changes(&s, last);
    (s, diff)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use inputcaps_model::Availability;

    use super::*;

    /// A good look: one layer state, and a time that tells looks apart.
    fn good(n: u64) -> Snapshot {
        let mut s = timed_out(
            &ProbeScope::everything(),
            0,
            UnknownReason::NotExposed,
            &format!("look {n}"),
        );
        s.taken_at_ms = n;
        s
    }

    fn internal(s: &Snapshot) -> bool {
        !s.layers.is_empty()
            && s.layers.iter().all(|l| {
                matches!(
                    l.availability,
                    Availability::Unknown {
                        reason: UnknownReason::Internal,
                        ..
                    }
                )
            })
    }

    /// Runs a watch over `changes` hotplugs, after which its source fails; the looks numbered in
    /// `bad` (from 1) panic.
    fn updates(changes: u32, bad: &[u64], initial: bool, shared: &Shared) -> Vec<Update> {
        let (left, settling, looks) = (Cell::new(changes), Cell::new(false), Cell::new(0));
        let out = RefCell::new(vec![]);
        run(
            &AtomicBool::new(false),
            || {
                if settling.replace(false) {
                    thread::sleep(SETTLE + Duration::from_millis(20));
                    return Ok(false);
                }
                if left.get() == 0 {
                    return Err("the source failed".into());
                }
                left.set(left.get() - 1);
                settling.set(true);
                Ok(true)
            },
            |_| {
                looks.set(looks.get() + 1);
                assert!(!bad.contains(&looks.get()), "backend exploded");
                good(looks.get())
            },
            &ProbeScope::everything(),
            shared,
            initial,
            &mut |u| out.borrow_mut().push(u),
        );
        out.into_inner()
    }

    #[test]
    fn a_failed_look_is_told_and_the_next_change_is_read_again() {
        let shared = Shared::default();
        let u = updates(2, &[2], true, &shared);
        assert_eq!(u.len(), 4, "start, failed, recovered, ended");
        assert_eq!(u[0].diff.from_generation, 0);
        assert_eq!(u[0].snapshot.taken_at_ms, 1);
        assert!(!internal(&u[0].snapshot));
        // The old contents, marked.
        assert!(internal(&u[1].snapshot) && u[1].diff.system_changed);
        assert_eq!(u[1].snapshot.taken_at_ms, 1);
        assert_eq!(u[1].diff.watch_ended, None);
        assert!(!internal(&u[2].snapshot) && u[2].diff.system_changed);
        assert_eq!(u[2].snapshot.taken_at_ms, 3);
        // The source failed: the last update says so.
        assert!(internal(&u[3].snapshot));
        assert_eq!(u[3].snapshot.taken_at_ms, 3);
        assert_eq!(u[3].diff.watch_ended.as_deref(), Some("the source failed"));
        for w in u.windows(2) {
            assert_eq!(w[1].diff.from_generation, w[0].diff.to_generation);
            assert_eq!(w[1].snapshot.generation, w[1].diff.to_generation);
        }
        // The context's latest snapshot is the last good one.
        assert_eq!(shared.latest().unwrap().taken_at_ms, 3);
    }

    #[test]
    fn a_failed_start_is_told_even_if_the_start_was_not_asked_for() {
        let u = updates(1, &[1], false, &Shared::default());
        assert_eq!(u.len(), 3, "failed, recovered, ended");
        assert!(internal(&u[0].snapshot) && u[0].snapshot.devices.is_empty());
        assert_eq!(u[1].snapshot.taken_at_ms, 2);
        // A good start stays quiet.
        let u = updates(0, &[], false, &Shared::default());
        assert_eq!(u.len(), 1);
        assert!(u[0].diff.watch_ended.is_some());
    }

    #[test]
    fn events_that_never_stop_do_not_hold_up_a_look() {
        let (stop, waits, looks) = (AtomicBool::new(false), Cell::new(0), Cell::new(0));
        let mut got = vec![];
        run(
            &stop,
            || {
                waits.set(waits.get() + 1);
                thread::sleep(Duration::from_millis(10));
                // Gives up instead of hanging if no look ever comes.
                if waits.get() > 500 {
                    return Err("no look".into());
                }
                Ok(true)
            },
            |_| {
                looks.set(looks.get() + 1);
                good(looks.get())
            },
            &ProbeScope::everything(),
            &Shared::default(),
            false,
            &mut |u| {
                got.push(u);
                stop.store(true, Ordering::SeqCst);
            },
        );
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].diff.watch_ended, None);
        assert!(got[0].latency >= SETTLE_MAX);
    }

    #[test]
    fn the_last_change_is_read_before_the_watch_ends() {
        let (heard, looks, mut got) = (Cell::new(false), Cell::new(0), vec![]);
        run(
            &AtomicBool::new(false),
            || {
                if heard.replace(true) {
                    return Err("the source failed".into());
                }
                Ok(true)
            },
            |_| {
                looks.set(looks.get() + 1);
                good(looks.get())
            },
            &ProbeScope::everything(),
            &Shared::default(),
            true,
            &mut |u| got.push(u),
        );
        assert_eq!(got.len(), 3, "start, changed, ended");
        assert_eq!(got[1].diff.watch_ended, None);
        assert_eq!(got[2].snapshot.taken_at_ms, 2);
        assert!(got[2].diff.watch_ended.is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_directory_that_goes_while_its_node_is_open_is_noticed() {
        let dir = std::env::temp_dir().join(format!("inputcaps-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let node = std::fs::File::create(dir.join("event0")).unwrap();
        let changes = source::Changes::open_dir(&dir).unwrap();
        assert_eq!(changes.wait(), Ok(false));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(changes.wait(), Ok(true), "the node went");
        // Any events still queued come first.
        let end = (0..10).find_map(|_| changes.wait().err());
        assert!(end.unwrap().ends_with("is gone"));
        drop(node);
    }

    #[test]
    fn a_panic_outside_a_look_ends_the_watch_with_its_reason() {
        let mut got = vec![];
        run(
            &AtomicBool::new(false),
            || Ok(false),
            |_| good(1),
            &ProbeScope::everything(),
            &Shared::default(),
            true,
            &mut |u| {
                got.push(u.diff.watch_ended);
                assert!(got.len() > 1, "delivery exploded");
            },
        );
        assert_eq!(got.len(), 2);
        assert!(got[1].as_deref().unwrap().contains("delivery exploded"));
    }
}

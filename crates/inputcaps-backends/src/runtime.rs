// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-backends/src/runtime.rs;
// input backends and options; watches arrive with hotplug in phase 2.
//! The runtime: one probe thread that owns every backend, runs the backends of a probe
//! concurrently in small steps with a deadline each, and publishes each result as a new snapshot
//! generation.
//!
//! - **Single-threaded executor.** [`run`] interleaves backend [`Task`]s round-robin on the
//!   calling thread. Each task does one bounded unit of work per step (one device, one node, one
//!   file group). A task that passes its backend's deadline is stopped and reports everything it
//!   didn't reach as `unknown` with reason `timeout`; the others carry on.
//! - **Probe thread.** [`Runtime`] owns the system root and runs probes on its own thread, so a
//!   backend call that blocks in the kernel can't stall the application: the caller waits at most
//!   the longest deadline plus a grace period, then gets a snapshot that says which layers timed
//!   out.
//! - **Publishing.** Each completed probe gets the next generation number and replaces the
//!   latest snapshot (an `Arc` swap under a short lock). Queries on a snapshot never lock.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use inputcaps_model::{
    Availability, LayerKind, ProbeScope, SCHEMA_VERSION, Snapshot, SnapshotDiff, SystemLayer,
    UnknownReason,
};

use crate::root::SystemRoot;

/// Default deadline for each backend.
pub const DEFAULT_DEADLINE: Duration = Duration::from_millis(150);

/// Default deadline of the evdev layer: opening a node starts its device (a uhid or Bluetooth pad
/// answers in its own time), so it gets more than the others.
pub const EVDEV_DEADLINE: Duration = Duration::from_millis(500);

/// Extra time the caller waits for the probe thread beyond the longest deadline.
const GRACE: Duration = Duration::from_millis(250);

/// The backends a probe runs. Deadlines are set per backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Backend {
    /// sysfs and the udev database: devices, ids, drivers, power supplies, LEDs, rc-core.
    Sysfs,
    /// evdev: read-only capability ioctls on event nodes.
    Evdev,
    /// Environment: os-release, kernel, sandbox, session.
    Environment,
    /// D-Bus: logind, InputPlumber.
    Dbus,
    /// LIRC: a running `lircd` and its configuration.
    Lirc,
    /// CEC adapters (opt-in).
    Cec,
    /// A short sample of a pad's axes, for stick drift (opt-in).
    Drift,
}

impl Backend {
    /// Every backend.
    pub const ALL: [Backend; 7] = [
        Self::Sysfs,
        Self::Evdev,
        Self::Environment,
        Self::Dbus,
        Self::Lirc,
        Self::Cec,
        Self::Drift,
    ];
}

/// Probe options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOptions {
    /// Deadline for backends without their own; `None` waits for completion.
    pub default_deadline: Option<Duration>,
    /// Per-backend deadlines.
    pub deadlines: Vec<(Backend, Duration)>,
    /// Opt-in: query the CEC bus (sends query messages on HDMI-CEC). Off by default.
    pub cec: bool,
    /// Opt-in: sample a pad's axes for this long to check stick drift. Never applies to keyboards
    /// or mice. Off by default.
    pub drift_sample: Option<Duration>,
    /// Extra quirk-pack directories from the application's bundle; they override the bundled
    /// pack and the system directories.
    pub quirk_dirs: Vec<std::path::PathBuf>,
    /// Extra rule-pack directories from the application's bundle (override by code).
    pub rule_dirs: Vec<std::path::PathBuf>,
    /// Extra SDL mapping lines or files from the application (checked before any other source).
    pub mappings: Vec<String>,
    /// Redaction of sensitive values; `None` is the default policy (serials and Bluetooth
    /// addresses hashed, personal names masked).
    pub redaction: Option<inputcaps_model::RedactionPolicy>,
}

impl Default for ProbeOptions {
    fn default() -> Self {
        Self {
            default_deadline: Some(DEFAULT_DEADLINE),
            deadlines: vec![(Backend::Evdev, EVDEV_DEADLINE)],
            ..Self::unbounded()
        }
    }
}

impl ProbeOptions {
    /// No deadlines: every backend runs to completion (fixtures, tests, the capture tool).
    pub fn unbounded() -> Self {
        Self {
            default_deadline: None,
            deadlines: vec![],
            cec: false,
            drift_sample: None,
            quirk_dirs: vec![],
            rule_dirs: vec![],
            mappings: vec![],
            redaction: None,
        }
    }

    /// Opts in to CEC queries, with a deadline that allows for slow buses (5 s unless set).
    pub fn with_cec(mut self) -> Self {
        self.cec = true;
        if self.default_deadline.is_some()
            && !self.deadlines.iter().any(|(b, _)| *b == Backend::Cec)
        {
            self.deadlines.push((Backend::Cec, Duration::from_secs(5)));
        }
        self
    }

    /// Opts in to a stick-drift sample of `length` (the deadline allows the sample plus 1 s).
    pub fn with_drift_sample(mut self, length: Duration) -> Self {
        self.drift_sample = Some(length);
        if self.default_deadline.is_some()
            && !self.deadlines.iter().any(|(b, _)| *b == Backend::Drift)
        {
            self.deadlines
                .push((Backend::Drift, length + Duration::from_secs(1)));
        }
        self
    }

    /// Adds SDL mapping lines (or the contents of a mapping file) from the application.
    pub fn with_mappings(mut self, mappings: impl Into<String>) -> Self {
        self.mappings.push(mappings.into());
        self
    }

    /// Adds an application rule-pack directory.
    pub fn with_rule_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.rule_dirs.push(dir.into());
        self
    }

    /// Adds an application quirk-pack directory.
    pub fn with_quirk_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.quirk_dirs.push(dir.into());
        self
    }

    /// Sets one backend's deadline.
    pub fn with_deadline(mut self, backend: Backend, deadline: Duration) -> Self {
        self.deadlines.retain(|(b, _)| *b != backend);
        self.deadlines.push((backend, deadline));
        self
    }

    /// The deadline for `backend`.
    pub fn deadline(&self, backend: Backend) -> Option<Duration> {
        self.deadlines
            .iter()
            .find(|(b, _)| *b == backend)
            .map(|(_, d)| *d)
            .or(self.default_deadline)
    }

    /// The longest deadline over all backends, or `None` if any backend is unbounded.
    pub fn longest(&self) -> Option<Duration> {
        Backend::ALL
            .iter()
            .filter(|b| **b != Backend::Cec || self.cec)
            .filter(|b| **b != Backend::Drift || self.drift_sample.is_some())
            .map(|b| self.deadline(*b))
            .try_fold(Duration::ZERO, |acc, d| d.map(|d| acc.max(d)))
    }
}

/// One backend's work for one probe, done in steps.
pub(crate) trait Task<Out> {
    /// The backend, for its deadline.
    fn backend(&self) -> Backend;
    /// Does one bounded unit of work. Returns `true` when there is nothing left.
    fn step(&mut self) -> bool;
    /// Hands the results over. With `timed_out`, items not reached are reported as timeouts.
    fn finish(self: Box<Self>, out: &mut Out, timed_out: bool);
}

/// Runs tasks round-robin until each is done or past its deadline.
pub(crate) fn run<'a, Out>(
    tasks: Vec<Box<dyn Task<Out> + 'a>>,
    opts: &ProbeOptions,
    out: &mut Out,
) {
    let start = Instant::now();
    let trace = std::env::var_os("INPUTCAPS_TRACE").is_some();
    let mut live: Vec<(Box<dyn Task<Out> + 'a>, Option<Instant>)> = tasks
        .into_iter()
        .map(|t| {
            let d = opts.deadline(t.backend()).map(|d| start + d);
            (t, d)
        })
        .collect();
    while !live.is_empty() {
        let mut i = 0;
        while i < live.len() {
            let expired = live[i].1.is_some_and(|d| Instant::now() >= d);
            if expired {
                let (t, _) = live.swap_remove(i);
                t.finish(out, true);
                continue;
            }
            if live[i].0.step() {
                let (t, _) = live.swap_remove(i);
                if trace {
                    eprintln!(
                        "  task {:?} done at {:.2} ms",
                        t.backend(),
                        start.elapsed().as_secs_f64() * 1e3
                    );
                }
                t.finish(out, false);
                continue;
            }
            i += 1;
        }
    }
}

struct Request {
    generation: u64,
    scope: ProbeScope,
    opts: ProbeOptions,
    reply: mpsc::SyncSender<Snapshot>,
}

/// Generation counter and latest snapshot, shared by the probe thread and watches.
#[derive(Default)]
pub(crate) struct Shared {
    latest: Mutex<Option<Arc<Snapshot>>>,
    generation: AtomicU64,
}

impl Shared {
    pub(crate) fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Publishes `snap` unless a newer generation is already published.
    pub(crate) fn publish(&self, snap: Snapshot) -> Arc<Snapshot> {
        let snap = Arc::new(snap);
        let mut latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        if latest
            .as_ref()
            .is_none_or(|l| l.generation < snap.generation)
        {
            *latest = Some(snap.clone());
        }
        snap
    }

    pub(crate) fn latest(&self) -> Option<Arc<Snapshot>> {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// A probe context: the probe thread, the generation counter and the latest snapshot.
pub struct Runtime {
    tx: Option<mpsc::Sender<Request>>,
    shared: Arc<Shared>,
    root: SystemRoot,
    worker: Option<thread::JoinHandle<()>>,
}

impl Runtime {
    /// Starts the probe thread for `root`.
    pub fn new(root: SystemRoot) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Request>();
        let thread_root = root.clone();
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        let worker = thread::Builder::new()
            .name("inputcaps-probe".into())
            .spawn(move || {
                let root = thread_root;
                for req in rx {
                    let previous = thread_shared.latest();
                    let mut snap = crate::probe::probe_inner(
                        &root,
                        &req.scope,
                        &req.opts,
                        previous.as_deref(),
                    );
                    snap.generation = req.generation;
                    // The caller may have given up; a late result is dropped.
                    let _ = req.reply.send(snap);
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            shared,
            root,
            worker: Some(worker),
        })
    }

    /// Probes `scope` and publishes the result as the latest snapshot. Returns within the longest
    /// backend deadline plus a short grace period, even if a backend call blocks.
    pub fn probe(&self, scope: &ProbeScope, opts: &ProbeOptions) -> Arc<Snapshot> {
        let generation = self.shared.next_generation();
        let (reply, rx) = mpsc::sync_channel(1);
        let sent = self.tx.as_ref().is_some_and(|tx| {
            tx.send(Request {
                generation,
                scope: scope.clone(),
                opts: opts.clone(),
                reply,
            })
            .is_ok()
        });
        let result = if !sent {
            Err("the probe thread has stopped")
        } else {
            match opts.longest() {
                Some(d) => rx
                    .recv_timeout(d + GRACE)
                    .map_err(|_| "the probe thread did not answer in time"),
                None => rx.recv().map_err(|_| "the probe thread has stopped"),
            }
        };
        match result {
            Ok(snap) => self.shared.publish(snap),
            Err(why) => Arc::new(timed_out(scope, generation, why)),
        }
    }

    /// The latest published snapshot.
    pub fn latest(&self) -> Option<Arc<Snapshot>> {
        self.shared.latest()
    }

    /// Watches `scope`: calls `deliver` with a new snapshot and its diff whenever input devices
    /// appear or disappear and the change is inside the scope. Live system only.
    pub fn watch(
        &self,
        scope: &ProbeScope,
        opts: &ProbeOptions,
        deliver: impl FnMut(crate::watch::Update) + Send + 'static,
    ) -> std::io::Result<crate::watch::Watch> {
        crate::watch::Watch::start(
            self.root.clone(),
            scope.clone(),
            opts.clone(),
            self.shared.clone(),
            false,
            Box::new(deliver),
        )
    }

    /// Like [`Runtime::watch`], but the first delivery is the starting snapshot, with every
    /// device in `added` and `from_generation` 0. An app that starts from the watch's own
    /// first probe can't miss a change between a separate probe and the watch.
    pub fn watch_with_initial(
        &self,
        scope: &ProbeScope,
        opts: &ProbeOptions,
        deliver: impl FnMut(crate::watch::Update) + Send + 'static,
    ) -> std::io::Result<crate::watch::Watch> {
        crate::watch::Watch::start(
            self.root.clone(),
            scope.clone(),
            opts.clone(),
            self.shared.clone(),
            true,
            Box::new(deliver),
        )
    }

    /// Probes and returns the new snapshot with its changes against the previous latest one.
    pub fn probe_diff(
        &self,
        scope: &ProbeScope,
        opts: &ProbeOptions,
    ) -> (Arc<Snapshot>, Option<SnapshotDiff>) {
        let before = self.latest();
        let snap = self.probe(scope, opts);
        let diff = before.map(|b| snap.diff(&b));
        (snap, diff)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // Closing the channel ends the thread once it finishes its current probe. It is not
        // joined: a probe stuck in the kernel must not hang the application on shutdown.
        self.tx.take();
        drop(self.worker.take());
    }
}

/// A snapshot for a probe whose thread didn't answer: every layer in scope is a timeout.
fn timed_out(scope: &ProbeScope, generation: u64, why: &str) -> Snapshot {
    let layers = LayerKind::ALL
        .iter()
        .filter(|l| scope.layers.includes(l))
        .map(|&layer| SystemLayer {
            layer,
            availability: Availability::Unknown {
                reason: UnknownReason::Timeout,
                detail: Some(why.to_string()),
            },
        })
        .collect();
    Snapshot {
        schema_version: SCHEMA_VERSION.to_string(),
        generation,
        taken_at_ms: 0,
        source: inputcaps_model::SnapshotSource::Live,
        scope: scope.clone(),
        redaction: inputcaps_model::RedactionPolicy::default(),
        layers,
        environment: None,
        remappers: vec![],
        remotes: None,
        devices: vec![],
        findings: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Log {
        done: Vec<(&'static str, bool, usize)>,
    }

    struct Fake {
        name: &'static str,
        backend: Backend,
        steps: usize,
        did: usize,
        sleep: Duration,
    }

    impl Task<Log> for Fake {
        fn backend(&self) -> Backend {
            self.backend
        }
        fn step(&mut self) -> bool {
            thread::sleep(self.sleep);
            self.did += 1;
            self.did >= self.steps
        }
        fn finish(self: Box<Self>, out: &mut Log, timed_out: bool) {
            out.done.push((self.name, timed_out, self.did));
        }
    }

    #[test]
    fn slow_backend_times_out_others_complete() {
        let opts = ProbeOptions::default().with_deadline(Backend::Evdev, Duration::from_millis(30));
        let tasks: Vec<Box<dyn Task<Log>>> = vec![
            Box::new(Fake {
                name: "slow",
                backend: Backend::Evdev,
                steps: 1000,
                did: 0,
                sleep: Duration::from_millis(5),
            }),
            Box::new(Fake {
                name: "quick",
                backend: Backend::Sysfs,
                steps: 3,
                did: 0,
                sleep: Duration::ZERO,
            }),
        ];
        let start = Instant::now();
        let mut log = Log::default();
        run(tasks, &opts, &mut log);
        assert!(
            start.elapsed() < Duration::from_millis(150),
            "{:?}",
            start.elapsed()
        );
        let slow = log.done.iter().find(|d| d.0 == "slow").unwrap();
        let quick = log.done.iter().find(|d| d.0 == "quick").unwrap();
        assert!(slow.1, "slow task must time out");
        assert!(slow.2 < 1000);
        assert_eq!((quick.1, quick.2), (false, 3));
    }

    #[test]
    fn unbounded_runs_to_completion() {
        let tasks: Vec<Box<dyn Task<Log>>> = vec![Box::new(Fake {
            name: "a",
            backend: Backend::Evdev,
            steps: 50,
            did: 0,
            sleep: Duration::ZERO,
        })];
        let mut log = Log::default();
        run(tasks, &ProbeOptions::unbounded(), &mut log);
        assert_eq!(log.done, vec![("a", false, 50)]);
    }

    #[test]
    fn longest_deadline() {
        assert_eq!(ProbeOptions::unbounded().longest(), None);
        let o = ProbeOptions::default().with_deadline(Backend::Sysfs, Duration::from_millis(700));
        assert_eq!(o.longest(), Some(Duration::from_millis(700)));
        assert_eq!(ProbeOptions::default().longest(), Some(EVDEV_DEADLINE));
        let o = ProbeOptions::unbounded().with_deadline(Backend::Evdev, Duration::from_millis(5));
        assert_eq!(o.longest(), None);
    }
}

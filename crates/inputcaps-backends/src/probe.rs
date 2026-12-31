// SPDX-License-Identifier: LGPL-2.1-or-later
//! One scoped probe: read what the scope asks for and assemble a [`Snapshot`].
//!
//! The environment layer, then enumeration (sysfs and the udev database), then the evdev layer
//! for the event nodes of the devices in scope only. Device depth (phase 3) follows: HID
//! descriptors, LEDs, battery, link, keyboard, quirks and the SDL mapping. Then the remapper layer
//! (which remappers run, which pads are shadows) and, when the scope asks for findings, the
//! diagnostics rule pack. Nothing outside the scope is read.

use inputcaps_model::{
    Availability, EnvironmentInfo, FieldGroup, LayerKind, ProbeScope, RedactionPolicy,
    SCHEMA_VERSION, Snapshot, SnapshotSource, SystemLayer, UnknownReason,
};

use crate::enumerate::Enumeration;
use crate::evdev::{EvdevDump, NodeDump};
use crate::root::SystemRoot;
use crate::runtime::{self, Backend, ProbeOptions, Task};

/// What the backends read for one probe.
#[derive(Default)]
struct Read {
    environment: Option<Result<EnvironmentInfo, UnknownReason>>,
    enumeration: Option<Result<Enumeration, UnknownReason>>,
    evdev: Option<Result<EvdevDump, UnknownReason>>,
    cec: Option<Result<crate::cec::CecDump, (UnknownReason, String)>>,
}

/// CEC (opt-in): one adapter per step, so the CEC deadline is checked between adapters; adapters
/// not reached in time are reported as such.
struct CecTask<'a> {
    root: &'a SystemRoot,
    todo: Vec<String>,
    done: Vec<inputcaps_model::CecAdapter>,
}

impl Task<Read> for CecTask<'_> {
    fn backend(&self) -> Backend {
        Backend::Cec
    }

    fn step(&mut self) -> bool {
        if !self.todo.is_empty() {
            let n = self.todo.remove(0);
            self.done.push(crate::cec::read_adapter(self.root, &n));
        }
        self.todo.is_empty()
    }

    fn finish(self: Box<Self>, out: &mut Read, _timed_out: bool) {
        let mut adapters = self.done;
        adapters.extend(self.todo.iter().map(|n| crate::cec::not_reached(n)));
        out.cec = Some(Ok(crate::cec::CecDump { adapters }));
    }
}

/// Enumeration as one task (a bounded walk of sysfs and the udev database).
struct SysfsTask<'a> {
    root: &'a SystemRoot,
    out: Option<Enumeration>,
}

impl Task<Read> for SysfsTask<'_> {
    fn backend(&self) -> Backend {
        Backend::Sysfs
    }

    fn step(&mut self) -> bool {
        self.out = Some(crate::enumerate::enumerate(self.root));
        true
    }

    fn finish(self: Box<Self>, out: &mut Read, timed_out: bool) {
        out.enumeration = Some(match self.out {
            Some(e) if !timed_out => Ok(e),
            _ => Err(UnknownReason::Timeout),
        });
    }
}

/// The evdev layer: one node per step (open read-only, two ioctls, close).
struct EvdevTask {
    todo: Vec<(String, Vec<u32>, bool)>,
    hidden: bool,
    dump: EvdevDump,
}

impl Task<Read> for EvdevTask {
    fn backend(&self) -> Backend {
        Backend::Evdev
    }

    fn step(&mut self) -> bool {
        if let Some((path, axes, repeat)) = self.todo.pop() {
            let n = if self.hidden {
                NodeDump {
                    open: "not_visible".into(),
                    ..NodeDump::default()
                }
            } else if let Some(p) = path.strip_prefix("/dev/input/access-only:") {
                let p = format!("/dev/input/{p}");
                let n = crate::evdev::check_access(&p);
                self.dump.nodes.insert(p, n);
                return self.todo.is_empty();
            } else if path.starts_with("/dev/input/event") {
                crate::evdev::read_node(&path, &axes, repeat)
            } else {
                crate::evdev::check_access(&path)
            };
            self.dump.nodes.insert(path, n);
        }
        self.todo.is_empty()
    }

    fn finish(mut self: Box<Self>, out: &mut Read, _timed_out: bool) {
        // Nodes not reached before the deadline are reported as timeouts.
        for (path, ..) in self.todo.drain(..) {
            let path = match path.strip_prefix("/dev/input/access-only:") {
                Some(p) => format!("/dev/input/{p}"),
                None => path,
            };
            self.dump.nodes.insert(
                path,
                NodeDump {
                    open: "timeout".into(),
                    ..NodeDump::default()
                },
            );
        }
        out.evdev = Some(Ok(self.dump));
    }
}

/// The environment layer as one task (one step: a handful of small files).
struct EnvironmentTask<'a> {
    root: &'a SystemRoot,
    now: u64,
    out: Option<EnvironmentInfo>,
}

impl Task<Read> for EnvironmentTask<'_> {
    fn backend(&self) -> Backend {
        Backend::Environment
    }

    fn step(&mut self) -> bool {
        self.out = Some(crate::environment::environment(self.root, self.now));
        true
    }

    fn finish(self: Box<Self>, out: &mut Read, timed_out: bool) {
        out.environment = Some(match self.out {
            Some(e) if !timed_out => Ok(e),
            _ => Err(UnknownReason::Timeout),
        });
    }
}

/// Probes `scope` on `root` with no deadlines. For live use with deadlines, use
/// [`crate::Runtime`].
pub fn probe(root: &SystemRoot, scope: &ProbeScope) -> Snapshot {
    probe_with(root, scope, &ProbeOptions::unbounded())
}

/// Probes `scope` on `root` with `opts`.
pub fn probe_with(root: &SystemRoot, scope: &ProbeScope, opts: &ProbeOptions) -> Snapshot {
    probe_inner(root, scope, opts, None)
}

/// The probe itself; `previous` is the latest snapshot of the same context, when there is one.
pub(crate) fn probe_inner(
    root: &SystemRoot,
    scope: &ProbeScope,
    opts: &ProbeOptions,
    previous: Option<&Snapshot>,
) -> Snapshot {
    let now = root.now_ms();
    let source = match root {
        SystemRoot::Live => SnapshotSource::Live,
        SystemRoot::Fixture(f) => SnapshotSource::Fixture {
            name: f.name().to_string(),
        },
    };
    let device_layers = [
        LayerKind::Device,
        LayerKind::Transport,
        LayerKind::KernelDriver,
        LayerKind::Nodes,
        LayerKind::Mapping,
        LayerKind::Seat,
    ];
    let wants_devices = device_layers.iter().any(|l| scope.layers.includes(l))
        && !scope.device_classes.is_empty()
        && !scope.devices.is_empty();
    // On Windows, live or captured, the devices come from Raw Input and Plug and Play, not the Linux
    // readers.
    let captured = crate::windows::captured(root);
    let win = captured.is_some() || (cfg!(windows) && matches!(root, SystemRoot::Live));
    let mut tasks: Vec<Box<dyn Task<Read> + '_>> = vec![];
    if scope.layers.includes(&LayerKind::Environment) {
        tasks.push(Box::new(EnvironmentTask {
            root,
            now,
            out: None,
        }));
    }
    if wants_devices && !win {
        tasks.push(Box::new(SysfsTask { root, out: None }));
    }
    let mut read = Read::default();
    runtime::run(tasks, opts, &mut read);

    // The evdev layer, for the event and joystick nodes of the devices in scope only.
    let enumeration = read.enumeration.take();
    let mut dump = EvdevDump::default();
    if let Some(Ok(en)) = &enumeration
        && scope.layers.includes(&LayerKind::Nodes)
        && scope.fields.includes(&FieldGroup::Nodes)
    {
        match root {
            SystemRoot::Live => {
                // Capabilities need the node opened (two ioctls); access alone needs only access(2).
                let caps = scope.fields.includes(&FieldGroup::Capabilities);
                let mut todo = vec![];
                // A device the previous snapshot read, with the same id and node, keeps what was
                // read (a node is opened once, not on every re-probe).
                let prev = |id: &inputcaps_model::DeviceId, path: &str| {
                    previous?
                        .devices
                        .iter()
                        .find(|d| &d.id == id)?
                        .nodes
                        .iter()
                        .find(|n| n.path == path)
                        .filter(|n| !caps || n.capabilities.is_some())
                        .and_then(crate::assemble::reuse)
                };
                for (g, id) in crate::assemble::scoped_groups(en, scope) {
                    for inp in &g.inputs {
                        for n in &inp.nodes {
                            if let Some(d) = prev(&id, &n.path) {
                                dump.nodes.insert(n.path.clone(), d);
                            }
                        }
                        if let Some((path, axes, repeat)) = crate::assemble::evdev_request(inp)
                            && !dump.nodes.contains_key(&path)
                        {
                            if caps {
                                todo.push((path, axes, repeat));
                            } else {
                                todo.push((
                                    path.replacen("/event", "/access-only:event", 1),
                                    vec![],
                                    false,
                                ));
                            }
                        }
                        for n in inp.nodes.iter().filter(|n| n.kind == "js") {
                            if !dump.nodes.contains_key(&n.path) {
                                todo.push((n.path.clone(), vec![], false));
                            }
                        }
                    }
                }
                let task = EvdevTask {
                    todo,
                    hidden: root.dev_input_visible() == Some(false),
                    dump: EvdevDump::default(),
                };
                let mut r2 = Read::default();
                runtime::run(vec![Box::new(task) as Box<dyn Task<Read>>], opts, &mut r2);
                if let Some(Ok(d)) = r2.evdev {
                    dump.nodes.extend(d.nodes);
                }
            }
            SystemRoot::Fixture(_) => {
                if let Some((_, Some(bytes))) = root.captured_command(crate::evdev::CAPTURE_NAME)
                    && let Ok(d) = serde_json::from_slice::<EvdevDump>(&bytes)
                {
                    dump = d;
                }
            }
        }
    }
    let mut devices = match &enumeration {
        Some(Ok(en)) => {
            // Depth sources, each loaded only when the scope needs it.
            let ctx = crate::depth::Context {
                quirks: if (scope.layers.includes(&LayerKind::KernelDriver)
                    && scope.fields.includes(&FieldGroup::Driver))
                    || (scope.layers.includes(&LayerKind::Device)
                        && scope.fields.includes(&FieldGroup::Keyboard))
                {
                    crate::depth::quirks(root, opts)
                } else {
                    Default::default()
                },
                mappings: (scope.layers.includes(&LayerKind::Mapping)
                    && scope.fields.includes(&FieldGroup::Mapping))
                .then(|| crate::depth::mappings(root, opts)),
                layout: (scope.layers.includes(&LayerKind::Device)
                    && scope.fields.includes(&FieldGroup::Keyboard))
                .then(|| crate::depth::layout(root, now)),
            };
            crate::assemble::devices(root, en, scope, &dump, &ctx, now)
        }
        _ => vec![],
    };
    let win_read = match &captured {
        _ if !win || !wants_devices => None,
        Some(facts) => Some(crate::windows::captured_devices(facts, scope, now)),
        #[cfg(windows)]
        None => Some(crate::windows::live_devices(scope, now, opts)),
        #[cfg(not(windows))]
        None => None,
    };
    let win_availability = win_read.map(|(d, a)| {
        devices = d;
        a
    });

    // Stick drift: an opt-in, for pads only, on the live system.
    if let (Some(sample), SystemRoot::Live) = (opts.drift_sample, root)
        && scope.layers.includes(&LayerKind::Device)
    {
        crate::drift::read(&mut devices, sample, now);
    }
    // The remapper layer: running remappers from process names, shadows from the devices.
    let remapper_read = scope.layers.includes(&LayerKind::Remapper).then(|| {
        let sandboxed = read
            .environment
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|e| e.sandbox.known())
            .is_some_and(|sb| !matches!(sb, inputcaps_model::Sandbox::None));
        crate::remappers::presence(root, sandboxed, now)
    });
    if let Some(r) = &remapper_read {
        crate::remappers::link(
            &mut devices,
            r,
            scope.fields.includes(&FieldGroup::Shadows),
            now,
        );
    }
    let remapper_availability = match &remapper_read {
        Some(Ok(_)) => Availability::Read,
        Some(Err((reason, detail))) => Availability::Unknown {
            reason: *reason,
            detail: Some(detail.clone()),
        },
        None => Availability::Unknown {
            reason: UnknownReason::NotRequested,
            detail: None,
        },
    };
    let remappers = match remapper_read {
        Some(Ok(l)) => l,
        _ => vec![],
    };

    let env_availability = match &read.environment {
        Some(Err(reason)) => Availability::Unknown {
            reason: *reason,
            detail: None,
        },
        _ => Availability::Read,
    };
    let environment = read.environment.and_then(Result::ok);
    let device_availability = match &enumeration {
        _ if let Some(a) = &win_availability => a.clone(),
        Some(_) if matches!(root, SystemRoot::Live) && !cfg!(target_os = "linux") => {
            Availability::Unknown {
                reason: UnknownReason::NotImplemented,
                detail: Some("devices are read on Linux and Windows only so far".into()),
            }
        }
        Some(Ok(en)) if en.listed => Availability::Read,
        Some(Ok(_)) => Availability::Unknown {
            reason: if root.dev_input_visible() == Some(false) {
                UnknownReason::NotGranted
            } else {
                UnknownReason::ReadError
            },
            detail: Some("/sys/class/input could not be listed".into()),
        },
        Some(Err(r)) => Availability::Unknown {
            reason: *r,
            detail: None,
        },
        None => Availability::Unknown {
            reason: UnknownReason::NotRequested,
            detail: Some("no device class or device in scope".into()),
        },
    };
    let layers = LayerKind::ALL
        .iter()
        .filter(|l| scope.layers.includes(l))
        .map(|&layer| SystemLayer {
            layer,
            availability: match layer {
                LayerKind::Environment => env_availability.clone(),
                LayerKind::Remapper => remapper_availability.clone(),
                _ => device_availability.clone(),
            },
        })
        .collect();
    // Remotes: LIRC (files; the kernel-driver layer) and, only when the application opts in, CEC
    // (the transport layer).
    let lirc_layer = scope.layers.includes(&LayerKind::KernelDriver);
    let cec_layer = scope.layers.includes(&LayerKind::Transport);
    let remotes = ((lirc_layer || cec_layer) && scope.fields.includes(&FieldGroup::Remotes))
    .then(|| {
        let cec = if !cec_layer {
            Err((UnknownReason::NotRequested, "the transport layer isn't in scope".into()))
        } else if !opts.cec {
            Err((
                UnknownReason::NotRequested,
                "CEC is an opt-in (ProbeOptions::cec): it sends query messages on the bus".into(),
            ))
        } else {
            match root {
                SystemRoot::Live => {
                    let todo = crate::cec::nodes(root);
                    if todo.is_empty() {
                        Err(crate::cec::none())
                    } else {
                        let mut r = Read::default();
                        let task = CecTask {
                            root,
                            todo,
                            done: vec![],
                        };
                        runtime::run(vec![Box::new(task) as Box<dyn Task<Read>>], opts, &mut r);
                        r.cec
                            .unwrap_or(Err((UnknownReason::Timeout, "CEC didn't run".into())))
                    }
                }
                SystemRoot::Fixture(_) => match root.captured_command(crate::cec::CAPTURE_NAME) {
                    Some((_, Some(bytes))) => serde_json::from_slice::<crate::cec::CecDump>(&bytes)
                        .map_err(|e| (UnknownReason::ParseError, e.to_string())),
                    _ => Err((UnknownReason::NotExposed, "not captured".into())),
                },
            }
        };
        inputcaps_model::RemotesInfo {
            lirc: if lirc_layer {
                crate::remotes::lirc(root, now)
            } else {
                inputcaps_model::Value::unknown(
                    UnknownReason::NotRequested,
                    Some("the kernel-driver layer isn't in scope".to_string()),
                )
            },
            cec: match cec {
                Ok(d) => inputcaps_model::Value::measured(
                    d.adapters,
                    inputcaps_model::Provenance {
                        layer: LayerKind::Transport,
                        source: inputcaps_model::Source::api("cec", "CEC_ADAP_G_CAPS, CEC_ADAP_G_LOG_ADDRS, CEC_TRANSMIT (polls and queries)"),
                        read_at_ms: now,
                    },
                ),
                Err((reason, detail)) => inputcaps_model::Value::unknown(reason, Some(detail)),
            },
        }
    });
    let mut snap = Snapshot {
        schema_version: SCHEMA_VERSION.to_string(),
        library_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        generation: 0,
        taken_at_ms: now,
        source,
        scope: scope.clone(),
        redaction: RedactionPolicy::keep_all(),
        layers,
        environment,
        remappers,
        remotes,
        devices,
        findings: vec![],
    };
    // A snap's plugs and what each sandbox gap hides need the assembled devices.
    let snap_name = match root {
        SystemRoot::Live => std::env::var("SNAP_INSTANCE_NAME")
            .or_else(|_| std::env::var("SNAP_NAME"))
            .ok(),
        SystemRoot::Fixture(_) => None,
    };
    crate::sandbox::finish(&mut snap, snap_name.as_deref());

    // Diagnostics run on the full snapshot, before redaction (rules compare names and ids).
    if scope.fields.includes(&FieldGroup::Findings) {
        inputcaps_rules::analyze(&mut snap, &crate::depth::rules(root, opts));
    }
    // The Linux APIs' paths (SDL, evdev, the compositor); none of them exists on Windows,
    // where each device already has its Windows APIs' paths.
    if scope.fields.includes(&FieldGroup::Paths) && !win {
        inputcaps_rules::paths(&mut snap);
    }
    snap.redact(&opts.redaction.clone().unwrap_or_default());
    snap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_reads_nothing() {
        let s = probe(&SystemRoot::Live, &ProbeScope::nothing());
        assert!(s.layers.is_empty());
        assert!(s.environment.is_none());
        assert!(s.devices.is_empty());
    }

    #[test]
    fn environment_only() {
        let scope = ProbeScope::nothing().with_layer(LayerKind::Environment);
        let s = probe(&SystemRoot::Live, &scope);
        assert_eq!(s.layers.len(), 1);
        assert!(s.environment.is_some());
        assert_eq!(s.redaction, RedactionPolicy::default());
    }
}

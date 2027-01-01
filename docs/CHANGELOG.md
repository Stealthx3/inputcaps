# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

Windows ships as 1.2; the workspace says `1.2.0-dev` until it is prepared.

### Added

- Windows, first step ([docs/WINDOWS.md](WINDOWS.md)): the core, the `inputcaps` tool and
  `inputcaps.dll` build and run there, with no redistributable to install. Snapshots name Windows' build
  and whether the process is in an AppContainer.
- `inputcaps windows-facts [--source NAME]…`: what Raw Input, XInput and Windows.Gaming.Input each
  report, and whether GameInput's runtime is there. No input is read and nothing is sent to a device.
- Devices in snapshots on Windows (PLAN 7.4, part 1): Raw Input's interfaces grouped into one device
  per physical unit by Plug and Play's container id, with class, ids, bus name, transport and the
  container as a correlation key (the form the caps libraries share, in `docs/consumers.md`); a unit
  with several classes lists them in `other_classes`; a unit on a software bus is virtual; serials
  and Bluetooth addresses in `uniq`; failed calls make a device partial with their codes.
  `windows-facts` shows each interface's Plug and Play place.
- Input paths on Windows (PLAN 7.4, part 2): Raw Input for every device, and for a pad Windows.Gaming.Input
  and XInput (Xbox-style units), each saying whether it reaches the app and, where it can, which slot
  or controller. Windows.Gaming.Input is watched only until its own deadline (the new backend
  `GamingInput`, the C option `gaming_input_ms`); a pad not listed by then says `timeout`.
- `windows-facts --source gameinput` lists each copy of GameInput's runtime it finds (`runtimes`: in the
  system directory, the redistributable's folder, beside the app's executable, or loaded in the process) with the file's version. None
  is loaded for it.
- GameInput on Windows (PLAN 7.6): a pad's paths include `gameinput` when the app has loaded
  Microsoft's runtime or says that it brings it, and say why not otherwise. Options `gameinput` (`true`:
  InputCaps may load it; `false`: never asked; not set: only if loaded) and `gameinput_ms`;
  `ProbeOptions::gameinput` with `GameInputUse`, `Backend::GameInput`. The command-line tool never loads it.
- Windows: `inputcaps.dll` stays loaded from the first probe on, so unloading it while a thread still
  waits for Windows can't crash the app.
- Windows: asking Windows.Gaming.Input keeps COM's multithreaded apartment until the process ends. Without that,
  Windows unloaded libraries its own background work still used, and the process could crash when a pad was
  plugged in or out.
- The four-controller ceiling (PLAN 7.7): the finding `XINPUT_SLOTS_EXCEEDED` (warning) when more than
  four Xbox-style pads are connected.
- Double input on Windows (PLAN 7.7): the finding `SEVERAL_INPUT_APIS` (info) on a pad that reaches an
  app through both Raw Input and XInput, with how to read it once.
- Battery on Windows (PLAN 7.6, part 2): an Xbox-style pad's level from XInput, when it is the only
  such pad and one slot is connected; otherwise it says why not. `LOW_BATTERY` works with it.
- Device depth on Windows (PLAN 7.6, part 1): the driver service and its version (`DriverInfo.version`,
  schema 1.2), and a HID summary from the preparsed data Raw Input holds (no device opened).
- Hotplug on Windows (PLAN 7.5): `watch` and `inc_watch_new` re-probe when a device comes, goes or
  changes, heard through `WM_DEVICECHANGE` on a hidden window whose class belongs to the library's
  own module.
- Snapshot schema 1.2.0, additive: `windows` (distro family), `app_container` (sandbox), the unknown
  reason `no_session`, the virtual origin `software`, the correlation key `pnp_container`, a device's
  `other_classes` and the app APIs `raw_input`, `xinput` and `gaming_input`.
- CI for Linux and Windows, and `scripts/package-windows.ps1`, which packs and checks a Windows zip.
- `inputcaps capture` on Windows: what `windows-facts` reports, as a capture that replays on every
  system (`replay`, `SystemRoot::fixture`). Instance ids, container ids and unit hashes become numbers of
  that capture; serials, Bluetooth addresses, names a user can give a device, and the names of the
  computer, its domain and its user are replaced. The finished document is searched once more and left out,
  with a reason, if something is found.
- The examples in C, C++, Python and .NET build and run on Windows, and `scripts/gate-examples.ps1`
  checks them there against the zip. `inc_watch_fd` gives an event there, not something to `poll`.
- `inputcaps explain` reads right on Windows: it names buses other than Linux's (`vmbus`), prints a
  battery without device nodes, and says "not known" instead of "no" for a path that wasn't found out
  (a timeout, an API that wasn't asked), on Linux too.

### Fixed

- The docs named three snap plugs for telling a Bluetooth LE pad from a virtual one; `hardware-observe` next to
  `joystick` is enough.
- In a Flatpak, a node refused because the account isn't in its group could read as the sandbox's refusal: groups
  outside the sandbox all show as one id there, and that id counted as a match.
- A backend call that never returns no longer costs a thread with every probe: a context leaves at most four behind.
  A request whose caller has stopped waiting is skipped. On Windows the same limit holds for Windows.Gaming.Input.
- A failure inside the library no longer ends a watch in silence. The app gets an update with the old contents, marked
  `internal`, and the next change is looked at again. A watch that can't go on says so in its last update
  (`watch_ended` in the diff), and `inputcaps watch` ends with an error. Before, the app heard nothing more and one of
  the library's threads kept a processor core busy.
- A watch looks again at the latest 0.6 seconds after the first change, even if changes never stop coming (a device that
  keeps dropping out). It waited for a quiet moment until now.
- A replayed capture's `redacted-serial-1`, `container1` and numbered addresses (`00:00:5E:00:53:00`) are passed on as they are. They were hashed, so
  everybody's first unit got the same hash.
- The id of a replayed Bluetooth device shows the capture's number (`bluetooth-00-00-5e-00-53-00`) instead of its
  hash. Ids on a live system are the same as before.

### Changed

- Linux: the Windows work changes nothing in what is read or reported there.

## [1.1.2] - 2026-12-31

Fix release: Linux, only `inputcaps capture` and `inputcaps import`. Snapshot schema 1.1.0, unchanged. Release
notes in `docs/release-notes-1.1.2.md`.

### Fixed

- `inputcaps capture` could keep a USB device's serial: in the names udev makes from it
  (`/dev/input/by-id/…`), in `HID_UNIQ` and in a battery's `POWER_SUPPLY_SERIAL_NUMBER`. **Captures made with
  1.1.1 or earlier can hold one.** Serials are now numbered wherever they stand, maker and product stay
  readable, and each file is searched once more before it is written. `inputcaps import` refuses an earlier
  capture that holds one.
- A Bluetooth address in a capture was missed when a word ending in two hex digits stood before it
  (`Pad_AA:BB:…`).

## [1.1.1] - 2026-12-31

Fix release: Linux. Snapshot schema 1.1.0, unchanged. Release notes in `docs/release-notes-1.1.1.md`.

### Fixed

- Bluetooth devices that BlueZ carries over uhid (Bluetooth LE ones always, classic ones by default
  in recent BlueZ versions) were reported as virtual, with an id that changed on every reconnect.
  They are now physical Bluetooth devices with a stable id, the one they get through the kernel's own
  Bluetooth HID driver. Their saved ids change once. A program's uhid device stays virtual, a
  remapper's pad that claims Bluetooth included.
- The header and docs said that device names are masked by default. They are reported plain, and
  censoring them is the app's choice.

## [1.1.0] - 2026-12-30

Refinement release: Linux. Snapshot schema 1.1.0. Release notes in `docs/release-notes-1.1.md`.

### Licence

- InputCaps is now LGPL-2.1-or-later, like AudioCaps and DisplayCaps (was MIT OR Apache-2.0).
  `LICENSE` replaces `LICENSE-MIT` and `LICENSE-APACHE`; `deny.toml` takes the caps libraries'
  shared licence list, with Apache-2.0-only crates allowed by named exception only.

### Release path

- DisplayCaps' five release scripts, adapted for InputCaps (C-09): `scripts/build-portable.sh`
  (Ubuntu 24.04 container build), `package-release.sh` (tarball checked unpacked), `fuzz.sh`,
  `check-passive.sh` and `scan-history.sh`. CI on GitHub runs format, clippy, tests and the header
  check. `gate.sh` checks the provenance line of files from DisplayCaps as well as AudioCaps.

### Added

- `inc_version()`: the library's version at run time, without a context (refinement C-02).
- `library_version` at the top of every snapshot, the InputCaps version that made it (C-26).
- Unknown reason `internal`: the probe thread stopped or a backend panicked. A panic now fails that
  probe only, and a probe thread found stopped or stuck past its deadline is replaced on the next
  call, so one bad call no longer disables a context for good (C-28).
- The `soname` feature of `inputcaps-ffi`, on by default: a library that links the crate into its own
  cdylib turns it off so the soname isn't passed on to it; set on Linux targets only (C-01). The
  examples gate checks a dependent cdylib both ways.

### Changed

- A hint that names a fact the snapshot lacks says "unknown" instead of showing the raw placeholder,
  as in DisplayCaps; a pack test checks every placeholder is tested by its rule or listed as optional
  (C-19).
- Inside a Flatpak the OS comes from the host's `/run/host/os-release`, so the per-distribution hints
  apply (C-20); the sandbox gate checks it matches the host's.

- CEC physical addresses are 16-bit numbers in the snapshot (`physical_address`, adapters and
  devices), as in AudioCaps and DisplayCaps, instead of dotted text; the capture redactor's exception
  for the dotted form is gone (C-22). The lab-sim fixture's CEC dump carries numbers.
- A hardware-address `uniq` (a Bluetooth device's) is upper case before it is hashed or wrapped, as
  AudioCaps does, so the bundle can join a device across libraries; Bluetooth device ids change
  (C-17). The privacy notes in `docs/consumers.md` say what is collected and who censors it.

- A missing sandbox permission raises the shared `SANDBOX_PERMISSION_MISSING` (severity error) when a
  required permission is missing, as in AudioCaps and DisplayCaps; it replaces `SANDBOX_NO_INPUT_DEVICES`
  and `SANDBOX_NO_GAMEPADS`, whose cases move into its description (C-03). New facts
  `g.sandbox.fixes`, `g.sandbox.required_missing` and `g.sandbox.required_fixes`.
- A `/.flatpak-info` that exists but can't be read makes the sandbox unknown (`read_error`) instead of
  "not sandboxed" (C-07).

## [1.0.0] - 2026-12-18

First release: Linux. Tag `v1.0.0`. Known limits are in `docs/release-notes-1.0.md` (desktop-session
Flatpak runs follow in 1.0.x; the icereport attachment format is provisional).

### Added

- C ABI and packaging (phase 6): watches by callback thread or pollable fd (`inc_watch_*`, the first
  delivery the starting snapshot), the icereport attachment (`inc_snapshot_report_json`, always
  redacted, size-capped), the generated header (`scripts/gen-header.sh`, `include/inputcaps.h`).
- Consumer examples in C, C++, Python and .NET with `docs/consumers.md` (SDL3 notes for IceBreaker and
  IceFin Player); `scripts/gate-examples.sh`.
- Flatpak and Snap permission reporting: the devices each missing permission hides, `--device=all` for
  Flatpak before 1.15.6, snap plugs (`joystick`, `raw-input`) inferred from refused nodes; rule
  `SANDBOX_NO_GAMEPADS`. Templates in `packaging/`; `scripts/gate-sandbox.sh`.
- Without the udev database an absolute pointer with mouse buttons is a mouse and a pen device a tablet,
  as in udev; the drift sample drains each node until it would block.

- Diagnostics (phase 5), each naming its layer: the remapper layer (Steam Input, InputPlumber and lircd
  from process names) and shadows (Steam's virtual pad, InputPlumber's and other uinput pads linked to
  the pad they mirror, inferred with the reason); checks for duplicate input, an unmapped controller, a
  fallback driver, a grabbed device (inferred), a pad hidden by a remapper, a node without access, a
  slow link, low battery, an IR protocol off, CEC keys not forwarded, no input devices in the sandbox and
  stick drift; input paths per app API with their losses; `inputcaps explain`.
- Stick drift as an opt-in (`ProbeOptions::drift_sample`, `inputcaps probe --drift MS`): pads only.
- `inputcaps probe --class`; diagnostics rule packs load from `rules.d` directories and `--rule-dir`.
- `scripts/gate-diag.sh`, `scripts/sim/compare_diag.py`; simulator kinds (`dpad`, `dsshadow`) and options
  (`--drift`, `--battery`) for the scenarios.

- Remotes (phase 4): rc-core receivers (driver, keymap, available and enabled protocols, lirc node), the
  LIRC daemon (running, options, remotes from its configuration), and HDMI-CEC as an opt-in in
  AudioCaps' manner (configured adapters only, query messages only): addresses, devices on the bus,
  remote-control capability, pass-through and the rc device. `capture --cec` stores the CEC dump.
- rc protocol and LIRC configuration parsers, both fuzzed; `scripts/gate-remotes.sh`.

- Device depth (phase 3): a HID report descriptor summary (applications, report sizes, vendor pages),
  LEDs, the device's own battery, the USB polling interval, the keyboard layout (the system default,
  inferred) and analogue switches, a quirk pack matched by vendor and product (specific drivers, so
  `hid-generic` is reported as a fallback; 2.4 GHz dongles), and the SDL mapping: SDL 3's GUID and
  lookup over SDL 3.2.10's built-in database (bundled), system copies, `SDL_GAMECONTROLLERCONFIG(_FILE)`
  and the application's lines; mapped, unmapped or the kernel's default layout.
- HID descriptor and SDL mapping parsers, both fuzzed.
- Simulated Switch Pro (hid-nintendo) and 8BitDo (hid-generic) pads; `scripts/gate-depth.sh` and the
  SDL oracle.
- Enumeration (phase 2): every input device from sysfs and the udev database, grouped into physical
  devices (a DualSense's pad, motion sensor and touchpad are one device), classified, with transport,
  origin (uinput, uhid, Steam's virtual pad), driver, nodes and their roles, and stable ids.
- The evdev layer: axis ranges and key repeat read from event nodes (read-only; nothing read or
  written), node access, and its capture dump (`commands/evdev.json`).
- Hotplug: `Runtime::watch` and `inputcaps watch`.
- The phase 2 gate (`scripts/gate-enum.sh`) and the strace passive check (`scripts/sim/check-passive.py`).

- The plan (2nd edition), decision log and usage plan.
- Repository scaffold: README, licences and notice, standards, devkit 1.1.0 pin, lab configuration.
- Cargo workspace with six crates (model, parse, backends, rules, ffi, cli) and the input data model
  with JSON schema v1: devices, nodes, shadows, input paths, layers, findings.
- Generic code copied from AudioCaps (core values and redaction, the system root, the probe
  runtime, sandbox and environment readers, the rule engine, capture and redaction tooling, the C
  ABI pattern), each file naming its source.
- `inputcaps capture`: passive captures of input devices; serials, addresses and path names
  redacted.
- Simulated devices for the lab (`scripts/sim/simdev.py`: Xbox and Steam pads, a DualSense bound by
  hid-playstation, a keyboard and a mouse) and the lab fixtures `lab-base` and `lab-sim`.

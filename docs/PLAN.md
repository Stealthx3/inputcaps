# InputCaps — Plan to Linux 1.0 (2nd edition)

InputCaps is the third caps library. It reports which input devices are present, what each can
really do, and where input is lost, duplicated or relabelled on its way to the app. It observes and
explains; it never remaps, grabs or creates devices.

**About this edition.** The first edition (27 November) was written outside this machine and never
exported. This edition rebuilds it from the suite's master plan (Chapter 3's InputCaps entry,
Chapter 6's Phase 3b, 3d and WS5, Chapter 8's risks), the session brief's binding decisions, and
DisplayCaps' plan and repository as the pattern. The master plan wins wherever it differs from the
first edition. Markers:

- **[reconstructed]**: a guess at what the first edition said.
- **[assumption]**: a choice made here under the owner's standing delegation ("no approval
  questions", 16 December), logged in `docs/DECISIONS.md` with the owner's veto open.
- Unmarked: binding, from the master plan or the brief.

Binding decisions are listed in `docs/DECISIONS.md`. This file is also the roadmap: phase tasks are
checkboxes, ticked in the same commit as the work.

## 1. Scope for 1.0 (Linux)

Device classes (master plan, Chapter 3):

- **Gamepads and controllers** on USB, Bluetooth and 2.4 GHz dongles: identity, driver, mapping,
  rumble, motion sensors, touchpad, LEDs and battery.
- **IR remotes** (rc-core and LIRC) and **HDMI-CEC remotes**, reusing AudioCaps' CEC approach.
- **Keyboards and mice:** identity, layout, key repeat, polling rate (latency) and analogue switches.
  Never key contents.
- **Touchscreens and touchpads:** capabilities only. **Wheels and sticks:** as generic joysticks.

**Diagnostics** (each names the layer at fault): duplicate input (Steam's virtual pad and the
physical pad both seen; IceBreaker's headline check), no access through the sandbox, an unmapped
controller, a fallback kernel driver, a grabbed device, a device hidden by InputPlumber or Steam,
stick drift, a slow link, low battery, an IR protocol switched off, CEC keys not forwarded.
(The Windows-only checks, the four-controller ceiling and background input loss, come in WS5.)

**Out of scope for 1.0:** remapping, virtual devices, writing to any device (rumble, LEDs, IR
protocols, CEC), Bluetooth pairing, macOS, Windows (WS5, 1.2; 1.1.0 was the refinement release).

## 2. Principles

Carried from AudioCaps and DisplayCaps:

1. **Information on demand.** Probe only the scope the app asks for.
2. **The app decides.** Opt-in reads (CEC, hidraw, a drift sample) run only when the app calls them.
3. **Passive by default.** Never `EVIOCGRAB`, never write an event, never play a force-feedback
   effect, never set an LED, never change an rc protocol or a CEC setting, never read the event
   stream of a keyboard or mouse. Capabilities come from sysfs, udev and read-only ioctls
   (`EVIOCGID`, `EVIOCGNAME`, `EVIOCGBIT`, `EVIOCGABS`, `EVIOCGPROP`, `EVIOCGREP`).
   *[assumption]* Opening `/dev/input/event*` read-only for those ioctls counts as passive;
   anything that reads events is an opt-in and never applies to a keyboard or mouse.
4. **Recommend, never act.** Findings say what to change; the app or the user changes it.
5. **Unknown with a reason, never a guess.** A layer that can't be read (sandbox, permission) is
   `unknown` with the reason and, where known, the permission that would open it.
6. **In-process in Flatpak and Snap.** No daemon, no host helper.

## 3. Architecture

The same shape as AudioCaps and DisplayCaps, from a copy of AudioCaps' generic code (no shared crate).

| Crate | Holds |
| --- | --- |
| `inputcaps-model` | Devices, input paths, layers, findings, scope, snapshot, schema v1 (copied core types) |
| `inputcaps-parse` | evdev capability bits, HID report descriptors, the SDL mapping database parser, rc-core protocol names, LIRC config, CEC messages (copied from AudioCaps), `os-release`, USB and Bluetooth ids |
| `inputcaps-backends` | `SystemRoot` (copied), sysfs and udev enumeration, the thin evdev layer, hidraw (opt-in), power_supply, rc-core and LIRC, CEC (opt-in), sandbox and portal detection, Steam and InputPlumber detection, hotplug watch |
| `inputcaps-rules` | The copied rule and quirk engine; the diagnostics rule pack |
| `inputcaps-ffi` | The C ABI, prefix `inc_`, `libinputcaps.so.1`, `inputcaps.h` from cbindgen |
| `inputcaps-cli` | `inputcaps` (probe, report, capture, explain), copied capture and redaction |

**Input paths.** The unit of a report is a path from a physical device to the app, layer by layer:

```
device (USB/BT/dongle/IR/CEC) → transport → kernel driver (hid-*, xpad, rc-*, cec)
→ evdev node(s) → mapping (SDL database, kernel default) → remappers (Steam Input,
InputPlumber, uinput) → seat and permissions (logind, udev uaccess) → sandbox
(Flatpak --device, Snap interfaces) → the app's library (SDL, evdev, browser)
```

Each layer reports what it passes on and what it loses; findings attach to the layer at fault. One
physical pad that yields several evdev nodes (DualSense: pad, motion, touchpad) is one device with
several nodes; a Steam or InputPlumber virtual pad is a separate device linked to the physical one as
its *shadow*, which is how duplicate input is found.

**Names kept distinct** so AudioCaps, DisplayCaps and InputCaps load in one process (IceCaps):
C prefix `inc_` *[assumption: `ic_` would read as IceCaps]*, soname `libinputcaps.so.1`, header
`inputcaps.h`, schema id `inputcaps-snapshot-v1`, data paths `/usr/share/inputcaps/`,
`/etc/inputcaps/`. A symbol check in CI proves the library exports only `inc_` symbols.

**The SDL mapping database.** InputCaps parses `gamecontrollerdb.txt` lines (SDL 2 and SDL 3
forms) to say whether a pad is mapped and how. *[assumption]* It reads the database from, in order:
the app (`inc_context_add_mappings`), `SDL_GAMECONTROLLERCONFIG`, a system copy if present, and a
pinned bundled snapshot of the community database (zlib licence, with its notice). It never fetches
from the network.

**Licence.** LGPL-2.1-or-later, like AudioCaps and DisplayCaps (owner, 30 Dec 2026). Until then
InputCaps was MIT OR Apache-2.0, with the copied AudioCaps files relicensed by their sole copyright
holder (18 Dec, sitting-queue row 42, route b). Each copied file keeps a provenance header naming
its source and commit.

## 4. Lab

Every device is simulated; no physical hardware (binding). The guest needs kernel modules, so it is
a VM (VM Lab Standard v1.4), `lab-inputcaps-main`, disks in the `VMDisks` pool, through devkit's
`scripts/lab.sh`. Base: `lab-base-debian13.qcow2` until icesuite-lab's Rust base image exists.

| Class | Simulated by | Real code exercised |
| --- | --- | --- |
| Gamepads (Xbox, DualSense, DualShock 4, Switch Pro, 8BitDo, Steam Deck controls) | `uhid` with real HID report descriptors and feature-report answers | the kernel's own drivers (`hid-playstation`, `hid-nintendo`, `hid-microsoft`, `hid-steam`, …), battery via power_supply |
| Xbox 360-class pads, keyboards, mice, touchpads, touchscreens, wheels | `uinput` with the real ids and capability bits | evdev, udev rules, libinput's view |
| Steam's virtual pad, InputPlumber's virtual devices | `uinput` with their ids (`28de:11ff`, InputPlumber's) | the duplicate and hidden-device checks |
| IR remotes | `rc-loopback` (rc-core); `lircd` on the loopback device | protocols, keymaps, LIRC |
| CEC remotes | `vivid` CEC adapters | `/dev/cec*`, key forwarding |
| Sandbox | Flatpak and Snap runs in the guest, as DisplayCaps' sandbox gate | permission reporting |

*[assumption]* The device guest (layer 4, USB gadgets over usbredir) is icesuite-lab's, after its
two-day spike; InputCaps uses it if it is ready but no 1.0 gate depends on it. Device profiles live
in this repository first, as plain files, and move to icesuite-lab's `profiles/input` when the kit
takes them (through the coordinating session).

**What the lab can't show** (Chapter 8's simulated-hardware risk): Bluetooth pairing and link
quality, real input latency, real stick drift, a real TV's CEC behaviour. Each is documented as a
limit; tester *Copy report* fixtures from IceFin Player's beta become regression fixtures when they
arrive, redacted under the PII standard.

## 5. Phases (Linux)

Six gated phases [reconstructed: Chapter 3 lists scaffold, enumeration, device depth, remotes,
diagnostics, packaging and consumers; Chapter 6 lists the same work from enumeration and names the C
ABI and Flatpak permission reporting, which are Phase 6 here]. Each phase runs on its own branch
(`feat/phase-N-<topic>`), meets its exit tests in the lab, goes to the coordinating session for
review and local merge, and stops at its gate, which is the owner's.

The quality bar at every gate: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`,
`cargo deny check`, fuzz targets building for every parser, `icesuite pii` clean.

### Phase 1 — Scaffold and copied foundation

Goal: a workspace that builds and tests in the lab, with AudioCaps' generic code copied and renamed.

- [x] **1.1** Adopt the standards: repo layout, devkit 1.1.0 pin (`.icesuite.json`), progress page, VM lab, usage plan, journal, PII config; vendor the standards under `docs/standards/`
- [x] **1.2** Cargo workspace with six crates, pinned toolchain, rustfmt and clippy, SPDX headers (`MIT OR Apache-2.0` then; `LGPL-2.1-or-later` since 30 Dec), `deny.toml`
- [x] **1.3** Copy AudioCaps' generic code (core types, `SystemRoot`, capture, redaction, runtime, sandbox and environment, rule engine, CEC parsing, C ABI pattern) with provenance headers, renamed for InputCaps, with its tests (the quirk loader comes with 3.6)
- [x] **1.4** Data model: devices, nodes, input paths, layers, shadows, findings; JSON schema v1
- [x] **1.5** Capture tool `inputcaps capture`: passive, read-only; Bluetooth addresses, serials, uniq strings and names redacted (path names too)
- [x] **1.6** Lab guest `lab-inputcaps-main` with `uhid`, `uinput`, `rc-loopback` and `vivid`; first simulated devices (Xbox and Steam pads, a DualSense bound by hid-playstation, a keyboard, a mouse); captures of it (`lab-base`, `lab-sim`)
- [x] **1.7** Gate: copied code passes its tests; the probe of the empty and the simulated guest are captured; quality bar clean; history clean

Exit tests: `scripts/gate.sh` passes in the guest; `strace` of `inputcaps capture` shows no `EVIOCGRAB`, no write to any device node, no event read.

### Phase 2 — Enumeration

Goal: every input device in scope is found and identified, with its nodes and transport.

- [x] **2.1** sysfs and udev enumeration: input devices, their evdev, joystick and hidraw nodes, parents (USB, Bluetooth, i2c, virtual), ids, udev tags (`ID_INPUT_*`, `uaccess`)
- [x] **2.2** The thin evdev layer: read-only ioctls for ids, name, phys, uniq, capability bits, properties, abs info, repeat
- [x] **2.3** Device grouping: several nodes of one physical device become one device; virtual devices (uinput) marked as such
- [x] **2.4** Classification: gamepad, keyboard, mouse, touchpad, touchscreen, joystick, remote, sensor, with the evidence for each
- [x] **2.5** Hotplug watch (udev monitor), events by callback or pollable fd as in AudioCaps
- [x] **2.6** Gate: on the lab's simulated set, every device found, grouped and classified as `libinput list-devices` and `evtest` would describe it; hotplug of a pad seen within one second (`scripts/gate-enum.sh`: 80 checks, 0 failures; hotplug 345–377 ms)

### Phase 3 — Device depth

Goal: what each device can really do.

- [x] **3.1** HID report descriptor parser (from sysfs `report_descriptor`), fuzzed
- [x] **3.2** SDL mapping database parser and lookup by GUID (SDL 2 and SDL 3 GUID forms); mapped, unmapped, mapped by the kernel's default
- [x] **3.3** Controllers: driver in use and whether it is the specific or a fallback driver (`hid-generic`), rumble (FF bits), motion sensor node, touchpad node, LEDs (sysfs leds), battery (power_supply)
- [x] **3.4** Keyboards and mice: layout (from the session, read-only), repeat, USB polling interval, analogue-switch keyboards by id quirk; never key contents
- [x] **3.5** Touchscreens, touchpads, wheels and sticks: capabilities only
- [x] **3.6** Quirk pack: per-id facts the kernel doesn't expose
- [x] **3.7** Gate: for each simulated pad family, driver, rumble, motion, touchpad, LEDs and battery match what the kernel driver exposes; the mapping answer matches SDL's own for the same GUID and database

### Phase 4 — Remotes (IR and CEC)

Goal: IR and CEC remotes found, with what they can deliver.

- [x] **4.1** rc-core: devices, enabled and available protocols, keymaps, the lirc node
- [x] **4.2** LIRC: a running `lircd`, its config and remotes (read-only)
- [x] **4.3** CEC (opt-in): adapters, logical and physical addresses, remote-control pass-through state, the TV's vendor; copied from AudioCaps' approach, never transmitting a message beyond what AudioCaps already allows
- [x] **4.4** Gate: on `rc-loopback`, protocols and keymaps match `ir-keytable`; on `vivid`, adapters and addresses match `cec-ctl`; CEC runs only when the app asks

### Phase 5 — Diagnostics, layer by layer

Goal: every Chapter 3 Linux check, each naming its layer.

- [x] **5.1** Shadows: Steam's virtual pad, InputPlumber's devices and other uinput pads linked to the physical device they mirror
- [x] **5.2** Checks: duplicate input, unmapped controller, fallback driver, grabbed device (from the kernel's view, without grabbing), hidden by InputPlumber or Steam, slow link, low battery, IR protocol off, CEC keys not forwarded, no access through the sandbox
- [x] **5.3** Stick drift (opt-in): rest position against flat and fuzz from `EVIOCGABS`, and an optional short sample of a pad's axes only
- [x] **5.4** Explain output: `inputcaps explain` and a report section per path
- [x] **5.5** Gate: each check fires in its lab scenario and stays silent in the clean one (the IceBreaker duplicate-input scenario among them)

### Phase 6 — C ABI, Flatpak permission reporting, packaging and consumers

Goal: a releasable 1.0.

- [x] **6.1** C ABI with cbindgen header (`inc_`), events by callback or pollable fd, the icereport attachment (a redacted report an app can attach to an icereport bug report)
- [x] **6.2** Flatpak and Snap permission reporting: what the sandbox hides and the permission that would show it (`--device=input`, `--device=all`, Snap's `joystick` and `raw-input`)
- [x] **6.3** Consumer guide and examples in C, C++, Python and .NET; SDL3 mapping notes for IceBreaker and IceFin Player
- [x] **6.4** Flatpak and Snap templates
- [x] **6.5** Gate: examples give identical output; sandbox release gate (Flatpak on GNOME, Plasma and Sway; strict Snap on Ubuntu); symbol check; release notes drafted (the tag is the owner's) — examples, symbol check, release notes, Flatpak (headless Debian) and strict Snap done; owner accepted the 1.0 gate on 2026-12-18 with the GNOME, Plasma and Sway Flatpak runs moved to a 1.0.x follow-up

## 6. Windows (WS5, weeks 8–9, 1.2 around 22 January)

Three phases [reconstructed]. The detail and what works so far are in [`WINDOWS.md`](WINDOWS.md):

- **W1 Backends:** GameInput, Windows.Gaming.Input, XInput and Raw Input, each queryable; no
  primary backend (binding).
- **W2 Checks:** Steam Input detection, the four-controller ceiling, background input loss.
- **W3 Simulation and packaging:** in the Windows 11 dev guest (sitting-queue item 15).

Open research (binding): the GameInput redistributable's licence terms; simulating pads on Windows.
*[assumption]* The lead option for simulation is icesuite-lab's device guest (real USB HID gadgets
over usbredir reach a Windows guest as real USB devices).

### Phase 7 — Windows (WS5, release 1.2)

- [x] **7.1** Builds on Windows: Linux readers kept to Linux, Linux paths never read elsewhere, schema 1.2 (`windows`, `app_container`), the environment, a Windows CI job
- [x] **7.2** What each API reports as facts, each queryable, none primary: Raw Input, XInput, Windows.Gaming.Input, and whether GameInput's runtime is there (`inputcaps windows-facts`)
- [x] **7.3** The tool runs by itself from Command Prompt and PowerShell; a checked zip (`scripts/package-windows.ps1`)
- [x] **7.4** Devices in snapshots, grouped by physical unit, with their paths per API (part 1: Raw Input's devices by Plug and Play container; part 2: a path per Windows API)
- [x] **7.5** Hotplug watch on Windows, by callback or event handle (`WM_DEVICECHANGE` on a hidden window)
- [x] **7.6** Device depth: descriptors, driver, battery and link where Windows says so; GameInput's devices when an app brings the runtime — done; a pad seen through a real GameInput runtime of version 3 or later is on the owner's hardware list
- [ ] **7.7** Checks: Steam Input (owner's hardware), the four-controller ceiling (`XINPUT_SLOTS_EXCEEDED`), double input (`SEVERAL_INPUT_APIS`). Background input loss became a table for apps in `docs/consumers.md` instead of a finding (31 Dec), with Windows.Gaming.Input measured and XInput left for the owner's hardware. Its gate also runs the HID summary (7.6) once on a real HID collection: a usbredir pad in the Windows guest (passed 31 Dec). Left: Steam Input
- [x] **7.8** Simulated controllers in the Windows 11 dev guest; capture on Windows; consumer docs and examples — a capture from Windows 11 is the fixture `windows-11-pad`
- [ ] **7.9** Gate: each simulated pad is described as Windows' own tools do, each check fires in its scenario and stays silent in the clean one; release notes drafted (the tag is the owner's) — both simulated pads agree with Windows' own tools (31 Dec) and the notes are drafted. Left: the two new findings on a pad that speaks XInput

## 7. Schedule

Start: 17 December, three days after the master plan's week-4 start, because the plan was not on
disk. Target from the master plan: **1.0 around 8 January**.

| Phase | Work | Gate ready |
| --- | --- | --- |
| 1 Scaffold | 18–20 Dec | 20 Dec |
| 2 Enumeration | 21–23 Dec | 23 Dec |
| 3 Device depth | 23–28 Dec | 28 Dec |
| 4 Remotes | 28–30 Dec | 30 Dec |
| 5 Diagnostics | 30 Dec – 4 Jan | 4 Jan |
| 6 C ABI and packaging | 4–7 Jan | 7 Jan |

**Does 8 January hold?** The work fits: AudioCaps' nine phases took seven days and DisplayCaps'
about two weeks with pauses. **The gates don't**, at two sittings a week over the holidays: six
gates that each wait for the next sitting put 1.0 around **15 January** *[assumption]*. What brings
it back, parked for the owner (phase gates are the owner's):

1. **Batch the gates:** 2+3 together and 4+5 together, four decisions instead of six; or
2. **Stacked branches:** the next phase starts on its own branch while the previous gate waits;
   merges still follow gate order, and a gate finding is fixed on both branches.

Recommended: both. With either, 8 January holds at medium confidence; with neither, plan on
15 January. Two more risks to the date: icesuite-lab's guest limit (3 IceSuite guests at once,
shared with DisplayCaps, IceTheme and others) and the Phase 6 sandbox gate, which needs several
desktop guests.

## 8. Risks (from Chapter 8, for InputCaps)

| Risk | Sign | Response |
| --- | --- | --- |
| The API doesn't fit its first consumers (IceBreaker's input modes, IceFin Player's controller layer) | Rework in Phase 4a | Their current code is the reference: examples mirror what the 2.0s need; the duplicate-input check is built from IceBreaker's case |
| Copies of AudioCaps' code drift apart | A fix in one copy only | Provenance headers name the source commit; the weekly audit compares the copies; a fix found here is reported to the coordinating session for the other copies |
| Simulated hardware passes where real hardware fails | Testers report what the lab called fixed | Profiles from real public descriptors; limits documented; each beta finding becomes a profile or scenario |
| Gates wait on sittings | Phases finish but don't merge | Section 7's batching and stacked branches |
| Kernel driver behaviour differs by kernel version | A check fires on one kernel only | Quirks keyed by kernel version; the lab guest's kernel recorded in every capture |
| Licence of the copied LGPL code | 18 Dec | Relicensed MIT OR Apache-2.0 by the sole holder (owner, route b); done |

## 9. What needs the owner

- Creating `Stealthx3/inputcaps` on GitHub (recommendation: public, created empty, when convenient).
- The gate pacing in section 7.
- Each phase gate; the 1.0 tag and release.

## Open items

- Move device profiles to icesuite-lab's kit once it takes input profiles.
- Whether hidraw reads (for battery and features a driver hides) stay opt-in only or are dropped.
- The schema shape icereport expects for an attached caps report (agree with icereport's session through the coordinating session).

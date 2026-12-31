<!-- SPDX-License-Identifier: LGPL-2.1-or-later -->
# Release 1.2.0 (Linux and Windows): the gate

Status, 31 December 2026: **not ready.** Windows phases 7.1 to 7.5 are merged (the tool, the facts,
devices in snapshots with their paths per API, the watch); 7.6 to 7.9 remain. Nothing for 1.2 is
tagged or released. The tag and the release are the owner's, through the coordinating session.

Previous release: 1.1.0 (Linux), published 2026-12-30 as
[`v1.1.0`](https://github.com/Stealthx3/inputcaps/releases/tag/v1.1.0).

## What ships

| File | Contents |
| --- | --- |
| `inputcaps-1.2.0-linux-x86_64.tar.gz` (+ `.sha256`) | As 1.1.0: `libinputcaps.so.1`, `inputcaps.h`, the `inputcaps` tool, the schema, the packs, docs and examples. Built by `scripts/build-portable.sh` and checked by `scripts/package-release.sh` |
| `inputcaps-1.2.0-windows-x86_64.zip` (+ `.sha256`) | `inputcaps.exe`, `inputcaps.dll`, `inputcaps.lib`, `inputcaps.h`, the schema, `WINDOWS.md`, the changelog, licence and notice. The C runtime is linked in, so nothing needs installing. Built and checked by `scripts/package-windows.ps1 -Release` |

The Windows binaries aren't code-signed, so SmartScreen may ask before the first run (an open
question for the owner, below).

## What is left before the gate, and what can show it

Where each piece can be proved:

- **Runner**: GitHub's Windows runner, in CI on every push. It has a signed-in desktop (so Raw
  Input lists devices) but only Hyper-V's synthetic keyboard and mouse, no controller.
- **Windows guest**: the Windows 11 lab guest, through the shared slot. Today only over SSH, in
  session 0, where Raw Input lists nothing and broadcasts don't arrive; with a signed-in desktop
  (the auto sign-in is waiting for the owner in DisplayCaps' session) it can host simulated pads.
- **Linux guest**: `lab-inputcaps-main`, through the shared slot: the Linux gates, and the
  Windows-target type check (`clippy --target x86_64-pc-windows-msvc`).
- **Owner's hardware**: real controllers on a real PC (`testing/HARDWARE-CHECKS.md` in the
  planning folder).

| Task | What it needs | Runner | Windows guest | Owner's hardware |
| --- | --- | --- | --- | --- |
| **7.6 Driver** | The function driver's service and version per unit (Configuration Manager, read only) | Proves it for Hyper-V's keyboard and mouse | QEMU's USB tablet and keyboard | A pad on `xusb22`, `HidUsb`, a vendor driver |
| **7.6 HID descriptor summary** | `HidP_GetCaps` from a HID collection opened with no access rights (attributes only; nothing read or written) | Hyper-V's mouse collection | QEMU's USB tablet | Pads (usages, buttons, axes) |
| **7.6 Battery** | XInput's battery (in the facts already) into the device; Bluetooth LE battery service | — | — | Wireless Xbox pad; a Bluetooth pad |
| **7.6 Link** | USB speed and polling interval: Windows exposes neither without talking to the hub, so these say `not_exposed` | Unit test | — | — |
| **7.6 GameInput's devices** | Loading GameInput when an app has brought it. **Owner:** whether loading it is allowed (it may start its service), and the redistributable's licence terms | — | With the owner's yes | A pad seen through GameInput |
| **7.7 Double input** | An `IG_` unit read through Raw Input and XInput: a finding naming both APIs | Rule test on made-up facts | A simulated XInput pad | An Xbox pad |
| **7.7 Four-controller ceiling** | More Xbox-style units than XInput's four slots: a finding | Rule test | Five simulated pads | Five pads |
| **7.7 Steam Input** | How Steam's virtual pad and the hidden real one look in each API, without looking into Steam's process | — | Steam installed in the guest (**owner's yes**) | A pad with Steam's Big Picture running |
| **7.7 Background input loss** | Windows.Gaming.Input and GameInput read neutral when the app isn't in front; Raw Input without `RIDEV_INPUTSINK` too: a loss on those paths, naming the API, not a device | Rule and path tests | — | — |
| **7.8 Simulated pads** | Controllers the guest's Windows sees as real. Options: USB HID gadgets from icesuite-lab's device guest over usbredir (no driver to install), or a virtual-bus driver such as ViGEmBus (**owner's yes** to install a driver) | — | Needs one of the two | — |
| **7.8 Capture on Windows** | `inputcaps capture` writes the facts and Plug and Play places as a fixture that replays on every OS, redacted as Linux captures are | Captures the runner | Captures the guest | One capture per hardware check |
| **7.8 Examples on Windows** | The C example built with MSVC against the zip and run; Python with `ctypes`; .NET | All of it | — | — |
| **7.9 Oracles** | Each simulated pad described as Windows' own tools describe it: `Get-PnpDevice` and its properties, the Game Controllers panel's list, XInput's slots | Hyper-V devices against `Get-PnpDevice` | Every simulated pad | Every hardware check |
| **7.9 Release notes** | `docs/release-notes-1.2.md` | — | — | — |

## Questions for the owner

1. **GameInput**: may InputCaps load GameInput when an app has brought it (it may start the
   GameInput service), and may an app ship the redistributable with InputCaps' guidance?
2. **Simulated pads in the guest**: usbredir gadgets from icesuite-lab (preferred: nothing installed
   in Windows), or a virtual-bus driver installed in the guest?
3. **Steam in the guest** for the Steam Input check, or that check on the owner's hardware only?
4. **Code signing** for the Windows zip, or unsigned with the SmartScreen note?
5. **The guest's auto sign-in** (asked in DisplayCaps' session): needed for any live Raw Input
   reading or watch event in the guest.

## Release gate

| Check | Where | Status |
| --- | --- | --- |
| Phase 7 tasks 7.1–7.9 met (`docs/PLAN.md`) | — | 5 of 9 |
| `scripts/gate.sh` (fmt, clippy, tests, cargo-deny and the fuzz workspace's, fuzz build, SPDX and provenance) | Linux guest | passes on `main` |
| `clippy --target x86_64-pc-windows-msvc --workspace --all-targets -D warnings` | Linux guest | passes on `main` |
| CI: Linux job; Windows job (fmt, clippy, tests, both release builds, the checked zip, the live probe on the runner's desktop) | Runner | green on `main` |
| `scripts/gate-examples.sh`, `gate-diag.sh`, `gate-enum.sh`, `gate-depth.sh`, `gate-remotes.sh` (Linux unchanged by Windows) | Linux guest | to rerun on the release commit |
| `scripts/gate-sandbox.sh`: Flatpak and strict snap | Linux guests | to rerun on the release commit |
| `scripts/package-release.sh` (Linux tarball) and `scripts/package-windows.ps1 -Release` (Windows zip) | Linux guest; runner | to run on the release commit |
| Windows oracles (7.9) for every simulated pad | Windows guest | not started |
| Owner's hardware checks in `testing/HARDWARE-CHECKS.md` | Owner | three listed (a ViGEm pad, an Xbox 360 wireless receiver with two pads, a renamed Bluetooth pad) |
| PII scan of the tree and history; `scripts/scan-history.sh` | Host | clean |

## Steps to cut the release

1. A version PR: crates at 1.2.0 (from `1.2.0-dev`), schema 1.2.0 as is, `CHANGELOG` `[1.2.0]`,
   `docs/release-notes-1.2.md`, this file's status.
2. The coordinating session merges it and, on the owner's yes, tags `v1.2.0` and pushes the tag.
3. The Linux tarball is rebuilt from the tag in the lab, and the Windows zip by the tag's CI run
   (`-Release`); both with their `.sha256`, attached to the GitHub release with the notes. Published
   by the coordinating session.

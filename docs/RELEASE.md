<!-- SPDX-License-Identifier: LGPL-2.1-or-later -->
# Release 1.2.0 (Linux and Windows): the gate

Status, 31 December 2026: **not ready.** 7.1 to 7.6 are merged, and 7.7 except Steam Input,
which needs the owner's hardware. 7.8 is done. Of 7.9, the notes are drafted
([release-notes-1.2.md](release-notes-1.2.md)) and Windows' own tools agree about both simulated pads; the two
new findings haven't fired on a pad yet, because no simulated one speaks XInput. The short version for the owner is
[WINDOWS-GATE.md](WINDOWS-GATE.md). Nothing for 1.2 is
tagged or released. The tag and the release are the owner's, through the coordinating session.

Previous releases (Linux):

- [x] 1.1.2, published 2026-12-31 as
  [`v1.1.2`](https://github.com/Stealthx3/inputcaps/releases/tag/v1.1.2) (tag on `46a0746`, on
  `release/1.1.x`; the tarball's SHA-256 is
  `6b71029c6e66d43fb4938d6f1fcbb41207407041d3c787f867df04c2403660c9`). Its fixes are on `main` too.
- [x] 1.1.1, published 2026-12-31 as
  [`v1.1.1`](https://github.com/Stealthx3/inputcaps/releases/tag/v1.1.1) (tag on `3834794`, on
  `release/1.1.x`; the tarball's SHA-256 is
  `04a3bbed4b63731cbd48592b93bbfcca9725d1c8af69e7fbf5cd8e684ed3980f`). Its fix is on `main` too.
- [x] 1.1.0, published 2026-12-30 as
  [`v1.1.0`](https://github.com/Stealthx3/inputcaps/releases/tag/v1.1.0).

## What ships

| File | Contents |
| --- | --- |
| `inputcaps-1.2.0-linux-x86_64.tar.gz` (+ `.sha256`) | As 1.1.0: `libinputcaps.so.1`, `inputcaps.h`, the `inputcaps` tool, the schema, the packs, docs and examples. Built by `scripts/build-portable.sh` and checked by `scripts/package-release.sh` |
| `inputcaps-1.2.0-windows-x86_64.zip` (+ `.sha256`) | `inputcaps.exe`, `inputcaps.dll`, `inputcaps.lib`, `inputcaps.h`, the schema, `WINDOWS.md`, the changelog, licence and notice. The C runtime is linked in, so nothing needs installing. Built and checked by `scripts/package-windows.ps1 -Release` |

The Windows binaries aren't code-signed, so SmartScreen may ask before the first run; they stay
unsigned until the suite has a certificate.

## What is left before the gate, and what can show it

Where each piece can be proved:

- **Runner**: GitHub's Windows runner, in CI on every push. It has a signed-in desktop (so Raw
  Input lists devices) but only Hyper-V's synthetic keyboard and mouse, no controller.
- **Windows guest**: the Windows 11 lab guest, through the shared slot, with a signed-in
  desktop since 31 Dec 2026 (`win desktop` in icesuite-lab). SSH alone is session 0, where Raw Input lists
  nothing and broadcasts don't arrive. Simulated USB pads reach it over usbredir.
- **Linux guest**: `lab-inputcaps-main`, through the shared slot: the Linux gates, and the
  Windows-target type check (`clippy --target x86_64-pc-windows-msvc`).
- **Owner's hardware**: real controllers on a real PC (`testing/HARDWARE-CHECKS.md` in the
  planning folder).

| Task | What it needs | Runner | Windows guest | Owner's hardware |
| --- | --- | --- | --- | --- |
| **7.6 Driver** (done) | The driver service and version per unit (Configuration Manager, read only) | Proves it for Hyper-V's keyboard and mouse | QEMU's USB tablet and keyboard | A pad on `xusb22`, `HidUsb`, a vendor driver |
| **7.6 HID descriptor summary** (done, seen live) | `HidP_GetCaps` on the preparsed data Raw Input holds for a HID collection: no device opened, nothing read or written | **Can't show it:** its mouse and keyboard are listed as mouse and keyboard, which have no preparsed data (seen in the live probe of 31 Dec). Unit tests on made-up facts only | Only with a simulated pad: QEMU's USB tablet is a mouse to Windows too | Pads (usages, reports) |
| **7.6 Battery** (done) | XInput's level for a lone Xbox-style pad. A Bluetooth LE pad's own battery service is left out: reading it talks to the device | Unit tests on made-up facts | — | A wireless Xbox pad, near empty and full |
| **7.6 Link** | USB speed and polling interval: Windows exposes neither without talking to the hub, so these say `not_exposed` | Unit test | — | — |
| **7.6 GameInput's devices** | Loaded only when the app says that it brings it; without its word only a copy the app loaded itself is asked (the owner's decision of 31 Dec, below, tightened after the outside review). Own declarations after Microsoft's MIT-licensed v3 header; an outside review of the unsafe part before a tag | On Windows: beside the app but not said to be brought, turned off, loaded by the app, too old, not a library, an earlier call still running. Windows.Gaming.Input doesn't load GameInput by itself (build 26200, with a pad) | A pad seen through a real runtime of version 3 or later (owner's hardware) | A pad seen through GameInput with a runtime of version 3 or later |
| **7.7 Double input** (written) | An `IG_` unit read through Raw Input and XInput: the finding `SEVERAL_INPUT_APIS` | Rule and end-to-end tests on made-up facts; that Windows offers such a pad both ways is from Microsoft's page [DirectInput and XUSB Devices](https://learn.microsoft.com/windows/win32/xinput/directinput-and-xusb-devices), not seen here | A simulated XInput pad | An Xbox pad |
| **7.7 Four-controller ceiling** (written) | More Xbox-style units than XInput's four slots: the finding `XINPUT_SLOTS_EXCEEDED`. The four are from [Microsoft's XInput guide](https://learn.microsoft.com/windows/win32/xinput/getting-started-with-xinput). Several pads behind one Xbox 360 receiver count as one, so there it stays silent | Rule and end-to-end tests on made-up facts; untested on hardware | Five simulated pads | Five pads |
| **7.7 Steam Input** | How Steam's virtual pad and the hidden real one look in each API, without looking into Steam's process | — | — (decided: owner's hardware only) | A pad with Steam's Big Picture running |
| **7.7 Background input** (table written) | No finding, as it depends on the app: a table per API in `docs/consumers.md` | — | Windows.Gaming.Input measured on 31 Dec: presses arrive. XInput doesn't list the USB pad | XInput, with `scripts/sim/focus-test.cpp` |
| **7.8 Simulated pads** | Controllers the guest's Windows sees as real: USB HID gadgets from icesuite-lab's device guest over usbredir (decided; nothing installed in Windows) | — | Two USB pads done (`scripts/sim/usb-pad.sh`) | — |
| **7.8 Capture on Windows** | `inputcaps capture` writes the facts and Plug and Play places as a fixture that replays on every OS, redacted as Linux captures are | Captures the runner | Captures the guest | One capture per hardware check |
| **7.8 Examples on Windows** | The C example built with MSVC against the zip and run; Python with `ctypes`; .NET | All of it | — | — |
| **7.9 Oracles** | Each simulated pad described as Windows' own tools describe it: `Get-PnpDevice` and its properties, the Game Controllers panel's list, XInput's slots | Hyper-V devices against `Get-PnpDevice` | Every simulated pad | Every hardware check |
| **7.9 Release notes** | `docs/release-notes-1.2.md` | — | — | — |

## Decisions on the open questions (31 Dec 2026)

1. **GameInput** (the owner): loaded only when the app has brought it, that is, when GameInput is
   already loaded in the calling app or shipped with it; never from the command-line tool on its
   own, never installed or fetched. The docs and the path's reason say that loading may start the
   GameInput service, and apps get an option to turn it off. Before the loading code, Microsoft's
   terms for GameInput and its redistributable are read and sent to the coordinating session;
   anything unclear goes back to the owner. Read on 31 Dec: the terms grant use for "your
   applications" and distribution under conditions (indemnity, end-user terms, no source-disclosure
   licence); nothing addresses a library, and the redistributable's page was missing. **The owner
   then decided, the same day and with those findings, to load it anyway** when the app has brought
   it. Conditions: loaded at run time by full path, from the app's own folder or System32 only; a
   missing runtime is a stated reason, not an error; observe only, everything released, the time
   bounded; neither Microsoft's header nor its static library in this repository; the docs say that
   an app that ships GameInput answers for its licence terms. The condition on the header was the
   coordinating session's wording. It later agreed to our own declarations written after the v3
   header, which is under the MIT License, with its notice; the owner's veto on that is open. After
   the outside review the coordinating session ruled that a file beside the executable doesn't prove
   that the app brought it, the app saying so does (`gameinput`: true). The copy is then chosen as by
   Microsoft's own loader, which adds the redistributable's registered folder; owner's veto open.
2. **Simulated pads** (coordinating session): usbredir HID gadgets from icesuite-lab's device guest;
   nothing installed in Windows. Changes icesuite-lab needs go to the coordinating session as a
   proposal.
3. **Steam Input** (coordinating session): checked on the owner's hardware only; Steam in the guest
   would need the owner's account.
4. **Signing** (coordinating session): unsigned, with the SmartScreen note, until the suite has a
   certificate.
5. **The guest's auto sign-in**: chosen by the owner; in place since 31 Dec 2026.

## Release gate

| Check | Where | Status |
| --- | --- | --- |
| Phase 7 tasks 7.1–7.9 met (`docs/PLAN.md`) | — | 7 of 9; 7.7 and 7.9 in part |
| `scripts/gate.sh` (fmt, clippy, tests, cargo-deny and the fuzz workspace's, fuzz build, SPDX and provenance) | Linux guest | passes on `main` |
| `clippy --target x86_64-pc-windows-msvc --workspace --all-targets -D warnings` | Linux guest | passes on `main` |
| CI: Linux job; Windows job (fmt, clippy, tests, both release builds, the checked zip, the live probe on the runner's desktop) | Runner | green on `main` |
| `scripts/gate-examples.sh`, `gate-diag.sh`, `gate-enum.sh`, `gate-depth.sh`, `gate-remotes.sh` (Linux unchanged by Windows) | Linux guest | to rerun on the release commit |
| `scripts/gate-sandbox.sh`: Flatpak and strict snap | Linux guests | to rerun on the release commit |
| `scripts/package-release.sh` (Linux tarball) and `scripts/package-windows.ps1 -Release` (Windows zip) | Linux guest; runner | to run on the release commit |
| The HID summary (7.6) read from a real HID collection, compared with the pad's known descriptor. **No version with Windows support is tagged before this** (coordinating session, 31 Dec) | Windows guest, a usbredir pad (7.7) | **passed** on 31 Dec 2026 at e1f39fa, Windows 11 build 26200 (results below). Run it again if the HID reader changes |
| Windows oracles (7.9) for every simulated pad | Windows guest | **passed** on 31 Dec 2026 (results below) |
| Owner's hardware checks in `testing/HARDWARE-CHECKS.md` | Owner | all listed (rows 7 to 11, 16 to 18, 21 and 22), none run yet |
| PII scan of the tree and history; `scripts/scan-history.sh` | Host | clean |
| Everything inside the Windows release files read for personal data (CI job `release-files`) | Runner | passes on `main` |

## Steps to cut the release

1. A version PR: crates at 1.2.0 (from `1.2.0-dev`), schema 1.2.0 as is, `CHANGELOG` `[1.2.0]`,
   `docs/release-notes-1.2.md`, this file's status.
2. The coordinating session merges it and, on the owner's yes, tags `v1.2.0` and pushes the tag.
3. The Linux tarball is rebuilt from the tag in the lab, and the Windows zip by the tag's CI run
   (`-Release`); both with their `.sha256`, attached to the GitHub release with the notes. Published
   by the coordinating session.

## The HID summary's gate (31 Dec 2026)

Two simulated USB pads (`scripts/sim/usb-pad.sh`), each read on Linux from its report descriptor and on
the signed-in desktop of Windows 11 (build 26200) by InputCaps at e1f39fa, compared with
`scripts/sim/compare_hid.py`:

```
hid summary 1209:0005: ok (gamepad; 1 reports, measured)
hid summary 1209:0006: ok (gamepad; 4 reports, inferred)
```

| Pad | Linux, from the descriptor | Windows, from `HidP_GetCaps` |
| --- | --- | --- |
| `plain` 1209:0005 | gamepad; input report without an id, 7 bytes | the same, `measured` |
| `ids` 1209:0006 | gamepad, vendor-defined part; input 1: 6 and 2: 62 bytes, output 3: 47, feature 5: 40 | input 1 and 2: 62 bytes each, output 3: 47, feature 5: 40, vendor-defined part; `inferred` |

Windows gives only the largest size per kind of report, so a pad with several reports of one kind shows
that size for each, marked inferred. That is the expected difference (input 1).

In the same visit `inputcaps watch` on the desktop reported two plugs and two unplugs of the plain pad as
exactly four updates, 178 to 367 ms each, and the pad came back with the same id.

## Windows 11, everything together (31 Dec 2026)

GitHub's build of 83a54a0 (inputcaps#34; the code is the same on `main` at 6dff28b) on the desktop of the
Windows 11 lab guest, build 26200.6584, with `usb-pad.sh`'s pads:

- `scripts/sim/compare_windows.ps1` with each pad: no difference from `Get-PnpDevice` (container, vendor and
  product, kind, bus name, driver and its version, how it is attached), from winmm's game controller list and
  from XInput's slots. Nothing that Windows calls a keyboard, mouse or game controller was missing. The
  guest has a USB tablet, a PS/2 keyboard and a PS/2 mouse besides the pad. A first run without a pad showed
  three false differences, a counting mistake in the script; it was fixed and not repeated without a pad.
- `scripts/sim/compare_hid.py`: both pads' HID summaries match Linux's again.
- `inputcaps watch`: one unplug and one plug, two updates (184 and 368 ms), and the pad kept its id.
- `scripts/gate-examples.ps1`: all checks passed, with four devices.
- `inputcaps capture`: the fixture `tests/fixtures/windows-11-pad`, replayed on every system by
  `crates/inputcaps-backends/tests/windows_fixture.rs`.

No pad here speaks XInput, so the slots compared were empty ones, and `SEVERAL_INPUT_APIS` and
`XINPUT_SLOTS_EXCEEDED` had nothing to fire on. The capture masks the guest's account name (`lab`) inside the
pad's own bus name too: a name is replaced wherever it stands.

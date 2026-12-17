# Decision & action log

The owner's decisions and actions on InputCaps, oldest first (Repo Structure Standard §6). Decisions carried over from the master plan and the lost first edition of the plan are listed first with their source. Choices Claude made under the owner's standing delegation ("no approval questions", 16 Dec) are marked _by claude_ and stay open to the owner's veto. Open items live in `docs/PLAN.md`.

## Carried over (binding)

- **2026-11-27** · decision · Rust, licensed MIT OR Apache-2.0 — _source:_ InputCaps plan, 1st edition, via master plan Ch. 3 and the session brief
- **2026-11-27** · decision · Its own thin evdev layer plus an SDL mapping-database parser — _source:_ 1st edition, via master plan Ch. 3
- **2026-11-27** · decision · InputCaps joins IceCaps, the combined Caps library — _source:_ 1st edition, via master plan Ch. 3 and IceCaps' plan
- **2026-11-27** · decision · Apps can attach an InputCaps report to an icereport bug report — _source:_ 1st edition, via master plan Ch. 3
- **2026-11-27** · decision · On Windows there is no primary backend: apps ask which of GameInput, Windows.Gaming.Input, XInput and Raw Input exist — _source:_ 1st edition, via master plan Ch. 3
- **2026-11-27** · decision · No physical hardware: every device is simulated in the lab (`uhid` pads so the real kernel drivers bind, `uinput`, the kernel's `rc-loopback` for IR, vivid's CEC adapters) — _source:_ 1st edition, via master plan Ch. 3 and Ch. 6
- **2026-11-27** · decision · A symbol prefix, schema ids and file names distinct from AudioCaps' `ac_` and DisplayCaps' `dc_`, so all three load in one process — _source:_ the session brief; IceCaps' plan
- **2026-11-27** · decision · Open research for the Windows phases: GameInput redistributable licence terms, and simulating pads on Windows — _source:_ 1st edition, via the session brief
- **2026-11-27** · decision · Scope for 1.0: controllers (USB, Bluetooth, dongles) with rumble, motion, touchpad, LEDs and battery; IR (rc-core, LIRC) and CEC remotes; keyboards and mice without key contents; touch devices by capability; wheels and sticks as generic joysticks. It observes and explains; it never remaps or creates virtual devices — _source:_ master plan Ch. 3
- **2026-11-28** · decision · Phase 3b runs the six Linux phases in weeks 4–7, 1.0 around 8 January; Windows as WS5 in weeks 8–9, 1.1 around 22 January; the master plan wins where dates differ — _source:_ master plan Ch. 6
- **2026-11-28** · decision · Starting code: a copy of AudioCaps' generic parts, as DisplayCaps did; no shared crate — _source:_ master plan Ch. 6; the session brief

## Log

- **2026-12-16** · decision · "Set the table yourself based off the plan documents and the other standards" (given for IceTheme) applies to InputCaps: the plan is rebuilt in this repository instead of waiting for the 1st edition's export — _why:_ the 1st edition was never exported (sitting-queue item 14)
- **2026-12-16** · note · No approval questions: reversible choices go ahead on Claude's recommendation, logged here with the owner's veto open; only what has always needed the owner is parked; the coordinating session reports on Wednesdays
- **2026-12-17** · approval · "Start all three": InputCaps starts and writes its own plan — _why:_ owner, after being told InputCaps would write its plan
- **2026-12-17** · note · Local only until the owner creates `Stealthx3/inputcaps` on GitHub: no remote, pushes, tags, releases or publishing before then; branches and commit ranges go to the coordinating session, which merges locally
- **2026-12-17** · action · Repository created locally with no remote; default branch `main` with an empty root commit; work on topic branches — _by claude_, on the coordinating session's brief
- **2026-12-17** · decision · Plan 2nd edition: assumptions marked [assumption], guesses about the 1st edition marked [reconstructed]; the six phases follow Ch. 3's list (scaffold, enumeration, device depth, remotes, diagnostics, packaging and consumers), with Ch. 6's C ABI and Flatpak permission reporting in Phase 6 — _by claude_, veto open
- **2026-12-17** · decision · Copy from AudioCaps `main` at 6f0fa63 (the 1.1 content, merged 17 Dec; its tag is pending), not tag v1.0.0 — _why:_ main's redactor replaces Bluetooth and MAC addresses with documentation addresses numbered per capture (not linkable across captures), which input devices need most; it also carries the lockfile security updates and the current `deny.toml`. The other 1.1 changes are audio-only and are not copied. Provenance headers name the commit — _by claude_, veto open
- **2026-12-17** · decision · C prefix `inc_`, `libinputcaps.so.1`, `inputcaps.h`, schema id `inputcaps-snapshot-v1`, data paths `/usr/share/inputcaps/` and `/etc/inputcaps/` — _why:_ `ic_` would read as IceCaps (`icecaps_`) — _by claude_, veto open
- **2026-12-17** · decision · Crates: `inputcaps-model`, `-parse`, `-backends`, `-rules`, `-ffi`, `-cli` (AudioCaps' six) — _by claude_, veto open
- **2026-12-17** · decision · Copied AudioCaps files (LGPL-2.1-or-later there) are relicensed MIT OR Apache-2.0 here by their sole copyright holder, each with a provenance header; the owner's confirmation is parked in the sitting queue and nothing is distributed before it — _by claude_, veto open
- **2026-12-17** · decision · Opening `/dev/input/event*` read-only for capability ioctls counts as passive; reading events is an opt-in, limited to a pad's axes, and never applies to keyboards or mice — _by claude_, veto open
- **2026-12-17** · decision · SDL mapping database read from the app, `SDL_GAMECONTROLLERCONFIG`, a system copy, then a pinned bundled snapshot of the community database (zlib); never fetched — _by claude_, veto open
- **2026-12-17** · decision · Lab: one VM guest `lab-inputcaps-main` on `lab-base-debian13.qcow2` in `VMDisks` until icesuite-lab's Rust base image exists; device profiles kept here first and moved to icesuite-lab's kit later; the device guest (USB gadgets) is used if ready but gates nothing — _by claude_, veto open
- **2026-12-17** · decision · 1.0 date: 8 January holds only if gates are batched or the next phase may start on a stacked branch while a gate waits; otherwise about 15 January. Parked for the owner — _by claude_
- **2026-12-17** · approval · The coordinating session approved the plan (2nd edition) and merged it locally (`main` at a76cfb4); Phase 1 starts at medium effort
- **2026-12-17** · decision · Stacked branches: the next phase starts on its own branch while the previous gate waits; merges still follow gate order, and a gate finding is fixed on both branches — _by the coordinating session_ (reversible), owner's veto open; batching the gates (sitting-queue row 43) stays the owner's question
- **2026-12-17** · decision · Until the owner answers sitting-queue row 42, copied AudioCaps files keep their LGPL-2.1-or-later SPDX header plus provenance, and only new files are MIT OR Apache-2.0, so nothing is mislabelled either way; row 42 now also lists making InputCaps itself LGPL-2.1-or-later (one licence for IceCaps), which would reverse the 27 Nov decision — _by the coordinating session_
- **2026-12-17** · change · Lab: `lab-inputcaps-main` is a thin overlay (24 GB virtual) with `discard=unmap` and fstrim, after the full-disk incident on VMDisks — _why:_ the coordinating session's note
- **2026-12-17** · decision · The lab guest boots Debian's generic kernel: the base image's cloud kernel lacks rc-loopback and vivid — _by claude_
- **2026-12-17** · decision · The simulator (`scripts/sim/simdev.py`) is written for InputCaps rather than copied from IceFin Player's `vpads.py`, which is GPL-2.0 like the rest of IceFin Player — _why:_ keep GPL code out of an MIT/Apache repository — _by claude_
- **2026-12-17** · decision · Phase 1's simulated set: Xbox and Steam virtual pads (uinput), a DualSense over uhid that hid-playstation binds (pad, motion, touchpad, battery, LEDs), a keyboard and a mouse; the Switch Pro and 8BitDo come with device depth (phase 3) — _by claude_
- **2026-12-17** · decision · Phase 1 copies the rule engine and the generic fact set; AudioCaps' quirk loader matches sinks, so InputCaps' quirk pack and loader come with task 3.6 — _by claude_
- **2026-12-17** · decision · Captures redact path names and symlink targets as well as contents (sysfs names a pad's battery by its Bluetooth address), and number serials per capture (`redacted-serial-N`) like addresses — _by claude_
- **2026-12-17** · decision · Watches (`inc_watch_*`, hotplug) and the snap plug inference move with their phases (2.5 and 6.2); `can_play` has no input counterpart in the C ABI — _by claude_
- **2026-12-17** · decision · `.claude/settings.json` keeps only the effort level; phone-alert hooks wait until the alert channel is configured for this repository (the shim would otherwise fetch devkit through npx on each session start) — _by claude_
- **2026-12-17** · action · Phase 1 gate reached: `scripts/gate.sh` passes in the lab (fmt, clippy, tests, cargo-deny for both workspaces, fuzz targets, SPDX and provenance headers); `lab-base` and `lab-sim` captured and their redaction checked; strace shows a capture opens no device node; `icesuite pii scan` clean. Awaiting the owner's gate — _by claude_


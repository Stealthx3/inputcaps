# Lab — inputcaps
_Standard: VM-LAB-STANDARD v1.4 · Created 2026-12-17_

## Host (from lab.sh doctor)
- `lab.sh doctor`: OK. Pool: VMDisks (never libvirt's default pool, VM-LAB-STANDARD §4).
- Machine values come from the machine file; `lab.env` keeps only project values plus `LAB_POOL=VMDisks`.
- At most 3 IceSuite guests run at once across all sessions; other projects' guests (`lab-ti-*`) don't count
  (the machine file leaves them out of the cap). Count `argosy-lab-fedora-kde` on `qemu:///session` by
  hand: `lab.sh` checks `qemu:///system` only.
- If the SSH agent refuses to sign, run lab commands with `SSH_AUTH_SOCK=` (the key file is used directly).
- Real host details, if ever needed, go in git-ignored `docs/LAB.local.md` (PII-REDACTION-STANDARD §6).

## Guest decision (§2)
| Role | Kind | Rule | "Yes" answers | Note |
|---|---|---|---|---|
| main | vm | 2 | Q1, Q7, Q8 | Kernel modules for simulated devices (uhid, uinput, rc-loopback, vivid); Rust build, tests, cargo-deny, fuzz build |

## Guests (watch in virt-manager → QEMU/KVM)
| Guest | Kind | Base | vCPU/RAM | Disk | Purpose | Snapshots |
|---|---|---|---|---|---|---|
| lab-inputcaps-main | vm | lab-base-debian13 (until icesuite-lab's Rust image exists) | 4 / 6 GB | 24 GB thin overlay, discard=unmap, fstrim.timer | build, tests, simulated devices, captures | provisioned |

## Provisioning
- `scripts/provision.sh`: build deps, the reference tools (evtest, libinput-tools, v4l-utils with
  ir-keytable and cec-ctl, lirc, kept stopped), the generic Debian kernel (the base image's cloud kernel
  has no rc-loopback or vivid: the script sets the generic kernel as the boot default, then a second run
  after a reboot removes the cloud kernel), Rust by rust-toolchain.toml, cargo-deny, cargo-fuzz on the
  pinned nightly, and Miri on the same one. Ends by loading uhid, uinput, rc-loopback and vivid.
- The guest's disk is thin (a qcow2 overlay on the base volume) with `discard=unmap`, so freed blocks
  return to VMDisks.

Miri checks the unsafe part of the GameInput calls against a made-up runtime. It leaks on purpose, so the
leak check is off:

```bash
MIRIFLAGS="-Zmiri-strict-provenance -Zmiri-ignore-leaks" cargo +nightly-2026-11-25 miri test -p inputcaps-backends --lib gameinput_call
```

## Simulated devices (scripts/sim/simdev.py, as root in the guest)
| Kind | Interface | What the kernel does with it |
|---|---|---|
| xbox | uinput (045e:0b12) | an evdev pad shaped like xpad's |
| steam | uinput (28de:11ff) | an evdev pad as Steam's virtual pad appears |
| dualsense | uhid (054c:0ce6) | hid-playstation binds: pad, motion sensor and touchpad nodes, a battery (85 %), player and RGB LEDs |
| switchpro | uhid (057e:2009) | hid-nintendo binds and probes (USB handshake, device info, SPI calibration, IMU, LEDs): pad, IMU nodes, player and home LEDs, a battery (full), rumble |
| 8bitdo | uhid (2dc8:6001) | an 8BitDo SN30 Pro in D-input mode: a plain HID gamepad bound by hid-generic (16 buttons, hat, four axes) |
| keyboard | uinput | keys, lock LEDs, key repeat |
| mouse | uinput | three buttons and a wheel |

The DualSense answers the feature reports hid-playstation reads (calibration, pairing, firmware); its
address is a documentation address (00:00:5E:00:53:01). Phase 3 adds the Switch Pro and 8BitDo, phase 4
IR (rc-loopback) and CEC (vivid) scenarios.

## Fixtures
- `scripts/lab.sh run 'bash scripts/sim/capture-lab.sh'` captures `lab-base` (no simulated device) and
  `lab-sim` (every kind) into `tests/fixtures/`, checks their redaction, and runs the passive check on a
  capture and a probe. Pull them with `scripts/lab.sh pull /home/lab/src/tests/fixtures <dir>`
  (a `run` pushes the working tree, so pull before the next `run`).

## USB pads for the Windows guest

`scripts/sim/usb-pad.sh up plain|ids` makes a simulated USB gamepad in this guest and offers it with
usbredirect; the Windows guest's QEMU connects to it (icesuite-lab's `win11-dev.sh usb attach`), and
Windows sees an ordinary USB device. The port listens only on this guest's lab address, closes with the
connection, and `down` ends it in every case. Tried on 31 Dec 2026 with the plain pad: Windows bound
`HidUsb`, and Windows.Gaming.Input listed it even over SSH. Raw Input, and so the HID summary, needs the
Windows guest's signed-in desktop.

`scripts/sim/focus-test.cpp` measures whether XInput and Windows.Gaming.Input still give a program a pad's
button presses while another window is in front. Build it in a Visual Studio command prompt (its first
lines give the command), then run it on the desktop with a pad attached: either while `usb-pad.sh press`
presses a button of the simulated pad, or while someone presses one on a real controller. It needs nothing
else installed. XInput gives a verdict only with a controller that XInput lists.

The HID summary's gate, once per pad (`plain` is 1209:0005, `ids` 1209:0006): probe it here before it is
offered (`NO_OFFER=1 … up ids`), then on Windows, then `scripts/sim/compare_hid.py LINUX WINDOWS
VID:PID`. Linux reads the report descriptor itself, so it is the reference.

## Release path

Five scripts adapted from DisplayCaps (`main` at 7c40789), each with its provenance line:
- `scripts/build-portable.sh` builds the CLI and `libinputcaps.so.1` in an Ubuntu 24.04 podman
  container (glibc 2.39, so they run in the freedesktop 24.08 runtime and in core24 snaps), into
  `target/portable`, and copies both to `~/portable` for the sandbox gate. `glibc.txt` names the
  newest symbol version needed. Needs podman (`scripts/provision.sh` installs it).
- `scripts/package-release.sh` packs `target/dist/inputcaps-<version>-linux-x86_64.tar.gz` and its
  `.sha256`, then checks it unpacked: CLI version, soname, `inc_version`, and the C example built
  against the shipped files prints what the examples gate's in-tree build printed for lab-sim. Run
  `gate-examples.sh` and `build-portable.sh` first.
- `scripts/fuzz.sh build|seed|start S|summary|stop` seeds the nine fuzz targets from the committed
  fixtures and packs, runs them detached and reports crashes; `FUZZ_TARGETS` limits the set.
- `scripts/check-passive.sh [label]` runs `inputcaps capture` (or `PASSIVE_CMD`) under strace and
  checks the trace with `scripts/sim/check-passive.py`; `PASSIVE_ALLOW_READS` names the pad nodes
  a drift sample may read.
- `scripts/scan-history.sh` (host, git only) checks every commit for captures, key files and
  addresses not in `scripts/scan-history.allow`.

CI on GitHub (`.github/workflows/ci.yml`) runs format, clippy, tests and the header check with
`--locked`, actions pinned by commit. The full bar stays `scripts/gate.sh` in the lab.

## Gate
- `scripts/lab.sh run 'bash scripts/gate-examples.sh'` (phase 6): the C, C++, Python and .NET examples
  print identical output on lab-base and lab-sim, and each sees a live hotplug through a watch (fd
  dispatch and callback thread); soname, header current (`scripts/gen-header.sh --check`), only `inc_*`
  exported, error paths and the C example under valgrind. Needs mono-mcs, mono-runtime, valgrind.
- Sandbox gate (phase 6), `scripts/gate-sandbox.sh`, on the release build copied to `~/portable`
  (`inputcaps`, `libinputcaps.so.1`): `setup-flatpak` then `flatpak` in `lab-inputcaps-main` (Flatpak
  1.16.6, freedesktop 24.08); `setup-snap` then `snap` in `lab-inputcaps-snap` (Ubuntu 24.04 from
  `noble-base`, `LAB_ENV=lab.snap.env scripts/lab.sh up snap`; strict confinement needs Ubuntu's AppArmor
  kernel; `linux-modules-extra` brings uhid). Only three IceSuite guests run at once and other projects'
  guests count, so the two inputcaps guests take turns: build in main, `scripts/lab.sh pull
  /home/lab/portable <dir>`, `down`, `up snap`, `put <dir>/portable /home/lab snap`.
- `scripts/lab.sh run 'bash scripts/gate-diag.sh'` (phase 5): one scenario per check plus a clean one,
  each compared by `scripts/sim/compare_diag.py` (devices named by vendor:product): a clean run with no
  finding at all, Steam's virtual pad beside the DualSense (duplicate), two xbox pads with two Steam pads
  (one-to-one links), a d-pad-only gamepad SDL doesn't know, the Switch Pro on hid-generic, a
  stand-in `inputplumber` process with a uinput mirror of the DualSense (grabbed, then the DualSense's
  nodes closed: hidden), a closed node with no
  remapper (seat), the DualSense at battery level 1, a full-speed USB HID mouse gadget on `dummy_hcd`
  (slow link; high speed is silent), rc-loopback with only `lirc` and lircd stopped, vivid's playback
  adapter with `--no-rc-passthrough`, a temporary `/.flatpak-info`, and `--drift` on a drifting xbox pad
  (the sampled run under strace, reads allowed on the pad's node only). Needs `dummy_hcd`,
  `libcomposite` and `usb_f_hid` (Debian's generic kernel has them).
- `scripts/lab.sh run 'bash scripts/gate-remotes.sh'` (phase 4): rc receivers (rc-loopback, vivid's CEC rc
  devices) against `ir-keytable` before and after switching rc0's protocols; LIRC remotes against the
  running lircd (`irsend LIST`); a probe without `--cec` reports CEC not requested and opens no CEC node
  (strace); then vivid's CEC bus, first the TV alone (the playback adapter unconfigured, so left
  alone), then connected (`v4l2-ctl -d0 --set-ctrl hdmi_000_0_is_connected_to=2`, `cec-ctl -d1
  --playback`), against `cec-ctl` and its topology scan, with both adapters unchanged by the probe.
- `scripts/lab.sh run 'bash scripts/gate-depth.sh'` (phase 3): every pad family plugged in; driver,
  rumble, motion, touchpad, LEDs and battery against sysfs, and the SDL GUID and mapping answer against
  SDL 3's own (`scripts/sim/sdl-oracle.c`, built against Debian's libsdl3-dev) for its built-in database
  plus a generated gate database (exact, CRC-ignored, CRC-mismatch and other-platform lines); then the
  Switch Pro bound to hid-generic (`hid.ignore_special_drivers=1` for the duration) as a fallback.
- `scripts/lab.sh run 'bash scripts/sim/sdl-builtin.sh'` refreshes the bundled SDL database
  (`crates/inputcaps-backends/data/sdl3-builtin-linux.txt`) from the guest's libSDL3; pull it back.
- `scripts/lab.sh run 'bash scripts/gate.sh'`: fmt, clippy, tests, cargo-deny (both workspaces), fuzz
  targets build, SPDX and provenance headers.
- `scripts/lab.sh run 'bash scripts/gate-enum.sh'` (phase 2): a live probe against /proc/bus/input/devices,
  `libinput list-devices`, udev's joysticks and `evtest` (ids, names, every axis range), then a hotplug
  timed with `inputcaps watch` (must arrive within one second).
- Passive check: `capture-lab.sh` runs a capture and a probe under strace through
  `scripts/sim/check-passive.py`. Event nodes may be opened read-only for `EVIOCGABS`/`EVIOCGREP`; any
  other node, read, write or ioctl fails it. With `--allow-reads NODE` (the drift opt-in) reads on the
  named pad nodes are allowed too, and nothing else.
- The lab user is in the `input` group (standing in for `uaccess` in an active seat); probes run under
  `sg input -c …` until the user's next login picks the group up.

## End of a work unit
- `scripts/lab.sh down`.

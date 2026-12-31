# InputCaps 1.1.0 — release notes

*2026-12-30 · Linux · snapshot schema 1.1.0.*

1.1.0 brings InputCaps in line with AudioCaps and DisplayCaps, the other caps libraries, ahead of
IceCaps. 1.0.0 was never published, so 1.1.0 is the first public release and carries no compatibility
shims for what changed since.

## Licence

InputCaps is now **LGPL-2.1-or-later**, like AudioCaps and DisplayCaps (1.0.0 was MIT OR Apache-2.0).
See `LICENSE` and `NOTICE`. Dependencies follow the caps libraries' shared licence list: permissive
licences and LGPL-2.1-or-later, anything else only as a named exception.

## For apps

- `inc_version()` returns the library's version without a context, and every snapshot carries
  `library_version`.
- A missing sandbox permission raises the shared `SANDBOX_PERMISSION_MISSING` (replacing
  `SANDBOX_NO_INPUT_DEVICES` and `SANDBOX_NO_GAMEPADS`). Inside a Flatpak the OS is the host's, so
  per-distribution hints apply. An unreadable `/.flatpak-info` reports the sandbox as unknown.
- CEC physical addresses are 16-bit numbers. A Bluetooth address is upper-cased before it is hashed,
  as AudioCaps does, so a bundle can join a device across libraries (Bluetooth device ids change).
- A hint whose fact is missing says "unknown". A backend panic fails only that probe (unknown reason
  `internal`), and a stuck probe thread is replaced on the next call.
- The `soname` feature of `inputcaps-ffi` (on by default) lets a library that links the crate turn
  the soname off.
- What InputCaps collects, and that censoring is the app's or icereport's job, is in
  `docs/consumers.md`.

## Release path

A release tarball (`inputcaps-1.1.0-linux-x86_64.tar.gz`, built in an Ubuntu 24.04 container and
checked unpacked), fuzzing, passive and history checks, and CI on GitHub. The scripts are adapted from
DisplayCaps'.

## Verified in the lab (simulated devices)

`scripts/gate.sh` (format, clippy, tests, cargo-deny, fuzz builds, SPDX and provenance headers), the
examples gate in four languages, the diagnosis, enumeration, depth and remotes gates, the sandbox gate
in Flatpak 1.16.6 and a strict snap on Ubuntu 24.04, the release package check, every fuzz target, and
the passive check.

## Known limits

- Every device is simulated (uinput, uhid, rc-loopback, vivid, a dummy_hcd USB gadget). No physical
  hardware has been through the gates.
- The sandbox gate runs headless. Flatpak runs inside GNOME, Plasma and Sway sessions are still a
  follow-up.
- The icereport attachment format (`inputcaps-report-v1`) is provisional until icereport agrees on it.
- Windows is not in 1.1.0.

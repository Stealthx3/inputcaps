# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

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

# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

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

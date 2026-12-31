<!-- SPDX-License-Identifier: LGPL-2.1-or-later -->
<!-- Copied from AudioCaps main (commit 6f0fa63) schema/README.md; adapted to InputCaps. -->
# InputCaps JSON schema

`inputcaps-snapshot-v1.schema.json` describes the JSON export of a snapshot (JSON Schema 2020-12).
It is generated from the Rust model (`crates/inputcaps-model`) and checked by a test, so it can't
drift from the code. Print it with `inputcaps schema`.

## Versioning

- The file name carries the **major** version; `x-inputcaps-schema-version` and each snapshot's
  `schema_version` carry the full version (`1.1.0`; 1.1.0 added `library_version`, the unknown reason
  `internal` and the finding code `SANDBOX_PERMISSION_MISSING`, and made the CEC physical address a
  number: 1.0.0 was never published, so that one change of type stays within v1; 1.2.0 adds the distro
  family `windows` and the sandbox `app_container`).
- The schema is a draft until InputCaps 1.0. From 1.0, changes within v1 are **additive only**: new
  optional fields, new enum variants, new finding codes. Consumers must ignore unknown fields and treat
  unknown enum values as "other".
- Removing or renaming a field, or changing its meaning, needs v2 (a new file next to this one).
- Regenerate after a model change: `UPDATE_EXPECT=1 cargo test -p inputcaps-model` in the lab VM.

## Redaction rules

Sensitive strings are `Sensitive` objects: `{"kind": "...", "clear": "..."}` or
`{"kind": "...", "redacted": "..."}`. Exports are redacted unless the application opts out.

| Kind | Default | Exported as |
|---|---|---|
| `serial` | hash | `sha256:` + 16 hex digits (stable, so one device is recognised across runs) |
| `bluetooth_address` | hash | `sha256:` + 16 hex digits (stable, so correlation still works) |
| `device_name` | mask | `redacted`. For names marked as user-chosen only, and InputCaps marks none today: device names, Bluetooth ones included, are reported plain, and the app censors them if it needs to |

Each snapshot records the policy used in `redaction`. Captures made by `inputcaps capture` are
redacted further before they reach disk: MAC and Bluetooth addresses (also in path names and link
targets), IP addresses, the host and user name, udev `ID_SERIAL` values and evdev `uniq` strings.
DMI data, power-supply model and serial strings and USB serial attributes are never collected.

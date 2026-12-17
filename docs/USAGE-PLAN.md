# Usage Plan — inputcaps
_Standard: TOKEN-USAGE-OPTIMIZATION-STANDARD v1.3 · Created 2026-12-17 · Modelled on DisplayCaps' plan_
_Plan: Claude Max · weekly reset Wednesday ~21:00 Pacific · project share per IceSuite/SUITE-USAGE-PLAN.md (InputCaps: about 2.3 uw, master plan Ch. 6 levers)_

## Routing (A)
Planning and reviews `high`; executing planned work `medium`; mechanical steps `low` (§3.1).
| Task type | Tier | Effort | Why |
|---|---|---|---|
| Plan, data model, schema v1, input-path and shadow design | opus | high | every later phase builds on it |
| Copying AudioCaps code, renames, provenance headers | sonnet | medium | mechanical but must stay faithful; tests catch drift |
| Parsers (HID descriptors, SDL mappings, rc, LIRC) | sonnet | medium | spec-driven and fuzzed |
| Backends (sysfs, udev, evdev, power_supply, rc-core, CEC, sandbox) | sonnet | medium | known interfaces; escalate passivity bugs to opus |
| Diagnostics rule pack and lab scenarios | sonnet | medium | mechanical once the engine exists |
| Lab runs, fuzz triage | haiku | low | report failures only |
| Gate review before each hand-over | opus | high | unanchored review of the diff |

## Agents (B)
| Agent | Model | Effort | Tools | Used for |
|---|---|---|---|---|
| implementer | sonnet | medium | Read, Grep, Glob, Edit, Write, Bash | scoped edits to named files |
| reviewer | opus | high | Read, Grep, Glob, Bash | phase diff against the plan and principles |

Every brief carries the §4.1 usage block; agents spawn no agents of their own.

## Static tooling (C)
- `scripts/gate.sh` runs the quality bar in the lab guest; `strace` passivity check as a script.

## Pacing (D)
- Checkpoint (handoff note in `docs/handoff/`, then stop) if the weekly limit passes 75% or the 5-hour window passes 80%.

## Context (E)
- AudioCaps and DisplayCaps are read through `git show <ref>:<path>`, never edited.

## Effort slides
| Date | From → to | Why |
|---|---|---|
| — | none | — |

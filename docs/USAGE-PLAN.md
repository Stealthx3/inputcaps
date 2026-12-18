# Usage Plan — inputcaps
_Standard: TOKEN-USAGE-OPTIMIZATION-STANDARD v1.3 · Created 2026-12-17 · Modelled on DisplayCaps' plan_
_Plan: Claude Max · weekly reset Wednesday ~21:00 Pacific · project share per the suite usage plan (InputCaps: about 2.3 uw)_

## Routing (A)
Project default effort (`.claude/settings.json` → `effortLevel`): medium
| Task type | Tier | Effort | Why |
|---|---|---|---|
| Plan, data model, schema v1, input-path and shadow design | opus | high | every later phase builds on it; expensive to reverse |
| Gate review before each hand-over | opus | high | unanchored review of the phase diff |
| Executing planned phase work (backends, CLI, C ABI) | opus (this session) or sonnet | medium | executing agreed design with tests |
| Copying AudioCaps code, renames, provenance headers | sonnet | medium | mechanical but must stay faithful; tests catch drift |
| Parsers (HID descriptors, SDL mappings, rc, LIRC) | sonnet | medium | spec-driven and fuzzed |
| Diagnostics rule pack, lab scenarios, fixtures | sonnet | medium | mechanical once the engine exists |
| Lab runs, gate runs, fuzz triage | haiku | low | run and report failures only |
| Codebase inventory, dependency and licence audit | haiku | low | conclusion only |

## Agents (B)
| Agent | Model | Effort | Tools | Used for |
|---|---|---|---|---|
| scout | haiku | low | Read, Grep, Glob | locate code, audit dependencies |
| runner | haiku | low | Bash | lab builds and tests through `scripts/lab.sh`, failures only |
| reviewer | opus | high | Read, Grep, Glob, Bash | gate review of a phase diff against the plan and principles |

Definitions in `.claude/agents/`. Every brief carries the §4.1 usage block; agents spawn no agents of their own.

## Tools (C)
| Tool | Path | Scope | Replaces |
|---|---|---|---|
| gate | scripts/gate.sh | project | fmt, clippy, tests, cargo-deny, fuzz build, SPDX and provenance checks by hand |
| simdev | scripts/sim/simdev.py | project | plugging in real devices (none are used) |
| capture-lab | scripts/sim/capture-lab.sh | project | capturing, importing and checking the lab fixtures by hand |
| check-passive | scripts/sim/check-passive.py | project | reading strace logs for grabs, reads and writes by hand |
| gate-enum | scripts/gate-enum.sh + scripts/sim/compare_enum.py | project | comparing a probe with libinput, evtest and udev by hand; timing a hotplug |
| sdl-oracle | scripts/sim/sdl-oracle.c | project | asking SDL 3 for GUIDs and mappings by hand (built in the guest against libsdl3-dev) |
| gate-depth | scripts/gate-depth.sh + scripts/sim/compare_depth.py | project | checking each pad's driver, rumble, motion, touchpad, LEDs, battery and mapping against sysfs and SDL by hand |
| sdl-builtin | scripts/sim/sdl-builtin.sh | project | extracting SDL's built-in mapping database by hand |
| gate-remotes | scripts/gate-remotes.sh + scripts/sim/compare_remotes.py | project | comparing rc, LIRC and CEC with ir-keytable, irsend and cec-ctl by hand |
Candidates to watch: none.

## Pacing (D)
One session per 5-hour window (§6.1); no back-to-back L sessions; high-effort work early in the week.
| Session | Covers | Size | Checkpoint |
|---|---|---|---|
| 1 | Plan (2nd edition), phase 1 | L | plan approved; phase 1 branch handed over |
| 2 | Phase 2 enumeration (stacked branch) | M | branch handed over |
| 3 | Phase 3 device depth | L | branch handed over |
| 4 | Phases 4–5 remotes and diagnostics | L | branches handed over |
| 5 | Phase 6 C ABI and packaging | M | 1.0 candidate handed over |
Checkpoint (a note in `docs/handoff/`, then stop) if the weekly limit passes 75% or the 5-hour window passes 80%.

## Context (E)
- Never read by default: `target/`, `Cargo.lock`, `fuzz/Cargo.lock`, `tests/fixtures/**`, `docs/standards/` (vendored), `LICENSE-*`.
- On-demand docs: `docs/PLAN.md` (the phase in hand), `docs/LAB.md`, `schema/README.md`.
- AudioCaps and DisplayCaps are read through `git show <ref>:<path>`, never edited.
- CLAUDE.md line budget: 60

## Log
- 2026-12-17 — plan written at high (planning); phase 1 at medium (coordinating session). No slides.
- 2026-12-17 — phase 2 at medium. No slides.
- 2026-12-17 — phase 3 handed to a fresh session (context past half; usage plan pacing).
- 2026-12-17 — phase 3 at medium: parsers and simulators delegated to three sonnet/medium agents in parallel, gate review opus/high. No slides.
- 2026-12-17 — phase 4 in the same session (context 30%, weekly 29% at its start; coordinating session's go-ahead): rc/LIRC parsers to one sonnet/medium agent, gate review opus/high. No slides.
- 2026-12-17 — phase 5 handed to a fresh session at 42% context (phase 5 is large; each turn here carried ~425k tokens).
- 2026-12-17 — phase 5 at medium in the fresh session (one restart after an execution error, nothing lost); implemented in-session, gate review opus/high by one agent. No slides.
- 2026-12-18 — phase 6 at medium in the phase 5 session (coordinating session's go-ahead; checkpoint in docs/handoff at ~60% context); implemented in-session, no agents. No slides.

## Handoff
Phase 1 merged (main c124bcc). Phases 2–4 approved by the coordinating session (0c22f2c, 522bc20, 300e24a),
merging in gate order after the owner's verdicts (rows 43, 57). Phase 5 on `feat/phase-5-diagnostics`
(stacked on 300e24a), gate reached, with the coordinating session for review. Lab guest down; lab commands
need `SSH_AUTH_SOCK=`.

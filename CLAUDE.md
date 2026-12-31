# CLAUDE.md — InputCaps

Standing instructions for Claude Code in this repository. Read this file, `docs/PLAN.md` (the plan
and roadmap), `docs/DECISIONS.md` and `docs/USAGE-PLAN.md` before changing anything, and the newest
note in `docs/handoff/` if there is one.

## What this is

InputCaps reports which input devices are present, what each can really do, and where input is
lost, duplicated or relabelled on its way to the app. It observes and explains; it never remaps,
grabs or creates devices. It is the third caps library after AudioCaps and DisplayCaps and joins
IceCaps, the combined library. Linux 1.0 first, 1.1 the refinement
release; Windows as 1.2.

## Settled (do not reopen without the owner)

- Rust core with a cbindgen C header; LGPL-2.1-or-later throughout, like AudioCaps and DisplayCaps
  (owner, 30 Dec 2026). Files copied from AudioCaps keep their provenance line naming source and
  commit; `gate.sh` checks it and the SPDX header.
- Its own thin evdev layer plus an SDL mapping-database parser. No libevdev or SDL linked.
- Distinct names so the three libraries load in one process: C prefix `inc_`, `libinputcaps.so.1`,
  `inputcaps.h`, schema `inputcaps-snapshot-v1`, data paths `/usr/share/inputcaps/`, `/etc/inputcaps/`.
- Code reuse: copied from AudioCaps `main` at 6f0fa63, kept here; no shared crate. **Never modify
  the AudioCaps or DisplayCaps repositories**; read them with `git show <ref>:<path>`.
- No physical hardware: every device is simulated in the lab guest (`scripts/sim/simdev.py`).
- Dependencies: the caps libraries' shared list in `deny.toml` (permissive licences plus
  LGPL-2.1-or-later; anything else only as a named exception); other copyleft needs the owner.

## Principles

1. Information on demand: probe only the scope asked for.
2. The app decides: opt-ins (CEC, a stick-drift sample) run only when asked.
3. Passive by default: never `EVIOCGRAB`, never write to a device (events, force feedback, LEDs, rc
   protocols, CEC settings), never read the event stream of a keyboard or mouse. Readers go through
   `SystemRoot`, which refuses `/dev`; the evdev layer (phase 2) opens event nodes read-only for
   capability ioctls only.
4. Recommend, never act.
5. Unknown with a reason, never a guess.

## Working rules

- Phases and gates follow `docs/PLAN.md`. Each phase on its own branch `feat/phase-N-<topic>`; the next
  phase may start on its own branch while the previous gate waits (stacked branches); merges follow gate
  order. Gates are the owner's.
- Remote: github.com/Stealthx3/inputcaps. Hand branches to the coordinating session, which pushes, opens
  and squash-merges PRs; sessions here don't push, and the local v1.0.0 tag is never pushed.
- Public identity only (repo-local git config `Stealthx3` with the no-reply address). Commit messages end
  with the Co-Authored-By line. Run `icesuite pii scan` before handing anything over.
- Build and test only in the lab guest via `scripts/lab.sh`; `scripts/gate.sh` is the quality bar. At
  most 3 IceSuite guests at once; shut the guest down at the end of each work unit.
- Log every owner decision in `docs/DECISIONS.md` in the same commit as the work; tick `docs/PLAN.md`
  in the same commit as the task.
- Usage: effort per `docs/USAGE-PLAN.md`; checkpoint into `docs/handoff/` past 75% weekly or 80% of the
  5-hour window; append one line per session to `docs/postmortem/JOURNAL.md`.

## Standards (copies in `docs/standards/`; masters in ai-assets)

REPO-STRUCTURE-STANDARD.md, PROGRESS-BAR-STANDARD.md, PHONE-ALERTS-STANDARD.md, VM-LAB-STANDARD.md,
TOKEN-USAGE-OPTIMIZATION-STANDARD.md, POST-MORTEM-STANDARD.md, PII-REDACTION-STANDARD.md.

## Where things are
Crates under `crates/inputcaps-*` (model, parse, backends, rules, ffi, cli); simulated devices and the
lab capture script in `scripts/sim/`; redacted lab captures in `tests/fixtures/`.

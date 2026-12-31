#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# Adapted from DisplayCaps main (commit 7c40789) scripts/check-passive.sh: InputCaps' rules, checked
# by scripts/sim/check-passive.py (the checker the lab capture and the diagnosis gate use).
# check-passive.sh — runs a command (default: `inputcaps capture`) under strace, following child
# processes and threads, and fails on anything that could change or read what a user types:
#   - EVIOCGRAB, or any ioctl on an event node other than EVIOCGABS / EVIOCGREP;
#   - an event node opened for writing, or any read from or write to its descriptor (the drift
#     opt-in may read the nodes listed in PASSIVE_ALLOW_READS: pads only, never a keyboard or mouse);
#   - opening any other /dev node (uinput, hidraw, lirc, CEC unless the command asks for it).
# Prints the command's output on success.
# Usage (in a guest, or on real hardware with the owner's OK):
#   bash scripts/check-passive.sh <label>
#   PASSIVE_CMD='inputcaps probe --unbounded' bash scripts/check-passive.sh
#   PASSIVE_CMD='inputcaps probe --drift 500' PASSIVE_ALLOW_READS='/dev/input/event7' bash scripts/check-passive.sh
set -euo pipefail
cd "$(dirname "$0")/.."
label="${1:-system}"
out="${CAPTURE_OUT:-$HOME/captures}"
trace="$(mktemp)"
mkdir -p "$out"
cmd=(inputcaps capture --out "$out" --label "$label")
# shellcheck disable=SC2206
[ -n "${PASSIVE_CMD:-}" ] && cmd=($PASSIVE_CMD)
strace -f -qq -e trace=openat,ioctl,read,readv,write,writev,close -o "$trace.named" "${cmd[@]}" >"$trace.out" || cmd_rc=$?
# A command that failed or never ran leaves nothing to check, which must not pass.
[ "${cmd_rc:-0}" -eq 0 ] || { echo "passive check: FAIL, the traced command exited ${cmd_rc}: ${cmd[*]}" >&2; rm -f "$trace" "$trace.out" "$trace.named"; exit 1; }
allow=()
for n in ${PASSIVE_ALLOW_READS:-}; do allow+=(--allow-reads "$n"); done
rc=0
python3 scripts/sim/check-passive.py "$trace.named" "${allow[@]}" || rc=$?
[ $rc -eq 0 ] || { rm -f "$trace" "$trace.out" "$trace.named"; exit 1; }
cat "$trace.out"
rm -f "$trace" "$trace.out" "$trace.named"

#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# gate-remotes.sh — the phase 4 gate (PLAN 4.4). Runs inside the guest only:
#   scripts/lab.sh run 'bash scripts/gate-remotes.sh'
# 1. IR on rc-loopback (and vivid's CEC rc devices): driver, keymap, available and enabled protocols
#    and the lirc node against ir-keytable, before and after the gate switches protocols on.
# 2. LIRC: the remotes InputCaps reads from the configuration against the running lircd (irsend).
# 3. CEC only when asked: a probe without --cec reports it not requested and (under strace) opens
#    no CEC node; then vivid's adapters as the lab configures them (first the TV alone, so the
#    playback adapter is unconfigured and must be left alone; then both) against cec-ctl, and the
#    adapters' state is unchanged by the probe.
set -euo pipefail
. "$HOME/.cargo/env"
cargo build -q -p inputcaps-cli
bin="$PWD/target/debug/inputcaps"
tmp="$(mktemp -d)"
trap 'sudo ir-keytable -s rc0 -p lirc >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
fail=0
sudo modprobe -r vivid 2>/dev/null || true   # a fresh, unconfigured CEC bus
for m in rc-loopback vivid; do sudo modprobe "$m"; done
sudo systemctl start lircd.socket lircd
sleep 1

# Probes must leave state alone: what a command prints before and after a probe must be the same.
unchanged() { # what, command…
  local what="$1"; shift
  if [ "$before" = "$("$@")" ]; then echo "ok   the probe left $what as it was"
  else echo "FAIL the probe changed $what"; fail=1; fi
}
protocols() { cat /sys/class/rc/rc*/protocols; }

# 1. IR.
sudo ir-keytable -s rc0 -p lirc >/dev/null
before="$(protocols)"
"$bin" probe --unbounded > "$tmp/ir1.json"
unchanged "the rc protocols" protocols
python3 scripts/sim/compare_remotes.py ir "$tmp/ir1.json" || fail=1
sudo ir-keytable -s rc0 -p nec,rc-6,lirc >/dev/null
before="$(protocols)"
"$bin" probe --unbounded > "$tmp/ir2.json"
unchanged "the rc protocols" protocols
python3 scripts/sim/compare_remotes.py ir "$tmp/ir2.json" || fail=1
sudo ir-keytable -s rc0 -p lirc >/dev/null

# 2. LIRC.
python3 scripts/sim/compare_remotes.py lirc "$tmp/ir1.json" || fail=1

# 3. CEC: not without --cec, and no CEC node opened.
python3 scripts/sim/compare_remotes.py no-cec "$tmp/ir1.json" || fail=1
sudo strace -f -qq -e trace=openat -o "$tmp/strace" "$bin" probe --unbounded >/dev/null
if grep -q '/dev/cec' "$tmp/strace"; then echo "FAIL a probe without --cec opened a CEC node"; fail=1
else echo "ok   a probe without --cec opens no CEC node"; fi
# The TV alone: the playback adapter is unconfigured.
adapters() { sudo cec-ctl -d0; sudo cec-ctl -d1; }
sudo cec-ctl -d0 --tv --vendor-id 0x00e091 >/dev/null   # a TV with a vendor id, for "the TV's vendor"
sleep 1
before="$(adapters)"
sudo "$bin" probe --unbounded --cec > "$tmp/cec1.json"
unchanged "the CEC adapters (TV only; playback unconfigured)" adapters
python3 scripts/sim/compare_remotes.py cec "$tmp/cec1.json" || fail=1
# Both: the vivid HDMI input connected to its output gives the playback side 1.0.0.0.
v4l2-ctl -d0 --set-ctrl hdmi_000_0_is_connected_to=2
sleep 1
sudo cec-ctl -d1 --playback --osd-name LabPlayer >/dev/null
sleep 2
before="$(adapters)"
sudo "$bin" probe --unbounded --cec > "$tmp/cec2.json"
unchanged "the CEC adapters (both configured)" adapters
python3 scripts/sim/compare_remotes.py cec "$tmp/cec2.json" || fail=1

[ $fail -eq 0 ] && echo "gate-remotes: PASS" || echo "gate-remotes: FAIL"
exit $fail

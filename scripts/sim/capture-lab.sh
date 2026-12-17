#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# capture-lab.sh — the lab guest's committed fixtures (PLAN 1.6, 2.6). Runs inside the guest only.
# Usage: scripts/lab.sh run 'bash scripts/sim/capture-lab.sh'
#   lab-base  the guest with no simulated device (QEMU's own keyboard, tablet and mouse; rc-loopback; vivid)
#   lab-sim   the same with every simulated kind of scripts/sim/simdev.py plugged in, lircd running,
#             rc0's nec and rc-6 protocols on, and vivid's CEC bus configured (a TV and a playback
#             device), captured with the CEC opt-in
set -euo pipefail
. "$HOME/.cargo/env"
cargo build -q -p inputcaps-cli
bin=target/debug/inputcaps
for m in uhid uinput rc-loopback vivid; do sudo modprobe "$m"; done
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"; sudo pkill -f scripts/sim/simdev.py || true' EXIT
fixture() { # label [capture options]
  local tarball; tarball="$(sg video -c "$bin capture --out $tmp --label $*")"
  rm -rf "tests/fixtures/$1"
  "$bin" import "$tarball" "tests/fixtures/$1"
}
sudo modprobe -r vivid 2>/dev/null || true; sudo modprobe vivid   # an unconfigured CEC bus
sudo ir-keytable -s rc0 -p lirc >/dev/null
sudo systemctl stop lircd.socket lircd
fixture lab-base
# Remotes for lab-sim: lircd, two IR protocols, and the CEC bus as the remotes gate sets it up.
sudo systemctl start lircd.socket lircd
sudo ir-keytable -s rc0 -p nec,rc-6,lirc >/dev/null
v4l2-ctl -d0 --set-ctrl hdmi_000_0_is_connected_to=2
sudo cec-ctl -d0 --tv --vendor-id 0x00e091 >/dev/null
sleep 1
sudo cec-ctl -d1 --playback --osd-name LabPlayer >/dev/null
sleep 2
sudo python3 scripts/sim/simdev.py xbox steam dualsense switchpro 8bitdo keyboard mouse --seconds 30 &
sleep 3
fixture lab-sim --cec
sudo ir-keytable -s rc0 -p lirc >/dev/null
sudo pkill -f scripts/sim/simdev.py || true
wait || true
# The passivity check, on a capture and on a probe: event nodes are opened read-only for two ioctls
# and nothing else; no other device node is opened, no event is read, nothing is written.
sudo python3 scripts/sim/simdev.py xbox steam dualsense switchpro 8bitdo keyboard mouse --seconds 20 &
sleep 3
trace="openat,ioctl,read,readv,write,writev,close"
strace -f -qq -e trace="$trace" -o "$tmp/strace-capture" "$bin" capture --out "$tmp" --label strace >/dev/null
python3 scripts/sim/check-passive.py "$tmp/strace-capture"
strace -f -qq -e trace="$trace" -o "$tmp/strace-probe" "$bin" probe --unbounded >/dev/null
python3 scripts/sim/check-passive.py "$tmp/strace-probe"
sudo pkill -f scripts/sim/simdev.py || true
wait || true
ls tests/fixtures

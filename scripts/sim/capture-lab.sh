#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# capture-lab.sh — the lab guest's committed fixtures (PLAN 1.6, 2.6). Runs inside the guest only.
# Usage: scripts/lab.sh run 'bash scripts/sim/capture-lab.sh'
#   lab-base  the guest with no simulated device (QEMU's own keyboard, tablet and mouse; rc-loopback; vivid)
#   lab-sim   the same with every simulated kind of scripts/sim/simdev.py plugged in
set -euo pipefail
. "$HOME/.cargo/env"
cargo build -q -p inputcaps-cli
bin=target/debug/inputcaps
for m in uhid uinput rc-loopback vivid; do sudo modprobe "$m"; done
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"; sudo pkill -f scripts/sim/simdev.py || true' EXIT
fixture() { # label
  local tarball; tarball="$("$bin" capture --out "$tmp" --label "$1")"
  rm -rf "tests/fixtures/$1"
  "$bin" import "$tarball" "tests/fixtures/$1"
}
fixture lab-base
sudo python3 scripts/sim/simdev.py xbox steam dualsense switchpro 8bitdo keyboard mouse --seconds 30 &
sleep 3
fixture lab-sim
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

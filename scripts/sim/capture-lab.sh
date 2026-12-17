#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# capture-lab.sh — the lab guest's committed fixtures (PLAN 1.6). Runs inside the guest only.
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
sudo python3 scripts/sim/simdev.py xbox steam dualsense keyboard mouse --seconds 30 &
sleep 3
fixture lab-sim
sudo pkill -f scripts/sim/simdev.py || true
wait || true
# The passivity check: a capture opens no device node and reads no event.
strace -f -qq -e trace=openat -o "$tmp/strace" "$bin" capture --out "$tmp" --label strace >/dev/null
if grep -E '"/dev/' "$tmp/strace" | grep -v ENOENT; then
  echo "capture-lab: FAIL: the capture opened a device node" >&2; exit 1
fi
echo "capture-lab: passive (no /dev node opened)"
ls tests/fixtures

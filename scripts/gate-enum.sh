#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# gate-enum.sh — the phase 2 gate (PLAN 2.6). Runs inside the guest only:
#   scripts/lab.sh run 'bash scripts/gate-enum.sh'
# With every simulated device plugged in, compares a live probe with /proc/bus/input/devices,
# libinput list-devices, udev's joysticks and evtest (scripts/sim/compare_enum.py), then times a
# hotplug: a DualSense plugged in while `inputcaps watch` runs must arrive within one second. Last,
# Bluetooth pads as BlueZ carries them over uhid (scripts/sim/check_bluez.py).
set -euo pipefail
. "$HOME/.cargo/env"
cargo build -q -p inputcaps-cli
bin="$PWD/target/debug/inputcaps"
for m in uhid uinput rc-loopback vivid; do sudo modprobe "$m"; done
tmp="$(mktemp -d)"; trap 'sudo pkill -f scripts/sim/simdev.py || true; rm -rf "$tmp"' EXIT
fail=0
sudo python3 scripts/sim/simdev.py xbox steam dualsense switchpro 8bitdo keyboard mouse --seconds 40 >/dev/null &
sleep 3
sg input -c "$bin probe --unbounded" > "$tmp/snap.json"
sudo libinput list-devices > "$tmp/libinput.txt" 2>/dev/null
mkdir -p "$tmp/evtest"
for n in /dev/input/event*; do
  sudo timeout 1 evtest "$n" > "$tmp/evtest/$(basename "$n").txt" 2>&1 || true
done
python3 scripts/sim/compare_enum.py "$tmp/snap.json" "$tmp/libinput.txt" "$tmp/evtest" || fail=1
sudo pkill -f scripts/sim/simdev.py || true
wait || true
# Hotplug: the DualSense plugged in while a watch runs.
sleep 1
(sleep 2; sudo python3 scripts/sim/simdev.py dualsense --seconds 3 >/dev/null) &
line="$(sg input -c "timeout 10 $bin watch --count 1" 2>/dev/null | head -1)"
wait || true
ms="$(sed -n 's/.* after \([0-9]*\) ms: added \[\([^]]*054c:0ce6[^]]*\)\].*/\1/p' <<<"$line")"
if [ -n "$ms" ] && [ "$ms" -le 1000 ]; then
  echo "hotplug: ok (the DualSense arrived $ms ms after its node appeared)"
else
  echo "hotplug: FAIL ($line)"; fail=1
fi
# Bluetooth over uhid: pads made as BlueZ makes them, a remapper's and a USB one, before and after
# a reconnect. The second time they come in another order, so the kernel numbers them differently.
sleep 1
for run in "before btle btclassic ipbt 8bitdo" "after xbox 8bitdo ipbt btclassic btle"; do
  read -r label kinds <<<"$run"
  # shellcheck disable=SC2086
  sudo python3 scripts/sim/simdev.py $kinds --seconds 20 >/dev/null &
  sleep 3
  sg input -c "$bin probe --unbounded" > "$tmp/bluez-$label.json"
  sudo pkill -f scripts/sim/simdev.py || true
  wait || true
  sleep 1
done
python3 scripts/sim/check_bluez.py "$tmp/bluez-before.json" "$tmp/bluez-after.json" || fail=1
[ $fail -eq 0 ] && echo "gate-enum: PASS" || echo "gate-enum: FAIL"
exit $fail

#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# gate-depth.sh — the phase 3 gate (PLAN 3.7). Runs inside the guest only:
#   scripts/lab.sh run 'bash scripts/gate-depth.sh'
# 1. Every simulated pad family plugged in: driver, rumble, motion, touchpad, LEDs and battery
#    against sysfs, and the SDL GUID and mapping answer against SDL 3's own (scripts/sim/sdl-oracle.c)
#    for the same GUID and database: SDL's built-in one (bundled) plus a gate database that exercises
#    an exact match, a CRC-ignored match, a CRC mismatch, a CRC-specific line beating a CRC-less one,
#    a line for another platform and one with no platform (skipped in files).
# 2. A fallback: the Switch Pro bound to hid-generic (special drivers ignored), reported as one.
set -euo pipefail
. "$HOME/.cargo/env"
cargo build -q -p inputcaps-cli
bin="$PWD/target/debug/inputcaps"
special=/sys/module/hid/parameters/ignore_special_drivers
tmp="$(mktemp -d)"
trap 'sudo pkill -f scripts/sim/simdev.py || true; echo 0 | sudo tee "$special" >/dev/null; rm -rf "$tmp"' EXIT
cc -O2 -o "$tmp/sdl-oracle" scripts/sim/sdl-oracle.c $(pkg-config --cflags --libs sdl3)
for m in uhid uinput hid_nintendo hid_playstation; do sudo modprobe "$m"; done
fail=0

sudo python3 scripts/sim/simdev.py xbox steam dualsense switchpro 8bitdo keyboard mouse --seconds 40 >/dev/null &
sleep 4
sg input -c "$tmp/sdl-oracle" > "$tmp/oracle0.txt"
# The gate database, from the GUIDs SDL reports for the simulated pads.
python3 - "$tmp/oracle0.txt" > "$tmp/gate-db.txt" <<'EOF'
import sys
joys = [l.split(" ", 3) for l in open(sys.argv[1]) if l.startswith("joystick ")]
def guid(vidpid):
    return next(j[2] for j in joys if j[2][8:12] + j[2][16:20] == vidpid)
def crc(g, c):
    return g[:4] + f"{c & 0xff:02x}{c >> 8:02x}" + g[8:]
body = "a:b0,b:b1,x:b2,y:b3,leftx:a0,lefty:a1"
ds, sw, eb, xb = guid("4c05e60c"), guid("7e050920"), guid("c82d0160"), guid("5e04120b")
print("# InputCaps phase 3 gate database (generated)")
print(f"{ds},gate-exact,{body},platform:Linux,")
print(f"{crc(sw, 0)},gate-crc-ignored,{body},hint:!SDL_GAMECONTROLLER_USE_BUTTON_LABELS:=1,platform:Linux,")
wrong = (int(eb[6:8] + eb[4:6], 16) + 1) & 0xffff or 1
print(f"{crc(eb, wrong)},gate-crc-mismatch,{body},platform:Linux,")
# A CRC-less line, then a CRC-specific one for the same pad: SDL takes the CRC-specific one.
print(f"{crc(eb, 0)},gate-crc-less,{body},platform:Linux,")
print(f"{eb},gate-crc-specific,{body},platform:Linux,")
print(f"{xb},gate-windows,{body},platform:Windows,")
# A file line without platform: SDL_AddGamepadMappingsFromFile skips it.
print(f"{xb},gate-no-platform,{body},")
EOF
cat "$tmp/gate-db.txt"
sg input -c "$tmp/sdl-oracle --db $tmp/gate-db.txt" > "$tmp/oracle.txt"
sg input -c "$bin probe --unbounded --mappings $tmp/gate-db.txt" > "$tmp/snap.json"
python3 scripts/sim/compare_depth.py "$tmp/snap.json" "$tmp/oracle.txt" "$tmp/gate-db.txt" || fail=1
sudo pkill -f scripts/sim/simdev.py || true
wait || true

# The fallback: the HID core told to ignore special drivers, so hid-generic keeps the Switch Pro
# (as on a kernel without hid-nintendo).
sleep 1
echo 1 | sudo tee "$special" >/dev/null
sudo python3 scripts/sim/simdev.py switchpro --seconds 10 >/dev/null &
sleep 3
sg input -c "$tmp/sdl-oracle" > "$tmp/oracle-fb.txt"
sg input -c "$bin probe --unbounded" > "$tmp/snap-fb.json"
python3 scripts/sim/compare_depth.py "$tmp/snap-fb.json" "$tmp/oracle-fb.txt" /dev/null \
  --expect-fallback 057e:2009 || fail=1
sudo pkill -f scripts/sim/simdev.py || true
wait || true
echo 0 | sudo tee "$special" >/dev/null

[ $fail -eq 0 ] && echo "gate-depth: PASS" || echo "gate-depth: FAIL"
exit $fail

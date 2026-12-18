#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# gate-diag.sh — the phase 5 gate (PLAN 5.5). Runs inside the guest only:
#   scripts/lab.sh run 'bash scripts/gate-diag.sh'
# Each check fires in its lab scenario and stays silent in the clean one:
#   clean          xbox, dualsense, switchpro, keyboard, mouse: no finding on any of them
#   duplicate      dualsense + Steam's virtual pad (IceBreaker's headline scenario)
#   unmapped       a flight stick SDL's database doesn't know
#   fallback       the Switch Pro on hid-generic (special drivers ignored)
#   InputPlumber   a process named inputplumber + a uinput pad: grabbed; then the pad's nodes
#                  closed: hidden by the remapper
#   seat           a pad's nodes closed with no remapper running: no access
#   low battery    the DualSense at level 1 (15 %)
#   slow link      a USB HID mouse gadget (dummy_hcd) at full speed, 10 ms; silent at high speed
#   IR off         rc-loopback with only lirc enabled and lircd stopped; silent with nec on
#   CEC            vivid's playback adapter without and with remote-control pass-through
#   sandbox        a /.flatpak-info without --device=input
#   drift          (opt-in) the xbox pad's left stick resting off centre: EVIOCGABS alone, then a
#                  500 ms sample under strace (reads on the pad's node only, never the keyboard's)
# Plus: the explain report names each finding's layer; no probe without --drift reads drift.
set -euo pipefail
. "$HOME/.cargo/env"
cargo build -q -p inputcaps-cli
bin="$PWD/target/debug/inputcaps"
special=/sys/module/hid/parameters/ignore_special_drivers
tmp="$(mktemp -d)"
cleanup() {
  sudo pkill -f scripts/sim/simdev.py || true
  sudo pkill -x inputplumber || true
  echo 0 | sudo tee "$special" >/dev/null
  sudo rm -f /.flatpak-info
  ungadget 2>/dev/null || true
  sudo ir-keytable -s rc0 -p lirc >/dev/null 2>&1 || true
  rm -rf "$tmp"
}
trap cleanup EXIT
for m in uhid uinput hid_nintendo hid_playstation rc-loopback; do sudo modprobe "$m"; done
fail=0
cmp() { python3 scripts/sim/compare_diag.py "$@" || fail=1; }
sim() { sudo python3 scripts/sim/simdev.py "$@" --seconds 30 >/dev/null & sleep 3; }
unsim() { sudo pkill -f scripts/sim/simdev.py || true; wait 2>/dev/null || true; sleep 1; }
probe() { "$bin" probe --unbounded "$@"; }
XBOX=045e:0b12 DS=054c:0ce6 SW=057e:2009 STEAM=28de:11ff STICK=1209:0003 KBD=1209:0001 MOUSE=1209:0002
node_of() { # vid:pid -> its event nodes
  local v="${1%%:*}" p="${1##*:}"
  for d in /sys/class/input/event*; do
    [ "$(cat "$d/device/id/vendor")" = "$v" ] && [ "$(cat "$d/device/id/product")" = "$p" ] && echo "/dev/input/${d##*/}"
  done
}

# Clean.
sim xbox dualsense switchpro keyboard mouse
probe > "$tmp/clean.json"
cmp "$tmp/clean.json" clean --clean "$XBOX,$DS,$SW,$KBD,$MOUSE" \
  --silent DUPLICATE_INPUT --silent HIDDEN_BY_REMAPPER --silent GRABBED_DEVICE --silent NODE_NO_ACCESS \
  --silent STICK_DRIFT --silent SANDBOX_NO_INPUT_DEVICES
# No drift field without the opt-in.
python3 -c 'import json,sys; s=json.load(open(sys.argv[1])); sys.exit(any("drift" in d for d in s["devices"]))' "$tmp/clean.json" \
  && echo "ok   clean: no drift read without --drift" || { echo "FAIL clean: drift read without --drift"; fail=1; }
unsim

# Duplicate input: the DualSense and Steam's virtual pad.
sim dualsense steam
probe > "$tmp/dup.json"
cmp "$tmp/dup.json" duplicate --shadow "$STEAM=$DS" --fires "DUPLICATE_INPUT@$DS" \
  --related "DUPLICATE_INPUT@$DS=$STEAM" --silent "GRABBED_DEVICE@$DS" --silent "DUPLICATE_INPUT@$STEAM"
"$bin" explain --unbounded --class gamepad > "$tmp/explain.txt"
if grep -q "DUPLICATE_INPUT  layer: remapper" "$tmp/explain.txt" && grep -q "shadow of" "$tmp/explain.txt" \
   && grep -q "path sdl:" "$tmp/explain.txt"; then echo "ok   explain: finding with its layer, shadow link, paths"
else echo "FAIL explain report"; cat "$tmp/explain.txt"; fail=1; fi
unsim

# Unmapped controller.
sim stick
probe > "$tmp/unmapped.json"
cmp "$tmp/unmapped.json" unmapped --fires "UNMAPPED_CONTROLLER@$STICK"
unsim

# Fallback driver.
echo 1 | sudo tee "$special" >/dev/null
sim switchpro
probe > "$tmp/fallback.json"
cmp "$tmp/fallback.json" fallback --fires "FALLBACK_DRIVER@$SW"
unsim
echo 0 | sudo tee "$special" >/dev/null

# InputPlumber: a stand-in process (only its name is read) and a uinput pad it would have made.
cp /bin/sleep "$tmp/inputplumber"
"$tmp/inputplumber" 120 &
sim dualsense xbox
probe > "$tmp/ip.json"
cmp "$tmp/ip.json" inputplumber --shadow "$XBOX=$DS" --fires "GRABBED_DEVICE@$DS" --silent "DUPLICATE_INPUT@$DS"
for n in $(node_of "$DS"); do sudo chmod 000 "$n"; done
probe > "$tmp/hidden.json"
cmp "$tmp/hidden.json" hidden --fires "HIDDEN_BY_REMAPPER@$DS" --silent "NODE_NO_ACCESS@$DS"
unsim
pkill -x inputplumber || true

# Seat: a pad's nodes closed, no remapper.
sim xbox
for n in $(node_of "$XBOX"); do sudo chmod 000 "$n"; done
probe > "$tmp/seat.json"
cmp "$tmp/seat.json" seat --fires "NODE_NO_ACCESS@$XBOX" --silent "HIDDEN_BY_REMAPPER@$XBOX"
unsim

# Low battery.
sim dualsense --battery 1
probe > "$tmp/battery.json"
cmp "$tmp/battery.json" battery --fires "LOW_BATTERY@$DS"
unsim

# Slow link: a USB HID mouse gadget on dummy_hcd, full speed (f_hid's default 10 ms interval);
# then at high speed (1 ms), silent.
SLOW=1209:0004
gadget() { # full|high
  local g=/sys/kernel/config/usb_gadget/inputcapslab
  ungadget
  sudo modprobe -r dummy_hcd 2>/dev/null || true
  if [ "$1" = full ]; then sudo modprobe dummy_hcd is_high_speed=0; else sudo modprobe dummy_hcd; fi
  sudo modprobe libcomposite; sudo modprobe usb_f_hid
  # A boot mouse: three buttons, X, Y and wheel.
  printf '\x05\x01\x09\x02\xa1\x01\x09\x01\xa1\x00\x05\x09\x19\x01\x29\x03\x15\x00\x25\x01\x95\x03\x75\x01\x81\x02\x95\x01\x75\x05\x81\x03\x05\x01\x09\x30\x09\x31\x09\x38\x15\x81\x25\x7f\x75\x08\x95\x03\x81\x06\xc0\xc0' > "$tmp/rdesc"
  sudo sh -c "
    mkdir -p $g/strings/0x409 $g/functions/hid.usb0 $g/configs/c.1
    echo 0x1209 > $g/idVendor; echo 0x0004 > $g/idProduct
    echo 'InputCaps Lab' > $g/strings/0x409/manufacturer
    echo 'InputCaps Lab USB Mouse' > $g/strings/0x409/product
    echo 2 > $g/functions/hid.usb0/protocol; echo 1 > $g/functions/hid.usb0/subclass
    echo 4 > $g/functions/hid.usb0/report_length
    cat $tmp/rdesc > $g/functions/hid.usb0/report_desc
    ln -s $g/functions/hid.usb0 $g/configs/c.1/
    ls /sys/class/udc | head -n1 > $g/UDC"
  sleep 3
}
ungadget() {
  local g=/sys/kernel/config/usb_gadget/inputcapslab
  [ -d "$g" ] || return 0
  sudo sh -c "echo '' > $g/UDC 2>/dev/null; rm -f $g/configs/c.1/hid.usb0; rmdir $g/configs/c.1 $g/functions/hid.usb0 $g/strings/0x409 $g 2>/dev/null" || true
}
gadget full
probe > "$tmp/link-slow.json"
cmp "$tmp/link-slow.json" slow-link --fires "SLOW_LINK@$SLOW"
gadget high
probe > "$tmp/link-fast.json"
cmp "$tmp/link-fast.json" fast-link --silent "SLOW_LINK@$SLOW"
ungadget
sudo modprobe -r dummy_hcd 2>/dev/null || true

# IR protocol off: only lirc, lircd stopped; then nec on.
sudo systemctl stop lircd.socket lircd 2>/dev/null || true
sudo ir-keytable -s rc0 -p lirc >/dev/null
probe > "$tmp/ir-off.json"
cmp "$tmp/ir-off.json" ir-off --fires IR_PROTOCOL_OFF
sudo ir-keytable -s rc0 -p nec,lirc >/dev/null
probe > "$tmp/ir-on.json"
cmp "$tmp/ir-on.json" ir-on --silent IR_PROTOCOL_OFF
sudo ir-keytable -s rc0 -p lirc >/dev/null

# CEC: vivid's playback adapter without, then with, remote-control pass-through.
sudo modprobe -r vivid 2>/dev/null || true
sudo modprobe vivid
sleep 1
v4l2-ctl -d0 --set-ctrl hdmi_000_0_is_connected_to=2
sudo cec-ctl -d0 --tv >/dev/null
sudo cec-ctl -d1 --playback --no-rc-passthrough >/dev/null
sleep 2
sudo "$bin" probe --unbounded --cec > "$tmp/cec-off.json"
cmp "$tmp/cec-off.json" cec-off --fires CEC_KEYS_NOT_FORWARDED
sudo cec-ctl -d1 --playback >/dev/null   # cec-ctl allows pass-through unless told otherwise
sleep 2
sudo "$bin" probe --unbounded --cec > "$tmp/cec-on.json"
cmp "$tmp/cec-on.json" cec-on --silent CEC_KEYS_NOT_FORWARDED

# Sandbox: a Flatpak without --device=input.
printf '[Application]\nname=org.example.Lab\n\n[Context]\nshared=network;\n' | sudo tee /.flatpak-info >/dev/null
probe > "$tmp/sandbox.json"
cmp "$tmp/sandbox.json" sandbox --fires SANDBOX_NO_INPUT_DEVICES
sudo rm -f /.flatpak-info

# Stick drift (opt-in): EVIOCGABS alone, then a sample under strace.
sim xbox keyboard --drift
probe --drift 0 > "$tmp/drift0.json"
cmp "$tmp/drift0.json" drift-rest --fires "STICK_DRIFT@$XBOX" --silent "STICK_DRIFT@$KBD"
strace -f -qq -e trace=openat,ioctl,read,readv,write,writev,close -o "$tmp/strace" \
  "$bin" probe --unbounded --drift 500 > "$tmp/drift.json"
cmp "$tmp/drift.json" drift-sample --fires "STICK_DRIFT@$XBOX"
allow=()
for n in $(node_of "$XBOX"); do allow+=(--allow-reads "$n"); done
python3 scripts/sim/check-passive.py "$tmp/strace" "${allow[@]}" || fail=1
unsim
sim dualsense
probe --drift 0 > "$tmp/drift-clean.json"
cmp "$tmp/drift-clean.json" drift-clean --silent "STICK_DRIFT@$DS"
unsim

[ $fail -eq 0 ] && echo "gate-diag: PASS" || echo "gate-diag: FAIL"
exit $fail

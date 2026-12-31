#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# usb-pad.sh — a simulated USB gamepad for another lab guest (the Windows one), over usbredir.
# Runs inside the InputCaps lab guest only:
#   scripts/lab.sh run 'bash scripts/sim/usb-pad.sh up plain'   # or: up ids
#   scripts/lab.sh run 'bash scripts/sim/usb-pad.sh press 20'   # button 1 on and off, for 20 seconds
#   scripts/lab.sh run 'bash scripts/sim/usb-pad.sh down'
#
# `up` makes a USB HID gadget on this guest's own simulated bus (dummy_hcd) and offers that one
# device with usbredirect. The other guest's QEMU connects to it and sees an ordinary USB device
# (icesuite-lab: win11-dev.sh usb attach). The port listens only on this guest's address on the
# lab's network, and usbredirect ends when the connection closes: run `up` again before the next
# attach. It also ends by itself after 30 minutes. `down` ends it in every case and removes the
# gadget; `up` does the same first, and when anything in it fails.
#
# Pads (pid.codes test ids, no real maker's):
#   plain  1209:0005  one input report, no ids: 16 buttons, a hat, four axes (7 bytes)
#   ids    1209:0006  input reports 1 (16 buttons, four axes: 6 bytes) and 2 (vendor page, 62 bytes),
#                     output report 3 (vendor, 47 bytes), feature report 5 (vendor, 40 bytes)
set -euo pipefail
G=/sys/kernel/config/usb_gadget/inputcapspad
UNIT=inputcaps-usbredir
PORT=47001
# Every command, `down` included: none of this belongs on a real machine.
case "$(hostname)" in lab-*) ;; *) echo "usb-pad: runs only inside a lab guest" >&2; exit 1 ;; esac
usage() { echo "usage: usb-pad.sh up plain|ids | press [SECONDS] | down | status" >&2; exit 2; }

address() { # this guest's own address on the lab's (private) network; refused anywhere else
  local a
  a="$(ip -4 -o addr show scope global | awk '{sub(/\/.*/, "", $4); print $4; exit}')"
  case "$a" in
    192.168.* | 10.* | 172.1[6-9].* | 172.2[0-9].* | 172.3[01].*) echo "$a" ;;
    *) echo "usb-pad: no private address to listen on" >&2; return 1 ;;
  esac
}

down() {
  sudo systemctl stop "$UNIT" 2>/dev/null || true
  sudo systemctl reset-failed "$UNIT" 2>/dev/null || true
  # Anything started by hand, or left by a unit that didn't stop.
  sudo pkill -x usbredirect 2>/dev/null || true
  if [ -d "$G" ]; then
    sudo sh -c "echo '' > $G/UDC; rm -f $G/configs/c.1/hid.usb0
      rmdir $G/configs/c.1 $G/functions/hid.usb0 $G/strings/0x409 $G" 2>/dev/null || true
  fi
  sudo modprobe -r dummy_hcd 2>/dev/null || true
}

gone() { # true when nothing of `up` is left
  [ ! -d "$G" ] && ! pgrep -x usbredirect >/dev/null && ! ss -Hltn "sport = :$PORT" | grep -q .
}

descriptor() {
  case "$1" in
    plain) printf '%b' '\x05\x01\x09\x05\xa1\x01' \
      '\x05\x09\x19\x01\x29\x10\x15\x00\x25\x01\x75\x01\x95\x10\x81\x02' \
      '\x05\x01\x09\x39\x15\x00\x25\x07\x35\x00\x46\x3b\x01\x65\x14\x75\x04\x95\x01\x81\x42' \
      '\x65\x00\x75\x04\x95\x01\x81\x03' \
      '\x05\x01\x09\x30\x09\x31\x09\x32\x09\x35\x15\x00\x26\xff\x00\x75\x08\x95\x04\x81\x02' '\xc0' ;;
    ids) printf '%b' '\x05\x01\x09\x05\xa1\x01' \
      '\x85\x01\x05\x09\x19\x01\x29\x10\x15\x00\x25\x01\x75\x01\x95\x10\x81\x02' \
      '\x05\x01\x09\x30\x09\x31\x09\x32\x09\x35\x15\x00\x26\xff\x00\x75\x08\x95\x04\x81\x02' \
      '\x85\x02\x06\x00\xff\x09\x20\x95\x3e\x81\x02' \
      '\x85\x03\x09\x21\x95\x2f\x91\x02' '\x85\x05\x09\x22\x95\x28\xb1\x02' '\xc0' ;;
  esac
}

up() {
  local pad="$1" pid len addr tmp
  case "$pad" in plain) pid=0005 len=7 ;; ids) pid=0006 len=64 ;; *) usage ;; esac
  addr="$(address)"
  down
  trap 'down; echo "usb-pad: up failed, cleaned up" >&2' ERR
  sudo modprobe dummy_hcd
  sudo modprobe libcomposite
  sudo modprobe usb_f_hid
  tmp="$(mktemp)"
  descriptor "$pad" > "$tmp"
  sudo sh -ec "
    mkdir -p $G/strings/0x409 $G/functions/hid.usb0 $G/configs/c.1
    echo 0x1209 > $G/idVendor; echo 0x$pid > $G/idProduct; echo 0x0100 > $G/bcdDevice
    echo 'InputCaps Lab' > $G/strings/0x409/manufacturer
    echo 'InputCaps Lab USB Pad ($pad)' > $G/strings/0x409/product
    echo 0 > $G/functions/hid.usb0/protocol; echo 0 > $G/functions/hid.usb0/subclass
    echo $len > $G/functions/hid.usb0/report_length
    cat $tmp > $G/functions/hid.usb0/report_desc
    ln -s $G/functions/hid.usb0 $G/configs/c.1/
    ls /sys/class/udc | head -n1 > $G/UDC"
  rm -f "$tmp"
  sleep 2
  [ "${NO_OFFER:-}" = 1 ] && { echo "pad: 1209:$pid here only"; return; }
  sudo systemd-run -q --unit="$UNIT" -p RuntimeMaxSec=1800 usbredirect --device "1209:$pid" --as "$addr:$PORT"
  sleep 2
  systemctl is-active --quiet "$UNIT"
  echo "pad: 1209:$pid offered on $addr:$PORT"
}

press() { # button 1 pressed for half a second and released for half, over and over (plain pad)
  local secs="${1:-10}" node i
  [[ "$secs" =~ ^[0-9]+$ ]] || usage
  grep -qi 0005 "$G/idProduct" 2>/dev/null || { echo "usb-pad: no plain pad is up" >&2; return 1; }
  node="$(ls /dev/hidg* 2>/dev/null | head -n1)"
  [ -n "$node" ] || { echo "usb-pad: no gadget node" >&2; return 1; }
  # Hat 15 is centred, the axes rest at 128. The write blocks until the host polls, hence timeout.
  for ((i = 0; i < secs; i++)); do
    printf '\x01\x00\x0f\x80\x80\x80\x80' | sudo timeout 2 tee "$node" >/dev/null
    sleep 0.5
    printf '\x00\x00\x0f\x80\x80\x80\x80' | sudo timeout 2 tee "$node" >/dev/null
    sleep 0.5
  done
  echo "usb-pad: pressed button 1 $secs times"
}

case "${1:-}" in
  press) press "${2:-}" ;;
  up) up "${2:-}" ;;
  down) down; sleep 1; gone && echo "usb-pad: down" || { echo "usb-pad: SOMETHING IS LEFT" >&2; exit 1; } ;;
  status) gone && echo "usb-pad: down" || { systemctl is-active "$UNIT" || true; ss -Hltn "sport = :$PORT"; } ;;
  *) usage ;;
esac

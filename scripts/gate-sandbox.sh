#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# Adapted from AudioCaps main (commit 6f0fa63) scripts/gate-sandbox.sh; input devices and plugs
# instead of sound sockets, and every run checked against an expectation.
# Phase 6 sandbox release gate. Uses the release build copied to ~/portable (inputcaps,
# libinputcaps.so.1; see docs/LAB.md). Simulated pads and a keyboard run during the probes.
#
#   setup-flatpak  install flatpak and the freedesktop 24.08 runtime        (lab-inputcaps-main)
#   flatpak        build the test app and probe without, then with, the input permissions
#   setup-snap     install snapd and core24; the lab user joins `input`     (lab-inputcaps-snap)
#   snap           pack a strict snap and probe with no plugs, joystick, then every plug
#   summary        print every run's summary line
#
# Checks: the library never fails in a sandbox; what is hidden is `not_granted` with the
# devices it hides; the missing permission is named with its fix; granting it shows the devices.
set -euo pipefail
cd "$(dirname "$0")/.."
SRC="$PWD"
P="$HOME/portable"
W="$HOME/sandbox-gate"
APP=io.github.stealthx3.InputCapsProbe
SNAP=inputcaps-probe
mkdir -p "$W"
fail=0

summarize() { # $1 label, $2 snapshot json -> one JSON line
  python3 - "$1" "$2" <<'PY'
import json, sys
label, path = sys.argv[1], sys.argv[2]
try:
    s = json.load(open(path))
except Exception as e:
    print(json.dumps({"label": label, "error": str(e)})); sys.exit(0)
env = s.get("environment") or {}
sb = env.get("sandbox", {})
v = sb.get("value", {}) if sb.get("state") == "known" else {}
def primary(d):
    for n in d.get("nodes", []):
        if n.get("kind") == "evdev" and n.get("role") == "primary":
            a = n.get("access", {})
            return a.get("state") if a.get("state") != "unknown" else "unknown:" + a.get("reason", "?")
    return None
def cls(d):
    c = d.get("class", {})
    return c.get("value") if c.get("state") == "known" else "unknown"
devs = s.get("devices", [])
os_ = env.get("os", {})
print(json.dumps({
    "os": os_.get("value", {}).get("id") if os_.get("state") == "known" else None,
    "label": label,
    "sandbox": v.get("kind", "none"),
    "granted": v.get("granted", v.get("connected", [])),
    "missing": {g["permission"]: len(g.get("hides", [])) for g in v.get("missing", [])},
    "devices": len(devs),
    "classes": sorted(cls(d) for d in devs),
    "pads_read": sum(1 for d in devs if cls(d) in ("gamepad", "joystick") and primary(d) == "read"),
    "others_read": sum(1 for d in devs if cls(d) not in ("gamepad", "joystick") and primary(d) == "read"),
    "nodes": sorted({str(primary(d)) for d in devs}),
    "findings": sorted({f["code"] for f in s.get("findings", [])}),
    # The Bluetooth LE pad (simdev.py btle): what it is taken for, and its id.
    "ble_pad": sorted([d["id"], d["transport"].get("value"), d["origin"]]
                      for d in devs if d["id"].endswith("/2dc8:6001")),
}, sort_keys=True))
PY
}

record() { # $1 label, then the command printing a snapshot
  local label="$1"; shift
  local st
  if "$@" > "$W/$label.json" 2> "$W/$label.err"; then st=ok; else st="exit:$?"; fi
  summarize "$label" "$W/$label.json" > "$W/$label.summary"
  echo "$label: $st $(cat "$W/$label.summary")"
  [ "$st" = ok ] || { echo "FAIL $label: exit status"; fail=1; }
}

expect() { # $1 label, $2 python expression over the summary `s`, $3 what it checks
  if python3 -c "import json,sys; s=json.load(open(sys.argv[1])); sys.exit(0 if ($2) else 1)" "$W/$1.summary"; then
    echo "ok   $1: $3"
  else
    echo "FAIL $1: $3"; fail=1
  fi
}

sims() { # simulated devices for the probes
  sudo pkill -f scripts/sim/simdev.py 2>/dev/null || true
  sudo python3 scripts/sim/simdev.py xbox --seconds 900 >/dev/null 2>&1 &
  sudo python3 scripts/sim/simdev.py keyboard --seconds 900 >/dev/null 2>&1 &
  sudo python3 scripts/sim/simdev.py btle --seconds 900 >/dev/null 2>&1 &
  sleep 3
}
unsims() { sudo pkill -f scripts/sim/simdev.py 2>/dev/null || true; }

cmd_setup-flatpak() {
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq flatpak >/dev/null
  flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
  flatpak --user install -y --noninteractive flathub org.freedesktop.Platform//24.08 >/dev/null
  echo "setup-flatpak: $(flatpak --version)"
}

cmd_flatpak() {
  local B="$W/fp-build" R="$W/fp-repo"
  rm -rf "${B:?}" "${R:?}"
  flatpak build-init "$B" "$APP" org.freedesktop.Platform org.freedesktop.Platform 24.08
  install -Dm755 "$P/inputcaps" "$B/files/bin/inputcaps"
  install -Dm755 "$P/libinputcaps.so.1" "$B/files/lib/libinputcaps.so.1"
  install -Dm644 "$SRC/examples/python/probe.py" "$B/files/share/inputcaps/probe.py"
  # Minimum permission set: none (packaging/flatpak/io.github.stealthx3.InputCapsProbe.yml).
  flatpak build-finish "$B" --command=inputcaps >/dev/null
  flatpak build-export "$R" "$B" >/dev/null
  flatpak --user remote-add --if-not-exists --no-gpg-verify inputcaps-local "$R"
  flatpak --user install -y --noninteractive --reinstall inputcaps-local "$APP" >/dev/null
  sims
  local run=(flatpak run --command=inputcaps)
  record host "$P/inputcaps" probe --unbounded
  record fp-none "${run[@]}" "$APP" probe --unbounded
  record fp-input "${run[@]}" --device=input "$APP" probe --unbounded
  record fp-all "${run[@]}" --device=all "$APP" probe --unbounded
  flatpak run --command=python3 --device=input --env=INPUTCAPS_LIB=/app/lib/libinputcaps.so.1 "$APP" \
    /app/share/inputcaps/probe.py > "$W/fp-python.txt" 2> "$W/fp-python.err" || true
  unsims
  expect host 's["sandbox"] == "none" and s["pads_read"] >= 1 and not s["missing"]' "baseline: pad readable, no sandbox"
  expect fp-none 's["sandbox"] == "flatpak" and s["missing"].get("--device=input", 0) >= 2' "--device=input missing, hiding the pad and keyboard"
  expect fp-none '"SANDBOX_PERMISSION_MISSING" in s["findings"] and s["pads_read"] == 0' "SANDBOX_PERMISSION_MISSING; nothing readable"
  expect fp-none 'all(n.startswith("unknown:not_granted") or n == "None" for n in s["nodes"])' "hidden nodes are unknown:not_granted"
  expect fp-input '"--device=input" not in s["missing"] and s["pads_read"] >= 1 and s["others_read"] >= 1' "--device=input shows the pad and keyboard"
  expect fp-input '"SANDBOX_PERMISSION_MISSING" not in s["findings"]' "no sandbox finding with --device=input"
  expect fp-input 's["classes"] == json.load(open(sys.argv[1].replace("fp-input", "host")))["classes"]' "classes match the host without the udev database"
  expect fp-all '"--device=input" not in s["missing"] and s["pads_read"] >= 1' "--device=all shows the pad"
  expect fp-input 's["os"] is not None and s["os"] == json.load(open(sys.argv[1].replace("fp-input", "host")))["os"]' "the host's OS, not the runtime's (/run/host/os-release)"
  local l
  expect host 'len(s["ble_pad"]) == 1 and s["ble_pad"][0][0].startswith("input:bluetooth-") and s["ble_pad"][0][1] == "bluetooth"' "baseline: the Bluetooth LE pad is a Bluetooth device"
  for l in fp-none fp-input fp-all; do
    expect "$l" "s[\"ble_pad\"] == json.load(open(sys.argv[1].replace(\"$l\", \"host\")))[\"ble_pad\"]" "the Bluetooth LE pad as on the host, same id"
  done
  if grep -q '^devices [1-9]' "$W/fp-python.txt"; then echo "ok   fp-python: the C ABI from Python in the sandbox"; else echo "FAIL fp-python"; tail -3 "$W/fp-python.err"; fail=1; fi
  [ "$fail" = 0 ] && echo "sandbox gate (flatpak): PASS" || { echo "sandbox gate (flatpak): FAIL"; exit 1; }
}

cmd_setup-snap() {
  # simdev.py needs uinput and uhid; Ubuntu keeps uhid in linux-modules-extra.
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq snapd python3 \
    "linux-modules-extra-$(uname -r)" >/dev/null
  sudo modprobe uinput; sudo modprobe uhid
  sudo usermod -aG input "$(id -un)"
  sudo systemctl enable --now snapd.socket snapd.apparmor >/dev/null 2>&1 || true
  sudo snap wait system seed.loaded
  snap list core24 >/dev/null 2>&1 || sudo snap install core24 >/dev/null
  echo "setup-snap: confinement $(snap debug confinement); log in again for the input group"
}

denials() { # AppArmor denials for the test snap since $1
  sudo journalctl -k --since "$1" 2>/dev/null \
    | grep -o 'apparmor="DENIED".*profile="snap\.inputcaps[^"]*".*name="[^"]*"' \
    | sed 's/.*operation="\([^"]*\)".*name="\([^"]*\)".*/\1 \2/' | sort | uniq -c | head -40 || true
}

cmd_snap() {
  local D="$W/snap-root"
  rm -rf "${D:?}"
  rm -f "${W:?}"/*.snap
  mkdir -p "$D/meta" "$D/bin" "$D/lib"
  install -m755 "$P/inputcaps" "$D/bin/inputcaps"
  install -m755 "$P/libinputcaps.so.1" "$D/lib/"
  python3 - "$SRC/packaging/snap/snapcraft.yaml" "$D/meta/snap.yaml" <<'PY'
import sys, re
body = open(sys.argv[1]).read().split("\nparts:")[0]  # snap.yaml: snapcraft.yaml without parts
body = re.sub(r"(?m)^\s*#.*\n", "", body)
open(sys.argv[2], "w").write(body + "architectures: [amd64]\n")
PY
  (cd "$W" && snap pack "$D" . >/dev/null)
  sudo snap remove --purge "$SNAP" >/dev/null 2>&1 || true
  sudo snap install --dangerous "$W"/${SNAP}_*.snap >/dev/null
  sims
  record snaphost "$P/inputcaps" probe --unbounded
  # No plugs at all, whatever auto-connected.
  for plug in joystick raw-input hardware-observe system-observe; do sudo snap disconnect "$SNAP:$plug" 2>/dev/null || true; done
  snap connections "$SNAP" > "$W/snap-none.connections"
  local t0; t0="$(date '+%Y-%m-%d %H:%M:%S')"
  record snap-none "$SNAP" probe --unbounded
  sleep 1; denials "$t0" > "$W/snap-none.denials"
  sudo snap connect "$SNAP:joystick"
  record snap-joystick "$SNAP" probe --unbounded
  # Which plug shows what tells a Bluetooth LE pad from a program's device: each on its own. raw-input comes
  # last, because the keyboard stays readable after it is disconnected.
  for plug in hardware-observe system-observe raw-input; do
    sudo snap connect "$SNAP:$plug"
    record "snap-joystick-$plug" "$SNAP" probe --unbounded
    sudo snap disconnect "$SNAP:$plug"
  done
  for plug in raw-input hardware-observe system-observe; do sudo snap connect "$SNAP:$plug"; done
  snap connections "$SNAP" > "$W/snap-full.connections"
  t0="$(date '+%Y-%m-%d %H:%M:%S')"
  record snap-full "$SNAP" probe --unbounded
  sleep 1; denials "$t0" > "$W/snap-full.denials"
  unsims
  expect snaphost 's["sandbox"] == "none" and s["pads_read"] >= 1 and s["others_read"] >= 1' "baseline: pad and keyboard readable"
  expect snap-none 's["sandbox"] == "snap" and s["missing"].get("joystick", 0) == s["devices"] >= 2' "joystick missing, hiding every device (sysfs refused too)"
  expect snap-none '"SANDBOX_PERMISSION_MISSING" in s["findings"] and s["pads_read"] == 0' "SANDBOX_PERMISSION_MISSING; the pad unreadable"
  expect snap-none '"NODE_NO_ACCESS" not in s["findings"] and s["nodes"] == ["unknown:not_granted"]' "refused nodes are not_granted, not blamed on the seat"
  expect snap-joystick '"joystick" not in s["missing"] and s["pads_read"] >= 1 and "joystick" in s["granted"]' "joystick shows the pad"
  expect snap-joystick '"SANDBOX_PERMISSION_MISSING" not in s["findings"] and s["missing"].get("raw-input", 0) >= 1' "no pad finding; raw-input missing, hiding the keyboard"
  expect snap-joystick '"NODE_NO_ACCESS" not in s["findings"]' "no seat finding for the keyboard"
  expect snap-full 'not s["missing"] and s["others_read"] >= 1 and "raw-input" in s["granted"]' "every plug: nothing missing, raw-input inferred"
  expect snap-full 's["devices"] == json.load(open(sys.argv[1].replace("snap-full", "snaphost")))["devices"]' "every plug: the same devices as the host"
  expect snaphost 'len(s["ble_pad"]) == 1 and s["ble_pad"][0][0].startswith("input:bluetooth-") and s["ble_pad"][0][1] == "bluetooth"' "baseline: the Bluetooth LE pad is a Bluetooth device"
  local l
  for l in snap-joystick-hardware-observe snap-full; do
    expect "$l" "s[\"ble_pad\"] == json.load(open(sys.argv[1].replace(\"$l\", \"snaphost\")))[\"ble_pad\"]" "the Bluetooth LE pad as on the host, same id"
  done
  echo "== snap-none denials"; cat "$W/snap-none.denials"
  echo "== snap-full denials"; cat "$W/snap-full.denials"
  [ "$fail" = 0 ] && echo "sandbox gate (snap): PASS" || { echo "sandbox gate (snap): FAIL"; exit 1; }
}

cmd_summary() {
  for f in "$W"/*.summary; do cat "$f"; done
  for e in "$W"/*.err; do [ -s "$e" ] && { echo "== $(basename "$e")"; tail -3 "$e"; }; done; true
}

"cmd_${1:?setup-flatpak|flatpak|setup-snap|snap|summary}"

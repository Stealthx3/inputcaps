#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""check_bluez.py — checks how a probe reads Bluetooth devices that BlueZ carries over uhid.

Usage: check_bluez.py BEFORE.json AFTER.json
Both are `inputcaps probe` snapshots with simdev.py's btle, btclassic, ipbt and 8bitdo plugged in; the
devices were unplugged and plugged in again in between. The BlueZ-style pads must be physical
Bluetooth devices, inferred, with the same id both times; the remapper-style pad and the uhid pad
that claims USB must stay virtual. Exit 1 with the reasons otherwise.
"""
import json
import sys

REAL = ["8BitDo SN30 Pro BLE", "8BitDo SN30 Pro BT"]
VIRTUAL = ["8BitDo SN30 Pro IP", "8BitDo SN30 Pro"]


def by_name(path):
    with open(path, encoding="utf-8") as f:
        snap = json.load(f)
    return {(d["identity"]["name"].get("value") or {}).get("plain"): d for d in snap["devices"]}


before, after = by_name(sys.argv[1]), by_name(sys.argv[2])
bad = []
for name in REAL + VIRTUAL:
    if name not in before or name not in after:
        bad.append(f"{name}: missing (before: {name in before}, after: {name in after})")
        continue
    a, b = before[name], after[name]
    transport, origin = a["transport"], a["origin"]
    if name in REAL:
        if transport.get("value") != "bluetooth" or transport.get("confidence") != "inferred":
            bad.append(f"{name}: transport {transport}")
        if origin != "physical":
            bad.append(f"{name}: origin {origin}")
        if not a["id"].startswith("input:bluetooth-") or a["id"] != b["id"]:
            bad.append(f"{name}: id {a['id']} before, {b['id']} after the reconnect")
    else:
        if transport.get("value") != "virtual":
            bad.append(f"{name}: transport {transport}")
        if not isinstance(origin, dict) or origin.get("virtual", {}).get("via") != "uhid":
            bad.append(f"{name}: origin {origin}")
        if not a["id"].startswith("input:virtual-"):
            bad.append(f"{name}: id {a['id']}")
if before.get(REAL[0], {}).get("id") == before.get(REAL[1], {}).get("id"):
    bad.append("the two BlueZ-style pads share an id")
if bad:
    print("bluez over uhid: FAIL")
    for line in bad:
        print("  " + line)
    sys.exit(1)
print("bluez over uhid: ok (LE and classic physical, inferred, ids kept across a reconnect; "
      "the remapper's pad and the USB one virtual)")

#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""compare_hid.py — one USB pad's HID summary on Windows against the same pad's on Linux.

Usage: compare_hid.py LINUX.json WINDOWS.json VID:PID
Both are `inputcaps probe` snapshots with usb-pad.sh's pad plugged in. Linux reads the report
descriptor itself, so it is the reference. Windows gives the report ids and one size per kind of
report, the largest; with several ids of a kind, its summary must be marked inferred.
Exit 1 with the differences, or when either side has no summary: a missing one is no pass.
"""
import json
import sys


def summary(path, ids):
    with open(path, encoding="utf-8-sig") as f:
        snap = json.load(f)
    want = [int(x, 16) for x in ids.split(":")]
    for d in snap["devices"]:
        got = [d["identity"][k].get("value") for k in ("vendor", "product")]
        if got == want:
            hid = d.get("hid") or {}
            if hid.get("state") != "known":
                sys.exit(f"{path}: {ids} has no HID summary: {hid}")
            return hid["value"], hid["confidence"]
    sys.exit(f"{path}: no device {ids}")


def by_kind(value):
    out = {}
    for r in value["reports"]:
        out.setdefault(r["kind"], {})[r["id"]] = r["bytes"]
    return out


linux, _ = summary(sys.argv[1], sys.argv[3])
windows, confidence = summary(sys.argv[2], sys.argv[3])
bad = []
for key in ("applications", "vendor_defined"):
    if linux[key] != windows[key]:
        bad.append(f"{key}: Linux {linux[key]}, Windows {windows[key]}")
a, b = by_kind(linux), by_kind(windows)
if a.keys() != b.keys():
    bad.append(f"kinds of report: Linux {sorted(a)}, Windows {sorted(b)}")
for kind in a.keys() & b.keys():
    if a[kind].keys() != b[kind].keys():
        bad.append(f"{kind} ids: Linux {sorted(a[kind])}, Windows {sorted(b[kind])}")
    largest = max(a[kind].values())
    if set(b[kind].values()) != {largest}:
        bad.append(f"{kind} size: Linux's largest {largest}, Windows {b[kind]}")
expected = "inferred" if any(len(ids) > 1 for ids in a.values()) else "measured"
if confidence != expected:
    bad.append(f"confidence: {confidence}, expected {expected}")
if bad:
    print(f"hid summary {sys.argv[3]}: FAIL")
    print("\n".join("  " + b for b in bad))
    sys.exit(1)
print(f"hid summary {sys.argv[3]}: ok ({', '.join(windows['applications'])}; "
      f"{sum(len(x) for x in b.values())} reports, {confidence})")

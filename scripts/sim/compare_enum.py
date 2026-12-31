#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""compare_enum.py — the phase 2 gate's comparison (PLAN 2.6). Runs inside the guest only.

Compares an `inputcaps probe` snapshot with the system's own tools on the same devices:
  - every event node in /proc/bus/input/devices belongs to exactly one InputCaps device;
  - each device libinput lists has a compatible class (keyboard, pointer, touch, tablet);
  - every joystick udev marks is a gamepad or joystick device;
  - for each event node evtest reads: name, bus, vendor, product, version and every absolute axis's
    min, max, fuzz, flat and resolution are the same.
Usage: compare_enum.py SNAPSHOT.json LIBINPUT.txt EVTEST_DIR
"""
import glob
import json
import os
import re
import sys

snap = json.load(open(sys.argv[1]))
libinput = open(sys.argv[2]).read()
evtest_dir = sys.argv[3]
fails = []
checks = 0

node_dev = {}
for d in snap["devices"]:
    for n in d["nodes"]:
        if n["path"] in node_dev:
            fails.append(f"{n['path']} in two devices")
        node_dev[n["path"]] = d

# 1. /proc/bus/input/devices
proc = open("/proc/bus/input/devices").read()
for block in proc.strip().split("\n\n"):
    m = re.search(r"H: Handlers=.*?\b(event\d+)", block)
    if not m:
        continue
    checks += 1
    if f"/dev/input/{m.group(1)}" not in node_dev:
        fails.append(f"/dev/input/{m.group(1)} ({re.search(r'N: Name=(.*)', block).group(1)}) not found")

# 2. libinput classes
compatible = {
    "keyboard": {"keyboard", "other", "remote"},
    # rc-core gives every remote mouse buttons and relative axes (for remotes with a pointer pad),
    # so libinput lists remotes as pointers too.
    "pointer": {"mouse", "touchpad", "tablet", "touchscreen", "remote"},
    "touch": {"touchscreen"},
    "tablet": {"tablet"},
    "gesture": {"touchpad"},
    "switch": {"other"},
}
for block in libinput.strip().split("\n\n"):
    kern = re.search(r"Kernel:\s+(\S+)", block)
    caps = re.search(r"Capabilities:\s+(.*)", block)
    if not kern or not caps:
        continue
    checks += 1
    d = node_dev.get(kern.group(1))
    if d is None:
        fails.append(f"libinput {kern.group(1)} not found")
        continue
    cls = d["class"]["value"]
    role = next(n["role"] for n in d["nodes"] if n["path"] == kern.group(1))
    for c in caps.group(1).split():
        # A pad's touchpad node is a pointer to libinput; its device is the pad.
        if c in compatible and cls not in compatible[c] and not (role in ("touchpad", "motion") or cls == "gamepad"):
            fails.append(f"{kern.group(1)}: libinput says {c}, InputCaps says {cls}")

# 3. udev joysticks
for f in glob.glob("/run/udev/data/c13:*"):
    t = open(f).read()
    if "E:ID_INPUT_JOYSTICK=1" not in t:
        continue
    minor = f.rsplit(":", 1)[1]
    name = [p for p in glob.glob("/sys/class/input/*/dev") if open(p).read().strip() == f"13:{minor}"]
    if not name:
        continue
    node = "/dev/input/" + name[0].split("/")[4]
    checks += 1
    d = node_dev.get(node)
    if d is None or d["class"]["value"] not in ("gamepad", "joystick"):
        fails.append(f"udev joystick {node}: InputCaps says {d and d['class']['value']}")

# 4. evtest: identity and axis ranges
for f in sorted(glob.glob(os.path.join(evtest_dir, "event*.txt"))):
    node = "/dev/input/" + os.path.basename(f)[:-4]
    t = open(f).read()
    d = node_dev.get(node)
    if d is None:
        continue
    n = next(x for x in d["nodes"] if x["path"] == node)
    m = re.search(r"Input device ID: bus 0x(\w+) vendor 0x(\w+) product 0x(\w+) version 0x(\w+)", t)
    name = re.search(r'Input device name: "(.*)"', t)
    if m and n["role"] == "primary":
        checks += 1
        ident = d["identity"]
        ours = [ident[k].get("value") for k in ("bustype", "vendor", "product", "version")]
        if ours != [int(x, 16) for x in m.groups()]:
            fails.append(f"{node}: ids {ours} vs evtest {m.groups()}")
        our_name = ident["name"].get("value", {}).get("plain")
        if name and our_name != name.group(1):
            fails.append(f"{node}: name {our_name!r} vs evtest {name.group(1)!r}")
    caps = (n.get("capabilities") or {}).get("value", {})
    ours = {a["axis"]: a for a in caps.get("abs_info", [])}
    for code in re.finditer(r"Event code \d+ \((ABS_\w+)\)\n((?:\s+\w+\s+-?\d+\n)+)", t):
        axis = code.group(1)
        vals = dict((k.lower(), int(v)) for k, v in re.findall(r"(\w+)\s+(-?\d+)", code.group(2)))
        checks += 1
        a = ours.get(axis)
        if a is None:
            fails.append(f"{node} {axis}: missing")
            continue
        for k in ("min", "max", "fuzz", "flat", "resolution"):
            if k in vals and vals[k] != a[k]:
                fails.append(f"{node} {axis} {k}: {a[k]} vs evtest {vals[k]}")

print(f"compare: {checks} checks, {len(fails)} failures")
for f in fails:
    print("  FAIL " + f)
sys.exit(1 if fails else 0)

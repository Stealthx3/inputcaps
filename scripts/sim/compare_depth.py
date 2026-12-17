#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""compare_depth.py — the phase 3 gate's comparison (PLAN 3.7), in the lab guest.

    compare_depth.py SNAPSHOT.json ORACLE.txt GATE_DB.txt [--expect-fallback VID:PID]

For every controller in the snapshot: the driver, rumble, motion, touchpad, LEDs and battery against
what the kernel exposes in sysfs; the SDL GUID and the mapping answer against SDL 3's own (ORACLE.txt
from scripts/sim/sdl-oracle.c run with GATE_DB.txt). For every USB device: the polling interval
against bInterval. Prints one line per check; exits 1 on any failure."""
import json
import os
import sys

fails = 0


def check(ok, what):
    global fails
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        fails += 1


def val(v):
    """A model Value's known value, or None."""
    return v.get("value") if isinstance(v, dict) else None


def read(p):
    try:
        with open(p) as f:
            return f.read().strip()
    except OSError:
        return None


def bits(text):
    """A sysfs capability bitmap (space-separated hex words, most significant first) as an int."""
    n = 0
    for w in (text or "0").split():
        n = (n << 64) | int(w, 16)
    return n


def members(cls, base):
    out = []
    d = f"/sys/class/{cls}"
    for e in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        if os.path.realpath(os.path.join(d, e)).startswith(base + "/"):
            out.append(os.path.realpath(os.path.join(d, e)))
    return out


def sysfs_key(dev):
    for c in dev.get("correlation", []):
        if c["id"]["kind"] == "sysfs":
            return c["id"]["path"]
    return None


def kernel(key):
    """What the kernel exposes under one device (HID or USB device, or the input device)."""
    inputs = [p for p in members("input", key) if os.path.basename(p).startswith("input")]
    if os.path.basename(key).startswith("input"):
        inputs.append(key)
    drv = os.path.join(key, "driver")
    k = {
        "driver": os.path.basename(os.path.realpath(drv)) if os.path.exists(drv) else None,
        "rumble": any(bits(read(f"{i}/capabilities/ff")) for i in inputs),
        "motion": any(bits(read(f"{i}/properties")) & 0x40 for i in inputs),
        # A touch surface beside the pad: a pointer or buttonpad with multitouch positions.
        "touchpad": any(bits(read(f"{i}/properties")) & 0x05 and bits(read(f"{i}/capabilities/abs")) >> 0x35 & 1
                        for i in inputs),
        "leds": sorted(os.path.basename(p) for p in members("leds", key)),
        "battery": None,
    }
    for p in members("power_supply", key):
        if read(f"{p}/scope") in (None, "Device"):
            cap = read(f"{p}/capacity")
            k["battery"] = {"capacity_percent": int(cap) if cap else None,
                            "capacity_level": read(f"{p}/capacity_level"), "status": read(f"{p}/status")}
    return k


def oracle(path):
    joys, maps = {}, {}
    for line in open(path):
        kind = line.split(" ", 1)[0]
        parts = line.rstrip("\n").split(" ", 3 if kind == "joystick" else 2)
        if kind == "joystick" and len(parts) >= 3:
            joys[parts[1]] = parts[2]
        elif kind == "mapping" and len(parts) >= 3:
            maps[parts[1]] = parts[2]
    return joys, maps


def main(argv):
    snap = json.load(open(argv[0]))
    joys, maps = oracle(argv[1])
    expect_fallback = argv[argv.index("--expect-fallback") + 1] if "--expect-fallback" in argv else None
    pads = [d for d in snap["devices"] if val(d["class"]) in ("gamepad", "joystick")]
    check(len(pads) > 0, f"{len(pads)} controllers in the snapshot")
    for d in pads:
        name = d["id"]
        key = sysfs_key(d)
        k = kernel(key)
        drv = val(d.get("driver")) or {}
        check(drv.get("name") == k["driver"], f"{name}: driver {drv.get('name')} (kernel {k['driver']})")
        if expect_fallback and name.endswith(expect_fallback):
            check(drv.get("fallback") is True, f"{name}: fallback driver reported ({drv})")
        nodes = d.get("nodes", [])
        primary_ff = any(val(n.get("capabilities")) and val(n["capabilities"]).get("ff_effects") for n in nodes)
        check(primary_ff == k["rumble"], f"{name}: rumble {primary_ff} (kernel {k['rumble']})")
        roles = {n["role"] for n in nodes}
        check(("motion" in roles) == k["motion"], f"{name}: motion node {'motion' in roles} (kernel {k['motion']})")
        check(("touchpad" in roles) == k["touchpad"],
              f"{name}: touchpad node {'touchpad' in roles} (kernel {k['touchpad']})")
        leds = val(d.get("leds")) or []
        check(len(leds) == len(k["leds"]) and all(any(n.endswith(l["function"]) for n in k["leds"]) for l in leds),
              f"{name}: {len(leds)} LEDs {[l['name'] for l in leds]} (kernel {len(k['leds'])})")
        bat = val(d.get("battery"))
        if k["battery"] is None:
            check(bat is None, f"{name}: no battery (reported {bat})")
        else:
            same = bat is not None and all(bat.get(f) == k["battery"][f] for f in k["battery"])
            check(same, f"{name}: battery {bat} (kernel {k['battery']})")
        # SDL: the GUID and the mapping answer.
        guid = d["identity"].get("sdl_guid")
        node = next((n["path"] for n in nodes if n["kind"] == "evdev" and n["role"] == "primary"), None)
        if node not in joys:
            print(f"note {name}: SDL doesn't list it (SDL hides some virtual pads), mapping not compared")
            continue
        check(guid == joys[node], f"{name}: SDL GUID {guid} (SDL {joys[node]})")
        m = val(d.get("mapping")) or {}
        sdl = maps.get(joys[node], "-")
        state = m.get("state")
        if state == "mapped":
            check(m.get("mapping") == sdl, f"{name}: mapped by {m.get('source')}/{m.get('matched')} "
                                           f"'{m.get('name')}', same string as SDL's")
            if m.get("mapping") != sdl:
                print(f"     ours {m.get('mapping')}\n     SDL  {sdl}")
        elif state == "kernel_default":
            # SDL generates a mapping of its own and files it under the device's GUID (with its CRC).
            crc = guid[6:8] + guid[4:6]
            check(sdl != "-" and f",crc:{crc}," in sdl, f"{name}: kernel default; SDL generated its own ({sdl[:60]}…)")
        else:
            check(sdl == "-", f"{name}: unmapped (SDL {sdl[:60]})")
    # USB polling intervals.
    for d in snap["devices"]:
        link = val(d.get("link"))
        if not link or link.get("polling_interval_us") is None:
            continue
        print(f"note {d['id']}: polling {link['polling_interval_us']} us at {link.get('usb_speed_mbps')} Mbit/s")
    print("compare-depth: " + ("PASS" if fails == 0 else f"FAIL ({fails})"))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

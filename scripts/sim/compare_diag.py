#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""compare_diag.py — checks a snapshot's findings and shadow links against a lab scenario (phase 5 gate).

Devices are named by vendor:product (lowercase hex), so the check doesn't depend on node numbers.
  --fires CODE@VID:PID     the finding fires on that device (CODE alone: a system finding)
  --silent CODE@VID:PID    it doesn't (CODE alone: no device and no system finding with that code)
  --clean VID:PID[,…]      no finding at all on those devices
  --shadow VID:PID=VID:PID the first device is linked as a shadow of the second
  --related CODE@VID:PID=VID:PID  the finding on the first device names the second as related
  --shadow-each VID:PID=VID:PID   every device with the first ids is a shadow, each of a distinct
                           device with the second ids
  --none -                 no finding at all (device or system)
  --reaches VID:PID        every input path of that device reaches the app (no blocking loss)
Prints one line per check; exit 1 if any fails.
Usage: compare_diag.py SNAPSHOT.json LABEL [checks…]
"""
import json
import sys


def ids(d):
    i = d.get("identity", {})
    v, p = i.get("vendor", {}), i.get("product", {})
    if v.get("state") != "known" and "value" not in v:
        return None
    return f"{v.get('value', 0):04x}:{p.get('value', 0):04x}"


def main(argv):
    snap = json.load(open(argv[0]))
    label = argv[1]
    devs = snap.get("devices", [])
    by_ids = {}
    for d in devs:
        by_ids.setdefault(ids(d), []).append(d)
    findings = snap.get("findings", [])
    fail = 0

    def check(ok, what):
        nonlocal fail
        print(f"{'ok  ' if ok else 'FAIL'} {label}: {what}")
        if not ok:
            fail = 1

    def on(code, vp):
        targets = {d["id"] for d in by_ids.get(vp, [])}
        return [f for f in findings if f["code"] == code and f.get("device") in targets]

    it = iter(argv[2:])
    for flag in it:
        arg = next(it)
        if flag in ("--fires", "--silent"):
            code, _, vp = arg.partition("@")
            if vp:
                if not by_ids.get(vp):
                    check(False, f"device {vp} present (for {code})")
                    continue
                hit = on(code, vp)
            else:
                hit = [f for f in findings if f["code"] == code]
            want = flag == "--fires"
            check(bool(hit) == want, f"{code} {'fires' if want else 'silent'}{' on ' + vp if vp else ''}"
                  + (f" (evidence {[(e['label'], e['value']) for e in hit[0]['evidence']]})" if hit and want else ""))
        elif flag == "--clean":
            for vp in arg.split(","):
                if not by_ids.get(vp):
                    check(False, f"device {vp} present")
                    continue
                targets = {d["id"] for d in by_ids[vp]}
                codes = [f["code"] for f in findings if f.get("device") in targets]
                check(not codes, f"no finding on {vp}" + (f" (got {codes})" if codes else ""))
        elif flag == "--shadow":
            a, _, b = arg.partition("=")
            src = {d["id"] for d in by_ids.get(b, [])}
            linked = [d for d in by_ids.get(a, []) if (d.get("shadow_of") or {}).get("device") in src]
            check(bool(linked), f"{a} is a shadow of {b}"
                  + (f" ({linked[0]['shadow_of']['evidence']})" if linked else ""))
        elif flag == "--shadow-each":
            a, _, b = arg.partition("=")
            src = {d["id"] for d in by_ids.get(b, [])}
            targets = [(d.get("shadow_of") or {}).get("device") for d in by_ids.get(a, [])]
            ok = len(targets) > 0 and all(t in src for t in targets) and len(set(targets)) == len(targets)
            check(ok, f"each {a} is a shadow of a distinct {b} ({targets})")
        elif flag == "--none":
            codes = [(f["code"], f.get("device")) for f in findings]
            check(not codes, "no finding at all" + (f" (got {codes})" if codes else ""))
        elif flag == "--reaches":
            ds = by_ids.get(arg, [])
            states = [p["reaches_app"]["state"] for d in ds for p in d.get("paths", [])]
            check(bool(states) and all(s == "read" for s in states), f"every path of {arg} reaches the app ({states})")
        elif flag == "--related":
            spec, _, b = arg.partition("=")
            code, _, vp = spec.partition("@")
            other = {d["id"] for d in by_ids.get(b, [])}
            hit = [f for f in on(code, vp) if other & set(f.get("related", []))]
            check(bool(hit), f"{code} on {vp} names {b} as related")
        else:
            sys.exit(f"unknown check {flag}")
    return fail


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

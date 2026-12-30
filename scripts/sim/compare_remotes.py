#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""compare_remotes.py — the phase 4 gate's comparison (PLAN 4.4), in the lab guest.

    compare_remotes.py ir SNAPSHOT.json        rc receivers against `ir-keytable -s rcN`
    compare_remotes.py lirc SNAPSHOT.json      LIRC remotes against the running lircd (`irsend LIST`)
    compare_remotes.py cec SNAPSHOT.json       CEC adapters and devices against `cec-ctl -dN` and `-S`
    compare_remotes.py no-cec SNAPSHOT.json    CEC reported as not requested (no --cec)

Prints one line per check; exits 1 on any failure."""
import glob
import json
import os
import re
import subprocess
import sys

fails = 0


def dotted(pa):
    """A snapshot's numeric CEC physical address in cec-ctl's notation (absent: f.f.f.f)."""
    if pa is None:
        return "f.f.f.f"
    return ".".join(f"{(pa >> s) & 0xf:x}" for s in (12, 8, 4, 0))


def check(ok, what):
    global fails
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        fails += 1


def val(v):
    return v.get("value") if isinstance(v, dict) and v.get("state", "known") == "known" else None


def run(*argv):
    # ir-keytable writes its report to stderr.
    r = subprocess.run(["sudo", *argv], capture_output=True, text=True)
    return r.stdout + r.stderr


def field(text, label):
    m = re.search(rf"^\s*{re.escape(label)}\s*:\s*(.*)$", text, re.M)
    return m.group(1).strip() if m else None


def ir(snap):
    irs = [d["ir"] for d in snap["devices"] if d.get("ir")]
    check(all(val(i) for i in irs), f"every receiver read ({[i.get('reason') for i in irs if not val(i)]})")
    recs = [val(i) for i in irs if val(i)]
    want = sorted(os.path.basename(p) for p in glob.glob("/sys/class/rc/rc*"))
    check(sorted(r["rc"] for r in recs) == want, f"receivers {sorted(r['rc'] for r in recs)} (sysfs {want})")
    for r in recs:
        t = run("ir-keytable", "-s", r["rc"])
        rc = r["rc"]
        check(field(t, "Driver") == r.get("driver"), f"{rc}: driver {r.get('driver')} (ir-keytable {field(t, 'Driver')})")
        check(field(t, "Default keymap") == r.get("keymap"),
              f"{rc}: keymap {r.get('keymap')} (ir-keytable {field(t, 'Default keymap')})")
        sup = set((field(t, "Supported kernel protocols") or "").split())
        en = set((field(t, "Enabled kernel protocols") or "").split())
        check(set(r["protocols_available"]) == sup, f"{rc}: {len(sup)} protocols available, same set")
        check(set(r["protocols_enabled"]) == en, f"{rc}: enabled {sorted(r['protocols_enabled'])} (ir-keytable {sorted(en)})")
        check(field(t, "LIRC device") == r.get("lirc_node"),
              f"{rc}: lirc node {r.get('lirc_node')} (ir-keytable {field(t, 'LIRC device')})")


def lirc(snap):
    li = val((snap.get("remotes") or {}).get("lirc"))
    check(li is not None and li["running"], f"lircd running: {li and li['running']}")
    want = sorted(l.split()[-1] for l in run("irsend", "LIST", "", "").splitlines() if l.strip())
    got = sorted(r["name"] for r in (li or {}).get("remotes", []))
    check(got == want and len(want) > 0, f"LIRC remotes {got} (lircd {want})")


def cec(snap):
    adapters = val((snap.get("remotes") or {}).get("cec")) or []
    check(len(adapters) > 0, f"{len(adapters)} CEC adapters")
    for a in adapters:
        n = a["node"][3:]
        t = run("cec-ctl", "-d", n)
        pa = field(t, "Physical Address")
        check(dotted(a.get("physical_address")) == pa, f"{a['node']}: physical address {a.get('physical_address')} (cec-ctl {pa})")
        # "Logical Addresses : N" is a count; each address has its own "Logical Address : 4 (…)" line.
        las = [int(x) for x in re.findall(r"^\s*Logical Address\s*:\s*(\d+)", t, re.M)]
        got = [l["address"] for l in a["logical_addresses"]]
        check(got == las, f"{a['node']}: logical addresses {got} (cec-ctl {las})")
        caps = field(t, "Capabilities") or "0x0"
        check(a["rc_capable"] == bool(int(caps, 16) & 0x10), f"{a['node']}: rc capable {a['rc_capable']} (caps {caps})")
        # The rc device on the adapter's own parent device.
        parent = os.path.dirname(os.path.realpath(f"/sys/bus/cec/devices/{a['node']}"))
        rcs = [os.path.basename(p) for p in sorted(glob.glob("/sys/class/rc/rc*"))
               if os.path.realpath(p) == f"{parent}/rc/{os.path.basename(p)}" and "DRV_NAME=cec" in open(f"{p}/uevent").read()
               and f"DEV_NAME={field(t, 'Adapter Name')}\n" in open(f"{p}/uevent").read()]
        check(len(rcs) == 1 or not a["rc_capable"], f"{a['node']}: one rc device on its parent, named after it ({rcs})")
        check(a.get("rc_device") == (rcs[0] if rcs else None), f"{a['node']}: rc device {a.get('rc_device')} (sysfs {rcs})")
        if not las:
            check(a.get("skipped") is not None and not a["devices"] and a.get("rc_passthrough") is None,
                  f"{a['node']}: unconfigured, so not queried and no pass-through state")
            continue
        flags = field(t, "Logical Addresses") or ""
        check(a.get("rc_passthrough") == ("Allow RC Passthrough" in flags),
              f"{a['node']}: rc pass-through {a.get('rc_passthrough')} (cec-ctl '{flags}')")
        # Devices on the bus, as cec-ctl's topology scan sees them.
        s = run("cec-ctl", "-d", n, "-S")
        seen = {}
        for blk in re.split(r"\n\s*System Information for device ", s)[1:]:
            la = int(blk.split()[0])
            seen[la] = {"pa": field(blk, "Physical Address"), "osd": (field(blk, "OSD Name") or "").strip("'"),
                        "vendor": (field(blk, "Vendor ID") or "").split()[0].lower().replace("0x", "")}
        devs = {d["logical"]["address"]: d for d in a["devices"]}
        check(sorted(devs) == sorted(seen), f"{a['node']}: devices at {sorted(devs)} (cec-ctl {sorted(seen)})")
        if 0 in seen:
            v = seen[0]["vendor"]
            check(v != "" and devs.get(0, {}).get("vendor_id") == v, f"{a['node']}: the TV's vendor {devs.get(0, {}).get('vendor_id')} "
                  f"({devs.get(0, {}).get('vendor')}; cec-ctl {v})")
        for la, w in seen.items():
            d = devs.get(la, {})
            check(dotted(d.get("physical_address")) == w["pa"] and (d.get("osd_name") or "") == w["osd"]
                  and (d.get("vendor_id") or "") == w["vendor"],
                  f"{a['node']}: device {la} {d.get('physical_address')} '{d.get('osd_name')}' {d.get('vendor_id')} "
                  f"(cec-ctl {w['pa']} '{w['osd']}' {w['vendor']})")


def no_cec(snap):
    c = (snap.get("remotes") or {}).get("cec", {})
    check(c.get("state") == "unknown" and c.get("reason") == "not_requested", f"CEC not requested: {c.get('reason')}")


def main(argv):
    snap = json.load(open(argv[1]))
    {"ir": ir, "lirc": lirc, "cec": cec, "no-cec": no_cec}[argv[0]](snap)
    print(f"compare-remotes {argv[0]}: " + ("PASS" if fails == 0 else f"FAIL ({fails})"))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

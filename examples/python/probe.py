#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""InputCaps from Python with ctypes (no binding package; bundle libinputcaps.so.1 with the app).

Output is identical to examples/c. Run:
  INPUTCAPS_LIB=target/release/libinputcaps.so python3 examples/python/probe.py [fixture-dir]
No argument: the live system, then a watch for INC_EXAMPLE_WATCH_S seconds (default 0).
"""
import ctypes as C
import json
import os
import select
import sys
import time

lib = C.CDLL(os.environ.get("INPUTCAPS_LIB", "libinputcaps.so.1"))
lib.inc_abi_version.restype = C.c_uint32
lib.inc_schema_version.restype = C.c_char_p
lib.inc_version.restype = C.c_char_p
lib.inc_last_error.restype = C.c_char_p
lib.inc_context_new.restype = C.c_void_p
lib.inc_context_new_fixture.restype = C.c_void_p
lib.inc_context_new_fixture.argtypes = [C.c_char_p]
lib.inc_context_free.argtypes = [C.c_void_p]
lib.inc_probe.restype = C.c_void_p
lib.inc_probe.argtypes = [C.c_void_p, C.c_char_p, C.c_char_p]
lib.inc_snapshot_free.argtypes = [C.c_void_p]
lib.inc_snapshot_generation.restype = C.c_uint64
lib.inc_snapshot_generation.argtypes = [C.c_void_p]
lib.inc_snapshot_device_count.restype = C.c_size_t
lib.inc_snapshot_device_count.argtypes = [C.c_void_p]
lib.inc_snapshot_device_id.restype = C.c_char_p
lib.inc_snapshot_device_id.argtypes = [C.c_void_p, C.c_size_t]
# Owned strings come back as c_void_p so they can be freed with inc_string_free.
for f in ("inc_snapshot_json", "inc_snapshot_findings_json"):
    getattr(lib, f).restype = C.c_void_p
    getattr(lib, f).argtypes = [C.c_void_p]
lib.inc_snapshot_device_json.restype = C.c_void_p
lib.inc_snapshot_device_json.argtypes = [C.c_void_p, C.c_char_p]
lib.inc_snapshot_report_json.restype = C.c_void_p
lib.inc_snapshot_report_json.argtypes = [C.c_void_p, C.c_size_t]
lib.inc_string_free.argtypes = [C.c_void_p]
CALLBACK = C.CFUNCTYPE(None, C.c_void_p, C.c_void_p, C.c_char_p)
lib.inc_watch_new.restype = C.c_void_p
lib.inc_watch_new.argtypes = [C.c_void_p, C.c_char_p, C.c_char_p, C.c_uint32, CALLBACK, C.c_void_p]
lib.inc_watch_fd.argtypes = [C.c_void_p]
lib.inc_watch_dispatch.argtypes = [C.c_void_p]
lib.inc_watch_free.argtypes = [C.c_void_p]
INC_WATCH_DISPATCH = 0
OPTIONS = json.dumps({"deadline_ms": 0}).encode()


def take(ptr):
    """Copies an owned string and frees it (bytes, or None for NULL)."""
    if not ptr:
        return None
    try:
        return C.string_at(ptr)
    finally:
        lib.inc_string_free(ptr)


def check(handle, what):
    if not handle:
        raise RuntimeError(f"{what}: {lib.inc_last_error().decode()}")
    return handle


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    print(f"abi {lib.inc_abi_version()}\nversion {lib.inc_version().decode()}\nschema {lib.inc_schema_version().decode()}")
    live = len(sys.argv) == 1
    ctx = check(lib.inc_context_new() if live else lib.inc_context_new_fixture(sys.argv[1].encode()),
                "context")
    snap = check(lib.inc_probe(ctx, None, OPTIONS), "probe")
    n = lib.inc_snapshot_device_count(snap)
    print(f"generation {lib.inc_snapshot_generation(snap)}\ndevices {n}")
    for i in range(n):
        did = lib.inc_snapshot_device_id(snap, i)
        print(f"{did.decode()} device_bytes {len(take(lib.inc_snapshot_device_json(snap, did)))}")
    print(f"findings_bytes {len(take(lib.inc_snapshot_findings_json(snap)))}")
    print(f"report_bytes {len(take(lib.inc_snapshot_report_json(snap, 0)))}")
    capped = take(lib.inc_snapshot_report_json(snap, 4096))
    state = "too-large" if capped is None else (
        "truncated" if json.loads(capped)["truncated"] else "whole")
    print(f"report_4k {state}")
    lib.inc_snapshot_free(snap)

    if live:
        @CALLBACK
        def on_update(_user, s, diff):
            initial = "yes" if json.loads(diff)["from_generation"] == 0 else "no"
            print(f"watch generation {lib.inc_snapshot_generation(s)} "
                  f"devices {lib.inc_snapshot_device_count(s)} initial {initial}", flush=True)

        w = check(lib.inc_watch_new(ctx, None, OPTIONS, INC_WATCH_DISPATCH, on_update, None), "watch")
        end = time.monotonic() + int(os.environ.get("INC_EXAMPLE_WATCH_S", "0"))
        while time.monotonic() < end:
            if select.select([lib.inc_watch_fd(w)], [], [], 0.1)[0]:
                lib.inc_watch_dispatch(w)
        lib.inc_watch_free(w)
    lib.inc_context_free(ctx)


if __name__ == "__main__":
    main()

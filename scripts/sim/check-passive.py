#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""check-passive.py — checks an strace log (strace -f -e trace=openat,ioctl,read,readv,write,writev)
against InputCaps' passive rules. Exit 1 with the offending lines on any breach.

Allowed: listing the /dev/input directory; /dev/input/eventN opened read-only (O_RDONLY, non-blocking) for the EVIOCGABS and EVIOCGREP
ioctls only, and closed again. Refused: any other /dev node, any write mode, any read from or write to
an event node's descriptor, EVIOCGRAB or any other ioctl on it.
Drift opt-in: `--allow-reads NODE` (repeatable) also allows read() on those event nodes; the gate
passes only the pads' nodes, so a read of any keyboard or mouse node still fails.
Usage: check-passive.py STRACE_LOG [--allow-reads /dev/input/eventN]...
"""
import re
import sys

OPEN = re.compile(r'^(\d+)\s+openat\(AT_FDCWD, "(/dev/[^"]*)", ([^)]*)\) = (-?\d+)')
CALL = re.compile(r'^(\d+)\s+(ioctl|read|readv|write|writev|close)\((\d+)(.*)')
# EVIOCGABS(axis) is _IOR('E', 0x40 + axis, 24 bytes); EVIOCGREP is _IOR('E', 0x03, 8 bytes).
ALLOWED_IOCTL = re.compile(r'^, (EVIOCGABS\(\w+\)|EVIOCGREP|_IOC\(_IOC_READ, 0x45, 0x(4[0-9a-f]|7[0-9a-f]|03), 0x(18|8)\))')

args = sys.argv[1:]
log = args.pop(0)
readable = set()
while args:
    flag = args.pop(0)
    if flag != "--allow-reads" or not args:
        sys.exit("usage: check-passive.py STRACE_LOG [--allow-reads NODE]...")
    readable.add(args.pop(0))
bad = []
open_fds = {}  # (pid, fd) -> path
for line in open(log, errors="replace"):
    m = OPEN.match(line)
    if m:
        pid, path, flags, fd = m.groups()
        if int(fd) < 0:
            continue
        if path.rstrip("/") == "/dev/input" and "O_DIRECTORY" in flags:
            continue  # listing the directory opens no device
        if not re.fullmatch(r"/dev/input/event\d+", path) or "O_RDONLY" not in flags \
                or "O_WRONLY" in flags or "O_RDWR" in flags:
            bad.append(line.rstrip())
        else:
            open_fds[(pid, fd)] = path
        continue
    m = CALL.match(line)
    if m:
        pid, call, fd, rest = m.groups()
        key = (pid, fd)
        if key not in open_fds:
            continue
        if call == "close":
            del open_fds[key]
        elif call == "ioctl" and ALLOWED_IOCTL.match(rest):
            pass
        elif call == "read" and open_fds[key] in readable:
            pass
        else:
            bad.append(line.rstrip())
if bad:
    print("passive check: FAIL")
    print("\n".join(bad[:40]))
    sys.exit(1)
extra = f"; reads allowed on {', '.join(sorted(readable))} only" if readable else ""
print(f"passive check: ok (event nodes opened read-only for EVIOCGABS/EVIOCGREP only{extra})")

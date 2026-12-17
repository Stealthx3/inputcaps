#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""simdev.py — simulated input devices for the InputCaps lab guest. Runs inside the guest only.

Every device is simulated (no physical hardware). Kinds:
  xbox       Xbox Series X|S pad (045e:0b12) over uinput, shaped like the xpad driver's device
  steam      Steam's virtual pad (28de:11ff, "Microsoft X-Box 360 pad 0") over uinput, as Steam makes it
  dualsense  DualSense (054c:0ce6) over uhid, so the kernel's hid-playstation binds to it: it answers the
             calibration (0x05), pairing (0x09) and firmware (0x20) feature reports the driver reads, and sends
             input reports with a battery level, so the driver's power supply and LEDs appear
  keyboard   a USB keyboard over uinput (keys, lock LEDs, key repeat)
  mouse      a USB mouse over uinput (three buttons, wheel)

Usage (as root): simdev.py KIND [KIND...] [--seconds N]
  Creates the devices and holds them until N seconds pass (default: until interrupted).
Python standard library only. Identifiers are placeholders: the DualSense's address is a documentation
address (00:00:5E:00:53:xx, RFC 7042), so captures of these devices hold no real address.
"""
import fcntl
import os
import select
import signal
import struct
import sys
import time

# linux/input-event-codes.h (only what these devices use)
EV_SYN, EV_KEY, EV_REL, EV_ABS, EV_LED, EV_REP = 0x00, 0x01, 0x02, 0x03, 0x11, 0x14
BUS_USB = 0x03
BTN_LEFT, BTN_RIGHT, BTN_MIDDLE = 0x110, 0x111, 0x112
BTN_A, BTN_B, BTN_X, BTN_Y, BTN_TL, BTN_TR = 0x130, 0x131, 0x133, 0x134, 0x136, 0x137
BTN_SELECT, BTN_START, BTN_MODE, BTN_THUMBL, BTN_THUMBR = 0x13A, 0x13B, 0x13C, 0x13D, 0x13E
ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y = 0, 1, 2, 3, 4, 5, 0x10, 0x11
REL_X, REL_Y, REL_WHEEL = 0, 1, 8
LED_NUML, LED_CAPSL, LED_SCROLLL = 0, 1, 2

# linux/uinput.h: _IOW('U', n, int) and _IO('U', n)
UI_DEV_CREATE, UI_DEV_DESTROY = 0x5501, 0x5502
UI_SET_EVBIT, UI_SET_KEYBIT, UI_SET_RELBIT = 0x40045564, 0x40045565, 0x40045566
UI_SET_ABSBIT, UI_SET_LEDBIT = 0x40045567, 0x40045569
ABS_CNT = 64


class Uinput:
    """An evdev device created through /dev/uinput (legacy uinput_user_dev setup)."""

    def __init__(self, name, vendor, product, version, keys=(), rels=(), abs_=None, leds=(), rep=False):
        self.fd = os.open("/dev/uinput", os.O_WRONLY | os.O_NONBLOCK)
        amax, amin, afuzz, aflat = ([0] * ABS_CNT for _ in range(4))
        bits = [(EV_KEY, UI_SET_KEYBIT, keys), (EV_REL, UI_SET_RELBIT, rels), (EV_LED, UI_SET_LEDBIT, leds)]
        for ev, setter, codes in bits:
            if codes:
                fcntl.ioctl(self.fd, UI_SET_EVBIT, ev)
                for c in codes:
                    fcntl.ioctl(self.fd, setter, c)
        if abs_:
            fcntl.ioctl(self.fd, UI_SET_EVBIT, EV_ABS)
            for code, (lo, hi, fuzz, flat) in abs_.items():
                fcntl.ioctl(self.fd, UI_SET_ABSBIT, code)
                amin[code], amax[code], afuzz[code], aflat[code] = lo, hi, fuzz, flat
        if rep:
            fcntl.ioctl(self.fd, UI_SET_EVBIT, EV_REP)
        dev = struct.pack("80sHHHHi", name.encode()[:79], BUS_USB, vendor, product, version, 0)
        for arr in (amax, amin, afuzz, aflat):
            dev += struct.pack(f"{ABS_CNT}i", *arr)
        os.write(self.fd, dev)
        fcntl.ioctl(self.fd, UI_DEV_CREATE)

    def tick(self):
        pass

    def close(self):
        if self.fd is not None:
            try:
                fcntl.ioctl(self.fd, UI_DEV_DESTROY)
            finally:
                os.close(self.fd)
                self.fd = None


PAD_KEYS = (BTN_A, BTN_B, BTN_X, BTN_Y, BTN_TL, BTN_TR, BTN_SELECT, BTN_START, BTN_MODE, BTN_THUMBL, BTN_THUMBR)
PAD_ABS = {
    ABS_X: (-32768, 32767, 16, 128), ABS_Y: (-32768, 32767, 16, 128),
    ABS_RX: (-32768, 32767, 16, 128), ABS_RY: (-32768, 32767, 16, 128),
    ABS_Z: (0, 1023, 0, 0), ABS_RZ: (0, 1023, 0, 0),
    ABS_HAT0X: (-1, 1, 0, 0), ABS_HAT0Y: (-1, 1, 0, 0),
}


def xbox():
    return Uinput("Microsoft Xbox Series S|X Controller", 0x045E, 0x0B12, 0x0509, keys=PAD_KEYS, abs_=PAD_ABS)


def steam():
    abs_ = {**PAD_ABS, ABS_Z: (0, 255, 0, 0), ABS_RZ: (0, 255, 0, 0)}
    return Uinput("Microsoft X-Box 360 pad 0", 0x28DE, 0x11FF, 0x0001, keys=PAD_KEYS, abs_=abs_)


def keyboard():
    keys = list(range(1, 128))  # KEY_ESC .. KEY_COMPOSE: the standard keyboard block
    return Uinput("InputCaps Lab Keyboard", 0x1209, 0x0001, 0x0100, keys=keys,
                  leds=(LED_NUML, LED_CAPSL, LED_SCROLLL), rep=True)


def mouse():
    return Uinput("InputCaps Lab Mouse", 0x1209, 0x0002, 0x0100, keys=(BTN_LEFT, BTN_RIGHT, BTN_MIDDLE),
                  rels=(REL_X, REL_Y, REL_WHEEL))


# linux/uhid.h
UHID_START, UHID_STOP, UHID_OPEN, UHID_CLOSE, UHID_OUTPUT = 2, 3, 4, 5, 6
UHID_GET_REPORT, UHID_GET_REPORT_REPLY, UHID_CREATE2, UHID_INPUT2 = 9, 10, 11, 12
UHID_SET_REPORT, UHID_SET_REPORT_REPLY, UHID_DESTROY = 13, 14, 1
UHID_EVENT_SIZE = 4 + 4372  # the type and the largest member (create2)
HID_FEATURE_REPORT = 2


def vendor_rdesc(inputs, outputs, features):
    """A report descriptor of vendor-defined reports with the given ids and payload sizes (bytes, id excluded).

    Drivers that talk to the pad through raw reports (hid-playstation) only need the ids and sizes to match."""
    d = bytes([0x05, 0x01, 0x09, 0x05, 0xA1, 0x01])  # Usage Page (Generic Desktop), Usage (Game Pad), Collection
    d += bytes([0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08])  # Logical 0..255, Report Size 8
    for main, reports in ((0x81, inputs), (0x91, outputs), (0xB1, features)):
        for rid, size in reports:
            d += bytes([0x85, rid, 0x06, 0x00, 0xFF, 0x09, 0x20, 0x96, size & 0xFF, size >> 8, main, 0x02])
    return d + bytes([0xC0])


class Uhid:
    """A HID device created through /dev/uhid; a kernel HID driver binds to it."""

    def __init__(self, name, vendor, product, version, rdesc, uniq=""):
        self.fd = os.open("/dev/uhid", os.O_RDWR | os.O_NONBLOCK)
        body = struct.pack("128s64s64sHHIIII", name.encode(), b"", uniq.encode(), len(rdesc), BUS_USB,
                           vendor, product, version, 0)
        self._write(UHID_CREATE2, body + rdesc.ljust(4096, b"\0"))

    def _write(self, etype, body):
        os.write(self.fd, struct.pack("<I", etype) + body.ljust(UHID_EVENT_SIZE - 4, b"\0"))

    def send(self, data):
        self._write(UHID_INPUT2, struct.pack("<H", len(data)) + data)

    def get_report(self, rnum):
        return None

    def opened(self):
        pass

    def tick(self):
        """Answers the kernel's requests (feature reads, writes) without blocking."""
        while select.select([self.fd], [], [], 0)[0]:
            try:
                ev = os.read(self.fd, UHID_EVENT_SIZE)
            except BlockingIOError:
                return
            etype = struct.unpack_from("<I", ev)[0]
            if etype == UHID_GET_REPORT:
                rid, rnum, _rtype = struct.unpack_from("<IBB", ev, 4)
                data = self.get_report(rnum)
                err = 0 if data else 5  # EIO when the report isn't one this device has
                data = data or b""
                self._write(UHID_GET_REPORT_REPLY, struct.pack("<IHH", rid, err, len(data)) + data)
            elif etype == UHID_SET_REPORT:
                rid = struct.unpack_from("<I", ev, 4)[0]
                self._write(UHID_SET_REPORT_REPLY, struct.pack("<IH", rid, 0))
            elif etype == UHID_OPEN:
                self.opened()

    def close(self):
        if self.fd is not None:
            try:
                self._write(UHID_DESTROY, b"")
            finally:
                os.close(self.fd)
                self.fd = None


class DualSense(Uhid):
    """A DualSense on USB, as hid-playstation sees it. The address is a documentation address."""

    ADDRESS = bytes([0x01, 0x53, 0x00, 0x5E, 0x00, 0x00])  # 00:00:5E:00:53:01, little-endian as the pad sends it

    def __init__(self):
        rdesc = vendor_rdesc(inputs=[(0x01, 63)], outputs=[(0x02, 47)],
                             features=[(0x05, 40), (0x09, 19), (0x20, 63)])
        super().__init__("Sony Interactive Entertainment DualSense Wireless Controller", 0x054C, 0x0CE6,
                         0x0100, rdesc)
        self.last = 0.0

    def get_report(self, rnum):
        if rnum == 0x05:  # calibration: gyro biases and ranges, accelerometer ranges (plausible values)
            gyro = struct.pack("<3h", 0, 0, 0) + struct.pack("<6h", 8700, -8700, 8700, -8700, 8700, -8700)
            speed = struct.pack("<2h", 540, 540)
            acc = struct.pack("<6h", 8200, -8200, 8200, -8200, 8200, -8200)
            return (bytes([0x05]) + gyro + speed + acc).ljust(41, b"\0")
        if rnum == 0x09:  # pairing info: the pad's address
            return (bytes([0x09]) + self.ADDRESS).ljust(20, b"\0")
        if rnum == 0x20:  # firmware info: build date and time, hardware and firmware versions
            fw = b"Jan  1 2026" + b"00:00:00"
            fw = fw.ljust(23, b"\0") + struct.pack("<II", 0x00000614, 0x0110002A)
            fw = fw.ljust(43, b"\0") + struct.pack("<H", 0x0630)
            return (bytes([0x20]) + fw).ljust(64, b"\0")
        return None

    def report(self):
        r = bytearray(64)
        r[0] = 0x01
        r[1:5] = bytes([0x80, 0x80, 0x80, 0x80])  # sticks centred
        r[8] = 0x08  # d-pad released (hat 8)
        r[53] = 0x08  # status: discharging, level 8 (85 %)
        return bytes(r)

    def opened(self):
        self.send(self.report())

    def tick(self):
        super().tick()
        if time.monotonic() - self.last > 0.25:  # a slow report stream keeps the battery fresh
            self.send(self.report())
            self.last = time.monotonic()


KINDS = {"xbox": xbox, "steam": steam, "dualsense": DualSense, "keyboard": keyboard, "mouse": mouse}


def main(argv):
    seconds = None
    kinds = []
    it = iter(argv)
    for a in it:
        if a == "--seconds":
            seconds = float(next(it))
        elif a in KINDS:
            kinds.append(a)
        else:
            sys.exit(f"usage: simdev.py {{{','.join(KINDS)}}}... [--seconds N]")
    if not kinds:
        sys.exit("simdev.py: name at least one kind")
    devs = [KINDS[k]() for k in kinds]
    stop = []
    signal.signal(signal.SIGTERM, lambda *_: stop.append(1))
    print("simdev: up: " + " ".join(kinds), flush=True)
    end = None if seconds is None else time.monotonic() + seconds
    try:
        while not stop and (end is None or time.monotonic() < end):
            for d in devs:
                d.tick()
            time.sleep(0.01)
    except KeyboardInterrupt:
        pass
    finally:
        for d in devs:
            d.close()
    print("simdev: down", flush=True)


if __name__ == "__main__":
    main(sys.argv[1:])

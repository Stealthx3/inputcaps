#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""simdev.py — simulated input devices for the InputCaps lab guest. Runs inside the guest only.

Every device is simulated (no physical hardware). Kinds:
  xbox       Xbox Series X|S pad (045e:0b12) over uinput, shaped like the xpad driver's device
  steam      Steam's virtual pad (28de:11ff, "Microsoft X-Box 360 pad 0") over uinput, as Steam makes it
  dualsense  DualSense (054c:0ce6) over uhid, so the kernel's hid-playstation binds to it: it answers the
             calibration (0x05), pairing (0x09) and firmware (0x20) feature reports the driver reads, and sends
             input reports with a battery level, so the driver's power supply and LEDs appear
  switchpro  Switch Pro Controller on USB (057e:2009) over uhid: hid-nintendo binds and probes fully (the 0x80
             USB handshake, subcommand replies on 0x21 incl. SPI calibration reads), then 0x30 full reports
             stream with neutral sticks and the battery nibble 0x8 (full, not charging, "USB-powered" bit clear)
  8bitdo     an 8BitDo pad in D-input mode (2dc8:6001, "8BitDo SN30 Pro", from public id lists) over uhid, a
             plain HID gamepad that hid-generic binds: 16 buttons, a hat, X/Y/Z/Rz sticks, neutral reports
  btle       the same pad as BlueZ carries a Bluetooth LE device over uhid (bus 5, uniq = the device's
             address, phys = the adapter's)
  btclassic  the same, as BlueZ 5.74 and later carries a classic Bluetooth device
  ipbt       the same, as a remapper's uhid pad claiming Bluetooth (InputPlumber: bus 5, a generated
             address in uniq, empty phys)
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
BUS_USB, BUS_BLUETOOTH = 0x03, 0x05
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
        self.name = name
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
        self.rest = {}  # axis -> value it rests at (a drifting stick), sent now and then
        self.last = 0.0

    def emit(self, etype, code, value):
        os.write(self.fd, struct.pack("llHHi", 0, 0, etype, code, value))

    def tick(self):
        if self.rest and time.monotonic() - self.last > 0.1:
            # A worn stick: it rests off centre and jitters by a few counts.
            jitter = int(time.monotonic() * 10) % 3 - 1
            for code, value in self.rest.items():
                self.emit(EV_ABS, code, value + jitter * 40)
            self.emit(EV_SYN, 0, 0)
            self.last = time.monotonic()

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


def dpad():
    """A d-pad-only gamepad (no sticks) with ids SDL's database doesn't know (pid.codes test ids): SDL
    has no mapping and no standard layout to fall back on."""
    abs_ = {ABS_HAT0X: (-1, 1, 0, 0), ABS_HAT0Y: (-1, 1, 0, 0)}
    return Uinput("Generic USB D-pad Controller", 0x1209, 0x0003, 0x0100, keys=PAD_KEYS, abs_=abs_)


def dsshadow():
    """A uinput pad with the DualSense's vendor and product, as a remapper's mirror of it."""
    return Uinput("Sony Interactive Entertainment DualSense Wireless Controller", 0x054C, 0x0CE6, 0x0100,
                  keys=PAD_KEYS, abs_=PAD_ABS)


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

    def __init__(self, name, vendor, product, version, rdesc, uniq="", bus=BUS_USB, phys=""):
        self.fd = os.open("/dev/uhid", os.O_RDWR | os.O_NONBLOCK)
        body = struct.pack("128s64s64sHHIIII", name.encode(), phys.encode(), uniq.encode(), len(rdesc), bus,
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

    def output(self, data):
        """An output report (report id first) the driver wrote."""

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
            elif etype == UHID_OUTPUT:
                size = struct.unpack_from("<H", ev, 4 + 4096)[0]
                self.output(ev[4:4 + size])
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
        r[53] = BATTERY[0]  # status: discharging, level 8 (85 %) unless --battery says otherwise
        return bytes(r)

    def opened(self):
        self.send(self.report())

    def tick(self):
        super().tick()
        if time.monotonic() - self.last > 0.25:  # a slow report stream keeps the battery fresh
            self.send(self.report())
            self.last = time.monotonic()


class SwitchPro(Uhid):
    """A Switch Pro Controller on USB, as hid-nintendo sees it. The address is a documentation address.

    Battery nibble 0x8 = full, charging bit and connection bits clear, so the power supply reads
    "Discharging" at capacity level "Full" (the status byte is 0x80)."""

    MAC = bytes([0x00, 0x00, 0x5E, 0x00, 0x53, 0x02])  # 00:00:5E:00:53:02
    STATUS = 0x80

    SIMPLE_3F = bytes([
        0x85, 0x3F,                                      # Report ID 0x3F
        0x05, 0x09, 0x19, 0x01, 0x29, 0x10,              # Buttons 1-16
        0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x10, 0x81, 0x02,
        0x05, 0x01, 0x09, 0x39,                          # Hat switch, 4 bits, null state
        0x15, 0x00, 0x25, 0x07, 0x75, 0x04, 0x95, 0x01, 0x81, 0x42,
        0x75, 0x04, 0x95, 0x01, 0x81, 0x01,              # 4 bits padding
        0x09, 0x30, 0x09, 0x31, 0x09, 0x33, 0x09, 0x34,  # X, Y, Rx, Ry, 16 bits each
        0x16, 0x00, 0x00, 0x27, 0xFF, 0xFF, 0x00, 0x00, 0x75, 0x10, 0x95, 0x04, 0x81, 0x02,
        0x06, 0x00, 0xFF, 0x09, 0x20, 0x15, 0x00, 0x26, 0xFF, 0x00,  # 52 vendor bytes: 63 in all
        0x75, 0x08, 0x95, 0x34, 0x81, 0x02,
    ])

    def __init__(self):
        rdesc = vendor_rdesc(inputs=[(0x21, 63), (0x30, 63), (0x31, 63), (0x81, 63)],
                             outputs=[(0x01, 63), (0x10, 63), (0x80, 63), (0x82, 63)], features=[])
        # Report 0x3F (the pad's simple mode) is described as a game pad, as on the real controller,
        # so hid-generic registers an input device when it is the driver (the fallback).
        rdesc = rdesc[:-1] + self.SIMPLE_3F + bytes([0xC0])
        super().__init__("Nintendo Co., Ltd. Pro Controller", 0x057E, 0x2009, 0x0100, rdesc)
        self.last = 0.0
        self.timer = 0
        self.pending = []

    @staticmethod
    def _pack12(a, b):
        return bytes([a & 0xFF, (a >> 8) | ((b & 0xF) << 4), b >> 4])

    def flash(self, addr, size):
        """The SPI flash image: factory calibration present, user calibration and the rest erased (0xFF)."""
        img = {}
        c, rng = 2048, 1500
        pk = self._pack12
        img[0x603D] = pk(rng, rng) + pk(c, c) + pk(rng, rng) + pk(c, c) + pk(rng, rng) + pk(rng, rng)  # left, right
        img[0x6020] = struct.pack("<12h", 0, 0, 0, 16384, 16384, 16384, 0, 0, 0, 13371, 13371, 13371)
        img[0x6050] = bytes([0x32] * 3 + [0xFF] * 3 + [0x32] * 6)  # body, buttons, grips
        out = bytearray(b"\xFF" * size)
        for base, blob in img.items():
            for i, b in enumerate(blob):
                if 0 <= base + i - addr < size:
                    out[base + i - addr] = b
        return bytes(out)

    def pad_report(self, rid, ack=None):
        r = bytearray(64)
        r[0] = rid
        r[1] = self.timer & 0xFF
        r[2] = self.STATUS
        r[6:9] = r[9:12] = self._pack12(2048, 2048)  # sticks centred
        if rid == 0x30:
            for n in range(3):  # three IMU samples at rest: 1 g on z
                r[13 + 12 * n:25 + 12 * n] = struct.pack("<6h", 0, 0, 4096, 0, 0, 0)
        if ack is not None:
            r[13:13 + len(ack)] = ack
        return bytes(r)

    def output(self, data):
        if data[0] == 0x80 and len(data) > 1:
            cmd = data[1]
            reply = bytes([0x81, cmd]) + (bytes([0x00, 0x03]) + self.MAC if cmd == 0x01 else b"")
            self.send(reply.ljust(64, b"\0"))
        elif data[0] == 0x01 and len(data) > 10:
            sub, args = data[10], data[11:]
            if sub == 0x02:  # device info: firmware 3.89, Pro Controller, MAC, colours from SPI
                ack = bytes([0x82, sub, 0x03, 0x59, 0x03, 0x02]) + self.MAC + bytes([0x01, 0x01])
            elif sub == 0x10:  # SPI flash read
                addr, size = struct.unpack_from("<IB", args)
                ack = bytes([0x90, sub]) + args[:5] + self.flash(addr, size)
            else:  # 0x03 input mode, 0x40 IMU, 0x48 vibration, 0x30 player lights, 0x38 home light, others
                ack = bytes([0x80, sub])
            self.pending.append(self.pad_report(0x21, ack))

    def tick(self):
        super().tick()
        for r in self.pending:
            self.send(r)
        self.pending.clear()
        if time.monotonic() - self.last > 0.015:
            self.timer += 1
            self.send(self.pad_report(0x30))
            self.last = time.monotonic()


class EightBitDo(Uhid):
    """An 8BitDo SN30 Pro style pad in D-input mode: a plain HID gamepad for hid-generic."""

    def __init__(self, name="8BitDo SN30 Pro", uniq="", bus=BUS_USB, phys=""):
        rdesc = bytes([
            0x05, 0x01, 0x09, 0x05, 0xA1, 0x01,                                        # Game Pad collection
            0x05, 0x09, 0x19, 0x01, 0x29, 0x10, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x10, 0x81, 0x02,  # 16 buttons
            0x05, 0x01, 0x09, 0x39, 0x15, 0x00, 0x25, 0x07, 0x35, 0x00, 0x46, 0x3B, 0x01, 0x65, 0x14,
            0x75, 0x04, 0x95, 0x01, 0x81, 0x42,                                        # hat, null state
            0x65, 0x00, 0x75, 0x04, 0x95, 0x01, 0x81, 0x03,                            # padding
            0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x32, 0x09, 0x35, 0x15, 0x00, 0x26, 0xFF, 0x00,
            0x75, 0x08, 0x95, 0x04, 0x81, 0x02,                                        # X, Y, Z, Rz
            0xC0])
        super().__init__(name, 0x2DC8, 0x6001, 0x0100, rdesc, uniq=uniq, bus=bus, phys=phys)
        self.last = 0.0

    def tick(self):
        super().tick()
        if time.monotonic() - self.last > 0.05:
            self.send(bytes([0x00, 0x00, 0x0F, 0x80, 0x80, 0x80, 0x80]))  # no buttons, hat centred, sticks centred
            self.last = time.monotonic()


def btle():
    """The same pad as BlueZ carries a Bluetooth LE device over uhid: bus 5, the device's address in
    uniq and the adapter's in phys (BlueZ src/shared/uhid.c). Documentation addresses (RFC 7042)."""
    return EightBitDo("8BitDo SN30 Pro BLE", uniq="00:00:5e:00:53:21", bus=BUS_BLUETOOTH, phys="00:00:5e:00:53:01")


def btclassic():
    """A classic Bluetooth pad as BlueZ 5.74 and later carries it over uhid (the same pattern)."""
    return EightBitDo("8BitDo SN30 Pro BT", uniq="00:00:5e:00:53:22", bus=BUS_BLUETOOTH, phys="00:00:5e:00:53:01")


def ipbt():
    """A remapper's uhid pad that claims Bluetooth, as InputPlumber's Bluetooth DualSense does: bus 5,
    a made-up address in uniq (here a documentation one), and an empty phys."""
    return EightBitDo("8BitDo SN30 Pro IP", uniq="00:00:5e:00:53:31", bus=BUS_BLUETOOTH)


BATTERY = [0x08]

KINDS = {"xbox": xbox, "dpad": dpad, "dsshadow": dsshadow, "steam": steam, "dualsense": DualSense, "switchpro": SwitchPro, "8bitdo": EightBitDo,
         "btle": btle, "btclassic": btclassic, "ipbt": ipbt, "keyboard": keyboard, "mouse": mouse}


def k_is_pad(d):
    return d.name.startswith("Microsoft")  # the xbox and steam kinds (range -32768..32767)


def main(argv):
    seconds = None
    drift = False
    kinds = []
    it = iter(argv)
    for a in it:
        if a == "--seconds":
            seconds = float(next(it))
        elif a == "--drift":
            drift = True  # uinput pads' left stick rests at 30 % right of centre
        elif a == "--battery":
            BATTERY[0] = int(next(it)) & 0x0F  # DualSense battery level 0-10, discharging
        elif a in KINDS:
            kinds.append(a)
        else:
            sys.exit(f"usage: simdev.py {{{','.join(KINDS)}}}... [--seconds N] [--drift] [--battery LEVEL]")
    if not kinds:
        sys.exit("simdev.py: name at least one kind")
    devs = [KINDS[k]() for k in kinds]
    if drift:
        for d in devs:
            if isinstance(d, Uinput) and d.__class__ is Uinput and k_is_pad(d):
                d.rest = {ABS_X: 9830}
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

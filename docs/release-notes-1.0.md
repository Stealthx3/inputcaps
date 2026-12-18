# InputCaps 1.0.0 — release notes

*Released 2026-12-18 · tag `v1.0.0` · Linux.*

InputCaps reports which input devices are present, what each can really do, and where input is lost,
duplicated or relabelled on its way to the app. It observes and explains: it never remaps, grabs or
creates devices, never writes to a device and never reads a keyboard's or mouse's events.

## What 1.0 covers (Linux)

- **Devices:** every input device from sysfs and udev with its evdev, joystick and hidraw nodes,
  grouped per physical device, classified with evidence, virtual devices marked; hotplug.
- **Depth:** HID report descriptors, SDL mapping state by GUID (SDL 2 and SDL 3 forms), driver and
  fallback driver, rumble, motion, touchpad, LEDs, battery, USB polling interval, keyboard layout,
  quirk packs.
- **Remotes:** rc-core receivers and protocols, the LIRC daemon and its remotes, HDMI-CEC as an opt-in.
- **Diagnostics, each naming its layer:** duplicate input from Steam Input or InputPlumber shadows, an
  unmapped controller, a fallback driver, a grabbed or hidden pad, a node without access, a slow link,
  low battery, an IR protocol off, CEC keys not forwarded, no input devices or pads in a sandbox, stick
  drift (opt-in); input paths per app API; `inputcaps explain`.
- **Sandboxes:** Flatpak and strict Snap never fail; what they hide is reported with the devices it
  hides and the exact permission or plug that shows it.
- **For apps:** one C ABI (`libinputcaps.so.1`, `inputcaps.h`, `inc_` prefix) with JSON results in the
  published schema `inputcaps-snapshot-v1`, watches by callback or pollable fd, and a redacted report
  for icereport bug reports. Examples in C, C++, Python and .NET. Loads beside AudioCaps and DisplayCaps
  in one process.

## Verified in the lab (simulated devices)

Each phase's gate: enumeration against `libinput`, `evtest` and `/proc/bus/input/devices`; depth against
sysfs and SDL 3's own mapping answer; remotes against `ir-keytable`, `irsend` and `cec-ctl`; every
diagnostic firing in its scenario and silent in the clean one; the examples identical across four
languages; Flatpak 1.16.6 and a strict snap on Ubuntu 24.04. Every probe passes the passive check (no
grab, no write, no event read outside the drift opt-in on pads).

## Known limits

- Every device is simulated (uinput, uhid, rc-loopback, vivid, a dummy_hcd USB gadget); no physical
  hardware has been through the gates.
- The sandbox gate ran headless. Flatpak runs in GNOME, Plasma and Sway sessions (udev `uaccess`
  instead of the `input` group) are a 1.0.x follow-up.
- The icereport attachment format (`inputcaps-report-v1`) is provisional until icereport agrees it; it may change in a 1.0.x release.
- Windows arrives in 1.1.

## Licence

MIT OR Apache-2.0. Files copied from AudioCaps were relicensed MIT OR Apache-2.0 by their copyright
holder and keep a provenance line.

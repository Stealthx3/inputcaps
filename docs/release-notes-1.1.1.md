# InputCaps 1.1.1 — release notes

*2026-12-31 · Linux · snapshot schema 1.1.0 (unchanged).*

A fix release for Bluetooth controllers, keyboards and mice.

## Who is affected

Anyone using InputCaps 1.1.0 with:

- a **Bluetooth LE** device (many current controllers, keyboards and mice), on any Linux system;
- a **classic Bluetooth** device, on a system with a recent BlueZ (5.74 and later, by default).

## What was wrong

BlueZ, Linux's Bluetooth service, creates these devices through the same kernel interface programs
use for virtual ones. InputCaps 1.1.0 looked at that first, so it reported a real Bluetooth device as
virtual, and gave it an id that changed each time the device reconnected. Diagnostics and controller
mappings were not affected.

## What changes

- These devices are reported as physical, with transport `bluetooth`. The transport is marked
  `inferred`, because the kernel doesn't say who created such a device: InputCaps recognises the way
  BlueZ does it.
- Their id is built from a hash of the device's address, so it stays the same across reconnects.
- **Saved device ids for them change once**, when you move from 1.1.0 to 1.1.1. If your app stores
  settings by device id, users set these devices up again one time.
- Virtual controllers stay virtual, including ones a remapper makes that claim to be Bluetooth.

The header and docs also said that device names are masked by default. They never were: names are
reported plain, and censoring them is the app's choice. Only the text is corrected.

Nothing else changes: the C interface, the library name and the snapshot schema are the same.

## Known limit

In a **strict snap with only the `joystick` plug**, the system refuses the address files this relies
on, so these devices still come out as virtual there, with the changing id. With `raw-input`,
`hardware-observe` and `system-observe` connected too, they are reported correctly.

## Verified, and not

Checked in the lab with simulated pads made the way BlueZ and InputPlumber make them, including a
reconnect. Not yet checked with a real Bluetooth device.

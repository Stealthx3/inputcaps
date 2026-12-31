# InputCaps 1.1.2 — release notes

*2026-12-31 · Linux · snapshot schema 1.1.0 (unchanged).*

**Update if you use `inputcaps capture`, or ask others for captures; and if you posted a capture made with 1.1.1 or
earlier, check it as described below and take it down if it is refused.** Such a capture can hold the serial number
of a USB controller, keyboard or mouse. Apps that only use the library don't need this update.

## If you already posted a capture

1. Check it with 1.1.2: `inputcaps import <the capture>.tar.gz <a new folder>`. If it holds a serial, the import is
   refused and says where. The folder then still holds the unpacked capture; delete it.
2. If it is refused, remove the file from the report. Editing it out of a post may not delete the file itself, so ask
   the project or the site to delete it if you can't.
3. If the capture is still needed, make a new one with 1.1.2 and attach that.

A serial number tells one unit from another of the same model. It gives nobody access to your computer, but it can
connect two reports, or a report and a purchase.

## What was wrong

Linux builds some names from a device's maker, product and serial, such as the links in `/dev/input/by-id`.
`inputcaps capture` replaced the serial where it stands alone, but not inside those names, nor in two other places
(`HID_UNIQ` and a battery's serial entry). The check before import missed them too.

A Bluetooth address could also stay in a capture if it came right after a word ending in two letters from A to F,
as in `Pad_AA:BB:…`.

## What changes

- The same serial gets the same number everywhere in one capture (`redacted-serial-1`). Maker and product stay
  readable, and a device without a serial keeps its name.
- A number that happens to equal a serial, such as a stick's range, stays: it says nothing about the device.
- Each file is searched once more before it is written. One that still holds something is left out, with a note.
- `inputcaps import` refuses a capture that holds a serial or an address in one of these places.

Nothing else changes: the library, its C interface and the snapshot schema work as in 1.1.1. The snapshots of
`inputcaps probe` never had this problem.

## Verified, and not

Checked in the lab on a real capture with a USB device that has a serial: 1.1.1 kept it in four files, 1.1.2 in none,
and 1.1.2 refuses the capture made with 1.1.1. The battery entry and the Bluetooth names are covered by tests with
made-up values only. Not yet checked with a real controller.

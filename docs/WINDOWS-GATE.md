<!-- SPDX-License-Identifier: LGPL-2.1-or-later -->
# Gate for phase 7: InputCaps for Windows

31 December 2026. For the owner. One decision, at the end. **It isn't ready to be made yet:** the work in
the first table is left.

On Windows, InputCaps lists the keyboards, mice and controllers that are connected and says which of
Windows' four input systems an app can reach each controller through (Raw Input, XInput,
Windows.Gaming.Input and GameInput). It warns when an app could get the same input twice, or when more Xbox
controllers are connected than XInput can handle. Nothing is released.

## Still to do before this gate

| Work | State |
| --- | --- |
| A test folder for your real controllers, with one file to send back | Made, as a ZIP outside this repository; not run on real hardware yet |
| Release notes | Drafted; what they say about testing is brought up to date before the release |

## What was checked, and where

| What | Where | Result |
| --- | --- | --- |
| Lints, tests, package, and the tool alone from Command Prompt and PowerShell | GitHub's Windows machine, on every pull request | Pass |
| Everything together, in one visit: devices, watching, `capture`, `explain`, the example programs in C, C++, Python and .NET | Windows 11 lab guest, with a simulated controller | Pass |
| Each simulated controller, and the guest's keyboard and mice, compared with Windows' own tools: ids, names, drivers, the list of game controllers, XInput's slots | Lab guest, on its desktop | Pass: no difference, and nothing missing |
| A capture made on Windows 11, read again on another system | Lab guest, then Linux | Pass, and it is now one of the tests |
| Two simulated USB controllers: listed once, as controllers, with the report layout Linux reads from them | Windows 11 lab guest, on its desktop | Pass |
| Unplugging and replugging a controller while InputCaps watches | Lab guest, simulated controller, in two visits | Pass: one update each time, and the same id |
| Button presses while another window is in front | Lab guest, simulated controller | Windows.Gaming.Input still gets them. XInput couldn't be tested: it doesn't list this controller |
| GameInput is loaded only when the app says that it brings it, and an old copy doesn't hide a newer one | GitHub's machine and the lab guest, with stand-ins and Windows' own old copy | Pass; everything an outside review of this part found is fixed |
| An app may unload InputCaps while a check is still running | GitHub's Windows and Linux machines, and the lab guest | Pass |

## What was not checked

No real controller has been connected to a Windows PC running InputCaps. All but the last are on the owner's
hardware list.

- a real controller by USB and Bluetooth, and an Xbox controller by cable and wireless adapter, with its battery
- a keyboard and mouse that share one receiver, and an Xbox 360 receiver with two controllers
- a virtual controller (ViGEm), and a Bluetooth controller with a name of your own
- XInput while another window is in front
- a controller seen through GameInput version 3 or later; no machine here has a new enough copy
- Steam Input, which can hide the real controller behind a virtual one
- five Xbox controllers at once, for the warning about XInput's limit of four
- a computer that isn't 64-bit Intel or AMD

## Known limits

- Everything behind one receiver counts as one device, because Windows gives no reliable way to tell the parts
  apart.
- Windows doesn't say a USB controller's speed or how often it is read, so both stay "unknown".
- The battery is known only for a single Xbox controller, from XInput, in four steps.
- Whether input arrives in the background depends on the app, so that is a table for app makers and not a
  warning.
- The program isn't signed, so Windows may warn before the first start.

## The decision

**Is phase 7 done, with the hardware list to be run before 1.2 is released?** To be asked when the first table
is empty.

- **Yes.** The code then does what the available machines can show. The hardware list needs your controllers, and
  anything it finds is fixed before 1.2.
- **Not yet.** The gate stays open until the hardware list has been run.

Either way, 1.2 isn't released without your separate yes.

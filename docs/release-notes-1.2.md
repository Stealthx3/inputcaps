# InputCaps 1.2.0 — release notes

*Draft: not released · Linux and Windows · snapshot schema 1.2.0 (additions only).*

InputCaps now runs on Windows. It reports there what it reports on Linux: which controllers, keyboards
and mice are present, what each can do, and through which of the system's input interfaces an app can
reach it. As on Linux it only looks: it opens no device, sends nothing to one and changes no setting.

## Who should update

- **You make an app for Windows:** this is the first version for you.
- **You use InputCaps on Linux:** nothing changes in which devices are found or how they are described. If you
  have 1.1.1 or earlier, update before you send anyone a capture: it can hold a device's serial number (below).

## Windows

- **Devices.** One entry per physical unit, with class, vendor and product, driver and its version, and
  how it is connected. The id stays the same when the unit is plugged in again.
- **Input paths.** For each controller, whether Raw Input, XInput, Windows.Gaming.Input and GameInput list it,
  and the reason where that can't be told.
- **Hotplug.** `inputcaps watch` and `inc_watch_new` report a device that comes or goes.
- **Two new findings.** `XINPUT_SLOTS_EXCEEDED`: more than four Xbox-style controllers, XInput's limit.
  `SEVERAL_INPUT_APIS`: a controller that an app could read twice, with how to read it once.
- **Battery.** The level of an Xbox-style controller, in four steps, when it is the only one connected.
- **Captures.** `inputcaps capture` writes what Windows reports into one file for a bug report, which
  replays on Linux too. Serials, addresses, names you gave a device and the computer's and user's names
  are taken out first.
- **The package.** One zip with `inputcaps.exe`, `inputcaps.dll`, the header and the schema. Nothing needs
  installing. It isn't code-signed, so Windows may warn before the first start.

## For apps

- **The C interface is the same.** No function changed, and the library names stay. On Windows
  `inc_watch_fd` gives an event to wait on instead of something to `poll`; `examples/c/probe.c` does both.
- **New values in snapshots.** Schema 1.2.0 only adds, for example the input interfaces `raw_input`, `xinput`,
  `gaming_input` and `gameinput`, the origin `software` and the reason `no_session`. If your app refuses
  values it doesn't know, teach it these first; the full list is in the changelog.
- **Give Windows.Gaming.Input time.** Its list fills within up to two seconds, longer than a probe waits by
  default. A controller not listed yet says `timeout`. Probe again a moment later, or set `gaming_input_ms`.
- **GameInput is your choice.** InputCaps never installs or ships it, and loads it only when your app says
  that it brings it (`gameinput`: true). Your app then answers for Microsoft's licence terms.
- **`inputcaps.dll` stays loaded** from the first probe until your process ends, even if you unload it.
- **A service sees no devices.** Windows lists input devices only to programs of a signed-in user; elsewhere
  InputCaps says `no_session` instead of "none".
- **A watch tells you when something goes wrong.** If a look fails inside InputCaps, you get an update with the old
  contents, every layer `unknown` with reason `internal`, and the next change is looked at again. If the watch can't
  go on, its last update has `watch_ended` with the reason; free it and start a new one. Before, a watch could stop
  without a word. A system call that never returns isn't noticed yet: the watch then stays silent.
- **Calls that never return** leave at most four threads behind per context, not one per probe.

The options and their defaults are in `docs/consumers.md`.

## Linux

`inputcaps explain` now says "not known" instead of "no" when it couldn't find out whether input reaches an
app, for example after a timeout. The snapshots themselves already told the two apart.

In a Flatpak, a controller that your account may not read was blamed on a missing Snap plug. InputCaps now says that
the account isn't in the `input` group, as it does outside the Flatpak.

A watch looks again within about 0.6 seconds of a change, even if a loose controller keeps coming and going, and it
says so if `/dev/input` itself disappears.

**Captures made with 1.1.1 or earlier can hold the serial number of a USB controller, keyboard or mouse**, inside
names that Linux builds from it. Fixed in 1.1.2, and so in 1.2: it is replaced there too, and `inputcaps import`
refuses an earlier capture that holds one. If you attached such a capture to a public report, the
[1.1.2 notes](release-notes-1.1.2.md) say how to check and replace it.

## Known limits on Windows

- Everything behind one wireless receiver counts as one device, because Windows gives no reliable way to
  tell the parts apart. The other kinds are listed in `other_classes`.
- A USB controller's speed and polling interval stay unknown.
- In a virtual machine, the host's keyboard and mouse are reported as physical.
- Remappers and controller mappings aren't looked at yet.
- Only 64-bit Intel and AMD computers.

## Verified, and not

Checked on GitHub's Windows machine with every change, and on Windows 11 (build 26200) with two simulated
USB controllers, including unplugging and replugging. The Linux checks are the same as for 1.1.

**Not checked:** no real controller has been connected to a Windows PC running InputCaps yet. That includes
Bluetooth, Xbox controllers, virtual controllers, Steam Input, a controller seen through GameInput, and
both new findings, which so far rest on made-up data. Windows 10 hasn't been tried.

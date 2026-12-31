# InputCaps on Windows (WS5, 1.2)

Status, 31 December 2026: **the code is written, the checks aren't finished.** Devices, input paths, hotplug,
findings and captures work on Windows. No real controller has been connected yet, and nothing for
Windows is released. What is left is in WINDOWS-GATE.md, in the repository's `docs` folder.

## What works now

`inputcaps.exe` runs by itself: no installer, no app around it and no Visual C++ redistributable. In
Command Prompt or PowerShell, in the folder it is in:

```
.\inputcaps.exe windows-facts                  (all sources)
.\inputcaps.exe windows-facts --source xinput  (one; repeat --source for more)
.\inputcaps.exe probe
```

| Source | What it lists | What it can't say |
| --- | --- | --- |
| `raw_input` | Every keyboard, mouse and HID collection: vendor, product and version, usage, buttons or keys, whether the interface is an XInput controller too (`IG_` in its name), whether it is Bluetooth, and where it sits in Plug and Play (container id, outermost enumerator, the name the device reports on its bus) | A device's own name; one device often has several entries |
| `xinput` | The four slots: subtype, rumble motors, buttons, wireless, battery | Any name or id; a fifth controller |
| `gaming_input` | Windows.Gaming.Input's `RawGameController` list: name, ids, axes, buttons, switches, wireless, motors | It starts empty and fills within a second or two, so it is watched for up to two seconds; an empty list means none appeared in that time |
| `gameinput` | Which copies of GameInput's runtime are in the system directory, in the redistributable's registered folder, beside the app's executable or loaded in the process, with the file's version. Nothing is loaded for it | Devices. A copy installed elsewhere is only seen when the process has loaded it |

- **No primary source.** Each is asked on its own, and answers aren't merged. `sightings` counts where
  the same vendor and product id turns up. That is the same *model*, not proof of the same unit, and
  XInput's slots have no ids to match at all.
- **A source that can't be read** says `unavailable` with the reason. That is not "no devices".
  Raw Input is one: in session 0 (a service, or an SSH login such as the lab's) Windows lists no
  raw-input devices at all, so an empty list there says `unavailable` instead of none. It needs a
  signed-in desktop session.
- **`probe`** gives the environment (Windows' build, whether the process is in an AppContainer) and
  the devices Raw Input lists, one per physical unit: Plug and Play's container id groups a unit's
  interfaces (a keyboard's keys and media keys are one device). Parts of the computer itself share
  the null container, so they are grouped by their outermost device instead. Each device has its
  class (from the HID usages; a choice among several is marked inferred), vendor, product and
  version, the name it reports on its bus, its transport from the outermost enumerator (USB,
  Bluetooth, ACPI as platform, `ROOT` and `SWD` as software devices) and the container id as a
  correlation key. Ids are `input:win-<hash of the container id>/<vid:pid>`: a USB container id is usually derived
  from the serial number, so it is sensitive and never in the clear in an id. A unit whose interfaces hold several classes, such
  as a wireless receiver's keyboard and mouse in one container, stays one device and lists the others
  in `other_classes`: Windows gives no reliable sign to split it. A unit on a software bus (the
  device above it is `ROOT` or `SWD` enumerated, as ViGEmBus is) is virtual, with transport
  `virtual`, whatever it calls itself; this is not yet checked against a real ViGEm pad. A USB
  unit's serial and a Bluetooth unit's address are in `uniq`, sensitive, as on Linux. A failed
  Plug and Play or Raw Input call makes the device `partial`, with the call and its code in the
  fields it left unknown. The driver layer names the unit's driver service and version (the one
  nearest the interface, past the generic HID keyboard and mouse class drivers). A HID collection's
  summary (applications, reports, vendor pages) comes from the preparsed data Raw Input already
  holds, through `HidP_GetCaps`, so no device is opened; Windows gives one size per report kind, so
  a summary with several report ids of one kind is marked inferred, and a keyboard or mouse that
  Raw Input lists as such has none. An Xbox-style pad's battery comes from XInput, as a level (`Critical`, `Low`, `Normal`, `Full`,
  the kernel's words) and never a percentage. XInput names no ids, so it is given only when there is
  one such pad and one connected slot, and is marked inferred; a Bluetooth device without
  XInput says `not_exposed`, because reading its own battery service would talk to it, and so does a
  USB pad, which may be cabled or behind a wireless dongle. Link speed
  and polling interval say `not_exposed`. Mapping and
  remapper layers
  say `not_implemented`; nodes and seats are Linux's. In session 0 the device layer says
  `no_session`.
- **`watch`** (`inputcaps watch`, `inc_watch_new`) re-probes when a device comes, goes or changes.
  A hidden top-level window, never shown, hears Windows' `WM_DEVICECHANGE` broadcasts
  (`DBT_DEVNODES_CHANGED`, arrival, removal), which need no registration; its class is registered
  under the library's own module, so a second copy bundled in the same process (IceCaps) runs its
  own. Dispatch mode's `inc_watch_fd` is an auto-reset event handle there. Broadcasts reach a
  signed-in desktop's windows, so in session 0 a watch starts but hears nothing.
- **Input paths**: one per Windows API that can reach a device. Every device has Raw Input; a pad or
  joystick also has Windows.Gaming.Input, and XInput when the unit has an XInput interface (`IG_`).
  XInput and Windows.Gaming.Input don't make devices of their own. XInput names no ids, so its slot
  is named only when one Xbox-style unit and one connected slot leave no doubt; with more, the path
  lists the slots it may be, or says that some units have no slot (XInput has four).
  Windows.Gaming.Input is matched by vendor and product id, so units of one model are told apart only
  by count. Both are asked only when a pad's paths are wanted (Windows.Gaming.Input takes up to two
  seconds).
- **The C library** (`inputcaps.dll`, `inputcaps.lib`, `inputcaps.h`) is the same API. It returns what
  `probe` does. `windows-facts` has no C function yet: its layout may change before 1.2.

### What it never does

It doesn't register for raw input, read key presses, mouse movement or controller state, or send rumble,
LED or other output. The library hands over interface names as Windows gives them, Bluetooth addresses included: it collects
what the app asks for and leaves censoring to the app or icereport (owner, 30 Dec). `windows-facts`, as
an app, masks those addresses in what it prints: any 12-hex-digit part of a name, which is how a
Bluetooth LE interface carries its address. A classic Bluetooth HID interface names none (only an
instance hash); where Windows names one, on the Bluetooth device itself, it has the same form.

GameInput is loaded only when the app says that it brings it, otherwise used only if the app has loaded it
itself, and never loaded by `inputcaps.exe`. What that means for an app is in [consumers.md](consumers.md). InputCaps calls the library's `GameInputInitialize` directly.
Microsoft's documentation describes only the way through its static library `gameinput.lib` and says
nothing about a direct call; the source of that static library, which is under the MIT License, makes
the same call. The declarations are our own, after Microsoft's MIT-licensed header for version 3
(`NOTICE`). Their layout is checked at compile time against what the header says; only a pad seen
through a real runtime proves it, and that is on the hardware list.

## What doesn't work yet

- A finding for Steam Input (the W2 checks below).
- `import` of a Linux capture (its symbolic links and `:` file names don't fit Windows). A Windows capture
  can be imported and replayed on every system.
- Remappers, LIRC and CEC layers. Windows has no LIRC and no CEC interface of its own.

## Plan

### W1 Backends
1. ~~The core, the command line and the C library build for Windows; environment; the four sources as
   facts.~~ Done.
2. Devices in snapshots. A physical device is found by its container id (Plug and Play), which groups
   the interfaces of one unit; no source is made primary, and what each one sees becomes the device's
   paths. Done: Raw Input's devices (part 1) and the paths per API (part 2).
3. ~~Hotplug~~ Done: `WM_DEVICECHANGE` on a hidden window, as DisplayCaps does (instead of
   `CM_Register_Notification`, which would need an interface class per device kind).
4. ~~HID report descriptors, driver names, battery and link, as on Linux where Windows says so.~~ Done.
5. GameInput's device list, only when an app has brought the runtime: written, not yet proven with a
   real runtime of version 3 or later.

### W2 Checks
- **Steam Input.** Steam can give a game a virtual controller and hide the real one, so an app sees one
  too many or the wrong one. To find out in the lab: how that looks in each source on Windows, and
  whether it can be told without looking into Steam's own process.
- **The four-controller ceiling.** XInput has four slots. When another source lists more controllers than
  slots in use, the app is losing some. The facts already carry both numbers.
- **Double input.** An `IG_` interface read through Raw Input and XInput gives everything twice.
- **Background input.** No finding: whether a pad's input arrives while another app is in front depends
  on the API and on how the app uses it, which InputCaps can't see, so a finding would show on every
  pad or on none. What is documented or measured per API is in [consumers.md](consumers.md).

### W3 Simulation and packaging
- Simulated pads in the Windows 11 dev guest. Lead option: real USB HID gadgets from icesuite-lab's device
  guest, passed on with usbredir.
- The release zip from `scripts/package-windows.ps1 -Release`. The binaries aren't code-signed, so
  SmartScreen may ask before the first run.

## Known limits

- **One container, several units.** Windows puts everything behind one receiver in one container,
  and gives no reliable sign to tell the units apart. An Xbox 360 wireless receiver with several pads
  becomes one device, as does a receiver with a keyboard and a mouse (its other classes are in
  `other_classes`). Linux sees each pad separately. Several pads behind one such receiver also count
  as one for `XINPUT_SLOTS_EXCEEDED`, so a fifth pad can go unnoticed there.
- **Virtual pads** are told by their software bus (`ROOT` or `SWD` above the unit, as ViGEmBus);
  not yet checked against a real ViGEm pad.
- **In a virtual machine** the host's keyboard and mouse (transport `other: vmbus` on Hyper-V) have the origin
  `physical`: origin says whether software on this system made a device, and the schema has no "not known" for it.
- **Windows.Gaming.Input's display name** stays out of the paths' labels: a user can rename a
  Bluetooth pad, and labels are plain text. The device's name is the one it reports on its bus.

### For the owner's hardware list

- A ViGEm (or other ViGEmBus) virtual pad: virtual, transport `virtual`.
- An Xbox 360 wireless receiver with two pads: one device, as documented above.
- A Bluetooth pad that the user renamed: the name appears nowhere in plain text.

## How it is tested

| Where | What |
| --- | --- |
| Every system | The facts' types, id parsing, address masking, sightings, the Windows environment |
| GitHub's Windows runner (MSVC) | clippy, the tests that need no Linux fixture, each source answering on its own, then the package: imports, the exe alone from both shells, the DLL through its C interface. The runner has a signed-in desktop: its run of 31 Dec 2026 was the first live Raw Input reading (2 devices), with XInput and Windows.Gaming.Input read too. A live probe there lists its devices: Hyper-V's synthetic keyboard and mouse as two devices on VMBus (transport `other: vmbus`), with no findings |
| The Windows 11 lab guest (MSVC, over SSH) | The same checks. An SSH login runs in session 0, where Raw Input lists no devices, so there it says `unavailable`; XInput, Windows.Gaming.Input and the GameInput check answer |
| The same guest's signed-in desktop | Two simulated USB pads: devices, driver, HID summary, paths, replugging under a watch ([RELEASE.md](RELEASE.md)) |
| The same, 31 Dec 2026 | Everything merged, compared with Windows' own tools (`scripts/sim/compare_windows.ps1`), and a capture that is now a fixture |
| Not yet | A real controller on Windows |

The Linux fixtures hold paths with `:`, so their tests run on Linux only.

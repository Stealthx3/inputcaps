# Using InputCaps from an application

InputCaps ships one C ABI, `libinputcaps.so.1` with `include/inputcaps.h`, which every language binds
without a binding package. Results are JSON in the published schema
(`schema/inputcaps-snapshot-v1.schema.json`). Working examples, which print identical output, are in
`examples/` (C, C++, Python with ctypes, .NET with P/Invoke); `scripts/gate-examples.sh` (on Windows
`scripts/gate-examples.ps1`, against the zip) builds and
runs them.

## The handles

| Handle | What it is | Freed with |
| --- | --- | --- |
| `inc_context` | A probe context: the system root, a probe thread, snapshot generations. | `inc_context_free` |
| `inc_snapshot` | One immutable result. Queries take no locks and do no I/O. | `inc_snapshot_free` |
| `inc_watch` | Hotplug: a new snapshot and its diff whenever input devices appear or disappear. | `inc_watch_free` |

Strings returned as `char *` are the caller's: free them with `inc_string_free`. Strings returned as
`const char *` are borrowed from the handle they came from. A function that fails returns `NULL` (or
-1) and sets a per-thread message, read with `inc_last_error()`.

## Versions

| Call | Returns |
| --- | --- |
| `inc_abi_version()` | The ABI major, 1 (the soname's number). |
| `inc_version()` | The library's version, e.g. `"1.1.0"`: a static string, never `NULL`, no context needed. Added in 1.1, so look it up with `dlsym` if the app also runs against 1.0. |
| `inc_schema_version()` | The JSON schema version snapshots follow, e.g. `"1.0.0"`. |

## Linking the Rust crate into another library

`inputcaps-ffi` sets the soname `libinputcaps.so.1` through its `soname` feature, on by default.
Cargo passes that link argument on to any cdylib that links the crate, so a library that bundles
InputCaps into its own shared object (IceCaps) depends on it with `default-features = false`.
`scripts/gate-examples.sh` builds such a dependent library both ways and checks its soname.

## Probing

```c
inc_context *ctx = inc_context_new();                  /* or inc_context_new_fixture(dir) */
inc_snapshot *s = inc_probe(ctx, scope_json, options_json);
```

`scope_json` (`NULL`: everything) limits the work to what the app needs, and InputCaps reads only that:

```json
{"device_classes": ["gamepad", "joystick"], "fields": ["mapping", "battery", "findings"]}
```

Each field is `"all"` or a list: `device_classes`, `devices` (ids), `layers`, `fields`, `app_apis`.

`options_json` (`NULL`: the defaults) — every key is optional:

| Key | Default | Meaning |
| --- | --- | --- |
| `deadline_ms` | 150 | Per-backend deadline; 0 waits for every backend. |
| `mappings` | none | SDL mapping lines (a `gamecontrollerdb.txt`'s contents), checked first. |
| `rule_dirs`, `quirk_dirs` | none | The app's own rule and quirk packs. |
| `cec` | false | Opt-in: CEC queries (query messages only). |
| `drift_sample_ms` | none | Opt-in: stick drift. 0 checks the rest position only; more also samples pads' axes (never keyboards or mice). |
| `gaming_input_ms` | `deadline_ms` | Windows: how long a pad's paths wait for Windows.Gaming.Input's list; 0 waits for the whole list (up to 2 s). Applies with `deadline_ms` 0 too. |
| `gameinput` | if loaded | Windows: `true` says your app brings GameInput, so InputCaps may load it; `false` never asks it; not set, it is asked only if your app has loaded it (below). |
| `gameinput_ms` | `deadline_ms` | Windows: how long a pad's paths wait for GameInput; 0 waits up to 5 s. Raise it for the first probe (below). |
| `redact` / `redaction` | on | Serials and Bluetooth addresses hashed. Device names stay plain. |

On Windows a pad's paths include Windows.Gaming.Input, whose controller list starts out empty and
fills by itself within up to two seconds. A probe doesn't wait for that by default: the list is
watched only until `gaming_input_ms` (the usual deadline unless set), everything else is returned
as usual, and a pad not yet listed gets a Windows.Gaming.Input path that says `timeout` with the
time watched, not "not listed". An app that wants the whole list asks with `gaming_input_ms` 0, or
probes again a moment later. Windows.Gaming.Input is asked only when paths are in scope and there
is a pad or joystick.

On Windows `inputcaps.dll` stays loaded from the first probe until your process ends, even if you unload
it. A probe that passed its deadline leaves its thread to finish, and that thread needs the library's code.
If four calls to Windows.Gaming.Input haven't returned, it isn't asked again until one does.

Once Windows.Gaming.Input has been asked, COM's multithreaded apartment stays until your process ends. Your own
threads choose their apartment as before. One that uses COM without starting it gets the multithreaded apartment
instead of `CO_E_NOTINITIALIZED`.

### GameInput

InputCaps never installs, ships or downloads Microsoft's GameInput. Whether it uses a copy is up to your
app:

| `gameinput` | Rust | What InputCaps does |
| --- | --- | --- |
| not set | `GameInputUse::IfLoaded` | Asks GameInput only if your app had loaded it before InputCaps first asked another controller API. Loads nothing, whatever lies beside your app |
| `true` | `with_gameinput()` | You say that your app brings GameInput. InputCaps uses the copy that is loaded, or else loads one |
| `false` | `without_gameinput()` | Neither loads nor asks it |

With `true` and nothing loaded, the choice is that of Microsoft's own loader: the highest version among
`GameInput.dll` and `GameInputRedist.dll` in the system directory, the redistributable in its own folder
if the system directory has none, and `GameInputRedist.dll` beside your executable. A `GameInput.dll`
beside your executable is never loaded. **Say `true` only if you control what lies beside your
executable:** a tool that people run from a downloads folder would load whatever carries that name there.

If several copies are loaded, InputCaps asks the one with the highest version that has the function it
needs; one that is too old is passed over, and not tried again in that process.

If your app loads GameInput only after the first probe, or if only Windows' own `GameInput.dll` is
loaded, InputCaps can't tell your copy from one that another API brought in; say `true` then. Once
InputCaps has used a copy, later probes use the same one, also without `true`. When GameInput is asked:

- Asking may start the GameInput service, so the first answer can take longer than the usual 150 ms.
  Give that probe a longer `gameinput_ms`, such as 2000, or probe again: a later probe first waits for a
  call that is still running, then asks for a fresh list, all within its own deadline.
- If GameInput doesn't answer by the deadline, the probe goes on without it. The call's thread stays
  until the call returns, and no second one runs meanwhile.
- GameInput then stays loaded for the life of your process, as with Microsoft's own loader. A library
  without the function InputCaps needs is let go at once and not loaded again.
- If you ship GameInput, you answer for Microsoft's licence terms.

InputCaps asks for the list of controllers only. It reads no input, sends no rumble and leaves the
focus policy alone. A pad is matched by its container. Where that isn't possible it is matched by model
and count, which is weaker, and the path's `GameInput` hop says so. When a pad's `gameinput` path can't
say, its reason does: `not_requested` (turned off), `library_missing` (no copy it may use),
`not_exposed` (a runtime older than version 3 of the API, the pad isn't listed, or GameInput gives no
ids to tell), `timeout`, or `read_error` with the call and its code.

Then `inc_snapshot_json`, `inc_snapshot_device_count` / `_device_id` / `_device_json` and
`inc_snapshot_findings_json` read the result.

## Watching

```c
inc_watch *w = inc_watch_new(ctx, scope_json, options_json, INC_WATCH_DISPATCH, on_update, user);
```

The first delivery is the starting snapshot (every device in the diff's `added`, `from_generation`
0), so an app that starts from the watch can't miss a change between a probe and the watch. Then each
hotplug inside the scope delivers the new snapshot and a diff (`added`, `removed`, `changed`,
`system_changed`). The snapshot passed to the callback is borrowed for the call; keep it with
`inc_snapshot_clone`.

- `INC_WATCH_THREAD`: the callback runs on the library's event thread.
- `INC_WATCH_DISPATCH`: poll `inc_watch_fd(w)` for readability in the app's own loop, then call
  `inc_watch_dispatch(w)`; the callback runs on that thread. At most 32 undelivered updates are kept.

If a look fails inside the library (a bug), the watch goes on. You get an update with the old contents, in which
every layer in scope is `unknown` with reason `internal` and `system_changed` is true; the values are as old as their
read times say. The next change is looked at again, and a look that works brings an update with the real state.

If the watch itself can't go on (Windows or the kernel stops telling it about changes, or it fails inside the
library), its last update looks the same and its diff has `watch_ended` with the reason in words (1.2 and later; the
field is absent otherwise). Nothing follows. Free the watch and start a new one if you still need it.
On Linux that happens when `/dev/input` itself goes, as it can with the last input device. Until it is back, a new watch is
refused.

A look stuck in a system call that never returns isn't noticed yet: the watch then stays silent.

`inc_watch_free` stops the watch and returns once no callback is running. Never call it from inside
the callback. A fixture context has no hotplug and refuses a watch.

## The icereport attachment

```c
char *report = inc_snapshot_report_json(s, 60000);   /* 0: no size cap */
```

A redacted report an app can attach to an icereport bug report:

```json
{"format": "inputcaps-report-v1", "library_version": "…", "schema_version": "1.0.0",
 "generation": 3, "redaction": {…},
 "summary": {"devices": [{"id", "class", "name", "transport", "origin"}], "findings": […]},
 "snapshot": {…}, "truncated": false}
```

Redaction is always applied, whatever the probe's options were: anything kept in the clear is
redacted with the default policy. When the report is larger than `max_bytes` the full snapshot is
left out (`"snapshot": null, "truncated": true`) and the summary stays; if even the summary doesn't
fit, the call returns `NULL`. The shape is provisional until icereport's attachment format is agreed.

## A context that recovers

Each context has one probe thread. If a backend panics, that probe returns every layer in scope as
`unknown` with reason `internal` and the thread carries on; if the thread stopped, or is stuck past
its deadline on an earlier probe, the next call starts a new one. At most four stuck threads are left
behind per context; then probes report `timeout` until one of them ends. A slow system reports `timeout`
instead. A probe with no deadline (`deadline_ms` 0) is never taken for stuck: a later call waits
behind it, so an app that probes without a deadline should do so off its UI thread. Every snapshot
names the `library_version` that made it.

## What InputCaps collects, and who censors it

InputCaps collects what the app asks for: the scope and opt-ins decide what is read, and nothing is
sent anywhere. Censoring for a report or a bug tracker is the app's job, or icereport's, not the
library's (the owner's rule for the caps libraries, 30 Dec 2026). The redaction policy that exists
stays as it is:

- Bluetooth addresses and serials are `Sensitive` values; the default policy shows them as a short,
  unsalted hash of the value, the same on every machine and in every app, so they stay stable keys.
  A Bluetooth address is hashed in upper case, as AudioCaps hashes it, so one headset's audio
  endpoint and its media buttons share the hash.
- Device names and CEC OSD names are plain text under every policy, as in AudioCaps and DisplayCaps.
- A CEC physical address is a 16-bit number (`4096` is `1.0.0.0`), as in AudioCaps and DisplayCaps.
- On Windows a USB unit's serial (from its Plug and Play instance id) and a Bluetooth unit's address
  are kept in `identity.uniq` as `Sensitive` values, as Linux keeps `uniq`; the address is written as
  six lower-case hex pairs joined by `:`, as Linux writes it.
- A replayed capture's serials, containers and Bluetooth addresses are `redacted` with that capture's own numbers
  (`redacted-serial-1`, `container1`, `00:00:5E:00:53:00`), whatever the policy: they tell units apart within that capture only.
- The ids of such devices carry these numbers too (`bluetooth-00-00-5e-00-53-00`, `win-container1`): never match devices of two
  captures by id.
- `inputcaps capture`, as an app, censors: a capture holds no serial, address, container id, computer or
  user name. On Windows the names of Bluetooth units are replaced too, because a user can give them, and
  container ids become numbers of that capture. So captures can't be joined by container, neither with each
  other nor with another caps library's. That is on purpose: people attach captures in public. Joining is
  for live snapshots.

## Joining devices across the caps libraries on Windows

A device's `correlation` keys join it with what the other caps libraries report. On Windows the key
for one physical unit is its Plug and Play container, the form InputCaps sets for the other caps
libraries to follow:

```json
{"kind": "pnp_container", "id": {"kind": "serial", "clear": "6f5c3a2e-1b4d-4c8e-9a7f-2d3e4f5a6b7c"}}
```

- `id` is `DEVPKEY_Device_ContainerId`, lower case, without braces, and a `Sensitive` value with
  the serial kind: `clear`, or `redacted` with the hash of that lower-case form, by the caller's
  redaction policy. The library collects it and the app censors it, as with serials.
- Why sensitive: Microsoft documents that a USB device's container id is usually a version 5 UUID
  hashed from its serial number, vendor and product id and revision, or fixed in its firmware, so
  it is the same on every PC and identifies one physical unit like a serial does (*Avoiding Device
  Container Conflicts*, learn.microsoft.com). For the same reason device ids carry only its hash
  (`input:win-<hash>/<vid:pid>`), and `inputcaps windows-facts` prints it hashed.
- The null container, `00000000-0000-0000-ffff-ffffffffffff`, which Windows gives every part of the
  computer itself, is never a key: it would join a laptop's keyboard, touchpad and speakers.
- A Bluetooth unit also carries a `bluetooth` key with its address, as on Linux.

## Reading a pad while your app isn't in front (Windows)

Whether input still arrives depends on the API and on how your app uses it. InputCaps can't see the
second, so it gives no finding for this. As of 31 December 2026:

| API | While another app is in front | Source |
| --- | --- | --- |
| Raw Input | Nothing arrives, unless the app registered with `RIDEV_INPUTSINK` and a target window (`RIDEV_EXINPUTSINK`: only what the app in front doesn't take) | Documented: [RAWINPUTDEVICE](https://learn.microsoft.com/windows/win32/api/winuser/ns-winuser-rawinputdevice) |
| GameInput | Nothing arrives by default on a PC. From GameInput v4 `EnableBackgroundInput` changes that, before it `SetFocusPolicy` | Documented: [GameInput fundamentals](https://docs.xbox.com/build/core-features/common/input/overviews/input-fundamentals), read on 31 December 2026 (the page has no date) |
| XInput | Unclear. Windows 10 and later switch controller input by window focus, according to Microsoft, but a developer measured that button presses still arrive | Documented: [XInputEnable](https://learn.microsoft.com/windows/win32/api/xinput/nf-xinput-xinputenable). Against it: [Microsoft Q&A](https://learn.microsoft.com/answers/a/12803981). **Not measured by us:** XInput doesn't list our simulated pad |
| Windows.Gaming.Input | Button presses still arrive in a desktop program that reads `RawGameController` | **Measured** on Windows 11 (build 26200) with a simulated USB gamepad, in two runs. Not documented: the pages of [Gamepad](https://learn.microsoft.com/uwp/api/windows.gaming.input.gamepad.getcurrentreading) and [RawGameController](https://learn.microsoft.com/uwp/api/windows.gaming.input.rawgamecontroller.getcurrentreading) don't mention it. Not measured for a packaged (UWP) app |

If your app needs a pad in the background, test it with the API you use, on the Windows version you
support.

## Sandboxes

InputCaps never fails in a sandbox. What the sandbox hides is `unknown` with reason `not_granted`;
`environment.sandbox.missing` names each permission with the devices it hides and the exact fix.
Templates are in `packaging/` (results in `packaging/README.md`).

- Flatpak: `--device=input` (Flatpak 1.15.6 and later; `--device=all` before), required.
- Snap: `joystick` for pads, required (without it the input devices' sysfs and udev data are refused
  too), and `raw-input` for the other input nodes, optional.

A missing required permission raises `SANDBOX_PERMISSION_MISSING` (severity error), the code
AudioCaps and DisplayCaps use too; its hint names the permissions and their fix lines. Optional ones
appear in `environment.sandbox.missing` only.

In a strict snap with only `joystick`, sysfs refuses a device's addresses, so a Bluetooth device that
BlueZ carries over uhid (every Bluetooth LE one) is reported as virtual, with an id that changes on
every reconnect. In the lab the names and vendor and product ids of such a pad and of a virtual one were
refused as well; a USB pad wasn't tried. **Connecting `hardware-observe` too is enough:** the device is then the
physical Bluetooth device it is, with the same id as outside the snap. `raw-input` and `system-observe` don't help
here. Without `hardware-observe`, don't hide virtual pads in a snap. A Flatpak shows such a device correctly with
any permissions, even with none.

## SDL3 notes for IceBreaker and IceFin Player

Both use SDL3 for pads; InputCaps explains what SDL will and won't see. It never changes SDL's
behaviour itself: the app acts on the answer.

- **Mapping.** `mapping.state` per pad says whether SDL has a mapping for its GUID (`mapped`), will
  fall back to the kernel's default layout (`kernel_default`), or has none (`unmapped`, finding
  `UNMAPPED_CONTROLLER`). Pass the same `gamecontrollerdb.txt` lines the app gives
  `SDL_AddGamepadMappingsFromFile` as `mappings`, so InputCaps answers for the database the app uses.
  The lookup matches both the SDL 2 and SDL 3 GUID forms.
- **Duplicate input (IceBreaker's case).** When Steam Input or another remapper mirrors a pad, both
  the pad and its shadow can be opened, and an app that opens every pad sees each press twice
  (`DUPLICATE_INPUT`; the shadow carries `shadow_of`). The app can open only one of the pair, for
  example through SDL's `SDL_HINT_GAMECONTROLLER_IGNORE_DEVICES` (vendor/product of the one to skip),
  set before SDL initialises its gamepad subsystem.
- **Hidden or grabbed pads.** `HIDDEN_BY_REMAPPER` and `GRABBED_DEVICE` explain a pad SDL can't see or
  that delivers nothing; the remapper's own pad is the one to use.
- **Drift.** `STICK_DRIFT` (opt-in) reports the rest offset against the driver's flat and fuzz; a
  dead zone above the reported offset hides it.
- **IceFin Player's controller layer** should take findings for the paths it uses
  (`fields: ["paths", "findings"]`): each finding names its layer, so the UI can say whether the fix is
  in the app, the system or the device.

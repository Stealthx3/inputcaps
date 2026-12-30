# Packaging InputCaps in sandboxed apps

- `flatpak/finish-args.yml`: the Flatpak permissions InputCaps uses, each with what it shows.
- `flatpak/io.github.stealthx3.InputCapsProbe.yml`: the sandbox gate's test app, as a
  flatpak-builder manifest.
- `snap/snapcraft.yaml`: the plugs InputCaps uses in a strict snap, each with what it shows.

Bundle `libinputcaps.so.1` with the app (Flatpak: `/app/lib`; snap: `$SNAP/lib` on
`LD_LIBRARY_PATH`). It needs only glibc 2.34 or later, so one build runs on current distributions, in
the freedesktop 24.08 runtime and in core24.

## What each permission shows (verified by `scripts/gate-sandbox.sh`)

A simulated Xbox pad and a keyboard among six input devices. Every run exits 0; what is hidden is
`unknown` (`not_granted`) and the missing permission is named with its fix and the devices it hides.

### Flatpak 1.16.6, freedesktop 24.08 (Debian 13 guest)

| Permissions | Devices | Readable | Missing (devices hidden) | Findings |
| --- | --- | --- | --- | --- |
| none | 6 | none | `--device=input` (6) | `SANDBOX_PERMISSION_MISSING` |
| `--device=input` | 6 | pad and 5 others | — | — |
| `--device=all` | 6 | pad and 5 others | — | — |

Flatpak doesn't expose the udev database, so classes come from capability bits; they match the
host's. The Python example runs inside the sandbox against the bundled library.
`--system-talk-name=org.shadowblip.InputPlumber` is reported as optional (Remapper layer).

### Strict snap, snapd 2.78 (Ubuntu 24.04, kernel 6.8)

| Plugs connected | Classes | Readable | Missing (devices hidden) | Inferred connected | Findings |
| --- | --- | --- | --- | --- | --- |
| none | all `other` | none | `joystick` (6) | — | `SANDBOX_PERMISSION_MISSING` |
| `joystick` | as the host | pad and 4 others | `raw-input` (1) | `joystick` | — |
| all four | as the host | pad and 5 others | — | `raw-input` | — |

- Without `joystick` the profile refuses the input devices' sysfs attributes and udev data as well
  as their nodes, so no class is known; every device counts under `joystick` until it is connected.
- The profile refuses `access(2)` as well as `open`, but not `stat` or reading the ACL, so InputCaps
  judges a refused node by its mode bits and POSIX ACL: readable by those means a missing plug, never
  a seat problem (`NODE_NO_ACCESS` stays silent).
- `joystick` alone opens some non-pad nodes, so `raw-input` is reported connected only when no input
  node is refused.

Not yet run: the desktop sessions (GNOME, Plasma, Sway), where udev's `uaccess` ACLs grant the
seat's user its pads instead of the `input` group the gate's user is in.

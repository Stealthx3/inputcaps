#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# sdl-builtin.sh — refreshes crates/inputcaps-backends/data/sdl3-builtin-linux.txt from the SDL 3
# library the lab guest has installed (Debian's libsdl3-0). Runs inside the guest only:
#   scripts/lab.sh run 'bash scripts/sim/sdl-builtin.sh'   then pull the file back.
# The built-in database is a set of string constants in the library; a Linux build holds only the
# Linux entries. Update the version line of the header if the package changed.
set -euo pipefail
lib="$(readlink -f /usr/lib/x86_64-linux-gnu/libSDL3.so.0)"
out=crates/inputcaps-backends/data/sdl3-builtin-linux.txt
head -4 "$out" > "$out.new"
strings -n 20 "$lib" | grep -E '^([0-9a-f]{32}|xinput|default),' >> "$out.new"
mv "$out.new" "$out"
echo "sdl-builtin: $(grep -vc '^#' "$out") entries from $lib ($(dpkg-query -W -f '${Version}' libsdl3-0))"

#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# An app may unload libinputcaps.so while a probe that passed its deadline still has a thread running.
# Runs scripts/unload-test.c against the built library and fails if the app crashes.
#
# InputCaps does nothing for this itself: glibc keeps a library loaded while a thread still has
# thread-local clean-up registered from it, and Rust's threads register some. The library isn't linked
# with nodelete, so this check is a guard: it fails if glibc or Rust ever stops protecting the app.
# Not reached: a thread that was started but hasn't registered its clean-up yet (docs/DECISIONS.md).
# Usage: scripts/check-unload.sh [LIB]   (default target/release/libinputcaps.so)
set -euo pipefail
cd "$(dirname "$0")/.."
lib="$(realpath "${1:-target/release/libinputcaps.so}")"
work="$(mktemp -d)"; trap 'rm -rf "${work:?}"' EXIT
cc -std=gnu11 -Wall -Wextra -Werror scripts/unload-test.c -o "$work/unload-test" -ldl -lpthread
cp -r tests/fixtures/lab-base "$work/capture"
os="$work/capture/root/etc/os-release"; rm -f "$os"; mkfifo "$os"
echo "glibc: $(getconf GNU_LIBC_VERSION); flags: $(readelf -d "$lib" | grep -E 'FLAGS' | tr -s ' ' | tr '\n' ' ' || true)"
fail=0
for how in main thread; do
  for _ in 1 2 3 4 5; do
    rc=0; out="$(timeout 30 "$work/unload-test" "$lib" "$work/capture" $([ "$how" = main ] || echo thread) 2>&1)" || rc=$?
    echo "$how: $out (exit $rc)"; [ "$rc" -eq 0 ] || fail=1
  done
done
[ "$fail" -eq 0 ] && echo 'unload: ok' || { echo 'unload: FAIL'; exit 1; }

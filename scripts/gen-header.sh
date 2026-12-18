#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
# Adapted from AudioCaps main (commit 6f0fa63) scripts/gen-header.sh; renamed for InputCaps.
# Regenerates include/inputcaps.h with cbindgen (a build tool, MPL-2.0; not linked or shipped).
# `--check` fails when the committed header is out of date.
set -euo pipefail
cd "$(dirname "$0")/.."
. ~/.cargo/env 2>/dev/null || true
command -v cbindgen >/dev/null || cargo install cbindgen --locked --version 0.29.2 >/dev/null
out=include/inputcaps.h
gen() { cbindgen --quiet --config crates/inputcaps-ffi/cbindgen.toml --crate inputcaps-ffi --output "$1" crates/inputcaps-ffi; }
if [ "${1:-}" = --check ]; then
  tmp="$(mktemp)"; trap 'rm -f "$tmp"' EXIT
  gen "$tmp"
  diff -u "$out" "$tmp" && echo "header: current"
else
  gen "$out"
  echo "header: $out"
fi

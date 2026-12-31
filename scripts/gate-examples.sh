#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# Adapted from AudioCaps main (commit 6f0fa63) scripts/gate-examples.sh; InputCaps' functions, a live
# hotplug watch instead of fixture watches.
# Phase 6 gate, the consumer half: the examples (C, C++, Python, .NET) build against the generated
# header and the shared library, print identical output on the fixtures, and see a hotplug through
# a watch on the live guest. Also: header current, soname, only inc_* exported, error paths
# (valgrind). Run in the guest: scripts/lab.sh run 'bash scripts/gate-examples.sh'
set -euo pipefail
cd "$(dirname "$0")/.."
. ~/.cargo/env 2>/dev/null || true
out="target/examples-gate"; rm -rf "$out"; mkdir -p "$out"
fail=0; say() { printf '%-46s %s\n' "$1" "$2"; }
bad() { say "$1" "FAIL${2:+ ($2)}"; fail=1; }

cargo build --release -q -p inputcaps-ffi
lib=target/release/libinputcaps.so
soname="$(readelf -d "$lib" | sed -n 's/.*SONAME.*\[\(.*\)\]/\1/p')"
[ "$soname" = libinputcaps.so.1 ] && say soname "ok ($soname)" || bad soname "$soname"
ln -sf libinputcaps.so target/release/libinputcaps.so.1
bash scripts/gen-header.sh --check >/dev/null && say "header current" ok || bad "header current"

# The soname reaches a cdylib that links the crate only through the `soname` feature: built once
# with default features off (no soname expected) and once with the feature (Cargo passes it on).
dep="$PWD/$out/dependent"; mkdir -p "$dep/src"
cp Cargo.lock "$dep/"
echo 'pub use inputcaps::inc_version;' > "$dep/src/lib.rs"
for feat in off on; do
  f='default-features = false'; [ "$feat" = on ] && f='default-features = false, features = ["soname"]'
  cat > "$dep/Cargo.toml" <<EOF
[package]
name = "soname-probe"
version = "0.0.0"
edition = "2021"
[lib]
crate-type = ["cdylib"]
[dependencies]
inputcaps-ffi = { path = "$PWD/crates/inputcaps-ffi", $f }
[workspace]
EOF
  if CARGO_TARGET_DIR="$PWD/target/soname-probe" cargo build -q --offline --release \
       --manifest-path "$dep/Cargo.toml" 2>"$dep/build.err"; then
    got="$(readelf -d target/soname-probe/release/libsoname_probe.so | sed -n 's/.*SONAME.*\[\(.*\)\]/\1/p')"
    want=""; [ "$feat" = on ] && want=libinputcaps.so.1
    [ "$got" = "$want" ] && say "soname in a dependent cdylib, feature $feat" "ok (${got:-none})" \
      || bad "soname in a dependent cdylib, feature $feat" "${got:-none}"
  else
    bad "soname in a dependent cdylib, feature $feat" "build failed: $(tail -c 200 "$dep/build.err")"
  fi
done

# Only inc_* symbols are exported.
extra="$(nm -D --defined-only "$lib" | awk '$2 ~ /^[TDBR]$/ {print $3}' | grep -v '^inc_' || true)"
[ -z "$extra" ] && say "exports inc_* only ($(nm -D --defined-only "$lib" | grep -c ' T inc_') functions)" ok \
  || bad "exports inc_* only" "$(echo $extra | head -c 200)"

cc -std=c11 -Wall -Wextra -Werror -Iinclude examples/c/probe.c -Ltarget/release -linputcaps -o "$out/probe-c"
c++ -std=c++17 -Wall -Wextra -Werror -Iinclude examples/cpp/probe.cpp -Ltarget/release -linputcaps -o "$out/probe-cpp"
# The header also compiles on its own as strict C99 and as C++11.
echo '#include "inputcaps.h"' | cc -std=c99 -pedantic -Werror -Iinclude -x c -c - -o /dev/null
echo '#include "inputcaps.h"' | c++ -std=c++11 -pedantic -Werror -Iinclude -x c++ -c - -o /dev/null
say "C and C++ build (-Werror; header c99, c++11)" ok
# A missing compiler and a C# example that doesn't compile are different failures (as in AudioCaps).
have_cs=0
if ! command -v mcs >/dev/null || ! command -v mono >/dev/null; then
  bad ".NET example" "no mcs/mono"
elif mcs -nologo -out:"$out/probe-cs.exe" examples/dotnet/Probe.cs; then
  have_cs=1
else
  bad ".NET example" "Probe.cs doesn't compile"
fi

export LD_LIBRARY_PATH="$PWD/target/release" INPUTCAPS_LIB="$PWD/$lib"
for fx in lab-base lab-sim ${EXTRA_FIXTURES:-}; do
  dir="tests/fixtures/$fx"
  "$out/probe-c" "$dir" > "$out/$fx.c.txt"
  "$out/probe-cpp" "$dir" > "$out/$fx.cpp.txt"
  python3 examples/python/probe.py "$dir" > "$out/$fx.py.txt"
  langs="cpp py"
  if [ "$have_cs" = 1 ]; then mono "$out/probe-cs.exe" "$dir" > "$out/$fx.cs.txt"; langs="$langs cs"; fi
  for l in $langs; do
    cmp -s "$out/$fx.c.txt" "$out/$fx.$l.txt" || { bad "$fx: $l vs c"; diff "$out/$fx.c.txt" "$out/$fx.$l.txt" | head -10; }
  done
  grep -q '^report_bytes [1-9]' "$out/$fx.c.txt" || bad "$fx: report"
  say "$fx ($(sed -n 's/^devices //p' "$out/$fx.c.txt") devices, $(wc -l < "$out/$fx.c.txt") lines)" "identical: c $langs"
done

# Live: each watch's first delivery is the starting snapshot; a pad plugged in arrives next.
live_watch() { # $1 label, then the command
  local label="$1"; shift
  INC_EXAMPLE_WATCH_S=6 "$@" > "$out/live-$label.txt" 2>&1 &
  local pid=$!
  sleep 2
  sudo python3 scripts/sim/simdev.py xbox --seconds 2 >/dev/null 2>&1 || true
  wait "$pid" || true
  local first second
  first="$(grep -m1 '^watch ' "$out/live-$label.txt" || true)"
  second="$(grep '^watch ' "$out/live-$label.txt" | sed -n 2p)"
  if [[ "$first" == *"initial yes" && "$second" == *"initial no" ]]; then
    say "live watch: $label" "ok ($(grep -c '^watch ' "$out/live-$label.txt") deliveries)"
  else
    bad "live watch: $label" "$(grep '^watch ' "$out/live-$label.txt" | tr '\n' ';')"
  fi
}
live_watch c-dispatch "$out/probe-c"
INC_EXAMPLE_WATCH_MODE=thread live_watch c-thread "$out/probe-c"
live_watch python python3 examples/python/probe.py
[ "$have_cs" = 1 ] && live_watch dotnet-thread mono "$out/probe-cs.exe"

# Errors come back through inc_last_error, not crashes.
cat > "$out/errors.c" <<'C'
#include <stdio.h>
#include <string.h>
#include "inputcaps.h"
static void cb(void *u, const inc_snapshot *s, const char *d) { (void)u; (void)s; (void)d; }
int main(void) {
    int bad = 0;
    if (inc_context_new_fixture("/nonexistent") || !*inc_last_error()) bad |= 1;
    inc_context *c = inc_context_new_fixture("tests/fixtures/lab-sim");
    if (inc_probe(c, "{\"layers\":\"some\"}", NULL) || !strstr(inc_last_error(), "scope")) bad |= 2;
    if (inc_probe(c, NULL, "{\"nope\":1}") || !strstr(inc_last_error(), "options")) bad |= 4;
    if (inc_watch_new(c, NULL, NULL, INC_WATCH_DISPATCH, cb, NULL) || !strstr(inc_last_error(), "fixture")) bad |= 8;
    if (inc_watch_new(c, NULL, NULL, 7, cb, NULL) || !strstr(inc_last_error(), "mode")) bad |= 16;
    inc_snapshot *s = inc_probe(c, NULL, "{\"deadline_ms\":0}");
    if (inc_snapshot_device_id(s, 100000) || inc_snapshot_device_json(s, "nope")) bad |= 32;
    if (inc_snapshot_report_json(s, 16) || !strstr(inc_last_error(), "max_bytes")) bad |= 64;
    inc_snapshot *s2 = inc_snapshot_clone(s);
    inc_snapshot_free(s);
    char *j = inc_snapshot_json(s2);
    if (!j || !strstr(j, "\"schema_version\"")) bad |= 128;
    inc_string_free(j);
    char *r = inc_snapshot_report_json(s2, 0);
    if (!r || !strstr(r, "\"format\":\"inputcaps-report-v1\"")) bad |= 256;
    inc_string_free(r);
    inc_snapshot_free(s2);
    if (inc_watch_fd(NULL) != -1 || inc_watch_dispatch(NULL) != 0) bad |= 512;
    inc_snapshot_free(NULL); inc_string_free(NULL); inc_watch_free(NULL); inc_context_free(NULL);
    inc_context_free(c);
    printf("errors %d\n", bad);
    return bad;
}
C
cc -std=c11 -Wall -Werror -Iinclude "$out/errors.c" -Ltarget/release -linputcaps -o "$out/errors"
vg() { valgrind -q --error-exitcode=9 --leak-check=full --show-possibly-lost=no --errors-for-leak-kinds=definite "$@"; }
if command -v valgrind >/dev/null; then
  vg "$out/errors" >/dev/null && say "error paths (valgrind)" ok || bad "error paths (valgrind)"
  vg "$out/probe-c" tests/fixtures/lab-sim >/dev/null && say "C example (valgrind)" ok || bad "C example (valgrind)"
  INC_EXAMPLE_WATCH_S=2 vg "$out/probe-c" >/dev/null && say "C example live watch (valgrind)" ok || bad "C example live watch (valgrind)"
else
  bad "valgrind" "not installed"
fi
[ "$fail" = 0 ] && echo "examples gate: PASS" || { echo "examples gate: FAIL"; exit 1; }

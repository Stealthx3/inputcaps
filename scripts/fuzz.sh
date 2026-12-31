#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# Adapted from DisplayCaps main (commit 7c40789) scripts/fuzz.sh: InputCaps targets and seeds.
# fuzz.sh — seed, run and summarise the cargo-fuzz targets. Runs inside the build guest:
#   scripts/lab.sh run 'bash scripts/fuzz.sh build'
#   scripts/lab.sh run 'bash scripts/fuzz.sh seed'
#   scripts/lab.sh run 'bash scripts/fuzz.sh start 86400'   # detached; all targets in parallel
#   scripts/lab.sh run 'bash scripts/fuzz.sh summary'
#   FUZZ_TARGETS='cec uevent' before start or summary runs only those targets.
# Corpora, logs and crash artifacts stay under fuzz/ (git-ignored).
set -uo pipefail
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
cd "$(dirname "$0")/.."
TARGETS=(cec evdev_bitmap hid_descriptor lirc_config os_release rc_protocols rule_pack sdl_mapping uevent)
# FUZZ_TARGETS="cec uevent" limits start and summary to those targets.
[ -n "${FUZZ_TARGETS:-}" ] && read -ra TARGETS <<<"$FUZZ_TARGETS"
F=fuzz

seed_files() { # target find-expression...
  local t="$1"; shift
  mkdir -p "$F/corpus/$t"
  find tests/fixtures -type f \( "$@" \) -size +0 -print0 |
    while IFS= read -r -d '' p; do cp "$p" "$F/corpus/$t/seed-$(sha256sum "$p" | cut -c1-16)"; done
}

case "${1:-}" in
  build)
    (cd "$F" && cargo fuzz build -O 2>&1 | tail -n 20) && echo "fuzz build: ok"
    ;;
  seed)
    # Every seed is a committed, redacted fixture or a bundled pack.
    seed_files cec -path '*/commands/cec*'
    seed_files evdev_bitmap -path '*/capabilities/*' \( -name key -o -name abs -o -name ev -o -name rel \)
    seed_files hid_descriptor -name report_descriptor
    seed_files lirc_config -path '*/etc/lirc/*'
    seed_files os_release -name os-release
    seed_files rc_protocols -path '*/rc/*' -name protocols
    seed_files uevent -name uevent
    mkdir -p "$F/corpus/rule_pack"; for p in crates/inputcaps-rules/packs/*.json; do cp "$p" "$F/corpus/rule_pack/seed-$(basename "$p")"; done
    mkdir -p "$F/corpus/sdl_mapping"; for p in crates/inputcaps-backends/data/*.txt; do cp "$p" "$F/corpus/sdl_mapping/seed-$(basename "$p")"; done
    for t in "${TARGETS[@]}"; do echo "$t: $(ls "$F/corpus/$t" 2>/dev/null | wc -l) seeds"; done
    ;;
  start)
    secs="${2:?seconds}"
    mkdir -p "$F/logs"
    date -u +%FT%TZ > "$F/logs/started"
    echo "$secs" > "$F/logs/duration"
    for t in "${TARGETS[@]}"; do
      mkdir -p "$F/corpus/$t" "$F/artifacts/$t"
      # Redirect the whole subshell (not just cargo) so nothing holds the caller's stdout open,
      # and setsid so the run survives the SSH session that started it.
      (cd "$F" && exec setsid nohup cargo fuzz run -O "$t" "corpus/$t" -- \
        -max_total_time="$secs" -timeout=10 -rss_limit_mb=2048 -print_final_stats=1 \
        -artifact_prefix="artifacts/$t/") < /dev/null > "$F/logs/$t.log" 2>&1 &
    done
    echo "started ${#TARGETS[@]} targets for ${secs}s"
    ;;
  summary)
    [ -f "$F/logs/started" ] && echo "started $(cat "$F/logs/started"), duration $(cat "$F/logs/duration")s"
    fail=0
    for t in "${TARGETS[@]}"; do
      log="$F/logs/$t.log"
      running=$(pgrep -f "release/$t " >/dev/null && echo running || echo stopped)
      last=$(grep -E '^#[0-9]+' "$log" 2>/dev/null | tail -n 1 | awk '{print $1, $3, $4, $(NF-3), $(NF-2), $(NF-1), $NF}')
      execs=$(grep -E 'stat::number_of_executed_units' "$log" 2>/dev/null | awk '{print $2}')
      crashes=$(find "$F/artifacts/$t" -type f 2>/dev/null | wc -l)
      [ "$crashes" -gt 0 ] && fail=1
      grep -qE 'ERROR: libFuzzer|panicked at' "$log" 2>/dev/null && fail=1
      echo "$t: $running, crashes=$crashes, ${execs:+execs=$execs, }last: ${last:-none}"
    done
    [ $fail -eq 0 ] && echo "fuzz: CLEAN" || echo "fuzz: FAILURES (see fuzz/artifacts, fuzz/logs)"
    exit $fail
    ;;
  stop)
    pkill -f 'cargo-fuzz fuzz run'; pkill -f "release/($(IFS='|'; echo "${TARGETS[*]}")) " && echo stopped || echo "nothing running"
    ;;
  *)
    sed -n '4,9p' "$0"; exit 2 ;;
esac

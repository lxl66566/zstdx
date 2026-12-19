#!/usr/bin/env bash
# Bench pass driver. The daily set runs the deterministic ratio sweep and the
# tourbillon timing targets (`micro`, `lanes`) through `cargo bench`; the
# release/wide set adds the legacy `zstdx-bench` diagnostic sections that the
# tourbillon targets do not cover. Every section acquires its own exclusive
# machine lock window with a bounded command timeout and writes
# `<out>/<section>.log` and `<out>/<section>.err`; no lock is held across the
# pass and no pair loop lives in this script.
#
# Usage:
#   bench/pass.sh [--out DIR] [--baseline FILE | --capture-baseline FILE]
#                  [section ...]
#
# Daily sections: ratio micro. `all` replaces the list with the daily
# set plus the release/wide sections dec-mt files-dll files-multi enc-mt8
# enc-mt16 lanes ladder-<shape> stream-ladder dec-st-real dec-mt-real ratio-real
# enc-st-real enc-stream-mt8-real. Optional deterministic sections:
# mtcheck parity tierdiff dump dump-stream. `--list` prints the section sets.
# The lanes section is a bounded controls smoke; run specific lane cells with
# `cargo bench -p zstdx-bench --bench lanes -- <filter>` directly.
#
# `ratio` is the deterministic size sweep. `micro` and `lanes` are the native
# tourbillon bench targets: each writes a JSON run document beside its log,
# the harness exit code is reported and does not fail the pass (the micro
# suite's recorded synthetic encode regressions exit 1), and timing A/B
# against a base binary uses `cargo bench ... -- --compare-bin <base-binary>`
# (see docs/src/dev/bench/tourbillon.md). The micro section's optional
# `--baseline FILE` compares the recorded pair ratios through
# `bench/micro_gate.py`, a JSON-only gate; `--capture-baseline FILE` records
# one from three suite runs.
#
# The output directory defaults under bench/scratch/, which is gitignored;
# pass --out to place it elsewhere. A release pass copies the logs that back
# a README figure into bench/data/, which is tracked.
set -euo pipefail
cd "$(dirname "$0")/.."

BIN=${CARGO_TARGET_DIR:-target}/release/zstdx-bench
LOCK=/tmp/myflock.lock
LOCK_WAIT=300

out=bench/scratch/pass-$(date +%Y%m%d-%H%M%S)
micro_baseline=""
micro_capture=""
sections=()
list_sections=0
while [ $# -gt 0 ]; do
    case "$1" in
        --out) out=$2; shift 2 ;;
        --baseline) micro_baseline=$2; shift 2 ;;
        --capture-baseline) micro_capture=$2; shift 2 ;;
        --list) list_sections=1; shift ;;
        -h|--help) grep '^#' "$0" | sed '1d'; exit 0 ;;
        *) sections+=("$1"); shift ;;
    esac
done
DAILY=(ratio micro)
RELEASE=(dec-mt files-dll files-multi enc-mt8 enc-mt16 lanes
    ladder-json ladder-text ladder-skewed ladder-random ladder-zeros
    stream-ladder dec-st-real dec-mt-real ratio-real enc-st-real enc-stream-mt8-real)
OPTIONAL=(mtcheck parity tierdiff dump dump-stream)
if [ "$list_sections" -eq 1 ]; then
    echo "daily: ${DAILY[*]}"
    echo "release: ${RELEASE[*]}"
    echo "optional: ${OPTIONAL[*]}"
    exit 0
fi
if [ ${#sections[@]} -eq 0 ]; then
    sections=("${DAILY[@]}")
elif [ "${sections[0]}" = "all" ]; then
    sections=("${DAILY[@]}" "${RELEASE[@]}")
fi

# Ad-hoc timing wrappers are rejected: timing A/B runs through the tourbillon
# targets and native `--compare-bin`; deterministic gates, corpus generators,
# profilers and plotting stay as the existing named tools.
for f in bench/ab*.py bench/ab*.sh bench/*_ab.py bench/*_ab.sh bench/lock*.sh bench/quick-ab*.sh; do
    [ -e "$f" ] || continue
    echo "pass.sh: ad-hoc timing wrapper not allowed: $f" >&2
    echo "pass.sh: use cargo bench -p zstdx-bench --bench micro|lanes -- --compare-bin <base-binary>" >&2
    exit 1
done

# payloads outside the corpus join when present
DEC_FILES=()
ENC_FILES=()
DLL_ZST3=""
MULTI_FILES=()
for f in bench/big/dll100.zst1 bench/big/dll100.zst3 bench/big/dll100.zst9 bench/big/dll100.zst19; do
    [ -f "$f" ] && DEC_FILES+=(--file "$f")
done
[ -f bench/big/multi.zst3 ] && DEC_FILES+=(--file bench/big/multi.zst3)
[ -f bench/big/dll100.raw ] && ENC_FILES+=(--file bench/big/dll100.raw)
[ -f bench/big/dll100.zst3 ] && DLL_ZST3=bench/big/dll100.zst3
for f in bench/big/multi.zst3 bench/big/multi_small.zst3 bench/big/multi_balanced.zst3 bench/big/multi_twodom.zst3; do
    [ -f "$f" ] && MULTI_FILES+=("$f")
done

has_section() {
    local want=$1 sec
    for sec in "${sections[@]}"; do
        [ "$sec" = "$want" ] && return 0
    done
    return 1
}

mkdir -p "$out"
abs_out=$(cd "$out" && pwd)

# crates/zstdx-fuzz is its own workspace, so no workspace gate reaches it, and
# a rustfmt fold once left a target unparseable for eleven days. Parse and
# type-check every target here, without instrumentation flags: the instrumented
# form stays `cargo fuzz build <target>`, minutes per target under nightly.
echo "== checking the fuzz targets (own workspace) =="
timeout 600 flock -s "$LOCK" cargo check -j 4 --manifest-path crates/zstdx-fuzz/Cargo.toml --bins --target-dir target

needs_bin=0
for sec in "${sections[@]}"; do
    case "$sec" in
        micro|lanes) ;;
        *) needs_bin=1 ;;
    esac
done
if [ "$needs_bin" -eq 1 ]; then
    echo "== building zstdx-bench (release, one build for every section) =="
    timeout 1200 flock -s "$LOCK" cargo build --release -j 4 -p zstdx-bench
fi
if has_section micro; then
    echo "== prebuilding the micro bench target =="
    timeout 1200 flock -s "$LOCK" cargo bench --no-run -j 4 -p zstdx-bench --bench micro
fi
if has_section lanes; then
    echo "== prebuilding the lanes bench target =="
    timeout 1200 flock -s "$LOCK" cargo bench --no-run -j 4 -p zstdx-bench --bench lanes
fi

sec_log=""
sec_err=""
section_note=""

# One locked command window: shared machine lock in exclusive mode with a
# bounded wait, and the command timeout inside the lock so a hung run cannot
# hold the lock. Output lands in the current section's log files.
run_sec() {
    local budget=$1
    shift
    flock -x -w "$LOCK_WAIT" "$LOCK" timeout "$budget" "$@" >>"$sec_log" 2>>"$sec_err"
}

# One section's run; sets section_note for the pass summary. Returns 2 only
# when a section's optional payload is absent, so the caller prints a skip.
run_section() {
    local sec=$1
    sec_log="$out/$sec.log"
    sec_err="$out/$sec.err"
    : > "$sec_log"
    : > "$sec_err"
    section_note=""
    case "$sec" in
        micro)
            local runs=1
            [ -n "$micro_capture" ] && runs=3
            local -a docs=()
            local rc=0 i run_rc
            for i in $(seq 1 "$runs"); do
                docs+=("$abs_out/micro-run$i.json")
                run_rc=0
                run_sec 600 cargo bench -q -j 4 -p zstdx-bench --bench micro -- \
                    --json "$abs_out/micro-run$i.json" || run_rc=$?
                rc=$run_rc
                # 1 is a regressed verdict (recorded, not a pass failure);
                # usage, IO and timeout errors fail the section.
                if [ "$run_rc" -gt 1 ]; then
                    return "$run_rc"
                fi
            done
            python3 bench/micro_gate.py summary "${docs[@]}" >>"$sec_log" 2>>"$sec_err" || return $?
            section_note="harness exit $rc"
            if [ -n "$micro_baseline" ]; then
                python3 bench/micro_gate.py gate --baseline "$micro_baseline" \
                    "${docs[0]}" >>"$sec_log" 2>>"$sec_err" || return $?
                section_note="$section_note, gated against $micro_baseline"
            elif [ -n "$micro_capture" ]; then
                python3 bench/micro_gate.py record --out "$micro_capture" \
                    "${docs[@]}" >>"$sec_log" 2>>"$sec_err" || return $?
                section_note="$section_note, baseline -> $micro_capture"
            fi
            return 0 ;;
        lanes)
            local rc=0
            # Full lanes is 260 heavy cells; bound the pass section to a
            # controls smoke. Target cell A/B runs `cargo bench --bench lanes`
            # directly with an explicit filter and --compare-bin.
            run_sec 180 cargo bench -q -j 4 -p zstdx-bench --bench lanes -- \
                --max-suite-time 90s --json "$abs_out/lanes.json" tag:controls || rc=$?
            if [ "$rc" -gt 1 ]; then
                return "$rc"
            fi
            section_note="harness exit $rc (controls smoke)"
            return 0 ;;
        ratio)       run_sec 900 "$BIN" ratio ;;
        ratio-real)  run_sec 600 "$BIN" ratio --shape jsonreal,textreal ;;
        dec-mt)      run_sec 300 "$BIN" matrix --mode dec-mt ;;
        files-dll)
            [ -n "$DLL_ZST3" ] || return 2
            run_sec 300 "$BIN" files --threads 2,4,8,16 "$DLL_ZST3" ;;
        files-multi)
            [ ${#MULTI_FILES[@]} -ge 1 ] || return 2
            run_sec 600 "$BIN" files --threads 2,4,8,16 "${MULTI_FILES[@]}" ;;
        enc-mt8)     run_sec 600 "$BIN" matrix --mode enc-mt --workers 8 --mt-workers 8 ;;
        enc-mt16)    run_sec 600 "$BIN" matrix --mode enc-mt --workers 16 --mt-workers 16 ;;
        dec-st-real)
            run_sec 900 "$BIN" matrix --mode dec-st --pull 4k,16k,64k,256k,1m \
                --shape jsonreal,textreal "${DEC_FILES[@]}" ;;
        dec-mt-real) run_sec 300 "$BIN" matrix --mode dec-mt --shape jsonreal,textreal ;;
        enc-st-real)
            run_sec 1200 "$BIN" matrix --mode enc-st --shape jsonreal,textreal "${ENC_FILES[@]}" ;;
        enc-stream-mt8-real)
            run_sec 1800 "$BIN" matrix --mode enc-stream --mt-workers 8 \
                --shape json,text,jsonreal,textreal "${ENC_FILES[@]}" ;;
        ladder-*)    run_sec 1800 "$BIN" matrix --mode enc-st --full-ladder --shape "${sec#ladder-}" ;;
        stream-ladder)
            run_sec 2400 "$BIN" matrix --mode enc-stream --full-ladder --no-mt --parallel 1 \
                --shape json,text,jsonreal,textreal "${ENC_FILES[@]}" ;;
        mtcheck)     run_sec 300 "$BIN" mtcheck bench/corpus ;;
        parity)      run_sec 1200 "$BIN" parity ;;
        tierdiff)    run_sec 600 "$BIN" tierdiff ;;
        dump)        run_sec 600 "$BIN" dump "$abs_out/dump" --all-levels ;;
        dump-stream) run_sec 900 "$BIN" dump "$abs_out/dump-stream" --all-levels --stream ;;
        *)           echo "unknown section: $sec" >&2; return 1 ;;
    esac
}

echo "== pass start: ${sections[*]} -> $out =="
names=()
walls=()
notes=()
total=0
for sec in "${sections[@]}"; do
    echo "== $sec"
    t0=${EPOCHREALTIME/.}
    rc=0
    run_section "$sec" || rc=$?
    if [ "$rc" -eq 2 ]; then
        echo "   skipped (payload absent)"
        continue
    fi
    if [ "$rc" -ne 0 ]; then
        echo "   failed (exit $rc; see $out/$sec.err)" >&2
        exit "$rc"
    fi
    t1=${EPOCHREALTIME/.}
    ms=$(((10#$t1 - 10#$t0) / 1000))
    names+=("$sec")
    walls+=("$ms")
    notes+=("$section_note")
    total=$((total + ms))
    echo "   wall ${ms} ms${section_note:+  $section_note}"
done

echo "== summary =="
for i in "${!names[@]}"; do
    printf '%-18s %8d ms  %s  %s\n' "${names[$i]}" "${walls[$i]}" "$out/${names[$i]}.log" "${notes[$i]}"
done
printf '%-18s %8d ms\n' "total" "$total"

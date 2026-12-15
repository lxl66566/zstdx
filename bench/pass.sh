#!/usr/bin/env bash
# Full bench pass driver: build once, then run every section against the
# prebuilt binary with per-section wall times and a summary table. The
# whole pass runs under the shared machine lock, one session, so co-tenant
# runs cannot contaminate cells (see docs/src/dev/bench/methodology.md).
#
# Usage:
#   bench/pass.sh [--out DIR] [--baseline FILE | --capture-baseline FILE]
#                  [section ...]
#
# Sections default to the daily set: dec-st dec-mt files-dll files-multi
# enc-st enc-mt8 enc-mt16 enc-stream small ratio micro. The name "all" replaces
# the list with the daily set plus the full numeric ladder per shape, the
# serial streaming ladder over levels 1 to 22, and the real-corpus side
# sections dec-st-real dec-mt-real ratio-real enc-st-real enc-stream-mt8-real
# that feed the README figures, the release gate. The real-world
# shapes jsonreal/textreal (bench/gen_real.sh) join the recorded five
# through an explicit --shape, so the core-five cells stay comparable
# across passes. Each section's output lands in <out>/<section>.log; a
# summary table with per-section walls prints at the end. dll100 payloads
# join automatically when bench/big carries them; generate with
# bench/gen_big.sh, and the multi-frame payload joins likewise through
# bench/gen_multiframe.sh.
#
# The output directory defaults under bench/scratch/, which is gitignored;
# pass --out to place it elsewhere. A release pass copies the logs that back
# a README figure into bench/data/, which is tracked.
#
# The `micro` section runs the tourbillon suite (crates/zstdx-bench,
# bench micro). It records by default: the pair table, the verdict counts
# and the harness exit code, which is 1 on the recorded synthetic encode
# regressions (see docs/src/dev/bench/tourbillon.md) and does not fail
# the pass. The delta gate is `--baseline FILE`: the section then compares
# every cell's pair ratio against the recorded baseline within that cell's
# measured A/A width and fails the pass on movement. `--capture-baseline
# FILE` records a baseline from three suite runs of the current binary;
# a baseline describes one binary, so re-capture after a landing.

set -euo pipefail
cd "$(dirname "$0")/.."

BIN=${CARGO_TARGET_DIR:-target}/release/zstdx-bench
LOCK=/tmp/myflock.lock

out=bench/scratch/pass-$(date +%Y%m%d-%H%M%S)
micro_baseline=""
micro_capture=""
sections=()
while [ $# -gt 0 ]; do
    case "$1" in
        --out) out=$2; shift 2 ;;
        --baseline) micro_baseline=$2; shift 2 ;;
        --capture-baseline) micro_capture=$2; shift 2 ;;
        -h|--help) grep '^#' "$0" | sed '1d'; exit 0 ;;
        *) sections+=("$1"); shift ;;
    esac
done
DAILY=(dec-st dec-mt files-dll files-multi enc-st enc-mt8 enc-mt16 enc-stream small ratio micro)
REAL=(dec-st-real dec-mt-real ratio-real enc-st-real enc-stream-mt8-real)
if [ ${#sections[@]} -eq 0 ]; then
    sections=("${DAILY[@]}")
elif [ "${sections[0]}" = "all" ]; then
    sections=("${DAILY[@]}" ladder-json ladder-text ladder-skewed ladder-random ladder-zeros stream-ladder "${REAL[@]}")
fi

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

mkdir -p "$out"
# cargo bench runs with crates/zstdx-bench as its cwd, so the micro suite's
# json paths must be absolute; the gate and the summary read them from the
# pass directory, which stays repo-relative.
abs_out=$(cd "$out" && pwd)
# crates/zstdx-fuzz is its own workspace, so no workspace gate reaches it, and
# a rustfmt fold once left a target unparseable for eleven days. Parse and
# type-check every target here, without instrumentation flags: the instrumented
# form stays `cargo fuzz build <target>`, minutes per target under nightly.
echo "== checking the fuzz targets (own workspace) =="
flock -s "$LOCK" cargo check --manifest-path crates/zstdx-fuzz/Cargo.toml --bins --target-dir target

echo "== building (release, one build for every section) =="
CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-8} cargo build --release -p zstdx-bench

# One section's run: dispatches by name, stdout to $1, stderr to $2.
run_section() {
    local sec=$1 stdout=$2 stderr=$3
    case "$sec" in
        dec-st)     "$BIN" matrix --mode dec-st "${DEC_FILES[@]}" ;;
        dec-mt)     "$BIN" matrix --mode dec-mt ;;
        files-dll)
            [ -n "$DLL_ZST3" ] || return 2
            "$BIN" files --threads 2,4,8,16 "$DLL_ZST3" ;;
        files-multi)
            [ ${#MULTI_FILES[@]} -ge 1 ] || return 2
            "$BIN" files --threads 2,4,8,16 "${MULTI_FILES[@]}" ;;
        enc-st)     "$BIN" matrix --mode enc-st "${ENC_FILES[@]}" ;;
        enc-mt8)    "$BIN" matrix --mode enc-mt --workers 8 --mt-workers 8 ;;
        enc-mt16)   "$BIN" matrix --mode enc-mt --workers 16 --mt-workers 16 ;;
        enc-stream) "$BIN" matrix --mode enc-stream --mt-workers 8 "${ENC_FILES[@]}" ;;
        small)      "$BIN" small --shape json,text --level 1,3,9 ;;
        ratio)      "$BIN" ratio ;;
        dec-st-real)
            "$BIN" matrix --mode dec-st --pull 4k,16k,64k,256k,1m --shape jsonreal,textreal "${DEC_FILES[@]}" ;;
        dec-mt-real) "$BIN" matrix --mode dec-mt --shape jsonreal,textreal ;;
        ratio-real) "$BIN" ratio --shape jsonreal,textreal ;;
        enc-st-real)
            "$BIN" matrix --mode enc-st --shape jsonreal,textreal "${ENC_FILES[@]}" ;;
        enc-stream-mt8-real)
            "$BIN" matrix --mode enc-stream --mt-workers 8 --shape json,text,jsonreal,textreal "${ENC_FILES[@]}" ;;
        ladder-*)   "$BIN" matrix --mode enc-st --full-ladder --shape "${sec#ladder-}" ;;
        stream-ladder)
            "$BIN" matrix --mode enc-stream --full-ladder --no-mt --parallel 1 --shape json,text,jsonreal,textreal "${ENC_FILES[@]}" ;;
        micro)
            # Recorded state: the harness exits 1 on the known synthetic
            # encode regressions, which the record mode reports rather than
            # fails on; only the delta gate can redden the pass.
            local runs=1
            [ -n "$micro_capture" ] && runs=3
            local -a docs=()
            local rc=0 i
            for i in $(seq 1 "$runs"); do
                docs+=("$out/micro-run$i.json")
                cargo bench -q -p zstdx-bench --bench micro -- \
                    --json "$abs_out/micro-run$i.json" || rc=$?
            done
            python3 bench/micro_gate.py summary "${docs[@]}"
            section_note="harness exit $rc"
            if [ -n "$micro_baseline" ]; then
                python3 bench/micro_gate.py gate --baseline "$micro_baseline" \
                    "${docs[0]}" || return $?
                section_note="$section_note, gated against $micro_baseline"
            elif [ -n "$micro_capture" ]; then
                python3 bench/micro_gate.py record --out "$micro_capture" \
                    "${docs[@]}" || return $?
                section_note="$section_note, baseline -> $micro_capture"
            fi
            return 0 ;;
        *)          echo "unknown section: $sec" >&2; return 1 ;;
    esac >"$stdout" 2>"$stderr"
}

# one lock hold for the whole pass: a bench session must not interleave
# with another multi-core run
exec 9>"$LOCK"
flock 9
echo "== pass start: ${sections[*]} -> $out =="

names=()
walls=()
notes=()
total=0
for sec in "${sections[@]}"; do
    echo "== $sec"
    t0=${EPOCHREALTIME/.}
    rc=0
    section_note=""
    run_section "$sec" "$out/$sec.log" "$out/$sec.err" || rc=$?
    if [ "$rc" -eq 2 ]; then
        echo "   skipped (payload absent)"
        continue
    fi
    [ "$rc" -ne 0 ] && exit "$rc"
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
    printf '%-14s %8d ms  %s  %s
' "${names[$i]}" "${walls[$i]}" "$out/${names[$i]}.log" "${notes[$i]}"
done
printf '%-14s %8d ms\n' "total" "$total"

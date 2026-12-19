# Tourbillon bench targets

This page records the tourbillon-harness bench targets outside the `cargo run` subcommands: `micro` gates zstdx against libzstd through in-process A/B pairs, and `lanes` times the recurring lane cells as solo zstdx benches for base-vs-candidate comparison. It covers what each suite measures, how to run it, which numbers to trust, and how the gates read movement.

## What it is

`cargo bench -p zstdx-bench --bench micro` runs 51 cross-implementation A/B pairs plus 9 matcher micros on the tourbillon harness (a dev-dependency on the published `tourbillon` crate; a harness version bump changes the bench binary's fingerprint and re-measures every cached arm). Two families live in the binary:

- Solo micros: the `prefill_window` cells of the `prefill` subcommand (random/text/json at levels 1/3/9), registered through `bench_fn` because the matcher driver is stateful across calls. The harness primes one discarded call before probing, so the corpus `LazyLock` load no longer collapses the probe to one iteration.
- A/B pairs (`ab_pair`): one registration per cell carries a zstdx candidate arm and a libzstd baseline arm at the same numeric level, reported as `<id>/zstdx` and `<id>/zstd` (`AbPairSpec::with_arm_names`). The harness interleaves the two arms in-process, alternating order per pair, so frequency drift hits both sides and cancels. The pair ratio is the verdict; a `regressed` pair makes the whole run exit 1.

The cells mirror the subcommands they replace: decode pairs reuse their decoder and exact-size output buffer per arm (the `dec-st` bulk semantics), encode pairs allocate the frame inside each call on both sides (the `enc-st` and `small` semantics), and every pair arm is a read-only body in the by-ref form (`ab_pair` routines take `&I`), so the setup builds the shared input once and nothing is cloned inside the timing loop. Every shared input borrows its payload from the corpus statics, so neither a setup nor a confirmation worker copies a 32 MiB shape. Every pair's setup roundtrip-gates both sides against the raw input once, untimed, before anything is timed.

Every registration carries a byte volume (`Throughput::Bytes`): the raw size for the encode and prefill cells, the decoded size for the decode cells. The harness derives bytes/s from it, so both tables print a throughput column next to the timing.

## The pair grid

| Family | Cells | Semantics |
|---|---|---|
| `dec` | `json`, `text`, `skewed` at `zst1/zst3/zst9/zst19`, `random` and `zeros` at `zst1/zst3/zst9`, `jsonreal` and `textreal` at `zst1/zst3/zst9`: 24 | bulk decode of one corpus frame per arm |
| `enc` | 4 MiB strips: `json` and `text` at `l1/l3/l9/l13`, `text` at `l17`, `jsonreal` and `textreal` at `l1/l3/l9`: 15 | per-call bulk encode of a 4 MiB prefix |
| `small` | `json` and `text` × 4 KiB/64 KiB/1 MiB × `l1/l9`: 12 | per-call bulk encode of a small payload |
| `prefill` | `random`, `text`, `json` × `l1/l3/l9`: 9 solo | `prefill_window` on the 1 MiB corpus tail |

The `jsonreal` and `textreal` shapes are opt-in through `bash bench/gen_real.sh`. Their cells register only when `bench/corpus/<shape>.raw` exists, and the absent shapes are named on stderr in one warning line, so a run's coverage is never implicit: the pair table of a run *is* the coverage of that run, and every cell id is stable across builds because the harness re-pairs benches by id. Renaming a cell id therefore re-pairs it against nothing and re-measures it once; removing a cell makes a `--compare` run report it as removed.

Two growth items are priced and rejected rather than registered, both for the pair loop's 10 s sampling cap: `enc/json/4m/l17` and `l19` (7 and 3 MiB/s, so a 4 MiB pass costs 1.1 s and 2.7 s and one pair per copy cannot even run) and `enc/text/4m/l19` (0.43 s per pass, where the one-pair-per-copy floor samples 6.9 s and the cell cannot settle: the recorded attempt read `inconclusive (cap)` at 12 pairs). The strip ladder therefore stops at the best tier on json and at the opt tier on text.

## How to run

The corpus prerequisite is the same one run of `bash bench/gen_corpus.sh` the other subcommands need.

```sh
cargo bench -p zstdx-bench --bench micro                 # full suite, ~110 s warm
cargo bench -p zstdx-bench --bench micro -- dec          # one family by id substring
cargo bench -p zstdx-bench --bench micro -- --list       # ids only
cargo bench -p zstdx-bench --bench micro -- --log        # recorded runs of this workspace
```

The first run of a new binary measures every arm too, 150 to 180 s. Later runs load the arms as `cached` from the harness's fingerprint-keyed history and re-measure only the pairs, because a pair's drift-canceling ratio must come from the current seconds, never from cached arm numbers. The pairs are the whole wall clock: a warm run costs about 110 s, of which the `dec` family is about 52 s, `enc` about 52 s and `small` about 5 s.

The harness renders to the terminal width and drops columns to fit, falling back to 80 columns when stdout is not a terminal. Set `COLUMNS=200` when the log goes to a file, otherwise the throughput column is dropped.

## Native A/B against a base bench binary

Build-to-build timing A/B uses the harness's replay interleave against a base bench binary instead of an ad-hoc pair loop. The base binary must have run at least once in this workspace on this machine, so its fingerprint names a recorded run:

```sh
cargo bench -p zstdx-bench --bench micro -- \
    --compare-bin <base-bench-binary> --no-ab --json <path>
```

`--compare-bin` pairs each solo bench id with the baseline run and spawns both binaries as workers, alternating order per pair, so machine drift cancels. The candidate binary's fingerprint identifies its own recorded run; the compare exit code is 1 on any `regressed` row, which makes the native flow the gate. `--no-ab` skips the pair loop for the gate form because the micro suite's recorded synthetic encode regressions keep the absolute pair exit code at 1; dropping `--no-ab` produces the pair table and the arm comparisons in one run. The same command shape applies to `lanes`.

Tourbillon 0.4.1's `--compare` and `--compare-bin` paths compare solo bench rows only. An `ab` pair row is always re-measured in the current process and is never paired against a stored run, so build-to-build movement of the pair ratios stays on the JSON delta gate below. The solo arms of every pair report under `<id>/zstdx` and `<id>/zstd`, so the compare rows carry the same cells at arm granularity.

## How to read it

Two tables print per run. The solo table carries the arms (candidate = zstdx, baseline = libzstd) and the prefill micros. The `A/B pairs` table carries the interleaved verdicts and is the primary output:

- Negative `Δ vs baseline` means the zstdx candidate is faster. `improved`/`regressed` sit outside the 1% noise band; `unchanged` inside it.
- Each pair arm is measured at eight code-layout copies (`--layout-copies`, the harness default) and the copies' spread widens the verdict interval through the harness's random-effects model; a settled change verdict is then re-measured once in fresh processes. Disagreement downgrades the pair to `inconclusive (placement)` or `inconclusive (unconfirmed)`, and the `copies` column prints the per-copy spread.
- The copy-sensitive families carry an explicit pair floor of two pairs per layout copy (`COPY_SENSITIVE_FLOOR` in `benches/micro.rs`) instead of the harness default of one. At one pair per copy the first sweep decides alone, and `small/json/4k/l9` and `enc/text/4m/l3` flipped between `inconclusive` and a change across consecutive runs; at the floor they settled at -9.4 and +3.3 percent over repeated runs. The deep strip `enc/text/4m/l17` carries one pair per copy, because two overrun the sampling cap.
- Cross-session absolute values swing with this machine's frequency drift (the same distrust rule as the other benches, see [methodology](methodology.md)). Trust the pair ratio, not arm-to-arm comparisons across runs or sessions.
- The pair stopping rule ends sampling once the CI sits outside the noise band, so a large true gap can report a wide CI on few pairs; the verdict, not the CI width, is the signal.
- Micro-scale solo numbers (the 4 KiB and 64 KiB cells, the prefill micros) are placement-sensitive. A changed fingerprint does not mean a code change moved the measured function; treat solo deltas at these scales as smoke readings and gate instruction-count work through the gungraun ladders.

## Trust rule: a verdict is usable above its measured A/A width

Interleaving cancels drift between the two arms of one pair; it does not make two suite runs of one binary agree, because the placement of both bodies is drawn per process and a whole-suite run carries the machine's frequency phases. The suite was therefore measured A/A: three back-to-back runs of the landed binary in one session with warm caches. An earlier series on the previous binary also ran one draw through a byte-identical copy of the bench executable and read inside the same widths.

| Cell | Run A | Run B | Run C | Spread |
|---|---|---|---|---|
| `enc/text/4m/l9` | 128.44 | 111.05 | 123.45 | 17.39 |
| `enc/textreal/4m/l9` | 106.11 | 90.69 | 91.71 | 15.42 |
| `enc/jsonreal/4m/l9` | 67.23 | 74.56 | 62.87 | 11.69 |
| `small/json/64k/l1` | 34.60 | 25.94 | 32.79 | 8.65 |
| `small/text/4k/l1` | 45.51 | 52.61 | 48.16 | 7.11 |
| `small/text/64k/l1` | 77.53 | 71.79 | 75.60 | 5.74 |
| `small/text/1m/l9` | 16.56 | 10.89 | 11.45 | 5.67 |
| `small/text/4k/l9` | 67.57 | 61.96 | 66.85 | 5.61 |
| `dec/random/zst1` | 3.17 | -2.39 | 0.64 | 5.56 |
| `small/json/4k/l9` | -4.82 | -4.53 | -4.60 | 0.29 |
| `dec/text/zst1` | -6.91 | -6.92 | -7.22 | 0.31 |

Median spread 1.4 points, 20 of 51 cells under 1 point, 41 of 51 under 5 points, widest 17.4 points. The copy-sensitive cells the pair floor was landed for are the stable end of this table: `small/json/4k/l9` reproduces to 0.3 points and `enc/text/4m/l3` to 1.4. The cache state is part of the protocol: a run that re-measures every solo arm on a new fingerprint reads its pairs in a different process state, and one such run moved `dec/json/zst1` by 13 points against the warm runs of the same binary. A fourth warm run, minutes later, moved 9 cells by 1.1 to 28 points with no code change, so this width is a property of the host and the cell, not of a landing.

The rule that follows is per cell: **a cell's verdict is usable only above that cell's measured A/A width.** A reading inside the width says nothing about a landing, because the host cannot hold the difference. The suite's noise band stays at the harness default of 1%, since the cells whose A/A width is a fraction of a point (`small/json/4k/l9` at 0.3, `dec/text/zst3` and `dec/text/zst19` at 0.3, `enc/text/4m/l1` at 0.7) resolve sub-point movement; widening the band to the width of the widest cell would hide exactly those.

The harness's own doctrine bounds what a budget can buy. `inconclusive (placement)` means the duplicated copies disagree by more than the band, and a larger budget cannot help: the spread is a property of the binary's layout. `inconclusive (unconfirmed)` means the fresh-process redraw disagreed, which is a fresh placement draw, not sampling noise. Both were priced on the recorded copy-sensitive cells rather than assumed: an explicit `--confirm-draws 2` turned settled micro cells into `unconfirmed` (it makes the gate stricter, never looser), and a suite-wide pair floor of two per copy took the suite from 25 s to 28 s and settled most cells but never `dec/random` or `small/*/1m/l9`. The floor landed for the two families where the first-sweep shortcut demonstrably flipped verdicts; the rest is reported as reported-not-gateable.

## The delta gate

The suite exits 1 on the current tree in every run, twice in a row, because of the recorded synthetic encode regressions (`enc/*/4m/l1`, `enc/text/4m/l9`, `small/text/64k/l9`, ...). Those are an encoder job, so the run reports them and the absolute verdicts never fail a pass. The gate is movement against a recorded baseline: `bench/micro_gate.py` reads tourbillon run documents (`cargo bench ... -- --json <path>`) and compares per cell. It is a JSON-only gate and never starts, locks or times a bench; pair-ratio movement cannot move to `--compare`/`--compare-bin` because tourbillon 0.4.1 compares solo rows only.

```sh
# capture: at least two, `pass.sh` uses three, runs of one binary
python3 bench/micro_gate.py record --out bench/data/micro-baseline.json \
    run1.json run2.json run3.json
# gate: exit 0 inside every cell's width, 1 on movement, 2 on an unusable baseline
python3 bench/micro_gate.py gate --baseline bench/data/micro-baseline.json run.json
# one verdict-count line per run, for the pass summary
python3 bench/micro_gate.py summary run.json
```

The baseline stores, per cell id, the median ratio of the capture runs and the width those runs spread over. The gate's tolerance is `max(width, 1 point)`: the floor is the harness's own noise band. The baseline also stores the host, the binary fingerprint and the harness version, and the gate refuses to compare across any of them: two distinct binaries have their arm layout drawn at link time, so their ratios are not comparable, and a baseline describes one binary. Re-capture after a landing. A cell set that differs from the baseline (a cell added or dropped) is refused rather than compared, because a run's coverage is part of the comparison.

A capture's width is the max-min of its runs, so it is a lower bound of the true spread, and the measured behaviour says how far: a two-run capture was exceeded by the next run on 14 of 51 cells, a three-run capture by a run taken minutes later on 9, and a two-run capture by a later run on 17. `--capture-baseline` therefore takes three runs. A movement report is a request for a second measurement under the methodology's rule, not a verdict about a landing: either the landing moved the cell, or the session did not reproduce the recorded one, and the daily gate is red exactly when the day's pair ratios do not reproduce the baseline.

## The `pass.sh` section

`bench/pass.sh` runs the daily set `ratio micro`; `all` adds the bounded `lanes` release section (`--max-suite-time 90s tag:controls`, a controls smoke). The `micro` and `lanes` sections call `cargo bench` with an explicit timeout inside their own exclusive machine-lock window and write their JSON run documents beside `<out>/micro.log` and `<out>/lanes.log`. Full lane cell A/B runs `cargo bench -p zstdx-bench --bench lanes -- <filter>` directly. Record mode is the default: the section prints the pair table, the verdict counts and the harness exit code in the summary line, which is not part of the pass's exit status; usage, IO and timeout errors fail the pass.

```sh
bash bench/pass.sh micro --out bench/scratch/micro            # record
bash bench/pass.sh micro --capture-baseline bench/data/micro-baseline.json
bash bench/pass.sh micro --baseline bench/data/micro-baseline.json   # gate
```

`--baseline` is the gating form and fails the pass on a moved cell. `--capture-baseline` runs the suite three times, each run in its own lock window and timeout, and records a fresh baseline; it is an explicit action, never part of a daily pass, because a capture costs three suite runs. No baseline is tracked in the repository: it names one binary fingerprint and one host, so it is captured after a landing and kept beside the pass logs it gated.

The legacy `zstdx-bench` timing subcommands are release/wide diagnostics, not lane iteration tools; `pass.sh` exposes their sections only outside the daily set. Timing A/B between builds runs through `cargo bench ... -- --compare-bin <base-bench-binary>` as above.

## Runtime price

| Item | Wall |
|---|---|---|
| Suite, warm (arms cached) | about 110 s |
| Suite on a new fingerprint (arms re-measured) | 150 to 180 s |
| `dec` family, 24 cells | about 52 s |
| `enc` family, 15 cells | about 52 s |
| `small` family, 12 cells | about 5 s |
| one `dec` cell at `zst3` | about 2.5 s, of which the confirmation redraw (16 worker processes, each re-running the roundtrip gate) is about 1.9 s |
| `enc/text/4m/l13` | about 8 s |
| `enc/text/4m/l17` | about 9 s |
| pair floor of two per copy, suite-wide | +3 s, measured on the pre-growth grid |

## First landing calibration (2026-12-02)

The landing run's pair table, recorded as the gate's starting baseline. Decode: zstdx improves on every shape, -9.6% on json, -5.0% on skewed, -3.2% on text, and random reads `unchanged` within the noise band. Encode 4 MiB strips: json regresses +29% at l1, +5% at l3 and +40% at l9, text splits into +16% at l1 against -12% at l3. Small payloads: l1 regresses across the board (+25% to +50% at 4 KiB/64 KiB/1 MiB), while l9 mixes -32% on json/64k against +184% on text/64k, the suite's worst cell. These are gate readings on the synthetic corpus, so the recorded verdicts of the release pass stay authoritative for figures.

The tourbillon 0.3.1 re-landing reproduced this table within the noise band: decode json -9.5%, skewed -4.2%, text -4.4%, encode json/4m +26%/+4.9%/+31% at l1/l3/l9, text/4m +15% at l1 against -13% at l3, json/64k/l9 -32% and text/64k/l9 +183%. The decode text cell widened into `inconclusive (placement)`, so the recorded figures stand and no calibration refresh is due.

## tourbillon 0.4.1 (2026-12-07)

The upgrade moves three things. Programmatic registrations set their group path through the `group` builder, which replaces the direct field assignment the 0.3.1 release allowed. `AbPairSpec::with_arm_names` exists, so the pair arms report as `<id>/zstdx` and `<id>/zstd` instead of `candidate` and `baseline`, and the suite adopts it. `--no-ab` exists for a solo-only run.

A harness upgrade rebuilds the bench binary, so the fingerprint changes and the stored history no longer describes the same code. The cache is per workspace under `~/.cache/tourbillon/workspaces`, and the stale workspace has to be removed before the first run of the new harness, or every pair reports a delta against numbers the old binary produced.

The first run under 0.4.1 reproduces the recorded table within its spread: decode json -9.5 percent, skewed -4.2, text -4.4, encode json/4m +24.5, +4.8, +34.3 percent at l1, l3 and l9, text/4m +14.3 percent at l1 against -11.9 at l3, json/64k/l9 -29.6 and text/64k/l9 +173.8.

## Suite growth and the A/A width (2026-12-08)

The pair grid grew to the cells the round record needs, in the order the growth item priced them: bulk decode now covers every shipped frame of the five core shapes plus the six real-corpus frames (24 cells, was 4), the encode strips cover the best tier on both strip shapes and the opt tier on text (15 cells, was 5), and the real-corpus encode strips add six. The copy-sensitive families carry the two-pairs-per-copy floor. The suite's wall went from 25 s to about 110 s warm, priced per family in the table above; the three deep strip rows that could not fit the sampling cap are priced and rejected above.

The landing pair table on the current text corpus, whose readings move with the corpus because `gen_corpus.sh` flattens this repository's source tree into `text.raw`. Bulk decode improves on every core frame that settles, from -3.5 to -26.4 percent; `random`, `zeros` and `skewed/zst19` read at parity and stop at `inconclusive (placement)`. The real-corpus frames read -11.6 and -16.3 percent on `textreal` at zst3 and zst9, and parity on all three `jsonreal` frames. Encode regresses +25.9% on `json/4m/l1`, +5.3% at l3, +28.5% at l9, +60.7% on `text/4m/l1`, +123.5% on `text/4m/l9` and +145.8% on `small/text/64k/l9`, and improves -56.5% on `json/4m/l13`, -8.8% on `text/4m/l13`, -16.3% on `text/4m/l17`, -29.8% on `json/64k/l9` and -4.6% on `json/4k/l9`. The real-corpus strips regress +29.8/+13.8/+62.9 percent on jsonreal and +80.4/+6.3/+91.7 on textreal at l1/l3/l9.

## The `lanes` target: lane timing cells

`cargo bench -p zstdx-bench --bench lanes` registers 260 solo zstdx cells for the lane timing work that `micro` does not cover. These cells have no in-process second arm: base-vs-candidate lane A/B uses tourbillon's `--compare` and `--compare-bin` replay interleave on two builds of the same binary, and `--json` writes the run document. In-process `ab_pair` and `ab_pair_state` stay the instrument for zstdx-vs-libzstd cells in `micro`. Lane timing uses `lanes`; ad-hoc shell or Python pair scripts are retired.

Every cell is deterministic, borrows its payload from a static `LazyLock`, and roundtrip-gates its own frame through `FrameDecoder` once in setup before timing. Every registration declares `Throughput::Bytes` over the raw payload. Real-corpus and dll shapes register only when their payload file exists; absent shapes are named on stderr in one warning line, and the plan is otherwise identical across runs.

| Family | Cells | Coverage |
|---|---|---|
| `bulk` | 32 | `bulk/<shape>/l<level>` for `json`, `text`, `jsonreal` and `textreal` at levels 1/3/6/7/8/9/13/17: the full 32 MiB shape through `compress_slice_opts` with checksum off, the `prof enc` bulk cell. |
| `stream` | 216 | `stream/<feed>/<workers>/<pledge>/<shape>/l<level>` with feed `read`, `owned` or `write`, workers `st`, `mt8` or `mt16`, pledge `open` or `pledged`. `read` is `read::Encoder` with 64 KiB pulls and checksum off (the `prof enc-stream-read` shape); `owned` is `read::OwnedEncoder` over `OwnedSource::Static` (that cell's `owned` flag); `write` is `stream::write::Encoder` with 64 KiB chunk copies and crate-default checksum on (the `prof enc-stream` shape). Corpus and real shapes cover `read` open at levels 1/3/6/9/13/17/19 on `st` and `mt8`, `read` pledged at levels 1/3/9/13/17/19 on both, `owned` on `st` at levels 1/3/9 and `owned` on `mt8` at levels 1/3/9/13/17/19. `dll100` and `dll400` cover `read` and `owned` on `mt8` and `mt16` at levels 1/3/9 open and level 9 pledged, plus `write` at level 9 open and pledged on `mt8` and `mt16`. |
| `field` | 12 | `field/<shape>/l<level>/w<workers>` for `dll100` and `dll400`, levels 1/3/9, workers 8/16: the 7-Zip/FFI field cell with `stream::write::Encoder`, 128 KiB writes, `InputShape::with_len` length hint, no pledge and checksum off (the `matrix enc-feed` shape). |

Every cell carries family tags (`bulk`, `stream`, `field`), feed tags (`read`, `owned`, `write`), worker tags (`st`, `mt`, `w8`, `w16`), pledge tags (`open`, `pledged`), its shape tag (`json`, `text`, `jsonreal`, `textreal`, `dll100`, `dll400`, with `real` or `dll`), its level tag (`l1` to `l19`), and the class tags `controls` (levels 1/3), `row` (levels 6 through 9), `best` (level 13), `opt` (levels 17/19) and `deep` (levels 13 and up).

```sh
cargo bench -p zstdx-bench --bench lanes -- --list
cargo bench -p zstdx-bench --bench lanes -- tag:bulk
cargo bench -p zstdx-bench --bench lanes -- tag:stream
cargo bench -p zstdx-bench --bench lanes -- tag:field
cargo bench -p zstdx-bench --bench lanes -- tag:controls
cargo bench -p zstdx-bench --bench lanes -- '^bulk/textreal/l17$'
cargo bench -p zstdx-bench --bench lanes -- '^stream/owned/mt8/pledged/textreal/l9$'
```

Patterns match id substrings, so anchor exact ids: `bulk/json/l1` also matches `l13` and `l17`. `tag:` switches to tags and matches when any one tag matches; combine a tag selection with `--skip` or use an anchored id for a single cell.

### Base-vs-candidate lane A/B

Linked git worktrees share one tourbillon workspace history, because the workspace key resolves through `.git` to the main repository. Record the baseline with the same measurement knobs the candidate will use, then compare:

```sh
# base worktree: record the selected cells under the base binary's fingerprint
cargo bench -p zstdx-bench --bench lanes -- --max-time 12s --json /tmp/lanes-base.json '^bulk/textreal/l13$'
# candidate worktree: replay-interleave against the recorded baseline
cargo bench -p zstdx-bench --bench lanes -- --max-time 12s --compare latest --json /tmp/lanes-cand.json '^bulk/textreal/l13$'
```

Use `--compare <fingerprint-prefix>` instead of `latest` when several runs are recorded; `base.json` and `--log` carry the fingerprints. `--compare-bin /abs/path/to/lanes-binary` names a baseline binary outside the workspace, such as a colleague's build or an archived artifact. That binary must first run once in this workspace so its results exist under its fingerprint; `cargo bench -p zstdx-bench --bench lanes --no-run` prints the built executable path. Pass an absolute path because the bench addresses the path from its own working directory.

When the baseline executable cannot be replayed, the comparison falls back to the loaded cross-session check labeled low confidence; `--no-replay` requests that fallback deliberately. Keep `--max-time`, `--slice`, `--precision`, `--noise-threshold`, `--min-samples` and `--timer` equal on both sides, because a pairing across measurement knobs is annotated `baseline config differs`. A regressed cell exits 1; `--no-fail-on-regressed` keeps a recording run at exit 0. The JSON document keeps both sides' raw paired samples and the verdicts.

### Heavy cells and time caps

Fast cells settle in milliseconds to a few seconds. Depth costs seconds per pass: in the R156 sessions `bulk/textreal/l17` read 4.5 s a pass, `bulk/json/l17` 3.5 s, `bulk/textreal/l13` about 2.5 s, `bulk/text/l6` 1.9 s, and `dll400` level-9 cells about 1.2 to 1.5 s. The default `--max-time` is 10 s and the default sample floor is 16, so a 4.5 s cell exits `imprecise` after its first sampling batch at the default cap. Give a deep cell an explicit cap, and lower the floor for a screen:

```sh
cargo bench -p zstdx-bench --bench lanes -- --max-time 120s '^bulk/textreal/l17$'
cargo bench -p zstdx-bench --bench lanes -- --max-time 90s --min-samples 4 '^bulk/textreal/l17$'
cargo bench -p zstdx-bench --bench lanes -- --max-time 180s --min-samples 4 --compare-bin /abs/path/to/lanes-base '^bulk/textreal/l17$'
```

A `--compare` or `--compare-bin` draw probes both sides and then runs a four-pair batch, about four passes for the probes plus eight sample passes of the cell; the `--max-time` cap counts the sample passes, so a cap below eight passes exits `inconclusive (cap)` on the first batch. With `--min-samples 4` a clear verdict can settle on that first four-pair batch, while the default sixteen-pair floor costs thirty-two sample passes plus the probes. `--max-suite-time` bounds a whole run and lists skipped ids in the run-end summary, `--progress` lines and the JSON `skipped` array:

```sh
cargo bench -p zstdx-bench --bench lanes -- --max-suite-time 120s tag:opt
```

The unfiltered `cargo bench -p zstdx-bench --bench lanes` runs all 260 cells including the `deep` tag and takes hours. Select a family tag or an anchored id instead. Run measurement under the exclusive machine lock with the timeout inside (`flock -x /tmp/myflock.lock timeout ...`), serially, and write the output to a file with `COLUMNS=200` when the throughput column should stay in the log.

## Relationship to the other tools

The tourbillon targets (`micro`, `lanes`) are the timing A/B workflow: pair rows interleave zstdx against libzstd in-process, `--compare-bin` interleaves a candidate binary against a base bench binary, and the exit code reports regressed rows without parsing a table. The legacy subcommands remain release/wide diagnostics and profiler targets: `matrix` sweeps the full level ladder, streaming and MT shapes, `files` and `small` target diagnostics, and `ratio` owns the deterministic compression-rate gate. Ad-hoc shell or Python pair loops and lock wrappers are not part of the workflow; remaining growth points live in todograph, and the priced-and-rejected cells above are the recorded reason they stop where they do.

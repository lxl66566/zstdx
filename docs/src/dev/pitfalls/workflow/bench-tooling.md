# Benchmark tooling
## Timing A/B uses tourbillon, not ad-hoc pair loops

Timing A/B between builds runs through the tourbillon bench targets: `cargo bench -p zstdx-bench --bench micro|lanes -- --compare-bin <base-bench-binary> [--json <path>]`. The base binary must have run once in this workspace; `--compare-bin` alternates the two binaries in replay workers, cancels drift and gates regressed rows by exit code. Add `--no-ab` when the suite's absolute pair exit code is known nonzero and only arm compare rows are wanted. Pair rows (`ab`) are always re-measured and never compared by tourbillon 0.4.1; `bench/micro_gate.py` is the JSON-only pair-ratio baseline gate and never starts, locks or times a bench. Do not add `ab.py`, `ab.sh`, `lockrun.sh`, `locktime.sh`, `ab_batch.sh` or any timed wrapper, inline pair loop or whole-pass lock holder. `bench/pass.sh` rejects ad-hoc timing wrapper names under `bench/` and runs each section in its own `flock -x` window with timeout inside and output in files. Scripts stay limited to deterministic gates, corpus generators, profilers and plotting (`bench/baseline/*`, `bench/gen_*.sh`, `bench/plot_*.py`).

## Instrumentation must be opt-in

The `seq_dump` decoder hook (TLS `Vec::push` per sequence inside `decode_step`) was enabled unconditionally in zstdx-bench's zstdx dependency for `seqstats`. Every measured decode and ratio-sweep roundtrip silently ran with it: json stream fell 1733 to 1224 MiB/s (29% slower, x1.26 to 1.79 against libzstd) while zstd was unchanged, so the harness reported a phantom regression. Interleaved A/B protects against clock drift, not a one-sided build difference. Instrumenting features in the measured crate's hot loop are bench-crate opt-in behind `--features seq_dump`; after landing any instrumentation hook, re-run one timing cell at HEAD as a canary before trusting later numbers.

## Bench harness self-wounds

The MiB/s formula once forgot to multiply by rounds (`raw.len()/elapsed` instead of `raw.len()*n/elapsed`). A filter-argument substring mismatch silently runs an empty process (utime near 0 signals it). The x factor's `%.3f` is unreadable at extremes; read MiB/s. zeros is a free noise-calibration cell. seqstats hardcodes `Level::Fastest`, useless for non-Fastest work; a `--level` flag is the fix.

## A speedup axis takes the inverse of x

The harness prints `x = ours_time / zstd_time`, so below 1 means zstdx ahead. The README decode figure plots libzstd time over zstdx time, and its table was once refilled with printed x values: jsonreal drew ahead at 1.03 to 1.08 while log rows read 2716 against 2894 MiB/s. Fill a speedup table from logs in one script step that inverts at the source (`bench/plot_literals.py` prints both literal blocks of `bench/plot_readme.py` from a pass directory), then read one row back against its throughput columns.

## Cross-pass deltas on few-round cells are noise until re-budgeted

text opt and ultra stream-mt8 cells stop at 4 to 6 rounds under the 500 ms budget, with per-round x bimodal around 0.47-0.55 or 1.1-1.3, so medians swing between passes with no code change. The 2026-11-30 pass read text.ultra.stream-mt8 at 306 MiB/s against the previous 406, and the v0.7.2 binary read 287 the same day; at 3000 ms both binaries read alike. Read round count and x range before calling a cross-pass move; a cell under 6 rounds spanning parity needs `--budget-ms 3000` and a same-day run of the previous release binary in the same section shape.

## Parameter sweeps must print back

A regex replacement dropped one comma so a subpattern never matched, and an "unchanged" run yielded a "changed" conclusion masked by another configuration. A sed margin sweep `s/+A/+B/` silently no-ops when the pattern is absent, so the whole step measures the unchanged file. Verify with grep or Python asserts, as `set_lvl.py` does with its echoes and asserts.

## Pin both sides of a ref-frame A/B

The seqstats "ours" parse always comes from the current build, so two runs whose reference side was rebuilt from the same tree once proved a bit-identical parse against a believed base. Freeze one side as a frame file with `--ref-frame` (plus `--dict` and `--level`) and diff parses against that file while rebuilding only the moving side. After a base build with `git checkout --`, re-verify the patch is applied before measuring; a stale binary silently reverts the experiment. A baseline worktree carries its own untracked `Cargo.lock`, and drift from main's lock silently rebuilds dependency crates on one side: a 2026-11-02 gungraun A/B read a 13% Ir shift on the libzstd reference from zstd 0.13.4 against 0.13.3 before either side under review was measured. Copy main's lock into the baseline worktree and verify dependency versions whenever a worktree joins an Ir comparison.

## Long locked benches run detached

A follow-up command in the same shell bucket blocks until the locked bench finishes; the queued command's client times out, output is lost, and the command still executes (a queued `rm` once deleted a finished matrix run's only output copy). Launch long locked benches detached with `nohup flock ... &`, poll from a separate session, and never queue cleanup into a blocked bucket. `bench/pass.sh` acquires one short `flock -x` window per section with the timeout inside.

## A long shared lock starves the exclusive benches

Linux `flock` grants a new shared request while an exclusive waiter is queued, so a busy shared set starves the exclusive waiter. A lane that held `-s` through a 24-cell `prof enc` loop blocked sibling `-x` matrices for minutes while co-tenant test runs refilled the shared set. Builds and tests take `-s` one command at a time. Every timed or CPU-bound measurement takes `-x`, including `prof enc`, `jobdecomp` and `small`; sweeps split into short windows that re-acquire between batches; prebuild outside the window. When an exclusive wait looks stuck, check its `flock` line has no child and elapsed time grows, list holders via `ls -l /proc/<pid>/fd`, and kill the offending holder by pid (only your own lanes' holders). A timed A/B takes `-x` with `timeout` each; dumps, suites and builds keep `-s`; a long gate checks `ps -eo args | rg 'flock -x'` before taking any `-s`; exploratory sweeps run bounded and batched.

## Tier-only gates hide off-tier rows

`ratio` and `matrix` tier axes walk levels 1, 3, 9, 13, 17 and 19, so numeric-only rows are invisible; row-16 and row-22 knob A/Bs looked byte-identical because the grids never compressed those levels, and `dump` shared the blind spot. `dump --all-levels` now covers 14 rows (six tiers plus lazy 10-12 and deep 16, 18, 20-22) and `--levels` names any subset. `ratio --ladder` appends rows 16, 18 and 20-22 and reports their geo-means separately. A knob change reporting no cell moved under standard gates has not been measured.

## A curated cell grid is not a coverage claim

`matrix --mode enc-mt`'s fixed grid walked json, text and skewed at fastest, fast and balanced (nine cells) plus a fast-row worker sweep, while other encode modes carried 54 cells; R139 ranked bulk-MT wall on nine cells while byte columns came from the 120-cell sweep. `--mt-grid` replaces the fixed grid with every selected shape plus raw `--file` payloads over the `enc-st` level axis, giving all seven corpus shapes, real axes, dll32 and dll100 at every tier. The nine cells stay as the cheap daily shape. Price `--mt-grid` at one worker count: the deep rows make it ten times the default wall.

## Port fidelity against the reference binary

The `-i0` scheduler shape looked tested because zero budget still measures one round, yet `zstd -b1 -i0` against our binary showed 10 ms against 2.2 s, exposing a missed `run_ms > total_ms` clamp in `BMK_resetTimedFnState`. Timing the two CLIs side by side on an edge flag is a cheap probe. Conversely `--patch-from` under `-b` is silently ignored by the reference (zstdcli.c aliases `dictFileName` after bench dispatch); a port ignoring it too is at parity, so verify the quirk against the binary. A unit test over the timed scheduler must assert the per-call contract, not the whole-run one: `timed_fn_reports_fastest_and_completes` asserted `completed()` after one call, but upstream `BMK_benchTimedFn` returns as soon as a floor-clearing round lands and the caller loop re-invokes until the budget; a 67 ms round 1 deflated loop count from 17 to 15 and spent 967 ms of a 1 s budget, passing on quiet Linux and flaking on Windows CI. The test now spends the budget through the caller-shaped re-invocation loop, deterministic because every call banks at least `run_budget / 2`.

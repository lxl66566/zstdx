# Benchmark tooling
## Timing A/B uses tourbillon, not ad-hoc pair loops

Timing A/B between builds runs through the tourbillon bench targets: `cargo bench -p zstdx-bench --bench micro|lanes -- --compare-bin <base-bench-binary> [--json <path>]`. The base binary must have run once in this workspace; `--compare-bin` alternates the two binaries in replay workers, so machine drift cancels and the exit code gates regressed rows. Add `--no-ab` when the suite's absolute pair exit code is known to be nonzero and only the arm compare rows are wanted. Pair rows (`ab`) are always re-measured and are never compared by tourbillon 0.4.1; `bench/micro_gate.py` is the JSON-only pair-ratio baseline gate and never starts, locks or times a bench.

Do not add `ab.py`, `ab.sh`, `lockrun.sh`, `locktime.sh`, `ab_batch.sh` or any other shell/Python timing wrapper, inline pair loop or whole-pass lock holder. `bench/pass.sh` rejects ad-hoc timing wrapper names under `bench/` and runs each section in its own `flock -x` window with the timeout inside and output in files. Scripts stay limited to deterministic gates, corpus generators, profilers and plotting (`bench/baseline/*`, `bench/gen_*.sh`, `bench/plot_*.py`).
## Instrumentation must be opt-in


The `seq_dump` decoder hook, a TLS `Vec::push` per sequence inside `decode_step`, was enabled unconditionally in zstdx-bench's zstdx dependency for the `seqstats` tool. Every measured decode and every ratio-sweep roundtrip gate silently ran with it, and json stream fell from 1733 to 1224 MiB/s, 29% slower and x1.26 to x1.79 against libzstd, while the zstd side was unchanged, so the A/B harness reported a phantom regression.

The interleaved A/B protects against clock drift, but it cannot protect against a one-sided build difference. Instrumenting features in the measured crate's hot loop are bench-crate opt-in features behind `--features seq_dump`, and after landing any instrumentation hook, re-run one timing cell at HEAD as a canary before trusting later numbers.
## Bench harness self-wounds


The MiB/s formula once forgot to multiply by rounds, so `raw.len()/elapsed` was used where `raw.len()*n/elapsed` belonged. A filter-argument substring mismatch silently runs an empty process, with utime near 0 as the signal.

The x factor's `%.3f` format is unreadable at extreme values, so look at the MiB/s column. zeros is a free noise-calibration cell. seqstats hardcodes `Level::Fastest`, which makes it useless for non-Fastest work, and a `--level` flag is the real fix.
## A speedup axis takes the inverse of x

The harness prints `x = ours_time / zstd_time`, so a cell below 1 has zstdx ahead. The README decode figure plots libzstd time over zstdx time, and its table was refilled with the printed `x` values on 2026-11-26. Jsonreal then drew ahead at 1.03 to 1.08 while its log rows read 2716 against 2894 MiB/s, and the README prose repeated the figure.

Fill a speedup table from the logs in one script step that inverts at the source. `bench/plot_literals.py` prints both literal blocks of `bench/plot_readme.py` from a pass directory. Then read one row back against its throughput columns before committing: the side with the larger MiB/s column lands on the zstdx side.
## Cross-pass deltas on few-round cells are noise until re-budgeted


The text opt and ultra stream-mt8 cells stop at 4 to 6 rounds under the stock 500 ms budget, and their per-round x is bimodal at roughly 0.47 to 0.55 or 1.1 to 1.3, so the median swings between passes with no code change. The 2026-11-30 pass read text.ultra.stream-mt8 at 306 MiB/s against the previous 406, and the v0.7.2 binary run the same day read 287. At a 3000 ms budget both binaries read alike.

Read the round count and the x range before calling a cross-pass move. A cell under 6 rounds with a range that spans both sides of parity needs `--budget-ms 3000`, and a same-day run of the previous release's binary in the same section shape settles whether the code moved it.

## Parameter sweeps must print back


A regex replacement dropped one comma so a subpattern never matched, and one "unchanged" run yielded a "changed" conclusion masked by another configuration's data. A sed margin sweep `s/+A/+B/` silently no-ops when the pattern is absent, so an entire sweep step, and any test rerunning the same value, measures the unchanged file.

Verify with grep or Python asserts, as set_lvl.py does with its echoes and asserts. Two bogus identical-output conclusions were drawn before detection.
## Pin both sides of a ref-frame A/B


The seqstats "ours" parse always comes from the current build, so two runs in the 2026-09-18 A/B whose reference side was rebuilt from the same tree once proved a bit-identical parse against what was believed to be the base. Freeze one side as a frame file with `--ref-frame`, plus `--dict` and `--level`, and diff parses against that file while rebuilding only the moving side.

After a base build through `git checkout --`, re-verify that the patch is applied before the next new measurement, since a stale binary silently reverts the experiment.

A baseline worktree carries its own untracked `Cargo.lock`, and drift between it and the main repo's lock silently rebuilds dependency crates on one side only. The 2026-11-02 gungraun A/B read a 13% Ir shift on the libzstd reference side from a zstd 0.13.4 versus 0.13.3 lock drift before either side of the change under review was measured. Copy the main repo's lock into the baseline worktree and re-verify both sides' dependency versions whenever a worktree joins an Ir comparison.
## Long locked benches run detached


A follow-up command in the same shell bucket blocks until the locked bench finishes, and the queued command's client has long timed out, so its output is lost while the command still executes. A queued `rm` once deleted a finished matrix run's only output copy.

Launch long locked benches detached with `nohup flock ... &`, poll from a separate session, and never queue cleanup commands into a bucket that might be blocked. `bench/pass.sh` acquires one short `flock -x` window per section with the command timeout inside, so no pass holds the lock across sections.

## A long shared lock starves the exclusive benches


`flock` can grant a new shared request while an exclusive lock waits, so a busy shared set starves the exclusive waiter. A measured lane that held `-s` through a 24-cell `prof enc` loop blocked two sibling lanes' `-x` matrices for minutes on the same box, and the co-tenants' test runs kept refilling the shared set, so the wait did not end when the loop did.

Builds and tests take `-s` one command at a time. Every timed or CPU-bound measurement takes `-x`, including `prof enc`, `jobdecomp` and `small`, and a sweep splits into short windows that re-acquire between batches instead of one long holder. Prebuild outside the lock window.

When an exclusive wait looks stuck, its `flock` line has no child and elapsed time keeps growing. List the actual holders with `ls -l /proc/<pid>/fd` over every process, then kill the offending holder by pid. Only your own lanes' holders are yours to kill; a co-tenant's test run is not.

Linux's `flock` grants a fresh shared request while an exclusive waiter is queued, so the waiter only wins when the shared set happens to drain. A timed A/B therefore starves behind any long `-s` holder, and R141's lanes lost hours to that shape: a dump, a suite run or a co-tenant's build each refilled the shared set, and the exclusive wait did not end when the blocking command did. Timed cells are what `-x` protects, so they take `-x` with a `timeout` each, dumps and suites and builds keep `-s`, a long gate checks `ps -eo args | rg 'flock -x'` before it takes any `-s`, and an exploratory sweep runs bounded and batched so it never parks a timed session behind it.

## Tier-only gates hide off-tier rows


`ratio` walks levels 1, 3, 9, 13, 17 and 19, and `matrix`'s tier axes walk the same six, so the numeric-only rows are invisible to both. Row-16 and row-22 knob A/Bs initially looked byte-identical because those grids never compressed those levels, and `dump` then shared the blind spot: its ladder was the same six rows, so the opt rows 16 and 18 and the ultra rows 20 to 22 sat outside every byte-identity gate.

`dump --all-levels` now covers 14 rows, the six tiers plus the lazy band 10 to 12 and the deep rows 16, 18 and 20 to 22, and `--levels` names any subset. `ratio --ladder` appends the deep size rows 16, 18 and 20-22 and reports their geo-means apart from the 120-cell tier number, so a size landing on one of them moves a recorded cell. A knob change that reports no cell moved under the standard gates has not been measured.

## A curated cell grid is not a coverage claim

`matrix --mode enc-mt`'s fixed part walked json, text and skewed at fastest, fast and balanced, nine cells in all, plus a fast-row worker sweep on json and text. Every other encode mode's grid carried 54 cells per mode. The R139 target list therefore ranked bulk-MT wall on nine cells while its byte columns came from the 120-cell ratio sweep, and a bulk-MT lever whose only effect sits on random or the opt tiers moved nothing the harness printed.

`--mt-grid` replaces the fixed part with every selected shape plus raw `--file` payloads over the `enc-st` level axis, so the grid carries the seven corpus shapes, the real axes, dll32 and dll100 at every tier. The default nine cells stay as the cheap daily shape and keep their names. Price the flag at one worker count, because the deep rows make the full grid ten times the default's wall.

## Port fidelity against the reference binary


The `-i0` scheduler shape looked tested, because a zero budget still measures one round, yet `zstd -b1 -i0` against our binary showed 10 ms against 2.2 s. That exposed the missed `run_ms > total_ms` clamp in `BMK_resetTimedFnState`. Timing the two CLIs side by side on an edge flag is a cheap probe that no unit shape replaces.

Conversely, `--patch-from` under `-b` is silently ignored by the reference itself, because zstdcli.c aliases `dictFileName = patchFromDictFileName` after the bench dispatch and the `-D` conflict and multi-file checks sit after it too. A port that ignores it too is at parity, so verify the quirk against the binary before fixing it into a rejection or a dictionary bench.

A unit test over the timed scheduler must assert the per-call contract, not the whole-run one. `timed_fn_reports_fastest_and_completes` asserted `completed()` after a single `bench_timed_fn` call, but upstream's `BMK_benchTimedFn` returns as soon as a floor-clearing round lands — it is benchzstd.c's caller loop that re-invokes until `timeSpent_ns >= timeBudget_ns` — and the loop-count estimate divides by round 1's measured time, so one busy-wait's scheduler overshoot deflates it: a 67 ms round 1 buys 15 loops instead of 17 and spends 967 ms of a 1-second budget. The assertion held on quiet Linux runners and flaked on Windows CI. The test spends the budget through the caller-shaped re-invocation loop, which is deterministic because every call banks at least the reporting floor (`run_budget / 2`).

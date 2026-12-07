# Tourbillon micro bench

This page records the tourbillon-harness bench target that gates zstdx against libzstd outside the `cargo run` subcommands. It covers what the suite measures, how to run it, and which numbers to trust.

## What it is

`cargo bench -p zstdx-bench --bench micro` runs a 30-cell cross-implementation suite plus 9 matcher micros on the tourbillon harness (a dev-dependency on the published `tourbillon` crate; a harness version bump changes the bench binary's fingerprint and re-measures the cached arms). Two families live in the binary:

- Solo micros: the `prefill_window` cells of the `prefill` subcommand (random/text/json at levels 1/3/9), registered through `bench_fn` because the matcher driver is stateful across calls. The harness primes one discarded call before probing, so the corpus `LazyLock` load no longer collapses the probe to one iteration.
- A/B pairs (`ab_pair`): one registration per cell carries a zstdx candidate arm and a libzstd baseline arm at the same numeric level. The harness interleaves the two arms in-process, alternating order per pair, so frequency drift hits both sides and cancels. The pair ratio is the verdict; a `regressed` pair makes the whole run exit 1, so the suite can gate a commit.

The cells mirror the subcommands they replace: decode pairs reuse their decoder and exact-size output buffer per arm (the `dec-st` bulk semantics), encode pairs allocate the frame inside each call on both sides (the `enc-st` and `small` semantics), and every pair arm is a read-only body in the by-ref form (`ab_pair` routines take `&I`), so the setup builds the shared input once and nothing is cloned inside the timing loop. Every pair's setup roundtrip-gates both sides against the raw input once, untimed, before anything is timed.

Every registration carries a byte volume (`Throughput::Bytes`): the raw size for the encode and prefill cells, the decoded size for the decode cells. The harness derives bytes/s from it, so both tables print a throughput column next to the timing.

## How to run

The corpus prerequisite is the same one run of `bash bench/gen_corpus.sh` the other subcommands need.

```sh
cargo bench -p zstdx-bench --bench micro           # full suite
cargo bench -p zstdx-bench --bench micro -- dec     # one family by substring
cargo bench -p zstdx-bench --bench micro -- --list  # ids only
cargo bench -p zstdx-bench --bench micro -- --log   # recorded runs of this workspace
```

The first run measures everything, about fifteen seconds on the bench machine. Later runs load every arm bench as `cached` from the harness's fingerprint-keyed history and re-measure only the pairs, because a pair's drift-canceling ratio must come from the current seconds, never from cached arm numbers. The pairs now dominate the wall clock, so a suite run costs the same fifteen seconds either way. Plan edits are safe across builds: benches pair by id, so inserting or removing cells between builds re-pairs instead of mispairing.

The harness renders to the terminal width and drops columns to fit, falling back to 80 columns when stdout is not a terminal. Set `COLUMNS=200` when the log goes to a file, otherwise the throughput column is dropped.

## How to read it

Two tables print per run. The solo table carries the arms (candidate = zstdx, baseline = libzstd) and the prefill micros. The `A/B pairs` table carries the interleaved verdicts and is the primary output:

- Negative `Δ vs baseline` means the zstdx candidate is faster. `improved`/`regressed` sit outside the 1% noise band; `unchanged` inside it.
- Each pair arm is measured at four code-layout copies and the copies must agree before a pair reports a change; a settled verdict is then re-measured once in fresh processes. Disagreement downgrades the pair to `inconclusive (placement)` or `inconclusive (unconfirmed)`, and the `copies` column prints the per-copy spread. Both readings say the difference is code-layout luck at the current budget, not that the two sides are equal. `--layout-copies` and `--confirm-draws` widen the budget.
- Cross-session absolute values swing with this machine's frequency drift (the same distrust rule as the other benches, see [methodology](methodology.md)). Trust the pair ratio, not arm-to-arm comparisons across runs or sessions.
- The pair stopping rule ends sampling once the CI sits outside the noise band, so a large true gap can report a wide CI on few pairs; the verdict, not the CI width, is the signal.
- Micro-scale solo numbers (the 4 KiB and 64 KiB cells, the prefill micros) are placement-sensitive. A changed fingerprint does not mean a code change moved the measured function; treat solo deltas at these scales as smoke readings and gate instruction-count work through the gungraun ladders.

## First landing calibration (2026-12-02)

The landing run's pair table, recorded as the gate's starting baseline. Decode: zstdx improves on every shape, -9.6% on json, -5.0% on skewed, -3.2% on text, and random reads `unchanged` within the noise band. Encode 4 MiB strips: json regresses +29% at l1, +5% at l3 and +40% at l9, text splits into +16% at l1 against -12% at l3. Small payloads: l1 regresses across the board (+25% to +50% at 4 KiB/64 KiB/1 MiB), while l9 mixes -32% on json/64k against +184% on text/64k, the suite's worst cell. These are gate readings on the synthetic corpus, so the recorded verdicts of the release pass stay authoritative for figures.

The tourbillon 0.3.1 re-landing reproduced this table within the noise band: decode json -9.5%, skewed -4.2%, text -4.4%, encode json/4m +26%/+4.9%/+31% at l1/l3/l9, text/4m +15% at l1 against -13% at l3, json/64k/l9 -32% and text/64k/l9 +183%. The decode text cell widened into `inconclusive (placement)`, so the recorded figures stand and no calibration refresh is due.

## tourbillon 0.4.1 (2026-12-07)

The upgrade moves three things. Programmatic registrations set their group path through the `group` builder, which replaces the direct field assignment the 0.3.1 release allowed. `AbPairSpec::with_arm_names` exists, so the pair arms report as `<id>/zstdx` and `<id>/zstd` instead of `candidate` and `baseline`, and the suite adopts it. `--no-ab` exists for a solo-only run.

A harness upgrade rebuilds the bench binary, so the fingerprint changes and the stored history no longer describes the same code. The cache is per workspace under `~/.cache/tourbillon/workspaces`, and the stale workspace has to be removed before the first run of the new harness, or every pair reports a delta against numbers the old binary produced.

The first run under 0.4.1 reproduces the recorded table within its spread: decode json -9.5 percent, skewed -4.2, text -4.4, encode json/4m +24.5, +4.8, +34.3 percent at l1, l3 and l9, text/4m +14.3 percent at l1 against -11.9 at l3, json/64k/l9 -29.6 and text/64k/l9 +173.8. The suite's exit code still reads 1 on these synthetic regressions, which is the recorded state of the gate rather than a break.

## Relationship to the other tools

The subcommands remain the wide instruments: `matrix` sweeps the full level ladder, streaming and MT shapes, and `ratio` owns the compression-rate gate. The tourbillon suite is the fast daily A/B whose verdicts and caching make it cheap to run after every encoder change, and its exit code can fail a job without parsing any table. Follow-ups live in todograph: widening the pair grid to more shapes and the full ladder, and adopting the upstream arm-name and `--no-ab` ergonomics once tourbillon ships them.

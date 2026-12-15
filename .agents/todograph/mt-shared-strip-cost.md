---
id: mt-shared-strip-cost
description: "Shared strip build on the balanced row's MT jobs: the pre-wait split landed, the build's serialization is the residue"
status: open
priority: 1
type: task
tags: [perf, encode, mt, ldm, lever]
created_at: 2026-11-29T18:17:50.314395105Z
updated_at: 2026-12-13T10:46:45.007846734Z
---
Commit 1f524b03 arms the reach-band shared strip build on the balanced row's plain-lattice MT jobs, where the storage substitution arms on wide-head row-9 frames with more than two jobs. It moved jsonreal.balanced.bulk-mt from +5.00% to +10.91% and textreal.balanced.bulk-mt from -0.27% to +0.18%, and it costs 22 percent on text.balanced.mt8: 1260 MiB/s at 869ecf05 against 978 at 1f524b03, then flat at 976 to 980 through every later commit. The commit's gate accepted a wall cost on jsonreal and textreal alone.

## Mechanism: the build's serialization, not the adoption

R132 decomposed the cell (32 MiB in eight 4 MiB jobs on eight workers, `jobdecomp` with the new `row adopt` spans) and re-measured the same-binary latch. The armed wall reads 34.2 ms against 30.3 disarmed and splits as the 20.4 ms calling-thread union build (60 percent) plus, per adopter, a 3.83 ms table clone (10 MiB: the 8 MiB packed entry table plus the 2 MiB cycling heads), a 3.75 ms LDM strip ingest, a 0.17 ms gate replay and a 3.17 ms grid replay, then the job's own 3.2 ms parse. The per-job fixed cost reads 10.52 ms armed against 10.68 disarmed, so the adoption replaces a stock job's own fill volume one for one and the loss is the build's serialization plus the chain that waits behind it. Json and textreal split the same way at 22.8 and 24.5 ms of build and 16.4 and 19.5 ms of adopters and pay only 2 and 6 percent, because their 33.5 and 133 ms per-job parses swallow the chain.

The form buys nothing at all on the text cell: the armed and disarmed frames are byte-identical, 87,251 B, where jsonreal reads 2,852,302 against 3,012,779 and textreal 10,434,290 against 10,480,753.

## Landed 2026-12-07: the adopters' pre-wait split

`JobSpf::Shared` carries a `SharedRowStripGate` (the publishing monitor plus the pool's poison, with the wait as its own method) instead of the snapshot, and `prefill_row_strip_shared` runs the state resets, the LDM strip ingest, the uniform scan and the gate replay while the calling thread builds; `adopt_row_strip_shared` keeps the clone and the grid replay and runs after the wait. Byte-neutral by construction and by measurement. The build stretches under the concurrent ingest (20.4 to 22.7 ms on text, 22.8 to 28.7 on jsonreal, 24.5 to 27.0 on textreal) while the adopters' post-build chain loses 3.9, 5.0 and 5.6 ms. Cells: text.balanced.mt8 958 to 1024 MiB/s in the locked six-round position-balanced enc-mt A/B and 978 to 1030 on the `--file` ceiling (+5.0 percent), jsonreal.balanced bulk-mt8 453.5 to 462 (+1.9) and textreal.balanced 167 to 168 (flat).

## Residue and the priced forms

- The build's serialization stays: no byte-identical adoption form removes it, because the clone and the replay are the population the ratio depends on (the single-snapshot form inverted textreal).
- The parallel union build closes: rows are shared across position chunks, so chunk tables start every row head at 0 and overwrite each other's slots; merging needs each row's insert count per chunk, and a 2^21-row merge per chunk pair costs more than the 20.4 ms fill. The R125 1.0 to 4.8 ms probe read a racy, unfinished table.
- The gate closes: the text cell's frame is byte-identical armed and disarmed, so the arming predicate cannot key on the head verdict (text 69 distinct head bytes, jsonreal 63, textreal 77, all inside the admitting band), and the property that separates the classes, 8-byte repetition at previous-occurrence distances in (4, 16] MiB, reads 0.0 percent of stride-3 positions on text, 2.4 on jsonreal and 9.2 on textreal but needs the whole window indexed: the read half alone is 2.85 ms per 28 MiB pass, which is the build's own pass. A stride-64 sample reads 0.35 ms and resolves a repetition pair one time in 64, so it reports zero for every class at the sample counts these frames afford.
- The 16 MiB per-job strip stays priced at +37 percent wall on the one-wave w8 wall.

Arm predicate `shared_row_strip_arms` in `crates/zstdx/src/encoding/mt.rs`, waiter `SharedRowStripGate::wait`, pre-wait half `prefill_row_strip_shared`, build and table half `fill_row_strip_shared_build` and `adopt_row_strip_shared` (`RowSharedStrip`) in `crates/zstdx/src/encoding/match_generator/mod.rs`, consumed in `crates/zstdx/src/encoding/frame_compressor.rs`. Records: `docs/src/dev/perf/mt-stream.md` (the decomposition and the landing), `docs/src/dev/negative/mt-stream.md` (the gate and the parallel build), the 2026-11-30 release pass in `docs/src/dev/bench/matrix.md`.

## Pass reading 2026-12-07

The measurement pass reads text.balanced.mt8 at 1078 MiB/s, x1.09 against the 2026-11-30 pass's 980 at 1.23, and mt16 1055 at 1.12 against 992 at 1.24, over the head cut's 2.53 percent larger frame (89,452 B against 87,247). The cell is +10 percent pass to pass and stays 9 percent behind libzstd-mt8 at the 8-worker shape, so the residue listed above is what remains: the build's serialization, which no byte-identical adoption form removes.

## Parallel build probe, 2026-12-07

A lane-leased parallel build was probed and is not landed. The calling thread takes `try_lease_lanes()` before any job posts and `fill_row_strip_shared_build` spreads the fill over `shared_build_lanes()`; text.balanced.mt8 reads 30.7 to 20.3 ms and jsonreal.balanced 64.1 to 55.1 ms in the probe, with the single-threaded ladder and the bulk-mt4 grid byte-identical to the serial build. The w8 bulk dump then dies in `malloc(): invalid size (unsorted)`, which is the closure this item already carries: the union build's fill is not partitionable across workers because rows are shared across position chunks. Reopen needs a fill whose per-chunk row writes are disjoint, or a seed-then-merge form cheaper than the recorded 2^21-row merge. The probe is kept as `r132-stripbuild` commit `7b10fb26` and is not merged.

## Row-lane partition probe, 2026-12-08 (R133)

The map's row-bucket candidate — every lane walks the whole build span and inserts only the rows it owns, one lane per block of 64 rows so a lane owns whole cache lines of head bytes — is byte-identical at any lane count (a probe pin over four fixtures, lanes 2 through 64) and does not divide the wall. The fill over the 28 MiB text union reads 16.3 ms at one lane, 36.0 at two, 18.4 at four, 18.7 at eight and 15.8 at sixteen (medians of eight interleaved in-process rounds, state reset per fill). The premise fails: the serial fill's 9.78M random row inserts are an aggregate property of the shared 8 MiB table, not a per-core cost. The same stores under K concurrent writers read 17.1 ms at one thread, 25.3 at two, 46.2 at four and 68.5 at eight in the segmented probe, while each lane re-reads the whole span at 4.1 to 4.6 ms of shared bandwidth against 2.4 single-threaded. A serial survivors-only two-pass fill (count, then write only each row's last `1 << ROW_LOG` inserts) reads 23.5 ms against 17.5 for the same reason in reverse: the second walk costs more than the 7.7M skipped stores.

The cell follows the fill. The drift-controlled same-binary flip (a throwaway `ZSTDX_SHARED_BUILD_LANE_LOG` latch, six position-rotating rounds) reads text.balanced.mt8 1116 to 1105 MiB/s (-1.0 percent, per-round -0.4, 0.0, -1.5, -1.6, +0.2, -4.0) and text.balanced.mt4 1060 to 1126 (+6.2) with the unarmed text.fast.mt8 control at -0.5; locked two-binary A/Bs read the same mt8 cell at +3.9, -1.8 and +0.5 with that pair's control drifting -3.6, -1.6 and -2.4. Not landed: the probe stays a throwaway, and the lane-scaling table and the blocked-store mechanism are in `docs/src/dev/negative/mt-stream.md` with the pointer in `docs/src/dev/perf/mt-stream.md`. The reopen condition narrows to the R132 position-segment probe's per-row prefix count (cell 30.7 to 20.3 ms) once its w8 `malloc(): invalid size` corruption is explained, or to a fill whose store count is smaller than the insert count without a second whole-span walk.

## The build's discarded phases, 2026-12-10 (R136)

The build ran the gate replay and the seed scan over the whole 28 MiB union span, and both write state only a searching job reads: the snapshot (`RowSharedStrip`) carries the packed row table and the cycling row heads, while every adopter runs its own stock-span LDM ingest, gate replay (`prefill_row_strip_shared`) and seed scan (`adopt_row_strip_shared`). `fill_window_grid` now takes a `StripFill` scope (`Job` / `DeferredLdm` / `Snapshot`) instead of the LDM-only switch, and the shared build takes `Snapshot`, which fills the tables alone. Byte-neutral by construction and pinned by `row_strip_build_fills_the_snapshot_tables_only`. On text at w8 bulk-mt the `row build` span reads 23.8 to 22.7 ms (medians of four interleaved `jobdecomp` rounds) and the wall 47.7 to 46.2; the locked six-round interleaved enc-mt A/B reads text.balanced.mt8 x1.085 to x1.052 median. Textreal's build reads 26.5 to 24.6 ms. Suites green at 612 debug, 607 release, 331 no-default-features and 612 paranoid, every ladder byte-identical, the ratio sweep unchanged at +4.03.

The residue is unchanged in kind: the fill itself (2.4 to 2.8 ms of hash walk plus 13.7 ms of row inserts) is fixed by the row geometry, and the remaining non-fill terms are the snapshot's 8 MiB clone and the pooled state's per-job geometry thrash (nine 12 MiB plus nine 8 MiB mappings per 32 MiB encode), both recorded in `docs/src/dev/perf/mt-stream.md`. The same record prices and refuses the adoption destination's backing reuse (`HeadTables::clone_from`, neutral-to-negative, reverted) and establishes that the stream cores never arm this build, so the `text.balanced.stream-mt8` gap belongs to item 42's stream-side port.

## The row fill's lookahead prefetch, 2026-12-13 (R141)

The build's fill and the adopters' replay share the row grid fill, whose random row-line stores are the insert-bound term. `row_fill_grid` now hashes a 64-position block, prefetches each position's line (one line, derived from the head byte) and inserts the block in order, byte-identically. `jobdecomp` on text w8 bulk-mt: `row build` 24.0 to 32.6 ms to 19.9 to 21.3, summed `row adopt: replay` 46.4 to 56.7 to 30.5 to 37.7 over seven adopters. The locked six-round position-balanced enc-mt A/B reads text.balanced.mt8 x1.069 to x1.043, mt4 1.022 to 1.018 and mt16 1.048 to 1.046 (mt4/mt16 inside the spread). Bulk 98-frame and stream 392-frame all-levels dumps diff empty.

## Refused forms, 2026-12-13 (R141)

The row-block partition with the merge spread over the participants is refused: the slices' private 8 MiB tables multiply the fill's working set by the participant count (8 slices = 64 MiB against a 32 MiB L3), so an 8-way slice fill reads 7.7 to 12.0 ms per 3.5 MiB slice and the wall lands at 55.3 to 58.4 ms against the serial 54 to 57; two participants converge back from above at 51.8 to 53.6. The survivors-only tail fill reads 33 to 37 ms against 22 to 29, because its two extra whole-span walks and random scratch lookups cost more than the 7.7M skipped stores. Both records and the numbers are in docs/src/dev/negative/mt-stream.md.

## Next slice

The build is still the cell's largest term, and its cost is the fill's own 9.78M random row stores; the remaining candidates are a cheaper row-fill store path (the aggregate-property bound of R133 stands) and the downstream per-adopter clone and LDM ingest, which the pre-wait split already overlaps. The stream cores still never arm this build (item 42).

## Gate re-measure 2026-12-13 (R141): the prefetch reads flat

Two six-round position-balanced `matrix --mode enc-mt --shape text --level balanced --mt-workers 8 --parallel 1` sessions on a quiet box read `text.balanced.mt8` flat between the R140 base build and HEAD. At a 2000 ms budget with 40 rounds per invocation: base x1.065 at 627.5 MiB/s against head x1.0645 at 629. At the stock 500 ms budget: base x1.0675 at 627.5 against head x1.061 at 629. The paired per-round throughput median is -0.35 percent, and the per-round x ranges overlap on every round.

The landing's `jobdecomp` spans do not reproduce either. Under `--features job_trace` at `--level balanced --workers 8 --modes bulk-mt --iters 2`, the base build's `row build` reads 20.75 and 23.33 ms against head's 20.19 to 25.88, and the adopters' summed `row adopt: replay` 35.15 and 51.22 against 34.22 and 46.77, so the recorded 24.0 to 32.6 ms base span is not reproducible here and every pair overlaps.

The frames are byte-identical, so the form stays landed; what it does not carry is a measured wall gain. The cell also wanders between sessions without code changes (R136's gate read the same cell x1.085 to x1.052 on the snapshot-only landing), so a re-price wants a placement-controlled form (one binary with an env latch) instead of a cross-binary A/B.

---
id: mt-light-row-epoch-lattice
description: "R152 refused the light rows' finish tail split depth; the epoch lattice and its tail are priced and closed"
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream, lever]
created_at: 2026-12-13T09:25:00.541042188Z
updated_at: 2026-12-16T18:05:00.000000000Z
done_at: 2026-12-16T18:05:00.000000000Z
---
Item: the light rows' open field cell (enc-feed dll400 at l1/l3, w8/w16) after the R141 finish-tail split.

State: lever, measured decomposition, one cut landed. The R141 tail split (`TAIL_SPLIT` = 4 with a two-strip guard in `build_bounds`' Growing arm) cut l1 w8 by 14.8 percent and l3 w8 by 4.6 for +0.03 to 0.12 percent frame bytes. The record is in `docs/src/dev/perf/mt-stream.md` `## The light rows' job grid and the finish tail (R141)` and `docs/src/dev/negative/mt-stream.md` `### The light rows' finish tail at the field shape (R141)`.

## Expected gain

At l1 w16 the sixteen jobs of each epoch post as one wave and the pool runs at 40 to 55 percent occupancy; at l1 w8 it runs at 70 to 88. The tail split removed the last wave's straggler. The epochs above the tail are still whole: l1 cuts 8 jobs at 1, 2, 4, 8 and 16 MiB at w8 and 16 jobs at 1, 2, 4, 8 and 15.9 at w16, against zstdmt's 200 jobs of 2 MiB at the same payload and worker counts, so each epoch's straggler still sets its wave.

## Blocker

A finer epoch lattice is a job-grid change: every boundary moves, so every open frame's bytes move, and the fixed cost per job (1.2 percent of job time at l1, 7.3 at l3, of which the gate replay and the seed scan are the measurable halves) rises with the job count. The unmeasured half is whether the per-job time falls with the slice as it did at the tail (the tail split read 0.5 to 1 percent under the summed job time). Price it on an idle box with a same-binary env latch over the epoch width (2x and 4x the job count per epoch), the frame sizes from `ratio --no-ref` and the dump byte counts, and an interleaved position-balanced six-round A/B at l1/l3 w8 and w16, before any landing. The 32 MiB corpus cells would need the same strip-scale guard the tail uses, or they pay the fixed cost for nothing.

## Evidence

- `docs/src/dev/perf/mt-stream.md` `## The light rows' job grid and the finish tail (R141)`
- `docs/src/dev/negative/mt-stream.md` `### The light rows' finish tail at the field shape (R141)`

## Notes

The four job-grid signals are closed on record: the restart lattice, the CDC chunk grid, the transport superblock splitters and the shared strip build's row-lane partition. Posting an incomplete Growing epoch is refused with the stream-end re-slice. The caller terms are lane H's record: the write loop, the live-tail copies, the retirement wait and the finish span are all priced.
## Priced: the epoch width (lane L, R141)

The wider-epoch family is refused with the priced table. A same-binary latch multiplied the Growing grid's jobs per epoch 2x and 4x, with `growing_job_cap` dividing the accumulate buffer by the wider width, and the landed tail rule unchanged. Six position-balanced interleaved rounds a side, twice in separate sessions, all at the FFI caller shape on `bench/big/dll400.raw`: l1 w8 at 2x -3.1 and -3.2 percent, l1 w16 at 2x +7.2 and +6.2, l3 w8 at 2x +6.7 and +8.1, l3 w16 at 2x +6.0 and +4.4; the 4x arm flat at both w8 cells and at l3 w16 and +9.6 and +10.0 at l1 w16. The occupancy premise is falsified: the summed job time stays flat and the l1 w16 occupancy falls 42.2 to 39.4 and 37.8 percent, because a wider epoch stages a wider span before its first post and lengthens the tail (40 to 44 and 52 percent of the payload at l1 w16). Frame bytes move +0.12 to +0.27 percent at l1, +1.06 and -0.26 at l3, and 12 of the 32 MiB open-stream dump frames move by -0.04 to +0.39 percent.

The only faster cell is l1 w8 at 2x, and its lattice is the one whose tail lands finer than the landed rule allows (44 jobs of 3.6 MiB against the stock 32 of 4.8). The record is in `docs/src/dev/perf/mt-stream.md` `### The epoch width at the field shape (R141)` and `docs/src/dev/negative/mt-stream.md` `### The light rows' epoch width at the field shape (R141)`.

## Next slice

The epoch width joins the closed job-grid signals. The reopen condition is a schedule that backfills the pool without staging a wider epoch, since the whole-epoch post is a byte contract with the stream-end re-slice. The light rows' remaining lattice lever, the tail split depth, was priced and refused in R152 (below); the item closes with both reopen conditions recorded.

## Priced: the tail split depth (lane 16, R152)

Refused with no code landed. A same-binary `ZSTDX_TAIL_SPLIT` latch swept literal depths 8 and 16 and adaptive finer-slice families (`max:<depth>:<cover>`) on the FFI field cell on `bench/big/dll400.raw` at l1/l3 w8/w16, with a one-process ABBA driver at 12 symmetric samples per arm and cell. Field frame bytes stay inside the recorded class, the largest delta at `max:16:1` l1 w8, +0.220 percent against stock; `max:8:2` moves +0.012 at l1 w8 and -0.101 at l3 w16, and the l3 cells are denser by up to 0.154 percent. The 32 MiB corpus keeps the stock grid: `dump --stream --levels fastest,fast --workers 4,8,16` diffs empty and the 120-cell `ratio --no-ref` sweep is cell-identical to the base binary.

The wall deltas sit inside the same-geometry noise floor: at l1 w8 the three eight-way arms read -1.87, +2.22 and +3.62 percent while the stock-geometry `max:4:1` reads +4.19; at l3 w8 the two no-split arms read -6.74 and -0.60; at l3 w16 the three four-way arms read -1.46, +1.20 and +4.23. The trace shows the tail job count doubling or quadrupling (l1 w8 32 to 64 and 128, l1 w16 64 to 128, l3 w8 32 to 64, l3 w16 16 to 32 and 64) while the tail span stays flat within its noise, and the tail occupancy is already 73 to 88 percent at stock. Reopen on a lower-noise measurement that can resolve a sub-2 percent cut, or on a per-job fixed-cost cut (reset, gate replay, seed scan, strip fill) that lets the finer slices amortize; a future depth guard must gate on the finer slice rather than `depth * cover`, which makes the literal depths erase the landed splits.

Patch `r152-tail-sweep.patch` with binaries `zstdx-bench-latch`, `zstdx-bench-latch-trace` and `tailsweep-latch` and the sweep logs stay in `/root/programs/fork/zstdx-targets/r152-tail/`. Full record: `docs/src/dev/negative/mt-stream.md` `### The light rows' tail split depth at the field shape (R152)` and `docs/src/dev/perf/mt-stream.md` `## The finish tail's split depth at the field shape (R152)`.
---
id: mt-light-row-epoch-lattice
description: "The light rows' open field cell: the epoch lattice above the finish tail is still one wave per epoch at 16-19 MiB jobs"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, lever]
created_at: 2026-12-13T09:25:00.541042188Z
updated_at: 2026-12-13T11:25:32.604852468Z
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

The epoch width joins the closed job-grid signals. The reopen condition is a schedule that backfills the pool without staging a wider epoch, since the whole-epoch post is a byte contract with the stream-end re-slice. The light rows' remaining lattice lever is the tail split depth: `TAIL_SPLIT` = 4 with its 2-strip cover leaves the l1 and l3 w8 tail slices at 4.8 and 5 MiB, and a deeper split there moves no epoch boundary.
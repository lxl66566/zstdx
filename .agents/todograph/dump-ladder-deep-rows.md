---
id: dump-ladder-deep-rows
description: The dump ladder is levels 1/3/9/13/17/19, so the opt rows 16 and 18 and the ultra rows 20-22 sit outside every dump gate; price a ladder or a level filter
status: done
priority: 2
type: task
tags: [perf, encode, gate]
created_at: 2026-12-10T13:40:23.417272949Z
updated_at: 2026-12-11T08:03:33.809817188Z
done_at: 2026-12-11T08:03:33.809817188Z
---
## Current state

The R135 audit ran the combined-tree dumps and found the ladder covers levels 1, 3, 9, 13, 17 and 19 (`crates/zstdx-bench/src/corpus.rs`'s `LADDER`). Every deep-opt landing of the round is therefore gated by `emitframe` and `ratio` at rows 16 and 18 and by neither at rows 20-22, and the row the opt strip-fill landing changed (16) never appears in `dump --all-levels`, `--workers 4` or `--stream --all-levels`. The single-landing lanes measured those rows with `emitframe` by hand.

## Next slice

Price the dump gate with 16, 18 and 20-22 added to `LADDER` (cells and wall), or add a `--level` filter to `dump` so a deep-row gate can name its rows without lengthening every dump run.

## Reopen condition

A landing that changes a level outside the ladder, or a dump run whose cost budget allows the longer ladder.

## Resolution

`corpus::DUMP_ROWS` is the gated row set: the six tiers plus the deep rows 16, 18, 20, 21 and 22, 11 rows in all. `dump --all-levels` covers it, `--levels` names any subset as numbers or tier names (the same `LevelSel` vocabulary the matrix axes use), and `corpus::tests::dump_rows_cover_the_ladder_and_the_deep_rows` pins the list, so a row cannot leave the gate without failing `cargo test --workspace`. The tag is the numeric level from `.l1` to `.l22`, which is the tier pairing's own number for the six tier rows, so the old six-row dumps keep their names.

The crate's own suites already sweep the full numeric ladder (`tests::poison` and `encode_edges::pooled_ladder_sweep`), so the blind spot was the bench dump alone. `ratio` and the matrix tier axes stay on the six tier rows by design; an off-tier size claim still gates on `--full-ladder` or `emitframe`.

Cost at `--parallel 6` on the shared box, measured against the pre-edit binary: 42 shared rows in 179 s and 35 deep rows in 67 s, so `dump --all-levels` is 77 frames in about 4 min; the stream grid is 168 + 140 frames, 308 in all, in 216 s + 190 s. A deep-row gate is 35 bulk frames in 67 s or 140 stream frames in 190 s.

Evidence: bulk `--all-levels` before the edit and `--levels 1,3,9,13,17,19` after both `diff -r` empty over 42 frames, the stream grids likewise empty over 168; `--levels 16,18,20,21,22` emitted 35 bulk frames and 140 stream frames with rc 0, every one roundtrip and libzstd CLI gated in-tool.

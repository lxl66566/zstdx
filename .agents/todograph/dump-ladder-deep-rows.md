---
id: dump-ladder-deep-rows
description: The dump ladder is levels 1/3/9/13/17/19, so the opt rows 16 and 18 and the ultra rows 20-22 sit outside every dump gate; price a ladder or a level filter
status: open
priority: 2
type: task
tags: [perf, encode, gate]
created_at: 2026-12-10T13:40:23.417272949Z
updated_at: 2026-12-10T13:40:23.417272949Z
---
## Current state

The R135 audit ran the combined-tree dumps and found the ladder covers levels 1, 3, 9, 13, 17 and 19 (`crates/zstdx-bench/src/corpus.rs`'s `LADDER`). Every deep-opt landing of the round is therefore gated by `emitframe` and `ratio` at rows 16 and 18 and by neither at rows 20-22, and the row the opt strip-fill landing changed (16) never appears in `dump --all-levels`, `--workers 4` or `--stream --all-levels`. The single-landing lanes measured those rows with `emitframe` by hand.

## Next slice

Price the dump gate with 16, 18 and 20-22 added to `LADDER` (cells and wall), or add a `--level` filter to `dump` so a deep-row gate can name its rows without lengthening every dump run.

## Reopen condition

A landing that changes a level outside the ladder, or a dump run whose cost budget allows the longer ladder.

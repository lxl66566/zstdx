---
id: r135-deep-row-tail-slice-key
description: The open deep rows' tail slice at the epoch job size pays 14-30% on text and loses 18-25% on json; needs a content key cheaper than the publisher verdict
status: open
priority: 2
type: task
deps: [r135-deep-stream-mt-decomposition]
tags: [perf, encode, mt, stream]
created_at: 2026-12-10T11:20:11.776899472Z
updated_at: 2026-12-10T11:20:43.232640262Z
---
## Current state

The deep rows' open streaming cells (`text.best`, `text.opt` and `text.ultra` at 32 MiB) are crossing-bound, so the unpledged grid's worker-filling finish-tail slice costs them 14 to 30 percent of the wall: `text.ultra.stream-mt8` w8 reads 48 MiB/s against the 57 the same binary's pledged core reads on the bulk grid, and slicing the tail at the epoch job size instead reads `text.ultra` w8 +21 percent at 32 B denser, w16 +30 percent at -4,546 B, `text.opt` w8 +14 percent and `text.best` w16 +16 percent. The same change loses 18 to 25 percent on json (`json.best` w8 355 to 261 MiB/s) and is flat on `dll100`, so the trade is content-dependent. The deterministic verdicts available before the grid is built do not separate the cells: `json.best` and `text.best` both read `ldm` 0.00 ms with zero strip fills, `json.ultra` and `text.ultra` both read seven strip fills with `ldm` 0.00. The discriminator is the crossing's share of the job, 78 percent on text.ultra at w8 against 29 on json.ultra. The full table and the refusal are landed in `docs/src/dev/negative/mt-stream.md` `### The open deep rows' tail slice at the epoch job size`.

## Next slice

A tail policy for `build_bounds`'s growing slice keyed on a statistic cheaper than the publisher's own verdict, or one that adapts the slice to the job's fill-to-parse ratio after the first wave, priced against the moved w8/w16 open MT cells (`dump --stream --workers 4` cannot see the change: every w4 cell already slices at the epoch job size).

## Reopen condition

A content key that separates the crossing-dominated cells from the parse-dominated ones before the first post, and a size bar that prices the moved w8/w16 cells. A key that reads the publisher's own verdict is measured insufficient: the far-class arming is identical on the gaining and the losing shapes.

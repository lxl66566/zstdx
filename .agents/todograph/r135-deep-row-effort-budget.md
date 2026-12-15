---
id: r135-deep-row-effort-budget
description: Deep ladder rows on narrow-alphabet shapes cost seconds per 32 MiB for sparser output; price a frame-level cheap-row-first escalation against a ratio bar
status: open
priority: 1
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-10T08:57:10.351090876Z
updated_at: 2026-12-10T08:57:10.351090876Z
---
## Current state

The 2026-12-09 pass's full numeric ladder records the two largest absolute wall deficits of the pass on rows 16 and 18: `skewed.l16` reads 3 against 4 MiB/s at x1.50 (4,000 ms per 32 MiB) and `skewed.l18` 2 against 2 at x1.09 (1,440 ms), `docs/src/dev/bench/matrix.md` `## Full numeric ladder`. Those cells are integer-throughput n=3 readings, so the matrix gap is a class-C estimate. A solo `prof enc` run on this worktree measures the same two cells directly: level 16 runs 7.404 s and level 18 14.953 s per 32 MiB at 16,810,627 and 16,814,565 B, against level 9 at 0.019 s and 16,782,193 B. The deep rows are therefore both slower and sparser than row 9 on the skewed shape.

The only structural mechanism the record leaves is a frame-level effort budget: run the cheap row first, derive the escalation decision from that row's own emission (sequence count, mean match length, literal share), and run the deep row only when the cheap row's coverage says the deep row can gain at least the bar. The R79 per-block budget closed the inside-row form: its oracle headroom is real, json 3.3-4.0% at l7/l10 and 8.8-9.9% at l11, dll32 3.5-4.8% at the twin and 14.5% at l11, dll100 1.5-1.8% at l7, 3.4-5.6% at the twin and 9.8-10.8% at l11, while every live search statistic correlates at 0.01-0.41 with the profitable budget and a six-feature model reads out-of-sample R2 of 0.001-0.146, `docs/src/dev/negative/matchers.md` `### Per-block adaptive attempts budgets`. This candidate does not predict the deep winner; it measures the cheap row and escalates on its emission, which is the recorded reopening condition's missing content screen.

## Next slice

Run the six-shape size table at rows 9, 13 and 16 (skewed, json, text, dll100, random, zeros; single-threaded) plus `seqstats` on the row-9 frame of each shape. Fit a cheap statistic against the deep-row size delta and require a 0.5 percent bar. Then build the escalation on the shapes that arm and run a locked position-balanced A/B on `skewed.l16` and `skewed.l18` against the deep-only cell and against row 9.

## Reopen condition

Any shape where the cheap row's parse leaves more than 1 percent of the bytes reachable by the deep row and the deep frame is at least 0.5 percent denser reopens the deep row. If the census finds no statistic that separates the shapes, the candidate collapses to a static alphabet-and-zeros class verdict. If the cheap pass costs more than 2 percent of the deep cell on the shapes that escalate, abandon.

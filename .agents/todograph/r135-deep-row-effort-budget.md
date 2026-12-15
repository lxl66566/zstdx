---
id: r135-deep-row-effort-budget
description: Deep ladder rows on narrow-alphabet shapes cost seconds per 32 MiB for sparser output; price a frame-level cheap-row-first escalation against a ratio bar
status: done
priority: 1
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-10T08:57:10.351090876Z
updated_at: 2026-12-10T12:06:29.864849839Z
done_at: 2026-12-10T12:06:29.864849839Z
---
## Current state

Closed by the R135 narrow-alphabet deep-row verdict. `DeepEffort` (`crates/zstdx/src/encoding/match_generator/params.rs`) resolves per state from the same 8 KiB `sampled_distinct` head sample the row-band and domain verdicts read, and a head below `DEEP_NARROW_SYMS` = 24 runs the balanced tier's chain row (`deep_narrow_row` returns row 9's `LevelParams`, H21/C20, depth 8, lazy2, the gated DUBT head, a 4 MiB walk domain) at the deep level's own window for levels 16-22. The landing record, the per-row census it rests on and the rejected forms are in `docs/src/dev/perf/matchers.md` `## Deep ladder rows 14-22 (R135)` and `docs/src/dev/negative/matchers.md` `### Deep-row retunes`, `### The monotone effort grid` and `### The frame-level two-row escalation`.

The census (single thread, 32 MiB, `prof enc`, exclusive lock) put every deep row on `skewed` behind row 9 on both axes: level 16 16,810,627 B in 7.315 s, level 17 16,812,178 in 8.253, level 18 16,814,561 in 14.366 and level 22 16,814,347 in 19.976 against row 9's 16,782,193 B in 0.016 s, and 23,169 B sparser than libzstd's own 16,805,362 B at level 16. The landing reads back at 16,782,193 B in 0.016 to 0.019 s on every one of those rows, and rows 9, 11 and 13-15 plus every other measured shape stay byte-identical.

The bar sweep at the verdict's span: skewed 16, json 39, jsonreal 63, text 69, textreal 77, dll100 145, random 255, zeros 1 sampled distinct. 24 fires on exactly the skewed class and keeps json, the nearest shape the deep rows win on (level 16 is 1.4 percent denser than row 9, level 17 3.7 percent). Zeros fires and is byte-invariant: its frames are raw blocks the matcher never parses.

The frame-level cheap-row-first form this item named is falsified as a mechanism, not for its price: the escalation decision ("the deep frame is at least 0.5 percent denser") can only be read by running the deep row, so the form has no observable to escalate on and collapses to the static content verdict that landed. The same item's cheap-pass emission statistics do not substitute, R79 having measured every live search statistic at 0.01-0.41 correlation with the profitable budget.

Two divergence classes are filed separately: `r135-deep-row-mt-strip-head` (a multithreaded job samples its own strip head) and `r135-deep-row-head-span` (the screen reads the first 8 KiB only).

## Next slice

None. The deep rows' remaining work is a strategy question rather than a ladder one: on a narrow head the opt family's per-position visit is pure tax, so the rung could instead be redefined to carry the btree's own lazy parse at full depth.

## Reopen condition

A deep row that is left unarmed by the screen yet dominates its cheaper neighbor on both axes reopens the row. The 2026-12-09 census's own consequence is that the ladder's rungs 16-22 on wide alphabets (json 1.4 to 3.7 percent denser at level 17, text 10.2, textreal 8.6, dll100 11.0 at level 16) are the rows' remaining value, and no wall lever is filed for them.

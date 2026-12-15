---
id: r146-row-tag-stripe-trade
description: "R146: the row's tag stripe is byte-identical and wall-only, 1.9 percent slower on textreal.l9 and 6.5 on jsonreal.l9, 1.9 faster on textreal.l6; operator trade"
status: done
priority: 2
type: decision
tags: [encode, matchers, row-rows, decision, ratio]
created_at: 2026-12-14T14:57:06.008188749Z
updated_at: 2026-12-14T19:08:02.1091092Z
done_at: 2026-12-14T19:08:02.1091092Z
---
## Current state

The R146 row-layout lane built and priced the layout the level-9 per-search census implies: the tag byte moved out of the packed 4-byte entry into a row-contiguous stripe, so `row_match_mask` is libzstd's 16-byte tag-byte compare (one chunk at row log 4, against the packed form's four). The packed entry keeps its 24-bit biased position and zero sentinel, so the form is byte-identical by construction and the trade is wall-only. Record: `docs/src/dev/perf/matchers.md` `### The row's tag stripe, priced as a wall trade (R146, rowlayout)`; patch `zstdx-targets/r146-rl/r146-rowtagstripe.patch` beside `zstdx-bench-stripe` and `zstdx-bench-base`.

Byte gates: bulk and bulk-mt4 and stream dumps at levels 9 and 6 diff-empty against the base binary (14 + 14 + 56 frames), and the full 120-cell `ratio` sweep returns identical frame bytes on both arms with the same geo-mean (+4.04 percent, corpus fold `5707501d12bb9ec7`), so the ratio cost is exactly zero in every cell.

Wall multiple (stripe over packed, position-alternating, three rounds a side; >1 slower): textreal.l9 bulk 1.019, textreal.l9 stream 1.006, text.l9 bulk 0.995, text.l9 stream 1.010, jsonreal.l9 bulk 1.065, dll100.l9 bulk 1.033, dll100.l9 bulk-mt8 1.030, textreal.l6 bulk 0.981, textreal.l6 stream 0.991, text.l6 bulk 0.998, text.l6 stream 0.997, json.l6 bulk 0.998, json.l6 stream 0.997. Frame sizes identical on every cell (textreal.l9 10,388,175 B, text.l9 642,448, jsonreal.l9 2,829,985, dll100.l9 19,570,844 / 19,750,021 mt8, textreal.l6 11,001,814, json.l6 5,033,697).

The mask term is 23.4 Ir/search = 3.4 percent of the level-9 parse body and the stripe removes three of its four chunks, but the second line demand (8 MiB entry table plus its 2 MiB stripe) costs more than the mask on the level-9 cells: jsonreal.l9 +6.5 percent, dll100.l9 +3.3, textreal.l9 +1.9. Only textreal.l6 (a smaller table and a shorter covered fill) reads faster, at 1.9 percent bulk and 0.9 stream. R124's instruction ledger on the same object reads +2.66 percent on jsonreal.l9 and +0.13 on textreal.l9, so the wall agrees with it in direction and adds the second-line cost.

## Next slice

The operator decides whether the level-9 row's tag stripe is worth carrying as any form. It is not recommended: it wins no level-9 cell, and its only wall win is textreal.l6. Any landing round needs the whole row band's walls plus the full-ladder dumps, because the stripe's second line is level- and table-size-keyed.

## Reopen condition

A search that reads the second line more cheaply than the mask arithmetic it deletes (the level-6 record's own condition), or an operator bar on a per-level form that keeps the level-6 prose win without the level-9 loss.
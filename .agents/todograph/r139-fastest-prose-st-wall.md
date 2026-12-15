---
id: r139-fastest-prose-st-wall
description: "R139: the Fastest row reads x1.53 bulk-st and x1.41 stream-st on prose at 0.9 percent smaller"
status: open
priority: 2
type: task
tags: [perf, encode, st, wall]
created_at: 2026-12-11T16:44:04.652761878Z
updated_at: 2026-12-11T18:09:30.56455377Z
---
State: target. The prose bodies carry the round's slowest single-threaded cells:

- textreal.fastest.bulk-st x1.525 [1.52..1.53], second window 1.538, byte delta -0.93 percent
- textreal.fastest.stream-st x1.414, byte delta -0.90 percent
- text.fastest.bulk-st x1.448 [1.44..1.45], second window 1.446, byte delta -2.30 percent
- text.fastest.stream-st x1.367, byte delta -2.21 percent
- jsonreal.fastest.bulk-st x1.233 and dll32.fastest.bulk-st x0.623, so the record and DLL classes stay inside the gate spread

The parameter is the l1 Fast single-probe row at its W20 1 MiB window: single-threaded, no job grid, the row walks one 5-byte-hash probe per position. The R137 gate filed this class as the far screen cost key and these cells pay no MT schedule.

Evidence: docs/src/dev/bench/r139-targets.md.

R139 lane O profiled the cell on both 32 MiB prose payloads ([cycle profile](../docs/src/dev/perf/matchers.md#the-fastest-rows-cell-scale-cycle-profile-r139)). Shares per encode: match finder 74.7 percent of text's instructions and 73.8 of its cycles, sequence writer 20.0 and 13.1, literal encoder 4.2 and 3.8, no block split; textreal reads 71.1, 16.8, 7.3 and 0 with the far screen at 2.5. random runs no scan (1.84 Ir/byte: raw copy, far screen, gate) and zeros one uniform scan (0.38 Ir/byte), so the wall is the parse shape only.

Priced: R133's ledger holds at 1,592.2M Ir on textreal, spine 842M against libzstd 471M at 2.60-2.75 times its per-position price on 0.65 times its probe count, covered fill 172.9M against no counterpart, extends and emit tail already ahead. Both terms produce bytes. The fill's speed levers (lane widening, DenseFlat, stride-2 peel-then-pairs, AVX-512, dual anchor) and the spine's carriers are recorded falsifications, and the sequence writer and literal encoder sit at 0.73-0.77 of libzstd's per-sequence volume.

Verdict: refused, no landing; nothing reaches 3 percent at neutral or denser bytes. Reopening needs an event-side spine shape that cuts Ir per probed position with the register allocation held, or a covered fill that beats the store floor at identical insert order.

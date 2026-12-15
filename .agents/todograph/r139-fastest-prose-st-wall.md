---
id: r139-fastest-prose-st-wall
description: "R139: the Fastest row reads x1.53 bulk-st and x1.41 stream-st on prose at 0.9 percent smaller"
status: open
priority: 2
type: task
tags: [perf, encode, st, wall]
created_at: 2026-12-11T16:44:04.652761878Z
updated_at: 2026-12-14T08:06:08.682912227Z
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

## R141 re-derivation

The per-site census of the same two cells is on the perf page ([the Fastest row's prose spine per site](../../docs/src/dev/perf/matchers.md#the-fastest-rows-prose-spine-per-site-r141)) and the refusal that prices it is in the negative record ([the prose spine per site](../../docs/src/dev/negative/matchers.md#the-prose-spine-per-site-r141)). Pins: textreal 1,605.9M Ir at 5,187,110 pairs and 10,374,220 positions (spine 93.7 Ir/position, fill 18.8), text 1,337.6M at 3,818,820 pairs and 7,637,640 positions (spine 104.2, fill 29.6), the fold's decision region at 10.5 and 12.5 percent of the cell's cycles and stack traffic at 18.6 and 18.2 percent of the scan body. The cell's own exchange rate is 0.4 percent of wall per percent of instructions, so the round's 2 percent bar needs 80M Ir, or 7.7 Ir out of each probed position's 93.7.

Both reopen conditions stay open with numbers on them now: a spine shape that removes 7.7 Ir per probed position at the current register allocation, or a fill at 3 Ir per covered insert under the 15.4 and 12.1 measured. The two structural candidates are priced out. Work proportional to the emitted sequence count has only the miss ramp as its mechanism, and the next rung reads +12.5 percent wall for -5.37 points of level-1 ratio against a 0.93-point budget. Skipping positions a previous extension covers is what the repcode prefilter's first compare and `rep1_chain` already do, and the continuation exists on 2.9 percent of textreal's and 4.1 percent of text's emissions.
## R146 census and one priced refusal

Current state: target unchanged. Base d1e7bd4d reads textreal.fastest 294 MiB/s at x1.541, text.fastest 337 at x1.478, jsonreal.fastest 914 at x1.231, json.fastest 678 at x1.215, random.fastest 2317 at x0.900 and skewed.fastest 2779 at x0.445 (`matrix --mode enc-st --parallel 1 --budget-ms 200 --level 1`). `AbReport::print`'s x is zstdx time over libzstd time, so x above 1 is a deficit.

The row's scan now has the three quantities the record lacked ([perf](../docs/src/dev/perf/matchers.md#the-level-1-scans-null-probe-census-r146), the `scan_census` events `HashDist0`/`HashDist1`/`MissPairs`/`StepSum`):

- The admitted candidate sits 26,451 B behind the cursor on textreal and 32,350 B on jsonreal (43,072 and 93,369 at the second position), so the fold's `read8(win, cand)` is the scan's demand-miss stream and the extend re-reads the same line.
- 76.5 percent of textreal's probed positions and 52.5 percent of jsonreal's emit nothing; 53.3 and 42.5 percent of pair iterations are null, and a null pair advances 3.81 positions (mean step 1.9) because a dense parse resets `miss_count`. The miss ramp stays the only dial on that volume and remains a -5.37-point ratio trade.
- Literal collection and sequence emission are two passes: 23.4M Ir (1.5 percent of textreal's cell) stages literals and `SeqWord`s, and `encode_sequences` re-reads both at 199.6M Ir (12.4 percent).

Next slice: the priced form, the fold hoisted above the repcode prefilter, reads a loss (json -3.2 percent, textreal -1.7, text -0.7, jsonreal -0.5 over six position-balanced rounds a side) and is refused with its patch and binary at `zstdx-targets/r146-f/r146-fastest-fold-hoist.patch` and `zstdx-bench-hoist`. Reopen the spine with a form that shortens the candidate load's own latency, or with one that removes the second position's probe from a pair whose first position emits.
R146: census of the probe distance, null positions and the two-pass emit is on the perf page; the fold hoist is refused with numbers. Target unchanged at x1.541 textreal.
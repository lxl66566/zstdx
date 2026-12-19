---
id: r139-fastest-prose-st-wall
description: "R139: the Fastest row reads x1.53 bulk-st and x1.41 stream-st on prose at 0.9 percent smaller"
status: open
priority: 2
type: task
tags: [perf, encode, st, wall]
created_at: 2026-12-11T16:44:04.652761878Z
updated_at: 2026-12-16T07:54:56.849181194Z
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
R146: census of the probe distance, null positions and the two-pass emit is on the perf page; the fold hoist is refused with numbers. Target unchanged at x1.541 textreal.## R146 emit-fusion record

Recorded 2026-12-14. The R146 census left the row's two-pass emit as the largest named non-scan term, and this pass closed it: the emission cannot move into the scan (the emitter's tANS states and emitted bits are functions of tables that the block's code histogram selects, so no transition exists before the block's last sequence), the code fusion the census named is already this tree's shape (`pack_seq` runs in the emit path at 2.7 to 3.2 percent of the cells), and the staging the fusion can delete is 1.8 percent of every cell, 0.7 percent of wall at the cell's 0.4 exchange rate. `encode_sequences` reads 12.43 percent of textreal's, 14.82 of text's, 14.28 of json's and 13.70 of jsonreal's instructions, which is 82.0 instructions per sequence on all four payloads.

Refused with numbers: the emission fusion (a format-order constraint), the raw-triple staging (the measured loss direction of the add-bit-packing refusal), the literal streaming (needs a span-consuming literal encoder; the copy it deletes is 23.4M Ir, 1.5 percent), and the post-pass's epilogue-log hoist (drops the symbol's stack-operand instructions 81 to 76 at +0.76 percent instructions, patch `zstdx-targets/r146-s/r146-seqpass-loghoist.patch` beside `zstdx-bench-hoistlog`, base binary `zstdx-bench-base` at 03b99572).

The row's target is unchanged and the emit is closed as a lever: reopening needs a block format whose entropy tables are known before the parse, or a literal encoder that consumes window spans directly. Records: docs/src/dev/perf/matchers.md `### The level-1 emit's two-pass staging (R146)` and docs/src/dev/negative/matchers.md `### The level-1 emit's two-pass fusion (R146)`.
## R146 candidate-read memory class

Recorded 2026-12-14. The census above called the fold's `read8(win, cand)` the scan's demand-miss stream; this pass measured its memory class, because the distance only arms a structural form if the read is a fill. It is an L2 hit at both positions on both payloads, so the site's memory story is closed and no form is built.

Numbers ([perf](../docs/src/dev/perf/matchers.md#the-level-1-folds-candidate-read-is-an-l2-hit-r146)): cachegrind with this box's hierarchy (D1 32 KiB 8-way, last level at 1 MiB for the L2 and at 32 MiB for the L3) over `prof enc 1 1` reads the two candidate-load lines at 3,625,016 and 3,294,327 L1 misses on textreal and 777,043 and 650,670 on jsonreal, of which only 2.5 to 4.5 percent leave a 1 MiB last level and none leave a 32 MiB one; the hardware `ls_dmnd_fills_from_sys` group reads 97.0 and 93.8 percent of all demand fills from the local L2, 2.2 and 3.9 percent from L3 and 0.85 and 1.4 percent from DRAM. The candidate L1-miss stream is 1.33 and 0.98 per pair against 0.456 and 0.535 admitted probes, because `resolve` admits most head entries and the byte compare then rejects them. The head table, the scan's other random stream, is an L2 stream too at 7.73M L1 misses and 364 last-level misses on textreal.

The extension behind the candidate pays nothing: `back_extend_len`'s word pair at the candidate reads 0 and 13 L1 misses over 2.42M and 0.84M reads and no last-level miss, and `extend_match`'s first word pair is the fold's own line. Consuming the candidate word, i.e. seeding the extend with the fold's xor, has an instruction ceiling of about 1 percent of the cell and is not built.

Refused with numbers, and this prices the reopen arm the fold-hoist entry left open: a resident near-field slice or a head-slot candidate has only L2 latency to remove, which R146's fold-hoist loss already reads as covered by the out-of-order window. Target unchanged at x1.541 textreal and x1.478 text. The row's DRAM read misses sit in the extend loop's repcode arm, 147,561 of 539,130 on textreal and 368,560 of 530,115 on jsonreal under the 32 MiB model, filed as `r146-fastest-repcode-extend-fill`.

## R151 state (2026-12-15)

R151 landed four byte-identical Fastest-row changes. The level-1 extend's first 16 bytes now decode with one SSE2 compare (`ea11bf0b`): `textreal.l1` 304.3 to 319.5 MiB/s (+4.99 percent, six pairs, minimum +3.26) and `text.l1` 354.8 to 368.7 (+3.90), with `jsonreal.l1` +1.02. The pair scan folds its second position's length into the steady loop (`dcbe236a`): +4.5 percent `textreal.l1` and +2.8 on `text`. The covered fill unrolls its two stores per trip (`eb721c60`): +2.67 percent `textreal.l1` and +2.14 on `text`, cutting branch misses 9.3 percent. Lane R151-B moved the dfast resolve into the entry domain at level 3 (+2.1 to +3.6 percent), and R151-N/S tightened the level-3 bounds (+2 to +3.7 percent).

The remaining Fastest-row target is still the spine. R151 closed the single-branch admission merge (`43073404`, branch misses -5.5 percent but cycles +5.9 percent), the two-entry fold split (`28749ec3`, instructions +1.94 percent in the scan and wall -0.6 to -1.5 percent), the scalar covered-fill rewrite (`c62a358a`, `text` +2.27 and `jsonreal` +2.94 percent slower), and the eight-lane AVX-512 batch hash (`2a8c42b6`, cycles +5.3 to +6.3 percent from the six-register frame). The reopen is unchanged in shape: a spine that removes at least 7.7 instructions per probed position with the current register allocation, or a covered fill at 3 instructions per insert without widening the frame.

## R152 lane 11 attribution and refusal (2026-12-16)

A fresh cell-scale split at base `5138c3c2` pins the row after R151: `textreal.fastest` 1,461.8M Ir (spine 811.2M, 55.5 percent; covered fill 197.0M, 13.5 percent; `encode_sequences` 233.7M, 16.0 percent; 6.47M mispredicts, 4.44M in the spine and 1.62M in the fill) and `text.fastest` 1,222.3M (spine 659.0M, 53.9 percent; fill 227.5M, 18.6 percent; `encode_sequences` 232.1M, 19.0 percent; 6.53M mispredicts, 3.97M spine and 2.34M fill). The spine's loop head is 39 instructions per pair (202.3M Ir) and its fold/resolve block 35 instructions per pair (189.9M Ir); the fill is 14.2 Ir per covered insert on `textreal` and 11.4 on `text`, with the dense pair loop 15 instructions per two inserts and its exit branch at 0.98 mispredicts per call.

Two byte-identical forms were built and refused on wall: an exact-span straight-line dense fill (callgrind `text` -2.69 percent Ir, -6.72 percent branches, -4.0 percent mispredicts, but hardware cycles +4.12 percent and interleaved wall `text.l1` -4.00 percent, `textreal.l1` -2.59 percent from the per-call indirect dispatch and 3.6 KiB fill footprint), and a deferred second-position hash-probe resolve (callgrind `text` -1.54 percent Ir and `textreal` -1.15 percent, but wall `text.l1` -1.4 to -2.1 percent and `textreal.l1` -1.5 to -2.1 percent across two 8-pair sessions because `m1`'s load serializes behind the `m0` branch). Records are in `docs/src/dev/perf/matchers.md` (`The Fastest row's post-R151 cell split (R152 lane 11)`) and `docs/src/dev/negative/matchers.md` (`R152 lane 11: the Fastest row's post-R151 fill and fold forms`); patches and binaries stay in `zstdx-targets/r152-fast/`. **Reopen condition:** a covered-fill form that cuts slot cost without a per-call branch or indirect dispatch and keeps the outlined body near 0.42 KiB, or a spine form that shortens the `resolve` critical path or removes a pair-head spill while keeping the current register allocation and `m1` overlapped ahead of the `m0` branch; needs >=2 percent wall on `textreal.fastest` or `text.fastest` bulk-st over >=8 position-balanced pairs with l3/l6/l9/l13 controls inside 1 percent and byte-identical dumps.

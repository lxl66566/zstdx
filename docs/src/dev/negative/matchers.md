# Falsified directions: encoding matchers

Every entry here is backed by A/B data. If the premises change, such as the table structure, window, corpus or CPU, re-evaluation is allowed, but new decomposition evidence must come first. The differential-testing discipline is in [benchmarking methodology](../bench/methodology.md), and the rules are in the [index](../negative.md). Where an entry uses the x notation, x is our time divided by the reference time, and values below 1 mean we are faster.

## Fast scan loop

### Folding the two-regime scan entry

Folding the two-regime scan-entry arithmetic re-anchored the window in `fast_epoch_advance` so `fast_shift ≤ win_base` always, then deleted the `off` slice and the saturating rebase from both parse entries and the advance's `max` floor. The fold was byte-identical by construction, held the full-ladder dump gate, passed the 6-GiB replay, the translational-invariance check and all tests on 2026-10-17. gungraun fold-against-base read fastest json -1.57%, text +1.91% and skewed -0.13%, fast json/text/skewed -0.09/-0.24/-0.21%, and random and zeros flat, for a net -0.4% aggregate Ir with one real loss cell. Wall was unadjudicable at this effect size, because sequential prof blocks read json.fast anywhere in 419-474 MiB/s with about 6% spread even across byte-identical base binaries from two forced recompiles, and each profile invocation samples only about 1.4 s, so the fold's 431-447 readings proved nothing, while text.fastest stayed flat at its 13 GiB/s memory-bound ceiling.

The entry cost was a one-time register-allocation roll and not a live cost, because the folded arithmetic is a per-block prologue at about 0.001% of executions. Deleting it re-rolls both scan bodies' allocation without buying anything reproducible, so the two-regime entry form is the closed price of the earlier change. Two facts stand for future readers. The giant-window regime of `shift > win_base` is defensive only, because every reachable caller adopts per-block sliding windows in bulk `emit_slice_blocks`, MT `compress_job_blocks_inner` and the reach-probe and donation loops, all sliding at `window_size` or `overlap`, and owned windows cap at window plus block of about 128 MiB, far below the 2-GiB span. Its dormant `catch_up_insertions` u64 underflow is debug-only and unreachable, so it needs no fix unless a single adoption above 2 GiB ever appears. Reopening the fold needs a reproducible register-negative case.

### u32 candidate resolve

The idea was a u32 idx-space candidate resolve for the fastest tier's dense body, replacing the u64 `dist = pos−entry+1`, `reach` and `(pos−win_base)−dist` chain with wrapping u32 arithmetic off the already-live idx and pos halves. It is provably byte-identical below 4 GiB, since `pack_pos` truncates identically and true distances are window-bounded, and it was hosted as a 4-argument `#[inline(always)]` helper and as bare per-site expressions reusing the plain arm's `reach`. The helper moved dense-fn Ir from 62.43M to 64.45M, or +3.2%, on json 4 MiB, and gungraun read json +0.31%, text +1.05%, skewed +0.03%, random +0.02% and zeros +0.08%, while the manual form read 63.99M at +2.5%. The above-4-GiB rejection is closed by rebasing the coordinates instead of the arithmetic, through the `fast_shift` epoch rebase at the parse entry recorded in [matchers](../perf/matchers.md), while the u32-mechanism falsification stands.

The arithmetic saving is real, but the loop's register budget re-rolls on any structural edit to the resolve region. Block-level attribution of the manual form shows the resolve-adjacent blocks shrinking by 2.4M, because the old 44-instruction resolve block's rejoin, the miss-ramp constants and a dead bar block went away. The pair-head block grew from 4.99M to 6.93M at +7 instructions per pair, through spill reloads displaced into the loop head, plus a new resolve merge block at +0.54M and the extend entry at +0.39M. The merged const-`if` select extends entry and reach live ranges, and LLVM moves the spills from the post-probe rejoin into the per-pair head, for a net loss in both hostings. This is the same register famine as the dfast position-u64 carry and the gate-extension falsifications: only register-negative changes convert. One residual observation matters. The u64 resolve rejects every candidate once absolute pos reaches 2^32, because entry truncation makes `dist >= 2^32` for in-window entries, a latent defect for streams above 4 GiB that the u32 form would have fixed.

### Incremental idx and pos32 cursor

The idx and pos32 cursor conversion was the register-removal candidate left open by the u32-resolve falsification. It made the window index the maintained cursor so every u64 absolute position leaves the per-pair path. In v1, pos32 was carried as a second incrementally maintained IV and emit landings converted through u64 as `win_base + anchor_idx` in and `(new_pos − win_base)` back. In v2, anchor, emit and loop bounds were all kept in idx space through new `emit_at` and `rep1_chain_at` helpers, pos32 was re-derived per pair from a constant `win_base32`, and every u64 operation between loop head and back edge was removed. Both were byte-identical under the full-ladder dump gate. v1 read json +0.79% and text +1.28% Ir, with L1 hits up 2.0-2.3% and estimated cycles up 1.9-2.1%, while v2 read json +0.25%, text +1.62%, skewed +0.06%, and random and zeros flat, with cycles up 0.85% and 2.0%.

Codegen attribution of v2's plain body shows why. The base keeps `pos` as the IV and gets pos32 free in the register's low half at both table stores through `lea r8d, [rbx+1]`, paying one `sub` for idx at the addressing sites. The idx-IV form inverts the exchange: `win_base32` spills to `[rsp+96]` and reloads every pair, three 3-operand LEAs rebuild pv0 and the store values, and the hash constant de-hoists into an in-loop `movabs`. `prev0` and `prev1` spill per pair in both forms because their live ranges span the rep-probe block by design. The loop sits at a cursor-domain optimum, where pos-as-IV is strictly cheaper because three use sites want pos-derived values and only load addressing wants idx, and the u64 IV donates its low half as pos32 for free. The u32-resolve family is therefore falsified in all four hostings: pos-IV helper, pos-IV manual, pos32-IV and idx-IV. The above-4-GiB candidate-rejection regime itself is closed by the `fast_shift` coordinate-epoch rebase at the parse entry, which keeps this loop's arithmetic untouched as recorded in [matchers](../perf/matchers.md).

### Steady and tail scan-loop split

The steady and tail split folded `pair_len` to a constant 2 with a full-pairs steady loop and a single-position tail epilogue. It cut fastest json and text Ir by 3.3% and 2.7%, but text.fastest wall fell 7%, from 12201 to 11347 MiB/s, reproducibly in both prof and the interleaved matrix. The third macro instantiation displaces the hot blocks, and at 12 GiB/s the loop pays pure layout noise, so instruction-count wins that do not survive the layout lottery are not wins.

### dfast position-u64 carry

The dfast position-u64 carry rode `v0 = read8(ip)` across the inner-loop back edge, feeding the next short hash, the long and short probes' current-side compares and the rep pre-probe, saving 4 loads per position. fast json, text, skewed and random Ir rose 3.6 to 6%, with json at 31.80M to 33.12M, while wall stayed flat. The removed reloads were L1 hits, and the pinned register displaces hotter pipeline state into spills. Operand-supply savings must not be bought with a live value inside a register-saturated loop. In contrast, deriving `cur` from the hash load within one iteration, where no new live value crosses the back edge, is a clean win.

### Rep-probe halving

The fast-loop rep-probe halving dropped the first-position probe and imported libzstd's ip2 one-compare-per-pair policy. json.fastest grew from 5459976 to 5719320 bytes, +4.75%, with r moving from 6.146 to 5.867, below zstd-1's 6.11, for +3.6% wall from 530 to 549 MiB/s, while text, skewed and random ratios were unchanged. libzstd's fast covers the ml 4 to 6 band with its hash4 probe, so halving its rep compares is free. Our fast is hash5 with an ml-at-least-6 bar, since hash4 was falsified, which makes the every-position rep probe the only detector of that band, and json's short structural-token repeats live in it. The first-position probe's `of_value-1` emit also keeps rep history for the chains. The rep probe is load-bearing, so cut its branch cost through the OR-fold and never its count.

### Rep pair prefilter

Folding the fast loop's rep pair prefilter as `(a | b) == 0` changed the output, adding 1238 B on json. The expression tests that both xor-flags are zero, not the OR of the two zero tests, so the probe fires less often and the parse changes. When folding two zero tests into one branch, the boolean fold must be `(a == 0) | (b == 0)` on the comparison results, because folding the operands silently changes the predicate's meaning.

### Fast miss-run stepping

Fast miss-run stepping doubled the pair advance after N consecutive misses, on the miss tail only, with `insert_covered` untouched. Three rescue and gate variants were tried. With no insert, N=4 moved json from 5,466,381 to 5,292,466, or -3.2%, and wall from 567 to 617 MiB/s, x1.510 to x1.389, but text grew from 108,531 to 116,519, +7.4%, at -9% speed. N=8 read json -1.25% and text +2.9%. Dense insertion still cost text +2.3% and moved skewed.fastest wall from 2786 to 1270, -54%, at the 2^15 random-store floor. The span-EMA gate cost text +7.2% and the ml-EMA gate text +3.6%.

json's weak mid-run matches are net-negative, so skipping them wins size and speed, but text's short matches are its payload, and text's damaged regions are locally json-shaped, with dense short-match stretches between giant matches. No parse statistic separates the classes, which generalizes the chain-tier cold-gate lesson. The residue worth keeping is that json.fastest's parse is weak-match-polluted, so a shape-safe acceptance-bar or fragmentation lever on match-dense data is the open follow-up.

### Batched probing of the miss tail

Search-side batched probing of the fast miss tail placed pair-of-pairs lanes exactly at the scalar pairs' positions and ramp trajectory, with pre-store gathers, one exit branch per four positions, and the first-hit lane handing back to the pair loop. Output returned to baseline once the lane layout reproduced the scalar pairs, reading json +0.05%, text -0.3% and skewed identical, while a strided-spread lane layout lost json +1.7%, at r 6.04 under the zstd-1 line, and text +10.6%, so lane placement and not probe density is load-bearing. gungraun zx_fastest json Ir rose from 29,369,831 to 30,484,521, or +3.8%, and interleaved wall read json.fastest 567 to 500-511, -10 to -12%, text.fastest 13,368 to 11,522, -14%, and skewed 2786 to 2875, +3%.

The mispredict budget is not concentrated where batching amortizes. json's miss runs are 1-2 pairs at an average ll of 2.67, so each run pays batch entry, one iteration and the dropout re-probe instead of two cheap pair iterations, which raises instructions and lowers wall. Only long-run shapes gain. Batched and AVX-512 probing of the search side is closed for the fast tier's short-run regime, and the vector flavor adds gather and pack cost on the same losing structure.

The dense-body-only hosting was re-checked on 2026-10-31 without a build, because the premise holds a fortiori there. The dense miss-run stepping doubles the pair advance after three missed bytes, and 21% of the dense body's pairs pay the doubling on json, so the runs batching would amortize over are shorter in the gated class than in the falsified unconditional form's population. The short-run verdict transfers unchanged.

### Lazy second-position resolve in the dense body

Deferring the second position's resolve past the first probe, hosted in the dense body only as a `DENSE` const split, targeted the 2026-10-31 decomposition's resolve-plus-fold lump: 41% of resolving pairs emit from the first position and restart, so their eager `m1` resolve is discarded. The deferral folded the OR-fold to `m0 == 0` through a never-hit placeholder, resolved `m1` only on the first-position miss or decline, and kept the plain body's eager form. Output was byte-identical by construction and the local design worked: the resolve core fell 49K instructions per json MiB and the second-position compute moved from the per-pair site at 282K to the cold deferred site at 139K. The loop-head spill traffic grew 434K and the rep-fold and pair-prep blocks grew about 150K and 58K, for gungraun json.fastest 33,455,769 to 33,535,980 instructions, +0.24%, reverted.

The mechanism is the register famine the u32-resolve and cursor falsifications already recorded: any structural edit to the resolve region re-rolls the saturated loop's allocation, and the displaced spills cost more than the removed arithmetic. A dense-only hosting changes nothing about that, because the re-roll lands in the shared loop head. The resolve family is now falsified in five hostings, and reopening needs a change that removes live values instead of moving them.

### rep1_armed in the OR-fold

Folding `rep1_armed` into the hash-compare OR-fold's condition used `(m0 == 0) | (m1 == 0) | rep1_armed` as a single branch in v1. In the json-64K LBR, the armed flag's spilled byte reload sat on the hot branch's input path, at `cmpb 0xb8(%rsp)` plus `je` in 4.3% of samples. The restructured v2 keeps the fold register-only as `m0 | m1` and enters the armed-but-no-hash-hit case through its own rarely-taken branch. An OR term folded into a hot condition must be register-resident, because a spilled bool puts its reload on the critical path of every iteration, armed or not.

### Head-block dense arming

Arming the dense verdict for a frame or job's head block needs a probe before the first scan, and the gate's two parse statistics, the sequence floor and the literal-light bar, do not exist before the block parses; only the content-side alphabet bar could stand in. The win ceiling is one plain block of 256 on the 32 MiB json fastest cell, about 0.04% wall at the dense body's 10% per-block advantage, rising to about 0.3% on an eight-job mt8 cell, while a 128 KiB literal histogram costs half a head block's scan and a misfire changes head-block bytes on text-shaped heads. Falsified by arithmetic; the plain head stays.

### Static-price acceptance bar

A static-price acceptance bar on the fast tier's hash path declined a hash match when the displaced literals at a flat price could not cover the offset bits, using `ml*3 >= ilog2(dist)+7`, with declines falling through to the second-position probe. json.fastest moved from 5,466,385 to 5,367,850, -1.80%, but text.fastest grew from 108,535 to 110,158, +1.50%, and the 4-bit static form declined nothing new because ml=6 only appears past 256 KiB. The shapes' displaced-literal prices straddle every static constant, with json at about 3.3-3.6 bits/B and text at 4.3 or more because its short far matches are payload. This repeats the chain store gate's flat-margin lesson, and only per-shape pricing fed back from the Huffman lengths separates the classes.

### Fed-back literal-price bar

A fed-back-literal-price acceptance bar on the fast tier's hash path ran `pays_for_offset_lit` after backward extension, gated the gather on a `dist >= 1024` compare, and fed declines into the miss ramp, hosted with the gather inlined and with the gather outlined as `#[cold]` and the bar state carried as a raw pointer. The mechanism was shape-safe: json.fastest read -1.24 to -1.27% in all four modes, bulk-ST from 5,466,381 to 5,392,573, text -14 B, skewed -55 to -384 B, and the other 108 cells byte-identical. Wall regressed to json.fastest -4.5% and text.fastest -12 to -13% over 3-4 interleaved rounds in both hostings, and even a DORMANT build with the gate at `dist < 1<<48`, where the bar code never fires and output is byte-identical to base, lost the same text 12% and json 4%.

The fast scan loop cannot host even a never-taken bar, because the compare and branch, the bar state crossing the back edge and the decline paths re-roll the register and layout dice of a saturated loop. text.fastest at 12-13 GiB/s pays pure code presence. The pollution itself is recoverable and the size win is real and shape-safe, so the direction was reopened and landed the same day through the per-block dense-mode scan instantiation in [matchers](../perf/matchers.md), which reproduced json -1.35% bar-only exactly, kept text output byte-identical, and cut the plain cell's residual cost by 1.8% wall.

### The level-1 hash probe's pre-validation forms (R135)

The landed accept-bar fold ([measurement and tables](../perf/matchers.md#the-level-1-hash-probes-accept-bar-fold-r135)) resolves the bar's bytes inside the probe's existing candidate compare and then drops the bar's branch. Three forms of the same predicate are refused by their own prices, and the guard form R133 measured stays refused.

The separate guard branch, which R133 armed on the plain body, is the same predicate with its own compare and branch. It removed 39.8 percent of textreal's extend calls and 49.05M Ir in `hash.rs` yet moved whole-encode instructions 1,583.57M to 1,664.46M (+5.11 percent) and 520.79M to 552.59M on jsonreal, with textreal's mispredicts 12.66M to 13.65M, because the added `if win[cand + 5] == win[idx + 5]` re-rolled the loop's allocation. The landed form costs one shift per position instead of a branch and a byte load.

A third probe outcome that keeps the 4-byte fold and pre-validates byte 5 for the extend only, without touching the bar. Byte-identical, and it removes the same extend calls, but its outcome is read at the same place as the accept test, so it either adds the guard branch above or recomputes the bar it exists to avoid; the landed fold gets the same admission set from the compare that is already in the loop. Ceiling 1.42M of textreal's mispredicts at a cost that is the falsified guard's +5.11 percent Ir.

The emit tail's `ll == 0` branch made branchless. `push_seq_packed`'s empty-literal-run test is a ~50/50 branch worth 921,693 mispredicts of textreal's 12.20M (7.55 percent) and 149,827 of jsonreal's 3.69M (4.07 percent), and the `lits.len() <= 8` test behind it another 426,487 and 79,790, i.e. 2.3 and 1.2 percent of the two cells at 17 cycles per miss. The form is an unconditional 8-byte anchor-word store into the block's established overrun reserve with `publish_len(end + min(ll, 8))`, then a rare `ll > 8` continuation: byte-identical by construction, priced below this round's 3 percent bar, and filed as todograph item `fastest-emit-tail-branch` rather than landed beside the fold.

The forward extend's chunk width. The asm compare's loop exit is 1.877M textreal and 1.154M jsonreal mispredicts at one 8-byte step per iteration, and a 16-byte first chunk (baseline SSE2) would replace the first test's `p(ml >= 8)` entropy, about 45 percent on textreal and 78 on jsonreal, with `p(ml >= 16)`, and fall back to the 8-byte loop or an exact 16-byte mask answer. The ceiling is single-digit on the jsonreal cell, whose matches average 29 to 34 bytes, and 1-2 percent on textreal, whose extend calls average 7.67 bytes: the wider chunk needs two 16-byte loads and a mask compare against the 8-byte loop's two loads and one compare, i.e. 2 extra uops per call over 4.02M calls, which that cell's short matches cannot fund. It is a reopen condition, not a landing: it needs a chunked compare that costs the 8-byte case nothing. R151 AH met that condition: one SSE2 16-byte byte-mask compare answers every run below 16 bytes with a single branch, runs of 16 bytes continue in a 16-byte SSE2 loop, and the sub-16 remainder moves to an outlined cold tail. A six-round position-balanced A/B reads `textreal.l1` +4.99 percent, `text.l1` +3.90 and `jsonreal.l1` +1.02 ([perf](../perf/matchers.md#level-1-extends-16-byte-sse2-chunk-r151-ah)).

### The prose spine per site (R141)

R139 refused the Fastest row's prose cells on region shares and left two reopen conditions: an event-side spine shape that cuts instructions per probed position with the register allocation held, or a covered fill that beats the store floor at identical insert order. R141 re-derived the same two cells per source site and pinned each site to the census, which prices both conditions and the two structural candidates they suggest.

The census is on the [perf page](../perf/matchers.md#the-fastest-rows-prose-spine-per-site-r141): textreal 1,605.9M Ir at 5,187,110 pairs and 10,374,220 probed positions, text 1,337.6M at 3,818,820 pairs and 7,637,640 positions, the scan holding 72.7 and 76.4 percent of the two encodes. Per probed position the spine reads 93.7 Ir on textreal and 104.2 on text and the covered fill 18.8 and 29.6.

The round's 2 percent bar converts to about 5 percent of the cell. This row's own exchange rate is 0.4 percent of wall per percent of instructions: the R137 accept-bar first chunk removed 2.53 percent of textreal's instructions at flat mispredicts and measured +0.5 to +1.2 percent wall. Two percent of the wall is therefore 80M Ir, or 7.7 Ir out of every probed position's 93.7. The site table's removable-looking lumps are under that or already falsified in their cheapest form: the resolve 7.9 Ir per pair across its two calls, the fold 13.8 across both positions, the repcode triplet 17.0, the miss step 2.7, and 15.2 of compiler-unmapped spill traffic, which is the register-allocation class with eight recorded kills.

**Work proportional to the emitted sequence count.** The scan probes 4.26 positions per emitted sequence on textreal and 3.16 on text, so a form whose per-position work scaled with emissions would need a mechanism that decides where not to probe. Probe density is that mechanism and it is the miss ramp, where the R130 geometry sweep reads the next rung (`miss ramp shift 1`, sparser probing) at textreal 279 against 248 MiB/s for -5.37 points of level-1 ratio, against a 0.93-point budget. Nothing else is left to skip on the probe side: the fold admits exactly the probes that emit at both positions on both shapes, so every position the scan visits either emits or becomes part of a literal run, and the ramp is the only dial between those two fates.

**Skipping positions the previous extension covers.** Positions inside an emitted match are never probed, because the scan resumes at the emission end, so the only exploitable remainder is a probe whose candidate is the just-emitted offset's own continuation. That probe is the repcode prefilter's first compare, which tests `read4(pidx - rep[0])` against `read4(pidx)` with `rep[0]` set to the offset the previous iteration just emitted, and it fires on 1.0 percent of pairs. The offset-2 continuation is `rep1_chain`'s walk at 15 Ir per sequence. Every repcode emission together, both readers included, holds 2.9 percent of textreal's sequences and 4.1 percent of text's, so a form that skips covered candidates has that share as its whole ceiling.

**The fill.** 15.4 Ir per covered insert on textreal and 12.1 on text against a six-instruction floor (8-byte load, 5-byte mask, multiply, shift, add, store). The gap is the rolled loop's pointer arithmetic and exit branch, and the unrolls that attack it are on record as losses: lane widening +24 percent samples, `DenseFlat` +7.9 percent instructions for -7.9 percent mispredicts, stride-2 peel-then-pairs -1.2 percent wall, and the dual-anchor and AVX-512 forms on their size and store-floor arguments. The insert count itself is ratio-bound: stride 2 halves it for json +0.90 and text +1.40 percent of size.

Verdict: refused, no source changed and no A/B run. Both reopen conditions stand as R139 wrote them, now with per-site numbers on them: a spine shape has to remove 7.7 Ir per probed position at the current register allocation, and a fill has to remove 3 Ir per covered insert under the 15.4 and 12.1 measured. Both quantities are set by the register file and the store floor, so an arithmetic diet on either path cannot reach them; the recorded forms that tried are the eight spill-class kills and the five fill unrolls above.

### The level-1 scan's fold hoist (R146)

R141's fold-decision row prices the region at 10.5 percent of textreal's cycles and attributes it to the candidate load's latency on the branch input. R146 measured that load's distance and then built the one form the distance suggests: resolve and load both candidates ahead of the repcode prefilter, so the gate, the OR-folded compares and the seed probe run under the two window loads at zero instruction count. The census that armed it is on the [perf page](../perf/matchers.md#the-level-1-scans-null-probe-census-r146): the admitted candidate sits 26,451 bytes behind the cursor on textreal and 32,350 on jsonreal, and the second position 43,072 and 93,369, i.e. one L1d's worth and more, so the fold is the scan's one demand-miss stream and the extend behind it re-reads the same line.

**The form.** `cand0`, `m0`, `cand1` and `m1` move from above the `'probes` block to directly behind the pair's table stores, which puts the rep gate, the two repcode compares, the seed probe and its budget decrement between the candidate loads and the fold's branch. Nothing else moves: the resolves read the pre-store entries, the window reads are pure, the emission order is untouched, so the form is byte-identical by construction and the four shapes' frame xors equal the base build's (textreal 13,561,072, jsonreal 4,224,162, json 5,222,221, text 9,329,932).

**The reading.** Position-balanced interleaved `matrix --mode enc-st --parallel 1 --budget-ms 200 --level 1` under the exclusive machine lock, six rounds a side, the two binaries alternating which runs first, medians of zstdx MiB/s: json.fastest 676 to 654.5 (-3.2 percent, per-round 672-677 against 636-660), textreal.fastest 295 to 290 (-1.7, 293-296 against 287-291), text.fastest 337.5 to 335 (-0.7, overlapping) and jsonreal.fastest 906 to 901.5 (-0.5, overlapping). Both disjoint cells lose, and the sensitivity is the record class rather than the prose cell the distance row targets.

**Why.** The hoist lengthens four live ranges (`cand0`, `cand1`, `m0`, `m1`) across a block that itself holds `pidx`, the two rep words, `rep1_armed` and the seed cursor, in a loop whose allocation R141 measured at 18.55 percent spill traffic before the change. The two loads are L2 hits, measured afterwards at zero last-level read misses under a 32 MiB last level and 1.33 L1 misses per pair on textreal, and their latency is what the out-of-order window already covered: the fold's branch waits on `m0`/`m1`, and `m1`'s resolve chains on `prev1`, so the second load retires long before the branch either way. This is R140 lane F's law read from the other side of the same site: an instruction the hint spends before the compare is free, and a value carried across that compare is not, even when it costs no instruction.

Verdict: refused, no code lands. The form is `zstdx-targets/r146-f/r146-fastest-fold-hoist.patch` beside `zstdx-bench-hoist`, the binary it measured. What the round keeps is the measurement: the row's probe distance, its 76.5 percent of probed positions that emit nothing on textreal against 53.3 percent of pair iterations, and its two-pass literal and sequence staging at 1.5 percent of the cell to delete. Reopen the spine with a form that shortens the candidate load's own latency (a resident near-field slice of the table, a candidate stored in the head slot itself) or one that removes the second position's probe from the pair when the first emits; a re-layout of where the same loads issue has this pair of disjoint losses against it and the R141 per-site refusals behind it. The first arm now has its memory class measured ([the perf page](../perf/matchers.md#the-level-1-folds-candidate-read-is-an-l2-hit-r146)): the read is an L2 hit at both positions on both payloads, so a near-field slice has only L2 latency to remove, and the same page prices a consumed candidate word at about 1 percent of the cell against the 2 percent bar.

### insert_covered loop widening

Widening the `insert_covered` dense loop from 2 to 4 scalar lanes while preserving ascending store order moved dll100 fastest in-function samples from 413.7M to 512.6M, +24%, with wall flat over 11 interleaved rounds at 352 to 338-350. The post-change profile flattens, with the top instruction at 3.3% against the store's 9.9%. The dense fill is uop-volume-bound, at load, and, imul, shr and store per position and about 36M positions per 100 MB at l1, and never latency-starved, so extra lanes only widen the working set. The only lever is indexing fewer positions through a density-coupled policy change.

### dfast miss advance counter

Moving the dfast miss advance to libzstd's `nextStep` counter, with `step++` per crossed 256-byte grid boundary and a `while` catch-up for multi-boundary jumps, is trajectory-identical to our `1 + (run>>8)` recompute by construction. callgrind on dll4 moved from 138.0M to 147.8M, +7%, because scalar evolution turns the catch-up `while` into a cold division block and `step` and `next_step` occupy two back-edge registers, while the window pointer's liveness dies with them. The register budget and not instruction count is this loop's binding constraint, and C's counter form pays off for gcc, which spills both to the stack, while here every added live value re-rolls the whole allocation.

### dfast rep-probe delta hoisting

The dfast rep-probe delta hoisting followed libzstd's `1 - offset_1`, folding the candidate address into the probe load's displacement, clamping per pass and using a self-compare delta for frame heads. Two veto shapes were tried, an eager `(delta != 1 | probe >= rep0)` and a single per-pass `rep_guard` value folding the veto to one compare. Both regress on dll4 callgrind, by +14M and +21M Ir over the 138M const-log baseline. LLVM hoists the veto flags as `setne` and `setae` per iteration, and the delta, guard and rep0 live set pushes the window and table pointers back to the stack. Byte-exact C-parity restructures that add live values lose regardless of nominal savings. C's cheap form also relies on its per-block rep clamp, while our per-position bound, at the frame-head transition of `ip = rep0-1` that is load-bearing on zeros-class heads, forces the extra state, so C's exact form is not reachable byte-identically at all.

### Stride-2 covered fill

Applying stride-2 covered fill to every block without a density gate grew dll100 from 48,825,383 to 48,845,668, +0.042%, but json from 5,466,385 to 5,515,496, +0.90%, and text from 108,535 to 110,055, +1.40%. Pair probing makes stride 2 phase-complete only where repeated content has many copies, as dll's mass twins do dozens of times, while a unique json or text tile must be hit at the shifted phase itself. The second parity's value is 20x shape-skewed, so the thinning ships density-gated through the per-block `avg_ll` and `nseq` gate in [matchers](../perf/matchers.md).

### Dual-anchor covered fill

The dual-anchor covered fill followed C's fast policy of `start+2` and `end-2` only. Ungated, it moved dll100 from 48,825,383 to 49,050,988, +0.46%, at 356 to 381.5 MiB/s, +7.3% wall over 7 interleaved rounds, but json read +1.58% and text +3.04%. Gated on the same 77.7% fill coverage it read 49,088,233, +0.54%, at +3.7% wall. The wall is real, but the dll100 size axis is the gate, following the fill-lag clamp precedent where a -0.65% dll100 loss blocked an unconditional opt win. Stride 2 keeps the phase coverage at 1/12 of the size cost and even wins 0.043% back on churn, so it is recorded as the speed-priority knob if the tier's target flips.

### Stride-2 peel-then-pairs

Stride-2 unrolled peel-then-pairs inserted pairs stepping by 4, peeled the odd tail and caught the trailing single slot. dll100 moved from 359 to 355 MiB/s, -1.2% over 9 interleaved rounds, with output byte-identical to the rolled form. The modal gated match holds 3-4 stride-2 inserts, so the unroll's peel branch and tail check execute on nearly every call and cost more than the pair iteration saves. This repeats the dense loop's counted-form lesson.

### Parse-statistic gates for dense mode

The idea was to select dense mode from parse statistics, with an nseq floor and an `avg_ll` ceiling recalibrated from the CoveredFill recipe. text's match-dense blocks sit at nseq 2133-9420 inside json's 6560-6799 band, and their `avg_ll` of 1.37-2.64 overlaps json's 2.60-2.83. At nseq of at least 512 alone, text's four dense blocks, holding 99.5% of its sequences and 99.8% of its literals, enter the dense body, which changes output and brings back the stepping damage, and `avg_ll` ceilings cannot exclude them without excluding json. No parse statistic separates the classes, because text's damaged short-match stretches are locally json-shaped up to block-level aggregates. The separator is content-side, the fed-back literal table's covered-symbol count, which reads json 11-25, text 78-83 and dll at a minimum of 43 at the stats bar.

### Dense-mode miss thresholds

Dense-mode miss-run stepping thresholds were swept off the winning point on json.fastest bulk-ST with deterministic sizes and a baseline of 5,466,381, with the bar always on. `miss_count > 1` read 5,653,733, +3.6%, `> 4` read 5,821,308, +6.5%, `> 6` read 5,303,760, -3.0%, and `> 8` read 5,398,206, -1.25%, while the winner `> 3`, equal to >2 except for tail pairs, read 5,252,610, -3.91%. The doubled advance re-rolls the scan trajectory of which positions insert and probe, and the parse cascade amplifies. The size response to the threshold is non-monotone with catastrophic neighbors on both sides of the plateau, so the winner is a corpus-tuned constant and should be treated as calibration and not as mechanism.

### DenseFlat covered fill

`CoveredFill::DenseFlat` made the 16-or-fewer fill a clamped 16 or 8-slot straight-line unroll whose tail slots re-store the final position, table-state-identical by construction and byte-equal over a 30-file full-ladder dump, killing the pairs loop's exit and the parity peel, the tier's top mispredict lump. Branch misses fell from 88.9M to 81.9M per 40 iterations, -7.9% or -175K per encode, and branches fell 250K per encode. Instructions rose from 38.70G to 41.77G, +7.9% or +76.6M per encode at about +73 per call over the 1.045M at-most-16 calls. Solo cycles rose from 11.25G to 12.07G, +7.3% on json 32 MiB perf stat, with interleaved wall at 594.5 to 580 MiB/s in one drift-band round. The unrolled slot costs about 10 instructions, with a clamp cmov, window-index re-derivation and pack-position increment per slot, where the rolled pairs loop pays about 6 per covered position by amortizing address math and position increments across the 2x unroll. About 2.6M cycles of harvested mispredicts cannot fund +76M instructions at any waste level, even the ml 13-16 mode band at 80% of calls. The covered fill's branch structure is protected by the same store floor that falsified the AVX-512 and lane-widening variants, and only indexing-volume changes can move it, but those are ratio-falsified.

### Covered-symbol bar at 48

Running the dense-scan covered-symbol bar at 48, the `HEAD_SYMS_MIN` value, instead of 32 grew dll100 l1 from 48,804,295 to 48,804,754, +459 B. One ELF block passes the stats arms at covered 43 because its literal price is 6.16 bits/B and far matches are payload there, and the bar plus stepping changes its parse. The 48 bar leaves a dll leak inside the json-at-most-25 to dll-at-least-43 gap, while 32 sits mid-gap and restores dll100 l1 byte-identity at zero json cost, since in-blocks max out at 25.

### The dense gate on real-world JSON

The 32 covered-symbol bar was calibrated on synthetic json (11-25) against text (78+) and dll (43+), and widening it to admit real-world JSON is falsified by measurement: jsonreal's match-dense level-1 blocks (the blocks passing the 512-sequence and avg-ll-4 arms) read 56 to 90 covered symbols, peaking at 69-77, overlapping textreal's 68-97. Real JSON's literal alphabet is text-wide, so no covered-symbol bar admits the jsonreal class without admitting the text class, whose far matches are payload the dense acceptance bar would decline and whose size pays the 2^13 geometry at about +6%. The dense body stays a narrow-alphabet tier and the real-corpus L1 deficit must come from the per-sequence emit diet instead.

### Const-generic hash log on the plain body

Instantiating the const-generic hash log for the fastest loop's PLAIN body too, with all four RAMPED and DENSE instantiations at H15, grew the dll4 fastest scan from 80.82M to 81.94M Ir, +1.4%, at wall parity, while json4's dense body with the same mechanism read -3.4%. Removing a provably-live register, the `shr %cl` shift count, is still a per-body regalloc re-roll, and the plain body's roll consumed the register elsewhere and added spill traffic. The landed cut scopes the const row to `ScanDensity::Dense` blocks only, where the roll measured a win on 2026-09-18.

### Head-slot prefetch in fills

Software prefetch of the head slot in the chain fill loops, with a lookahead-8 pipeline on `catch_up_insertions`' dense Chain arm and `chain_grid_fill`'s strided arm through x86 T0, produced byte-identical output but flat wall everywhere. text.balanced ST solo read 1140-1156 against 1149 MiB/s, which is noise, the `catch_up_insertions` profile share moved from 7.2 to 7.5%, and text.balanced stream-mt8 read x2.054 to x2.056. The fill loops' per-iteration table loads are independent across iterations with no pointer chase, since the head value feeds only that iteration's own stores, so the out-of-order engine already overlaps them through the load queue. Hash-table prefetch pays on dependent walks such as the chain walk's link chase, not on bulk fills.

### Fast accept bar for small frames

Lowering the fast row's accept bar alone from `ml >= 6` to 4, with no ramp change, worsened the text-4K l1 ratio because short noisy matches were priced as payload. The bar and the miss ramp are one policy, and they landed jointly as `ml >= 4` with step `1 + miss>>7` behind the alphabet screen, accepting short matches only where the scan also covers every position.

### Insert-skip acceleration

Insert-skip acceleration for the small-band fast row had no effect and was reverted, because the miss-step ramp already owns that axis.

### min_match retuning

Retuning `min_match` at the fast row for small inputs moved the ratio by about 2 B of noise, and the accept bar and not the row's `min_match` is the small-band knob.

### Dense bars below 2 KiB

Dense bars for the fast row below 2 KiB unconditionally, with no alphabet screen because sampled counts cannot separate the classes there, cost skewed-1K l1 15.6% wall with byte-identical output, and cost json-1K 5.5% for -7 B. Even at 1 KiB the sampled screen separates, with json at 38 and text at 46-62 over 512 samples at stride 2, so the always-tier is pure cost on the narrow classes.

### Full-window distinct-byte scan

A full-window distinct-byte scan as the alphabet screen cost skewed-16K fastest 47% wall. The scan is O(n) with a store-forwarding bitmap chain and takes about half the whole call. Small-band screens must be O(samples), and 128 or 512 strided reads decide the same verdicts at 3% or less of the call.

### Runtime-variable parse bars

Runtime-variable parse bars, with `ml >= min_ml` and `miss >> ramp_shift` locals in the fast row's hot loop, cost text-16K fastest 22% wall against the same values as instantiation constants. LLVM folds `if CONST {4} else {6}` but keeps a runtime bar live in the loop, so small-source bars ship as the `SMALL_WIDE` const generic.

### Profile-guided layout on the fastest tier

The walk's PGO falsification motivated the same probe on the fastest tier's json gap. One profile-generate build trained on json and skewed at levels 1 and 3, two `prof enc` passes each under the bench lock, merged through `llvm-profdata`, and one profile-use build. The locked four-round position-alternating A/B read json fastest single-thread at base 629 against pgo 630 MiB/s medians with paired ratios of +0.7%, and stream-mt8 at base 2150 against pgo 2093 at -2.6%, with byte-identical outputs.

Falsified: layout carries no material weight on the fastest tier's gap, against a bar of recovering 15% of it. This pairs with the dispatch-slot decomposition in [matchers](../perf/matchers.md), whose ruling puts the residue in per-event issue pressure and serialization rather than placement.

### The resolve+fold asm island

The probe replaced the dense body's resolve+fold region with a hand-written x86-64 block pair, hosted behind the existing `DENSE && const-log` const split so the plain body's codegen stays byte-identical. The block reproduces the closure's arithmetic exactly, wrapping distance, reach select, candidate alias and the `(cand == ip)` OR term included, and the full-ladder bulk and stream dumps gated it at byte-identical output.

Two hosting facts came first. A fused 16-operand block exceeds the allocatable register file outright, the compiler rejects it with "inline assembly requires more registers than available", so the block splits per position at nine operands each. And the m-term's `setcc` needs its byte register zeroed ahead of the compare, because the temp's upper bits still carry the reach value and the `or` would pollute the u32 after truncation.

Gungraun read json.fastest 33,387,475 to 33,681,387 instructions, +0.88%, with text, skewed, random and zeros exactly unchanged. Two mechanisms caused it. The hand sequence spends about 32 instructions per pair, and the measured +294K instructions per json MiB at 58.1K pairs puts the compiler form at 26 or below, because the region's documented 44-instruction lump counts spill reloads riding the chain rather than straight-line arithmetic, so there was no arithmetic to remove. And the nine-register island is an allocation obstacle inside the saturated loop: LLVM routes the displaced spills back into the loop head, the same famine the u32-resolve and cursor falsifications recorded for source edits. An asm block inherits the famine unless it owns the whole loop, and the fast scan's whole loop includes the emit and `rep1_chain` paths, which run on about half of all pairs. A whole-loop kernel is the one form left untried on this tier, and the boundary cost it must absorb is the reopen condition.

### The whole-loop kernel at prototype

The R93-K probe built the vehicle the reopen condition asked for. A `scan_capture` hook behind `job_trace` snapshots whole fast-scan blocks from real encodes, entry state and full result, and an out-of-tree replay harness re-runs a bit-exact copy of the steady body over the records. Two variants went through it. The spine form replaces the pair-fixed spine, meaning both loads, both hashes, both pre-store reads, both newest-wins stores and both resolve+fold terms, with one asm block of about 55 instructions at 15 register operands. The prefilter form adds the rep OR-fold as a second per-pair block.

The spine island is bit-exact over every captured stream and buys 5.2% and 6.2% tsc/position on the json dense replay at two windows, 5.7% on skewed's miss-path blocks, and nothing on text's rep-chain blocks where the spine runs once per block. The prefilter extension returns the whole buy, reading -0.7% and -1.6% on json and +13.9% on skewed: the second block's operand marshaling costs more than the fold's arithmetic, so the island's arithmetic win saturates the moment its boundary multiplies. The scan symbol holds 54% of the tier's json cycles, so the saturated buy projects to about 3% of the encode.

Falsified at prototype, against a bar of 5% per-position: the whole-loop form's measurable ceiling sits under the bar, and the one growth direction past the spine measured negative. The remaining unowned shares, the extends at 14% and emit plus `rep1_chain` at 11%, are shared call targets in every variant here, and fusing them would multiply the boundary cost the prefilter result already prices. The harness itself is the round's keep: the capture hook is in-tree behind `job_trace`, and the replay numbers above reproduce from `ZSTDX_SCAN_CAPTURE` dumps in about a second per capture.

### Deferred fastest match-event materialization

R129 tested two whole-pipeline event representations in the plain fastest scan. The first staged `(ll, ml, of_value)` triples in a temporary vector, retained repcode history and covered-table writes in scan order, and materialized literals plus `SeqWord`s at block exit. The second eliminated the temporary vector and treated the existing `SeqWord` stream as the events: the scan packed sequences and updated history as before, while block exit recovered LL/ML from the packed words and copied only the literal spans. Both forms were byte-identical on jsonreal, textreal and skewed across bulk, stream and MT and passed the 45 matcher tests. Neither form has a size trade.

Twelve-iteration jsonreal perf-stat runs priced the added work against base. The temporary-event form moved instructions 6.549G to 6.998G (+6.86%), L1 loads 2.274G to 2.614G (+14.96%) and branch misses 32.10M to 39.51M (+23.08%). The packed-event form still read 6.951G instructions (+6.14%), 2.378G L1 loads (+4.58%) and 36.73M branch misses (+14.43%). A six-round, position-balanced, locked A/B against the preserved base binary read:

| Candidate | jsonreal candidate/base | textreal candidate/base |
|---|---:|---:|
| Temporary 12-byte events | 760.5/851.0 MiB/s, 0.894x | 223.5/244.0, 0.914x |
| Packed events with deferred literals | 793.0/849.0, 0.933x | 226.0/245.0, 0.920x |

The scan owns about 60% of cycles on both real cells, yet removing output state from its live set cannot fund a second per-sequence materialization pass. Deferred scan output is closed in both the temporary-event and existing-`SeqWord` carriers. Reopening needs an event representation with no additional per-sequence read pass and counter evidence that its scan-side saving exceeds its materialization cost before another whole-cell A/B.

### Inline packed-field scan residency

The follow-up kept emission inline, per todo 49's condition, and attacked the scan's live-state pressure instead: candidate and event fields packed into fewer registers-held words so each sequence materializes immediately with no post-pass. A field bisect against the locked jsonreal and textreal fastest cells priced the packing halves separately. Entry-only packing read jsonreal at 1.61% fewer cycles and textreal at a 0.15% regression; current-word-only packing read jsonreal at 1.52% fewer and textreal at a 0.48% regression. The combined form was the best arm at 2.64% fewer jsonreal cycles and 0.22% fewer textreal cycles, and it stays below the registered 3% whole-cell gate with no size trade to fund it.

The packing's scan-side saving saturates at the combined form: each half buys the other cell a regression, so no field arrangement in this family clears the bar. All probes were reverted and no source changed. The row reopens only with counter evidence that a different inline residency schedule cuts more than the measured 2.6% ceiling or that a new event representation removes register pressure the packing cannot.

### The fastest scan whole-structure port

The R129 after-action review reopened the fastest scan as a wholesale body rebuild, by the decode precedent of the R98 `ZSTD_decompressSequences_body` port: single-change islands had closed the loop one A/B at a time, and only a rebuild of the unit had moved the decoder 14 to 51 percent. The census in the [perf page](../perf/matchers.md#level-1-real-shape-scan-census) ran first and priced the port before a build, and it kills the form on three independent measurements.

First, the port has to remove 64 percent of the scan's per-position instructions to reach libzstd's body, not a slice of it. At level 1 on 32 MiB inputs the scan reads 110.2 Ir/position on jsonreal against libzstd's 49.3, and 101.2 against 39.3 on textreal, with the excess spread across spine (45 percent of the scan) and core arithmetic (20 percent), not concentrated in one block. Even deleting the whole spine leaves 55.4 Ir/position on textreal against libzstd's 39.3 excluding extends, and the recorded whole-body owners do not approach that: the R93-K spine asm kernel owned both loads, both hashes, both pre-store reads, both newest-wins stores and both resolve-plus-fold terms and bought 5.2 and 6.2 percent tsc/position on the json dense replay, nothing on rep-chain blocks, and the prefilter extension gave the whole buy back (-0.7 and -1.6 percent on json, +13.9 on skewed), so the measured whole-body ceiling is 5 to 6 percent of the scan, about 6 Ir/position, and it shrinks as the boundary widens. The port needs an order of magnitude more than the only measured whole-body form yields.

Second, the restructure the decoder precedent used is output-bearing on this body. `ZSTD_decompressSequences_body` could be reordered arbitrarily because its reads and writes are independent per sequence; the fastest scan's two head-table stores precede both probes of the pair by design (newest-wins replacement feeds the proximity bias, and a pair's second store is visible to the first probe whenever the two hashes collide), and the dense gate's 6th-byte pre-validation, the fed-back literal bar and the miss-ramp step all key on the exact probe order. Any deeper pipeline that pre-computes and rotates entries the way libzstd's `ip0..ip3` loop does moves which candidate a probe sees on collisions, so it moves bytes. The reviewing condition of byte-identical output therefore confines a "whole-structure" port to the same probe order and the same store order: the remaining freedom is the instruction schedule of an unchanged decision sequence, which is exactly the class the R93-K kernel, the PGO relayout, the u32-resolve five hostings, the cursor forms and the dfast position-u64 carry all failed to move, each re-rolling the saturated register allocation instead. The census names the mechanism once more: the 2.9 to 3.4x non-extend excess is flat across shapes, so it is the compiler's allocation of the pair pipeline (spill traffic at the loop head is 16 percent of the scan in the R94 attribution), not a shape-specific algorithm choice a rebuild could pick differently.

Third, the measurement the port was to win does not exist on the synthetic cells the gungraun crate can read. The 1 MiB fastest group reads zstdx 31.33/17.52/8.84/2.14/0.56M Ir against libzstd's 19.74/10.60/12.19/3.99/1.63M on json/text/skewed/random/zeros, i.e. +58.8 and +65.3 percent on the two structured shapes and ahead on the other three. Those slices cannot show the real-cell movement (the tiled text benefit needs the tiled span), so the primary verdict needs the 32 MiB real cells, whose per-position body the census has now priced at the same 2.9 to 3.4x as every synthetic cell, including the synthetic text cell where the encode is already faster than libzstd. A body rebuild would have to move the per-position volume on all of them at once.

Falsified at the price stage, before any source change; there is no before/after pair to report. The census is the round's record: per-position and per-encode Ir, event rates and the class split for the four cells are on the [perf page](../perf/matchers.md#level-1-real-shape-scan-census). Reopening needs counter evidence, from a captured-block replay or an instrumented build, that a byte-identical body shape removes at least 64 percent of the per-position spine-plus-core Ir without re-rolling the register allocation, i.e. a form whose measured ceiling is not the 5 to 6 percent of the scan that the R93-K kernel saturated at; a size trade is not admissible, since the density is the tier's whole lead.

### Second-thread index build at batch granularity

The R131 structural lane: the head-table fill runs inline in the search loop, so a producer thread could fill the next block's index while the parse thread searches the current one, publishing per block and leaving no per-probe check in the hot loop. The fill that could move is the plain point insert at the positions the scan probes, the only table write that depends on nothing but the input bytes and the position order. Both halves price against the lever before any source change.

Perf attribution (bulk single-thread `prof enc` on the 32 MiB shapes, `perf record -F 20000 -e cycles:u --call-graph fp` over a `--profile bench` build with 20 iterations per cell, `perf report --sort symbol`; shares of the encode's cycles, the inlined children split out):

| Cell | encode, `matrix enc-st` | search | point store | covered fill |
|---|---:|---:|---:|---:|
| jsonreal.fastest | 859 MiB/s, x1.314 | 60.2 (scan) | 7.1 (`insert_at`) | 14.0 (`insert_covered_fast`) |
| textreal.fastest | 247 MiB/s, x1.841 | 70.1 | 3.8 | 11.3 |
| jsonreal.balanced | 201 MiB/s, x1.090 | 45.3 (`row_search`) | 8.8 (`row_insert`) | inside `row_insert` |
| textreal.balanced | 57 MiB/s, x1.303 | 56.2 | 5.2 | inside `row_insert` |
| dll100.balanced | 151 MiB/s, x0.972 | 44.7 | 6.6 | inside `row_insert` |

The batch-able slice is the point insert alone, and the census's store volumes split it from the covered fill. Jsonreal runs 2.91M scan stores against 5.29M covered ones (5.87 per sequence over 901,183 sequences), 35 percent of the store volume and about 2.5 percent of the encode's cycles; textreal runs 10.4M against 12.7M, 45 percent and about 1.7. The balanced rows read the point insert directly, 0.42, 0.38 and 1.28 percent, because `row_insert_fill` is the same operation called from the fill loop. Both fast-row figures are upper bounds, since the store's hash can qualify for reuse from the probe's.

The recorded sweep already prices removing the batch-able fill: its one-insert-per-pair point reads +1.1 to +1.5 percent bytes at flat-to-negative wall on every real cell ([Level-1 real-text geometry sweep](#level-1-real-text-geometry-sweep)), so half of the 1.7 to 2.5 percent ceiling sits inside the wall's re-roll band. The fill total of 11 to 14 percent at level 1 and 5 to 9 at level 9 is dominated by the covered fill, which indexes the match interiors the search selects and cannot be produced ahead of the parse at all.

The order gate blocks an out-of-order writer even at zero volume. Insertion order is retention order in both families: the fast and dfast tables store blind newest-wins (`insert_at`'s single `TableHandle::put`), and the row form's cycling head carries the slot index so that "insertion order is position order, which is the retention a fixed-capacity row needs" (`row_insert` in `parse_row.rs`). A producer writing block k+1's point entries while the parse of block k still emits covered entries inverts the winner in every slot the two writes share, and they share heavily: 2^15 slots at level 1 and 16-slot rows at level 9, with 5.3 to 12.7M covered stores per encode against 2.9 to 10.4M plain ones, over a window that spans 6 blocks at level 1 and 32 at level 9. Disjoint per-block table regions are not the way out, because a batch-local table drops every cross-block candidate the density verdicts price.

Falsified at the price stage; no source changed and no A/B ran. Reopening needs a row whose parse-independent fill exceeds about 10 percent of the encode's cycles (0.4 to 2.5 measured here) together with a table whose slot does not retain by insertion order, since a shared table's bytes cannot survive a writer running ahead of the parse.

## Fast-tier hash and table geometry

### hash4 revivals

Four hash4 revivals were tried: a short-table side table at 2^13, a 16 KB distance cap, a single table at 2^14, and a rep0 fallback. All failed, with json at 4.18-4.93 and all worse. Table pollution from high-frequency 4-byte patterns is irreversible, and hash5 is settled.

### hash4 near-distance side table

A hash4 near-distance side table with an ml-at-least-6 gate, intended to cure pollution, cost 7 to 14% speed across the board with a flat ratio. The ml gate does cure the pollution, but the gains cannot cover the dual-table cost.

### Probing rep1 and rep2

Probing rep1 and rep2 as well raised the hit rate from 7.6% to 26%, but json, text and skewed ratios all worsened. Weak rep matches steal positions from longer hash matches, and libzstd-fast probing only rep0 is right, while a trailing rep2 probe also degrades slightly.

### rep0 threshold

Raising the rep0 threshold from 4 to 5 is neutral, because ml=4 rep matches are too few.

### HASH_LOG 17

HASH_LOG 17 grew json +0.6% but cost 8% speed, and the skewed ratio worsened.

### Tiered MIN_MATCH

A tiered `MIN_MATCH` that requires ml of at least 5 for large offsets had zero effect, because far ml=4 matches are rare anyway.

### Fastest window

A Fastest window below 448K or at 2 MB was measured. 256K and 384K are catastrophic, with text ratio moving from 301 to 7.88, and 2 MB is worse. Cutting the tile period is catastrophic, and 512K is workable but 0x70000 is more cache-friendly, with 768K later unlocking cross-tile matches.

### dfast window

A dfast window of 2 MB was re-evaluated and landed on 2026-09-12. The earlier -1.1% to -4% json speed loss did not reproduce under the u32-table matcher, and json now reads parity ratio at +4% speed with text at +11%. The original falsification was corpus-only, on 32 MiB with no large-binary shape and before `327bc99`, and the 100 MB ELF corpus showed the 1 MiB window itself cost 26-28% ratio there, with libzstd-3 at wlog 20 reproducing our old bytes within 0.03%. Check [matchers](../perf/matchers.md) before retesting windows on new shapes.

### Chain window of 4 MB

A chain window of 4 MB was a double loss on every shape, with skewed at 14 MiB/s. It finds farther but not longer, because the offset code-position loss exceeds the length gain, so window expansion must come with LDM. That conclusion holds for the 32 MiB corpus shape, and W21 at 2 MiB landed on 2026-09-12 as a different point on the trade, with dll -30% size and json.balanced -14.6% for -14% solo speed, once the corpus included large binaries. Window A/Bs are corpus-set-sensitive, so re-run both extremes before citing either direction.

### C's anchor-distance miss formula

Porting C's anchor-distance miss formula to fast and chain regressed across the board, with the skewed scan description about 80x slower. We use stride-1 dense insertion and newest-wins single-candidate tables, where per-byte probing overwrites good far entries with garbage, and the C formula's premises of a sparse table and a large hLog do not hold. It holds for dfast only, in `0b46f21`.

### Dual-anchor table insertion

Pure dual-anchor table insertion, libzstd fast's default, read json 5.71-5.90 and text 275-290. The ratio loss is severe, and dense insertion for 16-or-fewer matches must be kept.

### In-match insertion step

Raising the in-match insertion step from 1 to 2 moved the json ratio from 6.02 to 5.97, which is not worth it for json's 2% speed.

### Zero-slope probing

Zero-slope full-density probing, or a slope relaxed to `mc>>3`, collapses json, skewed and random. Insertion volume rises, which ages the 2^15 table faster, so far matches die, and the dynamic miss slope is essential.

### hLog16

hLog16, a 512 KB table from the 2^15 era, cost 8 to 14% speed with no ratio gain, because it is beyond L2 locality.

### Fastest hash_log sweep

The fastest-tier `hash_log` sweep of 13, 14 and 16 against the landed 2^15 was the last open knob. Each build was identical except for the `HASH_LOG` const, so the row, the initial allocation and the dense-body const-log instantiation moved together. At 2^14, json moved from 5,250,281 to 5,241,622, -0.16%, with solo cycles -5.6%, interleaved wall 602 to 637 MiB/s at x1.424 to 1.337, mt8 3727 to 3936, and small json +1 to +2%. Text grew from 108,512 to 110,863, +2.16%, with r 309.2 to 302.7, flipping the +0.09% zstd-1 parity to -2.03%, and dll100 grew from 48,815,803 to 50,962,327, +4.41%. At 2^13, json read -0.35% at cycles -8.7%, wall 662 at x1.297, and mt8 +9.1%, text +5.99% and dll100 +6.85%. At 2^16, text read -1.06% and dll100 -2.40%, json +0.07%, but json cycles rose +6.5%, dll100 +7.0%, wall -6.1% and mt8 -5.0%.

The size axis is a monotone json-speed to far-match-ratio dial. The smaller table's newest-wins proximity bias wins json's near-field repeats outright, denser and faster, while text's unique tiles and dll's far twins die to overwrites. The gain and loss split is not gateable by parse statistics, since json and dll sit in the same dense band and only text's alphabet separates through the covered-fill gate's separator. The size axis vetoes every alternative point, because dll100's +4.41% is 10 times the dual-anchor precedent's rejected +0.46%. 2^15 is the ratio-chosen optimum and the 1.5x per-event instruction volume is its price. This falsifies the unconditional form only: the sweep's json half landed on 2026-10-30 as the gated dense-geometry instantiation behind the covered-symbol bar, with the row and every plain-body byte staying at 2^15, see [matchers](../perf/matchers.md).

### Level-1 real-text geometry sweep

The census left the real shapes' geometry untested: the recorded `hash_log` sweep ran the corpus and dll shapes, and no insertion-density or probe-arrangement sweep had ever run on textreal or jsonreal. Eleven one-knob builds at level 1 measured exact bytes and solo wall on all four shapes, each build identical except the named edit. Sizes are the `prof enc 1 3` xor field, which is the output size at an odd iteration count and matches `ratio` cell for cell; wall is the best of three 3-iteration loops over the 32 MiB input at 1 thread, and the base binary was re-read mid-sweep with every cell inside 0.4 percent. Every point took a full rebuild, so the bodies carry the per-build register-roll noise. The table's first number per cell is bytes, then the level-1 bulk-st Δ against zstd-1 in the `ratio` convention (positive = denser), then solo MiB/s.

| Point | jsonreal | textreal | json | text |
|---|---:|---:|---:|---:|
| landed (H15, `1 + (miss >> 2)`, two-position pair, p1 prefetch, seed probe) | 4,224,162 +0.70% 851 | 13,561,072 +0.93% 248 | 5,232,221 +5.03% 666 | 108,509 +0.10% 12194 |
| `HASH_LOG` 13 | 4,597,431 -7.48% 853 | 14,960,290 -8.51% 297 | 5,231,929 +5.03% 662 | 115,002 -5.56% 12037 |
| `HASH_LOG` 14 | 4,356,868 -2.37% 851 | 14,210,058 -3.67% 269 | 5,232,103 +5.03% 663 | 110,860 -2.03% 12097 |
| `HASH_LOG` 16 | 4,161,364 +2.22% 824 | 13,005,255 +5.25% 231 | 5,232,287 +5.02% 665 | 107,357 +1.17% 12086 |
| `HASH_LOG` 17 | 4,135,247 +2.86% 805 | 12,660,675 +8.11% 219 | 5,232,305 +5.02% 667 | 106,924 +1.58% 12027 |
| miss ramp shift 1 | 4,314,985 -1.42% 904 | 14,463,917 -5.37% 279 | 5,273,529 +4.20% 681 | 115,054 -5.60% 12061 |
| miss ramp shift 3 | 4,136,365 +2.84% 816 | 13,047,222 +4.91% 230 | 5,238,501 +4.90% 645 | 105,853 +2.61% 11862 |
| base step 2 | 4,260,092 -0.15% 885 | 14,122,753 -3.08% 271 | 5,280,121 +4.07% 683 | 112,240 -3.23% 12358 |
| one scan insert per pair | 4,270,102 -0.38% 850 | 13,719,927 -0.23% 246 | 5,266,574 +4.34% 654 | 110,185 -1.43% 12187 |
| single-position pair | 4,197,220 +1.34% 824 | 13,386,307 +2.25% 228 | 5,536,835 -0.75% 637 | 107,037 +1.47% 11574 |
| seed probe off | 4,224,162 +0.70% 833 | 13,561,072 +0.93% 241 | 5,232,221 +5.03% 663 | 108,509 +0.10% 12054 |
| p1 prefetch off | 4,225,095 +0.68% 858 | 13,560,857 +0.94% 248 | 5,234,124 +4.99% 668 | 108,358 +0.24% 12018 |

The dial is one-dimensional and every wall-positive point spends ratio far past the level-1 verdicts. The real cells stand at +0.70 percent jsonreal and +0.93 percent textreal, under one point of headroom against zstd-1, while the wall points spend 0.85 to 8.8 points: `HASH_LOG` 13 and 14 buy textreal 19.8 and 8.5 percent wall at -8.5 and -3.7, the wider miss ramps buy 12.5 and 9.3 percent at -5.4 and -3.1, and the base-step-2 point is the closest to the bars at jsonreal +4.0 percent wall for -0.15 percent, still outside the +0.70-point verdict and moving the core json cell +0.92 percent that the 120-cell geo-mean keys on. The frontier's slope is about 2 bytes per wall point on textreal (`base step 2` spends 4.14 bytes for 9.27 wall) and about 4.4 on jsonreal, so no point on the same dial reaches 2 percent wall inside the verdict. The size-positive side is the same dial inverted: `HASH_LOG` 16 and 17 and ramp shift 3 read -1.5 to -6.6 percent on the real cells only by giving back 3.2 to 11.7 percent wall, and they too move nothing free. The hash log reads flat on the core json cell because its dense body is pinned at the 2^13 instantiation, so the same-session json column isolates the step and arrangement axes.

The probe arrangement is exhausted as a lever. The single-position pair reads textreal -8.1 percent wall at -1.3 percent bytes and json +5.8 percent bytes, so the two-position pipeline is load-bearing and its removal is not a size-neutral restructuring. Deferring the second position's hash, entry and insert past the first position's rep and seed probes is byte-neutral (+0.04 percent json, -0.00 percent textreal) and wall-neutral, so the p1 prefetch is not where the real cells' per-position time sits. The seed probe is byte-identical and read 2.1 and 2.8 percent slower in the first build and 0.7 and 2.4 in a second, inside the re-roll band rather than a cost to remove. Halving the scan inserts to one per pair while keeping both probes reads +1.1 to +1.5 percent bytes at flat-to-negative wall, so the pair's second insert pays for itself. All four probe-arrangement and insert-density points leave the real cells' 3.1 to 3.4x per-position census body intact, which is the price of the landed grid rather than of an untested arrangement.

Verdict: item 53 closes as a floor. The reopening condition is a geometry whose wall gain clears 2 percent on textreal or jsonreal inside the level-1 verdicts (0.93 and 0.70 points of zstd-1), or a mechanism that decouples probe density from the far-match ratio, because the same-knob frontier cannot reach the bar from either side. The MT controls, the dump ladders and the locked A/B were not run: no point cleared the bars to land.

### Full u64 hashing

Full u64 hashing without 40-bit truncation wins json both ways but costs text 7% ratio. The 40-bit mask keeps mathematical equivalence, and global ratio takes priority.

### u32 table entries at Fastest

Changing table entries from u64 to u32 at Fastest 2^15 with a 2-bit epoch scheme gave identical output at +0.09% instructions. Entry width is not a lever while the table lives in L2, which contrasts with Balanced's 16 MiB working set, where u32 is a big win in `327bc99`.

## Balanced row substitution calibration

### RowLog 5 at 31 attempts for the balanced row twin

The balanced storage swap's frontier sweep tried the L10 geometry as the row twin, `row(22, 5, W26, 31 attempts)` with LDM at the W24 search domain, against the landed `row(21, 4, W26, 15)`. The wider row bought size on every column, text 88,608 against 89,436 bytes and dll100 19,380,181 against 19,518,759, but read dll100 at 71 MiB/s against the landed twin's 134 and the chain's 114, x1.82 against libzstd. Dll's candidates sit dense in their rows, so 31 verifies per position are pure scan volume, and the twin's density on that shape is carried by the LDM far classes the attempts never touch. Text's +0.9% from the wider row is redundant behind the cold-start head, which lands the text frame byte-identical to the chain's at either geometry. The dll class refuses the trade; the record is the swap's landing evidence, not a general rowLog verdict, and reopens only if the dll class's density bar moves.

### Whole-strategy lighter-row Pareto

R129 measured the balanced row against the existing chain, dfast and level-8 row configurations at API level 9 on jsonreal, textreal, synthetic json and synthetic text. All sizes below are exact bytes from release builds; libzstd 1.6.0 is the same-session level-9 reference. The dfast and level-8 substitutions temporarily replaced `params_for_level(9)` with the shipped `LEVEL_PARAMS[3]` and `LEVEL_PARAMS[8]` rows and were reverted after the measurements. The chain arm used the existing `ZSTDX_CFG_DUMP_ST_CHAIN` probe latch in the same `cfg_dump` binary as the shipped row.

| Cell | dfast L3 configuration | level-8 row configuration | balanced chain | shipped balanced | libzstd-9 bar |
|---|---:|---:|---:|---:|---:|
| jsonreal | 3,684,504 (+17.355%) | 3,265,813 (+4.019%) | 3,137,948 (-0.053%) | 2,828,334 | 3,139,622 |
| textreal | 11,896,929 (+13.924%) | 10,647,379 (+1.959%) | 10,687,816 (+2.346%) | 10,379,907 | 10,442,826 |
| json | 6,336,103 (+12.356%) | 4,643,376 (-17.661%) | 4,661,008 | 4,661,008 | 5,639,335 |
| text | 100,755 (+13.625%) | 89,474 (+0.903%) | 87,231 | 87,231 | 88,673 |

The parenthesized deltas are against libzstd. Dfast fails the every-armed-cell density bar on all four shapes. The level-8 row fails it on jsonreal, textreal and synthetic text; its synthetic json point is denser than the chain but loses 43.96% speed in a separate six-round position-alternating A/B (86.84 against 154.96 MiB/s median). Chain fails the bar on textreal and gives up 10.947% of output size on jsonreal to retain only a 0.053% byte lead over libzstd.

Chain speed used six position-alternating rounds per arm under the exclusive benchmark lock, with two, two, four and 32 encodes per process on jsonreal, textreal, json and text respectively. Throughput is derived from median elapsed time, and the delta is chain against the shipped configuration:

| Cell | shipped MiB/s | chain MiB/s | chain speed delta |
|---|---:|---:|---:|
| jsonreal | 200.94 | 196.02 | -2.45% |
| textreal | 56.66 | 45.55 | -19.61% |
| json | 156.00 | 155.15 | -0.55% |
| text | 1726.81 | 1404.66 | -18.66% |

Synthetic json already selects the chain, so its two arms are the same configuration and the residual is noise. Synthetic text reproduces the chain's identical bytes at a large speed loss. No lighter point buys speed while keeping every armed cell denser than libzstd; chain is slower on every real cell, and dfast and the level-8 row are density-vetoed. The Pareto therefore leaves the shipped frame-head verdict unchanged. No selection code landed, MT and stream behavior were not modified, and the landing-only ladders and suites were not run.

## Row matcher geometry tuning

### The head-table log on the lower rows (R137)

The R137 sweep that landed one head log down on rows 10-12 measured the same knob on rows 5-8 and on the fast rows 1-2, and every one of those cells pays more size than the wall it buys. Same-binary interleaved A/B through the round's `ZSTDX_ROW_HASH` override, 32 MiB payloads, `--parallel 1`, three rounds a side, and speed is the pair's `stock_x / knob_x - 1`:

<!-- prettier-ignore -->
| cell | stock H | knob H | stock x | knob x | speed | size delta |
|---|---|---:|---:|---:|---:|---:|
| json.l5 | 19 | 18 | 1.283 | 1.238 | +3.6% | -0.047% |
| json.l6 | 19 | 18 | 1.270 | 1.176 | +8.0% | -0.058% |
| json.l7 | 20 | 19 | 1.287 | 1.213 | +6.1% | +0.014% |
| json.l8 | 20 | 18 | 1.224 | 1.077 | +13.6% | -0.095% |
| text.l5 | 19 | 18 | 1.113 | 1.103 | +0.9% | +1.51% |
| text.l6 | 19 | 18 | 1.190 | 1.174 | +1.4% | +1.88% |
| text.l7 | 20 | 19 | 1.216 | 1.164 | +4.5% | +1.04% |
| text.l8 | 20 | 19 | 1.225 | 1.174 | +4.3% | +1.00% |
| text.l1 | 15 | 14 | 1.474 | 1.420 | +3.8% | +4.39% |
| text.l2 | 16 | 15 | 1.307 | 1.244 | +5.1% | +3.07% |

Rows 5-8 keep their libzstd logs. Their json column's win comes from the reduced candidate retention, which text pays a percent of size for, and one level row serves both shapes. The fast rows are the same story at three to four percent, which is why libzstd runs H14 at L1 against this tree's H15. Two rescue forms failed. Raising the attempts back up on the smaller table (H19 with 32 attempts at text.l7) re-buys nothing: x1.210 to 1.171 at +1.04% size, the bare knob's own size cost. Widening the row one step with the head log down keeps text at +0.82% and +3.40% size (rowLog 5 at H19 and H18). A narrow-head verdict of the attempts diet's form could carry a per-class head log; that verdict's bar is a per-frame class decision rather than a level row, and it landed at rows 5-8 two steps down (see [perf/matchers.md](../perf/matchers.md)).

### The lazy family and the attempts on rows 5-8 (R137)

The same sweep priced the other three knobs on rows 5-8. A greedy parse (lazy 0) moves text.l7 x1.207 to 0.785 and json.l7 1.293 to 0.962 at +4.4% and +12.8% size. A lazy2 parse (lazy 2) moves text 1.212 to 1.578 and json 1.297 to 1.462 at -1.4% and -4.4%. Halving text.l7's attempts to 8 moves it 1.205 to 1.071 at +1.73% size, `min_match` 6 moves it 1.206 to 1.235 at +1.36% size, and `min_match` 4 is byte-identical because the five-byte hash never accepts a four-byte match there. The band's parameters sit at a ratio optimum whose exchange rate is about 8 percent of wall per percent of size, so no knob on rows 5-8 clears an iso-size bar.

## Row matcher attempts tuning

### Per-block adaptive attempts budgets

Per-block adaptive attempts budgets, the R79 novel-direction track, asked whether the row band's per-search candidate budget could follow live per-block feedback instead of the attempts diet's per-frame constant. The offline bound came first, through a temporary bench-crate instrumentation of the row search, removed with the round: per block it recorded wall and emitted bytes plus the search count, the attempts-consumed fraction, the hit rate and the winner-rank histogram, while a runtime multiplier swept the resolved budget from 25 to 200 percent inside one interleaved process. The cells covered json, text, dll32 and dll100 at rows 5, 7, 10 and 11 plus the balanced row twin, bulk single-thread, three to five rounds per multiplier.

The headroom is real. An oracle that picks each block's budget from the measured per-block time and size, under a Lagrangian weight holding the frame at the stock size, saves time out of sample, with the schedule fitted on half the rounds and judged on the other half: json 3.3-4.0% at l7 and l10 and 8.8-9.9% at l11, dll32 2.9-3.0% at l7, 3.5-4.8% at the twin and 14.5% at l11, dll100 1.5-1.8% at l7, 3.4-5.6% at the twin and 9.8-10.8% at l11. The per-block cut exchange rate, nanoseconds of parse saved per byte paid, is a stable block property at 0.86-1.00 cross-half correlation on those cells, so the oracle gains are signal. Text is attempts-insensitive: the twin's frame is byte-identical from 7 to 22 attempts, and the band's rows pay size for cuts that save no per-block time.

Every observable statistic fails to predict the profitable budget. The exchange rate correlates at 0.01-0.41 with the search count, the attempts-consumed fraction, the hit and found rates, the mean winner rank, the deep-winner share past rank 3 and the top-two share, measured on the same block and at lag one. The correlation peaks where the headroom is smallest, 0.34-0.41 on json l5 and l7 against a 0.7-3.6% oracle cap, and collapses on the dll cells that carry 10-14.5%, under 0.28 at l7 and under 0.12 at l11 and the twin. A six-feature linear model reads out-of-sample R2 of 0.001-0.074 on dll and 0.130-0.146 on json l5 and l7. Position in frame stays under 0.14. The stats are themselves stationary on json at 0.89-1.00 lag-one autocorrelation and wander on dll at 0.11-0.40, so neither regime hides a usable signal. A threshold policy mapping the previous block's consumed fraction to a budget, fitted on one half at the iso-size weight, gains about 0.1% judged on the other half, and every variant that moved time paid size past the iso-size line.

The mechanism reading closes the direction. Search volume predicts the cut's time saving at 0.81-0.91 and its size price at 0.67-0.84 on dll, so the blocks that would save more are the same blocks that pay more, and the rate between them is idiosyncratic. Whether a block's best match sits past the cut depth is a content accident, knowable only by running the search the budget exists to bound. A second parse to learn it is the reach-probe class and costs more than the 3-15% it could harvest. The static half of the sweep agrees: on every cell the stock budget is the best uniform multiplier at iso-size beyond measurement noise, so the landed per-frame diet's calibration stands. Reopening needs a content screen that predicts deep winners, the same class as the falsified parse-statistic gates for dense mode.

### The row matcher's hash cache

The R103 probe of proposal 10, the C `hashCache` port in the trailing-compute form — an 8-slot u32 cache beside the scan, the search reading its slot at a strictly-sequential frontier with one trailing compute of the position eight ahead whose row prefetch rides the store, the covered fill consuming the cache per filled position so the frontier crosses emissions, refills at segment tops and behind streak jumps, and the stepped miss stretches hashing inline (C's lazy-skipping exemption) — closed the row before any lever build. The build was the faithful form and byte-identical by construction: the hash is a pure function of the window bytes, and every slot holds a `row_hash_at` value for exactly its position under the frontier discipline. The probe build, revert and this record are the whole residue; no code landed.

The instruction cut inverted. gungraun Ir on the 1 MiB json slices read l5 74,693,716 to 89,703,209, +20.09 percent, l7 115,210,047 to 129,007,735, +11.98 percent, and l11 286,707,242 to 300,835,177, +4.93 percent, with L1 loads +25.0, +15.3 and +6.5 percent and total read+write +24.7, +15.2 and +6.5 percent. The per-instantiation attribution reads mechanism, not placement: `start_matching_row::<4,false,false>`, the l5 greedy row, moved 30.03M to 40.49M instructions, +34.8 percent, its data reads 4.82M to 9.01M and its data writes 3.01M to 4.92M — the slot round-trip and the frontier bookkeeping, with the pointer-arith helpers newly in the top rows. The arithmetic kills the proposal's own pricing at its root: this tree's row hash is a three-instruction load-mul-shift, `row_hash_at`, so the cached form pays a slot load, a slot store, the frontier compare and update, and the per-consume row prefetch — four to five uops — to replace a multiply chain that costs three, and the covered fill's positions, the mass of matched bytes, pay that bookkeeping per position where the inline form pays the hash alone. Only the scan's pre1 elimination is a saving, and it is smaller than the bookkeeping it rides on. C's structure pays there because `ZSTD_hashPtrSalted`'s salted chain is dearer and C's update path re-derives the hash per inserted position; this tree's fill already hashes once per position.

The design is also self-trapping: the covered fill must consume the cache for the frontier to cross emissions without a per-emission refill, and that consumption pushes the slots through `&mut` into the emit path, so the array never SROAs into registers and every access is a memory round-trip. A scan-only cache without the fill-side consumption pays a refill of eight hashes per emission instead, worse on the match-dense target cells, so both hostings of the lever lose on instructions.

Wall confirmed nothing for the lever. The locked interleaved matrix at a 1000 ms per-cell budget, json l5, l7, l11 and l12, read the cache build at x1.342, 1.303, 1.189 and 1.187 (n 7, 4, 3, 3) against the same-session base at x1.329, 1.334, 1.174 and 1.189: l5 +1.0 percent slower, l7 -2.3, l11 +1.3, l12 flat, a mixed placement-lottery band, not the 2 to 5 percent honest-band gain the proposal asked of a lever. The kill stands on the inverted Ir, the probe's registered primary. Dead: no hosting of an 8-slot memory cache pays against a three-instruction hash; reopening needs a dearer row hash or a register-resident frontier, neither offered by the current geometry.

### The dedicated tag row and the wide-SIMD mask scan

The R124 probe of the R121 map's proposal 18, the dedicated tag row for the row matcher's packed entries, closed the row on its registered primary before any lever build, per the proposal's own two-arm recipe. Both arms were built and measured; the probe builds, revert and this record are the whole residue; no code landed.

Arm one was the faithful tag row, the diet form: the entry keeps the 24-bit biased position and the tag moves to a parallel one-byte-per-entry stripe, indexed exactly like the entry table and written with the entry at every insert, cleared, truncated and restored in lockstep with it, the mask scan a `pcmpeqb`+`pmovmask_epi8` byte broadcast over 16 stripe bytes per chunk. The position field kept the 24-bit wrap so the candidate set is unchanged at the wrap edges too — the u32 origin-carrying extension the map names as proposal 19's precondition is a separate, bytes-moving row of its own and cannot change this instruction story: its entry store is one AND cheaper per insert and its search reads are identical. The byte gates all passed before the Ir read: the all-levels bulk and stream dumps (210 frames) and the bulk-mt4 dump diff-empty, `emitframe` at row levels 5, 7, 10 and 12 over json, text, skewed, jsonreal, textreal and dll32 single-threaded plus json and text at mt4 byte-identical, and the debug suite green at 586 tests. gungraun Ir then inverted the map's ledger on the target cells: the 8 MiB balanced twin cells read jsonreal.l9 764,682,084 to 785,034,766 instructions, +2.66 percent, textreal.l9 2,331,815,098 to 2,334,756,299, +0.13 percent, and dll100.l9 599,520,598 to 593,085,811, -1.07 percent; the always-row band read l5 json 72,590,896 to 75,452,047, +3.94 percent, l5 text 38,083,050 to 39,424,464, +3.52, and l7 json 108,825,734 to 110,542,097, +1.58, against l11 and l12 json 258,213,293 to 245,504,401, -4.92, with the chain and fastest controls flat within 0.001 percent. The mechanism is the store-side giveback the map priced at a third of the saving, bought on the insert-heavy shapes at three inserts per search: the stripe adds one store and one live pointer through the scan, fill and covered-fill loops — the register famine the u32-resolve family already recorded — and at rowLog 4 the mask saving itself is one chunk against the packed form's four, too small to fund the second-line store. The map's own arithmetic carries the tell: the -330M mask scan and +110M giveback are per-frame totals whose ratio inverts per cell as soon as the insert volume is three times the search volume, which is what the real shapes' covered fills are.

Arm two was the wide-SIMD mask variant on the packed single line: a 64-byte row load, one `vpsrld`, one `vpcmpeqd` k-register compare per sixteen entries against the SSE2 chain's five uops per four, behind the shared SIMD clamp with the tier check cached once per process. Two findings close it. First, a tooling caveat that future wide-kernel probes must know: valgrind 3.27.1's CPUID emulation hides `avx512f` from the guest, so gungraun measured only the never-taken dispatch — a +1.3 to +2.0 percent Ir cost on every row cell, l5 json +1.31, l7 json +1.67, l11/l12 json +1.98, the twin cells +1.30 to +2.04 — the tier check plus the search body's re-roll around the new branch; gungraun cannot see an AVX-512 kernel at all. Second, the real-hardware read: perf stat instruction counts on solo `prof enc` loops, four iterations per cell, read textreal.l9 35.200G to 35.245G, +0.13 percent, jsonreal.l9 9.635G to 9.641G, +0.06, dll100.l9 42.008G to 41.731G, -0.66, json l7 15.82G to 15.69G, -0.81, json l11 40.61G to 39.66G, -2.33, with the json l9 chain control inside the ±0.2 percent noise band at -0.15. The two target twin cells sit at the noise band's center, no cut at all: a `target_feature` kernel cannot inline into the feature-less search body, so every search pays the argument setup, call and clobber beside the tier check, and against rowLog 4's one-chunk mask saving the twin's insert-heavy scan nets the pair to zero — the same famine boundary the asm-island probe recorded for the fast scan. The row band's cut is real but its center is the wide rows, not the twin.

The residue worth keeping is the split by row width: both arms cut the rowLog 5 and 6 rows, l11 and l12 json reading -2.33 percent on real hardware and -4.92 under gungraun, where the SSE2 chain spans eight to sixteen chunk iterations and the per-sixteen-entries economy dominates the per-search dispatch overhead and the second-line store. The rowLog 4 half of the band — rows 5-8 and the balanced twin, the map's own target cells — pays the tag row outright and nets the wide mask to zero. Dead: reopening needs a hosting that serves rowLog 5 and 6 without a per-search call and without a second live table pointer — a scan-entry-level feature dispatch with the whole search body compiled per tier, the decode X2 pattern, behind its own probe — and a target-cell set that includes the wide rows rather than the rowLog 4 twin. Proposal 19's precondition, the u32 origin-carrying entries, stays unsatisfied; it was never priced standalone and stays its own row.

### Extra tag bits in the row heads

The R129 candidate kept the packed 24-bit position and original eight tag bits, widened each rowLog-4 insertion head from one byte to a u32, and stored one newly exposed hash bit per slot in that head word. This avoided the dedicated tag row's second pointer and insert store. Upfront filtering is not byte-identical: the five-byte-hash row can accept a four-byte collision, so the extra bit may differ on a selected match. The measured form therefore skipped an extra-bit mismatch only after a four-byte incumbent existed, when any improving match must share all five hash bytes. Shrinking the position field to fund a wider inline tag is also closed for the balanced twin: its 16 MiB reach already equals the 24-bit position period.

Fresh whole-frame attribution on textreal.l9 read 8,762,870,944 Ir, with the row search closure and caller at 5,132,978,891 plus 2,745,423,259, 89.90 percent, so the registered 3 percent whole-cell threshold was 262.9M Ir. The corrected probe was byte-identical on textreal, jsonreal, text and json ST, but whole-frame Ir rose to 12,136,864,216 on textreal, +38.50 percent, and from 2,395,598,236 to 3,270,896,575 on jsonreal, +36.54 percent. Six locked, position-balanced interleaved rounds at two iterations per process read textreal 57 to 45 MiB/s, -21.05 percent, jsonreal 197 to 158, -19.80, synthetic text 1486.5 to 1412.5, -4.98, and the chain-selected json control 141.5 to 142.0, +0.35. The per-candidate mismatch bookkeeping and widened head-state traffic cost more than the post-incumbent verifies they remove. The probe was reverted; this layout family is closed without a candidate census showing that the skips can move to collection without dropping four-byte collision matches.

### Row candidate census and collection filters

The follow-up probe instrumented the stock row and chain searches over one full 32 MiB bulk-ST level-9 encode of textreal and jsonreal, then reverted the instrumentation without building a lever. It counted the candidates admitted by the existing tag mask, the verifies before and after the first incumbent, the actual extend lengths, and the candidates an extra hash bit or an initial four/five-byte screen could reject. The traffic census is:

| Full-frame event | textreal.l9 | jsonreal.l9 |
|---|---:|---:|
| row searches | 10,594,411 | 2,498,084 |
| tag-mask hits | 110,943,567 | 21,908,384 |
| collected candidates | 107,487,652 | 20,954,288 |
| empty / out-of-window rejects | 16,497 / 0 | 14,398 / 0 |
| row inserts (head read-modify-writes) | 35,406,962 | 24,064,746 |
| pre-incumbent verifies / extends | 9,497,938 / 9,376,356 | 1,984,604 / 1,899,868 |
| post-incumbent verifies | 97,988,366 | 18,965,709 |
| post-incumbent extends / improvements | 5,212,026 / 5,178,217 | 996,138 / 972,039 |
| chain searches / link steps / linked inserts | 0 / 0 / 0 | 0 / 0 / 0 |

The post-incumbent extend lengths were 210, 1,818,838, 2,950,951, 355,394, 79,095 and 7,538 on textreal in the at-most-4, 5-7, 8-15, 16-31, 32-63 and 64-plus buckets; jsonreal read 498, 116,639, 243,726, 218,537, 352,865 and 63,873. Only 5.32 and 5.25 percent of post-incumbent verifies reach an extend, but 99.35 and 97.58 percent of those extends improve the incumbent. The beat check is therefore load-bearing: eager whole-scan verification would multiply extends by 18.8 and 19.0 times.

The filter census kills both collection screens. The extra hash bit differs on zero pre-incumbent beat-pass candidates on textreal and four on jsonreal; all four jsonreal cases are selected four-byte matches, so upfront filtering is not byte-identical. After a four-byte incumbent, the bit could skip only 90 of textreal's 5,212,026 extends (0.0017 percent), with five matched bytes across them, and 287 of jsonreal's 996,138 (0.0288 percent), with zero matched bytes. An initial byte screen has no useful selectivity either: 107,107,285 of textreal's 107,487,652 collected candidates already match four bytes (99.646 percent), and 107,107,257 of those also match byte five. Only 258,771 post-incumbent candidates differ in the first four bytes; 210 reach an extend and their lengths total seven bytes. Jsonreal reads 20,652,199 four-byte passes (98.558 percent), 20,652,189 five-byte passes, 217,308 post-incumbent four-byte mismatches and 498 extends totaling two bytes.

A layout-only candidate also fails the whole-cell price. Completely deleting the candidate array's one store and one reload per collected candidate removes at most 214,975,304 dynamic instructions on textreal, 2.453 percent of the 8,762,870,944-Ir cell against the 262.9M gate; jsonreal's ceiling is 41,908,576, 1.749 percent. A pipelined ring retains equivalent traffic and adds cursor bookkeeping, while deleting the collection pass and verifying inline is the dependent-load form already measured at json.l7 x2.0 in `row_search`'s layout record. With no chain traffic on either target, no chain-side residue offers a replacement. The registered collection filters and whole-scan layouts consequently have no candidate above 3 percent; no lever build, byte ladders, timing A/B or landing suites followed.

## Chain and lazy walks

### lazySkipping port

A full lazySkipping port for chain was flat over 11 interleaved rounds, with skewed +3.1% and text -0.7%. The C mechanism's two levers of dense to sparse insertion and slow to fast stepping are already spent in our design, so miss-segment strategy directions are closed.

### Lazy-walk cheapening

Four lazy-walk cheapening variants were tried: depth-1-only margins, a cap of 4 steps, skipping the second-chance search after an empty probe, and a rep probe when the incumbent is already a rep. Depth 1 collapses the ratio, with json 6.55 to 6.18 and text back to 361.5, while the cap and empty skip change nothing or trade 0.05 ratio for 2.5% speed, and the rep-versus-rep probe never alters selection, with byte-identical output without it. The alternating depth-1 and depth-2 margin structure is the gain. The walk is not deep, and the two-searches-per-failure baseline costs the about 30% json instructions.

### Lazy walk pre-reads

Post-walk issue of the lazy walk's pre-reads, gated on the walk actually running so long matches waste nothing, moved dll from +4.5% to +0.5%, json from +2% to -2%, and text not at all. The head loads must issue before the incumbent walk, because after its loop they decode behind the walk's poorly predicted exit branch and the shadow evaporates. Out-of-order overlap does not rescue bad issue placement across a data-dependent loop exit.

### Dual lazy pre-read

A dual pre-read for the lazy walk, covering pos+1 and pos+2 for the depth-0 rep probe's advance, cost dll +4.5% and json +2% but text -2.5% wall reproducibly. The scan body's added straight-line code alone re-rolls text's layout badly, and gating the pre-reads off on long matches did not recover text, only removing the code did. Halving to a single pre-read returned text to +1.4%, because adding code to a hot loop is never free, executed or not.

### Chain-scan spill relief

Chain-scan spill relief through a seeded and steady split removed `seed_offset`, `seed_hits`, `seed_budget` and `rep_pending` live values so the walk's stack-operand parameters could win registers. The split landed on 2026-09-13 with balanced Ir json/text/skewed at -0.38/-0.78/-0.44% and wall flat on every shape, at json 86-88 and dll100 106-107. The four live values were not the spill driver. Cycles and L1-miss samples concentrate in the same two steady walk copies, at 82% and 93% on json 32 MiB, at about 66 cycles per step, which is one serialized L3-class load. The walk is a latency-bound chain-link chase over a 4 MiB chain table and 1-2 MiB candidate distances, and the per-step stack operands hide under the load latency. After inlining, the instruction profile is flat with a maximum of 2.5%, so Ir-side edits to this loop no longer convert to wall. The split stays for structure and deterministic Ir, but further register-budget work on the chain loop should not be expected to move wall.

### Chain miss-step grid

Moving the chain miss-step to libzstd's slow grid of `1 + miss>>8` with kSearchStrength moved text.balanced from -2.78% to -2.12%, +0.66 points all in the cold-start tile, but json fell from 90 to 76 MiB/s and skewed from 2094 to 19 MiB/s. Dense probing implies dense insertion because every probed position inserts, and dense insertion over skewed's literal half dies on the 12 MiB head and chain random-store floor at about 2 stores per byte, the same floor as the fast-tier insertion falsification. The chain tier's sparse speed is the skip, and the fast tier's `>>2` ramp is load-bearing here too.

### Dense back-fill of miss gaps

Dense back-fill insertion of chain miss-skip gaps followed libzstd's insertAndFindFirstIndex model, with sparse probing, dense insertion and the `>>2` ramp kept. It moved text from -2.78% to -2.42%, +0.36 points, but skewed fell from 2094 to 80 MiB/s. The back-fill pays the store floor per skipped byte, and the ratio gain is smaller than the probing-side variant, because insertion without probing only lets later probes find the skipped content while the reference matches start at the skipped positions.

### Cold-gated miss-step variants

Cold-gated variants of the same change froze miss-step growth when the head slot is empty, expecting cold tables to probe at one-load price, in branchy and branchless forms. text moved from -2.78% to -2.12% and json stayed flat at 89, but skewed fell from 2094 to 1309 MiB/s. The empty-slot signal does not separate a cold table from a sparse table, because under sparse probing skewed's literal-run 5-grams are mostly novel in the table, so the freeze keeps the step at 1 and every literal byte is probed and inserted again. No cheap discriminator between cold-start misses and garbage misses was found inside the scan loop.

### insert_covered guard removal

Removing the `insert_covered` parity guard in counted forms used a plain `for k in 0..count` and a hand-unrolled `while k + 2 <= count` with `start + k` addressing. The plain counted form cost +3.3% Ir on json and text, with LLVM keeping it rolled and paying full loop overhead per insert. The hand-unrolled form cost +4.3% through per-iteration u64 re-derivation of the absolute position. The mod-2 unroll with its mispredicting parity guard was already the cheap form, and the landed peel-then-pairs variant is the only shape that keeps the 2x unroll without the guard at about flat Ir.

## DUBT and optimal parser

### Ring-resident key fingerprints in the descent

Storing the first u64 of each node's suffix bytes beside the two child links, written at fill and insert time, and comparing the query's first word against the ring-resident key ahead of `count_from`, resolves a mismatching step's count result and ordering byte from the key xor without touching the window line. A standalone replay of the `ZSTDX_DESCENT_CAPTURE` streams for skewed and json at L13 (2.6M records each, ring C22 at 4M positions, tree domain W22, nb_compares 16, min_match 4) reproduced every record and the final heads and ring byte-exactly for five variants: stock at 8 B per position, pad16 and pad12 holding the wider ring layouts with the key slot never read, and key8 and key4 with a u64 and a u32 key. On skewed the u64 key resolves 94.5% of the 5,699,609 descent steps per pass, and on json 21.3% of 13,798,175, because 17-byte-average compares run past any key width. Fifteen position-alternating rounds pinned to one core read as tsc deltas against stock on skewed/json: pad16 +19.2/+15.4%, key8 +20.6/+16.9%, key4 +19.6/+11.3%, pad12 +10.8/+7.0%, with cycles at +16.7/+12.1%, +18.2/+13.6%, +18.7/+9.7% and +9.6/+5.2%.

The pad variants decompose the loss. Widening the ring from 8 to 16 B per position without any key logic costs +19.2% tsc on skewed, and the u64 key adds 1.4 points on top; the 12-byte ring alone costs +10.8% and the u32 key adds 8.8 points, since a 4-byte key resolves fewer steps while paying the same key load and the counts still run on fall-through. On skewed the u64 form removes 13.3% of instructions and 12.3% of L1d misses per pass, with L1d misses per descent event falling from 107.5 to 97.2 and dTLB misses from 2.06 to 1.53, while cycles per event rise from 334 to 395. The removed window line covers the recently filled 4 MiB tree-domain span, stays L1/L3-resident and issues in parallel with the next step, so its removal converts to nothing, while the key load, xor and byte-shift chain sits after the ring line's arrival and the ring line is what the descent serializes on. Growing the ring from 32 MiB to 64 MiB cools exactly that line and every step pays the difference, with the 12-byte form at 48 MiB between them. The ring footprint at C22 is 32 MiB at 8 B per position, plus one extra store per fill position and one per descent-inserted position because `fill_to` is exclusive of the searched position and the descent writes its own key. The walk's remaining miss stream is the ring line itself at one line per step; shifting window-line reads from visit time to insert time leaves it untouched, and any key-resident form grows it. The 10% per-event cycle bar is missed in the wrong direction everywhere, the best cell of the class being key4 on json at +11.3% tsc slower than stock, and the direction is closed for both key widths.

### Armed-dll residue hypotheses

Three hypotheses for the dll100 fastest w8 gap in 2026-09-26 were all falsified on counters, `seq_dump` and perf stat, with no variant build needed: more segments, probes or emits than libzstd's `ZSTD_compressBlock_fast` and `ZSTD_ldm`, the armed path's own machinery, and table or window miss traffic. On dll32 armed l1, positions probed read ours about 2.66M against C's 2.77M, and sequences decoded through the hook read ours 549,287 at an average ml of 51.6 against C's 567,316 at 49.9, so ours is 0.31% denser at fewer events. The armed machinery is cold per encode, with clamp-at-split 160, coverage drops 0 and invalid wholesale candidates 0. L1 misses read ours 9.8M against C's 18.3M per run, while whole-process callgrind Ir read 634.7M against 589.7M, 1.08x, with the ST wall at 1.53x from 787 against 1204 MiB/s.

The gap is per-event Ir of about 98 against 71 per probed position, and cycles per Ir inside the fast scan loop. That is the known register-saturated codegen deficit whose structural levers are all closed in this table: u32 resolve, idx and pos32 cursors, geometry and batched probing. Do not re-measure event volume or memory on the armed dll cells, and do not read whole-process Ir parity as wall parity, because the wall gap exceeds the Ir gap and the scan's cycles per Ir is the expensive side. The 2026-10-30 decomposition added the missing volume axis: extend bytes, not pair iterations, carry the deficit (44% of the armed scan against C's 10% at per-step parity), recorded in [matchers](../perf/matchers.md).

### Opt ring widening

Widening the opt family's ring past libzstd's own geometry put rows 16-19 at bt_log 24, or 16 MiB positions and a 128 MiB u32 ring, on top of the landed far-class floor lift. C's own -19 `--long=26` ring is btLog 23 at 8 MiB positions with clog 24, which the lift already matches, and this went one beyond. dll100 st l17 moved from 17,361,153 to 17,303,439, -0.33%, and l19 from 16,587,043 to 16,560,891, -0.16%, for an 8x ring from 16 to 128 MiB, with a reproducible l19 slowdown of 13.9-15.5 s against the lifted-stock 12.9 s because the ring working set doubles and the deep 8-16 MiB descent adds count work. The dll100 far-class value beyond 8 MiB is terminal-candidate material, priced by the landed floor lift at one compare per descent branch, and giving it a full 128-compare descent buys tenths of a percent at 8x memory. C stops its own ring at 8 MiB positions for the same reason, so widening past windowLow parity is closed.

### Far-class floor lift on Best

The far-class floor lift on the Best tier for btlazy2 rows 13-15 used the same `max_window -> window` lift the opt family landed, and C's `ZSTD_DUBT_findBestMatch` is windowLow-bounded too, so it is C-parity. dll100 st l13/l14/l15 moved from 19,589,827/19,531,220/19,511,172 to 18,675,489/18,593,373/18,531,732, or -4.7/-4.8/-5.0%, with l15 4.5% denser than `zstd -15 --long=26` at 19,398,347, and dll32 l15 read -1.4%. Instructions rose from 44.4G to 88.8G, 2.0x under perf stat ST, and bulk-mt4 wall from 8.8 to 36.2 s, 4.1x, with user time from 25 to 71 s because every per-job table restart re-pays it.

The DUBT's lazy parse re-creates the falsified far-win-resume cost class. After a far win the scan resumes at the twin's divergence point where near twins still agree for megabytes, and every post-resume search pays near-block-cap `count_from` extensions. The opt parser dodges this by visiting every position regardless, and its instruction count went down under the same lift, from 133.8G to 132.7G. Best's far class needs a search-side count cap or C's wholesale LDM lazy emission through `ZSTD_ldm_blockCompress` before it can land, and the bare lift should not be retried.

### NT-store clear at frame-start heads

An NT-store clear through `clear_table` at the btlazy2 frame-start heads site, the `dubt_stale` clear and a same-day variant of the 2026-09-21 ring-clear diet, was measured over 7 interleaved rounds of text.best bulk. The base read a 769 median against 736 for NT, -4.3%, while the plain-fill variant of the same change measured +3% instead. The MT job-start site's documented NT win does not transfer to a frame start. What follows the job-start clear is a scan with its own warm working set that NT protects, while what follows the frame-start clear is the tree fill and first searches whose working set is the heads table, so plain fill leaves the zeroed lines L3-resident to serve that pass while NT streams them to DRAM. Clear placement is a cache-locality decision and not a size threshold.

### Fused count and order

A fused count and order in the DUBT descent through `count_order` read one u64 pair per tree compare, took the common-prefix length from `tzcnt`, and extracted the ordering byte from the registers instead of two byte loads. The variant was byte-exact and dump-gated, but callgrind on json L13 moved Ir from 8.83G to 9.03G, +2.4%, with solo wall json +1% and skewed -1%, which is noise. The two byte loads were L1-resident and off the dependency chain, issuing in parallel with the next tree step, while the register extraction sits on the xor to tzcnt chain. The first-differing-bit shortcut is also not correct, because byte order is MSB-first within the byte and `tzcnt` finds the LSB, and the wrong-logic version changed bytes and the dump gate caught it. C does it with a 4, 2 and 1-byte compare ladder at similar Ir, and register-side reuse of loaded words pays only when the byte loads miss, which L1-hot window bytes do not.

### Inlining find_best and insert_dubt1

`#[inline(always)]` on `find_best` and `insert_dubt1`, folding the per-search and per-sorted-node call overhead into the block loop, moved callgrind json L13 Ir from 9.03G to 9.34G, +3.4%. The call sites' frames merge into one mega-frame, so the loop's about 20 live values, covering finder fields, window bounds and pricing state, contend for one register set and spill harder than the outlined calls did. The call and ret at 6.8M to 19.4M calls per pass was never the cost, and the spill traffic is. `#[inline]` stays outlined, which LLVM's cost model gets right, and the noalias-argument trick in `fill_range` is the working variant of the same idea.

### btlazy2 direct port

The first direct DUBT port of btlazy2 on 2026-09-13 grafted an unsorted-mark unwind onto the opt tree's threading. json roundtrip corrupted at about 4.2 MiB at the first ring wrap, because tree-threading writes passed through still-marked chain nodes and a later sort's inherited common-prefix claims went false, with a match trusting a 15-byte prefix that was never compared. The hole was never pinned after about 6 instrumentation rounds. It was resolved on 2026-09-14 by a fresh port in `encoding/dubt.rs`, because the failure was the grafting and not the scheme. A standalone finder keeping C's exact slot discipline, with the chain in `[0]`, the mark and larger child in `[1]`, oldest-first batch sort and a nullified boundary, makes a descent never cross an unsorted node hold by construction, and it landed clean as recorded in [matchers](../perf/matchers.md). Port the architecture whole, and never patch one tree's threading toward another's invariants.

### Ultra tree ring C24

The Ultra tree ring C24, libzstd L19's cLog-beyond-wLog slack, produced dll100 output byte-identical to C23. Ring slots beyond the window floor can never resolve as candidates, because the walk's `resolve` and floor checks reject them before any ring read matters. libzstd's C24 is dead weight, and C23 carries the full-linking invariant at half the footprint, so a ring above the window is pointless without a window-floor change.

### Opt tier at W22 and C22

The Opt tier at W22 and C22, for libzstd L16 exactness and ladder differentiation, read dll Opt 21.43 MB against Best's 21.57 MB, collapsing the tier gap to 0.7%. The Opt tier's dll value is the W23 reach at 20.91 MB, 3.0% under Best, and a cheaper json speed of -22% is not worth deleting the tier's reason to exist.

### Ultra ring C22

The Ultra ring C22, applying the Opt-side C22 relief to rows 18 and 19, was measured on 2026-09-12 and read json -18.6%, from 13.35 to 10.88 s, for +0.22% dll, from 20.03 to 20.07 MB, so it was not taken. This is a deliberate tier-policy rejection, not a falsification. Opt pays the trade because its product is the reach at speed and json.opt came out denser anyway, while Ultra is the density flagship and its 7.7% zstd-19 margin is the tier's entire identity. Revisit only if Ultra's speed deficit becomes the product question.

### DUBT early-out at targetLength

A DUBT search-descent early-out at the row's `targetLength` of 32, the `sufficient_len` value, transplanted from the opt walk, read the tiny-vocabulary ladder synthetic at 28110 B, worse than L9's 24142 and far worse than C's own btlazy2 at 19336, with json at 5472046 against 5364906 after the fix. The collection walk's break stops the tree threading with it, so on match-rich data the tree starves within a few KiB. The walk cap must be block-scale at `OPT_NUM`, and the 25 to 21 MiB/s the early-out bought was the starvation itself.

### DUBT walk and batch cap

A 4x DUBT walk and batch cap, sorting deeper backlogs per search, read json 5473898, slightly worse, and speed fell from 25 to 20 MiB/s. The far-candidate loss against the old Keep tree is not chain-cap starvation, because more sorting only re-threads and prunes more. The old tree's json edge was link retention, a different mechanism.

### Row 13 at S5

DUBT row 13 at S5, with a search descent of 32 and C's L14 knob, read json 5472469, flat against S4, at -24% speed. On this corpus the json candidates sit within the first about 16 tree steps, and deepening buys text +0.3% only. Keep C's S4, S5 and S6 ladder split across rows instead of paying S5 on row 13.

### DUBT as the balanced matcher

Using DUBT as the balanced tier's whole-row matcher, moving row 9 to `btlazy(...)` with S1-S5, ring C20-C22 and heads H20-H21 swept, moved text from -2.49% to +0.45% at S3/C22/H21, but json from +19.46% to +5.23% at 29 MiB/s against the chain's 82. The S1 floor read 54 MiB/s with a worse json ratio than S3, and any row placed at 10-12 would invert against its own chain rows, whose json is about 7.1 against the tree's about 6.3. The json balanced density is the chain's literal-aware lazy selection at +19.5% over zstd-9 and not the strategy class, and the best tier's own S4 tops out at 6.25 on json against the chain row's 7.11, so no tree knob buys it back. A DUBT-balanced row is a best-tier replica on speed or a json regression on ratio. The cold-start slice survives, with the landed head taking the tree only for the span where it measurably wins in [matchers](../perf/matchers.md), and the S1 result adds that a too-shallow head is actively harmful at -4.36%, worse than no head, because it parses worse and hands the chain a degraded rep history.

### DUBT frontier retention

Retaining the DUBT frontier on budget-exhaustion breaks, by nulling the trailing links only when the ordering claim broke on an equal tail and keeping them on a pure budget stop, read json 5469237, -0.05%, at 22 against 25 MiB/s. Keeping unvisited continuation links preserves little reach at this shape, because the pruned candidates are the worst-ordered ones, and it is not worth -12% speed. The full Keep and STALE class stays retired.

### DUBT data shapes

Rewriting the DUBT descent and sort loops into C's data shapes to cut per-node instructions was tried in two attempts. Attempt 1 used a full pointer form, with a `count_ptr(a,b,len,end)` pointer-walking count, u32 node values with wrapping `delta = curr32 - v` bounds replacing the 64-bit unpack, and candidate and end pointers hoisted into the loops. Attempt 2 used a minimal delta form with the same u32-delta bounds but kept the index-based count and window reads and added no pointers. Both were byte-identical under the full-ladder dump and both regressed, with attempt 1 moving json whole-encode Ir from 8.85G to 9.55G, +8%, and the finder symbol from 7.22G to 7.92G, and attempt 2 moving it to 9.04G, +2.2%.

The index form LLVM lowers today is already near a local optimum. The 64-bit unpack chain and stack operands are the register-allocation slack of loops whose live set of fused selection state and finder state exceeds the GPR budget, so every arithmetic reshuffle re-rolls regalloc, and both rolls lost. Per-node instruction reduction needs fewer live values or fewer events, not different shapes.

### Re-encoding the DUBT node entry

The R132 probe asked whether the tree ring's and hash heads' u32 entries could store the index the descent needs, so the per-step mask and comparison disappeared. Neither half survives, and the byte-identical landings that did come out of the family are in [matchers](../perf/matchers.md).

A stored ring index (the slot address's own field) cannot carry the distance: the mask a link needs is `btLog` bits and a window-bounded distance is `wlog` bits, and the live rows put the ring at or above the window (`ring_half = 2^22` against a 4 MiB window at row 13, 16 MiB at the shrunk near-head verdicts), so the two fields do not fit one u32, and a masked store would have to resolve `d mod ring_half`. Rebasing the stored form instead of masking it — the window index `pos - win_base`, which is C's `matchIndex` — moves the ring slot mapping, because our slot is `pos & bt_mask` off the sliding `win_base`, and `win_base` is not ring-aligned on any MT strip; it also moves the sentinel collisions the encoding carries (`POS_BIAS`'s comment: the null link is position 0's stored form and `UNSORTED` position 1's), which the R131 record already prices as bytes-moving at some base. The distance-domain resolve therefore stays the only form that keeps both the store side and the bytes.

Two nearer cuts are arithmetic-closed rather than measured. Merging the ring prune into the admission window (`span_d = min(span_d, ring_half)`) deletes one compare per step provably, but the current form counts and prices the first candidate past the ring reach before breaking, so the merged bound changes the events and with them the parse. Dropping the `v != 0` null test in favour of the range window needs `pos_low >= span_d`, which holds only outside the `max_window`-wide band past every 4 GiB boundary: a per-call regime flag is the only exact form, and a live flag is the register famine this table's other entries record. The null reject is the deliberate `5add13e9` landing.

### Range-pair folding

Folding the DUBT walk and descent range pairs of `floor < cand < pos` into one unsigned compare through a precomputed `cand−lo < span`, and dropping the redundant null test from the loop heads, raised `find_all_matches` Ir +2.5%, from 11.06G to 11.34G, with wall flat. The two plain compares codegen cheaper than the wrapping-sub chain, and loop-head branch count is not the cost on this walk. The null test itself was free to drop, and the u32 rebuild of the null link always fails the range checks, so the landed port keeps it.

### dll sequence-count lever

The premise that a same-density parse with half the sequences would halve emit and entropy cost was falsified on the regenerated dll100 on 2026-09-16. `seqstats --ref-frame` read nseq ours against libzstd at 4.87M against 5.00M for l1, 5.51M against 6.01M for l3, and 3.39M against 4.76M for l9, where ours is 29% fewer at an average ml of 26.4. The average ml of 10.9 shape was the pre-2026-09-15 corpus. No sequence-density lever exists on this shape, and emit and entropy are per-byte at parity or ahead, with fastest at about 27% of cycles against C's about 34% and fast at 3.03G against 3.45G Ir. The differential is matcher-side instruction volume.

### Opt fill-lag clamp

Running the opt fill-lag clamp in C's unconditional form, from `ZSTD_buildSeqStore`'s limited update after a very long match at every block on rows 16-19, moved dll100 opt st from 18,780,148 to 18,901,786, -0.65%, and ultra from 17,932,355 to 18,045,646, -0.63%, with dll32 at -0.17/-0.14% and text and json corpus byte-identical. Where a far class is in play, as in LDM-armed dll and sub-32 MiB dll16 at -0.28% where LDM never arms, the lagged region's in-domain candidates measurably pay. The landed clamp runs only on the alphabet-gated population in [matchers](../perf/matchers.md).

### Clamp on job strips

Extending the clamp to job and dictionary strip parses on streaming-MT text jobs moved text.opt stream-mt from 82,124 to 82,140, +16 B, and text.ultra stream-mt from 81,314 to 81,329, +15 B. A job-restart parse, with tables, stats and price state reset per job, measurably selects differently with the lagged candidates present, unlike the frame-continuous parse where the clamp was output-neutral on every shape. Jobs stay unclamped through `strip_parse`.

### Row 16 at mls 5

Opt row 16 at mls 5, following C L16's searchLength 5, where ours runs mls equal to `min_match` at 4, grew l16 bulk-ST sizes by json +0.81%, text +0.91% and dll32 +1.88%, with json from 4,692,114 to 4,729,891, text from 81,852 to 82,595 and dll32 from 3,887,241 to 3,960,398. mls 5 even drops below libzstd's own L16 on json, against a 5-10% wall win with json l16 at x1.327 to 1.190. The row's identity is ratio, because the 4-byte hash feeds the DP shorter candidates at more positions and the price model prefers them. The wall trade is real, but the row is not for sale. This was measured on 2026-10-24 through `matrix --mode enc-st --full-ladder --level 16`, since the ratio and dump grids are tier-number-only and blind to off-tier rows.

### Row 22 at search_log 9

Opt row 22 at search_log 9, following C L22's S9 where ours runs 8, read l22 sizes json -4 B, text +0 B and dll32 +33 B, a net +29 B worse, while json l22 wall ran about 38% slower at x0.555 to 0.766 and text +5.7%. Our geometry saturates below 2^8 compares, with the row's ring capped at C24/H22 and the about 144 MiB budget, where C's S9 feeds its C27/H25. One more search bit re-walks the same candidates for the same bytes. This was measured on 2026-10-24.

### The opt family on the long-compare verdict

Porting the btlazy parse's `LongCompare` verdict onto the opt family, a `const LONG` monomorphization of `Finder`, `run_block` and `run_once` armed by the same driver verdict and the same parse-feedback rule, measured the compare mass directly and falsified the transfer. dll32 l17 read whole-encode Ir 13.234G to 13.303G at +0.5%, with the finder's own Ir down 0.39G, the SIMD kernel back at +0.22G under callgrind's AVX2 emulation and the doubled instantiation costing 0.11G on the DP side; dll32 l19 read 26.83G to 26.61G at -0.8%. On real hardware with the AVX-512 kernel active, dll100 read l17 at 69.7G against 68.2G instructions per pass, +2.2%, and l19 at 143.4G against 144.1G, -0.5%. Output stayed byte-identical throughout, the compare forms being pure functions.

The regime the verdict harvests on btlazy is the lazy parse's resume after a long win, which re-verifies near twins that still agree for megabytes at one full-length compare per candidate. The optimal parser never resumes blindly: it visits every position, and its descents start at the common-prefix offsets `common_smaller` and `common_larger` seed, so the count mass sits under the 64 B switch point by construction and the kernel's phase-one cap is a per-call tax. The search-side verdict stays btlazy-only. The insert-side share, the strip parse's crossing sweep, rests on separate evidence (the R88 and R92 widened forms paid their walls through it) and landed in R95 as the split sweep recorded in [matchers](../perf/matchers.md).

### Global suffix-array/LCP candidate index

A one-shot global suffix array plus LCP over the whole bulk buffer, feeding the deep tiers through PSV/NSV neighborhood walks instead of the DUBT pointer domain, was measured on 2026-11-01 with a probe outside the tree. The index side used libsais-rs 0.2.2, the pure-Rust translation of libsais, with the C binding 0.2.0 and divsufsort-rs 0.6.0 as references, and the quality side decoded our own bulk-ST l13 and l19 frames of text, skewed, json and dll32 through the `seq_dump` executor hook against SA true-longest walks at the tier window. The candidate quality holds everywhere: the SA longest matched or beat the emitted ml at 100.0 percent of executed sequences on all eight frames, with a worst per-sequence gap of 18 B on json. The cost side fails on every shape except skewed.

Construction, best of two, single-threaded in MB/s: json 48.3 Rust against 52.5 C, text 77.1 against 77.8, skewed 37.6 against 40.9, dll32 50.7 against 53.8, and dll100 104.9 MiB at 37.1 against 40.7. divsufsort-rs exceeded a 120 s timeout on json, text and dll32 and ran 15.0 on skewed. The parallel variants scale negatively on this host on both implementations: C text reads 77.0 at one thread and 41.5 to 45.6 flat from two through sixteen threads, the rayon translation the same shape, json MT8 39.2 against 48.3 ST, dll100 MT8 33.0 against 37.1, because the parallel path adds full-array passes that saturate this machine's bandwidth. PLCP plus the permute to LCP runs 53.0, 119.0 and 52.9 MB/s on json, text and dll100. The SA walks themselves are exact, cross-checked against brute force at 8 KiB windows on 64 KiB inputs with zero ml mismatches on four shapes.

Walk extraction is memory-latency-bound per query, 8.5M to 15.9M queries per second, and the depth splits the shapes by redundancy class. json walks 15.9 steps mean, skewed 11.4 with uncapped p999 at 1148, dll32 9.9 at 876, dll100 18.1 at 2218, and the dll far-class signal is real, 64.2 percent of dll32 positions holding a window-longest at or above 32 B with a 149 KB median. Text explodes: the corpus is four near-identical 8 MiB tiles, the true ml is the whole window at a mean of 8.2 MB, 47.5 percent of queries exhaust a 512-step cap at 3.9 MB/s, and the uncapped sampled pass burned more than 270 s of CPU on 131K queries, a mean depth above two million steps. The redundancy class that makes the deep tiers expensive is exactly the class where the array-domain walk loses its per-candidate advantage.

End-to-end against this round's locked enc-ST walls: text.best encodes 32 MiB in 33 ms at 997 MiB/s against a 435 ms SA build alone, dll100.best runs 3.3 s total against a 2.83 s build before extraction, and dll100.ultra at 13.1 s needs 4.8 s of build and LCP plus 10.2 s of per-position extraction on 105M positions. skewed.best at 4.6 s is the one competitive cell, and perf puts `find_best` at 89.4 percent of its samples, 4.1 s of find: the l13 frame emits 6.16M sequences, so parse-density extraction costs about 0.73 s plus 1.4 s of build and LCP, 0.5x to 0.6x of the find cost, and skewed.ultra at 16 s wins its tier by a wider margin. The promotion bar asked for two shapes below 0.7x at iso quality, and one narrow-alphabet shape does not carry an integration.

The MT premise fails on the same numbers. The per-job tree strip fills that a shared index would replace run at about 8 MiB/s inserts per worker and parallelize across workers, while the one-time build is serial at 37 to 41 MB/s with negative thread scaling, so the shared array costs more wall than the fills it removes. Peak RSS at dll100 measured 1307 MiB for text, SA, LCP and the PLCP-or-ISA buffer, the expected 12n bytes, viable at 100 MiB on this host and beyond reach at half-GiB inputs. Reopening needs a build-side change of algorithm class or a host with scaling memory bandwidth, plus a walk form that survives tiled data; the quality half is settled and cheap to re-verify.

### The 2026-11-04 reopening probe on the skewed.best budget

The reopening condition's walk half was measured at the operating point a tree replacement would serve, and the lone competitive cell closed. Three corrections to the original costing come first. The 0.5x to 0.6x cell costed the walk at parse density, 6.16M emitted sequences, while the finder answers 19.4M searches per pass, so the honest query load is 3.1x the probe's. The 8.5M to 15.9M q/s walk rates were measured at the whole-past window, where the walk reads 5.1 steps per query. The l13 tree domain is W22, 4 MiB of a 32 MiB input, and there SA order is lexicographic while the window constraint is positional, so the walk pays a future-position or window reject for most of every LCP interval level: 8.2 to 9.4 steps per query at mls 5, of which 7 to 8 are rejects. The same sparsity law showed its extreme form in a sanity walk at a 2 KiB window, where each best-ml increment cost about 4096 candidate visits.

The probe rebuilt the index with libsais-rs 0.2.2 and took the current build's executed triples through the `seq_dump` hook: SA construction 0.90 to 1.09 s at 31 to 36 MB/s, PLCP plus the permute to LCP plus the ISA 1.0 to 1.2 s, 1.97 to 2.27 s single-threaded, 1.75 s at the floor without the ISA the PSV/NSV form needs, and 12n bytes of index plus the input at its full form. crates.io carries no newer sais-class crate as of 2026-11-04, so the build half of the reopening condition stays unmet. The PSV/NSV walk with an accumulated-min bound, verified byte-exact against brute force on a small window, reads 146 to 160 ns per query at cap 64 over both a stride-32 grid and the emitted positions, measured locked and quiet, with 158 to 206 ns the band under concurrent load. The binary-search form, the reopening premise's contiguous-access bet, is dominated: its rank search alone, 25 probes each paying an SA line at a converging mid plus a data compare at `SA[mid]+lcp`, exceeded 590 ns per query without finishing 100 K of them inside a 60 s budget, 3.5x the entire PSV/NSV query, before the interval walk both forms share.

Quality is settled in the sharper direction too. The cap-64 walk at the 4 MiB domain reads 14 violations over 6.16M triples, all emitted matches with offsets beyond the domain that the tree itself cannot produce, at a mean gap of +0.03 B: the DUBT tree already returns the domain's oracle quality on this shape, so an SA finder buys no parse shortening against the 19.4M-search schedule either. The whole-past walk's +0.42 B mean gap lives in the LDM domain above 4 MiB. cap 16 reads 243,798 violations at a mean gap of -0.17 B, so the depth budget cannot trade below cap 64.

| skewed.best budget, 32 MiB ST, build `5cba9ab1` | value | source |
|---|---|---|
| cell wall | 4.37 s | locked A/B, PGO round |
| find share | 89.54% of cycles, 3.9 s | perf on the clean build |
| searches per pass | 19.4M, with 79.8M count calls at 5 B/call | event table, `jobdecomp` |
| DUBT per search | about 200 ns | 3.9 s over 19.4M |
| SA build + LCP + ISA | 1.97 to 2.27 s | probe, libsais-rs 0.2.2 |
| PSV/NSV walk at cap 64, win 4 MiB | 146 to 160 ns per query | probe, locked |
| binary-search rank search alone | above 590 ns per query | probe, timeout bound |
| SA path total | 4.8 to 5.1 s | build plus 19.4M queries |

The budget closes at 4.8 to 5.1 s against the cell's 4.37 s wall, 1.10x to 1.16x slower. Break-even alone would need the walk at 100 ns per query, 35 percent under the best measured form, and break-even moves nothing, since the win starts only below it. On larger inputs the direction's two premises conflict outright, because the walk's cost scales with input size over window while the build amortizes over input size: dll100's 105 MB over the same 4 MiB tree domain is a sparsity of 26, so the walk loses by more exactly where the build wins by more. The reopening bar is now a build-side change of algorithm class plus a walk form under 100 ns per query at the tree domain.

### DUBT descent prefetch

`prefetch_children` issued an early read of the child pair's ring line and the candidate's window line per descent step, before the ordering branch resolved, with a const-generic `PF` instantiation and a `ZSTDX_DUBT_PF` env override for single-binary A/B, on both `find_best`'s sorted walk and `insert_dubt1`'s batch sort. The result was byte-identical under the dump gate and a consistent loss: skewed l13 from 26.3 to 27.1 s per iteration, +3% over 3 rounds, json +0.9% and dll100 +4.7%. Perf stat on skewed read instructions +26%, from 29.6G to 37.2G per 2 iterations, while cycles moved only +3.8%, from 46.6G to 48.4G, so the 7.6G added instructions are nearly free and the machine has real issue slack on this walk.

The walk's memory-level parallelism is already harvested by out-of-order speculation. The next step's pair load depends only on the current candidate value and not on the compare outcome, so speculative issue loads it in parallel with the count bytes, and one memory latency per step is the hardware floor. Every address a software prefetch could compute early is one speculation already issues, so latency slack on a dependent walk does not imply prefetchability. The harvestable slack was ROB-order decode blocking of the entry load behind the rep probes' count loops, which the head-load hoist converts instead in [matchers](../perf/matchers.md).

### Long-compare arming relaxation on skewed and json

The hypothesis that skewed.best's gap lives in the compare kernel — a 16-symbol alphabet breeding long common-prefix candidates that the scalar `count_from` burns byte by byte — is inverted by the measured compare volume. Per 32 MiB pass at L13 the `job_trace` counters read skewed at 79.8M compares averaging 5 B (0.34 GiB matched), json at 77.7M and 17 B, against dll32's 23.2M at 96 B: skewed carries the shortest compares of the corpus, because the frame-continuous deep tree's sort depth prunes candidates within a few bytes even on a 16-symbol alphabet. The SIMD kernel's 64 B switch point is never reached, the arming evidence (no emitted match of 64 B or more) never fires, and the feedback gate correctly holds both shapes on the scalar loop. The forced-long form was already measured at the landing (json -5% wall, skewed flat), so relaxing the gate by prefix-length feedback instead of shape class has no regime to harvest — the premise's long candidates exist only on the mt jobs' shallow per-job trees, which already run the long form.

### First-word peel of the compare run

The R87 Track A decomposition put the compare machinery among the best tier's largest instruction blocks, so the run's first u64 iteration was peeled above the R32 stub as `count_first_word`: one bound guard, two unaligned loads, an xor and a tzcnt resolve a first-word mismatch at about 10 Ir where the phase-proof stub plus the loop body costs about 22. The peel reads exactly the word the loop's first iteration reads under the same `start + 8 <= room` bound, so it is exact for any input — a 4000-case differential against a plain byte loop, with planted mismatches at every offset of the first two words, passed — and output was byte-identical over the full-ladder bulk and stream dumps.

The Ir verdict splits by regime and fails. The saving only materializes when the first word mismatches, which is skewed.best's 5 B average, and there it converted only -0.53%. json.best pays +6.21%: its 17 B compares usually clear the first word, so the peel is pure overhead ahead of a loop that re-reads the same word. The opt family pays for the same reason at depth — its descents count from common-prefix offsets (`common_smaller`/`common_larger`), so the first word is equal by construction — and ultra reads +2.8% to +8.7% across every shape while opt splits -2.26%, -1.78% and +0.77% on json, text and skewed. text.best's -9.07% against json's +6.21% at comparable first-word-equal rates is the register re-roll signature, not a mechanism: mixed signs at unchanged event counts mean the added code re-allocated the inlined finder bodies, and one cell's win is another's loss in the same binary. Full table (zx Ir vs the t87base baseline, 1 MiB slices): best json +6.21%, text -9.07%, skewed -0.53%; opt json -2.26%, text -1.78%, skewed +0.77%; ultra json +8.74%, text +3.09%, skewed +2.84%; fastest, fast and balanced unchanged everywhere, and random and zeros unchanged on every row.

The unconditional form is falsified. A gated form remains plausible — the peel armed where compares are short, by the same parse-feedback shape as the long-compare kernel rather than by shape class — but that is a new instantiation surface and not this round's. The R32 stub itself is insensitive to code placed before it (the entry selects the line-phase-safe copy by construction), so the peel never endangered the icache property the stub exists for.

### The tree rows' structural descent candidates (R131)

The R131 lane hunted a structural route for the real-corpus best cells, worst first, and the decomposition below killed every candidate whose premise is event volume or memory latency. On 8 MiB slices of `bench/corpus/textreal.raw` and `jsonreal.raw` at level 13, whole-program callgrind and counter builds against libzstd 1.6.0 read the two trees walking the same events: 5,801,989 against 5,699,643 positions filled, 2,582,627 against 2,687,820 `find_best` calls, 13,263,448 against 12,690,558 descent steps, 21,793,342 against 19,945,702 batch-sort steps and 35,102,578 against 32,689,936 compares. Any lever that raises node fan-out, batches the step ladder or reorders insertion changes this event set and therefore the output bytes, and the recorded size bars hold; with the events at parity there is nothing to cut, and the whole-encode instruction ratio 1.65 did not come from them.

The descent's node layout and insertion ordering premise is the miss pattern, and there is none to match. At 32 MiB textreal the two trees' cache-misses read 184.6M against 134.8M and dTLB load misses 43.8M against 30.5M, but IPC is 0.78 against 0.69 and the cycle ratio 1.46 tracks the instruction ratio 1.44, so the 43% miss excess is not a stall term: it is the u32 ring's 32 MiB against libzstd's 16 MiB `chainTable`, which the u32 entry landing already took as far as entry width goes (the u64 form measured x2.87 on skewed.best). A prefetch, a wider fan-out or a prefetchable insertion order would spend compares or bytes to buy latency this loop is not waiting on, and the record's own prefetch and select-form entries already closed the two shapes that did pay.

The compare primitive's fixed cost was real and is not the falsified peel. `count_first_word` above measured json.best +6.21% because it peeled a word the loop then re-read; the landed word prime consumes the word it resolves, which inverts the same cell to -5.5% whole-encode Ir and -5.17% wall, and the record's reopening condition for a gated peel stays unspent. The remaining share is per-step codegen in the descent and sort bodies, about 1.14x libzstd's instructions per step at parity events, and the driver's lazy ladder at 0.23G against libzstd's 0.03G; neither has a candidate that keeps the register allocation, and the first is tracked as todograph item `tree-row-descent-codegen`.

### The compare form's cap arithmetic on the real-corpus tree rows (R131)

Premise: the reported real-corpus compare profile is a mean 8.0 B from a 3.66 B prefix, and `LongCompare::Long` spends `switch_at = start + 64`, `stop1 = switch_at.min(room)` and the `len >= switch_at` test on every compare that clears the word prime without reaching 64 B, so arming the long form off the *emitted match* length rather than off the finder's own compare lengths should be a per-call tax on the real shapes; only 0.17% of textreal's 35.1M compares reach 64 B against jsonreal's 7.45%.

Arithmetic first: the cap costs at most six instructions and only on the compares that clear the prime short of 64 B, so the whole class bounds under 0.3% of the encode where the SIMD kernel it buys serves the multi-KiB tail. The hard probe agreed on the direction and then some: forcing the frame rows back to `LongCompare::Short` (the arming short-circuited, everything else stock) moved whole-encode Ir on the same 8 MiB slices at l13 from 3,793,655,719 to 4,188,850,194 on textreal (+10.4%) and from 1,392,207,483 to 1,696,821,825 on jsonreal (+21.9%). The Short arm also changes which finder monomorphizations exist, so a layout component of unknown size sits in that delta; the mechanism side is not ambiguous, because no reading of a ≤6-instruction cap arithmetic produces 10 to 22 percent and the kernel's 8-to-1 byte-per-step advantage does.

Falsified: the phase-one-cap tax, and with it any re-arming of the real-corpus best rows off the finder's compare histogram. The landed arming (an emitted match of `LONG_COMPARE_ML`) is correct on both real shapes, and the reopening condition is a compare-form design that removes the cap *without* giving up the kernel, not a different arm signal.

### mzstd ledger cross-reference

The mzstd (M-Compressors/mzstd) architecture record, read against this page on 2026-11-01, agrees on every falsified direction both sides measured and leaves a short list of wins they hold that we have not tried. Agreements: the branchy tree-descent pick (their `select_unpredictable` measured 17-21% slower on btlazy2 and 19% on the opt walk; our audit found the branchy form already landed and a forced select measured +4.56% Ir on json.best), the scalar-first compare with the vector kernel only for the long tail (their always-vector tree count measured 18% slower on repeated bytes; our `count_from_long` is feedback-armed for the same reason), the tree walk staying out of line (their inlined `update_tree` crowded the search's registers; our `find_best`/`insert_dubt1` inline-always cost +3.4% Ir), and the two-phase row search (their fused pass measured 15-20% slower; our landing collects then verifies with the candidates' loads overlapped). One disagreement stands: their `tree_step` fuses the count and the ordering byte into one 8-byte load per side, where our `count_order` measured +2.4% Ir because the register extraction sits on the xor-to-tzcnt chain — both measurements are trusted on their own codegen, so the form is backend-specific and ours stays falsified here.

Their untried-on-ours wins, in opportunity order: the DUBT fill writes each node pair as one store where `fill_range` writes two u32 slots (their claim is bundled with a word-slice fill, so the isolated effect is unmeasured, and the merged store serializes the constant mark behind the head load); the opt parser's search-ahead hash-cell prefetch at `ip+4` is load-bearing for them while our opt rows already read ahead of libzstd at x0.93-0.95, so the headroom is small; and their row-view rotation replaces the reference's hash salt for kept-table resets, a contract our per-job determinism clearing does not need. Their known gaps are our landed ground: they zero all match tables per frame and admit it, where our clears are deferred and provenance-based.

### Branch versus select in the DUBT descent

mzstd's encoder-core record attributes a 17 to 21 percent wall gap on their btlazy2 tree walk to codegen form alone: their `TreeLinks::descend` picks the side with a branch, and the `select_unpredictable` form they rejected made every descent step wait for the ordering byte compare before the next ring load could issue, because a predicted branch starts that load speculatively while a select puts the compare result on the load's address chain. The R86 audit asked whether our port carries any select-ified descent decision left to convert. It does not. In the release build the sorted walk of `find_best`, the inlined `insert_dubt1` batch sort and the unsorted-chain walk all lower the ordering compare to a branch whose two arms load the child slot at a constant offset from a node pointer computed before the compare, and the driver's per-position rep-versus-cand selection and the improving-candidate argmax are `je`/`jg` branches too. The cmovs that remain sit off the load chain: the once-per-call `cand_floor` and `bt_low` clamps, the per-step `min(common_smaller, common_larger)`, the `match_end` max, the `lazy_price` `off > 3` select and the `count_from_long` phase-one cap are arithmetic whose result no load address waits on.

The falsification is measured, not just read off the disassembly. A forced-select variant hoisted the child read out of both arms as `*node.add(smaller_side as usize)` on the two descents, which puts the load's address on `setb` of the ordering compare — `setb %dil; mov (%r12,%rdi,4),%r9d` ahead of the store branch in the disassembly, the exact serialized form mzstd rejected — while every store and bound check of the walk stays in place. Output stayed byte-identical over the full-ladder bulk and stream dumps, and gungraun read json.best +4.56% instructions with L1 loads +3.34% (the child read now executes on the break step too, plus the setcc and indexed addressing), skewed.best +0.41%, text.best -0.21% inside noise, and every other row of all six tiers exactly unchanged, so the select form is dominated on instructions before any latency argument is reached. No wall claim is made: co-tenant benches churned the host through all three interleaved `prof` rounds, with per-cell times swinging up to 30 percent across rounds on both sides, which is why this repo gates on Ir. The mzstd magnitude stays their build's number; this side confirms the direction of the trade. The lever is spent — the landed codegen is already on the branchy side of it, and the walk's remaining decode-order slack is the head-load hoist's class.

### K-way interleaved tree walks

The cross-walk form of the same premise: one descent is a dependent chain at one memory latency per step, so K independent walks interleaved in one round-robin loop should issue K independent miss streams and scale aggregate throughput until bandwidth or ports bind, which libzstd never attempts. A standalone probe cloned the finder at the row-13 geometry, heads 2^22 u32, ring 2*2^22 u32, nb_compares 16, hash5, tree domain 4 MiB, with `fill_range`, `insert_dubt1` and the `find_best` walk copied instruction for instruction and the rep-probe block left out. A pseudo-parse over 32 MiB prefixes, emission jumps at a tree match of 6 bytes with `next_update = match_end - 8` and the `1 + miss>>2` ramp otherwise, drove 24 MiB of warm-up and a 5 MiB measured span, and a recorded plan replayed the same queries over the same snapshotted tree state under every mode. Batches hold up to K consecutive plan queries stepped through explicit per-walker state machines, one dependent-load unit per step, no threads.

Batching needed a bucket-disjointness rule before the replay measured anything real. Same-bucket batch-mates read a stale head and double-thread the bucket, and naive consecutive batching diverged 44 to 65 percent of results on skewed within one span, which is itself the byte-identity verdict for any speculative form: the candidate set a batched query sees depends on intra-batch visibility, so consumed results change the parse. With at most one query per hash bucket per batch, deferring clashes, the K=1 replay is bit-equal to the sequential walk on every query of every shape and per-query step counts stay equal across K, leaving a 0.03 to 1.1 percent residue from a batch-mate's fill span landing in a seated walker's bucket, about 2^-22 per filled position. Buckets are disjoint node sets, so the collision-free batch is the exact interleaving semantics any integration would need.

Aggregate walk throughput over three alternating rounds per mode, pinned single core, with per-query latency as its inverse:

| Shape | queries | steps/q | L1 misses/q | native Mq/s | K=1 | K=2 | K=4 | K=8 | K=4+prefetch |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| skewed | 1.06M | 8.1 | 46 | 7.16 | 5.91 | 6.37 | 6.90 | 7.00 | 6.82 |
| json | 0.49M | 11.8 | 14 | 6.95 | 5.75 | 5.43 | 4.85 | 4.76 | 5.14 |
| dll32 | 0.24M | 7.1 | 27 | 9.20 | 7.93 | 7.67 | 9.21 | 8.31 | 9.16 |

K=1 pays the state machine's own traffic, 17 percent more instructions than the tight sequential loop on skewed. Relative to K=1, K=2 reads 1.08x on skewed and loses on json and dll32, K=4 peaks at 1.17x on skewed and 1.16x on dll32 and reads 0.84x on json, and K=8 adds a little on skewed while regressing elsewhere. Relative to the sequential walk itself, K=4 lands at 0.96x, 0.70x and 1.00x: the interleave recovers the stepper's overhead and nothing more. Per-query latency never collapses, so the ceiling sits in aggregate throughput itself. An 8 MiB-warm replicate with shallower trees reproduced skewed's K=4 at 1.18x of K=1 and 1.03x of native.

A pointer-chase control on the same pinned core separates the machine from the walk. Round-robin chases over a 32 MiB u32 array, one dependent miss per step, read 25.7, 78.5, 137.7 and 232.6 Msteps/s at K=1, 2, 4 and 8, aggregate 3.05x, 5.36x and 9.05x, so this host scales K independent dependent-load chains almost linearly while each chain stays one miss wide. The DUBT step is wider: the child ring line, both compare streams' window lines and the ordering bytes issue as 1.2 to 5.8 L1 misses per step by shape, and a single walk's speculation already keeps the miss machinery full. Sustained L1-miss service measured 0.0466 and 0.0467 misses per cycle at K=1 and K=4 on skewed, so added walkers queue behind the same machinery instead of opening new streams. json makes the mechanism visible from the other side: its compare streams are LLC-resident at 1.2 misses per step, there is little latency for the state traffic to hide, and K=4 loses 16 percent outright.

The limiting resource is the per-step miss fan-out of the walk itself, the same resource the descent-prefetch entry names per walk, now measured as the bound on cross-walk interleaving. The premise read the whole-encode IPC of 0.54 as idle machine under the walk; the walk alone runs near IPC 1.2 to 1.6 in the probe, and its misses already occupy the issue window, so interleaving multiplies queued misses rather than overlapped latencies. Porting `prefetch_children` into the stepper, both grandchild ring lines plus the candidate window line per step, reads flat against plain K=4 on every shape, which extends the prefetch class boundary across walks.

Node-layout parity against libzstd's binaryTree closes the competing explanation. Both layouts are two u32 ring slots per position plus one u32 head per bucket, `ZSTD_updateDUBT` and `ZSTD_insertDUBT1` in `zstd_lazy.c` read one child u32 per descent step exactly like the port, and the compare width differs inside the same cache lines, our 8+8 byte u64 pairs against C's 4/2/1 ladder at at most 7 bytes per side. The measured reference, the zstd CLI at -13 single-threaded over skewed, runs 153.9M L1 misses per 32 MiB pass at whole-encode IPC 0.81, which attributes to roughly 10 misses per search against the probe's 42 per query: the probe's pseudo-parse walks sit on the more miss-heavy side of the real parse, the favorable direction for the premise, and the scaling failure held there first. Reopening needs a walk form whose per-step fan-out collapses toward one line per step, or a host whose per-core miss tracking scales with chain count.

### Per-event descent restructurings

The R93-D round against the descent's per-event licks (the table is in [matchers](../perf/matchers.md)) tried four source-level forms, each gated on whole-encode gungraun Ir over the 1 MiB best-tier shapes against the same-tree baseline. All four are falsified, and the pattern across them is the finding: every perturbation of the descent's arithmetic or live set re-rolls the register allocation of all six `find_best` instantiations, and at deterministic instruction counts at least one flagship shape pays more than the mechanism saves.

The price arithmetic first, three variants of the improving candidate's `scale_value(scale, ml) - lazy_price(off)`. The lazy_price rep arm is provably dead in the descent, since `off >= 4` on every tree candidate, and the signed `/4`'s rounding select is removable for the same reason, so an unsigned or shifted form should save about 5 instructions per improving candidate. The u32 form read json +1.04 percent with skewed -1.15 and text -0.41, and its finder-local attribution showed json's own `find_best` up 0.47 percent, so the saving is real on some shapes and the re-roll is bigger on json. Two i32 shift forms, one calling `off.ilog2()` directly and one keeping `lazy_price` intact, read json +4.1 to +4.3 and text +21.6 to +22.0. The per-file attribution put 13.3M of text's instructions on the integer-log source lines inside `find_best` against no such row in the baseline's top functions, and the finder's own row was up 9.4M beside it, so the reshuffled select grew the finder body instead of shrinking it. The baseline itself carries 28.5M Ir on those same integer-log lines inside json's `find_best`, about three instructions per improving candidate and already inlined, so the price path's volume is visible, and no tested form made json cheaper without growing another shape's finder.

Deriving the post-count candidate uses from the unpacked position, so the packed slot value dies before the count call and drops its spill and reload pair, read json +1.19, text -2.05 and skewed -0.47. The equivalence is exact under POS_BIAS 0, the low 32 bits of the unpacked position are the stored form, and the type-safe `PackedPos::pack(cand_abs).slot()` spelling folds to the same code, but the json roll eats the mechanism.

The register-resident argmax, replacing the per-improving `found.cand` Option tag test, score load and four sret stores with three loop locals written once at the loop's converged exit, read json -1.11, text +0.09 and skewed +0.66. The json gain is the mechanism, json holds the corpus' densest improving-candidate stream, and the skewed cost is 0.9 instructions per event, exactly one spill-and-reload pair from the three cold values live across the count on a shape whose improving branch rarely runs. Packing the offset and length into one u64 to drop a live value flattened everything, json +0.22, text +0.08, skewed -0.06: the json win vanished with the roll. A trade of one flagship cell against another is not shippable, and the argmax joins the falsified set.

The transferable lesson matches the fast-loop's register law from the other direction: on a loop whose live set is this far over budget, both adding and removing a live value is a regression somewhere, because the edit re-rolls the allocation of every monomorphization and the baseline's roll is already favorable. The lever that remains is the fused count-and-ordering asm kernel named in [matchers](../perf/matchers.md), which removes the allocation boundary instead of re-rolling around it.

### The fused descent asm kernel

The R93-F round built the lever the per-event lick table named: one baseline x86-64 asm block owning the whole sorted descent, so the count call, the ordering byte decision and the child-link load share one register file with no call boundary at all. The block carries 15 register operands, filling the allocatable register file exactly. The u32 candidate rebuild runs in the distance domain, `off = (pos as u32) - slot` zero-extended, so the candidate byte pointer is `win+idx-off`, the range check and the bt-low check each become one compare of `off` against a stack-resident bound, and `pos` itself leaves the loop. The common-length count is inlined as a u64 xor run with `bsf` resolving the mismatch and the segment-end clamp as the run bound, the ordering compare stays a branch with the node pointer precomputed before it, the improving-candidate verdict prices inline with `bsr` as `ilog2`, and the argmax stays in registers until the exit exports it through one stack block. The count's run loop carries the R32 two-copy phase-proof discipline, with the copy selector computed once per descent and one predicted indirect jump per event.

The measurement vehicle is a capture-replay probe. A `job_trace` hook (`ZSTDX_DESCENT_CAPTURE`, the `descent_capture` module in `encoding/job_trace.rs`) snapshots the finder state at a chosen position of a real encode and records every following `find_best` and `fill_to` call with inputs and outputs. An out-of-tree replayer then applies the same record sequence over the snapshot through two verbatim copies of the finder, one with the stock descent and one with the kernel, so both forms see identical evolving state. On the L13 captures taken at position 16 MiB of skewed and json, 2.5M records and 1.25M searches each, both forms reproduce every recorded output of the real encode and end at identical head-table and ring hashes, at equal descent event counts per search: the kernel is byte-exact by construction and by measurement.

The kernel cuts the instruction stream as designed, and the cycles stay put. Replay passes over the two captures, position-alternating medians on one pinned core:

| shape | descent events | instr/pass Rust | instr/pass kernel | tsc/event Rust | tsc/event kernel |
|---|---:|---:|---:|---:|---:|
| skewed l13 | 3,375,278 | 964.5M | 915.4M | 246 | 242 |
| json l13 | 8,062,071 | 1,668.0M | 1,517.5M | 80 | 78 |

The kernel removes 14.5 instructions per event on skewed and 18.7 on json, most of the +26 per-event excess the lick table attributes to the call boundary and its spills, and per-event cycles move 1.6 and 2.5 percent. The replay is the friendly context for instruction cuts, at 1.2 instructions per tick on skewed and 2.6 on json against the real encode's IPC of 0.73 and 1.33, so the real encode converts an even smaller share. The mechanism is the walk's miss stream: the child-link and window loads stall the kernel's shorter instruction stream just as long, and the spill-reload pairs and the count-stub overhead that got removed were issuing under those stalls for free.

Falsified: the fused asm kernel as a speed lever on the deep rows. Byte-exactness is achievable and the instruction saving is real, but a per-event cycle win near 10 percent is unreachable in the walk's latency-bound regime, because owning the register file removes nothing the descent waits on. Reopening needs a walk form whose per-step miss fan-out collapses, the same condition the K-way interleaving entry names, rather than a leaner event body.

### Profile-guided layout recovery

Premise: a share of the deep-tier walk gaps, skewed.best at x2.13-class and json.best at x1.37-class, could be pure code layout and scheduling, which a profile-guided build would recover and a source-side form could then ship.

Probe: one commit, three bench builds. Plain release; `-Cprofile-generate` through `RUSTFLAGS` trained on skewed and json at L13 and L19 with two `prof enc` passes each; `-Cprofile-use` over the nightly toolchain's `llvm-profdata` merge of the `.profraw` set. Target dirs sat outside the repo. Frames stayed md5-identical on six spot cells covering both tree families and both compare forms.

Result, locked six-round position-alternating medians: skewed l13 moved 4.369 to 4.211 seconds per pass against the CLI's 2.338, 7.8 percent of the gap; json l13 moved 1.153 to 1.142 against 0.995, 7.0 percent; dll100 l17 regressed 7.097 to 7.559. Instructions moved -0.5 percent on skewed and +2.6 percent on json at identical bytes, so the skewed win is the placement lottery, the first-word peel's mixed-sign class. The relayout itself was large, with `run_block_lazy` losing 24 percent of its bytes to cold outlining, and the conversion stayed under 8 percent everywhere it won.

Falsified: layout and scheduling as a lever class for the walk gaps. The paired perf stat read IPC parity on skewed at 0.73 against 0.72 with the cycle ratio tracking the instruction ratio, 1.67x beside 1.69x, so the floor is event volume times per-event codegen. A library crate ships source, so the shippable form of any PGO win is a source-side imitation through branch-probability shaping, cold outlining or inline hints, and that chases the same sub-8-percent band with the register re-roll priced in. The asm-descent class is the only reopening condition. Re-running the probe on single cells buys nothing, because the training profile covered the whole encoder and the verdict bounds the class. The decomposition table sits with the walk floor in [matchers](../perf/matchers.md).

### The search walk's dead block-end break

Premise: the port's search walk carries an unconditional guard the C loop does not — after the save block, `idx + best_len >= block_end_idx` breaks the descent — so removing it with an entry assertion restating the invariant is an exact, byte-identical simplification.

Probe: thread-local step counters over json, text, skewed and dll100 at levels 17 and 19 tagged the guard's live hits at zero in every cell. The guard tests the just-updated best length, so an improving candidate counting to the block end has already taken the save block's own break one instruction earlier, and a non-improving candidate leaves the guard testing the same value it tested false the previous round. The guard has no live inputs.

Result: the removal dumped byte-identical on the full ladder and both stream ladders, but gungraun read the ultra json cell at +0.387% Ir while the other ten cells improved (opt skewed -0.57%, opt dll -0.23%, opt json -0.03%, ultra text -0.14%, ultra skewed -0.21%), and a per-hunk bisect isolated the roll to the dead-break removal alone: the deleted branch re-rolls the surrounding loop's codegen and register allocation, not a semantic cost.

Falsified: the removal as a shippable form, in the mixed-sign re-roll class with the first-word peel. The guard stays, documented dead rather than load-bearing.

### The sufficient_len descent tail

Premise: a search that saves a match below sufficient_len keeps walking the full 32-compare budget; cutting the descent at the first save past sufficient_len would shave steps without touching the saved set, since the tail only hunts candidates an already-sufficient match supersedes.

Probe: the same counters tagged every search step taken after a save past the row's sufficient_len, 48 at row 16 and 64 at row 17, with the ultra rows at 999 never qualifying. The pool read zero steps on json, text and skewed at 17, and 89,627 steps over 2,801 qualifying saves on dll100 at 17 against 208.9M total search steps, 0.043%.

Result: no volume exists in the class. The save block's sufficient_len break, at exact C parity, is the only sufficient-length cut the walk carries.

Falsified: the descent-tail cut as a lever.

### Branch-and-bound over the opt price table

Premise: a search is needed only where the DP could move, so a price-side upper bound — the incumbent price at a position against the best any skipped search could carry — would cut whole searches the way the price table already prunes literal-run stretches.

Result: the structure forbids the bound, three ways and independently. A search reaching past the DP frontier writes real prices into the MAX_PRICE sentinel slots holding positions beyond last_pos, so even a price-losing search changes the table by extending what the DP can reach. The immediate-encoding jump triggers on length alone — `longest > sufficient_len` and block-end proximity — with no price in the condition, so the bound cannot rule out a length only the search can reveal. And the longest match at a position is knowable only through the walk that would be skipped: the tree carries candidates, not lengths, so the bound would have to assume away the quantity it bounds.

Falsified: the class, on structure rather than measurement.

### Seed-local diet for the ultra first-block statistics parse

Premise: the btultra2 seed parse (`opt::run_block`'s `lit_length_sum == 0` branch) measured 18-21% of text l19 wall and over 30% on 1 MiB payloads, so a cut local to the seed path — reusing its tree for the main parse, cheaper seed knobs, skipping the discarded emit sink — would buy wall without touching the shared tier.

Measurement on 2026-11-22 (callgrind exit-probe decomposition on a 128 KiB text block-0 slice, plus timing probes around both parses of the 32 MiB text frame): the seed parse reads 216.66M Ir (the exit-after-minus-exit-before callgrind delta) and 15.2-16.9 ms of a 71.5-72 ms frame, 20.6% of whole-frame Ir (216.7M of 1052.6M); the seed feature's net wall cost is 14.5 ms against a no-seed encoder at 57.5 ms, because the seeded main parse of block 0 runs 7 ms cheaper than the unseeded one (13.4 against 20.4 ms). On a 1 MiB text head the feature costs 20% of wall (64.5 against 51.4 ms); on json and skewed the block-0 parse pair is 37.8 and 20.4 ms against 11.9 and 19.1 s frames, under 0.4%.

The decomposition falsifies the premise's "seed-local" framing: the frame-start seed parse is instruction-for-instruction the parse a no-seed encoder runs on block 0 — both start from the first-block price branch, an empty tree and the same rep, and the no-seed full encode's `get_all_matches` and `run_once` callgrind counts match the exit-after-seed profile's exactly (118,461,173 and 91,242,224 Ir; the profiles differ only by the 2.65M Ir entropy-and-frame-assembly tail). Every landed per-event diet — the DP bounds strips, live-field writes, u32 price sums, the fused resolve — therefore already applies to the seed parse, and its Ir splits like any block parse: 54.4% `get_all_matches`, 41.9% `run_once` (the mlen variant scan and its price terms about 22 points), 3.1% `update_tree`, with the discarded emit sink plus the per-sequence `update_stats` fold at 1-2M Ir, under 0.2% of text wall and below the interleaved A/B noise floor. The remaining candidates fail independently: tree reuse across the two parses breaks parity (libzstd's `initStats_ultra` rewinds `dictLimit`/`lowLimit` so pass-1 entries die below the window floor, the origin advance is the same invalidation, and the fill cursor diverges with prices so a kept tree would change the candidate set), and cheaper seed knobs or a smaller seed span change the seed's own sequence stream and through it the seeded prices. The wall anomaly is the corpus, not the seed: the rest of text.raw rides long-match DP jumps at about 20 Ir/B while a from-scratch block-0 parse pays about 1650 Ir/B, so block 0 (0.4% of bytes, parsed twice) carries 40% of frame wall and the seed parse is half of that pair.

Falsified: every seed-local cut. The seed's cost carriers are the shared tier's — the descent's per-compare class (fused u32 resolve, raw-pointer ring discipline; the chain-tier precedent measured -13% Ir) and the DP mlen scan — so seed-side wall moves only when those tranches move. Re-evaluate only if the seed's purpose or placement changes.

### Per-block measured price seeding

Premise: the opt rows' DP prices every candidate from statistics carried over from the previous block (`ZSTD_rescaleFreqs`' downscale) or from the fixed first-block seed, so a block is priced one block late. Deriving the price tables from the current block instead — a fast-row pre-parse, or a second DP pass that prices from the first pass's own emission — was to close the recorded opt ratio residues against the reference (text.opt −0.29% to −0.31%, json.opt −0.11% to −0.13%, skewed.opt −0.06%).

The ceiling was priced before any build, on `ada7e7ce`, 32 MiB bulk-st and dll100 single-thread, checksums off, sizes deterministic. Each block's DP runs twice, over a snapshot of the hash, tree and hash3 tables so the second pass differs only in its prices; every number below is the second pass's size against stock. Two seeding forms: (A) `OptState::reset()` ahead of both passes, so pass 1 prices from the block's byte histogram and pass 2 from pass 1's emission — C's `ZSTD_initStats_ultra` shape applied per block; (C) pass 1 on the stock carried prices, with its per-block emission delta installed as the price tables for pass 2, so the measured table comes from a well-priced parse; on the ultra rows (A) also replaced `ZSTD_initStats_ultra` at the first block, so their (A) deltas carry both effects. A self-check build runs pass 1, restores the state and the index, and reads byte-identical to stock on json, text and skewed at l17 and l19, which pins the harness and leaves the deltas as the price tables alone.

<!-- prettier-ignore -->
| cell | stock | (A) | (C) |
|---|---|---|---|
| json.opt | 4,487,001 | +7,312 (+0.163%) | +5,686 (+0.127%) |
| json.ultra | 4,519,442 | +75,905 (+1.679%) | +40,420 (+0.895%) |
| text.opt | 82,073 | −82 (−0.100%) | +6 (+0.007%) |
| text.ultra | 81,025 | −69 (−0.085%) | +71 (+0.088%) |
| jsonreal.opt | 2,758,683 | +1,829 (+0.066%) | +12,021 (+0.436%) |
| jsonreal.ultra | 2,631,253 | +4,442 (+0.169%) | +46,206 (+1.756%) |
| skewed.opt | 16,812,178 | not run | +594,034 (+3.533%) |
| skewed.ultra | 16,814,561 | not run | +665,108 (+3.955%) |
| dll100 l17 | 17,398,454 | −7,107 (−0.041%) | +60,113 (+0.346%) |
| dll100 l19 | 16,584,149 | −13,399 (−0.081%) | +68,668 (+0.414%) |

No form is a superset of stock, so no per-cell gate can arm one: the only gains are text at −0.10% and dll100 at −0.04% to −0.08%, and the same mechanism costs +0.13% on json.opt, +0.44% on jsonreal.opt and +3.5% on skewed.opt. The mechanism is coverage, not staleness. A 128 KiB block leaves most ll, ml and offset codes at zero, and `weight` is log-based, so a zero count prices an unemitted code at its cheapest and the DP then buys lengths and offsets the block never emits. Shapes whose per-block code alphabet is sparse against the accumulated table pay the most, in that order: skewed, the ELF payload, the real JSON records and the synthetic JSON; text is the only shape where a block's own sample prices better.

Falsified: the per-block measured price table as a ratio lever, and with it the premise that the opt rows' residues are price-lag artifacts — the ceiling is under 0.2 percent on every cell that gains and negative on every other, so the recorded text.opt residue is not in the price tables. The wall is a secondary non-starter: a second DP pass doubles the parse, which the frame-start seed decomposition prices at 96 percent of a block parse's Ir (54.4 percent `get_all_matches`, 41.9 percent `run_once`). No timing A/B ran, because the size gate closed first, and no source changed.

Reopening needs the opposite structure: the accumulated table as the prior for unemitted codes and a bounded block weight on the emitted ones, since this measurement says the carry's smoothing is worth more than the block's own sample.

## The deep ladder rows' effort curve (R135)

The census behind these entries is in [matchers](../perf/matchers.md) `## Deep ladder rows 14-22 (R135)`: six shapes at rows 9, 11, 13, 14, 15, 16, 17, 18, 19 and 22, exact bytes and single-threaded wall. On `skewed` every one of rows 14-22 is dominated by row 9 on both axes, by 4,542 to 32,368 B and by 112x to 1,249x the wall; on `jsonreal` rows 11 and 13-16 are dominated by row 9 by 25,420 to 221,555 B; on `dll100` row 11 is 3,395,687 B sparser than row 9 at twice its wall. The rows that hold their rung are the wide-alphabet ones: level 16 is 1.4 percent denser than row 9 on json, 10.2 on text, 8.6 on textreal and 11.0 on dll100.

### Deep-row retunes

The static retunes were priced on the census before any of them was built, and each fails on a different cell.

Row 16's tree domain sits at 4 MiB where rows 17-19 carry 8 MiB: jsonreal level 16 reads 2,966,556 B against level 17's 2,758,683 (7.03 percent denser) and json reads 4,594,108 against 4,487,001 (2.33 percent). The wall moves with it, 1.831 to 1.954 s on jsonreal and 3.286 to 3.785 s on json, and both cells sit at or ahead of the reference today (json.l16 x1.032). Refused: a 15 percent wall regression on a cell that is not a deficit to buy density a rung above it already sells, where the reference ladder inverts the same way (libzstd json l17 7.49 against l18 7.42).

Collapsing rows 18-22 onto row 17's knobs (searchLength 4, integer prices, S5) would read json.l18 at 4,487,001 B in 3.785 s against 4,519,168 B in 8.139 s, 32,167 B denser and 4.35 s faster, and it is still refused: the same collapse costs text 1.4 percent (567,429 to 575,765), dll100 4.5 percent (16,611,509 to 17,398,450), textreal 3.1 and jsonreal 1.4 to 10.0, so the ultra rung is a real ladder step on five of six shapes and json's inversion is the reference's own. Rows 16 at mls 5 and 22 at search_log 9 were priced and refused on 2026-10-24 above.

### The monotone effort grid

A compile-time grid asserting that each ladder row's effort parameters are monotone in the level was refused because the shipped ladder is not monotone by design: `min_match` is 4 at rows 16-17 and 3 at 18-22 (libzstd's btultra switch, with hash3 armed), the window is W26 at 16-19 and W24/W25 at 20-21 with LDM dropped there, and `sufficient_len` runs 48, 64, 64, 256, 512, 999. The assert would fail the build on today's rows, and bending the rows to satisfy it is a bytes-for-assertion trade with no measurement behind it. The geometry relations the const grid does prove stay the ones the table sizing needs; effort monotonicity is a measurement, and the census table is its record.

### The frame-level two-row escalation

The cheap-row-first escalation's ceiling is real and large: `skewed.l16` and `skewed.l18` carry 7.315 s and 14.366 s against the cheap row's 0.016 s, which is 5,440 ms of the pass's 9,194.6 ms summed encode gap. It is refused as a mechanism. The escalation it asks for decides on the cheap row's emission whether the deep row gains at least 0.5 percent, and that quantity can only be read by running the deep row, so there is no observable to escalate on and the form is exactly as expensive as running both parses. The cheap pass's own statistics do not substitute: R79 measured every live search statistic at 0.01-0.41 correlation with the per-block profitable budget and a six-feature model at out-of-sample R2 of 0.001-0.146. The implementable residue is the reopen condition's own collapse clause, a static content verdict, which landed as `DeepEffort`.

### The deep-row verdict's job sample (R138)

R135 resolved the deep rows' effort class at each state's first matching entry over that state's own window head, and the window head is the job's strip head only while the job window stays below the frame length. The rows 20-22 carry a 16 to 64 MiB strip, and rows 16-19 widen each job's window to the frame prefix when the opt LDM feed arms (`ldm_head_parses`: 128 sampled distinct bytes plus one strided 8-gram collision). On the non-feed rows the in-driver resolve therefore already samples the strip head per job. This lane priced the two forms the round's question named: the caller-pinned frame head, and an explicit strip-head sample at the job prefill site (the rows 5-8 `consider_row_attempts` site), which applies the class before the prefill instead of at the first matching entry.

Four 32 MiB fixtures were emitted through `emitframe` at level 16 with checksum on, `--workers 1` for the frame-head (ST) form and `--workers 4,8` for the job forms (the two worker counts share the 4 MiB capture grid, so their frames are identical). `narrowjson` is 8 KiB of the 16-symbol skewed class followed by `json.raw`'s body; `jsonnarrow` is 8 KiB of json followed by skewed's body; `dllskew` is 128 KiB of `dll32.raw` followed by skewed's body, the constructed feed-armed class; `dlljson` is 128 KiB of dll followed by json.

| fixture | w1 (frame head) | w4 current | w4 prefill-site sample |
|---|---:|---:|---:|
| narrowjson | 4,711,557 | 4,623,040 | 4,628,967 |
| jsonnarrow | 16,811,340 | 16,789,340 | 16,792,307 |
| dllskew | 16,784,310 | 16,784,620 | 16,764,301 |
| dlljson | 4,616,121 | 4,604,011 | 4,604,011 |

The pinned frame head is refused by the first row: the per-job resolve is 1.91 percent denser at the ST twin on a narrow 8 KiB prefix followed by json, and the MT job split explains 0.26 percent of it in the same direction (`dlljson` 4,616,121 to 4,604,011), so the per-job sample keeps a lead of at least 1.6 percent. The pin is the only form that makes the two grids agree, and the agreement it buys costs that lead on exactly the mixed frame the question exists for. The prefill-site sample is refused by the third row and by the corpus: it reads 16,764,301 against the frame-head current's 16,784,620, 0.12 percent under the 0.3 percent bar, and it costs the classes the in-driver resolve already samples: corpus `skewed.l16` mt4 reads 16,785,662 against 16,782,298 (+3,364 B sparser; `--workers 4` equals 8), `narrowjson` +5,927 B and `jsonnarrow` +2,967 B against the current resolve. The mechanism is the prefill itself: the early class change resizes the tables before the strip fill, where the in-driver resolve re-applies after the Opt fill, so the chain row scans a differently filled table. The sample's own price is not the blocker: `sampled_distinct` over the 8 KiB span is 1,638 strided byte reads (stride 5) and its bitmap, a few microseconds per job. The wall on the feed-armed class does move with the row swap, 3.8 s to 1.15 s at w4 (3.3x), so a bar that priced wall would take the form; the byte-identity half of the gate refuses it because the form also moves an already-per-job corpus cell.

Reopen condition: a shape whose narrow body loses at least 0.3 percent to the level's own row under a feed-armed frame head (skewed measures 0.17 to 0.19 percent across rows 16-22, so the class needs a new shape), or a strip-head sample form that leaves the non-feed cells' prefill timing and bytes intact.

## LDM integration

### Distance-keyed extension memoization

Distance-keyed extension memoization, an extend at (p, p-d) reaching length L proving the tail for a later probe at the same d inside [p, p+L), was simulated inside the `enc_counters` decomposition build on armed dll100 fastest and fast single-thread. Same-distance re-extension covers 0.0% of the compared bytes at every scan extend site on both rows, because the newest-wins tables resolve each hash hit to a fresh distance and the repcode probes rotate their offsets through the emission history. Only the offset-2 chains re-extend a covered distance, at 34% of their own volume, which is a few million bytes per encode. The memo table a real implementation would carry costs more than the chains it could serve, and the lever is closed for the scan side.

### Armed extend caps below the segment end

A byte-changing extend cap on the armed far-class rows, cutting an extend below the segment end to bound the gap-twin cost, was falsified by the same decomposition before any build. After the gap clamp folded into the compare loop (see [matchers](../perf/matchers.md)), the armed rows' remaining forward-extend volume is 41M bytes per encode and all of it is emission-clamped: every compared byte is a length the parse can consume, so a tighter cap trades emitted match bytes for time exactly as an acceptance-bar change would. The armed dll100 fastest row's 49.7% density lead over zstd-1 is the tier's product on that shape, and the sweep cost of defending a deliberate trade buys nothing the byte-identical cut already banked. The stock controls veto the unconditional form outright, with text's 17.1M rep0 extend bytes per encode concentrating in 131 MB-scale runs that are the frame's payload emissions. Extend cost per byte, the remaining 2x against `ZSTD_count`, is per-call entry overhead on a short-skewed mix and stays inside the falsified per-step-cost class.

### Dense dfast strip fill at MT job heads

A dense or back-filled dfast strip fill at MT job heads, in the FillGrid dictionary form or at full stride-1 density, was floated for the json.fast MT-versus-ST differential and is analytically dead with no build run. A window-length strip's stride-3 grid already saturates both tables, with l3 at about 700K inserts into 2^17 long slots leaving about 0.4% empty, and the small table's exponent is twice that. Per slot the newest-wins holder under stride 3 differs from the dense holder by at most 2 bytes of position, so candidate quality is identical while the fill triples.

The json.fast MT differential is not a strip-fill artifact. Our MT bytes are monotone in boundary count, with json l3 at 32 MiB reading ST 6,336,067, mt2 6,335,591, mt4 6,333,597 and mt8 6,331,112, because job-local entropy restarts and job-scaled block splitting win over the boundary costs. The -0.17 to -0.19% versus ST residue decomposes into our ST beating libzstd's ST at +0.05% while libzstd's MT recovers 0.23% over its own ST through per-job entropy restarts. Our ST already re-adapts per block, so the win cannot land twice, and the gap against libzstd-mt is 6.2 KB at mt8 and 8.7 KB at mt4, global and not boundary-localized, measured on 2026-09-18.

### Depth-0 price competition

Depth-0 price competition as the btlazy2 LDM integration injected each far candidate into the lazy selection like the chain row and added a miss-step clamp so the scan lands exactly on splits. dll32 best ST read 4,269,832, or 4,236,108 in the gap-parse form, at 16.0 s per iteration against chain-only 7.6 s, 2.1x slower. Instructions moved from 245.7G to 544.6G while `find_best` calls dropped from 4.93M to 3.97M, per-call from 50K to 137K, and perf put about 98% of cycles in `count_from`'s 8-byte equal-run scanner, with whole-encode scanned bytes moving from 241G to 540G.

The tree's parse after a far win resumes at the far twin's divergence point, where near twins still agree for megabytes, so every post-resume search pays near-block-cap extensions against them. The stock parse only searches at its own tree-divergence points, where the first scan is short by construction, and the clamp compounds the cost by capping miss steps to split granularity. C's lazy-family LDM emits candidates wholesale through `ZSTD_ldm_blockCompress` and parses only the literal gaps, precisely so the tree never touches the duplicated mass. Price competition stays in the opt parser, which visits every position anyway.

### C-parity gap-parse seam

A C-parity gap-parse seam on the chain row, emitting exactly as stored with no backward extension at the split, C's `curr > nextToUpdate + 1024` catch-up bar and no offset-2 chain after the emission, was compared with the plain seam at dll100 st 19,853,210 B. Backward extension into the pending gap literals restored +26.5 KB, because the gear split lands mid-match for misaligned twins. Dropping the 1024 bar restored +44 KB, because interior catch-up of at most 512 B is never behind the split and the mid-size population's 64-300 B twins need their tails indexed for later in-reach chain matches. The offset-2 chain restored +39 KB. dll32 tracks the first two at -1.8 KB and -853 B and is flat on the third. The btlazy seam's C parity is not the chain row's optimum, because the row's own emissions backward-extend and ride rep1 and its chain, unlike the tree, can use interior-tail entries at in-reach distances. Wholesale emission changes what the seam owes, and each deviation pays for itself in bytes.

### Miss-step clamp on the gap-parse scan

The injection model's miss-step clamp on the gap-parse scan never stepped `pos` over the next split, keeping the scan from overshooting a candidate. It was built and A/B'd, and the dll32 and dll100 ST frames were byte-identical to the unclamped build. In the gap-parse model the split is never probed, and the overshoot only skips literals of the candidate's own literal run, which the wholesale emission takes regardless. The clamp existed to land the scan on the split for injection, a consumer that no longer reads it.

### Indexing the LDM match interior

Indexing the LDM match interior into the lazy tables, with no `ZSTD_ldm_limitTableUpdate` cap at the gap-parse seam, moved dll32 best ST whole-encode scanned bytes from 6.7G to 1,592G at 26.5 s per iteration, worse than the falsified depth-0 form, and C's cap restoring it to 6.7G and 0.61 s with tables catching up at most 512 bytes. Freshly filled interior entries sit exactly at the near-twin period behind the resume point, so the first bucket candidates scan to the segment cap. The interior is already far-matchable history through the LDM table itself, and the lazy ring gains nothing but the worst candidates.

### Always-on balanced LDM

LDM as an always-on balanced candidate source probed every generated split at a minMatchLength of 64 and window W22. Corpus speed read json -15%, text -31% and skewed -43% in an interleaved manual A/B over 3 rounds, for zero ratio change, because json has no 64 B repeats and its far class is 32-63 B fragments, text's far tiles ride rep0 chains within reach, and skewed has none. The split pass costs about 9 cycles per byte measured, through the gear chain, a 64 B xxh64 per 64 B and two random-write arrays. A candidate source may not tax shapes that never win, so LDM ships size-gated at inputs of 64 MiB or more with a quiet latch and canary revival in [matchers](../perf/matchers.md).

### LDM inside the chain reach

Probing LDM candidates inside the chain's reach with no offset filter cost text 30% at parity ratio. Every split's far read plus the miss-step clamp stopping the scan at each candidate lost to chain and rep incumbents. LDM's exclusive class is offsets beyond the chain reach, because in-window candidates are duplication, and the modal repeat distance, dll's 1-2 MiB, is already served by the newest-wins heads.

### LDM minMatchLength 32

Lowering the LDM minMatchLength from 64 to 32 to carry json's 32-63 B far class grew json by 13 KB at equal reach, because the far fragments are net-negative and supplying more of them loses size. dll100 at small reach was also worse. json's far class fails its own offset price, and the 64 B window is the right bar for this tier's far candidates.

### Content latch for the split pass

Two content-latch variants for the split pass were tried, K=16 with no horizon and a canary every 8 MiB. dll100 moved from -11.4% to -3.5%, because the first far class is only reachable at least 4 MiB in, and sparse canaries miss the 4-8 MiB class entirely on dll32, with the ratio back to baseline. A latch that fires before the class can exist, or a canary too sparse to find it, deletes the feature. The horizon that counts quiet only past the reach plus 1 MiB canaries keeps dll100 at -9.75%.

### Pre-horizon fill-only generation

Pre-horizon fill-only generation for the mid-size gate extension indexed splits without matching below the reach horizon, on the premise that no candidate can survive the filter there so fill must be byte-exact. dll100-ST moved -41 B, because generate is not fill plus emission. A raw in-span candidate advances the anchor and triggers the overlapping-pattern re-arm, so the gear hash samples different positions downstream and table content diverges even when every sequence dies in the filter. The anchor and re-arm path is part of the split-sampling semantics, not the emission side, so any change touches the W26 population's bytes, which are frozen. The pre-horizon tax stays and is bounded by the alphabet gate instead.

### Win-keyed canary revival

Win-keyed canary revival for the mid-size population revived only when a canary candidate actually out-lengths the incumbent instead of on candidate existence. dll32 moved from -19.7% to -13.5%, with ramping far regions reviving late, while skewed stayed at about -35%. Low-alphabet candidates transiently win the injection with `ml > best_len` and are displaced by the lazy walk without ever emitting, so quiet resets either way. `ldm_won` is an injection-time flag and not an emission flag, and revival keys cannot separate a candidate that exists from one that pays on low alphabets. The alphabet gate is the discriminator that works, and both directions were measured the same day.

### LDM mid-size arming at W24

LDM mid-size arming at W24 with 16 MiB sources, using dll16 as the first 16 MiB of dll32, moved dll16 from 2,930,674 to 2,914,632, -0.55%, at -6% speed. The win concentrates where the source spans its far class, because dll16's 4-16 MiB twins are too sparse inside a 16 MiB window and the pairs that pay sit at 16-32 MiB distances present only in dll32. The bar stays at 32 MiB.

### Chain reach shrink on the json premise

Shrinking chain reach on the json premise that LDM carries the tiles produced json sizes byte-identical with LDM off at every reach, from 4720677 to 4661039, and text identical at all reaches because its tiles ride rep0. The json shrink curve is a pure chain-reach effect, since the far chain candidates were net-negative, and LDM coverage is not involved, so the LDM-carried-tiles premise is falsified. The shrink itself is a real chain-only lever, at json -1.07% size and +60% solo speed at W18, blocked only by dll needing reach W22 at +4% at W20.

### Near-twin displacement latch

A near-twin displacement latch for the chain's far candidates instrumented `chain_search` so that when the best was far, above 4 KiB, it checked whether a near best below 4 KiB sat within +2 B, then latched a shrunk reach per block when far-best searches were near-twin covered. After fixing the instrumentation so the near best is captured before the first far candidate overwrites it, json reported 99.4% of far-best searches near-twin covered, yet the shrunk parse won net on both axes. The classifier is decoupled from the benefit direction, because json's far-candidate harm is parse-level, through displaced repcode history and literal-flow differences over the whole block, and not per-search length myopia. Per-search accounting cannot price it, and only a real second parse measures the trade, which landed as the prefix dual-parse probe in [matchers](../perf/matchers.md).

### Far-search frequency latch

A far-search frequency latch for the reach decision, following the LDM quiet-latch pattern, counted far-best searches per block and shrank when the count said the far class was absent. json had about 119K far-best searches per block against dll's 50-150K, so the distributions overlap end to end. Both classes search far densely because the chain probes whatever its reach admits. Whether the far class is present is about what the far candidates cost the parse and not how often they win, so frequency carries no signal, the same conclusion as the near-twin latch.

### LDM split fingerprint

Deriving the LDM split fingerprint from the gear fold at the trigger, through `mix64(fold)` or a patched `mix64(fold ^ oldest_lane*K)`, moved dll100 no-latch size from 20,806,075 with xxh64 to 21,126,156, +1.54%. The latched number stayed at -0.013% and the table simulation showed parity, with 12 against 25 false checksums per 1.6M splits and 1017 against 1037 twin misses of 554K. The unpatched fold also collides outright on oldest-byte differences whose table entries share parity, because the difference survives only in bit 63, which the trigger mask forces to zero, covering about 50% of byte pairs. A fingerprint correlated with the trigger condition shifts with the split placement, so the candidate stream differs systematically in exactly the low-yield regions the latch would kill, and the simulation models the table and not the anchor and skip cascade through the parse, so it cannot see it. The landed 8-lane window fold is trigger-independent and tracks xxh64's unlatched size to -0.04%.

### Cheaper split fingerprint alone

Cheapening the split pass by compute removal alone, swapping xxh64 for any cheaper fingerprint while keeping everything else, cut dll100 instructions 4% but left wall flat across interleaved rounds. The pass is bound by random 8 MiB-table traffic in the bucket scan and insert, not by fingerprint arithmetic, and the out-of-order engine hides the serial-multiply chain under those misses. Instruction deltas are necessary but not sufficient for armed-LDM wall gains, and the wall came only after the gear chain's per-byte serial add was broken by 4-byte re-association and the scan's per-entry op count was cut through the AVX-512 checksum mask.

## Emit, entropy and job boundaries

### Emit skipping inserted positions

Skipping positions already inserted by scan pairs, as idempotent insertion, changed the output and raised instructions +2.6% after the fix. Insertion is not unconditionally idempotent, because hash-collision overwrites during backward extension matter and redundant reinsertion restores slot values, and the cost also exceeds the benefit.

### Naive Predefined and Repeat thresholds

Naive Predefined and Repeat thresholds in `choose_table` had negligible effect. The cost-comparison approach through the selectEncodingType port plus repeat mode later handled it, and naive thresholds should not be used.

### Store gate on average literal entropy

Pricing the store gate by average residual literal entropy, feeding back bits per byte per block with the gate `ml*cost ≥ ilog2+7`, read text.balanced 346, -6.5% against zstd-6, and json +16%. The average anti-predicts, because text's residual stream is hyper-skewed at about 0.2 bits/B, since the matcher hoovers up everything matchable, yet text wants the loose gate. The displaced literals' marginal cost, their code length under the block's Huffman table, is the right price and is the implemented form.

### Sampled entropy decision

Reusing the probe pass's about 2016 sampled bytes as a count histogram with a Miller-Madow estimate for the table-strategy gate, and dropping the exact pass, was falsified on paper before building. The MM correction fixes the estimator's mean, about 8.000 for uniform, but not its spread. The standard deviation of a 2016-sample plug-in entropy over 256 bins is about 0.11 bits, so the 7.97 bar sits at about 0.3 sigma, a per-block coin flip. That is the exact failure mode the opt gate's exact histogram was built to kill at its measured 3x. Sigma scales as 1/sqrt(N), so a clean 6-sigma margin needs about 1M samples, which is the whole block. The exact pass is mandatory at every level, and its cost can be cut only through better binning, never through sampling.

### Gate-extension placement

A gate-extension placement hunt used 4 builds: a watermark store in the 3 scan-loop epilogues, gap-side-only bookkeeping with catch-up before and after the scan loops, and a struct-tail field. Every build's instructions rose +0.1 to +0.5% on text cells, yet cycles rose +3 to +8% on exactly one fast-tier cell, and which cell moved with the build, with fastest on the gap variants and dfast plus chain on the epilogue-store variant. Branch misses and icache misses measured equal, so the loss is pure scheduling and decode placement. This confirms the layout-lottery lesson at instruction parity: even zero-touch scan bodies re-roll the dice, and the perturbation enters through the per-block dispatch path and outlined-function placement. No placement dominated across 4 tries, and the variant shipped with one bad cell at text.fastest -7% wall, still 12% ahead of libzstd-1. Do not chase per-cell wall with source-order or field-order tweaks, because each is a fresh roll and not a fix.

### Ultra job-boundary seeding with the strip reachable

Ultra job-boundary statistics seeding with the strip reachable ran a throwaway parse of `[job.start-K, job.start)` against the prefilled strip to warm the job's `opt_state`, at K of 128 KiB and 1 MiB. json.ultra.bulk-mt moved from -1.85% to -1.92% at K=128 KiB and was worse at 1 MiB, recovering none of the boundary loss. The boundary cost is a price-feedback basin and not a calibration gap: a BASE-priced parse with the 8 MiB strip reachable picks near-offset and ll0 chain shapes and `updateStats` reinforces them, so stats sampled from more reachable-strip parsing deepen the wrong basin. The seeding that works re-bases the window to the span itself, an empty-window frame start that landed on 2026-09-12, because sampling the right distance classes is worthless if the seed parse itself runs in the wrong shape.

### SeqStore cursor emission

Emitting outputs as raw seqStore cursors, with a block-start reserve in `start_matching_codes`, lit and seq cursor fields replacing the `literals` and `seqs` Vec fields in TableEmit and DfastEmit, and `push_seq_packed` writing through cursors with lengths committed through `set_len` at the tail, was byte-identical under the full-ladder dump. gungraun read fastest Ir +0.2 to +0.6%, with random +1.5% because the extra work is in the miss path, and fast Ir exactly unchanged, while wall read json.fastest 540 to 532-538 and json.fast 391 to 374-375, -4% and reproduced twice.

The premise that Vec fields pin 6 registers is false. LLVM already rematerializes the len and cap at the cold emit sites, so only the two pointers were live, and the cursors codegen to the same two pointers, with fast's identical Ir as the proof, leaving no spill traffic to reclaim. The block reserve plus the reshuffled allocation added miss-path Ir and rolled the layout die, giving fast -4% at unchanged Ir. libzstd's seqStore discipline is enforced by an outlined `ZSTD_storeSeq` behind one pointer, and with `inline(always)` emit LLVM promotes any cursor back into registers, so memory residency is unreachable on this route. The outlined-emit variant would pay per-match call overhead on json's about one emit per 16-30 B density before any speculative win.

### seq_codes bit-scan tails and the cold-outlined wide path

Replacing `encode_literal_length` and `encode_match_len` interval-compare tails with bit-scan ladders over the code metadata (the 64+ literal and 131+ match tails are exactly `base = 1 << log`, `bits = log`, `code = 19 + log` / `36 + log`), alone and with `pack_seq`'s wide path cold-outlined behind the fast path, was byte-identical and measured twice against the shipped per-sequence emit diet. Alone: fastest json +1.16% and text +0.85% Ir, fast +0.69% to +1.87%, balanced -1.66% to -1.73%, best and opt mixed. With the cold outline: fastest text -6.49% against the shipped hunks' -3.40%, but json -5.24% against their -6.04%, opt +0.06% to +0.24% against their -0.12% to -0.34%, and best json +0.33%. The tails sit inline in every scan body's emit path, so both variants re-roll the saturated loops' code layout, and the readings are placement-dominated in both directions: the balanced and skewed gains (skewed best -1.3%, opt -1.5% alone) are the real semantic tail win, but no variant shipped without a regression elsewhere. Reopen only with a code-layout story that keeps the wide path out of the hot bodies without moving the fast path, and bisect per hunk.

### Strip retention cap without seed confirmation

A Fast strip-prefill retention cap without seed confirmation grew text.fastest bulk-mt8 from 108607 to 163586 B, with ratio 309 to 205. One job's strip tail carried a 194-byte duplicated statement at offset 2244, the nearest-first seed picked it over the 441226 tile period and burned its budget, and with the head entries capped away the job had no far candidates at all, while other jobs stayed at parity because the seed carried them. The retention and churn model of about 8 head inserts buried per slot holds only for aperiodic content. A period-close-to-window corpus's period-old twins hash their slot once per period and survive newest-wins, so the strip's far-match payload lives in both the table's lucky head entries and the seed. Cap one only when the other is confirmed to carry the class, and both landed together in `3ba7335` and `27e8d52`.

### Shared derived verdicts for self-fill

Shared derived verdicts for the fast-row self-fill's span passes, computing `strip_is_uniform` and the gate probe table once per region and folding per job, were tried as the dll100 wall lever. The uniform scan is about 0 on real data, with jobdecomp `uniform_ns` at 0.02 ms over 40 jobs because AVX-512 early-exits on the first mismatching 64-byte block, and the gate replay's probe table is a last-writer-wins fold over a span-relative segment grid whose job offsets differ, so no byte-exact cross-job derivation exists. The earlier bandwidth-bound framing was wrong twice over: the wall was the gear-scan loop itself at 43.5% of job time, with `gear_feed` at 32.6% of process samples and spilled-checkpoint asm at about 7 uops per byte, and the only shareable quantities, the position-pure split values, are shareable precisely because the gear state forgets everything older than 64 bytes. The landed shape parallelizes the scan per job instead of sharing across jobs, in [matchers](../perf/matchers.md).

### Intra-job software pipelining of parse and entropy emission

The idea deferred block N's entropy emission so its ALU work would fill the memory stalls of block N+1's parse on the single-thread deep rows, whose walks run at IPC 0.54 with one memory latency per step. The R118 span probe was ported to the ST path (job_trace `match_ns` around `start_matching_codes`, `entropy_ns` around `encode_staged_block`, the jobdecomp "stage split" line) and the split measured on the 32 MiB corpus, ST bulk, before any lever build. The premise failed by an order of magnitude: the recorded 10-13 percent entropy share is dll400 l9 MT job time, and ST deep rows are parse-dominated, so the emission the pipeline would hide is under 1 percent of wall on every target cell:

| cell | match ms | entropy ms | wall ms | entropy % |
|---|---|---|---|---|
| json l13 | 1308 | 10.6 | 1318 | 0.80 |
| json l17 | 4239 | 10.0 | 4258 | 0.23 |
| json l19 | 11540 | 10.1 | 11573 | 0.09 |
| text l13 | 30.3 | 0.22 | 31.1 | 0.72 |
| text l17 | 35.5 | 0.20 | 36.5 | 0.55 |
| text l19 | 77.1 | 0.21 | 78.1 | 0.27 |
| skewed l13 | 5582 | 35.0 | 5618 | 0.62 |
| skewed l17 | 9275 | 13.9 | 9289 | 0.15 |
| skewed l19 | 17379 | 14.6 | 17460 | 0.08 |
| dll32 l13 | 856 | 7.8 | 864 | 0.90 |
| dll32 l17 | 1371 | 10.5 | 1401 | 0.75 |
| dll32 l19 | 2286 | 10.7 | 2315 | 0.46 |
| dll32 l9 (control) | 172 | 8.9 | 189 | 4.7 |

The residue `wall − match − entropy` is at most a couple of milliseconds, so no unmeasured emission work sits outside `encode_staged_block`. Even a perfect overlap hiding 100 percent of the entropy stage caps below the 3 percent bar on every deep cell, and the l9 control reads 4.7 percent, so the idea is dead before a prototype: no interleave shape converts a sub-percent term into a 3-percent wall win.

Two design-review findings stand for any reopening. First, block-granular interleaving cannot produce the overlap at all: a deferred block's emission is tens of thousands of instructions against a reorder window of a few hundred, so only emission chunks woven into the parse loop's walk steps would fill the stalls, and the tail-of-emit against head-of-parse adjacency the serial order already has is all a block-level reorder ever buys. Second, the deferral is not byte-identical by construction on this tree: the raw-fallback repcode restore and the pre-split savings' `note_block` must complete before block N+1's boundary decision and parse, so an exact deferral needs the fallback verdict — the compressed size — before that parse, which is the emission itself. The `note_literal_costs` feedback is not a blocker: the raw fallback does not roll it back today, so applying it eagerly before block N+1's parse matches the serial order exactly. Killed R119 (2026-11-20) at the span measurement; the probe lives on branch `r119-pipe`.

## Dictionary-frame rows

### Chain-hash width on dictionary frames

Applying the 4-byte chain-hash width alone to dictionary frames, with an accept bar of 5, the offset-pays gate on and walk depth doubled, grew the fixture -5 from 8,708 to 8,736, +28 B, and -9 from 8,442 to 8,451, +9 B. The 4-byte classes bury the 5-byte twins the accept bar would take, and the twins the CLI converts at ml=4 with 2^11-2^13 dict offsets sit behind the pays gate. Every lazy-family knob is contingent on the others, with the joint result at -190/-183 B recorded in [encoding](../perf/encoding.md).

### Chain walk depth x16

A chain-walk depth of 16 on dictionary frames, beyond the landed 8, moved -5 from 8,518 to 8,499, -19 B, and -9 stayed byte-identical at 8,259. -9 saturates at 8 and is already past the CLI, while the remaining tail is -5 only, below 0.3%, and doubles the walk attempts. It is recorded as bounded headroom and not landed.

### Oversized dfast match tables

Oversized dfast match tables on dictionary frames at 4 logs above the row's sizing, tried on 2026-09-18 as an anti-shadowing substitute for C's frozen-CDict and fresh-CCtx dual-table probe, recovered -19/-23 B summed on fixture -3/-4 raw. Size alone recovers a sliver, because within one block the payload's own inserts still overwrite the dict twins' slots, which is the burial the dual table exists to prevent. The split-table probe is not worth porting for under 25 B, and the width-4 short hash plus dense small fill in [encoding](../perf/encoding.md) were the real levers.

### Frozen-dict-table dual probing

Frozen-dict-table dual probing ported libzstd's dictMatchState attach, snapshotting the post-fill tables and falling back to them when a payload insert shadows a dict twin, and it also tried CDict-geometry oversized dfast dict tables at 2^17/2^17 against the srcLog-clamped 2^16/2^15 and dropping the dfast dict fill's `acquire_seed`. The three changes recovered -4 B, -2 B and 0 B summed on fixture -4, about 6 B combined. Candidate coverage was already complete after width 4, with `seqstats` showing `missed_ref_matches=0`, and the residue was cParams table selection, where the payload rows of at most 16 KiB swap strategy class, landed in [encoding](../perf/encoding.md). The earlier oversize falsification's stale 5-byte-hash premise did not matter, and the width-4 retry loses the same way.

### Opt rows 11 and 12 on the dictionary swap

Using the at-most-16 KiB clevels opt rows verbatim at 11 and 12, with btopt at S3/S4, T12/T24, mls 4/3 and integer prices, on the dictionary swap grew fixture -11/-12 raw by +7.3/+6.9, worse than the unswapped Row matcher at +4.6. The table's row knobs are speed and tuning choices for libzstd's parser and not ours: integer prices lose 2.4 points, with ultra at the same S and T at +5.1/+4.4, and the T12/T24 early stop loses another 1.5-2 points, with T999 at +2.9. The swap lands with ultra, T999, mls 3 and an S floor of 4 in [encoding](../perf/encoding.md).

### Insert budget on dictionary tree fill

Raising the insert budget on the dictionary tree fill to insert_log 8 or 12 against the row's searchLog, and raising searchLog past 4 to 5, 6 or 8 on the swapped opt rows, produced byte-identical output at every probed value. The 16 KiB dict's tree exhausts its candidates at 1<<4 compares, so the fill budget and search depth are not binding on this payload class. The knobs stay at the table's rows from 13 up.

### Mid targetLengths on swapped opt rows

Mid targetLengths of 64, 128, 256 and 512 on the swapped opt rows read -12 raw +2.9 for T999 against +2.9 to +3.5 for T256 to T64, monotone toward 999. The DP's early-stop jump never pays on dictionary frames, because long dict matches make the accepted-jump path common but suboptimal, and every row at T 12-512 loses to the full DP.

### btopt-DP density behind the -11/-12 residue

A btopt-DP density behavior behind the -11/-12 raw residue, where the CLI's own -11 was denser than every row we could express, does not reproduce. On two fresh seed-42 fixtures at 70/54 and 76/48 with the same recipe, our swapped rows were ahead of the CLI's -11 by 73-144 B, and ahead of its -16/-19 by 143-249 B, while the CLI's internal btopt-beats-btultra2 ordering itself reproduced at 8059 against 8164, measured on 2026-09-22. The earlier number rode the own-dict pairing, because dict content quality swings about 440 B across train splits, dwarfing the 45-200 B parse-gap class. Do not re-scan the opt DP for it.

### hash_log 16 on small-dict chain rows

hash_log 16 on the small-dict chain rows, against the landed H15, was byte-identical to H15 on both fixtures. 32 KiB of 4-byte classes over 64 KiB buckets is already collision-free at H15, and only the H14 dilution was binding.

### Depth and lazy settings on small-dict chain rows

Depth 128 and 256, plus 512 for row 8, with lazy 3 on the small-dict chain rows under the landed fills, was byte-identical at every probed value, re-confirmed after the ring, hash and fill fixes. The candidate set is the binding constraint once fills are libzstd-shaped, not the walk budget, and the rows keep 64/64/256 with lazy 2.

### Two-state candidate-set split

Porting the CLI's two-state candidate-set split was meant to close the -7/-8 residue of +9 to +16 B, with CDict-attach semantics where the dict's tables live in their own match state, the local chain is walked first, the dict walk uses the remaining attempt budget and a strictly longer match replaces. It does not reproduce under the trainer. On the fresh 3-seed fixture, -7/-8 were ahead at every pairing, with cli-raw 0 to -13 B and ours-fmt -26 to -64 B, and the only behind cells across 8 seeds were ours-raw seed-33 at +7 to +10 B, inside the pairing's plus or minus 20 B split variance. Per-file decomposition shows 7 of 10 losing files with zero missed ref matches, and the 3 events are same-position alternate picks, either a longer match we emit or a farther 22 B match that libzstd's own depth-2 gain compare would reject. The two-state structure changes tie and priority order only on these rows, and there are no absent candidates to port. The -6 against 7/8 pairing decay is the CLI's row ladder self-improving about 22 B from lazy mml3 to lazy2 mml3, against our tuned rows 6-8 that emit identical bytes, so it is row-power alignment and not a candidate-set gap, measured on 2026-09-23 and recorded in [encoding](../perf/encoding.md).

### Skipping the emit's covered fill

Skipping the emit's covered fill below the scan's insert frontier with `from_abs = max(start, filled_from)`, the frontier-skip form of the greedy self-reference fix, landed as `23dd5bce` and was reverted the same round. On a 3-seed fixture at 86/54 with the same dict on both sides and the `a1c7a7cc` reference build, every dict row regressed. Chain rows lost -4 to -8 by +14 to +81 B per seed and level across all four dict pairings, including the cli-raw and cli-fmt cells the branch's own 76/48 fixture had measured as improved, and opt rows lost -11 to -16 by +144 to +452 B.

The skip removes more than the self-link. The scan's rep-probe advance of `pos = probe` leaves positions never inserted, and the re-inserting fill was the only thing that ever covered them. Opt walks probe far past the emission start, so the skip also drops the interior fills wholesale. The corruption diagnosis stands, since a Python replay proved the self-referencing slot, and the closable shape is insert-every-position-exactly-once: fill the rep-advance holes without re-inserting heads, following libzstd's `[nextToUpdate, ip)` catch-up discipline, and not frontier skipping.

The exact-once form landed on 2026-11-05 on the dictionary-armed greedy row alone: the scan insert keys the searched position (the rep-advance hole and the phantom entry gone, the advanced position riding the covered fill as its first insert) and the covered fill starts at the insert frontier, with lazy rows keeping their bytes. On the fresh three-seed fixture the A/B read -412 to -501 B per level-4 cell at every pairing and seed and every other cell stayed byte-identical, so the skip's greedy-row regression lived in the rep-advance holes the exact-once form fills, not in the skip itself; the skip alone stays falsified for the lazy and opt rows. The landing record is in [encoding](../perf/encoding.md).

### Fast-row LDM at the mid-size bar

Arming the fast rows' LDM at the mid-size bar of 32 MiB, the chain row's `LdmArming::Frame` class, so dll32-bulk joins the far class is impossible to keep byte-identical. The corpus, where json, text and skewed die at the alphabet gate and random never emits a candidate but passes it at 256 symbols, and dll32 are indistinguishable at the only decision point that matters. The frame header is serialized before any block parses, and the window must widen because offsets above 2 MiB are illegal under the stock W20/W21 header, so random's header would move with dll32's. Header-time decisions can only key on declared geometry and not content, so the falsification stands for every decision made after the header serializes. The workable shape is to decide before it, and that screen landed on 2026-09-24 as the pre-header far-class screen over the head sample in [matchers](../perf/matchers.md), where the earlier bar was the full 64 MiB window, which separates by size alone.

### Rep-probe gate evidence and dispatch forms

Two forms of the repcode-probe liveness verdict (the landed lever is in [matchers](../perf/matchers.md)) measured worse before the landed shape emerged. The first evidence form accumulated calls and repcode finds per search inside the block loop: two memory-rounded counters per search cost json.best +1.45 and text.best +1.24 percent whole-encode Ir, the register re-roll class paid on the armed shapes for a gate only the dead shape needs. The bridge-side scan over the block's emitted sequences pays per sequence instead, outside the finder. The first dispatch form avoided the twelve-arm monomorphization by holding the verdict as a `DubtFinder` field and branching to a `find_best_cut` twin at the wrapper: the field and dispatch perturb the finder struct's layout and call shape, and every shape paid a uniform instruction inflation — json 296.07M against the landed form's 289.42M, text 156.43M against 152.44M, skewed 282.68M against 275.44M, plus 2.3 to 2.6 percent each — which is the re-roll signature at whole-function scope rather than the mixed-sign layout lottery. The const-parameter split, which leaves the full form's source untouched, is the only form that compiles the armed shapes at parity.


### The balanced row's volume premise (R131)

The R131 lane N split of the balanced cells (the record and the tables are in [matchers](../perf/matchers.md)) kills the premise that their x1.09 and x1.30 wall gaps are removable volume inside the row matcher. Whole-program callgrind on 8 MiB real slices at level 9, with the row path's events counted on both sides on the same pass, reads the matcher at or below libzstd 1.6.0's cost: 392 against 534 Ir per search and 50 against 88 per verified candidate on jsonreal, 439 against 503 and 44 against 56 on textreal, at 0.5-0.8x the searches and 0.85-0.93x the comparable events. The whole-encode excess on both slices is the `RowHead` cold-start head, 184.3M and 417.5M Ir (24.7% and 18.6%) where libzstd runs none, and that head is a class verdict's ratio buyer (the generated `text` shape at +2.5% size without it; textreal and jsonreal read +0.080% and +0.058%, corrected in R132). Nothing in the row body can pay back 20% of an encode, so a further balanced-row attempt is class-policy or head work, not matcher codegen.

The candidate-buffer initialization was the only fixed per-search cost left, and its first form regressed. Reading the uninitialized prefix back with an index loop (`for i in 0..n { cands[i].assume_init() }`) cost 767,780,697 Ir on the jsonreal slice and 2,346,594,470 on textreal against the 746,791,301 and 2,249,053,379 baseline, +2.81% and +4.34%, because the bounds check and the per-slot load outran the 4-5 removed zeroing stores. The slice-read form landed. This is the same register re-roll class the tree rows recorded: the zeroing removal is 6.2M and 23.0M Ir, and the way the prefix is consumed decides whether the roll pays.

Three further shapes are ruled out by the same tables. Folding the sentinel filter (`entry & POS24_MASK == 0`) into the distance compare saves two instructions per consumed bit but is unsound: the sentinel's resolved distance is `pos + 1` modulo the 24-bit domain, which lands inside the reach whenever the position domain wraps, which is the case the explicit filter exists for. Removing the `attempts.min(CAND_CAP)` clamp would save two instructions per search but deletes the only bound that keeps the candidate buffer inside `CAND_CAP`. The packed-tag mask costs 25 Ir per search against the byte-tag row's 13, which is the packed entry form's own recorded trade (one cache line per search against two vector ops per tag chunk); un-packing the tags would move the entry form and the bytes' domain, so it is not a volume lever.


### The balanced row's head-side forms (R132)

The R132 lane B price of the `RowHead` head (the phase table is in [matchers](../perf/matchers.md)) bounds the three documented head-side forms before any of them is built, and leaves the class cut as the landing. On 8 MiB level-9 slices the head's nine-block pass is 180.2M Ir on jsonreal and 408.1M on textreal, of which the DUBT search is 70.4% and 76.0%, the S4 fill 6.6% and 4.0% and the block driver plus seq emit 8.4% and 11.3%, with the handoff another 26.0M (22.0 Ir per position) on both and the whole head plus handoff 27.4% and 19.1% of the encode.

The fill is already lazy at 11.5-14.7 Ir per byte: `fill_to` advances to the next search position, so a head that stopped its S4 fill earlier would stop searching there too. The handoff is one dense scan-equivalent row fill over the same span, and it is load-bearing: an ablation that drops it (bytes change, pricing only) moves whole-encode Ir by -15.8M on jsonreal and -46.2M on textreal, where the 26.0M symbol is the direct term and the remainder is the knock-on parse difference, so the head region cannot be handed over more cheaply by quantity. Fusing the row's insert into the tree's fill pass removes only the position-loop overhead: the two fills hash the same bytes into different tables (`hash5` into the H20 heads and its ring, `row_hash_at` into the row buckets) and both stores remain, 22.0 Ir per position for the row insert against the tree's 11.5-14.7. Sharing the row's history therefore cannot remove a pass; it can only co-schedule one.

The remaining 70-76% is the tree's per-search volume at `HEAD_KNOBS`'s ratio-pinned S4 depth: 119,667 and 398,209 searches at 2.81 and 3.48 descent compares, 2.43 and 2.12 unsorted-walk steps and 1.44 and 1.12 batch-sort descents each. That per-event codegen is the class R131 lanes B and F already falsified (the compare prime and the distance-domain resolve landed, the descent restructurings, the fused asm kernel and the register re-rolls are recorded above and in the tree rows' sections), so no head-side form reopens it.

A per-class cut needs a discriminator, and none exists on the head bytes. The head's own ratio buyer is the generated `text` shape at +2.53% size, against +0.080% on textreal and +0.058% on jsonreal (the R131 record's "+2.5% textreal" was that shape). An exact-twin scan over the first 128 KiB, latest-wins 8-byte keys at a 64-byte stride with the forward common length bar swept from 32 to 512 bytes, reads 0 hits on both `text` and textreal at every bar above 32, the 64-byte form reads 0.05% against 0, and the densest class is jsonreal at 0.24% and 1.17% - so the alphabet bars and the twin screens cannot separate the shape that pays from the one that does not. The landed cut is therefore per class (`BALANCED_ROW_HEAD_COLD_START`), recorded with its per-cell delta rather than screened.

### The Best tier's cold-start band (R132)

The round map expected a cold-start head on the Best, Opt and Ultra rows, and the audit in [matchers](../perf/matchers.md) finds none: `LEVEL_PARAMS` arms `dubt_head` on row 9 alone, and the Opt/Ultra rows carry no cold-start phase. The one remaining band is the Best tier's `BT_DENSE_LIMIT` probe step (rows 13-15), and cutting it to the steady ramp is refused by its own pricing. On 8 MiB level-13 slices the band is 5.39M Ir on jsonreal (0.395% of the encode) and 2.87M on textreal (0.078%), the search and driver plus emit phases at 70.3%/17.6% and 74.9%/18.4% of the band-only 512 KiB prefix, and the cut saves 11.9 and 7.1 Ir per head byte. Those bytes are not free: the cut ends sparser by +316 B on `text.best` (+0.364%), +263 B on jsonreal.best (+0.0096%) and +770 B on textreal.best (+0.0079%), with the 120-cell geo-mean moving +9.45% to +9.43%, and the locked eight-round interleaved A/B reads every real cell and control flat (jsonreal.best 2.472/2.469 s, textreal.best 4.334/4.365, text.best 0.578/0.579). The band is kept; the reopen condition is a probe-step form that keeps the band's bytes at less search volume, since the band's own 70-75% search share is the R131 lanes B and F per-event class and nothing band-specific sits below it.

### Level-1 real-shape candidates at cell scale (R133)

The R133 attribution ([measurement and tables](../perf/matchers.md#level-1-real-shape-cell-scale-attribution-r133)) re-derived the fastest row's real-cell candidates on the whole 32 MiB payload instead of 8 MiB slices and prices all three of the round map's families before a build. The row's ledger there: textreal 1583.57M Ir against libzstd's 1145.57M (x1.382) and 248 against 473 MiB/s, jsonreal 520.79M against 422.55M (x1.233) and 858 against 1177, with per-unit prices that agree between the two real shapes to within 7 percent.

Short-match extend and emit path (ML about 4 to 16). The whole extend region is 148.50M Ir on textreal, 9.4 percent of the encode, at 4.02M calls and a 7.67-byte mean, and 61.08M at 1.00M calls on jsonreal; that is 37 Ir per call against a 27-byte two-copy asm loop whose phase-proof entry is 7 of them. It is already cheaper than libzstd per match byte on both shapes, 6.38 against 9.62 and 1.98 against 3.00, and at parity per position, 14.3 against 12.8 and 21.0 against 20.8, which is R130's own extend verdict reproduced at cell scale. A short-path twin can only remove the phase-proof entry, and it would have to sit inside the scan's saturated loop, which is the falsified per-call-entry class the armed rows recorded ("extend cost per byte, the remaining 2x against `ZSTD_count`, is per-call entry overhead on a short-skewed mix"). The outlined hosting that would keep it out of the loop pays the spill and reload of the emit context that the `insert_covered` split exists to avoid. Ceiling 9.4 percent of the textreal encode if the short extends were free, and the entry stub is 7 of the 27-byte loop's per-call instructions.

A match-search shape that stops paying per-position work on bytes a long match already covers. The scan already jumps match interiors: every emit sets the cursor to the match end, so no position inside a match is probed, and the only per-position work on covered bytes is the covered fill's head insert, 2,434,333 emissions times 5.22 inserts at 13.8 Ir, 175.32M in total, 11.1 percent of the encode, 20 percent of the callgrind mispredicts and 45 percent of its D1 load misses. The premise needs long matches to skip and textreal's are short: mean ML 9.57, with 6.2 percent of the covered calls past 16 bytes against jsonreal's 47.0 percent at mean ML 34.25. So the covered span is 9.6 bytes per sequence and the fill writes 5.22 entries of it, which is the sparse-insertion density that buys the real text ratio, and the byte-identical forms must write the same entries in the same newest-wins order. The entry count is the policy knob the R130 geometry sweep closed at a frontier of about 2 bytes per wall point on textreal against a 0.70 to 0.93 point density headroom; the ceiling is that spend, not a free cut.

Position-level parallelism inside the single-threaded scan. The pair pipeline already carries two positions in flight and the census reads a 0.000 tail share on all four shapes, so there is no odd position to fill and no idle lane in the steady body. A third and fourth lane is R98's batched probing, measured at +3.8 percent instructions and -10 to -12 percent json wall (-14 percent text) with the strided-spread arrangement losing 10.6 percent on text, whose verdict was that lane placement and not probe density is load-bearing on these bodies. The spine's 22 percent explicit stalls at IPC 3.68 are the R94 dispatch-slot attribution's own figure, and the same round's asm spine kernel owned both positions' loads, hashes, stores and resolves for 5 to 6 percent of the replayed scan.

The 6th-byte pre-validation on the plain body, falsified by measurement this round and reverted. The landed dense-body form skips the extend when byte 5 differs, which is byte-identical by construction for any `MIN_ML == 6` instantiation (a differing byte 5 caps the extend below the bar whatever byte 4 does). Armed on the plain body, `if MIN_ML < 6 || win[cand + 5] == win[idx + 5]` at both probes, it is byte-identical at cell scale: the emit, match-length, rep and offset counters and the output xor are unchanged on both real shapes, and every rejected probe is the byte-5 class, since the bar count stays equal to the emit count. It removes 39.8 percent of textreal's extend calls, 4.02M to 2.42M, and 17.3 percent of jsonreal's, 1.00M to 0.83M, and the saving is there: `hash.rs` reads -49.05M and -4.78M. The cell loses anyway, to the register re-roll: whole-encode Ir moves 1583.57M to 1664.46M (+5.11%) and 520.79M to 552.59M (+6.11%), with the spine's own self cost +81.33M and +21.55M, the driver file's landing pads +41.63M and +11.52M, `uint_macros` +18.79M and +7.19M, and textreal's mispredicts 12.66M to 13.65M. The same guard is R94's landed -0.22 percent instruction win in the dense body, so the sign here is the body's register allocation and not the guard, which is the recorded "the fast scan loop cannot host even a never-taken bar" class in instruction-count form.

Reopening the row needs an event-side shape that cuts the spine's 81.2 and 83.7 Ir per probed position with the probe and store order and the register allocation held, or a branch structure that removes the 3.02 mispredicts per emitted sequence the spine pays against libzstd's 1.46 without adding a branch to the loop. Both are the same allocation problem, and every carrier tried so far re-rolled it: the R129 deferral forms (-6.7 to -10.6 percent), the R130 whole-structure port (fenced at 3.1 to 3.4x per position), the R99 u32 resolve, the R93-K spine kernel (5 to 6 percent of the replay at best), the PGO relayout and the field packings. Extends and the emit tail are at or ahead of the reference per unit on both real shapes, so the row's remaining 2.13 and 1.87 whole-encode per-position ratios are the price of the 2^15 newest-wins geometry and the covered fill's density rather than removable volume at this shape.

### The Fastest prose cell at the byte bar (R139)

The R139 cycle profile ([measurement and tables](../perf/matchers.md#the-fastest-rows-cell-scale-cycle-profile-r139)) re-derived the row on the 32 MiB prose payloads with instruction and cycle shares, and the four buckets leave nothing to land: the match finder is 74.7 percent of text's instructions and 73.8 percent of its cycles, the sequence writer 20.0 and 13.1, the literal encoder 4.2 and 3.8, and the Fastest row runs no block split. On textreal the same split reads 71.1, 16.8, 7.3 and 0, with the far screen at 2.5 and kernel faults and copies at about 6 percent of cycles. The matching shapes price the inversion: random runs no scan at all, 1.84 Ir/byte over its raw-block copy, far-screen probe and incompressibility gate, and zeros pays one uniform scan at 0.38 Ir/byte.

The gap is priced and byte-bearing on both terms. R133's per-symbol ledger holds at this tree's 1,592.2M textreal total: spine excluding extends 842M against libzstd's 471M at 2.60 to 2.75 times its per-position price on 0.65 times its probe count, covered fill 172.9M against no counterpart, and extends plus emit tail already ahead of libzstd. The fill's byte-identical speed levers are the recorded falsifications above: four-lane widening at +24 percent in-function samples, `DenseFlat` at +7.9 percent Ir, stride-2 peel-then-pairs at -1.2 percent, and the AVX-512 and dual-anchor forms paying ratio; the remainder is a load, mask, multiply, shift and store per covered position at 10.9 to 13.6 Ir per insert. The spine's body is the recorded register famine, with every carrier re-rolling the saturated allocation. The sequence writer and literal encoder are already at 0.73 to 0.77 of libzstd's per-sequence volume, so there is no third bucket.

Verdict: refused, no landing. No change found reaches 3 percent of the cell's wall at neutral or denser bytes, and the profile attributes the row to the parse shape libzstd's fast path does not share, its interior fill coverage included. Reopening needs either an event-side spine shape that cuts Ir per probed position with the probe order and the register allocation held, or a covered-fill mechanism that beats the store floor at identical insert order; both need evidence outside the recorded kills.

R151 re-checked the rejection against the R141 site ledger and the R146 census. The round's 2 percent bar is 80M Ir on `textreal.l1`'s 1,605.9M cell, 7.7 Ir out of each probed position's 93.7 at the cell's 0.4 percent wall per percent instruction exchange rate, and 3 Ir per covered insert against the 15.4 and 12.1 measured. The R141 spine carriers, the R137 extend and emit-tail forms, and the R146 fold hoist and candidate-read classification leave no byte-identical change under those bounds, so `textreal.l1` and `text.l1` keep the refusal on that round. The same round's lane M then met the first reopen condition with the out-of-line tail layout story: the steady pair loop folds `pair_len` to 2 and the single segment-tail position moves to a cold helper, cutting 7.1 percent of `textreal`'s instructions at byte-identical output for +4.5, +2.8 and +2.4 percent wall on `textreal.l1`, `text.l1` and `jsonreal.l1` ([measurement](../perf/matchers.md#level-1-fastest-steady-loop-pair-constant-split-r151-m)). The register allocation held. What remains is the same spine floor: the loop's branch misses stayed flat at 35.3M while instructions fell 7.1 percent, so the cut converted at about 0.45 percent of wall per percent of instructions.

### The Best tier's per-step codegen premise at cell scale (R133)

The reopen condition R131 lanes B and F left on the real-corpus Best cells asked for a step body that drops instructions without a register re-roll, on the premise that the cell's residue is per-step descent codegen. At the cell's own scale (32 MiB payloads, level 13) the premise is false and the premise's own evidence does not reproduce: whole-encode instructions run 1.43x on textreal but **0.83x** on jsonreal, while the cycle ratio is 2.03 and 1.19. `perf stat` on one pass per side, with libzstd 1.6.0 from the `zstd-sys` 2.2.0 sources behind the bench harness's own `zstd::bulk::compress` reference path, reads cycles/instr 22.76G/15.60G against 11.24G/10.94G on textreal and 4.56G/5.21G against 3.84G/6.27G on jsonreal, i.e. the reference spends 1.42 and 1.43 times our cycles per instruction - one mechanism, uniform, and untouched by any body edit. The tables and the phase split are in [matchers](../perf/matchers.md).

What the mechanism is, and what is not: `BtDomain` forced to its 4 MiB class under one bit-identical binary moves textreal's cycles 22.63G to 14.64G (-35%) while its instructions move 15.59G to 14.92G (-4%), with DRAM fills 38.3M to 14.0M (2.74x) and dTLB load misses 4.69M to 0.13M (36.6x); jsonreal reads 1.33 cycles and 1.006 instructions. So the term is miss latency on the row's own 128 MiB ring plus 16 MiB heads, and the working set's footprint is the only axis that moves it. This also corrects R131 lane B's recorded "IPC 0.78 against libzstd's 0.69, the cycle ratio tracks the instruction ratio" reading: that was an 8 MiB slice, where the ring is never cycled and the 16 MiB domain is not saturated, and the same lane's "the 43 percent miss excess is not a stall term" does not hold at 32 MiB.

Two candidate families are refused by the same measurement rather than by argument, with their numbers in [matchers](../perf/matchers.md). A cache-oriented node layout for the descent (node clustering, a 16-ary or vEB node block, children carrying their count bytes in one line) targets the per-step line count, which is already one ring line per step on both trees, while every form in it widens the per-position ring: the R131 ring-fingerprint probe measured the widened ring *alone* at +19.2 percent on skewed and +15.4 on json, and the footprint is now known to be the cost axis, so a widening cannot be paid for by any count fetch it saves. The miss machinery is saturated at 0.046 misses per cycle under K-way interleaving and software prefetch reads +3 percent slower, which closes the latency-hiding half of the same family.

Per-block row mixing is out of reach this round for a structural reason rather than a price: the ring's slot mapping is `pos & bt_mask` and the R12 invariant requires the ring to cover the search domain, so a mid-frame domain change either re-maps the ring (a byte-moving re-derivation of the ring-residue provenance contract) or needs a second ring, which grows the footprint this round just priced as the binding term. Its reopen condition is a ring mapping that survives a domain change without a re-map, priced with the flip's own two classes before any block verdict is designed.

Per-frame class dispatch is not a candidate but the existing mechanism, and the class this cell resolves is the right one on the bytes: `bt_domain_dense` reads 0 twin hits over textreal's and jsonreal's `BT_DOMAIN_DENSE_SPAN` heads against dll100's 1.9 percent, and `bt_domain_near` reads above its 48-symbol bar on both (82 and 76 sampled), so the cell lands on `Far` by construction and the denser class is the ladder's ratio identity, not a verdict error. Its price is a convex frontier (4, 8 and 16 MiB tree domain at 0.641, 0.867 and 1.000 of the stock wall for -0.44%, +2.05% and +3.38% against zstd-13 on textreal, and 0.756, 0.866 and 1.000 for +3.01%, +8.39% and +12.94% on jsonreal), so moving it in either direction is an operator-level ratio trade and no lane can take it.

The armed LDM is not a substitute for the wide tree on these payloads and is inert on both: dropping row 13's `with_ldm` leaves the output byte-identical and the wall unchanged (4.247 against 4.218 s on textreal, 0.840 against 0.817 on jsonreal), because both heads sample below `LDM_SYMS_MIN`, so the far class the ring buys is not gear-hash-detectable and the tree's 4 to 16 MiB candidates have no cheaper source.

The reopen condition for the cell is therefore a tree structure that serves the same 16 MiB candidate set from a footprint that stays in L3, or a per-block domain change the ring's slot mapping survives; a step body's instruction count is not the lever, and a candidate that quotes Ir without the footprint and the domain class has not priced this cell.

### The Best tier's 24-bit link pair and the sentinel plane (R133)

The Best-tier record reopened its cell on a 24-bit child-link pair: the domain is 2^24 ring positions, so two 24-bit links would take the ring from 8 to 6 B per position and 128 to 96 MiB. This lane re-derived the store side, the sentinels and the slot-mapping domain before moving anything, and the pair does not exist as an exact encoding. The byte accounting and the 49-bit floor are in [matchers](../perf/matchers.md); what fences the route is the state count.

Each slot's state set is the 2^24 ring positions minus the owning one (a link is strictly older inside the period), plus no link. Encoding no link as the owning ring index spends exactly 2^24 codes on slot 0, so a 24-bit slot 0 is exact. Slot 1 also carries the unsorted mark (`UNSORTED`), which has no code left; a pair therefore needs 49 bits per position, 98 MiB, not 96. The alternative, keeping a fixed sentinel inside the 24 bits, fails by collision and loses candidates rather than bytes: under `POS_BIAS = 0` the null link is position 0's stored form and `UNSORTED` position 1's, and on a 32 MiB frame position 2^24 shares position 0's residue and position 2^24+1 position 1's. Both are live candidates for any read in `(2^24, 2^25)`: a chain link or child at position 2^24 would read as the null link (ending an unsorted chain or dropping a subtree), and a larger child at 2^24+1 would read as the unsorted mark (walking a sorted node as unsorted). So the exact floor is 6 B of links plus a 2^24-bit unsorted plane, or 49-bit packing, both 98 MiB; an in-slot 7 B pair is 112 MiB.

The residue encoding has to be restated end to end, which is why it is not a drop-in widening of `PackedPos`. On the store side, the fill writes the owning ring index for no link and `*table[h] & bt_mask` for the chain link (the head table keeps its u32 absolute positions), and slot loads become 3 B; a chain link older than one ring period is stored as no link, which is exact because chain links only go older and every node beyond it is further from any read that reaches the node. The slot mapping still resolves the ring base from `position & bt_mask`, but a child's window index becomes `parent_abs - ((parent_ring - child_ring) & bt_mask)` (a mask and a subtract per step) instead of `v - win_base`; the subtraction is exact because the edge is shorter than the ring period. The sentinels must be re-derived too: no link is the owning index and is rejected by a zero edge before admission, and the R132 `Admit` form that tests the raw absolute slot value no longer applies because the slot is no longer an absolute position, so the admission window and the 4 GiB phantom-band proof both move. The price on the recorded ratio frontier (32, 64 and 128 MiB of ring bytes at 0.641, 0.867 and 1.000 of the stock wall; the labels are domain positions at 8 B each) is 0.949 for the 98 MiB form, at most 5.1 percent of textreal.best, and that is an upper bound: the frontier's lighter points also cut candidates (the 16 to 4 MiB domain flip moves whole-encode instructions -4.3 percent), while the residue decode's per-step work and the fill's plane store are not in the frontier's numbers and can move wall the other way. It also misses the item's own bar, an L3-resident tree: a 32 MiB L3 minus the 16 MiB heads leaves the ring 8 bits per position, 4 bits per slot, against 2^24 states.

The three other forms the reopen left open are fenced by the same accounting. (a) A hot/cold or two-level ring with the child links in a coarser array cannot save width: both slots name exact positions, the compare reads the window at the child's position, and coarsening drops the position bits that no arithmetic restores. A node-id arena compresses only if node ids are denser than positions, but the fill inserts every position (`fill_range` covers `[next_update, target)`, match interiors included), so the arena holds one node per ring position and the position-to-id map is what the link would have to carry. Temperature splitting has no statically cold set either: the fill's range is content-independent, every slot is written within one ring period, and any slot inside the 2^24 reach can be read next. (b) The head table cannot be overlaid into the ring: there is no unused span, because every ring slot is written within the first 2^24 positions and re-written each period, while the head table is live for the whole frame (only the frame-start `dubt_stale` clear retires it), so any overlay aliases two live entries. (c) Lazy faulting cannot keep a span cold: the fill writes both slots of every position, so a 32 MiB frame touches every ring page on its first 2^24 positions and re-touches it on the second half; a page released after its positions leave the search window re-enters the 2^24 reach within one period and is re-faulted, and a 2 MiB hugepage covers 262,144 positions inside the reach, so dropping one drops live candidates. The measured minor faults are already below libzstd's (11,006 against 19,003), so residency, not faulting, is the term.

Verdict: no landing. The registered 6 B pair is impossible, the smallest exact form is 98 MiB and caps at 5.1 percent of the cell while missing the L3 reopen condition, and the residual is the domain's ratio frontier, which is the operator's trade ([matchers](../perf/matchers.md)); the reopen condition is a candidate set served from at most 32 MiB total, i.e. at most 8 bits per ring position at this domain, which only a domain shrink buys, not a slot encoding.
### The level-1 textreal branch candidates (R133)

The branch attribution in [matchers](../perf/matchers.md#the-level-1-textreal-branch-structure-r133) prices four forms against textreal's 12.66M simulated mispredicts over 155.4M branches. One landed (the backward extension as a word, in that section); three are refused here, each by its own measurement or by a recorded price.

A single-branch hash fold. The source's `(m0 == 0) | (m1 == 0)` compiles to two conditional branches, and the first doubles as the `m0`/`m1` disambiguation, so the fold's 3.28M mispredicts looked like two separate outcome histories where one was intended. Replacing it with `m0.min(m1) == 0` (one compare of a computed zero-test, which no expansion can split) did make it one branch: the fold row fell 3,279,962 -> 1,895,733, but the disambiguation it had been sharing the first test with emerged at 970,761, so the net is -0.36M, while the whole-encode instructions rose 1,583.57M to 1,606.49M (+1.45 percent) and `perf stat` read textreal branch misses 10.56M -> 10.04M (-4.9 percent) against instructions +1.35 percent, cycles 710.1M -> 730.0M (+2.8 percent) and wall 247 -> 238 MiB/s. Reverted. The recorded mechanism is that the two-branch short-circuit the compiler chose is the better structure on this body: testing `m0` once serves both the fold and the disambiguation, and the fold branch the source intends would be a third outcome history paid for the same decisions.

Outlining the accept test's slow path (`#[cold]` on the extend-and-emit side). Refused at the price stage. `if ml >= MIN_ML` is a 61 percent take at p0 and 57 percent at p1, and the mispredict is a property of that data split, not of where the taken side's code sits: `#[cold]` moves the block and leaves the branch input unchanged, so it inherits the same 917,345 plus 480,329 mispredicts. The one recorded cold-outline win in this family is the `seq_codes` wide path, and it was placement-dominated (dropped in the same round that measured it). The same argument refuses the mirror form, reordering the accept so the common case falls through.

An always-taken loop shape on the covered fill. The fill's two rolled loops are 2.13M of the 12.66M (the stride-2 loop 1,552,031 and the pairs loop 580,700) plus the parity peel's 302,272, i.e. the tier's second-largest lump, and the recorded `CoveredFill::DenseFlat` probe is exactly this family: a clamped at-most-16 straight-line unroll, table-state-identical by construction and byte-equal over a 30-file ladder, branch misses 88.9M -> 81.9M (-7.9 percent) for instructions 38.70G -> 41.77G (+7.9 percent) and solo cycles +7.3 percent, because the rolled loop amortizes its address math across the 2x unroll and the unrolled slot costs about 10 instructions against 6 per covered position. That is the same store floor this lane's textreal numbers sit on (5.22 covered inserts per sequence), so the refuse stands unchanged.

The reopen condition the lane leaves: the spine's remaining 7.30M mispredicts are the fold (3.28M), the four accept tests (1.88M) and the forward and backward extension exits (1.55M plus 1.08M), i.e. the parse's own data entropy at this probe density. Removing more of it needs a probe arrangement whose compare is bias-dominated rather than balanced, and the R130 geometry sweep prices that dial at 2 bytes of level-1 ratio per wall point on textreal (`miss ramp shift 1`: +12.5 percent wall for -5.37 points) against the cell's 0.93-point headroom. A form that lowers the mispredicts without moving probe density would have to make the accept decision itself branch-free, which the emit's differing bodies (extend, backward extension, sequence store) do not allow.

### The Best tier's tree-domain predictor candidates (R134)

The R134 landing ([measurement and tables](../perf/matchers.md#the-best-tiers-tree-domain-as-a-per-frame-decision-r134)) arms the Best rows' 4 MiB domain from a bounded head statistic, because the faithful statistic — the frame's repeat mass at the distances the 4 MiB ring cannot serve — is unaffordable on the cells that would pay nothing for it. Four candidates were priced before the landing; the record is here so the family is not re-derived.

A two-pass probe over a bounded head span at two domain sizes. This is the read-side `reach_probe` shape applied to the tree domain, and it is null by construction rather than by price: within a span shorter than the smaller domain, the two classes see the identical candidate set, so both passes emit the same parse and the comparison has no input. Measured under one bit-identical binary's throwaway class latch: a 1 MiB and a 4 MiB textreal frame are byte-identical under `Dense` (4 MiB), the 8 MiB throwaway class and `Far` (16 MiB). A domain only changes a parse past 4 MiB of history, i.e. on a frame larger than the domain, so no head-bounded re-parse can price it; the probe would have to encode 16 MiB twice at the cell's own speed, which costs seconds.

The far band's 8-byte-key population (R132's stride-3 whole-frame walk, 2.85 ms per 28 MiB for the read half alone). It reads 0.0 percent of positions with a previous copy in (4, 16] MiB on text, 2.4 on jsonreal and 9.2 on textreal — the opposite of the ratio effect, because textreal's far twins are short and the far candidates they feed are exactly the literal-offset class the store gate rejects, while jsonreal's far twins are record-length. Any verdict keyed on it arms textreal and holds jsonreal, i.e. it is wrong on both real cells; the same inversion is why R132's shared-strip gate could not key on a far-band count either.

The same band weighted by twin length (64-byte-window fingerprints, a content-aligned whole-frame scan, the `twinspect` form). This one has the correct sign everywhere measured: the share of sampled mass whose nearest earlier copy sits at (4, 16] MiB reads 0.312 percent on textreal, 4.11 on jsonreal, 0.0 on text, json, skewed, random and zeros, and 8.32 on dll32 — nine shapes, no exception, a 13x margin on the real pair. It is refused on cost alone: it needs a per-byte gear hash over the frame's first 16 MiB to find content-aligned twins at the band's upper edge, which is milliseconds. That is 0.1 to 0.4 percent of the two real cells and acceptable there, but the same pass on `text.best` (31 ms) is percent-level wall for a frame whose repeats all sit inside 512 KiB and whose class never changes. A form that samples the band on a position lattice instead is falsified already: at a 64-byte stride only one repetition pair in 64 lands on the lattice, and R132 measured that sample reporting zero for every class at the sample counts a text-length frame affords.

The landed head statistic, and its blind spot. The 8-byte-key scan over the head's first 128 KiB reads the two real classes an order of magnitude apart (jsonreal 5.6 to 18.5 percent of samples at a 32-byte common length over three regions, textreal 0.34 to 0.54), but it cannot separate `text` (0.83 to 0.88) from `textreal` (0.34): the ordering is the wrong way round for a monotone bar, because text's repeats are one 512 KiB period the head sees as tiny-distance twins while textreal's are prose-length and sparse. Any bar that arms `text` therefore arms `textreal`, and the operator took that pair as one decision (2.94 textreal points for 1.54x at row 13). The same blind spot is the rule's risk: a frame whose head is sparse but whose body repeats in multi-megabyte blocks (duplicated payload regions, a tar of identical members) is armed to 4 MiB and loses the far class it could have served. The measured corpus carries no such shape, and the loss is bounded by the cell's own far class — 2.94 points on textreal, 9.93 on jsonreal, the two ends of the frontier.

What a future form needs: a bounded statistic that reads twin length *and* distance together without a per-byte pass — a sampled band probe whose lattice survives misalignment (a rolling fingerprint over a fixed 64-byte tile, or a sparse index over the frame's first 16 MiB built during the size screen), or a frame-level declaration that separates prose-length repetition from record-length repetition at the 128 KiB head. Until then the head statistic is the cheapest form that moves the class, and the bar is where the policy lives.

### The Best tier's tree-domain candidates after the class rule (R135)

The far class's geometry was the only tree-row axis left with a cell-scale lever above the 3 percent bar. The alternatives were priced before the landing; the record is here so the family is not re-derived.

Far repeat class straight to `Dense` (4 MiB). On the recorded frontier that is 0.752 of the stock wall (1.33x on jsonreal.best) for 9.93 points of size. Refused: jsonreal is the only measured shape whose head clears the far-repeat bar, so arming `Dense` there sends every frame through the same two arms and the 128 KiB twin scan (`head_twins`, `BT_DOMAIN_FAR_MIN`) loses its only input that changes a class — the R134 statistic would become a cost with no verdict to carry. The knee keeps the rule's three classes and its margins intact.

The 6 B child-link pair with a 2^24-bit unsorted plane (98 MiB). Byte-identical by construction, and the only exact compact form R133 lane D left open. On the same frontier 98 MiB of ring interpolates to 0.946 of the jsonreal wall, 5.4 percent of the cell, against 13.7 for the landed geometry; it misses the item's L3 bar (at most 32 MiB total) and requires re-deriving the whole entry domain, the sentinel collisions and the R132 admission proofs, with a per-step mask and subtract added to a cell that is already latency-bound. Refused on price per unit of risk.

Byte-identical body candidates, each under the cell bar. The fill's two ring slots are one 8 B position, so the pair can be stored as one u64 instead of two u32: 27.0M fill positions, and the second store already coalesces in the store buffer, so the ceiling is about a percent. The `find_best` descent's ring prune (`cidx <= prune_idx`) cannot fire while `chain_reach` equals the ring half, which every btlazy class satisfies by construction (both clamps ride the same window log), so the two compares per step are dead: 54.2M Ir (0.37 percent of the cell on textreal, one arm per step) plus their branches, and the dead-guard removal is the recorded mixed-sign re-roll class (the search walk's dead block-end break measured json ultra +0.387 percent Ir). The same holds for the descent's second block-end test (`ml > OPT_NUM || at_end` followed by `if at_end`), about 2 Ir per step and 0.7 percent. The rep-probe diet (`RepProbes::Full` to `Rep0` on this shape) drops up to 1.3 percent of the cell's Ir and moves bytes. All four are recorded as measured ceilings rather than retried: the lane's bar is 3 percent of the cell.

The one unpriced axis left is the far class's *head* table (2^22 buckets, 16 MiB, one bucket per 4 MiB-domain position, four per 8 MiB-domain position). A smaller head log moves which positions collide and with them the candidate set, so it is a second ratio trade with no measured frontier; the domain knee is where the recorded price ends.

### The Best tier's remaining descent-body candidates (R136)

The R136 admission landing ([measurement](../perf/matchers.md#the-best-tiers-admission-as-a-one-sided-entry-floor-r136)) took the descent body's one-sided entry floor, -6.0 percent whole-encode instructions at 32 MiB level 13 on textreal. The four candidates below were priced at the same scale before and after that landing and left; each carries the same measurement vehicle, so the family is not re-derived.

The compare's per-call cap arithmetic (`count_from_long`'s phase cap). At 32 MiB textreal the count carries 3,537.3M instructions over 145.5M calls, of which the cap and its kernel gate are 77.4M (`switch_at`), 76.3M (`stop1`), 187.1M (the `len >= switch_at && len + 64 <= room` pair), 176.6M (the kernel call's own entry) and 216.8M (`count_run`'s `cap < 8` test). The kernel itself fires on 158,988 calls, 0.11 percent. The recorded `LongCompare::Short` probe at +10.4 (textreal) and +21.9 (jsonreal) percent Ir is the wrong instrument, because it also changes which finder monomorphizations exist; what the reopen condition names is a design that removes the per-call arming without giving up the kernel, and none of the three spellings priced here removes more than the 2 instructions the pair costs: `stop1 == switch_at && stop1 + 64 <= room`, a hoisted `armed` boolean, and a second regime arm are each one compare short of the current pair on the calls that clear the word prime. Reopen with a form whose kernel switch is decided by a value the compare already produces.

The equal-tail compare (`curr_idx + ml >= block_end_idx`, 288.3M = 2.0 percent, one branch per batch-sort step). The count is capped at `block_end`, so the test is `ml >= room` with `room = block_end - curr_idx` hoisted per call, which saves the add and the two spill reloads and no branch: ceiling 0.7 percent of the cell on the same 91.29M steps, under the round's 2 percent bar before any register-roll risk.

The two common-prefix bounds (`min(common_smaller, common_larger)`, `core::cmp` 769.0M = 5.3 percent of the encode, 4.9 instructions per step over 145.5M count calls). Both values are live across the count, which is why they spill, and one value cannot replace them: a step's true common length can exceed the other side's bound, so the min of the two is what the next count may start from. The packing form — one u64 holding both, the min by SWAR — is the R93 register-roll class that measured json +0.22, text +0.08 and skewed -0.06 percent when it packed two live values, and the per-step 4.9 instructions are the compare, both spill stores and the cmov, before the reloads the next step reads. Reopen with a descent form that keeps both bounds in registers, i.e. a live set under the allocation limit rather than a cheaper spelling.

One pass for the fill and the descent, and a batch-sort order from a precomputed permutation (the round's two structural seed questions). The fill writes three slots per position from the hash alone and never compares; the descent's candidate set is the tree the fill's chain links thread, so a shared pass would have to know each position's parse outcome before parsing it. The batch-sort order is the tree's own content ordering — the 91.29M ordering-byte compares are what resolves it — so a permutation that resolved it earlier would cost the compares it replaces. Both are closed by structure, not by price.

The driver's lazy ladder (1,352.6M instructions, `run_block_lazy` 873.4M plus its 479.2M of inlined `lazy_price`/`scale_value`, against libzstd's 0.23G at 8 MiB, i.e. about 0.9G at this scale). It is the fused per-candidate pricing that buys the +2.5 percent density over zstd-13, so every form that shrinks it moves bytes and belongs to the ratio axis.

### The Best tier's fused per-candidate pricing (R137)

The R136 residue named the lazy ladder's pricing as the Best rows' next lever. This lane priced the family at the cell's own scale before building any of it, and every form of it is refused by the same number: the price arithmetic is 1.6 percent of `textreal.best`'s instructions and the whole pricing apparatus 5.1 percent, which at this cell's measured conversion is 0.55 and 1.81 percent of its cycles, both under the round's 2 percent wall bar. What the ladder's volume actually is, at pinned events, sits in the descent step and the compare.

Method. Whole-program `valgrind --tool=callgrind --dump-instr=yes --cache-sim=no --branch-sim=no`, one `prof enc 13 1` pass per cell over the full 32 MiB `bench/corpus/{textreal,jsonreal}.raw`, release build with `CARGO_PROFILE_RELEASE_DEBUG=1` so the inlined frames carry their line rows. Event counts from a throwaway counter build (one relaxed atomic per event, printed after the encode) on the same pass, so every row below is read per pinned event and the two vehicles agree on the volume. This build reads 14,040.6M instructions on `textreal.best` and 5,529.4M on `jsonreal.best`, with the finder at 83.4 and 82.7 percent of them. The R136 record read 13,661.1M with the finder at 88.8 percent on the same input, and that 2.8 percent is not reconciled here, so no number below is carried across the two records.

Events at 32 MiB level 13, textreal: 10,133,445 searches, 54,239,488 descent steps, 17,263,888 strictly improving candidates, 91,290,110 batch-sort steps, 23,411,306 fill positions, 6,445,830 depth-1 and depth-2 lazy searches and 3,687,615 depth-0 rep argmaxes. jsonreal: 2,634,976, 9,693,119, 3,078,670, 23,352,285, 30,909,711, 1,367,151 and 1,267,825.

The arithmetic the round map priced, per improving candidate: `lazy_price`'s `off > 3` row 115.0M and `scale_value`'s `s * len / 4` row 104.6M, i.e. 6.7 and 6.1 instructions and 219.6M in total, 1.56 percent of the cell. jsonreal reads 21.9M and 19.7M, 13.5 per candidate and 0.75 percent. The booking around it that no table removes is the off-base row 51.8M, the argmax compare 34.6M and the candidate store 64.1M. The driver's own pricing adds the literal scale's four gathers 205.2M (20.3 instructions per search), the store gate 79.7M and its argmax combine 66.8M. The pricing apparatus is therefore 721.8M, 5.14 percent of the cell, of which the arithmetic a per-block table could replace is the 219.6M.

Why the family is refused. A per-block table indexed by code length turns those 12.7 per-candidate instructions into one gather plus the offset's exponent, at most 9.8 instructions back, i.e. 167.8M and 1.2 percent of the cell, and that is the ceiling by construction rather than by any table design: the score keeps a real multiply, `scale * len`, whose operands are a per-position scale (0 to 24) and a per-candidate length, so no table indexes it, and `lazy_price` is already one instruction (`bsr`). R136's landing measured the conversion on this cell: 874.3M removed instructions bought 2.2 percent of its cycles, 0.373 cycles per instruction. The table's ceiling is 62.6M cycles and 0.42 percent of the cell; a zero-cost price is 0.55 percent; a zero-cost pricing apparatus is 269.3M cycles and 1.81 percent, still under the round's bar. None of it moves bytes either, so there is no denser frame to take instead.

The exact-cost half of the round's question is closed by the same accounting. `lit_lens` already carries the previous block's emitted code lengths, so the model is exact for every block but the first, and the first block is where the flat default sits. Making the price exact inside the block whose parse it prices needs a second pass over that block, and the finder is 83.4 percent of the cell's instructions, so a second parse cannot pay for itself. Any other re-model of the feed (a flat lens again, a two-block average, a per-class table) moves the parse and with it the bytes, so it is a ratio trade with no measured frontier rather than a speed lever.

What the ladder's volume is, at the same events. The compare's two inlined rows are 1,961.9M (14.0 percent, 36.2 instructions per descent step), the two common-prefix bounds 918.5M in `core::cmp` (6.5 percent, 6.3 instructions per bound over the 145.5M descent and batch-sort steps), the ordering byte compares 636.5M (4.5 percent), the ring-slot resolve `2 * (slot & bt_mask)` 287.9M (2.05 percent) and the two loop lines 533.8M (3.8 percent). The parse's own bookkeeping rows are another 451.2M: the match-end update 120.8M, the improving test 111.1M, the equal-tail test 91.2M, the `ml > OPT_NUM || at_end` test 91.1M and the second at-end branch 37.0M. That is the same read the item carries and the class its reopen condition names.

The R136 record's opening line reads the ladder as 1,352.6M plus 479.2M of inlined `lazy_price`/`scale_value`. At the cell's scale those two functions' rows are the 219.6M above, and the driver's whole round-trip around them the 721.8M; the ladder's volume is the descent that hosts the pricing, not the pricing. The reopen condition this lane leaves: a form that cuts the descent's step volume or the compare at unchanged event counts, priced the same way, because the pricing rows are nine times smaller than the compare's in this cell's ledger.

### Common-prefix-bounded subtree pruning in the DUBT descent (R137)

The idea is branch and bound inside the sorted descent: the walk carries the key's common prefix with the current node, every candidate below that node is bounded by it, and a subtree whose bound cannot beat the position's argmax could be skipped instead of stepped. libzstd's `ZSTD_DUBT_findBestMatch` prunes only on the minimum length and the walk budget, so the class is beyond C, and the Best rows are instruction-bound at matched IPC, which is the cell the lever would serve. The step census is in [matchers](../perf/matchers.md#the-dubt-descents-step-census-r137); this entry prices the prune against it and refuses it.

The carried bound points the other way. `common_smaller` and `common_larger` are the common lengths with the largest key known to sit below the read position and the smallest key known to sit above it, so `min` of the two is a lower bound: every key in the remaining subtree is guaranteed to share at least that many bytes with the read position, and the count starts there. A prune on "this bound cannot beat the argmax" needs the opposite object, an upper bound on the remaining subtree's match lengths, and the descent carries none. The two bounds are adjacent keys of the tree's order, so a key between them matches the read position for as long as its own bytes agree: with `abd` as the smaller bound, `abze` as the larger and `abz` as the read position, the remaining subtree holds `abq` at two shared bytes and `abzd` at three, and a key that agrees further keeps extending. The bound is also only valid along the search path, which is the recorded graft failure: threading writes that passed through the wrong nodes made a later sort's inherited common-prefix claim false, and a match then trusted a 15-byte prefix that was never compared.

The census measures what the wrong-direction prune would drop. At 14,684,497 of textreal's 54,239,488 steps and 2,742,213 of jsonreal's 9,693,119 the carried bound sits below the position's incumbent and the step's own count then passes the incumbent, so those are exactly the steps a "cannot beat the argmax" prune would skip while they carry an argmax update. 85.1 percent of textreal's 17,263,888 improving candidates (89.1 percent of jsonreal's 3,078,670) sit on such a step, and 99.85 percent of the descents that carry a literal-offset candidate contain at least one.

The steps are the insertion path, which is the second and independent fence. 99.1 percent of descents end at the admission, i.e. at the leaf or the window floor, and 0.885 percent at the 16-compare budget; the ring prune never fires. Each step's ordering compare decides which child the walk writes the position's link into, and the trailing links are nulled at the exit, so a skipped step inserts the position at the wrong node and every later search in that bucket reads a different candidate set. A candidate-only prune that keeps the step and drops its count is closed by the same compare: the step's ordering byte sits at the count's own result, so the count is what makes the step's decision. The apparent ceiling, the 38.10 percent of steps that follow the last argmax update, is the insertion tail; the step volume a prune can remove is zero, and the only knob that shortens the walk is the compare budget, which measured 0.885 percent of the walks.

The value model widens the bound past its own information even where a length bound exists. A candidate of the subtree bound's length with a free offset scores `scale * m / 4`, so pruning against the incumbent's `scale * best_len / 4 - lazy_price(best_off)` requires `m < best_len - 4 * lazy_price(best_off) / scale`, a widening of 3.8 to 23 bytes over the literal lens' clamped range of four bytes at one to six bits each, 5.75 at the flat default of 16, against a measured mean extension of 3.97 bytes per step on textreal. The ladder's argmax is not the longest visited candidate in 9.24 percent of the textreal descents that carry one (4.57 percent on jsonreal), so the price term is live rather than a rounding.

Price of the apparent ceiling, for the record. The descent's own rows in the R137 ledger are 1,617.0M instructions of the 14,040.6M cell: the compare 731.2M, the two common-prefix bounds 342.4M, the ordering compares 237.2M, the ring-slot resolve 107.3M and the two loop lines 198.9M, each scaled by the descent's 54.24M of the 145.5M count calls, or 29.8 instructions per step. The unsound prune's whole ceiling is 38.10 percent of that, 616.1M or 4.4 percent of the cell's instructions, which is 229.8M cycles at R136's measured 0.373 cycles per instruction and 1.5 percent of the cell's 15.26G cycles. That is under the round's 2 percent bar before the soundness objection, so the family has no landing to price further.

Closed by structure, so the record is not re-derived. The post-argmax steps are not candidate evaluation that could be deferred; they are the writes that keep the tree sorted, and the tree is the candidate set of every later read. The sibling family, branch and bound over the opt rows' price table, was refused on the same object from the price side: the longest match at a position is knowable only through the walk that would be skipped. What the R133 index-domain refusals (the 24-bit link pair, the sentinel plane, the masked ring index) fence is the stored form of the links rather than a walk rule, so they do not apply here, and the entry-domain admission R136 landed is what keeps the bound's domain exact across the 4 GiB wrap.

Reopen condition: a descent form that carries an upper bound for the remaining subtree, i.e. an order structure whose ranges state where their keys diverge, so a node can name a prefix length no key below it exceeds. The binary tree's order does not: its two bounds are adjacent keys, and adjacency states nothing about the keys between them. A trie, a radix tree or a per-node maximum prefix length are the shapes that could carry it, and each replaces the fill's three stores per position and the ring's slot discipline, so it is a search-structure change measured the same way rather than a rule inside the existing walk.

### The Best tier's head-table axis at the cell's scale (R137)

R135 left the far class's head table as the one unpriced tree-row axis: 2^22 buckets of u32, 16 MiB, keyed on the same 5-byte tree hash as the ring. This lane measured the head bucket log against the tree domain log at 32 MiB level 13 on both real shapes and dll100, and landed nothing. The full frontier is in [matchers](../perf/matchers.md#the-best-tiers-head-table-and-tree-domain-frontier-at-the-cells-scale-r137); this entry records the price and the refusal.

The head table's only exchange is bucket collisions against resident footprint. Each log step halves or doubles the table, 4 to 64 MiB over H20 to H24. Fewer buckets thread more distinct keys through one bucket's chain and lose the older links past the walk, which shows up as sparser output: H20 costs 333 B on jsonreal, 945 B on textreal and 806 B on dll100 against their stock H22. More buckets keep more links and read denser: H24 buys 170, 406 and 192 B. Every size delta of the axis is 0.001 to 0.012 percent, so the size side is a rounding term at this scale.

The wall side does not line up with it. At the class's own domain, H24 is 0.4 percent slower on jsonreal, 10.4 percent slower on textreal and 0.5 percent slower on dll100, so its 0.001 to 0.006 percent of density costs wall on all three. H20 is 3.6, 7.9 and 8.9 percent slower, H21 1.1, 4.9 and 2.7. H23 is the only equal-wall point, -0.1 percent on textreal for 364 B, and it reads 5.2 percent slower on jsonreal and 1.9 on dll100. No cell clears the 2 percent wall bar at unchanged-or-better size, and the sign of the wall change is inconsistent across payloads within one log step, so the readings that stay under the bar sit inside the 2-5 percent session noise.

The mechanism is the table's own residency. The 16 MiB H22 table already oversubscribes a typical L3 beside the 64 MiB ring, so the larger table's fewer compares meet more misses, and the smaller table's better residency pays for a longer bucket chain. The two terms sit at a flat optimum across the sampled window. The domain axis needs no remeasure: at H22 it reproduces R134's recorded frontier within one percent, 0.870 and 1.165 of the 8 MiB wall for jsonreal's 4 and 16 MiB points and 1.000, 1.368, 1.549 for textreal's 4, 8 and 16.

Reopen with a head form that serves the same bucket mapping from fewer bytes, such as a 2- or 3-byte bucket entry, an entry array that shares the ring's pages, or a bucket mapping that keeps H22's collision count at H21's footprint. A different log over the same u32 array is measured here and stays size-flat and wall-flat.

### The Fastest row's emit tail and forward extend (R137)

The R135 accept-bar fold left two residues on the Fastest row, the emit tail's `ll == 0` test and the forward extend's first chunk, and both were priced there by attribution. This lane built the cheapest restructure of each and measured it at the cell's own scale: 32 MiB `textreal`/`jsonreal` plus the synthetic pair, level 1, `perf stat -e cycles,instructions,branch-misses,branches` over `prof enc 1 5`, whole-payload callgrind with `--branch-sim=yes` on one `prof enc 1 1` pass, and locked position-alternating `matrix --mode enc-st --level 1 --parallel 1 --budget-ms 250` at 6 rounds a side, two sessions for the extend form. Neither clears the round's 2 percent bar.

**The emit tail loses in every spelling.** All three forms are byte-identical by construction, and the bulk `dump --all-levels` ladder over the 77 cells diffs empty. Each removes the `ll == 0` and `lits.len() <= 8` tests from the emit path; the measurements say the branch is the cheap side of that trade.

| emit-tail spelling | textreal.fastest | jsonreal.fastest |
|---|---:|---:|
| merged: `ll == 0` falls into the store arm | -0.3% | -1.5% |
| unconditional anchor store, `publish(end + min(ll, 8))`, rare `ll > 8` append | -1.2% | -2.0% |
| empty run keeps its early return, `<= 8` arm made branchless | 0.0% | -1.6% |

Callgrind puts the merged form's textreal mispredicts at 8.90M -> 7.82M, i.e. the branch class does shrink by 1.09M, and that is the whole finding: `perf stat` reads the same change as 7.19M -> 6.92M hardware misses per encode, 0.27M, which at the recorded 16 cycles per miss is 0.7 percent of the cell's 587M cycles. The added work pays for it twice. An empty run now loads the anchor word and stores it, and the tail it then shares is no longer the constant-folded one: `pack_seq(0, ml, of)` and `do_offset_history(of, 0, rep)` fold the zero literal length away, while the general calls carry about three instructions each for it. On jsonreal, where the empty runs are half the sequences, that is 1.85 percent more instructions at 8.8 percent fewer mispredicts, and the third form shows the two terms separating: it keeps the folded tail and still loses 1.6 percent, so the scan loop's allocation reacts to the change on its own. This is the recorded "the fast scan loop cannot host even a never-taken bar" class in its smallest form: the emit sits inlined at four sites inside the saturated body.

**The extend's free first chunk is real and priced at +0.5 to +1.2 percent.** The R135 fold computes `x = read8(win, cand) ^ read8(win, pos)` at both hash probes to admit only candidates that already carry the accept bar's bytes, so the extend's first 8-byte chunk has been compared before the extend is called. `first_diff_byte(x)` answers every run below 8 bytes, and a zero word continues as `8 + extend_match(win, pos + 8, cand + 8)`, both byte-identical by construction and measured: the bulk ladder diffs empty and the level-1 frames of all four shapes compare equal. Callgrind on textreal reads 1,613.7M -> 1,572.8M instructions (-2.53 percent) with branches 142.6M -> 137.7M and mispredicts flat at 8.94M. The wall does not follow: session 1 reads textreal.fastest 293 -> 296.5 MiB/s (+1.2 percent, x 1.545 -> 1.525) and session 2 reads 291.5 -> 293 (+0.5 percent, x 1.5475 -> 1.539) on a host whose own base drifted 0.7 percent between the sessions, with jsonreal 911.5 -> 915 (+0.4) in session 1 and 902 -> 899 (-0.3) in session 2 and the synthetic pair +0.7 and flat. Eleven of twelve paired rounds agree in direction, so the mechanism is real, and 2.5 percent of instructions is worth about a percent of wall on a cell this size, which is also the fastest row's A/A width.

The chain-walk twin is refused by its own measurement. `rep1_chain`'s head test is a `read4` pair, and the same mechanism lifts it to a word: `x = read8(cand) ^ read8(pos)`, `(x as u32) != 0` rejects the head exactly as before, and the word answers the run. It costs the loop a block-end word guard, the guard's second branch and the word's liveness, on a body of six instructions. textreal.fastest reads 287.5 against 291.5 (-1.4 percent) and jsonreal.fastest 887 against 902 (-1.7), with callgrind instructions 1,604.4M (-0.6 percent) and mispredicts 9.17M against 8.90M (+3.0 percent).

**Reopen conditions.** The emit tail's reopen condition is a tail form that keeps the empty run's constant-folded history update and packed word, since the branchless side of the trade is measured at less than the de-specialised tail costs. The extend's is a session on a quiet host, where a 2.5 percent instruction cut can be resolved against a sub-percent A/A width, or a form that also shrinks the shared tail, which is where the same lane's measurements put the emit path's volume.

### The Best tier's compare-run loop shape and entry stub (R140)

The R137 refusal left the compare at 1,961.9M instructions and named a form that cuts the descent's step volume or the compare at unchanged events. This lane rebuilt the compare's run loop and its R32 entry stub, priced the result at the cell's own scale, and leaves the form refused: it removes 540.9M instructions from `textreal.best` and 234.0M from `jsonreal.best` without moving a cycle. The numbers below are the evidence that the finder's instruction count is not the cell's binding term, which sharpens the item's reopen condition.

The built form. [`opt::count_run_aligned`](../../../../crates/zstdx/src/encoding/opt.rs) keeps the two-copy phase-proof entry and changes two things. The branchless select (`leaq 1f(%rip); movq; andq $32; addq; jmp *`) becomes `leaq 1f(%rip); testq $32; jnz 2f`, because label 1's line-phase bit is constant per load and the direct branch predicts, and it pins one register instead of two. The loop body moves the optimistic 8-byte advance ahead of the loads and folds the second load and the equal test into one `xor` against memory: `cmpq {lim},{len}` / `ja` / `addq $8,{len}` / `movq -8({wi},{len},1),{a}` / `xorq -8({wj},{len},1),{a}` / `jz` / `jmp`. The body falls from 27 to 23 bytes, carries one data word instead of two, and the block pins five registers where it pinned eight. Copy 2 must start 32 to 42 bytes after copy 1, so that a head at line phase 32 or 33 lands in the next line; 9 pad bytes hold that window for any allocation whose body grows to 33 bytes, and the forced `disp8` addressing removes the rbp/r13 encoding variance the old form absorbed by slipping one byte into its pad. The release binary carries 66 stubs with every copy-2 delta at exactly 32 bytes and both line-phase classes present among the label addresses.

A throwaway build that replaced the asm run with the portable Rust loop, keeping everything else stock, read 1 MiB `text.best` at -1.7 and `json.best` at -5.6 percent instructions, which bounds the asm boundary's register pinning. That form also drops the placement guarantee R32 landed, so it is not a shippable shape.

Instruction ledger. Whole-program `perf stat -e instructions:u`, one `prof enc 13 1` pass per side, against the stock build at 32 MiB:

<!-- prettier-ignore -->
| level 13, 32 MiB | stock Ir | built Ir | delta |
|---|---:|---:|---:|
| textreal (the cell) | 14,039,648,388 | 13,498,780,356 | -3.85% |
| jsonreal (control) | 4,961,383,311 | 4,727,369,829 | -4.72% |
| json | 6,103,078,809 | 5,750,789,304 | -5.77% |
| text | 1,395,321,751 | 1,347,897,687 | -3.40% |
| skewed | 743,973,885 | 741,998,398 | -0.27% |
| zeros | 12,678,941 | 12,679,596 | flat |

The per-function split moves with it, whole-program callgrind on the same pass: `find_best_inner<5,true>` reads 8,684.6M against 8,162.3M (-6.0 percent) while `find_best_inner<5,true,false>` moves 2,990.6M to 2,976.7M (-0.5), and `run_block_lazy` and `encode_sequences` stay flat, so the cut lands in the finder and its larger instantiation's allocation rather than in a displaced caller. Byte identity is measured on the three finder families, `dump --levels 13` and `--levels 9,19` against the stock binary, both ladders diff-empty; `zeros` is the raw-block control and the corpus' other shapes sit beside it.

Cycles. Twelve position-alternating paired rounds on one pinned core, one pass per side, 32 MiB `textreal.best`: stock 14,271.4M to 15,869.5M cycles, built 14,350.9M to 15,515.2M, paired stock/built ratio median 1.0036 and min-of-rounds 0.9945. IPC falls from 0.968 to 0.928, i.e. the cycle count holds while the machine retires 3.85 percent fewer instructions per cycle. The same protocol on jsonreal, eight rounds, reads a ratio median of 0.970 inside a 7 percent spread and a min ratio of 0.977. The wall A/B, four and then ten paired rounds of three-iteration `prof enc` passes, reads `textreal.best` at 8.34 against 8.26 s and `jsonreal.best` at 2.21 against 2.13 s, both inside the session's 3 to 8 percent spread. A stock-against-stock cycle control on the same host read 0.8 percent on min-of-rounds and 13 percent on single rounds, which is this box's co-tenancy at five lanes.

The mechanism. These 540.9M instructions issue inside the walk's stall shadow. R136's admission landing converted 874.3M removed instructions into 2.2 percent of the cell's cycles, 0.373 cycles per instruction, because the test it removed is a branch on the per-step dependency chain: the admission decides whether the step's compare runs at all, and its removal shortens the chain. Every instruction this form removes sits behind that decision, in a loop entered only by compares that clear the word prime and in the spill traffic of a live set the walk's loads already hide. The cell retires about one instruction per cycle on both streams, so an instruction removed there leaves the cycle count where it was and only lowers IPC. R93's fused asm kernel measured the same law from the other side, 14.5 to 18.7 instructions per event removed for 1.6 to 2.5 percent of per-event cycles.

Two vehicle notes follow from the same numbers. The 1 MiB best-tier sweep overstates this class threefold: the entry-stub change alone read -2.65 percent of `text.best` at 1 MiB and -0.78 percent of `textreal.best` at 32 MiB, because the short slice enters the run loop and the compare's cap far more often per byte. And an instruction count is not a wall proxy in this finder at all, so a candidate's price has to be its paired cycle and wall reading.

Verdict: refused, no landing. The form is byte-identical and a strict instruction reduction on five shapes, and it does not clear the round's 2 percent wall bar because it buys no cycles on any measured cell. Reopen on a geometry that makes the finder issue-bound rather than chain-bound, or on a host whose wall A/B width is under one percent so a sub-2-percent form is readable; the loop body and the entry stub as described above are then a drop-in the next session does not have to re-derive. The statement this round keeps for the item: an instruction cut in this finder is worth the site's position on the per-step dependency chain, so a candidate has to name a chain instruction, not an instruction budget.
### The Best tier's far class from a content key (R140)

R135 left the Best rows' far repeat class at the 8 MiB knee, and R134 resolves the class from the twin density inside the frame's first 128 KiB. The two inherited residues ask whether a per-frame content key can move the class where that statistic misreads the frame: the 4 MiB point below the knee, and the sparse head whose body repeats in multi-megabyte blocks. This lane priced every class on the four wide payloads at level 13 and evaluated the two keys the frame carries evidence for. Nothing landed.

**Method.** One release binary carries a throwaway `ZSTDX_PROBE_DOMAIN` latch in `bt_domain_class` that forces a class at every resolution site; the latch is deleted with the round, so both sides of every wall below are one binary under two environment values with the class order alternating across rounds. Sizes are `emitframe --level 13 --workers 1` (bulk single-thread, frame checksum on, so each figure carries 4 bytes over the recorded bulk number). Walls are `prof enc 13 <iters> <file>` at two to four iterations a side under the machine lock, read per encode. The dll cells are the R139 generation: `dll32.best` reproduces the record's 4,229,955 B as 4,229,959 and dll100 the record's 19,565,854 B as 19,565,858.

Sizes, level 13 bulk single-thread, bytes with the frame checksum; the parenthesized figure is that class's delta against the Dense column, positive meaning larger:

<!-- prettier-ignore -->
| payload | Far, 8 MiB | Dense, 4 MiB | Near, 4 KiB | static class |
|---|---:|---:|---:|---|
| jsonreal, 32 MiB | 2,865,178 (+5.11%) | 3,011,624 | 7,168,833 | Far |
| textreal, 32 MiB | 9,869,362 (-1.62%) | 10,031,685 | 14,462,864 | Dense |
| dll32, 32 MiB | 4,183,913 (-1.09%) | 4,229,959 | 17,123,001 | Dense |
| dll100, 100 MiB | 19,379,032 (-0.96%) | 19,565,858 | 49,598,575 | Dense |
| text | 620,505 | 620,505 | 10,467,022 | Dense |
| json | 4,817,949 | 4,793,400 | 4,635,399 (-3.30%) | Near |
| skewed | 16,928,163 | 16,923,107 | 16,786,739 (-0.81%) | Near |
| random | 33,555,210 | 33,555,210 | 33,555,210 | Dense |

Walls, seconds per encode: four iterations a side for jsonreal, textreal (two rounds each) and dll32, one iteration a side for dll100. The class's own ring allocation is amortized at four iterations and included in the dll100 pair.

<!-- prettier-ignore -->
| payload | Far, 8 MiB | Dense, 4 MiB | Far / Dense |
|---|---:|---:|---:|
| jsonreal | 0.703 | 0.636 | 1.11 |
| textreal | 3.641 | 2.816 | 1.29 |
| dll32 | 37.00 | 0.529 | 69.9 |
| dll100 | 43.27 | 2.904 | 14.9 |

**No class point is a wall win at equal bytes.** The far class is denser on all four wide payloads and the only one that pays wall back is jsonreal's, which already resolves Far: Dense would save 9.5 percent of jsonreal's wall for 5.11 points of size, and every other payload's denser point costs 1.29 to 69.9 times the wall. The static rule therefore takes the densest class on every measured shape, and both byte-positive moves it leaves are ratio trades this round's bar refuses.

The dll cells are not a threshold effect. `perf stat` on one encode a side reads dll32's far class at 287,897,147,591 instructions against 3,940,052,784 (73.1 times) with 845.4M against 25.2M cache misses, so the wider domain hands the walk candidates it verifies in full: the [4, 8) MiB band holds dll's duplicated binaries, each a multi-KiB twin body compared per descent, and the store gate then rejects the literal-offset candidate. The 1.09 percent of size the class buys is the few far matches whose offsets survive that gate.

**The landed statistic cannot read repeat distance.** `head_twins` scans the head's first `BT_DOMAIN_DENSE_SPAN` bytes, 128 KiB, so every twin it counts sits within 128 KiB of its copy. The sample separates *density* classes at its own span and carries no reading of a multi-megabyte repeat. Measured over the corpus heads (mid and long hits over 2048 samples): jsonreal 220 and 5, textreal 6 and 0, text 10 and 0, dll32 and dll100 both 66 and 39. dll's record-length hits are near twins, and they fire the `dense()` bar first, which is why the class is Dense. The far bar would fire on the same sample (66 times 50 clears 2048), so the bar order alone decides dll's class, and the order is the verdict: Far costs 69.9 times the wall on dll32.

**The 4 MiB far screen is the frame's one distance statistic, and it answers a different question.** `far_screen::screen` is the content-aligned twin walk the fast rows' LDM arming uses: gear-triggered 64-byte window fingerprints over up to `SCREEN_SPAN` = 4 MiB, a 512-twin bar, and `BarLag::Far` rejecting a head that fills the bar inside its 1 MiB near span. Its calibration separates the real classes: jsonreal fills at 0.52 MiB, dll32 and dll100 at 3.86 MiB, text carries 6,107 twins and textreal 277. Read as a tree-domain key it maps jsonreal to Dense, text to Far, dll32 and dll100 to Far, textreal to Dense, i.e. it moves exactly the two classes the size table refuses: dll32 and dll100 to a point 69.9 and 14.9 times slower, jsonreal to a point 5.11 percent sparser. A 128 KiB head cannot reach the verdict at all, because the screen's near span is 1 MiB; measured under the latch, every wide payload's 128 KiB head reads `Sparse`. Keying on it therefore needs a 4 MiB head sample, which the single-threaded resolve does not hold (the first matching entry holds the frame's first block, 128 KiB) and which costs a milliseconds-scale pass on every frame, the family R134 refused on the cheap cells.

**The byte effect does not follow the far band's mass.** R134's 64-byte-window share at (4, 16] MiB reads jsonreal 4.11 percent, dll32 8.32, textreal 0.312 and text 0.0, while the far class buys 5.11, 1.09, 1.62 and 0.0 points. jsonreal carries half of dll32's far mass and reads five times its density gain, because the far twins that pay are the ones whose offsets survive the store gate. That is a value question about each candidate's offset class and length, which no head statistic answers without the parse that would find it.

**Verdict.** Refused, no code landed. The 4 MiB point below the knee is an operator ratio trade as R135 recorded, now at the knee's own price (5.11 points for 0.90x on jsonreal, against the 9.93 points the 16 MiB geometry spent). The head blind spot is protective rather than a misresolution: the class dll loses costs 69.9 and 14.9 times the wall for 1.09 and 0.96 points, and the far class's byte win on textreal, 1.62 points for 1.29 times the wall, would land on the largest wall cell of the grid. Reopen the far class with a geometry whose compare volume survives the multi-KiB twins the dll band carries, i.e. the L3-resident tree R133's reopen already names, or with an operator-authorized 4 MiB class for the near-repeat payloads `BarLag::Far` separates.
### The Best tier's descent dependency chain (R140)

R140's compare-run lane established that an instruction cut inside the walk buys no cycles, so the lever those bounds leave is the per-step dependent load or the number of steps. This lane measured the chain at the cell, priced the four forms in that order and lands nothing.

The chain, per step. A descent step loads the candidate node's link pair from the tree ring, derives the window index, runs the compare from the carried common prefix, and then reads one ordering byte on each side to pick the child. The ring resolve and the compare's first word are two serialized line loads, and the child pick sits behind them. Both halves of a node's link pair share one 8-byte word: the ring stores two `u32` per position at `2 * (pos & mask)`, so the word is 8-byte aligned relative to the table and one cache line carries eight nodes.

Cell measurement, one `prof enc 13 1` pass over the full 32 MiB payloads at level 13. Cycles and instructions from `perf stat`, per-line cycles from `perf record -e cycles:u` and `perf annotate`, demand fills split by service level from `ls_dmnd_fills_from_sys.*`.

<!-- prettier-ignore -->
| 32 MiB level 13 | textreal | jsonreal |
|---|---:|---:|
| cycles | 14.95G | 4.36G |
| instructions | 14.12G | 5.02G |
| IPC | 0.945 | 1.15 |
| L1d load misses | 229.0M | 146.5M |
| demand fills (L1 misses) | 208.7M | 96.5M |
| served by L2 | 64.6M (30.7%) | 67.0M (67.5%) |
| served by the local CCX's L3 | 128.9M (61.3%) | 25.8M (26.0%) |
| served by DRAM | 16.6M (7.9%) | 6.4M (6.5%) |
| descent steps | 54,239,488 | 9,693,119 |
| count calls (descent plus batch sort) | 145.5M | 33.0M |
| fills per count call | 1.43 | 2.92 |
| cycles per descent step | 34.4 | 35.9 |

The three service counters are scaled independently by `perf` under co-tenancy, so the shares are normalized to their own sum, which reads 100.7 and 102.8 percent of the total fill counter on the two shapes. The split is the finding that closes the memory side of the family: 92 percent of textreal's fills and 93.5 percent of jsonreal's are served by L2 or the local CCX's L3, so the walk's stall is L2 and L3 latency. That is also why the R131 interleave probe saturated at 0.047 misses per cycle and why a software prefetch adds traffic instead of hiding a miss DRAM never sees.

Per-line cycles inside the finder, as shares of the cell's cycles on textreal: the compare's primitives 32.3 percent, of which the first word's `cmp` alone is 27.0, the descent body's own lines 12.5 percent (the loop vertex 4.2, the two ordering arms 3.8, the trailing null stores 1.4, the rest the compare calls' sites), the batch sort's two ordering arms 6.4, the unsorted-chain walk's `UNSORTED` test 6.1, the fill's head store and ring slots 3.7, the hash-head read 3.3, the two common-prefix bounds 2.0 and the driver 3.7. The descent's region is 34.4 cycles per step by that split. 10.8 percent of the samples carry no line, which is the compare call's entry stub and the finder's prologue bodies.

Per-depth table. Steps per depth are exact from the R137 census histogram. Cycles per depth come from a throwaway depth-tagged build: the descent loop replicated once per depth bucket, byte-identical output on the 8 MiB slices and wall within the session's spread of the stock build, with `perf record -e cycles:u` summing the bucket's source lines. Buckets hold 2, 2, 2, 4 and 6 steps.

<!-- prettier-ignore -->
| depth | textreal steps | share | cycles/step | jsonreal steps | share | cycles/step |
|---|---:|---:|---:|---:|---:|---:|
| 0-1 | 17,310,746 | 31.9% | 21.0 | 3,605,013 | 37.2% | 24.1 |
| 2-3 | 14,042,307 | 25.9% | 27.4 | 2,492,365 | 25.7% | 25.5 |
| 4-5 | 10,285,753 | 19.0% | 30.8 | 1,669,584 | 17.2% | 27.7 |
| 6-9 | 10,022,515 | 18.5% | 43.1 | 1,497,285 | 15.5% | 36.4 |
| 10-15 | 2,578,167 | 4.8% | 59.1 | 428,872 | 4.4% | 42.7 |

A deep step costs 2.8 times a shallow one on textreal and 1.8 on jsonreal, so the walk's cost is concentrated where the depth histogram has the least mass: the depth ≥ 6 buckets carry 23.3 percent of textreal's steps and 34.4 percent of the descent's cycles. The buckets exclude the walk's trailing null stores, so their weighted mean is 30.4 against the 34.4 the region reads on the same shape, and the last bucket's samples come from 2.6M steps. The rise matches the depth's own reuse: a bucket's shallow nodes are reached by many of its searches, while the nodes below them are reached once. The shape opens no lever on its own, because the deep steps are the insertion tail the same walk must write, and forms (c) and (d) below already own the prefetch and the prune.

Form (a), a node's two child links loaded speculatively. Built on both descents: one 8-byte read of the link pair before the ordering compare, the taken half selected by shift (`pair as u32` for the smaller child, `pair >> 32` for the larger). The output is byte-identical on both 32 MiB payloads (the probe's xor is unchanged) and on the 8 MiB slices. Priced over three alternating rounds at +1.1 percent instructions (14.13G to 14.29G) and +1.0 percent fills (208.4M to 210.5M) on textreal. The form's ceiling is zero by layout rather than by price: the two halves already share one line, so the fill that brings the chosen child also brings the loser and the base form's second slot load is already an L1 hit. A load that is already served from L1 has no latency left to hide, and the form pays an instruction for the pair and its shift.

Form (b), a layout that puts a node's two children in one line. That is the landed layout. A pair of one line per node is the floor for a two-child tree at 8 bytes per position, and the compact forms are refused on record: the 4/6-byte link pair needs a 98 MiB unsorted plane (R133), and a widened ring alone measured +19.2 percent on skewed and +15.4 on json (R131). A layout that stores the child indices beside the value would have to widen the position, so it is the same axis.

Form (c), a prefetch at depth d. Refused on record with numbers, and this lane's service split explains why: `prefetch_children` read +3 percent on skewed, +0.9 on json and +4.7 on dll100 while adding 26 percent instructions, because out-of-order speculation already issues the next step's pair load in parallel with the compare's bytes. A miss that never reaches DRAM has no latency left for a prefetch to hide.

Form (d), the step count. Closed by structure in the R137 prune entry: every step's ordering compare decides which child the read position threads into, so a skipped step inserts the position at the wrong node and every later search reads a different candidate set.

The select form, priced on this cell's mispredicts. A forced-select child pick was refused on instructions at R86 (+4.56 percent on json.best) with no wall claim. This lane measures its ceiling from the branch side: the two ordering arms carry 5.2M branch misses over 54.24M steps, 0.096 per step, so a branchless pick saves at most 0.5 percent of the cell's cycles and the instruction cost is measured. The ordering byte compare predicts at 90 percent because the tree is threaded from repeated content, which is the same property that makes the descent's compares short.

Verdict: refused, no landing. The per-step load is one ring line plus the compare's first word, both L2 or L3 served, and both child halves arrive with one fill, so the chain has no slack a software form can harvest. This is the shape of the R140 compare-run result from the other side: at 1.43 fills per count call on textreal the loads own the issue window, and the instruction stream between them is free, which is why a 3.85 percent instruction cut moved no cycle. Reopen with a node form whose two links fit one line at a smaller footprint than 8 bytes per position, which is the only shape that shortens the per-step line count without moving the candidate set, or on a host whose walk fills reach DRAM at a rate that makes the latency hittable. The measurement vehicles are recorded here and the depth-tagged build is not committed.
### The Best tier's per-block two-row selector (R140)

The R139 wall ranking puts the two `textreal.best` cells at 620.8 and 484.6 ms per 32 MiB, 51.1 percent of every recorded deficit cell, on a row whose parse is a per-position tree descent. The candidate was a per-block effort budget: run the balanced tier's chain row first, and escalate to the deep row only on the blocks whose cheap coverage leaves its reachable bytes plausible. Both parses are block-scoped, so the bulk entry could emit each block from whichever row sizes better, and the rows' sequences and entropy tables would come from the emitting row. This lane priced the ceiling of that form on the corpus and the two real shapes before writing any selector, and refuses it: a per-block oracle with free choice of row, which bounds every observable's reach, reads the shipped deep frame to within 44 B on `textreal` and 308 B on `json`, and the selections it does need cost more wall than the deep row.

The vehicle is [`best_tier_two_row_selector_is_refused_by_its_oracle`](../../../../crates/zstdx/src/encoding/match_generator/tests.rs), a lib test that runs both rows over one block grid with each row's own frame-continuous table state. The grid is the Best row's fixed 128 KiB cap, 256 or 257 blocks per payload; the deep side is the level's stock btlazy2 row with its frame verdicts resolved, and the cheap side row 9's chain row (`chain(20)`, H21, depth 8, lazy2) at the same window, which is the row the `DeepEffort` substitution runs one tier up. The cheap side's pre-split detector stands down on the fixed grid so the two sides' blocks are comparable. Per block the test reads both emissions and both walls, then escalates the blocks carrying the largest cheap-to-deep loss until the selection holds the shipped bytes inside the round's 0.3 percent bar. The run below holds the machine lock exclusively; the deep row reads 3,421.6 ms against the R135 census's 2,911 ms on the same bytes, so the ratios are the reading and the absolute seconds are this host's.

| 32 MiB, level 13 | blocks | cheap B / ms | deep B / ms | oracle B / ms | escalate | picked deep wall | selection cost |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal | 256 | 10,687,810 / 1,054.0 | 10,031,675 / 3,421.6 | 10,031,631 / 1,047.7 | 232 (90.6%) | 94.1% | 1.25x |
| text | 256 | 657,369 / 110.8 | 632,121 / 205.5 | 632,082 / 106.4 | 13 (5.1%) | 44.0% | 0.98x |
| jsonreal | 256 | 3,137,942 / 245.9 | 2,865,168 / 800.1 | 2,865,168 / 244.1 | 226 (88.3%) | 91.7% | 1.22x |
| json | 257 | 4,707,621 / 431.4 | 4,635,389 / 467.7 | 4,635,081 / 430.7 | 162 (63.0%) | 63.3% | 1.56x |
| skewed | 256 | 16,782,187 / 19.1 | 16,786,729 / 63.3 | 16,782,186 / 17.2 | 0 | - | 0.30x |
| random | 256 | 33,555,200 / 21.6 | 33,555,200 / 25.9 | 33,555,200 / 17.8 | 0 | - | 0.83x |
| zeros | 256 | 1,024 / 1.7 | 1,024 / 0.5 | 1,024 / 0.5 | 0 | - | 3.19x |

`oracle B` is the sum of each block's smaller emission and `oracle ms` the sum of each block's smaller wall, so the pair bounds every selector with any observable. `picked deep wall` is the share of the deep pass's wall sitting in the escalated blocks, and `selection cost` is the cheap pass over the whole frame plus the deep pass over the escalated blocks, against the deep row's own wall.

**The byte side refuses alone.** The optimal per-block oracle beats the shipped deep frame by 44 B on `textreal`'s 256 blocks, 39 B on `text`'s, 308 B on `json`'s 257 and nothing on `jsonreal`'s. The deep row is the better emission on 254, 181, 249 and all 256 of them respectively, so the cheap row's own wins are a few tens of bytes against the deep row's hundreds of kilobytes. Where the round's byte bar allows 30 KB on `textreal`, the oracle offers 44 B: no per-block cheap/deep selection can produce a frame the deep row does not already produce, and a predicate on the cheap pass's statistics is not the binding question. The mechanism is the row: the deep row's density lead is its 8 MiB tree domain reaching far twins at every position, so it wins block after block rather than at a block type. `text` is the exception with a block-local win, 13 of 256 blocks carrying all 25,248 B, and even there the cost is 0.98x the deep wall.

**The wall side refuses the rest.** Holding the 0.3 percent bar needs 88.3 to 90.6 percent of the blocks on the two real shapes, and those blocks are 91.7 and 94.1 percent of the deep pass's own wall, so the selection spends 1.22 and 1.25 times the deep row's wall to sit 30 KB over its bytes. The 10 percent wall bar would need the escalated blocks to carry at most 90 percent of the deep wall while the cheap pass ran for free, which neither real shape offers. `json` escalates 63.0 percent at 1.56x in its own direction, and the narrow and incompressible classes escalate nothing because the deep row is sparser on `skewed` and identical on `random` and `zeros`.

**The cheap row is not cheap on prose.** Row 9's chain row reads 1,054.0 ms on `textreal`, 0.31x the deep row. The 39 ms the round's brief carried is the narrow class's row-9 wall (the `DeepEffort` landing reads `skewed.l16` at 0.019 s) and not a prose cost; the chain walk is latency-bound at about 66 cycles per link step over its 12 MiB working set, which is why the balanced tier replaced it with the row-storage twin on wide heads. Production level 9's 0.525 s on `textreal` in the R135 census is that twin's wall, and the chain row this form would run first is twice it. The cadence term follows from the same table: on `random`, `zeros` and `skewed` the cheap pass is 0.83x, 3.19x and 0.30x the deep row's wall for identical or worse bytes, so a frame-wide cheap pass is a wall tax on exactly the classes whose deep cells are not deficits.

Verdict: refused, no landing, no diff. The ordering the round's step 2 asked for, "a 10 percent wall win on a Best-tier cell at under 0.3 percent ratio", is unreachable by any per-block selector on these shapes: the byte budget is 700 times the oracle's own best case, and the wall it costs moves the wrong way on both real shapes. The implementable residue is the static class verdict one tier up, which the narrow class already carries: on `skewed` the chain row reads 4,542 B denser than the deep row at 0.30x its wall, 44 ms and 4.5 KB of a cell the R139 grid does not file as a deficit, so no landing is filed for it either. Reopen on a shape whose cheap-to-deep loss concentrates below half the blocks at `picked share + cheap/deep` under 0.9; the closest measured shape, `text`, sits 9 percent over that line.
### The Best tier's node-carried candidate signature (R140)

The same round's compare-run refusal left the walk chain-bound: an instruction cut inside the body buys no cycle, so the lever is the step's dependent load. A step pays two serialized loads, the ring node's link pair and the compare's first word from the window, and the second is the demand fill the item prices. This lane built the form that moves it into the node: the position's leading 8 window bytes carried beside the two links, written where a position is inserted, so the descent answers the compare's own word prime from the node load it already pays. The form is byte-identical and it is refused on its footprint. The ring doubles and the fill's stores rise from three to five per position, which costs 20.3 percent of `textreal.best`'s wall and 2.7 percent of `dll32.best`'s for a 1.3 percent cut in demand fills.

**The form.** The ring holds four slots per position: `[0]` and `[1]` keep the chain-link-or-smaller-child and mark-or-larger-child discipline, `[2]` and `[3]` carry the leading word in the little-endian domain `read8` returns. Three insert sites write all four slots, which are the fill's sequential range, the rep early exit's fill form, and the descent's own head write. The last one is load-bearing: the fill runs ahead of the scan and skips the match interiors, so a searched position can reach the tree without a fill of its own node, and that site is where its signature comes from. The descent loads the node before the compare, xors the stored word against the read position's own leading word (one load hoisted per call), and takes both the compare's answer and the candidate's ordering byte from the signature when the two words differ. A matching word resumes `count_from` at offset 8, which is the pure function the word prime itself would have called. `dump --levels 13 --parallel 1` diffs empty against the pre-edit binary over the five synthetic shapes.

**The validity invariant is what closes the family, not the price.** A signature differs from a link in what a stale value costs. A stale link only wastes compares, because every candidate's bytes are verified before use. A stale signature decides the compare, so it moves bytes. The ring's provenance note does not cover it. A ring slot holds the newest position congruent to it, and two mechanisms put a newer position there while the older one is still admitted: the fill runs ahead of the read position by a match length (`next_update = match_end - 8`), and a wide class's domain can exceed the ring. The assertion that ties the signature to its bytes (`debug_assert_eq!(sig, read8(win, cand))`, the detection layer in place of a new buffer's poison wall) fired on both, at a candidate whose node held a newer congruent position's links and bytes. The arithmetic test that separates them follows: a node read for `cand` is `cand`'s own iff `next_update + span <= pos + reach`, with `span = min(idx, max_window)` and `reach` the ring's position count. That gate arms only where the fill has not run ahead. So the direction needs a per-node freshness tag beside the signature, which is a fifth fill store and a per-step tag test on top of the doubled ring.

**Footprint and fills.** One `prof enc 13 1` pass per side over the full 32 MiB payload under `perf stat -e cycles:u,instructions:u,ls_dmnd_fills_from_sys.all`, co-tenanted at five lanes, so the fill and instruction columns are the readings and the cycle columns move with the session. The `footprint` column is the same ring and the same fill stores with the signature written and never read.

<!-- prettier-ignore -->
| 32 MiB level 13 | base cycles | footprint cycles | signature cycles | base Ir | signature Ir | base fills | footprint fills | signature fills |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal.best | 31.56G | 36.45G | 34.81G | 14.05G | 15.32G | 205.2M | 206.2M | 202.6M |
| text.best | 23.65G | - | 36.88G | 28.29G | 30.57G | 645.7M | - | 662.4M |
| dll32.best | 18.38G | - | 18.97G | 23.41G | 23.62G | 3,253.9M | - | 3,248.8M |

Read per count call, 205.2M fills over lane I's census of 145.5M calls is 1.41, against the 1.43 that census recorded with an unscaled counter build. The widened layout adds 1.0M fills (+0.5 percent) and the signature's reject path removes 3.6M, for a net 1.3 percent. The write and layout half alone is therefore the whole cost on textreal: instructions rise 0.8 percent without a single signature read, and the signature path then takes 5.6 percent off the footprint's cycles with no wall reading to show for it (4.331 against 4.378 s), because the two cells' per-round ranges overlap. `text.best` is the extreme, +56 percent cycles for +8.1 percent instructions, because its parse fills nearly every position and the ring's write traffic doubles. `dll32.best` is the mild one: its compares average 96 bytes, so a leading word rarely differs and the signature fires on a small share of its steps.

**Wall.** Paired build against build under the exclusive machine lock, one iteration per pass, alternating the two binaries inside each round.

<!-- prettier-ignore -->
| cell | base | footprint only | signature | signature vs base |
|---|---:|---:|---:|---:|
| textreal.best, five / two / five rounds | 3.639 s median | 4.331 s | 4.378 s | +20.3% |
| dll32.best, two rounds | 3.199 s | - | 3.287 s | +2.7% |
| dll100.best, one round per side | 5.425 s | 7.250 s | 5.919 s | +9.1% |

The dll100 pair ran in one order, so its three readings carry the session's drift; the sign matches the two cells that alternated. Every frame length is unchanged, the passes print equal xors.

**Verdict.** Refused, no code lands. The candidate signature cannot pay for its own layout: a per-position cost of two stores and a doubled ring is charged on every input byte, while the saving exists only on the candidates the walk compares, and at this candidate density that is 1.3 percent of the fills the cell pays. The family's reopen condition is a node that carries the leading word inside the existing 8 bytes per position, which needs a narrower stored position (the R133 masked ring index, refused) or a two-link-plus-signature line at the same footprint, together with a per-node freshness tag that makes the signature independent of the fill's ahead-run. The measurement vehicles are recorded above and none of the build is committed.

### Common-prefix-bounded pruning at the cell's scale (R141)

R137's reopen condition asked for an order structure that states a subtree's longest common prefix, and R140 lane I showed the walk pays L2 and L3 latency on a per-step dependency chain, so the only candidate worth building is one that removes a chain instruction. This lane measured what a prefix bound can prune and what the cheapest per-node prefix field costs, and lands nothing. The census is in [matchers](../perf/matchers.md#the-dubt-descents-lcp-prune-census-r141).

**The rule.** At a step at node `n` the walk computes `a = LCP(pos, n)`. If every key `k` of the remaining subtree satisfies `LCP(k, n) > a`, then `pos` and `k` agree for exactly `a` bytes (both agree with `n` up to `a`, and `k[a] = n[a] != pos[a]`), and every such key's ordering byte is `n[a]`. The insertion path through that subtree is then its extreme spine, the same side at every step, and the position is the subtree's new minimum or maximum. The counts on those steps are redundant: no skipped key can exceed `a`, so the argmax is already decided at the step that fired, and a skipped key cannot tie it because every child is older than its parent and a same-length farther offset scores lower. The rule is therefore byte-identical by construction and removes count calls without removing a step. It is the shape R137's step census predicted: the step volume is the insertion path, and the prune exists only in the compare half.

**The cheapest sound field.** The bound a step can read is a lower bound on the subtree's common prefix length, `p[n] <= LCP(k, n)` for every `k` below `n`, tested as `ml < p[n]`. The descent's own count maintains it for free: the prune test and the clamp `p[n] = min(p[n], ml)` are the same comparison, so an unfired step costs one field load and one compare, and a store only when the bound drops. Two sites acquire a whole subtree in one step and need an acquisition init instead of the leaf's unbounded value: the new bucket head acquires the old bucket tree, and the batch-sort node acquires its fill-time chain link's subtree. The sound init is `min(p_old, first ml)`, the old bound clamped by the first count.

The acquisition init is load-bearing. Initializing an acquired subtree as unbounded reads 45,170,171 of textreal's 54,239,488 descent steps as prunable (83.3 percent) and 74,725,736 of its 91,290,110 batch-sort steps (81.9 percent). The probe's sampled ground-truth walk (the whole sorted subtree, compared key by key against the node) refutes 10 of the first 40 such fires: a subtree key sat at or below the field, which is a false prune and would have moved bytes.

**Numbers.** With the sound init the field fires on 5.23 percent of textreal's descents and prunes 0.257 percent of their steps, 1.81 and 0.738 percent on jsonreal's two walks; the whole rule reads 0.19 and 1.05 percent of the two shapes' count calls. The perfect bound, measured by walking the chosen child's whole subtree at one descent in 512, prunes 3.51 and 3.94 percent of textreal's descent and batch-sort steps and 10.06 and 7.70 percent of jsonreal's, i.e. 5.50M of 145.5M count calls on textreal and 2.77M of 33.0M on jsonreal.

**Price.** At R140 lane I's 27.8 cycles per count call (the compare's first word, 27.0 percent of textreal's 14.95G cycles over 145.5M calls) the perfect bound is 153M cycles, 1.02 percent of the cell on textreal and 1.77 percent on jsonreal. The field's own read path is one load and one compare per count call, about 3 instructions over 145.5M and 33.0M steps, 163M and 86M cycles at R136's 0.373 and jsonreal's 0.87 cycles per instruction: 1.09 and 1.98 percent of the two cells, paid in full before a single prune lands. The field's memory is a `u32` per ring position, +16 MiB on textreal's 32 MiB ring and +32 MiB on jsonreal's 64 MiB ring (a `u8` form is +4 and +8 MiB, sound under saturation). The fill keeps its three stores per position: the field is written by the descents, not the fill.

**Verdict.** Refused, no code landed. The perfect prefix bound sits under the round's 2 percent bar on both shapes, and the cheapest sound field costs more than the perfect bound saves on both. A per-node prefix length has no landing here.

**Reopen condition.** The ceiling belongs to the structure: a prefix *length* has no landing here, and a better-maintained length has none either. Reopen only with an order structure that states a subtree's prefix *bytes*, so a node's divergence can be read without a count (a radix or Patricia node carrying its prefix), and where the prune removes walk *steps* rather than compares, because a radix tree never visits the sibling subtrees a DUBT walk threads through. That form replaces the fill's three stores per position with a trie insert and moves the candidate set, so it is priced on bytes and wall at the cell's own scale like any other structure change. The measurement vehicles are recorded in the census; the probe's stat block and field array are not committed.

### The Best tier's narrow candidate signature (R141)

The `best-descent-candidate-signature` item carries the compare's candidate-side load as the Best row's largest lever: 27.0 percent of `textreal.best`'s cycles for the first-word `cmp`, from a demand fill it attributes to 1.43 of the 145.5M count calls. R140 lane L moved the candidate's leading word into the node as an 8-byte slot and refused it at +20.3 percent of the wall, and left the narrow forms open: one `u32`, a `u8`/`u16` prefix, the ring slot placement, or a per-block side table that only rejects. This lane measured all of them at the cell's own scale and lands nothing. The measurement is in [matchers](../perf/matchers.md#the-best-tiers-narrow-candidate-signature-r141).

**The narrow widths answer one count in a hundred.** The stored width matters through the calls it resolves, and a resolved call needs the compare's length and its ordering byte to sit inside the stored word. Over both walks the census puts `ml` at 4 to 7 for 63.3 percent of textreal's calls and 29.8 percent of jsonreal's, at 8 or past for 35.9 and 69.2, and at 0 for 0.77 and 1.00. The distribution follows the bucket key: both walks are keyed on the 5-byte tree hash, so the candidates a step compares agree with the read position for the hashed bytes in almost every case. A `u32` therefore resolves 0.80 percent of textreal's calls and 1.02 percent of jsonreal's, a `u8` and a `u16` a subset of those, and an 8-byte word 63.3 and 29.8 percent. At R140 lane I's 27.8 cycles per count call a zero-cost `u32` is 32M cycles, 0.2 percent of textreal's cell and 0.3 of jsonreal's, before the load it still has to bring.

**The ordering byte is what fences the narrow widths.** A step decides its child from `win[cidx+ml] < win[idx+ml]`, and `ml` is always at or past the carried bound the count starts from, so that byte sits in the window word the count's first load brings. A narrow signature saves the load and not the line: the ordering read demands the same line one instruction later. Only a word wide enough to contain the ordering byte removes the line, which is 8 bytes, and that is the form R140 refused. The measured fills agree: the narrow read path adds 7.9M demand fills on textreal and 1.0M on jsonreal, because a 12-byte ring stride puts one node in eight across a cache-line boundary.

**The frontier, priced at the cell.** Four ring bytes per position read 1.186 and 1.054 of the two cells' stock wall, and the read path is 0.2 and 0.9 percent slower than the layout alone. The 16-byte point was +20.3 percent on the same cell, so the curve is flat past 8 bytes and the first four carry the price: the ring crosses 32 to 48 MiB beside the 16 MiB head table. The measured points, in ring bytes per position:

<!-- prettier-ignore -->
| form, 32 MiB level 13 | B/position | ring, textreal | wall, textreal | wall, jsonreal |
|---|---:|---:|---:|---:|
| stock | 8 | 32 MiB | 1.000 | 1.000 |
| `u32` signature, written never read (this lane) | 12 | 48 MiB | 1.186 | 1.054 |
| `u32` signature, written and read (this lane) | 12 | 48 MiB | 1.191 | 1.062 |
| 8-byte word, written never read (R140) | 16 | 64 MiB | 1.190 | - |
| 8-byte word, written and read (R140) | 16 | 64 MiB | 1.203 | - |
| 12-byte ring, no signature (R131, corpus) | 12 | 48 MiB | - | 1.070 |

The benefit axis is bounded above by the 8-byte form's own reading, 1.3 percent of fills saved for 63 percent of the calls resolved; no width below it resolves enough calls to move a fill. A signature therefore cannot pay for a per-position slot at any width, and the item's premise, that the candidate's first word is a demand fill on every count call, reads the cell's whole 1.43 fills per call as that one load: R140's fills delta puts the candidate window line at about 3 percent of the calls.

**The two alternative placements are fenced by the same index space.** A parallel signature array indexed by `cand & bt_mask` carries the same four bytes per position in a second line at the same index, so it pays the same footprint and one more fill per resolved step. A direct-mapped table that only ever rejects needs an entry for the candidate it rejects, and the walk reads 145.5M candidates over 27.0M filled positions, so the table's index space is the ring's again; smaller tables alias congruence classes and reject a live candidate on another position's bytes, which moves the candidate set. Its free property, that a stale entry can never yield a false match, is byte safety; the price is the index space. The in-node slot additionally needs the freshness guard the item's blocker names, one subtract and one compare per step at both walks, because the fill runs ahead of the read position by a match length; the probe carries it and its dumps are identical over all 490 cells, so the guard is sufficient, and it is charged on top of the layout.

**Verdict.** Refused, no code lands. The narrow widths resolve 1 percent of the counts, and the width that resolves 63 percent is the 8-byte form R140 refused; the frontier has no point above the round's 2 percent bar, the best measured one being 18.6 percent behind it. The item's 168 ms is the compare's whole first-word line, and the line the signature removes is the one the ordering read needs anyway.

**Reopen condition.** The price is ring bytes, so the family reopens only with a candidate set served from the existing 8 bytes per position: a node whose two child links need 6 bytes or less, which would leave a signature inside the line, and which the R133 6-byte pair refused at 98 MiB; or a stored position narrow enough that a `u32` slot lands inside the same line, which is the R133 masked ring index. A host whose L3 holds the 48 MiB layout beside the head table reopens the price half and not the benefit half, which is 0.2 percent.

### The Best tier's descent residue at the cell's scale (R142)

`best-tier-far-domain-residue` closes its last byte-identical set here. The four candidates were recorded as ceilings at R135 without a build each: the fill's paired-slot store (~1 percent of the cell), `find_best`'s dead ring prune (0.37 percent plus branches), the descent's second block-end test (0.7 percent), and the full-to-rep0 probe diet (up to 1.3 percent, which moves bytes). This lane built each one alone and the three together, priced them on `textreal.best` and `jsonreal.best` at the cell's own scale, and lands nothing: the byte-identical set sums to a 3.60 percent instruction cut that buys no wall, and the byte-moving candidate cuts 6.48 percent of the instructions for no wall either, at a ratio price.

**Method.** One release build per candidate, one `prof enc 13 1` pass per payload under `perf stat -e instructions:u`, the whole-frame xor checked against the stock build on every pass, interleaved with the stock binary on the same host. The stock build reads 14,037.5M instructions on the full 32 MiB `textreal` and 4,961.4M on `jsonreal`, reproducing R140's compare-run reading of 14,039.6M and 4,961.4M on the same payloads. Instruction counts are deterministic here: repeated passes of one binary differ by under 500K on 14G. Walls are eight or twelve position-balanced interleaved rounds a side, medians, under the exclusive machine lock.

<!-- prettier-ignore -->
| candidate, 32 MiB level 13 | textreal Ir | jsonreal Ir | bytes |
|---|---:|---:|---|
| fill's paired-slot store | **+3.2M** (+0.02%) | **+27.5M** (+0.55%) | identical |
| `find_best`'s ring prune, deleted | -268.2M (-1.91%) | -43.6M (-0.88%) | identical on both, live on the small-src row |
| second block-end test, `room` hoisted | -37.7M (-0.27%) | -31.8M (-0.64%) | identical |
| the two deletions together | -504.8M (-3.60%) | -180.7M (-3.64%) | identical on both |
| probe diet, `RepProbes::Full` forced to `Rep0` | -909.7M (-6.48%) | -279.5M (-5.63%) | +1,395 B / +12,130 B |
| ring prune, sink pointer replaced by a live flag | **+309.0M** (+2.20%) | **+28.4M** (+0.57%) | identical |

**The paired-slot store is a loss, not a ceiling.** A ring position's two slots are adjacent `u32`, so R135 priced the pair as one 8-byte store at about a percent. The spelling exists, `store_slot_pair` composing the pair from the loaded head and the `UNSORTED` mark, and it costs one instruction more than the two stores it replaces: the head arrives in a register, so the low half is a load and the high half is a constant, and x86 has no load-and-merge store. The measured cost is 0.14 instructions per filled position on textreal and 0.89 on jsonreal, i.e. the second store already coalesces in the store buffer exactly as R135 recorded, and the composition charges back more than the merged store saves. Nothing to land.

**The ring prune is dead and has no byte-identical spelling.** A release build with a panic on the prune path returns on both payloads, so the descent takes neither arm over its 54,239,488 textreal and 9,693,119 jsonreal steps (R137's census). Deleting both arms is the largest of the three at 1.91 percent of the cell, five times R135's 0.37 percent estimate, and the compare is not what carries it. Each arm's only other work is the `dummy` sink pointer that keeps the subtree below the ring reach alive, and the spelling that keeps the semantics with a live flag instead of that pointer reads **+309.0M (+2.20 percent)** on textreal and +28.4M on jsonreal, i.e. above the stock form rather than below it. The loop's allocation reacts to its whole live set by more than the instruction pair is worth, so the deletion's 1.91 percent does not decompose into the compare plus the sink. It also cannot land as is: the prune is live on the small-src `btlazy` row (`btlazy(17, 1 << 17, bt_knobs(5, 16))`, levels 4-10 at or below 128 KiB), whose 64 KiB ring sits inside a 128 KiB window, and only the ladder rows tie `chain_reach` to the ring half. Expressing "dead" needs a fourth instantiation axis on `DubtFinder` (12 to 24 monomorphizations of the block loop) or the class merge R133 refused, which counts the boundary candidate and cuts the subtree below it.

**The second block-end test is real but small.** The count caps at the block end, so `idx + ml >= block_end_idx` is `ml >= room` with `room` hoisted per call at all three sites (both walks and the rep early exit). It removes the add and the block-end reload, 0.26 instructions per count call on textreal's 145.5M and 0.96 on jsonreal's 33.0M, against R136's 0.7 percent ceiling. Byte-identical by construction.

**The three compose to nothing on the wall.** At R136's measured 0.373 cycles per instruction the combined 3.60 percent is 1.32 percent of the cell's cycles, and the cell does not convert it: textreal reads 2.7525 against 2.776 s median (1.0085) and jsonreal 0.723 against 0.7245 (1.0021) over twelve and eight position-balanced rounds a side. This is R140 lane F's law at a third site: the walk's instruction stream sits behind the per-step ring load and the compare's first word, both L2 or L3 served, so removing instructions between them lowers IPC and leaves the cycle count alone. A candidate in this body has to remove a chain instruction or a step, and the three named here remove neither.

**The probe diet is the fourth instance of the same law, and it pays bytes for nothing.** Forcing `RepProbes::Rep0` for the whole btlazy family is by far the largest instruction cut measured here, 6.48 percent of the cell on textreal and 5.63 on jsonreal, and the wall does not follow it: twelve position-balanced rounds a side read 2.937 against 2.931 s on textreal (0.998) and 0.7135 against 0.7175 on jsonreal (1.0056), both inside the host's own spread. An earlier eight-round session read 0.978 and 0.969, and jsonreal's spreads were disjoint there, so the reading is the session and not the form: the rep probes are a separate early path off the descent's chain, which is why their removal converts no cycles. It pays for the removal on the bytes regardless, and the price is concentrated: over the whole Best tier (level 13, four modes per shape) json reads -0.0195 percent, text +0.0630, skewed -0.0008, jsonreal +0.4234 and textreal +0.0139, with random and zeros unchanged.

**Verdict.** Refused, no code lands. The byte-identical three do not compose: one is a negative, one has no spelling that keeps the small-src row's bytes, and the third is 0.27 percent. The probe diet buys no wall at a ratio price, so its recorded 1.3 percent is closed as well. What this lane adds to the item is the exchange rate at this cell: two independently built forms cut 3.60 and 6.48 percent of the instructions and moved no wall reading past the host's own spread. The reopening for this body is unchanged from R140 lane I: a node form that removes the per-step serialized load, or a host whose A/B width is under a percent so a sub-3.6 percent form is readable.

### The descents' loop layout (R143)

The row tree's descent was opened as a codegen target: a hot loop whose fixed instruction mix a lane can lay out deliberately, against the recorded 9.7 percent cycle swing at +0.06 percent instructions from the extend loop's 64-byte straddle. The layout census is in [matchers](../perf/matchers.md#the-dubt-descents-loop-layout-and-frontend-delivery-r143).

**The straddle class is arithmetically out of reach.** The read walk's loop is 1079 bytes over 18 lines and each fill walk's is 547 and 565 bytes over 10, because the inlined compare alone is 640 bytes. The recorded tax is a 27 to 30-byte loop crossing one boundary, and no phase moves a 547-byte body into one line. The named candidates follow: `#[inline(always)]` against a marked leaf changes the span rather than the phase, a dispatch table replaces a two-way branch, and the coldest arm already sits outside the span, since both walks' `break` targets land at blocks past the back edge.

**The frontend delivers.** 99.3 to 99.5 percent of dispatched ops come from the op cache at a 0.9 to 1.8 percent miss rate, and the dispatch slots are empty from the frontend for 0.76 to 0.86 of every cycle at level 13 on `textreal`. A span cut has nothing to recover there, so the loop is in the load-latency regime R140 lane I priced at 27.8 cycles per compare.

**The span cut is a loss.** Outlining the descent's compare behind a `#[inline(never)]` leaf halves the read walk's span, 1079 to 429 bytes and 18 to 8 lines, and raises the op-cache hit rate to 0.65 percent misses, the best reading in the census. It also costs 29 percent instructions on 145.5M calls and reads 7.2 percent slower on `textreal.best` in a locked six-round position-balanced A/B, 2.912 against 3.092 s. No form that respells the loop body converts here; the reopen condition is a loop whose executed body is at most one line, i.e. a compare that resolves without the 640-byte inlined entry, not a re-layout of this one. The measured form is kept at `r143-treecode-out/r143-treecode-count-leaf.patch`, and no code lands.

### The Best tier's descent hint price (R143)

R143 landed the descent's 8-byte slot-pair read plus two child-line prefetches for 2.3 to 2.7 percent of `textreal.best`'s wall and +6.6 percent of its instructions, and named the selected-child form as its open lever. This lane built that form and refuses it: dropping the unselected prefetch and one of the two `ring_base` computations removes 12.8 of the 17.0 instructions per descent step the hint costs, and the wall reads slower on both cells. The price is not what the hint sells, the placement is.

**Method.** One release build of this tree against the landed build of the same tree, `codegen-units = 1`. The form (patch `r143-deep-selected-only-hint.patch`, target dir `zstdx-targets/r143-deep-out`) moves both `prefetch_l1` calls out of the pre-compare position and into the two ordering arms, each hinting `cand` right after the arm assigns it, so one child's address is computed and one line is fetched per step. Every pass is `prof enc 13 1` over the full 32 MiB payload and prints the frame xor. Counters are interleaved `perf stat -e cycles:u,instructions:u` passes under the shared machine lock, five rounds a side on textreal and three on jsonreal. Walls are position-balanced interleaved rounds under the exclusive machine lock, six a side on textreal and four on jsonreal. Both cells are byte-identical to the landed build by the frame xor, and the descent steps are R137's census, 54,239,488 and 9,693,119.

<!-- prettier-ignore -->
| 32 MiB level 13 | textreal landed | textreal selected-only | jsonreal landed | jsonreal selected-only |
|---|---:|---:|---:|---:|
| instructions per step | 275.8 | 263.0 | 527.2 | 514.7 |
| cycles per step | 254.7 | 258.3 | 408.9 | 401.2 |
| wall median | 3.2180 s | 3.3055 s | 0.7140 s | 0.7275 s |
| wall ratio against landed | 1.0000 | 1.0272 | 1.0000 | 1.0189 |

The landed column matches the R143 record's 276.6 and 527.3 instructions per step. The wall rounds are textreal 0.988 1.127 1.031 0.985 1.095 1.000 (median 1.0156, the selected-only build faster in 2 of 6) and jsonreal 1.013 1.025 0.994 1.073 (median 1.0189, faster in 1 of 4). The cycle counters follow the wall on textreal, 1.014 against it, and read 0.981 on jsonreal, so jsonreal's 1.9 percent wall reading sits inside this host's spread while textreal's does not.

**The hint's price, decomposed.** The hint's own cost is +17.0 instructions per descent step on textreal against the stock build (276.6 against 259.6) and +15.4 on jsonreal (527.3 against 511.9). The selected-child form removes 12.8 and 12.5 of those, i.e. 693.8M and 121M instructions, 75 and 81 percent of the hint's whole price, most of it the two ring-slot masks and address adds. What it cannot remove is the pair read, and what it moves is the issue point: the landed hint names both children between the pair read and the ordering compare, the selected-only form names the taken child inside the ordering arm, so its address computation and its prefetch are both conditioned on the branch and neither is on the path a mispredicted arm takes. The hint buys 6.8 cycles per step (280.2 against 273.4) for its 17 instructions, and this form keeps the fetch while dropping 75 percent of that price, so the wall's 2.7 percent loss is the placement's and not the price's.

**The other two candidates, refused before a build.** Predictable early hints have no in-hand predictor: the DUBT node carries the two stored child slots and nothing else, and the side the walk takes is the ordering byte compare itself, so the only degenerate predictor is a child equal to the null link, whose ring base is the constant 0, i.e. the ring's first line, which the fill writes first and every search reads from and which therefore is an L1 hit already; a test on that predicate is charged on all 54.24M steps to save two instructions on the 10,030,230 steps that end at the admission, 18.5 percent, a net loss. The same-line skip is dead by five orders of magnitude: the ring's 8-byte pair puts eight positions on a 64-byte line, so a child shares its parent's line only when both ring indices fall in one 8-position window, 8 of the Dense class's 2^22 positions and fewer of the Far class's 2^23, and the leaf arm needs the child's own slots loaded to know it is a leaf, which is the fetch the hint exists to move.

**Verdict.** Refused, no code lands. The selected-child form is byte-identical on both cells, cuts 4.6 and 2.4 percent of the cell's instructions, and reads 1.027 and 1.019 of the landed wall. What this prices is the exchange rate the round asked for: the hint's two address computations are 12.8 instructions per step and they are not what the 2.5 percent of wall is paid for, because the same fetch issued from the taken arm loses 2.7 percent. R140 lane F's law holds at the hint site from the other side too: an instruction the hint spends before the ordering compare is free, and an instruction it saves there is not. Reopen with a placement that keeps both children's issue ahead of the compare at one address computation, which the loop does not spell today because a child's slot index is `2 * (child & mask)` and both forms compute it at the child, or on a host whose A/B width is under one percent so the jsonreal reading resolves.

### The Best tier's descent pair as work (R144)

R143 landed the descent's 8-byte slot-pair read plus two child-line prefetches for 2.3 to 2.7 percent of `textreal.best`'s wall and named the selected child's line read as part of deciding as the open lever: the hint's fetch is the next step's own demand, so a form that resolves the child address before the compare, or keeps both children's lines in flight, would convert the hint into work. This lane built the three spellings and refuses the direction on the wall: the landed form cuts 6.6 percent of `textreal`'s instructions for its 2.5 percent, and the same fetch demanded instead of hinted costs *more* cycles than it saves. The census and the tables are in [matchers](../perf/matchers.md#the-best-tiers-descent-pair-as-work-r144); patches `zstdx-targets/r144-tree/r144-{h1,f2,w2}.patch` and the binaries they measured are beside them.

**What the three forms cut.** `h1` issues the landed pair read and both hints before the count instead of behind it: -1.04 percent of `textreal`'s instructions and +0.73 of `jsonreal`'s, 0.9975 of `textreal.best`'s wall over eight position-balanced rounds. `f2` is the round's candidate: it drops the hints, demands both children's slot pairs before the ordering compare and carries the taken one's pair and ring pointer across the back edge, so the loop top computes no ring base and the next step's pair is a register. That is -3.61 percent of `textreal`'s cell and -1.65 of `jsonreal`'s with no new spills (63 spill stores in `find_best_inner`'s body on both builds, 24 more static instructions in a 1223-instruction body), and it reads 1.0102, 1.0063 and 1.0074 of `textreal.best`'s wall in three sessions of twelve, eight and six rounds and 1.0027 on `jsonreal.best`. `w2` keeps the landed form and hints the two children's *window* lines as well, the next step's count fetch: -0.19 and -0.91 percent of the two cells' instructions, 1.0072 and 0.9993 of the wall.

**Why the twin demand loses.** The step's binding chain is the count and the ordering compare, not the ring pair read: R140 measured the out-of-order engine issuing the next step's pair load in parallel with the compare's bytes, and the landed hint's whole win is the line being in L1 when that demand arrives, not the load's position in the instruction stream. `f2` therefore shortens a chain the walk is not waiting on and pays for it — two register-filling L1 loads per step instead of one load and two hints, i.e. one more entry in the load queue and one more live value across the compare on a walk R131 measured at 0.047 misses per cycle with its miss machinery saturated. The 3.61 percent instruction cut is real and unsold, which is R140 lane F's law at a fourth site with the sign reversed: an instruction the hint spends before the compare is free, and the load that replaces it is not.

**The same-line skip is arithmetically dead.** The children share one 64-byte ring line on 8.16 percent of `textreal`'s and 11.18 percent of `jsonreal`'s pair-read steps, far more often than the ring grid suggests because a bucket's repeat run inserts adjacent positions beside each other. Even so the case is worth one prefetch and its address computation on those steps, 0.09 to 0.12 percent of `textreal`'s cell and 0.06 to 0.08 of `jsonreal`'s, while naming it costs a compare and a branch on all 54.24M and 9.69M steps. The landed form has no fill to save there either: the second hint targets a line the first already has in flight.

**The fallback item is operator-level.** `best-tier-far-domain-residue`'s byte-identical set was closed by R142, which built the fill's paired-slot store, the dead ring prune and the second block-end test alone and together: 3.60 percent of the instructions for no wall, at a ratio price for the probe diet and no byte-identical spelling for the prune. Its remaining axes are the operator-authorized 4 MiB class point (a ratio trade, not a lane decision) and the far head table (refused at R137 with its grid), so the descent's exhaustion hands the item back unchanged rather than opening a new lane slice.

**Verdict.** Refused, no code lands. The pair read, the two hints and their placement are what the tier's 2.5 percent is; every form that turns the fetch into a demand, moves it earlier, or adds the same hint on the other on-chain line reads flat to 1 percent slower for its instruction cut. Reopen with a host whose A/B width is under one percent so the flat readings resolve, or with a node and ring form that removes the *count*'s load rather than the pair's, which is the only fetch the step chain waits on and which R141's prefix prune and R140's chain audit already refused from the other side. The three measured forms are kept as patches because prose cannot reproduce their register allocation.

### The json Best cell's search budget (R145)

The `json.best` cell reads x0.46 against libzstd-13 at 78 MiB/s and resolves the `Near` class, so its tree is a 4 KiB domain and its search is a short walk. The descent body's forms are closed by the R140, R142, R143 and R144 refusals, so this lane read the cell's own position counts and priced the round's four bookkeeping candidates there. The census and the effort table are in [matchers](../perf/matchers.md#the-json-best-cells-search-budget-r145); nothing landed.

Counts per 32 MiB encode: 6,977,625 searches, 2.46 descent steps each, 4.526 count calls each, 28.1 percent of the visited candidates strictly improving, 98.2 percent of the walks ending at the admission window, 1.84 percent at the 16-compare budget, and the ring prune firing zero times.

(a) The search's level-wide effort counters. Priced by one throwaway `ZSTDX_BT_SEARCH_LOG` latch over S2 to S6, three interleaved rounds per level: the stock S4 row is the knee on both axes, S5 and S6 move the frame by -0.003 and +0.003 percent (ladder geometry noise) and lose 3 and 8 percent of wall, and S3 buys 7.7 percent of wall for +0.198 percent of size, S2 35 percent for +1.566. The candidate set the extra budget would reach does not exist on a 4 KiB domain, which is why the byte curve saturates above the stock row. S3 is a ratio trade the operator has not authorized; refused. R152 priced the latch on the `Dense` and `Far` classes (`textreal`, `dll100`, `jsonreal`): above stock S5 and S6 do move bytes there (-0.19 to -0.66 percent for 17 to 69 percent more wall) while below stock S3 and S2 cut 17 to 51 percent of wall for +0.59 to +4.70 percent of size, so the stock row stays the knee, the default effort is unchanged, and the table is in [matchers](../perf/matchers.md#the-best-tier-search-budget-across-the-dense-and-far-classes-r152).

(b) The per-node bookkeeping. The batch sort is 14,411,791 steps against the descent's 17,169,435 on this cell, and R137 priced the whole pricing apparatus (the ladder's per-candidate price and its booking) at 1.56 to 5.14 percent of a cell's instructions and 1.81 percent of its cycles, under the bar at the shape where it is largest. This cell's budget census writes the same ledger from the other side: the bookkeeping is the tree's insertion path, so a form that removes it removes the candidate set every later search reads.

(c) The block-splitting decision. The Best rows run the fixed 128 KiB block grid and the cell terminates a walk early only 293 times in 6.98M searches (`OPT_NUM` or block end, 0.004 percent), so there is no early-ending block whose warm-up could be amortized; the row's per-block warm-up (the store gate's literal scale and the head verdicts) is charged 256 times per 32 MiB by construction. R140's per-block two-row selector already priced the block-scoped form at 1.22 to 1.25 times the deep row's own wall for 44 B of `textreal` and nothing on `jsonreal`.

(d) The row tree's ring prune. Zero fires on this cell as on the two real shapes: the class's `chain_reach` and its ring half are the same `SHRINK_REACH` clamp, so `cidx <= idx - ring_half` cannot be true for an admitted candidate. R142 measured the deletion at -1.91 percent of `textreal`'s instructions with no byte-identical spelling (the small-src btlazy row keeps the arm live) and refused it; the same arithmetic holds on the near class.

Verdict: no code lands. The cell is issue-bound at IPC 3.16 and 210 instructions per input byte, its budget counter is at the knee on both axes, its bookkeeping is the insertion path, and its block grid never ends a block early. What this lane adds is the cell's own census, which the tier's records previously carried only from the real payloads: the search is 4.5 count calls per position at a 28 percent improve rate, so a future lever has to shorten the count or the step, and both are the refused classes.

### The level-1 emit's two-pass fusion (R146)

R146 named the row's two-pass emit as the largest non-scan term: `push_seq_packed` copies every literal run out of the window into a staging `Vec<u8>` and pushes one 16-byte `SeqWord`, and `encode_sequences` re-reads both to build the literals section and the bitstream. This lane priced all four spellings of the fusion on the three structured payloads. Nothing lands: the post-pass's volume is the tables' arithmetic, one of the two fusions is already the tree's shape, and the structure the other can delete is 1.8 percent of the cell, 0.7 percent of wall at the cell's own exchange rate.

The census, Callgrind self cost per 32 MiB level-1 bulk single-thread encode ([perf](../perf/matchers.md#the-level-1-emits-two-pass-staging-r146)): `encode_sequences` reads 199.61M Ir on textreal (12.43 percent), 198.27M on text (14.82), 135.50M on json (14.28) and 73.89M on jsonreal (13.70), which is 82.0 instructions per sequence on all four payloads, while the staging reads 1.74 to 1.89 percent of each cell. `perf record` puts the symbol at 11.68 percent of textreal's cycles and the staging's `memmove` at 0.87.

(a) **The emission fused into the scan.** Blocked by the format, not by a layout gamble. `encode_sequences` seeds the three tANS states from the block's last sequence and walks backwards, one transition per channel per sequence, and each emitted value is a function of the block's ll, ml and of tables. `choose_tables_fast` chooses those tables from the histogram of all of the block's codes, so no transition can be computed before the block's last sequence is known. A scan-time emitter has to commit to a table ahead of the block's close, and the only tables it could commit to are the predefined ones, which rewrites the sequence section of every block that selects an encoded, repeated or RLE table. The per-sequence volume it would move is irreducible arithmetic, and the row's emit tail already reads 0.73 to 0.77 of libzstd's per-sequence volume (R139).

(b) **Staging only what the emitter cannot reconstruct.** The tree's current shape is this direction taken to its end: `seq_codes::pack_seq` computes the three wire codes and the merged add-bit payload in the emit path, at 43.12M, 38.48M, 30.45M and 16.90M Ir (2.7 to 3.2 percent of the cells), so the block encoder reads no (ll, ml, of) triples, and the repcode history is likewise decided during the scan (`do_offset_history`, 16.6M Ir on textreal). Staging the raw triple instead would move `pack_seq`'s work into the post-pass and add a second decode, the direction the record already prices as a loss in the add-bit-packing refusal. What the post-pass still re-reads is the packed 16-byte word: two loads per sequence, 2.4 percent of the symbol and 0.2 to 0.4 percent of the cell.

(c) **Streaming the literals into their final block.** The literal bytes cannot skip the staging buffer without rewriting the literal encoder's input. `histogram_literals` and the four-stream Huffman writer both take one contiguous literal slice, and the writer's dual-accumulator body addresses its stream cursors off that slice's base. The literal runs are ascending but disjoint spans of the window, separated by the match bytes, so a span-directed encoder would walk every literal byte once per consumer through per-span bounds arithmetic instead of once per contiguous slice. The copy it would delete is 23.4M Ir on textreal (1.5 percent): 18.28M of `alloc::vec` staging plus 5.05M of `memcpy` there, 17.97M total on json. Writing the literals into the output buffer's tail instead keeps the copy and adds an in-place Huffman pass whose destination region and stream cursors overlap the unread source.

(d) **Reshaping the post-pass to cut its stack traffic.** `perf annotate` reads 19.2 percent of `encode_sequences`' samples on an instruction with a stack operand, 2.2 percent of the cell, so its epilogue-only values were the one candidate left inside the term. The three `table_size.ilog2()` results sat in the preheader beside the states and stayed live across the loop with the three table references. Computing them after the loop drops the symbol's stack-operand instructions from 81 to 76 and costs 0.76 percent more instructions per encode, 32,343,713,603 against 32,100,332,604 over twenty textreal encodes, because the loop's allocation re-rolls into a larger frame (0x98 against 0x88). Refused; the form is `zstdx-targets/r146-s/r146-seqpass-loghoist.patch` beside `zstdx-bench-hoistlog`, the binary it was measured against is `zstdx-bench-base` at base 03b99572, and the form is byte-identical on the full 98-frame bulk ladder (`dump --all-levels --parallel 2`, `diff -r` empty).

Verdict: refused, no code lands. The ceiling of the whole fusion is the staging, 1.8 percent of the row's cells at 29.11M Ir on textreal, 24.27M on text, 17.97M on json and 9.37M on jsonreal, and the cell's exchange rate of 0.4 percent of wall per percent of instructions prices it at about 0.7 percent; the 12.4 to 14.8 percent the census named is the tANS body, and no byte-identical form moves it earlier than the block's histogram. Reopening needs a block format whose entropy tables are known before the parse (a dictionary or previous-block decision taken at the frame level), or a literal encoder that consumes window spans directly, and neither fits the round's bar from the staging side.

### The RLE gate's memory-side forms (R146)

The landed R146 form cuts the gate's loop to one branch per 256 bytes and moves the 32 MiB `zeros` cells 5 to 6.7 percent, but the 32 MiB payload still reads 65,547 MiB/s against 111,418 at 4 MiB. This lane priced the round's three memory-side spellings of that gap on the same cells; all three lose, and none lands.

**Method.** One release build per form against the R146 build, `codegen-units = 1`, every pass pinned to one core (`taskset -c 2`). The cell reading is `matrix --mode enc-st --parallel 1 --budget-ms 200` over the 32 MiB synthetic shapes, six interleaved position-balanced rounds a side, medians; the sweep reading is `prof enc 1 <iters>` over truncated `zeros.raw` payloads, 6 interleaved rounds a side, medians. Both tables are throughput ratios of the form over the R146 build, so above one is faster. The harness's own `x` is the per-round time ratio `a/b` of `AbReport::print`, which points the other way from a throughput ratio.

**The forms.** *p1* keeps the R145 per-block loop and issues one `_mm_prefetch::<_MM_HINT_T0>` per 64-byte block 512 bytes ahead, behind a bounds test. *p2* is the landed four-block loop plus four T0 prefetches per group, one per line, 2 KiB ahead. *c2* splits the scan into two cursors, four blocks from each end per iteration, so the stream has two independent sequential chains and eight loads in flight before the branch.

<!-- prettier-ignore -->
| 32 MiB zeros | R146 build | form | form/R146 |
|---|---:|---:|---:|
| p1, 512-byte prefetch | 64,038 | 54,300 | 0.848 |
| p2, 2 KiB prefetch on the four-block loop | 66,848 | 54,858 | 0.821 |
| c2, two cursors | 65,719 | 55,849 | 0.850 |

**Why every memory form loses.** The gate is one strictly sequential read of the caller's frame. The L2 stream prefetcher already tracks that pattern at the demand stream's own rate, and an explicit request for a line that the streamer already has in flight does not add a fetch, it adds an entry to the same L1 fill buffers and L3 request queue the demand loads need: p1 pays 15 percent and p2, which spends four requests per 256 bytes, pays 18. c2 is the same contention from the other side, two streams halving the tracker's depth per stream and tripling the loads in flight on a loop that is already limited by the memory side's service rate, not by the number of independent loads.

The instruction side has no room either, and this lane's landed form spends it. `perf stat` reads one gate pass per frame, 3.31M instructions or 0.0987 Ir/byte on the R145 loop and 1.55M or 0.046 on the landed one, each exactly its loop's rate, and 256 block entries per 32 MiB, so the call prologue and the loop's own trip count are both out: the same instructions and the same L1 misses per line at 16 and 32 MiB run 1.8 times the cycles at 32 MiB, which is stall time on the payload's own cache state. An in-crate sweep scanning one reused 32 MiB buffer back to back read the pre-R146 kernel at 91.5 GiB/s at every size from 256 KiB to 32 MiB, so no form of this loop carries a size term by itself.

**Verdict.** Refused, no code lands beyond the landed loop fold. Reopen with a host whose uncore events expose LLC traffic and a protocol that separates L3 hits from L2, so a form can be priced on the miss class rather than on its request count; software prefetch and multiple cursors are closed for this access pattern on this host. The measured forms are patches under `zstdx-targets/r146-g/`: `r146-gate-prefetch512.patch`, `r146-gate-unroll4-pf2k.patch` and `r146-gate-twocursor.patch`, each beside the binary it measured (`bench-pf512`, `bench-u4pf2k`, `bench-twocursor`). The landed loop's own diff is `r146-gate-unroll4.patch`, measured by `bench-u4final`.

### The prose Best cell at the R146 census

The R146 encode-speed census ranks every deficit by the wall it spends, and the two `textreal.l13` cells own 1.272 s of its 2.270 s total: `x1.285` bulk at 12 against 15 MiB/s and `x1.192` stream at the same rates, on a 10,031,681 B frame against libzstd-13's 10,076,215 B. That is 3.5 times the next cell's bulk deficit (`dll100.l13` at `x1.079` and 0.219 s) and 56 percent of the whole census's deficit. This lane re-measured the cell's regime and refuses it as a floor: no byte-identical form on the Best row has a claim, and the only lever left moves bytes under an operator decision.

**Method.** The census cells are `matrix --mode enc-st --parallel 1 --budget-ms 200 --full-ladder` and its `enc-stream --no-mt` twin, one exclusive lock hold, 32 MiB `bench/corpus/textreal.raw`; `x` is `AbReport::print`'s zstdx-over-libzstd time ratio. The cell counters are six alternating `perf stat` passes of `prof enc 13 1` over the same payload pinned to one core, medians: 14,052,443,670 cycles and 15,030,470,695 instructions (13.77 to 14.79G and 15.03 to 15.06G across the six), IPC 1.07, 2,190,071,041 branches with 143,858,668 misses, 397,206,811 cache references with 170,622,266 misses and 92,585 dTLB load misses per encode, 2.60 to 2.80 s, which reproduces the matrix cell at 12 MiB/s.

**What the counters say.** The cell is latency-bound: 448 instructions per input byte at IPC 1.07, against the json Best cell's 210 at IPC 3.16. The wall follows the descent's dependent loads, not its issue volume, and the tier's own record is that instruction cuts here do not convert: R140 lane I removed 540.9M instructions from the compare's run loop and entry stub for zero cycles, R142's three byte-identical ablations cut 3.60 percent of the cell's instructions for a wall inside the host's spread (1.0085 and 1.0021), and R144's f2 removed 3.61 percent of `textreal`'s instructions and read 1.0102, 1.0063 and 1.0074 of the wall in three sessions. The one form that has converted is R143's parent slot-pair read plus two child-line prefetches, 2.5 percent, and it is landed; the forms that would shorten the chain instead of its instruction count are priced: the selected-child-only hint reads 1.027 of the wall for its 4.6 percent instruction cut, and the node-carried candidate signature that removes the compare's demand fill prices at +20.3 percent of the wall for the doubled ring.

**The floor.** At this geometry the cell is the tree domain's step count times the descent's chain latency: 54,239,256 steps of R143's census over 14.05G cycles is 259 whole-encode cycles per step, and the candidate set that fixes the step count is byte-determining. Every byte-identical body form is exhausted with its price on record, and the remaining domain levers, the 4 MiB class point below the knee (0.752 of the stock wall for 9.93 points of size on jsonreal) and the class rule itself, are ratio trades the operator owns; prose resolves `Dense`, so the R135 far-domain landing never armed here and a prose far class would be a new class decision, not a fold. No code lands. Reopen on a form that removes a descent step at byte identity, or on an operator-authorized domain or class point for the prose payload.

### The encoder's emit copy is a literal staging store (R146)

The R148 decode landing halved the match copy's loop conditionals by copying the first 16 bytes before the loop and running two 16-byte chunks per trip. The encoder writes a sequence into its literals-and-matches stream at the same point of its own pipeline, so this lane censused that copy before pricing the same shape at byte-identical output. The copy is the literal run: both encoders stage the pending literals at the moment the match is emitted, libzstd through `ZSTD_wildcopy` in `ZSTD_storeSeq` and we through `push_seq_packed`. x is `AbReport::print`'s zstdx-over-libzstd time ratio throughout, so x > 1 is our deficit.

**The census.** `perf stat -e branches:u,instructions:u,branch-misses:u` on `prof enc 9 1 bench/corpus/textreal.raw` retires 1,198.90M branch instructions, 8,492.06M instructions and 34.8 to 35.4M mispredicts per 32 MiB level-9 bulk-ST frame. Callgrind (`--tool=callgrind --branch-sim=yes`) on a 4 MiB textreal slice reads 1,082.76M Ir and 116.62M conditional branches. The emit copy's whole class is one two-arm gate with no loop in either arm: a literal run of 8 bytes or less takes a single `overrun::store_u64`, and a longer one takes `Vec::extend_from_slice`, which reaches `__memcpy_avx_unaligned_erms` at 444,848 Ir and 240,096 simulated conditional branches over the slice, 0.04 percent. The encoder has no 16-byte chunk loop to halve, and the R148 shape's loop edge count is zero on this side by construction.

**The priced form.** The arm a chunk loop would replace is the long one, so the form gives runs of 9 to 32 bytes the reference wildcopy's shape at one loop-free step: a 16-byte load-store pair (`overrun::store_copy16`) plus a second unconditional pair, with the overrun cut by `publish_len`, against the same window-bounds guard the 8-byte arm already carries. The staging reserve grows from 8 to 32 bytes for the 31-byte overshoot. Output is byte-identical by construction, and the gate is a `flock -s` hold over `dump --levels 1,3,9 --parallel 2` (21 frames) and its `--stream` twin (84 frames) on the base and candidate binaries: `diff -r` is empty.

The instruction control is `perf stat -e instructions:u,branches:u` on `prof enc <level> 1`, interleaved base and form, medians flat to the last digit over two runs:

<!-- prettier-ignore -->
| textreal 32 MiB | base Ir | form Ir | delta | base branches | form branches | delta |
|---|---:|---:|---:|---:|---:|---:|
| level 1 | 1,606.02M | 1,599.66M | -0.40% | 177.13M | 176.17M | -0.54% |
| level 3 | 1,580.41M | 1,544.83M | -2.25% | 182.17M | 187.74M | +3.06% |
| level 9 | 8,492.06M | 8,454.64M | -0.44% | 1,198.90M | 1,202.56M | +0.31% |

The form therefore buys 0.4 to 2.3 percent of the instructions and pays 0.3 to 3.1 percent of the branch stream, which is the wrong sign on the term class the round is measured against.

**The wall.** One `flock -x` hold, six invocations alternating `base, cand, cand, base, base, cand` at `--parallel 1 --budget-ms 200`, so 9 rounds a side on each balanced cell and 15 on text.balanced, medians of the per-invocation x, where x is our time over libzstd's (a ratio above 1 is our deficit) and every row ran in every invocation's single process:

<!-- prettier-ignore -->
| cell | base x | form x | delta |
|---|---:|---:|---:|
| json.balanced | 0.774 | 0.775 | +0.1% |
| text.balanced | 0.879 | 0.869 | -1.1% |
| jsonreal.balanced | 1.007 | 1.015 | +0.8% |
| textreal.balanced | 1.241 | 1.225 | -1.3% |
| json.balanced.mt16 | 0.401 | 0.381 | -4.9% |
| dll100.balanced.mt16 | 1.931 | 1.790 | -7.3% |

The two prose cells move the sign the instruction control predicts, 1.1 and 1.3 percent, and the two record cells stay inside their per-invocation spreads, so the single-threaded cells read as noise around a 0.4 percent cut and none of them clears the band. The two MT cells read 4.9 and 7.3 percent, which a 0.44 percent work cut cannot buy: `dll100.balanced.mt16` runs 8 jobs of 12.5 MiB posted within a millisecond, so its wall is the slowest job on one core's placement ([measurement](../../pitfalls/workflow/measurement.md)), and the session's `json.fast.mt16` control row moved 0.307 to 0.496 inside the base arm alone. The form's code growth is therefore a placement draw on the MT cells and a sub-band cut on the ST ones.

**Verdict.** Refused. The loaded arm is the emit copy's whole cost, 0.44 percent of a level-9 frame and 0.40 of a level-1 one before the form, so no store shape on it can reach the 2 percent wall band, and the wall reads under the band on every single-threaded cell: the level-9 cell's copy class is 40 times under the bar and the level-1 cell's is 5 times under it, and the level-1 emit's two-pass staging that owns the bytes is already refused on its order constraint ([the level-1 emit's two-pass fusion](matchers.md#the-level-1-emits-two-pass-fusion-r146)). Reopen with a scan-side emit that keeps the literals' single consumer, on a level-9 shape whose frame is literal-dominated, or on a second position-balanced session that reproduces the two MT cells' 5 to 7 percent, which needs its own control for the cell's one-core placement. The form is `zstdx-targets/r146-p/r146-enccopy-litwide.patch` beside the binary it measured, `zstdx-bench-cand`, with the base build beside it as `zstdx-bench-base`.

### The prose Best cell's search geometry (R146)

The R146 census ranks `textreal.l13` first at bulk x1.285 and stream x1.192, 1.272 s of the round's 2.270 s, and the tier's body forms are closed on record. This lane counted the harvest instead of the body: searches, descent steps, improving and kept candidates with their offsets and lengths, the emitted match-length histogram and the emitted block structure, on `textreal` against `json` at level 13. The census and the class reading are in [matchers](../perf/matchers.md#the-prose-best-cells-search-census-r146); the probe is `zstdx-targets/r146-x/r146-bt-census.patch` beside `zstdx-targets/r146-x/build` and `census-bulk.log`, and nothing lands.

**The mechanism, in three counts.** Prose pays 3.16x json's descent steps per input byte (1.617 against 0.512, 54,239,256 against 17,169,435) at 2.05x the census cycles per step (259 against 127), and 3.16 x 2.05 = 6.5 is the `json.best` 78-79 against `textreal.best` 12-15 MiB/s cell ratio. The step-count term is the payload's match length: prose emits 2.30x more sequences (2,632,342 against 1,143,685) at 0.48x the mean length (11.68 against 24.43 B), so each short match pays a full search, and prose actually searches 0.63x as often per emitted sequence (3.85 against 6.10). The per-step latency term is the domain class: `textreal`'s head samples 66-79 symbols with 0.34-0.54 percent 32-byte twins and resolves `Dense` (hash log 22, 4 MiB reach, 32 MiB ring), while `json`'s 38-39 symbols resolve `Near` (4 KiB reach, 32 KiB ring). The kept candidates sit 474,045 B back on prose and 1,013 B back on json, inside each class's own reach, so the 2.05x cycles per step, 6.1x L1d load misses (258.9M against 42.2M) and 87x dTLB load misses (67.1M against 0.77M) are the Dense ring's dependent-load path against an L1-resident tree.

**The three candidate shapes the census names, measured and refused.**

(a) *The tree's depth or width on prose's long-distance repeats.* Real and named: the kept candidate's mean offset is 474 KB against json's 1,013 B, 45 percent of prose's sequences sit at 128 KiB or more while json has nothing past 4 KiB, and the unsorted-chain backlog is 3.96x per search (1.657 against 0.418 batch-sort descents, one budgeted descent each). But the class rule already gives prose the widest class its head can take: the recorded frontier brackets it from both sides: `Far` reads 1.29x the Dense wall for 1.62 points denser (R140-g), and the 4 MiB ring below it reads 1.55x the cell for 2.94 points sparser (R135), while `Near` costs 44 percent more size (14,462,864 against 10,031,685 B) with no wall point of its own. Both directions are operator ratio trades, not lane decisions. The batch-sort backlog is the fill's O(1) architecture and is byte-bearing (R145 priced the bookkeeping as the insertion path); no byte-identical form reads it.

(b) *The accept bar rejecting near-matches that json's structure makes rare.* Refused by the counts: 31.83 percent of prose's descent steps strictly improve against json's 28.14, and the kept-candidate rate is 2.28x per search, so the bar rejects no more on prose. The compare budget is not binding either (0.88 against 0.04 percent of searches exit at it, the rest at admission), and R145 already sat the budget at its knee on both axes.

(c) *The block boundary landing mid-repeat.* Dead at the Best row's fixed 128 KiB grid: 256 parses and 256 segments on prose (257 and 257 on json, no LDM segments), and 84 emissions of 2.63M end exactly at a block end against json's 134 of 1.14M. There is no strip-width distribution to act on: the btlazy rows run no pre-split and no Greedy-class strip verdict exists on this tier.

**The one search-side term the counts do find is below the bar.** Prose's searches hit a repcode on 1.5 percent of searches against json's 35.6, so 98.5 percent of the three hoisted rep probes are dead on this cell, yet the emitted rep share (2.72 against 43.9 percent) keeps the per-block verdict on `Full`. R142 already measured the full-to-rep0 diet at -6.48 percent of `textreal`'s instructions for a wall reading of 0.998 (twelve rounds), which this census explains rather than reopens: the cell is latency-bound at IPC 1.07, and instruction cuts on the probe block do not convert. The diet is also byte-bearing (+0.014 percent of prose's frame, +0.42 of jsonreal's), so its ceiling is a ratio trade priced as flat.

Verdict: refused, no code lands. The cell is the Dense class's step count times its ring latency, both terms are the per-frame class verdict, and the only lever that moves either is the operator's domain frontier (the 4 MiB ring below Dense 1.55x its wall for 2.94 points sparser; `Far` 1.29x for 1.62; `Near` +44 percent of size). Reopen on a byte-identical form that removes a descent step without moving the class, or on an operator-authorized frontier point for the prose payload; a body instruction cut or a probe-diet form has the flat readings above against it.

### The level-9 prose cell is the row search (R146)

The [R146 census](../perf/matchers.md#the-r146-encode-speed-census) ranks `textreal.l9` bulk third at 0.120 s on x1.229 and 61 MiB/s, against `text.l9` x0.880 at 869 MiB/s. The [decomposition](../perf/matchers.md#the-level-9-row-on-prose-is-the-row-search-with-both-level-9-extras-dormant-r146) puts 96.4 percent of the bulk wall and 86.8 percent of the stream wall in `start_matching_codes`, both named level-9 extras dormant: the storage verdict resolves both heads to the balanced row twin `row(r4)` with the cold head compiled out and the LDM parked by its 128-symbol alphabet gate, so no chain scan, DUBT head or bucket fill runs on either cell. Inside the row the search closure owns 34.07 percent of an 8 MiB encode's instructions and the phase-1 candidate collection 18.8, against 2.1 for the per-probe insert and about 4 for the emit-and-fill closure together. The term is therefore the row-search body, which the row-scan lane owns and which the level-6 refusal already leaves open.

**The form priced and refused.** Direct `row_search::<ROW_LOG, RAMPED>` calls at the two sites instead of the in-loop `search` closure, byte-identical by construction. The patch is `zstdx-targets/r146-z/textreal9-rowclosuredirect.patch`. Six alternating passes a side at `--parallel 1` and `--budget-ms 600` read textreal.l9 bulk x1.242 against 1.230, text.l9 bulk 0.883 against 0.885, jsonreal.l9 bulk 1.014 against 1.008, dll100.l9 bulk 0.980 against 0.967, textreal.l9 stream 1.110 against 1.120, text.l9 stream 1.134 against 1.147 and dll100.l9 mt8 1.686 against 1.687, so the closure was already folded and the two stream cells lean 1 percent the wrong way. Refused; no code lands.

What the counts also close: the emit-and-fill closure is a 4 percent term and its fill volume is equal across the two payloads (about 30.1M against 33.4M covered match bytes), so it cannot carry a 14x wall difference; the level-9 LDM is not a cost on prose because the first block parks it before `ldm_generate`; and the cold head cannot be priced again without the class switch `BALANCED_ROW_HEAD_COLD_START`, which the class reading priced at 19.1 percent of a textreal encode for 0.080 percent of size.

Reopen on a byte-identical form inside the row search that removes a phase-1 step or a phase-2 verify per collected candidate, priced against textreal.l9 and text.l9 with textreal.l6 and textreal.l13 as controls; the ownership handoff is the row-scan lane's, and this cell's 15.1x sequence volume means any per-search cut lands here 15x in absolute terms while the synthetic `text` cell stays at parity.

### The Best tier's compare volume sits in the batch sort (R146)

Recorded 2026-12-14 (R146). The [compare-volume census](../perf/matchers.md#the-best-tiers-compare-volume-census-r146) reconciles the recorded `cmp_calls`/`cmp_bytes` of both named cells: the batch sort carries 95.4 percent of `dll100.best`'s single-threaded compare volume and 98.5 percent of its stream-mt8 volume, and MT's 8.08x volume ratio is the sort's mean compare lengthening 3.10x (134.16 to 416.45 B) at identical searches, descent steps and sort counts. The descent, the one site whose compares involve the search position, reads 4.38 B per call single-threaded and 4.39 in the job grid. This pass prices the three forms the census names; nothing lands.

**(a) A filter that rejects a candidate on a cheaper field before the byte compare is the compare's own first word.** The only cheaper field a candidate has is its window's leading word, and `count_from`'s first operation is exactly that pair of 8-byte loads with a xor (`mismatch_in_word`, 11 Ir, the landed first-word prime). A filter placed above it duplicates it: on a reject the walk still needs the first-mismatch byte for its ordering decision, so the filter computes what the prime computes and skips nothing. The saving is zero instructions on every call the prime resolves and one added branch on the calls it does not, which is the batch sort's 74.2M calls of the 131.8M (`mean 134 B` on `dll100`). A filter that answers *before* the window read needs a field outside the window, which is (c).

**(b) The compare's early-out length already matches the mean on the prose cells and has no wall where it does not match.** The prime's word is 8 B. `textreal`'s mean compare resolves at 7.87 B in the descent and 8.04 in the sort with 61.1 and 64.6 percent of the calls in the 4-7 bucket, so the mean is inside the first word and only a narrower prime can change anything, which re-reads the line for the 61 percent that resolve at 4-7. `dll100`'s sort mean is 134.16 B, 16.8 words past the prime, and the job grid's is 416.45, but the early-out length has no wall to move there: R140 removed 540.9M instructions of the run loop's entry arithmetic and kernel stub for zero cycles, and R136 priced the cap arithmetic at 2 instructions per call with `LongCompare` armed for that tail by parse feedback. The short-compare cells are also where shortening it would charge: `json`'s means are 17.39 and 13.64 with 68.0 and 69.7 percent of the calls past 8 B.

**(c) The ring's 32 MiB does not force a re-read that a filter would have skipped.** The compare's first window line is demanded by the compare itself, and the ordering byte at `ml` sits in the word the count's last step loaded, inside the 8-byte block both the scalar run and the SIMD kernel read, so no call reads that line twice. The only read a cheap reject could skip is the ring's 8-byte slot pair, and that is not a re-read: it is the step's own dependent load, which R143's landed pair read plus two child prefetches already overlapped with the compare. A field stored in that slot is the node-carried candidate signature, R140's refused 8-byte form (+20.3 percent of the wall for the doubled ring) and R141's refused narrow widths (12 B per position for +18.6 percent on `textreal` and +5.4 on `jsonreal`). This census bounds its benefit from the call side: a signature of width `w` answers only the calls resolving inside `w` bytes, and those are 1.01 / 0.68 percent on `textreal`, 5.20 / 1.65 percent on `dll100`, 1.95 / 0.63 percent on `jsonreal` and 0.011 / 0.006 percent on `json`, for descent and sort. Four bytes of ring per position buys at most 5.2 percent of the calls on any measured payload.

**What the counts leave is the tree-maintenance volume itself, and it is byte-load-bearing.** At equal parse structure the job grid's sort compares are 3.10x longer than the frame-continuous tree's because the job tree sorts nodes it has not sorted before and its order therefore admits longer near twins; the form that removes that is R89's sorted strip fill, which was measured and falsified. `jsonreal`'s control reading fixes the same limit from the other side: it pays 136 compare bytes per input byte against `textreal`'s 34.7 and reads x0.991 to x1.007 against x1.285, so compare volume per byte is not the wall where the descent is latency-bound, and `dll100`'s volume is a compare-length term inside a loop whose instruction cuts have repeatedly converted at one cycle in seven rather than one in one.

**Verdict: refused, no code lands.** Every compare the census counts is on a bucket mate (94.8 to 99.99 percent resolve past four bytes), the inherited prefix covers the prose cells' whole mean, and 95 to 98 percent of the trees' volume is the batch sort placing the 1.0 to 2.2 candidates the chain phase collects, at libzstd's own structure and compare starts. **Reopen condition:** a node that carries a candidate signature inside the existing 8 bytes per position (R140's and R141's own condition), which would let the sort reject a candidate without its window line; or a tree whose batch sort does not re-verify a near twin per sorted node without moving the tree's order or the frame's bytes, which R89's sorted strip fill bounds at 3.10x of the volume for a measured wall loss.

### The batch sort's prefix key (R146)

Recorded 2026-12-14 (R146). The [prefix census](../perf/matchers.md#the-batch-sorts-compare-prefix-census-r146) leaves one admissible shape for the batch sort's volume: an order-preserving prefix key per stored node, ordering on the key and falling back to the long compare only on a tie. This pass priced it; nothing lands. **The `x` values on this page are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**The form and its exactness.** Store the first `K` window bytes of every position beside the ring (`K` 8 or 16), compare the inserted node's key against the candidate's, and on a difference order by the first differing byte and take `ml` from it; on a full-`K` tie resume the stock `count_from` at `K`. The fallback preserves the order exactly: lexicographic order is decided by the first differing byte, the key decodes exactly that byte when it lies inside `[start, K)`, and a tie proves the first `K` bytes equal, so the first differing byte is at or past `K` and the resumed compare finds the same `ml` it would have found from `start`. The tie set is not empty: with `K = 16` it is 11.6 percent of `dll100`'s sort calls, 4.1 of `textreal`'s, 14.6 of `text`'s, 25.9 of `json`'s and 47.1 of `jsonreal`'s.

**The decided calls buy nothing.** The stock compare already is this form at the compare's phase: `count_from` loads the 8-byte word pair at the inherited prefix, orders on the first differing byte of their xor, and falls back to the word run on equality. For the 55.2 and 58.4 percent of `dll100` and `jsonreal` sort calls whose inherited prefix is zero that pair is the key's first word, so the key form performs the same two loads, the same xor and the same `tz` and saves no instruction; a key at offset zero cannot serve the 44.8 to 41.6 percent whose prefix is past it at all, and half the prose cells' calls are past it too. What the key can remove is the tie set's skipped bytes, bounded by `tie calls * K`: 1.4 percent of `dll100`'s 9.96 GB and 0.45 of its stream-mt8 volume at `K = 16`, at a run cost of about 3 to 4 instructions per 8 byte step inside a compare whose two rows already read 14 percent of `textreal`'s instructions. `jsonreal` bounds the same term at 4.1 percent of its 4.34 GB.

**The key costs the ring.** `K` bytes per position is a second table beside the 8-byte ring, and the doubled and widened layouts are measured: R140's ring-resident key fingerprint reads `key8` +16.9 and `pad16` +15.4 percent of the wall on `skewed`, and the node-carried 8-byte candidate signature +20.3 percent for the doubled ring; R141's 12-B-per-position width reads +18.6 on `textreal` and +5.4 on `jsonreal`. A benefit bounded at 1.4 percent of one cell's compare bytes against a cost of 15 to 20 percent of the wall is refused by more than an order of magnitude, and the tail that carries the volume is the band no fixed width covers.

**Verdict: refused, no code lands.** The prefix form is the existing compare re-spelled at a less useful phase, and a stored key is the R140/R141 signature family at a wider width. **Reopen condition:** a key that costs no ring bytes beyond the existing 8 bytes per position, or an operator-authorized ring trade with a measured frontier point.


### One prefix key for the row, the sort and the search (R146)

Recorded 2026-12-14 (R146). The [three-consumer census](../perf/matchers.md#the-window-prefixs-three-consumers-r146) asked whether the first bytes the row's tag filter, the sort's inherited-prefix compare and the search's own hash and beat check each re-read could be one per-position prefix key. This pass priced that key and refused it; nothing lands. **The `x` values on this page are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**(a) The shared key does not exist in the tier.** The only per-position storage is the DUBT ring's 8 B of links and the row's 4 B entry, and neither holds window bytes. The row's tag is 8 bits of the same 5-byte hash that selected the row, so it is the prefix relationship in hash space and answers equality only, which is the row's filter and not a spare copy: the sort needs lexicographic order, and a hash prefix cannot give it. The scan position's own first word is not cached anywhere and does not need to be — the hash read, the phase-2 beat check and the extend all read the line the scan currently sits on.

**(b) The row cannot read a byte key at any width the tier can pay.** Its candidates are not position-addressable: 4-byte entries in a 16-slot row selected by 19 hash bits. Inside the entry a byte key does not fit, because an 8-byte entry is the two-line row the [level-6 record](#the-level-6-row-bands-4-byte-entry-is-at-its-floor-r146) established as the packing's whole property, and outside the entry it is a second table read at a random 4 MiB distance where the row today reads the window line it needs anyway.

**(c) The sort's key is the refused form, and the measured reuse distance says why.** Co-located with the ring pair the key doubles the 8-byte entry: the Dense ring `bt_log 22` is 32 MiB over 4M positions, so it becomes 64 MiB per finder, 512 MiB across eight workers against 256 MiB, with the 4 MiB reach span doubling its line count, and a table of its own costs the same bytes plus a demand line per compare. The fill writes 12 B per position, so the key is +67 percent of the fill's store volume. The read age of a value written at the candidate's fill and read at its compare is the compare's candidate age: 3.6 percent within 16 B, 5.1 within 64, 8.7 within 256, 10.5 within 1 KiB, 22.9 within 16 KiB, 40.2 within 1 MiB and 9.0 within 8 MiB on `dll100` L13, so half the key's reads are past L1d and 9 percent past L2, at exactly the coldness of the window line the key would replace. The benefit is bounded at the calls resolving inside the key, 88.4 percent of `dll100`'s sort calls but 4.7 percent of its bytes, which is [the prefix-key refusal](#the-batch-sorts-prefix-key-r146) reached a second time from the consumer side.

**(d) The MT term a key was proposed to reach is not in the band a key can answer.** The [far-bucket census](../perf/matchers.md#the-job-trees-far-compare-bucket-r146) bins the sort's compares by candidate age: every bucket at or under 1 MiB is worker-invariant between the frame-continuous and the job-grid arms (7.46 against 7.54 GB, 1.011x), and the whole 3.10x mean lengthening is the 1 to 8 MiB bucket, 2.79 against 23.85 GB at 1.2 percent more calls, 8.55x the bytes. The pairs are input addresses in both arms — no adopted strip enters the compare, and the sampled tail tuples reproduce byte for byte at the frame head — so the difference is the job tree's order admitting the far twin, not a second read of the same bytes.

**Verdict: refused, no code lands.** A cross-consumer prefix key has no bytes to share, the row's geometry cannot carry it, and the sort's copy is cold exactly where its original is; the MT term it was aimed at lives 1 to 8 MiB behind the search position, where no fixed width reaches. **Reopen condition:** the prefix-key record's own, a key that costs no ring bytes beyond the existing 8 per position; or an operator-authorized entry width with a measured frontier point. The far-bucket term's own reopening is an order or admission-span form priced byte-identically, filed as `best-tier-far-sort-bucket`.


### The level-6 row band's 4-byte entry is at its floor (R146)

Recorded 2026-12-14 (R146). The [level-6 probe split](../perf/matchers.md#the-level-6-row-probes-split-r146) reopened on a 24-bit entry form whose distance check is one compare without widening the row off its single cache line. This pass established the line budget, censused what the filter spends per search, and built the form the condition names; nothing lands, and the form is refused on instructions before a byte or wall run. That record's `x` values are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.

**The line budget fixes the entry at 4 bytes in the named cells.** The lazy band's level-6 row is `row(rowLog 4, H19, W21)`, so a row is 16 slots: 16 x 4 = 64 B, one line, which is the packing's whole property (`row_prefetch` prefetches one line below `ROW_LOG` 5 and two to four above). An 8-byte entry is 128 B, two lines, and buying the line back at `ROW_LOG` 3 halves the row to 8 slots, which changes the candidate set and therefore the bytes. Rows 10-12 already span two and four lines.

**The entry carries three things and phase 1 needs all three.** Eight tag bits (the SSE lane compare in `row_match_mask`), 24 position bits (the `abs + 1` biased wrap) and the all-zero code. The tag selects the mask bits, the position resolves the distance and the candidate index, and the zero code is the sentinel: never-written slots plus the one position per 16 MiB whose biased low bits are zero (`row_entry`'s doc). 2^24 positions plus one zero state in 2^24 codes sacrifices exactly one position (the R133 link-pair argument), and byte identity pins the sacrificed one at `abs ≡ 2^24 - 1`.

**What phase 1 spends per search.** Throwaway `AtomicU64` counters in `row_search_cap`, one `prof enc 6 2` pass per cell on the 32 MiB payloads (the counters add instructions; the ratios are exact counts):

<!-- prettier-ignore -->
| cell | consumed bits / search | collected / search | tag popcount / search | dist-0 hits |
|---|---:|---:|---:|---:|
| textreal | 4.90 | 4.87 | 7.39 | 0 |
| text | 6.09 | 5.93 | 10.05 | 382 |
| json | 2.00 | 2.00 | 8.33 | 0 |

The tag's eight bits and the row's fifteen are 23 bits of the same 5-byte hash, so a tag match is a 5-byte prefix match rather than a uniform 16/256 draw, and prose's repeated substrings put 7.4 to 10.1 of the 16 slots in the mask on every search: the 8-attempt budget binds only on masks above 8, and phase 1 runs 5 to 6 iterations per prose search against json's 2. The dist-0 class the `d - 1` wrap exists for fires 382 times on text and zero on textreal and json, so that check stays.

**Per collected bit the loop is 25 instructions and five are the packing's.** From `start_matching_row::<4,false,false>` (`loop-base.txt` beside the binaries in `zstdx-targets/r146-n/`): `tzcnt`, mask clear (`dec`, `and`), slot resolve (`lea`, `and`), entry load, sentinel `test`/`je`, distance `sub`/`and`, reach `lea`/`cmp`/`jae`, candidate `mov`/`sub`, window base reload, `prefetcht0`, buffer store, `inc`, and the loop guards (`test`, `je`, `dec`, `jne`). The packing's own are the sentinel pair, the distance `and`, the reach `lea` and the candidate `sub`; the reference's one-compare prefilter replaces the last three plus the sentinel pair with a load and a compare against a hoisted limit.

**The form the reopen names, built and priced.** A tag-carrying biased position, `pos32_t = (pos32 & POS24_MASK) | (hash & 0xFF00_0000)`, cancels the tag in the subtraction's high byte, so `pos32_t - entry` is the distance for every tag-matched entry with no `and`. It is exact: with `p24 ≥ e24` the difference is the masked distance, with `p24 < e24` it is `2^32 - x` and the same unsigned compare rejects it, and the zero code keeps its own test. The loop drops to 24 instructions per collected bit (`loop-f1.txt`) and the search setup gains four (`add`, `and`, `mov`, `and`, `or` against the base's one `lea`). Against the census that is 4.90 and 6.09 consumed bits per prose search, so -0.9 and -2.1 instructions per search there, and json's 2.00 turns the same form into +2.0: a cell regression for under one percent of two others, refused before the byte gate. The patch is `r146-row-taggedp.patch` beside its binary `zstdx-bench-f1` in `zstdx-targets/r146-n/`; it was built and its loop read, and it was not dump-gated or wall-timed because the instruction arithmetic already refuses it as a per-ladder form. **Correction (R152 lane 10):** the exactness claim is false at the 16 MiB wrap. The masked distance admits a stored entry that sits ahead of the search position modulo 2^24 as its in-period phantom candidate `idx - 1 - t`, while the tag-cancelling subtraction leaves that case as a borrow above `reach` and rejects it; the rebuilt form on the R151 T admission base changes 16 of the 112 rows-5-8 bulk frames (`textreal.l6` 11,001,818 to 11,016,566 B, first difference at compressed byte 5,545,845, `jsonreal.l6` +31,765 B), so the f1 family fails the byte gate and not only json's instruction arithmetic ([R152 lane 10](#r152-lane-10-the-row-bands-per-probe-forms-refused)).

**The sentinel test is irreducible inside the single word, and it is where the gap lives.** One unsigned compare accepts one code band, and a fixed zero code resolves to `p24` under any bias, so a sentinel-free one-compare form accepts never-written slots and the sacrificed insert for the `reach`-wide band of searches that follow each 16 MiB boundary. The sacrificed insert is byte-load-bearing from both sides: it is a real insert that today is invisible to every search, and near a wrap it sits within reach of searches whose 5-byte prefix matches it. The fold the R131 record refused for the same wrap reason is the same object. Removing the test requires the zero state outside the position word, which is libzstd's split row (a position row plus a tag stripe, two lines per search) and the arms R131 measured at +2.66 percent on jsonreal.l9 and +3.94 on l5 json.

**Verdict: refused, no code lands.** The 20-instruction phase 1 is the 4-byte packing's own price: the distance costs `sub` and `and` because the tag shares the word, the reach costs `lea` and `cmp` because 24 bits wrap and dist 0 exists, the candidate costs a `sub` because the entry holds an absolute bias, and the sentinel costs a compare because 2^24 positions plus a zero state do not fit 24 bits. Every one of those is required to keep the candidate set, and with it the bytes. **Reopen condition:** a byte-identical row capacity change (8 slots per line) authorized as a ratio trade, or a search that reads a second line more cheaply than the mask arithmetic it deletes, which no R131 or R132 form measured.

### The level-9 prose row's insertion skip (R146)

The [per-search measurement](../perf/matchers.md#the-level-9-prose-rows-per-search-arithmetic-r146-l9ladder) reads the level-9 prose cell's deficit as per-search arithmetic at a search volume the reference matches (2,824,001 against 2,860,541 searches on an 8 MiB `textreal` prefix, +15.2 percent whole-program Ir per search) rather than as anything the parse harvests. That leaves the tier's own selection as the one byte-moving lever the counts name: at a dense prose parse most searches emit nothing, so a position whose search failed still occupies a row slot and is later verified as a candidate that cannot extend past the incumbent. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**The form and its price.** The scan's insert is skipped when the position's incumbent best is below the tier's minimum match (`best_len < min_match`, the store gate's own first clause), behind the throwaway latch `ZSTDX_L9_SKIP_FAIL_INS` so one binary measures both arms (`zstdx-targets/r146-ll/l9-skipinsert-and-census.patch`). Bytes from `ratio --level balanced --no-ref`, wall from four alternating pairs of `matrix --full-ladder --level 9 --parallel 1 --budget-ms 200` per arm with fresh processes and position-alternating order:

<!-- prettier-ignore -->
| cell | shipped | skip | frame delta | wall |
|---|---:|---:|---:|---:|
| textreal.l9 bulk | x1.211 | x1.214 | +1.080% | flat |
| textreal.l9 stream | x1.056 | x1.050 | +1.080% | flat |
| text.l9 bulk | x0.866 | x0.864 | +2.583% | flat |
| text.l9 stream | x0.962 | x0.958 | +2.583% | flat |
| jsonreal.l9 bulk | x0.993 | x0.970 | +26.35% | -2.4% |
| dll100.l9 bulk | x0.956 | x0.907 | +3.20% | -5.1% |

The two prose cells are the ones the census ranks first and third, and the skip does nothing there: their stores are dominated by emissions that pass the gate, so the skipped inserts are the minority and the candidate set they remove was not on the wall's path. The wall it does buy lands on `dll100` and `jsonreal`, the two cells this tier already leads, and the single-digit wall costs 3.2 and 26.4 points of size. `json` is untouched because its head resolves `BalancedStore::Chain` and no row scan runs at all.

**Verdict: refused, no code lands.** A skip that moves bytes needs the operator's call, and this one moves them in the wrong place: it prices single-digit wall on the cells the tier wins for double-digit size and reads flat on the cells the lane was opened for. The measured patch and its binaries stay at `zstdx-targets/r146-ll/`. **Reopen condition:** the operator authorizes a ratio trade for a specific class, in which case `dll100`'s -5.1 percent for +3.2 points is the priced point; or a form that skips a *verify* rather than an insert, which the census bounds at 10.05 verifies per search of which 86.4 percent fail the beat check, priced byte-identically.

### The level-9 row's offset price is at its floor (R146 priceof)

The [level-9 per-search arithmetic](../perf/matchers.md#the-level-9-prose-rows-per-search-arithmetic-r146-l9ladder) names two terms with no counterpart on the reference side: `price_of` at 24.4 Ir per search and the offset-pays store gate at 5.5, 30 per search or 4.2 percent of the parse body. This lane asked what that price computes, whether its result is reused, what the hoists the record names are worth, and what the cheapest exact spelling costs. **The `x` on this page is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

Corpus, as this lane read it: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,545,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

**What it computes.** `price_of(idx, cand)` is `ilog2(idx - cand + 1)`, i.e. libzstd's `ZSTD_highbit32(offBase)` with `offBase = offset + 1`: the offset code's exponent in bits. The lazy walk subtracts it from `lit_value`, the displaced literals' estimated bits at the block encoder's fed-back code lengths clamped to 6 bits per byte, so a near-but-far-offset candidate loses to a slightly shorter near one. It is the walk's gain model and therefore byte-bearing, not bookkeeping.

**How often it runs.** A transient `scan_census` counter (patch `zstdx-targets/r146-pf/census-instrument.patch`, probe binary `bin-census`) over the same 8 MiB `textreal` prefix through `prof enc 9 1` reads 753,633 store-gate passes, 742,532 init-site prices (98.5 percent of them; the rest are rep incumbents, priced 0), 1,773,023 lazy attempts (2.35 per position), 1,643,695 attempt-site prices whose row search cleared `min_match` (2.18 per position) and 242,386 of those (14.7 percent) inside the price-free bar below. That is 3.17 prices per position, 2.39M in total and 0.85 per row search, and no (position, candidate) pair is priced twice: each attempt searches a new position and the incumbent's price is carried in `best_price` across attempts.

**None of the three hoists the record names is available.** Hoisting cannot help, because the price is a function of the search position and the candidate position and both move per attempt; the one reusable copy, the incumbent's, is already carried. Folding it into the compare cannot help, because that compare already is its only consumer (`6 * len - price > best_v - best_price + search_m`), and the row search's phase-1 distance *is* `idx - cand`, so a search that returned the distance would save the one subtract and not the log. Writing it into the row entry at insert time cannot help, because an entry holds its own position and the offset exists only once a search picks the position.

**The three exact spellings, measured.** Callgrind whole-program Ir over `prof enc 9 1` on the 8 MiB `textreal` prefix, release build, fresh process per arm (binaries `zstdx-targets/r146-pf/bin-{pf0,gate0,nz,lz,defer}`, built by `variant.sh` beside them):

<!-- prettier-ignore -->
| arm | whole-program Ir | delta |
|---|---:|---:|
| base `ee0da7bf` | 2,065,918,751 | — |
| `price_of` prices 0 (bytes change) | 2,048,061,306 | -17,857,445 (-0.864%) |
| offset-pays gate always accepts (bytes change) | 2,060,350,887 | -5,567,864 (-0.270%) |
| `price_of` via `NonZeroU32::ilog2`, exact | 2,073,229,756 | +7,311,005 (+0.354%) |
| `price_of` via `31 - leading_zeros`, exact | 2,094,632,720 | +28,713,969 (+1.390%) |
| `price_of` deferred behind a price-free bar, exact | 2,078,292,960 | +12,374,209 (+0.599%) |

The two ablations bound what any exact form can buy at 1.13 percent of the encode, and all three exact forms lose, because the row loop's placement owns more of the total than the log's two instructions do. The patches are `priceof-nonzero-ilog2.patch`, `priceof-leading-zeros.patch` and `priceof-defer-log.patch` in `zstdx-targets/r146-pf/`. The deferral's loss follows from its own census: the bar `6 * len > best_v - best_price + search_m` is necessary (the price is nonnegative) but rejects only 14.7 percent of the attempt prices, so it adds a compare to all 2.35 attempts per position to remove 0.32 logs per position.

**Where the record's 24.4 comes from.** A `--profile bench` build (debug info, `codegen-units = 1`, thin LTO) attributes 71.4M Ir, 3.44 percent of the same encode, to `price.rs`, which is 25.3 Ir per row search: the record's `price_of` row is that whole file share, not the offset log. Its per-line split:

<!-- prettier-ignore -->
| price.rs term | Ir/search | note |
|---|---:|---|
| the `ilog2` expression | 3.4 | caller-line `sub`/`inc`/`mov` sit outside it; the ablation prices the whole at 6.3 |
| the offset-pays gate body | 3.7 | its own removal prices 2.0, the ablation changing the selection |
| `lit_value` | 4.2 | ablation is unusable: pricing 0 flips every walk decision and reads +9.5 percent |
| inlined-block moves (`price.rs:0`) | 2.7 | prologue and register moves of the inlined sites |
| file total | 25.3 | = the record's `price_of` row |

So the group the record sizes at 30 Ir per search (4.2 percent of the parse body) is 6.3 plus 3.7, or 10.1 Ir per search, 1.4 percent of the encode, and its removal ceiling is 1.13 percent. The remaining 73 percent of the record's `price_of` row is the literal-value model and inlined-site moves, which the walk needs to make the same decisions.

**Second target, the tag mask, is the packing's own price and is already priced elsewhere.** Our mask runs `movdqu`, `psrld`, `pcmpeqd`, `movmskps` plus the accumulator `shl`/`or` per four entries and pays four chunks at `ROW_LOG` 4, where the reference's contiguous tag stripe pays one load, one `pcmpeq_epi8` and one `movemask_epi8` over 16 tag bytes. The 23.4 is the packed entry (the tag shares the position word, so one compare yields one bit per four bytes instead of one per byte) buying the single cache line per search and store; the byte-parallel stripe that recovers it is measured in the [level-6 row record](#the-level-6-row-bands-4-byte-entry-is-at-its-floor-r146) at +2.66 percent on `jsonreal.l9` and +3.94 on `l5` json. Spellings inside the packed layout do not pay: a byte-granular `pcmpeq_epi8` yields four useful bits per 16 lanes and needs a three-op gather on top, and `packs_epi32` plus `pcmpeq_epi16` halves the compare count per eight entries but adds the same gather for the pair bits, i.e. under 20 percent of a term the packing owns.

**Verdict: refused, no code lands.** The group is at its floor: its two named terms are 10.1 Ir per search rather than 30, every exact re-spelling measures inside the row loop's placement band (+0.35 to +1.39 percent), and the whole removable term is 1.13 percent of the encode. **Reopen condition:** a byte-identical form that removes one of the 3.17 prices per position rather than its zero branch, which needs a selection model that prices fewer candidates; or a row-loop placement that survives the 0.86 percent ceiling, which the lane's own arms show the loop does not offer.

### The level-9 row search resists three byte-identical restructures (R146 l9search)

The [candidate-volume census](../perf/matchers.md#the-level-9-row-searchs-delta-is-candidate-volume-and-its-per-candidate-price-is-flat-r146-l9search) prices the level-6-to-level-9 search step as the row's collected candidate count (4.78 to 9.52 per search) at a flat 18.1 against 17.5 Ir per candidate, which leaves the collection loop's own instructions as the only search-side term. Its guard is the largest phase-1 line (4.07 and 3.50 Ir per candidate for two exit conditions, four instructions), so two byte-identical re-spellings were built and priced on the 8 MiB `textreal` prefix.

**Budget out of the guard.** `CAND_CAP == 1 << ROW_LOG` holds the whole row, so collecting every in-window tag match and truncating `n` to `attempts` afterwards reproduces the budgeted candidate prefix exactly and deletes `remaining` from the loop. It reads 1,367,150,737 to 1,554,935,788 whole-program Ir at level 6 (+13.7 percent) and 2,065,762,625 to 2,162,488,822 at level 9 (+4.7 percent) on the same bytes (frame `xor` unchanged). With `n` no longer bounded by the loop, the compiler adds a `cmp $0x10` capacity check to the buffer store, spills the store out of the loop's tail, and phase 2 loses the `win + idx` register its beat check had (`mov 0x30(%rsp),%rcx` per candidate against the base `lea (%r10,%r8,1),%rcx`).

**One nested admission test.** Folding `if entry & POS24_MASK == 0 { continue }` and `if d.wrapping_sub(1) >= reach { continue }` into one nested `if` removes every branch back to the loop head, and with it the exit test the compiler emitted there for the `continue` arms. It reads 1,393,810,727 at level 6 (+1.95 percent) and 2,116,546,820 at level 9 (+2.4 percent).

**The two per-search bookkeeping terms, priced on both rungs.** The head-mask rotation ran as a shift-or-mask over the row width (three instructions, 8.0 Ir/search at level 9) where a `rotate_right` inside the field's own 16/32 bits is one; the window base pointer rematerializes as a stack reload per candidate inside the collection loop and was hoisted. Whole-program Ir on the 8 MiB `textreal` prefix: 1,367,150,737 to 1,359,731,677 at level 6, -0.54 percent, and 2,065,762,625 to 2,076,182,427 at level 9, **+0.50 percent**; the rotate alone reproduces both numbers within 5 k instructions, so the hoist is inert. Level 6 and level 9's row twin share `row_log` 4 but are different instantiations (`<4,false,false>` against the LDM-enabled `<4,false,true>`), and the same one-instruction permutation moves different registers in each loop.

**Verdict: refused, no code lands.** All three forms are byte-identical and all three lose on at least one named rung, which is the placement class: the loop body's instruction *shape* decides, and the base layout already pairs the exit test, the buffer store and the register set well. The rotate buys the control rung 0.54 percent and costs the target cell 0.50 percent, so it does not land. Patches `zstdx-targets/r146-l9/l9-refused-a-budget-tail.patch`, `l9-refused-b-nested-admission.patch` and `l9-row-bookkeeping.patch` beside the binaries that measured them (`zstdx-targets/r146-l9/{ir,build}/release/zstdx-bench`). **Reopen condition:** a byte-identical form that removes an instruction from the collection loop at the base's own loop layout, priced with `objdump` on all 27 instructions per collected candidate before a build, on both rungs.

### The literal staging's single-touch form (R147)

The R146 two-pass fusion left one named reopening: "a literal encoder that consumes window spans directly". This lane priced that shape as the level-1 literal section's structural single pass — each literal run written to its final position in the destination block as the sequence that owns it is decided — and refused it on a counter rather than on the shape argument. The measurement and the full argument are in [the literal section's pass count and byte traffic](../perf/matchers.md#the-literal-sections-pass-count-and-byte-traffic-r147-litpass); this entry records the refusal and the reopen condition.

**The counter.** `census lit:` (the `scan_census` feature) prints the staged, histogram-read and writer-read literal bytes per section, the section's wire bytes and its outcome class. On the four level-1 cells at 32 MiB the three byte counts are equal by construction, 40,093 staged and twice re-read per section on textreal, 18,002 on text, 19,456 on json and 10,488 on jsonreal, and 1,024 of the 1,025 sections are Huffman-coded: 0 raw on textreal, text and jsonreal, 1 on json. The levels 6 and 9 controls stage 9,011 and 7,800 bytes per section with 0 raw of 512.

**Why no single-touch form exists.** The destination bytes of a Huffman section are codes whose values are a function of the whole section's histogram, so no literal byte has a final position while its run is decided; a raw section's body offset depends on a header whose width is chosen from the total literal count, which only the block-closing tail knows; the type decision (raw, fresh table, treeless, RLE) reads the whole set; and the block splitter re-slices the staging buffer, so a window-resident form needs an `ll` prefix sum for its sub-block spans. The modal run is 4.22 bytes at level 1 on textreal, so a span-directed consumer also pays a bounds and length step per run in both of the passes the copy feeds.

**The floor.** The staging copy is 23.4M Ir on textreal, 1.45 percent of the cell, or 0.6 percent of wall at the recorded 0.4 exchange; the histogram and writer rereads it feeds are 109.3M, 6.8 percent, and are the entropy code itself. A form that fused the histogram into the staging copy would move 29.1M out of the post-pass into the spine at 4.22 increments per emitted sequence on a 50.4 Ir emit path, and that loop's allocation is the recorded saturated one, so it is refused without a build.

**Verdict: refused, no encoder code lands.** The activation is the census counter alone; the feature-off timing binary is frame-identical to the base commit on the 98-frame bulk ladder and the 392-frame stream grid. The named cells were read on the base binary in the same session (textreal.fastest x1.530, text.fastest x1.454, json.fastest x1.207, jsonreal.fastest x1.225, textreal.l6 x1.221, dll100.l6 x1.128, textreal.l9 x1.218), which is the record's band; the position-balanced A/B of the two timing arms did not complete against the machine lock's queue, so no wall delta is claimed. **Reopen condition:** a literal section whose body is verbatim on a literal-dominated cell (the counter reads 0 raw sections in every measured cell), or a block format whose literal type and table are decided before the parse, which is a frame-level decision the current ladder does not carry.

### The level-6 matcher-class substitution (R150)

The [R150 map](../research.md#r150-round-map-the-structural-inventory-and-its-priced-remainder)'s first candidate reads the level-6 band as a class mismatch: libzstd runs `ZSTD_lazy` there and this tree runs the tagged row, because the level table gives rows 5-12 one row geometry. This entry closes that axis. Every arm is dominated by the shipped ladder's ratio-speed chord on the four cells, so no encoder code lands.

**Method.** One release binary carries a throwaway latch that swaps the level-6 params inside `apply_level`, so the stock row and every arm are measured by the same binary in the same session: `matrix --mode enc-st --parallel 1 --budget-ms 400` over json, text, jsonreal and textreal, three position-balanced interleaved rounds an arm, medians. Every run also carries the shipped rungs at levels 3, 5, 6, 7 and 9, so an arm's point sits on the session's own ladder curve. The `x` column is `AbReport::print`'s duration ratio, ours over libzstd's, and the controls read as recorded: level 3 at x1.037 to 1.165, level 9 at x0.762 to 1.252. Cells are frame bytes at MiB/s of raw.

The ladder in this session:

<!-- prettier-ignore -->
| rung | json | text | jsonreal | textreal |
|---|---|---|---|---|
| 3 | 6336103 @ 439 | 8379687 @ 330 | 3684504 @ 737 | 11896929 @ 241 |
| 5 | 5694965 @ 245 | 7815260 @ 173 | 3483668 @ 356 | 11384879 @ 139 |
| 6 | 5033697 @ 175 | 7458974 @ 117 | 3348276 @ 274 | 11001814 @ 94 |
| 7 | 4973556 @ 149 | 7271452 @ 101 | 3300002 @ 242 | 10775331 @ 81 |
| 9 | 4661008 @ 154 | 642448 @ 860 | 2829985 @ 217 | 10388175 @ 60 |

The arms, all at level 6:

<!-- prettier-ignore -->
| arm | json | text | jsonreal | textreal |
|---|---|---|---|---|
| stock row `row(H19, r4, W21, 8, lazy 1)` | 5033697 @ 175 x1.058 | 7458974 @ 117 x1.201 | 3348276 @ 274 x1.079 | 11001814 @ 94 x1.215 |
| chain `chain(H19, C18, W21, 8, lazy 1)` | 4949962 @ 105 x1.766 | 7599438 @ 93 x1.521 | 3415665 @ 244 x1.213 | 11107488 @ 64 x1.781 |
| `chain(H19, C21, W21, 8, lazy 1)` | 4957110 @ 116 x1.593 | 7463152 @ 97 x1.427 | 3357218 @ 262 x1.129 | 10933481 @ 67 x1.690 |
| `chain(H19, C21, W21, 8, lazy 2)` | 4703388 @ 101 x1.824 | 7310616 @ 75 x1.877 | 3295288 @ 218 x1.341 | 10763365 @ 53 x2.154 |
| `row(H19, r4, W21, 4, lazy 1)` | 5013737 @ 145 x1.275 | 7661236 @ 128 x1.099 | 3423040 @ 292 x1.012 | 11161880 @ 102 x1.107 |
| `row(H20, r4, W21, 8, lazy 1)` | 4857447 @ 121 x1.535 | 7397411 @ 114 x1.225 | 3337772 @ 265 x1.115 | 10872144 @ 92 x1.233 |
| `row(H20, r4, W21, 4, lazy 1)` | 5013709 @ 139 x1.334 | 7611042 @ 126 x1.109 | 3414316 @ 284 x1.041 | 11051506 @ 102 x1.117 |
| `row(H19, r4, W21, 16, lazy 1)` | 4788096 @ 110 x1.672 | 7347229 @ 104 x1.347 | 3311789 @ 251 x1.176 | 10927267 @ 85 x1.345 |

The curve margin is the arm's wall against the shipped chord at the arm's own frame size, in percent. On text the level-9 rung is the recorded corpus artifact (frame 640,329 B), so its chords use rungs 3 to 7; the artifact rung dominates every arm in the strict rung reading, which says nothing about level 6.

<!-- prettier-ignore -->
| arm | json | text | jsonreal | textreal |
|---|---|---|---|---|
| chain C18 | -29.7% (l7-l9 149.4) | -33.1% (l5-l6 139.1) | -22.5% (l5-l6 314.8) | -39.9% (l5-l6 106.4) |
| chain C21 | -22.3% (l7-l9 149.3) | -17.6% (l5-l6 117.7) | -6.2% (l5-l6 279.4) | -25.6% (l6-l7 90.1) |
| chain C21 lazy2 | -34.1% (l7-l9 153.3) | -28.1% (l6-l7 104.3) | -9.8% (l7-l9 241.7) | -34.0% (l7-l9 80.4) |
| row 4 attempts | -12.8% (l6-l7 166.4) | -14.0% (l5-l6 148.8) | -8.5% (l5-l6 319.3) | -9.6% (l5-l6 112.8) |
| row H20 | -19.8% (l7-l9 150.9) | +2.0% (l6-l7 111.7) | -0.8% (l6-l7 267.0) | +6.3% (l6-l7 86.6) |
| row H20 4 attempts | -16.4% (l6-l7 166.4) | -10.6% (l5-l6 140.9) | -9.6% (l5-l6 314.0) | +2.2% (l5-l6 99.8) |
| row 16 attempts | -27.6% (l7-l9 152.0) | -3.2% (l6-l7 107.5) | +0.5% (l6-l7 249.8) | -5.3% (l6-l7 89.7) |

**Verdict: refused, no encoder code lands.** The priced candidate is the worst of the family. The R150 form at lazy 1 is iso-size on the prose cells, text +0.06 percent and textreal -0.62 percent, and pays 17.6 and 25.6 percent of the wall for it; lazy 2 buys 2.0 and 2.2 percent of prose bytes for 28.1 and 34.0 percent of the wall. Both kill conditions fail by a wide margin: textreal.l6 reads 53 to 67 MiB/s against the 92 bar and text.l6 75 to 97 against 116. The chain buys bytes on json only, 1.5 percent at C21 and 6.6 at C21 lazy 2, and the ladder sells those bytes cheaper: level 9 reads 4661008 B at 154 MiB/s against C21 lazy 2's 4703388 at 101. The libzstd-geometry chain, C18, is 22 to 40 percent under its chord on all four cells and sparser than the stock row on every prose cell, +1.9 and +1.0 percent.

The row knobs price the same exchange. Two arms clear their chord anywhere: H20 at +2.0 percent on text and +6.3 on textreal, and H20 with 4 attempts at +2.2 on textreal. Both sit 10 to 20 percent under on json, where level 9 alone reaches 4661008 B at 154 MiB/s against H20's 4857447 at 121, so neither is a ladder point. The four-attempts arms lose 8.5 to 14.0 percent on all four cells, which is the R137 attempts diet read again: halving the budget is not a free parameter on this row.

The mechanism is the chain walk. The level table's own comment prices the link chase at about 66 cycles per step over a 4-6 MiB two-table working set, and a W21 chain is a 1 to 8 MiB link table behind a 2 MiB head table, which is that set, where the row reads one cache line per row. The recorded level-9 chain point, textreal 45.55 against the row's 56.66 MiB/s, is a C20 table with that row's extras, so its distance to the row does not transfer to a bare chain at W21. The residue is the level-6 row body's instruction volume per probe, which the R146 attribution owns and which this refusal leaves as the item's only lever.

**Residue.** The eight-arm latch is the table above; it is a throwaway and stays unlanded. **Reopen condition:** a level-6 form that is byte-identical at the stock geometry, or a class substitution whose table keeps every step in L1; the W21 chain is refused on the curve, not on its own cell.

### The intra-frame interleaved block-stream split (R151)

An R151 structural candidate splits a frame's 128 KiB blocks into even and odd streams with independent matcher tables, parses both in lockstep in one thread, and emits the blocks back in frame order. Repcodes and entropy tables follow the previous block in output order, so each stream must be self-consistent: three literal offsets before a rep, and no reuse of its own previous Huffman or FSE tables. Three table-ownership layouts are legal. Each is priced by throwaway latches on one binary at level 13 over the four 32 MiB corpora, and every proxy frame decodes byte-identically with the `zstd` CLI.

**Layouts and size.** The full constraint is the rep gate plus forbidding entropy reuse. Layout A duplicates the table per stream; B shares one ring and duplicates the heads, with each lane taking one block parity; C clears the table each block and bounds the cross-stream density loss from above. Percent is frame bytes over base: textreal 10,066,586, jsonreal 2,876,056, json 4,635,395, text 620,701.

<!-- prettier-ignore -->
| build | textreal | jsonreal | json | text |
|---|---:|---:|---:|---:|
| self-consistent blocks (rep, no entropy reuse) | +0.017% | +0.129% | +0.216% | +0.649% |
| A, nb=16 | +1.180% | +0.525% | +0.220% | +1.643% |
| A, nb=32 | +0.226% | +0.147% | +0.209% | +0.442% |
| B, nb=16 | +5.137% | +13.958% | +1.105% | +402.8% |
| B, nb=32 | +4.799% | +13.803% | +1.105% | +396.7% |
| C, clear each block | +22.490% | +60.407% | +0.624% | +1267.8% |

The rep gate alone costs +13 B on textreal and +615 B on jsonreal; forbidding all entropy reuse costs +1,707 B and +3,113 B. Layout B's `text` column reflects the 4 KiB reach of that cell: a 128 KiB block clear or parity split leaves too little history for its matches.

**Work of layout A.** Each lane's table covers the full window, so every position is filled and sorted once per lane and the three index-maintenance buckets (fill 3.9%, unsorted chain walk 8.4%, batch sort 10.1% of samples) double, matching the measured +22.9% instructions at nb=16. The table footprint doubles from 48 to 96 MiB alongside the 32 MiB window. perf stat on `textreal.l13`:

<!-- prettier-ignore -->
| build | cycles | instructions | IPC | L1 dTLB miss | L1 demand fills |
|---|---:|---:|---:|---:|---:|
| base | 14.177G | 14.545G | 1.026 | 57.3M | 173.1M |
| A, nb=16 | 23.041G | 17.871G | 0.776 | 124.6M | 206.1M |
| A, nb=32 | 30.792G | 21.948G | 0.713 | 180.1M | 268.6M |

The alternating-block emulation runs one pass per lane, and an interleave cannot beat its slower lane, so the per-lane floor is half the emulated cycles: 0.813x base at nb=16 and 1.086x at nb=32.

**Verdict: refused, no encoder code lands.** On the serial session ladder, `textreal.l13` is 10,066,586 B at 13 MiB/s against l12's 10,265,054 B at 34 MiB/s, a chord slope of 49.2 ln-speed per ln-bytes, so +1.180% bytes needs 1.782x and +0.226% needs 1.117x. Both walls (0.561x and 0.895x) sit below the per-lane floors (0.813x and 1.086x). `jsonreal.l13` needs 1.023x at +0.147%, and layout B exceeds l12's bytes at +13.8%. Layout C reads 12,330,595 B at 0.917 s against the base 10,066,586 B at 2.66 s. **Reopen condition:** a per-stream ownership layout that keeps 1x candidate density and holds one lane's own pass below 0.56x of a baseline `textreal.l13` frame with at most about 0.2% extra bytes.


### The DUBT fill head prefetch and ring narrowing (R151 lane A)

R151 lane A targeted the two Best-tier cells the R146 census left with the largest btlazy gap: `textreal.l13` bulk-ST at x1.285 with 0.760 s of the 32 MiB frame's deficit, and `dll100.best` bulk-ST at x1.079. Every number below is wall on `prof enc 13 1` from the lane's release bench. The clean baseline reads textreal 2.343 s and dll100 2.637 s; position-balanced interleaved rounds alternate the two binaries per round.

**The measured structure.** The `scan_census` probe on textreal reads 10,217,089 searches, 1.640 sorts per search, 5.174 descent steps per search and 0.015 rep candidates per search; dll100 reads 17,615,317 searches, 1.022 sorts and 3.000 descent steps. On textreal the descent histogram over the eight ring-depth bins is 9.13, 8.23, 7.34, 6.41, 5.43, 4.43, 3.49 and 8.40 million steps, and the sort histogram is 16.30, 15.00, 13.13, 10.94, 8.69, 6.59, 4.79 and 8.90 million. The descent age histogram over the probe's eight buckets reads 0.68, 3.39, 3.11, 4.53, 6.55, 10.10, 13.21 and 11.29 million steps, and the sort age histogram reads 1.38, 7.30, 6.52, 9.42, 12.97, 17.77, 20.03 and 8.95 million; most steps sit in the older buckets, so the misses sit in the wide ring's random head-table fall-through and in the tree descent, not in the near ring's hot lines. `perf record` IBS and op sampling could not attribute user-space addresses under `perf_event_paranoid=2`, so the candidates below use wall and the census counters only.

**Ring narrowing: 6 B per position.** A two-slot u32 ring costs 8 B per position and 32 MiB at the dense `bt_log=22` row, 64 MiB at the far `bt_log=23` row. Storing two 24-bit relative child links cuts that to 6 B per position, 24 MiB and 48 MiB, and keeps 24 bits per link because the largest reach is 8 MiB positions. The rewrite is byte-identical at textreal l13: the paranoid emitframe output compares equal to the baseline frame byte for byte. It loses on the load chain. An eight-round position-balanced A/B reads textreal +0.24 percent mean, +1.19 percent median, and dll100 +3.85 percent mean, +4.43 percent median. The extra subtract and multiply by six on every dependent child decode outweigh the smaller footprint, so the form is refused before a ladder dump.

The same geometry sweep refused the adjacent forms without landing code. Widening the ring stride from two u32 slots to three, four or six slots reads slower on both cells, and the ring-reach cap on the descent span and admission window passes the level-9 bulk dump byte-identically but shows no isolated 2 percent gain on the two target cells. Both stay unlanded and the ring remains the stock u32 layout.

**Head-table prefetch in the fill.** Each fill writes three stores per position: the ring pair and the random head-table update. Prefetching the head-table entry `FILL_PREFETCH_DISTANCE` positions ahead hides that load's latency with no output change, because the prefetch is a cache hint. The distance sweep on the two target cells reads:

<!-- prettier-ignore -->
| distance | textreal | dll100 |
|---|---|---|
| 8 | -0.32% | -0.72% |
| 32 | -1.09% | -1.59% |
| 64 | -2.05% | -0.74% |
| 128 | -2.81% mean / -2.75% median | -1.48% mean / -1.56% median |
| 256 | -1.61% | -1.14% |
| 512 | -1.21% | +1.36% |

The 128 row is an eight-round position-balanced A/B; 256 and 512 are four-round sessions on the same alternation. Distance 128 is the peak and clears the 2 percent textreal bar. It also fails the no-regression gate on the other Best cells. At level 13, four-round A/B reads json -0.58 percent, jsonreal +1.16 percent, text -4.30 percent and skewed +15.49 percent; an eight-round recheck reads jsonreal -1.48 percent and skewed +18.42 percent, 0.057 s to 0.0675 s. The skewed loss is repeatable and much larger than the textreal gain.

The skewed head has 16 distinct bytes in its 8 KiB sample, so its btlazy row resolves to the near domain (`bt_log=12`, 4096 ring positions, 32 KiB). Its head-table entries stay hot, and the fill is the whole hot loop at about 4.8 cycles per position; the prefetch work and the split-loop codegen add roughly 0.4 cycles per position. Gating the prefetch to `bt_len >= 2<<20` (dense and far rings only) removes the prefetch from skewed's execution but the branch and second fill loop still read skewed +12.28 percent on a four-round A/B, while dll100 reads -2.05 percent and text -6.11 percent. A split `fill_range_pf` helper, keeping the stock narrow fill loop untouched, reads skewed 0.062 to 0.063 s against 0.055 to 0.056 s and textreal 2.408 s against 2.335 s. The fill loop is codegen-layout sensitive, and neither spelling preserves the skewed cell.

**Verdict: refused, no encoder code lands.** The worktree returns to `c3f77ed6`, and no dump or frame regression exists because the only touched code was reverted. **Reopen condition:** a ring or tree layout that removes a dependent load while keeping the narrow fill loop instruction-identical, or a wide-ring miss fix that clears 2 percent on textreal in the same position-balanced A/B where json, jsonreal, text, dll100 and skewed all stay within 1 percent. The 128-distance prefetch is the measured near miss and needs a codegen-stable way to exclude the near domain before it can be re-priced.

## Level-6 row search and insert forms (R151 F)

The R146 residual named the level-6 row body's instruction volume per probe as the band's lever, and a callgrind breakdown against libzstd puts that volume in the priced scan rather than the row search (see the R151 F record in `perf/matchers.md`). Byte-identical row-search and row-insert forms do not convert even on instructions. The punctured-mask forms (`t = (pos-1-entry) & MASK`, `rel = ~t`, probe pointer `q = idx + ml - 3`, and the fused one-deep pipeline) cut 2.1 to 2.8 percent instructions on `textreal.l6` but cycles stay flat or rise 0.3 to 1.3 percent, and a six-round interleaved A/B reads 1.5 percent slower on the deepest form. Removing the candidate prefetch raises cycles 4.35 percent while cutting 1.8 percent instructions. Batching the covered fill's row prefetch in 16-position blocks adds 6 percent instructions and 2.6 percent cycles; removing the covered fill entirely cuts 18.6 percent instructions but only 2.9 percent cycles. **Reopen condition:** a row search form that also lowers cycles, or a candidate-collection layout whose additional instructions retire under the existing prefetch stalls.

## R151 lane Q: DUBT rep probes and branchless descent

The post-J2 callgrind pass on `prof enc 13 1 bench/corpus/textreal.raw` totals 11.734G Ir. `DubtFinder<5,true>::find_best_inner` carries 58.7 percent and `DubtFinder<5,true,false>` 22.3 percent. Selected regions inside the armed instantiation read 654.6M in the rep block and prologue, 1,228.5M in the descent body, 1,246.3M in the batch sort, 275.6M in the descent setup and 216.8M in the unsorted chain.

The rep-probe split moves bounds into the offset domain (`off.wrapping_sub(1) < idx.min(max_window)`), hoists the searched word and the hash head above the probes, expands the `ll0` triples as three rotated macro probes, and moves the cold count, census, best update and table insertion into an out-of-line `accept_rep`. The match end stays in the window-index domain and converts to `next_update` once. The seven level-13 quick dumps stay byte-identical for all three forms. Two interleaved `perf stat` pairs read:

<!-- prettier-ignore -->
| cell | base Ir | split Ir | delta | base branches | split branches | base / split branch misses |
|---|---:|---:|---:|---:|---:|---:|
| `textreal.l13` | 11,840M | 11,414M | -3.59% | 1,825.4M | 1,663.9M | 149.0M / 148.7M |
| `dll100.l13` | 17,478M | 16,449M | -5.89% | 2,755.5M | 2,403.7M | 151.9M / 152.1M |
| `jsonreal.l13` | 4,740M | 4,558M | -3.83% | - | - | - |
| `text.l13` | 1,309M | 1,262M | -3.62% | - | - | - |

The wall A/B is position-balanced on one pinned core under the machine lock. Values are medians of the candidate-over-base time ratios: six pairs on `dll100.l13` for every form and on `textreal.l13` for the split and both-walks forms, four pairs on `textreal.l13` for the descent select and on every control. A second candidate replaces the descent's two-arm child selection with cmov selects for the child pointer and both tail pointers, leaving the batch sort branch untouched; the child pair already sits in a register for the prefetch, so this form does not place a child load behind the ordering compare. A third candidate applies the same selects to both walks.

<!-- prettier-ignore -->
| cell | rep split | descent select | both walks select |
|---|---:|---:|---:|
| `textreal.l13` | 0.992 | 1.009 | 0.991 |
| `dll100.l13` | 0.985 | 0.989 | 0.989 |
| `jsonreal.l13` (control) | 0.975 | 0.954 | 0.992 |
| `text.l13` (control) | 0.993 | 0.993 | 1.016 |
| `skewed.l13` (control) | 0.983 | 1.001 | 0.997 |
| `json.l13` (control) | 0.991 | 0.993 | 0.978 |
| `random.l13` (control) | 0.999 | 0.985 | 0.999 |

The rep split cuts instructions and branches without moving branch misses, and its best target is `dll100.l13` at -1.49 percent wall, below the 2 percent bar. The descent select gives back 0.40 points on `dll100.l13` and 1.75 points on `textreal.l13` against the rep split, and the both-walks form also regresses `text.l13` by 1.64 percent. The select direction agrees with the R86 record. **Verdict: no encoder code lands; the worktree returns to `e70200f8`.** **Reopen condition:** a rep-path form that lowers cycles along with instructions, or a descent or batch-sort structure whose position-balanced wall clears 2 percent on `textreal.l13` or `dll100.l13` while all five controls stay within 1 percent.


### The DUBT candidate compare order on the row search (R151 lane P)

J2 (`perf(dubt): compare candidates from the first word`, `b653ca12`) cut DubtFinder Ir 21.5 percent and wall 4.6 percent on `textreal.l13` by resolving each candidate from its own first 16 bytes with `first_diff_byte`, falling back to `count_from` only when all 16 bytes match. This lane applied the same order to the row search's candidate collection and verify on the 32 MiB bulk single-thread cells (`textreal.l5/l6/l9/l10`, `jsonreal.l9`, `text.l6/l9`). Two byte-identical forms were built and timed; both lose on wall, cycles, Ir and branch misses, and no encoder code lands.

**The stock row search spends its Ir in collection.** Callgrind with `--dump-instr=yes` on `textreal.l9` reads 8,009,376,213 program Ir, of which the collection loop is 2,535,518,739 (31.7 percent) across the two inlined `row_search_cap` copies (1,763,050,443 and 772,468,296). The two inlined copies run 7,078,342 and 3,930,753 searches with 76,914,231 and 33,723,653 collection iterations, 10.9 and 8.6 per search (10.05 overall): prose repeats put more than half of a row's 16 slots on the search's 8-bit tag, so the candidate cap seldom binds. Of the 110.6M iterations, 27,532 die on the zero sentinel and the reach test rejects none. Phase 2 verifies 110.6M candidates, and its 4-byte beat gate passes 45,112,121 (40.8 percent) into `extend_match`. The level-6 census and the R146 `l9search` record carry the same structure on an 8 MiB prefix.

**Form 1: pointer-buffered candidates.** The phase-1 buffer held `win + cand` pointers so phase 2 could address each candidate word directly, and phase 2 hoisted the search position's first two words `w0`/`w8`, kept a `chk` mask of the incumbent's first `min(best_len + 1, 8)` bytes, resolved each surviving candidate with `trailing_zeros >> 3`, and called `opt::count_from` only on a full-16 equal prefix. Frame xor is identical to the base build on every probed cell (`textreal` l5 11,384,879, l6 11,001,814, l9 10,388,175, l13 10,066,586). Eight position-balanced interleaved pairs on the single cells read `textreal.l9` 0.542 to 0.624 s (+15.0 percent), `textreal.l6` 0.356 to 0.387 (+8.6), `jsonreal.l9` 0.163 to 0.205 (+25.8), `text.l6` 0.288 to 0.323 (+12.2) and `text.l9` 0.057 to 0.065 (+14.0). `perf stat` on `textreal.l9` reads 8,148,544,048 to 8,348,097,673 Ir (+2.4 percent), 2,863,902,306 to 3,291,077,328 cycles (+14.9) and 36,368,012 to 50,651,613 branch misses (+39).

**Form 2: stock collection, rewritten verify.** Phase 1 returned to the stock `u32` candidate buffer and the 24-bit wrap admission, with the compare rewritten in the J2 order: hoisted `w0`/`w8`, `diff & chk` skip, length from `trailing_zeros >> 3`, `count_from` fallback. Frame xor stays identical on the same cells. `perf stat` reads:

<!-- prettier-ignore -->
| cell (32 MiB bulk ST) | build | wall | instructions | cycles | branch misses |
|---|---|---:|---:|---:|---:|
| textreal.l9 | base | 0.539 s | 8,149,153,084 | 2,859,282,491 | 36,339,680 |
| textreal.l9 | form 2 | 0.611 s | 8,309,213,410 | 3,241,608,603 | 50,335,522 |
| textreal.l6 | base | 0.363 s | 5,386,446,704 | 1,897,187,591 | 21,249,313 |
| textreal.l6 | form 2 | 0.388 s | 5,463,609,276 | 2,049,041,356 | 26,001,996 |

A single pair on `textreal.l5` reads 0.233 to 0.276 s (+18.0 percent). The Ir delta is +160M on l9 and +77M on l6; the branch-miss delta is +14.0M and +4.8M.

**Why the DUBT win does not transfer.** DUBT's `find_best` compare is an equal-word length loop with variable trip count: each candidate walks a dependent load chain, so reading its own first word removes most of the candidate's work. The row probe is constant-time: every candidate costs one 4-byte beat load pair and a compare, and the 40.8 percent that pass enter `extend_match`, whose short-match path is a straight word compare. The `chk` gate instead tests strict improvement over a threshold that moves with `best_len`, adding a second data-dependent branch inside the verify loop. That branch accounts for the branch-miss rise (+14.0M is about +210M cycles at 15 cycles per miss) and the `chk` arithmetic accounts for the Ir rise. Form 1 adds a second term: holding `win + cand` pointers forces the sign-extended rebuild `not`/`movslq`/`lea` on every collected candidate, two more instructions across 110.6M iterations, and its measured instruction delta is +199.6M after the verify side's small saving. Neither form touches the 10.9 collected candidates per search that put 31.7 percent of the frame in the collection loop.

**Verdict: refused, no encoder code lands.** The source tree returns to `e70200f8`. **Reopen condition:** a compare-side form that lowers branch misses below the stock 4-byte probe, meaning no second data-dependent branch in the candidate loop, or a collection-side form that lowers the 110.6M collection iterations while keeping the 4-byte entry, the age order and the byte-identical candidate set. The J2 transfer applies where the verify is a variable-length dependent compare; the row and chain probes are constant-time beat checks.
## Level-1 Fastest branch-miss pricing (R151 lane R)

Lane M's pair-constant split left the Fastest steady loop latency and mispredict bound: the cut converted about 0.45 percent of wall per percent of instructions and `textreal.l1` branch misses stayed flat. This pass priced the steady loop's branch misses and dependency chain, then refused both byte-identical restructurings of the admit sandwich. No encoder code lands, and the tree keeps lane M's loop.

**Counters.** `perf stat -x, -e cycles,instructions,branch-misses,branches,L1-dcache-load-misses` on `prof enc 1 16 bench/corpus/textreal.raw`, with per-encode values and the 4-iteration reading for the two shorter cells:

<!-- prettier-ignore -->
| cell | cycles | instructions | IPC | branches | branch misses | L1d load misses |
|---|---:|---:|---:|---:|---:|---:|
| textreal.l1 | 574.2M | 1,510.4M | 2.63 | 154.0M | 6.86M | 29.8M |
| text.l1 | 512.8M | 1,272.6M | 2.48 | 131.2M | 7.24M | 23.7M |
| jsonreal.l1 | 208.5M | 522.7M | 2.51 | 59.4M | 2.48M | 9.5M |

Every `textreal.l1` encode executes 5,187,072 pair iterations (6.47 input bytes per pair) at 111 cycles and 291 instructions per pair. Branch misses alone price at 0.205 per byte, 1.32 per pair, and about 110M cycles, which is 19 percent of the encode when a miss costs 16 cycles.

**Admit entropy.** The `scan_census` build on the same three payloads reads the steady loop's per-pair probabilities:

<!-- prettier-ignore -->
| cell | pairs | rep fold | rep hit 0 | hash probe 0 | hash probe 1 | sequences | covered inserts/sequence |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal.l1 | 5,187,072 | 0.012 | 0.010 | 0.310 | 0.146 | 2,434,333 | 5.22 |
| text.l1 | 3,818,792 | 0.014 | 0.013 | 0.453 | 0.154 | 2,417,961 | 7.75 |
| jsonreal.l1 | 1,453,764 | 0.046 | 0.037 | 0.441 | 0.094 | 901,183 | 5.87 |

The two hash admissions are the only unpredictable branches executed on every pair. With `m0` taken at 0.310 of pairs and `m1` at 0.212 of the surviving 0.690, the static-bias floor is 0.456 misses per pair, or 2.37M of the 6.86M `textreal.l1` branch misses (34 percent). The rep prefilter folds into one calibrated pair of compares (0.012 and 0.002 taken) and contributes no measurable share. The other 66 percent follows the per-emit match-length ladder in the inlined `extend_match` loop and the covered fill, which `insert_covered_fast` owns on its own (21.4 percent of `branch-misses:u` samples against `start_matching_fast`'s 75.2 percent).

**Cycle attribution.** `perf record -e cycles:u -F 8000` on 8 `textreal.l1` encodes puts 62.4 percent of samples in `start_matching_fast<false,false,0,false,false>`, 17.0 percent in `insert_covered_fast`, 7.9 percent in `encode_sequences`, 3.2 percent in `write_packed_codes_dual_bmi2`, 2.5 percent in `twin_chunk` and 2.0 percent in `histogram_literals`. Inside the scan body the two `shl $0x10` fold instructions hold 22.3 percent of the function's cycles between them (15.2 and 7.1), because each consumes the random candidate word load `read8(win, cand)` that follows the random table entry load. The loop head's two hash and table-entry loads hold a further 17 percent, and the inlined extend asm 16 percent. So the critical chain per pair is window word load, hash multiply and shift, table load, range select, candidate load, fold, branch: about 42 cycles, which matches the measured loop-head-plus-fold share, and the two positions overlap only their head end.

**Refusal 1: fold-seeded extend.** The fold already holds `d = read8(win, cand) ^ read8(win, pos)`, so the admitted extend can start from `dtz >> 3` (the exact length when the run ends inside the first word), resuming one word in when `d == 0`, and drop the loop's first compare and two loads. The candidate is byte-identical (98-frame `--all-levels` bulk and 392-frame `--stream --workers 4` dumps diff empty against the baseline) and moved `perf stat` on 16 encodes to 24.778G instructions against 24.166G (+2.5 percent) and 110.66M branch misses against 109.76M (+0.8 percent). The extra live value across the admit split re-rolls the register allocation of an already spill-bound loop. Eight position-balanced interleaved rounds:

<!-- prettier-ignore -->
| cell | base MiB/s | candidate MiB/s | delta mean | delta median |
|---|---:|---:|---:|---:|
| textreal.l1 | 299.2 | 299.9 | +0.21% | +0.17% |
| text.l1 | 345.6 | 345.1 | -0.14% | +0.15% |
| jsonreal.l1 | 928.8 | 916.1 | -1.35% | -0.97% |
| json.l1 | 691.6 | 688.0 | -0.54% | +0.43% |
| skewed.l1 | 2809.0 | 2772.1 | -1.31% | -0.76% |
| dll100.l1 (4 pairs) | 583.8 | 590.2 | +1.12% | +0.94% |
| json.l3 / l6 / l9 / l13 | 452.0 / 179.6 / 157.5 / 84.1 | 450.1 / 180.4 / 156.1 / 84.5 | -0.41 / +0.42 / -0.87 / +0.45% | -0.55 / +0.28 / -0.64 / 0.00% |
| text.l6 (4 pairs) | 118.8 | 118.0 | -0.63% | -0.84% |

**Refusal 2: single-compare candidate select.** Folding the reach check `entry + max_window > pos` into the admission mask leaves the candidate load's address depending on one compare and one cmov instead of two chained cmovs. No dump gate was spent: the same eight-round A/B refused it outright, `textreal.l1` -1.99 percent (median -2.16), `text.l1` -1.69, `jsonreal.l1` -0.91, `json.l1` +0.10, `skewed.l1` -0.02, `dll100.l1` +2.95, and the level 3/6/9/13 controls -0.41 to +1.49 percent. The reach compare and its mask add an instruction to the loop head, and this loop trades one instruction there for one cycle.

**Pricing and reopen condition.** A 3 percent wall target on `textreal.l1` is 3.3 cycles per pair, which at 16 cycles per miss is 0.2 branch misses per pair: 44 percent of the 0.456 admit floor, with nothing left to remove from the two decisions themselves because the emitted sequence order fixes them. Both refused restructurings changed the same decisions' codegen and lost through the loop's spill budget, so the admit sandwich is closed to byte-identical rewrites. Reopen on one of: a change that alters which probes share a branch, so the admission entropy drops rather than its cost; a covered-fill form whose per-emit parity branch (21.4 percent of branch misses, `insert_covered_fast`) drops without touching the pair loop's register allocation; or a table geometry whose slot load is L1-resident at equal frame bytes. Lane W met the covered-fill condition: the pair-unrolled fill with one unconditional tail write removes the per-emit parity branch and leaves the pair loop untouched (`perf/matchers.md`, Level-1 Fastest covered fill unroll). Reproduce with `CARGO_TARGET_DIR=... cargo build --release -p zstdx-bench`, `perf stat -x, -e cycles,instructions,branch-misses,branches,L1-dcache-load-misses` on `prof enc 1 4` and `1 16 bench/corpus/textreal.raw`, `--features scan_census` for the census lines, and the position-balanced A/B alternation of two binaries on `prof enc 1 4` over the three target payloads and `1 8` over the controls.
## R151 lane V: DUBT branch misses after the first-word compare

The base tree (`b4fd7025`) was re-attributed on `prof enc 13 1 bench/corpus/textreal.raw`. `perf stat -x, -e instructions,branches,branch-misses` reads 11.83G instructions, 1.829G branches and 149.2M branch misses. Sampled through `perf record -q -F 15000 -e branch-misses:u`, the misses land 63.4 percent in `DubtFinder<5,true>::find_best_inner`, 27.0 percent in `DubtFinder<5,true,false>::find_best_inner` and 9.1 percent in `run_block_lazy`. Whole-program callgrind with `--branch-sim=yes` reads 11.715G instructions, 1.572G branches and 179.11M mispredicts. The two `find_best_inner` specializations (`<5,true>` and `<5,true,false>`, plus the small `<5>` call) carry 8.30G instructions (70.9 percent) and 166.11M mispredicts (92.7 percent). The batch sort owns 36.10M mispredicts on its child-select branch (44.6 percent of 80.9M executions), the descent owns 20.27M on the matching line, and the two `diff != 0` first-word branches own 34.63M together.

<!-- prettier-ignore -->
| site, `dubt.rs` line | branches | mispredicts | share | rate |
|---|---:|---:|---:|---:|
| child select: sort `if cand_below` L505, descent `below` L884 | 160.9M | 56.37M | 31.5% | 35.0% |
| `if diff != 0`, first window word: L461, L807 | 137.2M | 34.63M | 19.3% | 25.2% |
| `while nb > 0` entry: L447, L793 | 266.5M | 29.04M | 16.2% | 10.9% |
| unsorted-chain break: L714 | 42.3M | 9.35M | 5.2% | 22.1% |
| `if ml > best_len`: L841 | 52.9M | 9.25M | 5.2% | 17.5% |
| unsorted-chain walk `while m != NULL`: L740 | 25.9M | 5.74M | 3.2% | 22.2% |
| `if diff8 != 0`, second window word: L470, L821 | 48.2M | 4.14M | 2.3% | 8.6% |
| `if score > cand.score`: L850 | 17.1M | 1.40M | 0.8% | 8.2% |
| fill loop `while idx < target_idx`: L961 | 13.2M | 1.60M | 0.9% | 12.1% |

**The batch sort's child select still loses.** A byte-identical form replaced the two-arm child pick of `insert_dubt1` with selects for the destination tail slot, both tail pointers and the next child, reading the child pair before the store. The descent was untouched. On `textreal.l13` the frame xor stays `10066586`. Four consecutive pairs, base first in each pair, read 2.568 s against 2.638 s medians (ratio 1.027), so the pair read and the selects cost more than the sort branch's 44.6 percent miss rate saves. This agrees with the R86 record and with lane Q's refusal of the descent select: a select puts the ordering result on the next ring load's address chain.

**The branchless two-word resolve still carries a tail hazard.** A form that loads both candidate words and selects `ml` and `below` from `d0 = w0 ^ cw` and `d1 = w8 ^ cw8` removes the first-word and second-word branches, 38.8M simulated mispredicts together. Its first spelling changed the `textreal.l13` xor to `10066666`. On the `room < 16` tail it fell through to `count_from(..., 8, ...)`, which assumes the first word matched. The tail has to keep the first-word branch. Machine lock contention from the other R151 lanes left no window to time the corrected form. **Verdict: no encoder code lands; the tree returns to `b4fd7025`.** **Reopen condition:** a descent or batch-sort form that lowers the hardware branch-miss count at the child-select or first-word sites without lengthening the next-child address chain, or a branchless two-word resolve that clears 2 percent wall on `textreal.l13` or `dll100.l13` in a position-balanced A/B with the l13 controls within 1 percent.

Reproduction. Base binaries `zstdx-targets/r151-v/base/release/zstdx-bench` for `perf stat` and `base-dbg/release/zstdx-bench` (`-C debuginfo=2 -C strip=none`) for `perf record` and callgrind. Callgrind output `zstdx-targets/r151-v/out/cg-base.out` (`valgrind --tool=callgrind --branch-sim=yes` on `prof enc 13 1 bench/corpus/textreal.raw`), line data `out/cg-base.ann`, branch samples `out/bm-tr.data`. Corpus fingerprint `textreal.raw` 33,554,432 B `7b761c83755b8efb`.
## R151 lane Y: the btlazy driver around the finder

The post-J2 base (`380baccd`) was attributed at level 13. Native `perf stat -x, -e cycles,instructions,branches,branch-misses` on `prof enc 13 1` reads 11,806.8M Ir, 1,824.2M branches and 148.95M branch misses on `textreal`, 17,429.0M Ir, 2,754.9M branches and 151.67M misses on `dll100`, and 4,692.7M Ir, 805.0M branches and 42.11M misses on `jsonreal`. A whole-program callgrind pass with `--branch-sim=yes` over an 8 MiB `textreal` slice totals 2,926.2M Ir, 392.1M branches and 43.86M mispredicts. The two finder instantiations carry 2.02G (`<5,true>`, 69.0 percent) and 0.27G (`<5,true,false>`, 9.2), and the `run_block_lazy` cluster 466M (15.9): 224.7M in `btlazy.rs` proper, 121.1M in inlined `fill_to`/`fill_range` from `dubt.rs`, 25.9M in the hash multiply, 16.8M in `pays_for_offset_lit`, 16.7M plus 5.6M of entry in `rep_probe::<true>`, 11.8M in `pack_seq` and 6.2M in `push_seq_packed`.

Inside the driver's own 224.7M, `lit_scale` is 46.4M over 2.64M calls (1.58 percent of the cell), with two branches per line for the four window bounds checks. The `ll0` flag costs 11.6M, the two lazy-walk steps 40M, the backward-extension byte loop 6.7M with 293k simulated mispredicts (24 percent of the driver's attributed mispredicts), and 72.3M sits on lines without debug attribution.

The hardware branch-miss samples sit elsewhere. `perf record -q -F 6000 -e branch-misses:u` on `textreal` puts 63.5 percent in `find_best_inner<5,true>`, 26.7 percent in `<5,true,false>` and 9.3 percent in `run_block_lazy`. Inside the driver the samples land on the inlined `fill_range` stores (`dubt.rs:972` ring slot and `dubt.rs:974` head slot, 23.4 percent of the driver's samples) and on the fill and scan trip-count exits. The fill's variable-length exit belongs to `dubt.rs`, outside the editable driver.

One byte-identical rewrite family was built and measured. Its shared core reads four window bytes through raw pointers into a `u8` clamp table, returns the scale in `0..=24`, prices matches with an unsigned shift, and resolves the backward extension's under-eight-byte part with one word pair and a byte tail. Bulk and stream dumps at levels 9 and 13 stay byte-identical (14 and 56 frames). With `rep_probe` also resolving its first eight bytes with one word pair before the count fallback and inlined at its 24 call sites, `run_block_lazy` grows from 124.7 KB to 137.9 KB and native `perf stat` reads 11,790.0M Ir on `textreal.l13` (-0.14 percent), 17,254.3M on `dll100.l13` (-1.00) and 4,896.6M on `jsonreal.l13` (+4.35), with 148.50M, 151.29M and 46.86M branch misses. Outlining `rep_probe` again returns the body to 124.2 KB and reads 11,913.6M (+0.90), 17,428.6M (-0.00) and 4,693.2M (+0.01), so the scale and extension savings alone do not cover their own register roll on `textreal`, and the fused short compare pays only inline, where the narrow-alphabet compare form pays 4.35 percent.

**Verdict: no encoder code lands; the tree returns to `380baccd`.** The reachable byte-identical surface in the driver is below one percent of `textreal.l13`'s instructions, and its branch misses sit in the inlined `fill_range` exit. **Reopen condition:** a driver form that removes the fill loop's variable-length exit branch, or a `btlazy` driver form whose position-balanced wall clears 2 percent on `textreal.l13` or `dll100.l13` with every l13 control within 1 percent.
## R151 lane AB: opt tree-descent state carry after lane X

Lane X left `textreal.l19` at about x1.035 against libzstd and listed three remaining directions: the rep and hash3 `count_from` sites, a three-word prime, and the DP transitions. Lane AB re-attributed the baseline `57633757` on a 1 MiB slice of `textreal.raw` (`head -c 1048576`, bulk `prof enc` with `-C debuginfo=2`) under callgrind and then spent the round on the tree descent.

**Baseline decomposition.** `textreal.l19` retires 1,594,934,163 instructions on the 1 MiB slice. `get_all_matches` owns 1,067M (66.9 percent, including its inlined compare code), `run_once` owns 222M (13.9 percent), `price_set_avx2` owns 213M (13.3 percent), and `update_tree` owns 46M (2.9 percent). `textreal.l17` retires 930,434,119: `get_all_matches` 400M (43.0 percent), `update_tree` 263M (28.3 percent), `run_once` 211M (22.7 percent). Inside `get_all_matches` on l19, the descent loop lines dominate: its `while let` head 44.87M, the tail test `idx + ml >= block_end_idx` 33.79M, the `Option` child-order match 32.01M, `if ml > best_len` 18.50M, `cidx` 18.35M, the link-store and resolve arms 36.7M, `compare_from`'s room test 27.60M and first-word paths 52.2M, and `ord_word` 44.65M. The no-improve descent step compiles to 63 instructions, of which 7 are register shuffles around `compare_from` and 8 are stack reloads of loop-invariant values. Lane X's 9.6 percent instruction cut bought 2.6 percent wall, so one instruction percent at this loop prices near 0.27 percent wall; the 1.5 percent wall target needs roughly 5 percent of whole-program instructions, or 9 instructions per descent step.

**Attempted rewrite.** Three byte-equivalent changes were combined: carry the resolved `PackedPos` through the walk (a stored entry is its candidate's packed form, so the parent-link store writes the loaded entry instead of rebuilding `pack(ca)`), resolve against the remaining window `span = pos - floor` with one `dist - 1 < span` compare instead of the two position bounds, and compare `ml >= room` instead of `idx + ml >= block_end_idx`. A fourth variant returned the child order as a plain `bool` and resolved the order on the fallback path, and a fifth spelled the two-word compare as big-endian `to_be` words with `leading_zeros`. Steady-state callgrind Ir:

<!-- prettier-ignore -->
| variant | textreal.l19 Ir | delta | textreal.l17 Ir | delta |
|---|---:|---:|---:|---:|
| baseline `57633757` | 1,594,934,163 | - | 930,434,119 | - |
| entry carry + span resolve + room compare | 1,583,405,214 | -0.72% | 906,337,893 | -2.59% |
| plus plain-`bool` order return | 1,581,775,328 | -0.82% | 903,808,085 | -2.86% |
| big-endian word pair (`leading_zeros`) | 1,603,818,437 | -1.9% (perf) | 946,085,695 | -0.25% (perf) |

The big-endian form lowers `leading_zeros` to `mov $0x7f; bsr; xor $0x38`, two instructions more than the native `tzcnt` that `first_diff_byte` uses, and the shifted register allocation adds spills; the per-run perf Ir baselines differ about 2 percent from callgrind, which is why only that row is quoted from `perf stat`. The plain-`bool` variant traded the savings against new inlined `const_ptr` and `bool` code, so l19 stays below one instruction percent.

**Wall A/B.** Position-balanced interleaved samples on one pinned core, one full-frame `prof enc` iteration per sample, base binary against the entry-carry + span + room build:

<!-- prettier-ignore -->
| cell | pairs | base (s) | candidate (s) | ratio |
|---|---:|---:|---:|---:|
| textreal.l19 | 4 | [9.495, 8.929, 8.913, 8.928] | [8.878, 8.886, 8.895, 8.962] | median 0.996, pairs 0.935 / 0.995 / 0.998 / 1.004 |
| textreal.l17 | 4 | [5.020, 5.091, 5.072, 5.011] | [5.006, 4.878, 4.975, 4.921] | median 0.981 |
| dll100.l19 | 2 | [10.431, 10.408] | [10.541, 10.707] | 1.010 / 1.029 |

The l17 wall gain reaches 1.9 percent, but l19 is flat once the first warm pair is excluded and `dll100.l19` regresses 1 to 3 percent. The round is refused: no encoder code lands and the tree returns to `57633757`. Dumps were not gated on the candidate because the regression was already visible in the target cell.

**Reopen condition.** A descent rewrite that cuts at least 9 executed instructions per step by removing the spilled `pos`, `win_base` and `block_end_idx` state (for example a full index-domain walk with one remaining window bound), a DP-side cut on the ultra rows' `run_once` plus `price_set_avx2` pair (27 percent of l19 Ir), or a tree form that reaches the same candidate sequence in fewer steps. Any candidate must hold `textreal.l19`, `dll100.l19` and the l17/l13 control cells inside 1 percent in a position-balanced A/B. Reproduction: binaries in `zstdx-targets/r151-ab/{base,cand,base-dbg,cand-dbg}/release/zstdx-bench`, callgrind outputs and scripts in `zstdx-targets/r151-ab/out`, slice `out/textreal-1m.raw`, A/B script `out/ab.sh`.
## R151 lane AC: the DUBT fill loop's ring pair

Lane Y left the fill loop's variable-length exit as the `btlazy` driver's remaining branch-miss site. This pass re-attributed that loop at `eb33e64c` and priced two byte-identical fill rewrites on both Best cells.

**Attribution.** `perf stat -x, -e cycles,instructions,branches,branch-misses` on `prof enc 13 1` reads 11.808G instructions, 1.825G branches, 148.98M branch misses and 13.04G cycles on `bench/corpus/textreal.raw`, 17.383G instructions, 2.746G branches, 151.56M branch misses and 15.03G cycles on `bench/big/dll100.raw`, 4.692G instructions, 805.0M branches and 41.89M misses on `jsonreal.raw`, and 1.299G instructions and 11.89M misses on `text.raw`. `perf record -q -F 6000 -e branch-misses:u` puts 63.80 percent of the `textreal` samples in `DubtFinder<5,true>::find_best_inner`, 26.68 percent in `<5,true,false>`, 9.02 percent in `run_block_lazy` and 0.12 percent in `rep_probe::<true>`; on `dll100` the split is 85.20, 0.25, 12.27, 0.64 in `opt::count_from_avx512` and 0.75 in `ldm::gear_run`. Resolving the sample addresses against the binary places 735 of the 1,491 `run_block_lazy` samples on `textreal` and 878 of 1,970 on `dll100` in the two fill loops of the executed `<5,false,true>` instantiation, at `0x48bd15`-`0x48be1f` and `0x49fcec`-`0x49fde8`: 4.45 and 5.61 percent of each cell's branch misses and 49.3 and 44.6 percent of that symbol's. Lane Y's 2.1 percent read from the two store lines undercounts the loop by the parity peel and by the second call site. The samples land on the head-table store (`0x48bdd7`, 257 and 394 samples) and the ring stores (`0x48be0a`, `0x48bd39`), which are `dubt.rs:972`, `973` and `974`.

**The loop's instruction floor.** For `MLS=5` LLVM folds the hash multiplier into `889523592379 << 24` and emits a 2-wide unrolled body with a parity peel. One pair of positions costs 26 instructions: two window-word loads, two multiplies, two `mov ecx, table_log` shift counts, two shifts, the packed-position arithmetic, the head load and head store of each position and the two 4-byte ring stores of each position, plus one spill reload and one recomputed position value. Fill entry, the peel and the per-search setup add about 1.4 instructions per position, so the fill is 14.4 instructions per filled position: 4.1 percent of `textreal.l13`'s instructions, matching lane Y's 121.1M of 2,926.2M on an 8 MiB slice, and at most 8.3 percent of `dll100.l13`'s, where the 100 MiB frame fills one position per input byte, the skipped repetitive stretches lower that count, and the finder's per-search cost is lower. A byte-identical fill still needs the window load, multiply, shift count, shift, head load, head store, ring index mask, two ring stores and one position increment, which is ten instructions per position plus loop control. Fusing the two ring stores into one 8-byte store is the only instruction-neutral change; removing the shift count needs BMI2 `shrx`, and removing the mask trades it for a ring pointer increment.

**Two rewrites, both byte-identical.** The first fuses each position's two ring slots into one endian-aware 8-byte store, moves the head store in front of it, and runs four positions per trip with the odd tail on the stock step. LLVM re-rolls that loop to two-wide in the hot instantiation and materialises `1 << 32` with a `movabs` per iteration, so the fused store trades a 4-byte ring store for a `movabs` and an `or`. The second keeps the stock loop shape and fuses only the ring pair.

<!-- prettier-ignore -->
| cell | base Ir | 4-wide Ir | delta | base misses | 4-wide misses | delta |
|---|---:|---:|---:|---:|---:|---:|
| textreal.l13 | 11,814.0M | 11,912.6M | +0.83% | 149.02M | 149.31M | +0.19% |
| dll100.l13 | 17,420.3M | 17,530.0M | +0.63% | 152.33M | 151.46M | -0.57% |
| jsonreal.l13 | 4,705.9M | 4,667.8M | -0.81% | 42.35M | 42.01M | -0.79% |
| text.l13 | 1,299.6M | 1,243.5M | -4.31% | 11.91M | 11.95M | +0.33% |

The stock-shape form reads 11,816.6M instructions (+0.07 percent from its own 11,808.1M base) on `textreal.l13`, 17,375.8M (-0.04) on `dll100.l13`, 4,679.3M (-0.28) on `jsonreal.l13`, 5,922.3M (+0.31) on `json.l13` and 1,285.1M (-1.05) on `text.l13`, with branch misses within 0.5 percent on every cell. Frame xor matches the base build on all five cells, including `json.l13` at 4,635,395 and `text.l13` at 620,701. `dump --all-levels` over the 98-frame bulk ladder and a `--stream --workers 4` pass over the 28 Fastest stream frames diff empty against `zstdx-targets/r151-base`.

**Wall.** Position-balanced interleaved pairs, each reading `base / cand - 1` from the `prof enc` second field, so a positive value means the candidate is faster:

<!-- prettier-ignore -->
| form | cell | pairs | base s | candidate s | mean | median | min | max |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 4-wide | textreal.l13 | 8 | 2.4270 | 2.3965 | +1.28% | +1.69% | -1.93% | +2.49% |
| 4-wide | dll100.l13 | 6 | 5.3222 | 5.4002 | -1.43% | -1.37% | -4.62% | +0.85% |
| 4-wide | json.l13 | 4 | 0.7612 | 0.7740 | -1.65% | -1.56% | -2.19% | -1.28% |
| 4-wide | jsonreal.l13 | 4 | 1.3195 | 1.3030 | +1.34% | +2.38% | -4.54% | +5.13% |
| 4-wide | text.l13 | 4 | 0.3367 | 0.3331 | +1.09% | +0.93% | +0.31% | +2.19% |
| 4-wide | skewed.l13 | 4 | 0.0536 | 0.0522 | +2.63% | +2.44% | +0.47% | +5.15% |
| 4-wide | text.l6 | 4 | 0.5259 | 0.5291 | -0.61% | -0.66% | -1.22% | +0.10% |
| 4-wide | json.l9 | 4 | 0.8190 | 0.8180 | +0.12% | +0.12% | -0.73% | +0.98% |
| stock-shape | textreal.l13 | 6 | 2.3777 | 2.2873 | +3.96% | +3.74% | -2.81% | +9.01% |
| stock-shape | textreal.l13 | 10 | 2.4185 | 2.4174 | +0.10% | +0.23% | -6.52% | +5.01% |
| stock-shape | dll100.l13 | 4 | 2.6130 | 2.5978 | +0.59% | +1.10% | -1.42% | +1.58% |
| stock-shape | dll100.l13 | 5 | 2.6510 | 2.6814 | -1.11% | +0.04% | -3.63% | +0.23% |
| stock-shape | jsonreal.l13 | 4 | 1.3561 | 1.3207 | +2.63% | +2.39% | -1.97% | +7.69% |
| stock-shape | jsonreal.l13 | 3 | 1.3327 | 1.2953 | +2.90% | +2.62% | +0.85% | +5.24% |
| stock-shape | json.l13 | 4 | 0.7780 | 0.7720 | +0.79% | +1.15% | -2.30% | +3.16% |
| stock-shape | json.l13 | 4 | 0.7672 | 0.7622 | +0.66% | +0.33% | -0.26% | +2.25% |
| stock-shape | text.l13 | 3 | 0.6587 | 0.6543 | +0.69% | +0.15% | -0.76% | +2.68% |
| stock-shape | text.l13 | 3 | 0.6563 | 0.6550 | +0.20% | +0.31% | -0.15% | +0.45% |
| stock-shape | skewed.l13 | 3 | 0.4320 | 0.4273 | +1.10% | +1.18% | -0.46% | +2.57% |
| stock-shape | skewed.l13 | 3 | 0.4247 | 0.4260 | -0.30% | -0.47% | -1.62% | +1.19% |
| stock-shape | text.l6 | 3 | 1.0470 | 1.0447 | +0.23% | +0.10% | -0.38% | +0.97% |
| stock-shape | text.l6 | 3 | 1.0460 | 1.0453 | +0.07% | -0.19% | -0.48% | +0.87% |

The shared heavy lock was contended by the neighbouring R151 lanes throughout, and the pairs carry an order bias larger than the effect: in the 10-pair `textreal` run the five base-first pairs read -6.52, +0.74, -1.11, -2.99, -0.81 percent (mean -2.14) and the five candidate-first pairs read +2.62, +0.99, +3.33, -0.28, +5.01 percent (mean +2.33), so the second run of a pair pays about 4.5 percent. The stock-shape form's two `textreal` runs bracket the pooled 16-pair mean of +1.55 percent, and its `dll100` runs bracket zero. The 4-wide form clears neither bar: its `json.l13` control reads -1.65 percent on all four pairs and its `dll100` cell reads -1.43 percent.

**Verdict: no encoder code lands; the tree stays at `eb33e64c`.** Lane Y's reopen condition held a fill form above 2 percent on `textreal.l13` or `dll100.l13` with every l13 control within 1 percent. Neither form clears it: the 4-wide form meets the branches-miss side of the loop but its extra `movabs` and `or` cost 0.6 to 0.8 percent of instructions on both Best cells and break the narrow-alphabet control, while the stock-shape fused store leaves instructions flat and its wall stays inside the drift. **Reopen condition:** a fill form that drops at least one of the thirteen loop instructions on `dll100.l13` at the same frame bytes, for example a BMI2 `shrx` dispatch for the shift count at `fill_to`, measured with a cross-arm normalization that cancels the second-in-pair drift, or a stock-shape fused ring pair store re-measured under that normalization.

Reproduction. `zstdx-targets/r151-ac/bin/base` is the `r151-ab` build (`57633757`, code equal to `eb33e64c`), `out/stat-base-*.log` holds the `perf stat` readings, `out/bm-base.data` and `out/bm-dll.data` hold the branch-miss records, `out/ab-*.log` and `out/confirm.log` hold the A/B rounds, and `ab-wall.sh`, `ab-v3.sh`, `confirm.sh` are the measurement scripts. `textreal.raw` fingerprint 33,554,432 B `7b761c83755b8efb`.
## R151 lane AE: the level-6 row covered fill and spine

The base tree (`ae77a5f9`) was attributed on `prof enc 6 1 bench/corpus/textreal.raw`. Callgrind totals 5,139.1M Ir, of which `start_matching_row::<4,false,false>` carries 4,728.7M (92.0 percent). The dense covered-fill loop at `parse_row.rs:623` runs 30.999M inserts at 24 instructions each, 744.0M Ir or 14.5 percent of the whole encode. The other large stations are the two phase-1 tag loops (`parse_row.rs:356-383`, 23.55M and 23.38M head tests at 18 to 20 instructions per tag match, 42M tag matches together), the phase-2 candidate loop (`parse_row.rs:439-444`, 22.0M and 20.6M candidates at 6 instructions), `extend_match_aligned` (`hash.rs:289-348`, 303M), and the price/lazy block (`parse_row.rs:937-1093`, 49M on the beat check and 31M/28M/28M on the three price and extension lines).

The covered-fill loop is register-famine bound inside the giant scan body. An outlined `#[inline(never)]` form of the loop shrinks the dynamic body from 24 to 22 instructions but pays the call boundary per emitted sequence: four encodes on `textreal.l6` read 20,719.1M Ir against 20,686.9M and 1.340 s against 1.303 s, so it was rejected before any dump gate. An inline form unrolled by two positions and with the head-byte slot computed in `u32` removes the per-insert head-base reload and one loop branch, shrinking the dynamic body to 21 instructions per insert. Four encodes read 20,220.0M Ir against 20,686.9M (-2.26 percent), 6,975.4M cycles against 7,015.1M (-0.57 percent), 2,402.5M branches against 2,454.8M, and 80.59M branch misses against 79.55M. `perf stat` wall reads 1.296 s against 1.303 s, and four position-balanced alternating pairs of `prof enc 6 4 bench/corpus/textreal.raw` read 1.301, 1.324, 1.292, 1.308 s (median 1.3045) for the base and 1.302, 1.311, 1.303, 1.294 s (median 1.3025, -0.15 percent) for the unrolled form. The saved instructions do not convert to wall because the fill loop retires on the entry table's write-allocate misses, not on its own issue width. **Verdict: no encoder code lands; the tree returns to `ae77a5f9`.** **Reopen condition:** a byte-identical covered-fill form that hides the entry-table write-allocate misses, such as a batched hash-and-prefetch covering the same 96-position dense span as `row_fill_grid` does for the LDM paths, or a spine form that lowers the phase-1 reach/mask branch misses (the hardware misses sit in the phase-1 admit branch and loop exit, while the phase-2 compare is six instructions), and clears 1.5 percent wall on `textreal.l6` or `textreal.l9` in a position-balanced A/B of at least eight pairs with every listed control cell inside 1 percent.
## R151 lane AF: the ultra DP price kernel inlined into an AVX-2 parse body

Lane AB left the DP side as one of the reopen directions: on the base `57633757`, `run_once` plus `price_set_avx2` carried 27 percent of `textreal.l19`'s instructions. Lane AF re-attributed the current base `cebbf1eb` on 1 MiB slices of `textreal.raw` and `dll100.raw` (`prof enc <level> 1 <slice>` under callgrind with `-C debuginfo=2 -C strip=none`) and then attacked the price kernel and its call boundary.

**Baseline decomposition.** `textreal.l19` retires 1,594.77M instructions. `get_all_matches` owns 822.3M directly plus 221M of its inlined helpers, 65.4 percent together. `run_once::<true>` owns 176.5M plus 21M inlined from `seq_codes`, 12.4 percent. `price_set_avx2` owns 213.8M inclusive over 1,122,664 calls, 13.4 percent and 190 instructions per call. `update_tree` owns 45.7M inclusive and `count_from` 14.1M. `dll100.l19` retires 1,484.65M: `get_all_matches` about 972M, `run_once::<true>` about 218M, and `price_set_avx2` about 120M over about 860k calls. `textreal.l17` retires 930.27M: `get_all_matches` about 400M, `update_tree` about 250M, and the non-ultra DP body `run_once::<false>` about 198M, with no price kernel.

**Kernel census.** Counters inside the base kernel on the `textreal.l19` slice measure the shape the call boundary pays for: 2.27 candidate matches per call, 7.5 lane cells per call, of which 5.0M pass through the 8-lane chunks and 3.4M through the scalar tail, 0.36 extending candidates per call, and 1.1M gap-fill cells. The kernel's entry prologue and epilogue cost 13.5M instructions and its caller's argument setup another 16.8M, so about 30M instructions sit on the call boundary alone, while the per-candidate loop head costs about 20 instructions per candidate.

**Attempted rewrite.** `run_once` now rescales the statistics, then dispatches the ultra rows to a `#[target_feature(enable = "avx2")]` copy of the parse body whose `#[inline(always)]` inner function inlines the price kernel. The kernel keeps the invariant pointers in registers across candidates, carries the previous candidate's length to derive `start_ml` without a branch, pre-sums the offset and length base prices per call, and drops the predef branch, which is dead here because a predef block is at most eight bytes, below the DP loop's `HASH_READ` guard. For each 8-lane chunk it stores the unsigned minimum of the old and new lane words into the price cells and derives the improving mask from `old != min(old, new)`; each improving lane then writes only the three entry fields, and the extending candidate's last lane is the only unconditional write.

**Measured cost.** Whole-process `perf stat` on the same 1 MiB slices reads 1,615.0M instructions falling to 1,552.4M on `textreal.l19`, down 3.9 percent, and 1,497.5M to 1,456.0M on `dll100.l19`, down 2.8 percent; cycles fall 607.9M to 594.3M, down 2.2 percent, and branch misses stay flat at 8.680M to 8.673M. A three-pair position-balanced wall probe on `textreal.l19` with one `prof enc 19 1 bench/corpus/textreal.raw` per sample, pinned to one core and both machine locks held reads base `[9.321, 8.827, 8.781]` s against candidate `[9.113, 8.769, 8.934]` s: ratios `[0.9777, 0.9934, 1.0174]`, mean -0.38 percent, median -0.66 percent. The eight-pair passes on the two target cells and the control cells were queued behind the other lanes' exclusive holds on the machine's heavy lock until the round's budget ran out.

**Verdict: no encoder code lands; the tree returns to `cebbf1eb`.** Lane X's 9.6 percent instruction cut on `textreal.l19` bought 2.6 percent wall, so the recorded conversion near this DP loop is about 0.27 percent wall per percent of whole-program instructions. The 3.9 percent cut here projects 1.05 percent and the probe's -0.4 to -0.7 percent sits on that projection, both under the 1.5 percent bar; the `dll100` cut projects about 0.8 percent. On the `dll100.l19` slice cycles fall 0.79 percent per percent of instructions, so the kernel's dependency chains already absorb part of the removed work. **Reopen condition:** a byte-identical DP-side form that cuts at least 5.5 percent of the l19 whole-program instructions (about 22 instructions per DP position across the kernel and its caller) or lowers l19 cycles by at least 1.5 percent at equal instruction count, confirmed by at least eight position-balanced interleaved pairs on `textreal.l19` and `dll100.l19` with every l17, l13, l9 and l6 control inside 1 percent.

Reproduction. Base and candidate binaries are `zstdx-targets/r151-af/{base,cand}/release/zstdx-bench` (the candidate built from the archived diff `r151-af-dp-kernel.patch`), callgrind outputs are `r151-af/out/cg-base-{textreal,dll100}-1m-{19,17}.out`, the census build is `r151-af/cnt` with counters in `priceset.rs`, and the A/B driver is `r151-af/run/targets.sh`. Slice inputs are `r151-af/slices/{textreal,dll100}-1m.raw` (first 1,048,576 bytes).
## R151 lane AK: the branchless two-word DUBT resolve

Lane V left one reopen condition for this site: a branchless two-word resolve for the batch sort and the sorted descent that clears 2 percent wall on `textreal.l13` or `dll100.l13` in a position-balanced A/B with the l13 controls inside 1 percent. Lane V's own spelling of the form broke the `room < 16` tail. This pass rebuilt it with the tail intact and priced it on the current base `ee664f9a`.

**Base attribution.** Whole-cell `perf stat -x, -e instructions,branches,branch-misses` on `prof enc <level> 1` reads:

<!-- prettier-ignore -->
| cell | instructions | branches | branch misses |
|---|---:|---:|---:|
| `textreal.l13` | 11,813.1M | 1,825.6M | 149.35M |
| `dll100.l13` | 17,226.9M | 2,726.4M | 152.58M |
| `jsonreal.l13` | 4,691.7M | 804.8M | 42.42M |
| `text.l13` | 1,299.2M | 163.3M | 12.04M |
| `json.l13` | 5,902.5M | 884.1M | 32.16M |
| `textreal.l19` | 60,079.1M | 9,746.8M | 465.65M |
| `textreal.l9` | 7,531.1M | 1,049.3M | 34.21M |

**The rewrite.** Both `insert_dubt1` and the descent in `find_best_inner` now read the candidate's two window words whenever `room >= 16`. The sixteen paired bytes form one unsigned `u128`, the node's own pair is loop-invariant, and the candidate's first mismatch is the count of equal bytes of the xor: `trailing_zeros >> 3` on little-endian and `leading_zeros >> 3` on big-endian. The child order at that byte is one unsigned compare of the two byte-swapped pairs. The count fallback runs only when both words are equal, so no branch tests the first-word difference. The `room < 16` tail keeps the lane J first-word branch and the same byte sequence as before.

**Codegen.** `DubtFinder<5,true>::find_best_inner` shrinks from `0x19a3` to `0x1946` bytes. Its resolve block has one `cmovne` and no conditional jump: `tzcnt` of both diffs, `add 0x40`, `test` and `cmovne` give the length, two `bswap` plus a `cmp` and `sbb` pair give the order. The only jump in front of the count fallback is one `or` and `je` on both words being equal. The child-select branch and the `prune_idx`/`nb` exits are unchanged.

**Measured cost.** `perf stat` on the candidate reads:

<!-- prettier-ignore -->
| cell | instructions | delta | branch misses | delta |
|---|---:|---:|---:|---:|
| `textreal.l13` | 12,417.1M | +5.11% | 144.40M | -3.32% |
| `dll100.l13` | 17,706.5M | +2.78% | 149.20M | -2.22% |
| `jsonreal.l13` | 4,682.5M | -0.20% | 41.79M | -1.48% |
| `text.l13` | 1,325.5M | +2.02% | 11.68M | -3.01% |
| `json.l13` | 6,046.3M | +2.44% | 32.12M | -0.10% |
| `textreal.l19` | 60,074.1M | -0.01% | 462.51M | -0.67% |
| `textreal.l9` | 7,529.9M | -0.02% | 34.09M | -0.35% |

The two DUBT rows retire 55.3M fewer branch executions on `textreal` (1,825.6M to 1,770.3M) and 56.5M fewer on `dll100`, while the branch misses fall only 4.95M and 3.38M. The two removed branches were nested, and their union event "both words equal" concentrates the entropy of both. Of the 38.8M simulated misses lane V attributed to the two sites, only 4.95M leave the hardware total, so the single new jump carries about 34M. The `l19` and `l9` rows do not touch the DUBT finder and read flat, which bounds the counter jitter near 0.02 percent. Sequential `perf stat` sessions also drift in core clock and outside load, and the candidate `textreal` slot reads 0.70 instructions per cycle against the base 0.89 while the interleaved samples below stay flat, so the wall is the timing evidence.

**Wall.** Position-balanced interleaved `prof enc <level> 1` samples on core 16 under both machine locks, first position alternating per pair, mean of the per-pair candidate-over-base ratios. Every pair's `xor=` output digest matches between the two binaries, so the forms are byte-identical on every cell.

<!-- prettier-ignore -->
| cell | pairs | base s | candidate s | mean | median | range |
|---|---:|---:|---:|---:|---:|---:|
| `textreal.l13` | 8 | 2.392 | 2.410 | +0.89% | -0.67% | -6.12 .. +8.01% |
| `dll100.l13` | 8 | 2.690 | 2.724 | +1.26% | +1.14% | -2.35 .. +4.29% |
| `jsonreal.l13` | 6 | 0.653 | 0.651 | -0.32% | +0.16% | -2.53 .. +1.08% |
| `text.l13` | 6 | 0.169 | 0.168 | -0.48% | +0.89% | -12.83 .. +6.79% |
| `json.l13` | 6 | 0.453 | 0.453 | +0.34% | +2.90% | -11.65 .. +4.20% |
| `skewed.l13` | 6 | 0.219 | 0.220 | +0.49% | +0.69% | -3.54 .. +4.65% |
| `random.l13` | 6 | 0.056 | 0.056 | +0.93% | 0.00% | -1.79 .. +7.27% |
| `textreal.l9` | 6 | 0.503 | 0.500 | -0.69% | -0.89% | -2.16 .. +0.80% |

The `skewed` and `random` rows run four `prof enc` iterations per sample, the other rows one. The `text.l13` and `json.l13` samples quantize near 0.17 s and 0.45 s and carry the widest per-pair spread.

**Verdict: no encoder code lands; the tree returns to `ee664f9a`.** The candidate is 0.9 to 1.3 percent slower on the two target cells at 2.8 to 5.1 percent more instructions, and the controls stay inside 1 percent. The branch-miss drop of 3.3 percent cannot pay for the 5.1 percent instruction growth. The child-select branch still owns its share, as in lane Q's refusal.

**Reopen condition.** A form whose both-words-equal continuation also runs without a jump on the union event, so the replaced sites' entropy stops re-appearing in one branch, and which adds at most 1 percent whole-cell instructions on `textreal.l13` and `dll100.l13`. It must clear 2 percent wall on one target cell in an eight-pair position-balanced A/B with every l13 and `textreal.l9` control inside 1 percent and byte-identical frames.

Reproduction. Base and candidate binaries are `zstdx-targets/r151-ak/target-base/release/zstdx-bench` and `target-cand/release/zstdx-bench`; `stat.sh` and `run2.sh` in that directory drive the counters and the A/B, and `out/stat-*.csv`, `out/run2.log` and `out/asm-{base,cand}-5t.txt` hold the readings and the disassembly.
## R151 lane AJ: dfast shared window words and word backward extension

Baseline `a1ffe258` (after lanes N, S, W and AG) was re-attributed on the level-3 dfast row with callgrind over 1 MiB prefixes of `textreal` and `jsonreal` and `perf stat` over `prof enc 3 4`.

**Attribution.** Callgrind reads 43,764,915 Ir on `textreal` with `start_matching_dfast::<false,false,17,16,false>` at 29,088,945 (66.47 percent) and `encode_sequences` at 9,896,306, and 16,488,831 Ir on `jsonreal` with the dfast body at 10,316,615 (62.57 percent) and `encode_sequences` at 2,869,478. `perf stat` on four 32 MiB passes reads 5,896.85M Ir, 2,766.88M cycles, 749.81M branches and 24.58M branch misses on `textreal`, and 1,857.60M Ir, 1,008.26M cycles, 254.57M branches and 12.11M misses on `jsonreal`. The scan body stays the dominant station.

**Candidate.** All four rewrites kept level-3 frames byte-identical: share one 8-byte window word in `DfastEmit::insert_both` and at the two match-end anchor stores (the small table takes `w >> 8` for the `+1` anchor), reuse the live `v0` in the repcode pre-probe compare as `(v0 >> 8) as u32`, replace the three byte-wise backward-extension loops (seed probe, main probe pair, LDM wholesale emission) with `back_extend_len`, and inline the literal tail and rep-chain push into `DfastEmit`. A quick `dump --levels 1,3,4` diff against the baseline build is empty. `nm -S` shows every dfast instantiation shrinks, for example `start_matching_dfast::<false,false,17,16,false>` from `0x7079` to `0x6a3b`, `<false,false,0,0,false>` from `0x7478` to `0x6ad5` and `<true,false,17,16,true>` from `0x8ec9` to `0x7fa7`; the other matcher instantiations and `encode_sequences` hold their sizes.

**Instruction growth.** Callgrind reads 46,306,755 Ir on the 1 MiB `textreal` slice (+5.81 percent) with the dfast body at 31,631,414 (+8.74 percent), and 17,502,079 Ir on `jsonreal` (+6.15 percent) with the dfast body at 11,330,492 (+9.83 percent). Every non-dfast symbol is unchanged to the instruction. `perf stat` over four 32 MiB passes reads 6,231.56M Ir (+5.68 percent), 2,754.98M cycles (-0.43 percent), 763.40M branches (+1.81 percent) and 22.38M branch misses (-8.95 percent) on `textreal`, and 1,967.86M Ir (+5.93 percent), 980.72M cycles (-2.73 percent) and 11.78M misses (-2.67 percent) on `jsonreal`. The word backward extension removes branches but pays a fixed two-load and `lzcnt` setup on every emission; the byte loop usually exits on its first compare, so the scan body grows about 9 percent.

**Wall.** Order-balanced interleaved `matrix --mode enc-st --level 3 --budget-ms 100` A/B, four pairs per cell with the base/new order alternated and `bench/big/dll100.raw` bundled, reads (base MiB/s, candidate MiB/s, median candidate/base):

<!-- prettier-ignore -->
| cell | base | candidate | median ratio |
|---|---|---:|---:|
| textreal.fast | [259, 262, 260, 260] | [259, 256, 256, 256] | 0.985 |
| jsonreal.fast | [790, 774, 790, 766] | [767, 771, 773, 773] | 0.987 |
| text.fast | [347, 348, 348, 351] | [343, 343, 340, 342] | 0.981 |
| json.fast | [463, 473, 471, 468] | [455, 457, 461, 457] | 0.978 |
| skewed.fast | [219, 227, 224, 226] | [217, 215, 214, 216] | 0.956 |
| dll100.fast | [487, 484, 484, 501] | [473, 477, 469, 482] | 0.970 |

The candidate regresses every level-3 cell, so the control round was not needed. No encoder code lands and the tree returns to `a1ffe258`.

**Reopen condition.** A dfast rewrite that lowers callgrind Ir of `start_matching_dfast::<false,false,17,16,false>` on the 1 MiB `textreal` slice below 29.09M Ir, keeps level-3 frames byte-identical, and clears 1.5 percent wall on `jsonreal.l3` or `textreal.l3` with the listed level-1, l6, l9, l13 and l3 controls inside 1 percent. The measured growth locates the fix in the per-emission tail: a word backward helper must guard the common first-byte mismatch before its two word loads, or the shared-word and inline-emission changes must be measured without the helper. Reproduction: `zstdx-targets/r151-aj/` holds `bench-base`, `bench-new`, `textreal1m.raw`, `jsonreal1m.raw`, `cg-*.out`, `ps-*.csv`, `fn-*.txt`, `verify.sh`, `bal.sh` and `bal-*.txt`.
## R151 lane AI: level-6 covered fill prefetch and single-match fast path

The base tree (`5d06cab2`) was measured on `prof enc 6 4` and `prof enc 9 4` with `perf stat -x, -e instructions,cycles,branches,branch-misses`. `textreal.l6` reads 20,691.6M instructions, 7,104.2M cycles, 2,455.9M branches and 79.72M branch misses, which is 5,172.9M, 1,776.1M, 614.0M and 19.93M per encode at IPC 2.91. `textreal.l9` reads 29,965.6M instructions, 10,700.0M cycles, 4,159.9M branches and 132.53M misses. `dll100.l6` reads 39,119.8M instructions and 13,461.0M cycles.

Cycle attribution comes from a `-C debuginfo=2` build recorded with `perf record -F 8000 -e cycles:u` on `prof enc 6 4 bench/corpus/textreal.raw`, annotated with `perf annotate -l`. `start_matching_row::<4,false,false>` holds 94.52 percent of the samples. Inside it the dense covered-fill loop (`parse_row.rs:622-627`) holds about 15.4 percent of the cycles across its instruction lines, and 9.97 percent sit on the single head-base reload that follows the entry store (`mov 0x98(%rsp),%r10`), so the loop's time sits on its load and store latency. The two `if hit` branches of the phase-2 candidate loop (`parse_row.rs:439-444`) hold 4.52 and 3.65 percent, the phase-1 candidate-buffer stores (`maybe_uninit.rs:575`) hold 3.95 and 2.18 percent, and the two phase-1 admit loops (`parse_row.rs:356-383`) hold about 5 percent across their lines. The 96-position cap and the 32-position tail branches of the covered fill take almost no samples, so `textreal.l6` fills dense spans below 384 bytes and the fill loop runs short trips.

**Direction A: batched row-line prefetch in the covered fill.** Blocks of four positions compute their four hashes, prefetch each row's write line, then insert the four positions in position order, with the remaining one to three positions on the plain step. At `ROW_LOG` 4 the row is one 64-byte line, so the prefetch uses the row base and skips the head read. The insert stream and the final table state are unchanged.

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | delta | base cycles | cand cycles | delta | misses |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal.l6 | 20,691.6M | 21,146.8M | +2.20% | 7,104.2M | 7,256.7M | +2.15% | 80.90M |
| textreal.l9 | 29,965.6M | 30,086.3M | +0.40% | 10,700.0M | 11,017.5M | +2.97% | 134.60M |
| dll100.l6 | 39,119.8M | 39,768.1M | +1.66% | 13,461.0M | 13,414.2M | -0.35% | 142.67M |

The prefetch inside a four-position block adds hash-array and address work on every insert, and it raises instructions and cycles on both `textreal` rows while `dll100.l6` misses rise 2.4 percent.

**Direction B: single-tag-match fast path.** `row_search_cap` gets a `matches.is_power_of_two()` branch that verifies the single candidate in a register, keeps the reach and sentinel checks, and returns `(extend_match(...), cand)` on a word hit without the candidate-buffer store and the phase-2 loop. Both other rows fall through unchanged.

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | delta | base cycles | cand cycles | delta | misses |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal.l6 | 20,691.6M | 21,471.2M | +3.77% | 7,104.2M | 7,293.9M | +2.67% | 78.18M |
| textreal.l9 | 29,965.6M | 30,906.8M | +3.14% | 10,700.0M | 11,425.0M | +6.77% | 130.36M |
| dll100.l6 | 39,119.8M | 40,650.4M | +3.91% | 13,461.0M | 13,594.9M | +1.00% | 137.06M |

Branch misses fall 1.9 percent on `textreal.l6` and 1.6 percent on `textreal.l9`, while instructions and cycles rise. The popcount test runs on every search, and the second `extend_match` copy lengthens the hot body.

**Verdict: no encoder code lands, the tree stays at `5d06cab2`.** **Reopen condition:** a covered-fill form that lowers the loop's cycles at fixed frame bytes by cutting the entry store's write-allocate stall, or a spine form that lowers the phase-2 `if hit` branch cycles (8.2 percent of cycles on two branches) without a second `extend_match` body, clearing 1.5 percent wall on `textreal.l6` or `textreal.l9` in a position-balanced A/B of at least eight pairs with every listed control cell inside 1 percent.

Reproduction. `zstdx-targets/r151-ai/out/base` is the `5d06cab2` release binary, `base-dbg` is its `-C debuginfo=2` twin, `cand1` is the four-position prefetch build and `cand2` is the single-match build. `out/cyc-6.data` and `out/bm-6.data` are the `cycles:u` and `branch-misses:u` records, `out/ann-cyc-6.txt` and `out/ann-bm-6.txt` their annotations, and `log/` holds the `perf stat` and build logs.
## R151 lane AL: the two hash admissions under one branch

Lane R left two reopen conditions on the level-1 Fastest admit sandwich: a change that alters which probes share a branch, so the admission entropy drops instead of its cost, or a covered-fill form whose per-emit parity branch drops. Lane W met the fill condition. Lane AL re-attributed the base `ea11bf0b` (lane M pair-constant loop, lane W fill unroll, lane AH extend SSE2 mask) and priced the shared-branch condition.

**Admit census and branch-miss attribution.** At level 1 all three cells run the plain instantiation `start_matching_fast::<false, false, 0, false, false>` (RAMPED, DENSE, LDM all false). The `scan_census` build reads per pair:

<!-- prettier-ignore -->
| cell | pairs | hash probe 0 | hash probe 1 | rep fold | extend 0 mean | extend 1 mean | covered inserts/seq | miss step/pair |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal.l1 | 5,187,072 | 0.310 | 0.146 | 0.012 | 9.30 | 8.70 | 5.71 | 0.533 |
| text.l1 | 3,818,792 | 0.453 | 0.154 | 0.014 | 11.95 | 10.84 | 8.25 | 0.379 |
| jsonreal.l1 | 1,453,764 | 0.441 | 0.094 | 0.046 | 33.25 | 30.47 | 6.17 | 0.425 |

`perf stat -x` over 16 bulk encodes per cell reads per encode:

<!-- prettier-ignore -->
| cell | cycles | instructions | branches | branch misses |
|---|---:|---:|---:|---:|
| textreal.l1 | 539.5M | 1,487.6M | 138.56M | 5.459M |
| text.l1 | 464.8M | 1,236.9M | 114.79M | 5.731M |
| jsonreal.l1 | 182.5M | 498.9M | 48.88M | 1.938M |

`perf report -i ... --sort symbol` puts the scan at 76.0 percent of the cell's mispredicted-branch samples on textreal, 66.6 on text and 66.4 on jsonreal, and `insert_covered_fast` at 17.7, 30.4 and 22.8 percent. LBR stacks (`perf record -j any,u -e branch-misses:u -F 12000` over four encodes) split the scan's mispredicted-branch entries by branch: the first-position admission (`je` at function offset `+0x5492`) holds 50.3 percent on textreal, 41.0 on text and 27.1 on jsonreal, and the second-position admission (`+0x5497`) 32.0, 28.5 and 18.5 percent, i.e. 82.3, 69.5 and 45.6 percent together. Per executed pair that is 0.40 first-position misses and 0.26 second-position misses on textreal (0.37 conditional on a first-position miss), and 0.41 plus 0.28 on text, against the static-bias floors 0.310 and 0.146. The remaining scan entries sit on the extend's 16-byte first-mask exit (`+0x553e` and `+0x56a3`, 6.0 percent of scan entries on textreal, 15.9 on text, 22.0 on jsonreal) and on the emission's tail tests. Lane AH's mask left 82.3 percent of the textreal scan's branch misses on the two admissions.

**Measured form: one admission branch with a selected emission body.** The pair's two folds `m0` and `m1` are still computed from both pre-store entries and both candidate words before any branch, exactly as in the base. One branch then tests `m0.min(m1) != 0`, which is false only when at least one position is admitted (0.456 of pairs on textreal). The admitted path selects `(pidx, cand)` with two `cmovne` and runs one shared extend, backward extension and emission body; on this instantiation an admitted fold always emits, because the ramp band and the dense bar fold to false. The second-position repcode probe moves ahead of the branch under `rep1_armed & !hit0`, which keeps its original place between the two hash probes. `cargo objdump` shows the branch as `cmp` + `cmovb` + `test` + `je` at offset `+0x5754`, the selection as `test` + two `cmovne`, and the repcode gate as a `test` + `je` that now runs on every pair. The level-1 and level-2 bulk dumps (14 frames) and stream dumps (56 frames) over every corpus shape are byte-identical to the base.

`perf stat -x` over the same 16 encodes reads:

<!-- prettier-ignore -->
| cell | cycles | instructions | branches | branch misses | wall MiB/s |
|---|---:|---:|---:|---:|---:|
| textreal.l1 base | 539.5M | 1,487.6M | 138.56M | 5.459M | 319 |
| textreal.l1 merged | 571.4M | 1,529.9M | 136.54M | 5.160M | 301 |
| text.l1 base | 464.8M | 1,236.9M | 114.79M | 5.731M | 370 |
| text.l1 merged | 496.1M | 1,274.6M | 113.66M | 5.006M | 350 |

The merged branch cuts the cell's branch misses by 5.5 percent on textreal and 12.7 on text, yet loses 5.6 and 5.4 percent wall. LBR on the candidate puts 81.0 percent (textreal) and 48.6 percent (text) of the scan's mispredicted-branch entries on the merged `je`, i.e. 0.61 and 0.42 misses per pair against 0.66 and 0.69 for the two sequential admissions. Sharing one predictor therefore removes only 7.6 and 40 percent of the admission misses: the merged outcome is near even (0.456) and its entropy is close to the sum of the two biased branches. The cycles rise comes from the rest of the form. Instructions rise 2.8 and 3.0 percent from `min`, the two selects and the repcode gate moving to every pair. Latency rises because the merged branch consumes both candidate words, so a first-position emission now waits for the second position's candidate load (mean distance 43,072 bytes on textreal and 51,612 on text, against 26,451 and 23,674 for the first position) and for the selection cmovs before the extend's first load; 31 percent of textreal pairs and 45 percent of text pairs emit from the first position.

**Verdict: no encoder code lands; the tree stays at `ea11bf0b`.** Sharing one branch between the pair's two admissions trades the second admission's own entropy for the first admission's independence from the second candidate load, and that trade loses on all three cells. **Reopen conditions:** (1) a topology whose first-position decision depends only on the first-position hash and candidate word, while the second position's outcome merges into a branch whose operands are already register-resident before the first decision; or (2) a form that removes an admission branch from the steady loop instead of relocating it, since the merged branch alone still costs 0.61 misses per pair on textreal. A 2 percent wall target on textreal is about 0.13 misses per pair, 33 percent of the measured 0.40 admission miss rate, and the static-bias floor of the two sequential admissions is 0.456 per pair, so a landing has to reach near that floor with zero added instructions on the pair's critical path.

Reproduction. The base binary is `zstdx-targets/r151-al/base/release/zstdx-bench` and the merged binary `r151-al/cand/release/zstdx-bench`; `r151-al/lbr-{textreal,text,jsonreal}.data` hold the LBR stacks and `r151-al/base-census/release/zstdx-bench` the census build. The candidate was measured through `prof enc 1 16 bench/corpus/<shape>.raw`; no position-balanced wall A/B was spent because the 16-encode cycle and wall readings already disagree with the target's sign.
## R151 lane AN: level-1 covered fill with a signed-offset pair loop

The Fast rows (levels 1 and 2) insert every covered position of a short match through `TableEmit::insert_covered_fast`, and the last rewrite of that body was lane W's pair unroll on the dense path and the two-position strided unroll. This pass priced the site on current head and tested one byte-identical restructuring.

**Base attribution, `textreal.l1`.** `perf record -e cycles:u` over `prof enc 1 6` attributes 57.7 percent of samples to `start_matching_fast`, 19.7 percent to `insert_covered_fast`, 8.9 percent to `encode_sequences`, 3.8 percent to `write_packed_codes_dual_bmi2`, 2.3 percent to `twin_chunk` and 2.0 percent to `histogram_literals`. `perf stat -x, -e instructions,cycles,branches,branch-misses,l1d-load-misses` over six level-1 encodes reads:

<!-- prettier-ignore -->
| cell | instructions | cycles | branches | branch misses | L1D load misses |
|---|---:|---:|---:|---:|---:|
| `textreal.l1` | 8,958.0M | 3,244.2M | 839.2M | 33.74M | 181.0M |
| `text.l1` | 7,452.0M | 2,868.1M | 696.1M | 35.26M | 141.8M |
| `jsonreal.l1` | 3,025.0M | 1,177.6M | 300.9M | 12.49M | 55.9M |

Callgrind on 2 and 4 MiB slices splits the body. On 4 MiB of `textreal` the function is 13.98 percent of instructions and 25.06 percent of simulated branch misses. Per instruction counts on 2 MiB read:

<!-- prettier-ignore -->
| cell | function Ir | branches | branch misses | pair-loop back edge | dense tail |
|---|---:|---:|---:|---|---|
| `textreal` | 12.226M | 946k | 102.1k | 53.4k misses (186k executions) | 39.5k misses (169k) |
| `text` | 14.096M | 1,111k | 145.2k | 2.6k (25k) | 126.9k (533k) |
| `jsonreal` | 4.351M | 337k | 40.7k | 2.6k | 25.0k |

`text` runs 149,715 calls per 2 MiB at 94.1 instructions per call. The `scan_census` build reads 2.000 insert-path events per probed pair, so both the probe insert and the covered fill fire on every pair; the covered fill averages 5.71 inserted positions per sequence on `textreal`, 8.25 on `text` and 6.17 on `jsonreal`, with 0.062, 0.137 and 0.470 long matches above 16 bytes.

A synthetic driver over the same 5-byte hash shows where the per-insert work sits. Two inserts per loop iteration cost 2.71 cycles per insert with the 15-bit table, 2.37 with an 11-bit table and 1.76 with the multiply removed, so the mask-multiply-shift chain is the dominant per-insert cost and the loop control carries about one cycle per pair. Prefetching head rows four positions ahead costs 0.0222 s against 0.0136 s for the plain pair loop. A runtime shift (`64 - log` in `cl`) equals the immediate shift (0.0136 s against 0.0135 s).

**The rewrite.** `insert_covered_fast` was split into two outlined fills (`dense` and `strided`) with a six-register interface: window pointer at the covered end, the packed entry of that end, the head table, the hash shift, the covered span and the match length. The caller folds `span = min(match_len, insert_max - start)` once. Both loops count on the signed offset from the covered end, so the loop's own increment sets the flag the exit jump reads: the dense pair run is 15 instructions per pair on `m = 1 - span` (two `mov`, `and`, `imul`, `shr`, `lea`, `add $2`, `cmp $-2`, `jb`), the strided run 14 on `m = 2 - span`. The dense tail is the unconditional write of `end - 1`, which repeats the final pair's second store on an even span. The long-match arm now handles `match_len > 16` alone: there `hi - lo = match_len - 4 > 2`, so the old inner `hi > lo` branch was always taken.

Frames stay byte-identical on the changed row: 35 level-1 bulk and stream frames match `zstdx-targets/r151-base`.

**Measured cost.** Position-balanced interleaved `prof enc <level> 1` on one pinned core under both machine locks, twelve pairs per level-1 cell, candidate-over-base time delta (positive means the candidate is slower):

<!-- prettier-ignore -->
| cell | pairs | median | mean | range |
|---|---:|---:|---:|---|
| `textreal.l1` | 12 | +0.49% | +0.75% | -1.89 .. +2.94% |
| `text.l1` | 12 | +2.27% | +3.29% | +1.11 .. +15.73% |
| `jsonreal.l1` | 12 | +2.94% | +2.93% | 0.00 .. +5.88% |
| `json.l1` | 12 | 0.00% | +0.19% | -2.17 .. +2.22% |
| `dll100.l1` | 12 | -1.23% | -1.08% | -2.47 .. +1.24% |
| `skewed.l1` | 12 | 0.00% | +1.39% | 0.00 .. +8.33% |
| `zeros.l1` | 8 | 0.00% | 0.00% | 0.00 |
| `text.l3` | 4 | -1.05% | -1.06% | -2.13 .. 0.00% |
| `jsonreal.l3` | 4 | -1.16% | -1.16% | -2.33 .. 0.00% |
| `text.l6` | 3 | -0.81% | -0.67% | -1.20 .. 0.00% |
| `text.l9` | 3 | 0.00% | +0.02% | -2.63 .. +2.70% |
| `text.l13` | 2 | -2.03% | -2.03% | -2.33 .. -1.74% |

Interleaved `perf stat` medians over three pairs of four level-1 encodes read:

<!-- prettier-ignore -->
| cell | instructions | cycles | branch misses |
|---|---:|---:|---:|
| `textreal.l1` | 5,987M -> 5,932M (-0.91%) | 2,226M -> 2,255M (+1.08%) | 23M -> 23M (-0.91%) |
| `text.l1` | 4,983M -> 4,975M (-0.15%) | 1,945M -> 1,982M (+1.98%) | 23.9M -> 23.8M (-0.32%) |
| `dll100.l1` | 4,804M -> 4,694M (-2.28%) | 2,017M -> 1,967M (-2.47%) | -0.15% |

**Verdict: no encoder code lands; the tree returns to `8aa4573b`.** The dense path loses 2.3 percent wall on `text.l1` and 2.9 percent on `jsonreal.l1` while retiring 0.15 and 0.9 percent fewer instructions. The signed-offset loop is still 15 instructions per pair because the negative index needs two adds plus `cmp` and `jb`, and the caller's span composition (`saturating_sub`, `min`, two pointer adds, one entry add) moves about ten instructions and a dependency into the scan loop. The strided path does win: `dll100.l1` drops 2.3 percent instructions and 2.5 percent cycles for 1.2 percent wall. Deep-level cells never enter this code, so their -1 percent readings are layout and pairing noise.

**Reopen condition.** A dense-side form that needs no caller work inside the scan loop and no signed offset: the pair loop's own budget is 15 instructions for two inserts against a floor of about 12 (two loads, two masks, two multiplies, two shifts, two stores, one value increment, one loop branch), and a span that is already available in the emit context would save the caller's ten. A strided-only variant is a separate candidate for the `dll100` class if a cell there needs the 1.2 percent. Both need at least eight position-balanced interleaved pairs on `textreal.l1` or `text.l1` clearing 2 percent with every level-1 control and `text.l3`, `jsonreal.l3`, `text.l6` inside 1 percent, plus byte-identical bulk and stream dumps.

Reproduction. Binaries and logs are `zstdx-targets/r151-an/{base,cand}/release/zstdx-bench`, `out/session.log` and `out/session3.log`, callgrind outputs `out/cg-*.out`, microbenchmarks `micro/{probe,shift}.c`, and the drivers `stat.sh`, `rec.sh`, `session3.sh`.
## R151 lane AO: the opt insert descent in the distance domain

The opt tree fill is the `update_tree` sweep, so the MT cells it serves are the opt row's (level 17) and the ultra row's (level 19) cells, not the level-13 cells, which run the DUBT finder (`find_best_inner` holds 63.0 percent of the `prof enc-stream-read 13` cycles on `textreal`, with no `opt::Finder` frame). Base `11db1136` was profiled on `textreal` and `dll100` at levels 17 and 19, bulk ST and the owned MT8 stream cell `prof enc-stream-read <level> 1 <file> 8 owned`.

**Attribution.** `perf stat` reads, per cell, these instructions, branches, branch misses and cycles:

<!-- prettier-ignore -->
| cell | instructions | branches | branch misses | cycles |
|---|---:|---:|---:|---:|
| `textreal.l17` ST | 38.257G | 5.802G | 279.0M | 26.742G |
| `dll100.l17` MT8 | 56.370G | 8.716G | 358.6M | 32.245G |
| `textreal.l19` ST | 59.889G | 9.701G | 454.6M | 47.620G |
| `textreal.l19` MT8 | 59.895G | 9.702G | 454.8M | 47.951G |
| `dll100.l19` ST | 96.417G | 15.556G | 600.2M | 56.320G |
| `dll100.l19` MT8 | 96.435G | 15.557G | 599.8M | 56.849G |

`perf record -e cycles:u` attributes `update_tree` 28.64 percent of `textreal.l17` ST cycles and 32.60 percent of `dll100.l17` MT8, against 1.77 and 7.43 percent on the two l19 MT8 cells. Per-line annotation of the symbol on `textreal.l17` ST puts 35.6 percent of its cycles on the first-word compare `cmp`, which waits on the candidate's and the scan position's window words, 13.7 and 14.4 percent on the two child-link consumers, 2.3 percent on the length add after `tzcnt`, 1.0 percent on the second word read, and 2.1 percent on the two `lea`s that form the candidate and scan window addresses. The step's branch network is 132 instructions over its two child-order arms with 26 stack accesses, so the executed path carries about twenty loop-invariant spill reloads and pointer rebuilds.

**Candidate.** The descent was rewritten in the stored form's distance domain, where `q = pack(pos)` is loop-invariant, a candidate's distance is `d = q - entry`, a live entry satisfies `entry != 0 && d - 1 < d_max` with `d_max = min(idx, max_window)`, and the ring floor is `d >= bt_span` with `bt_span = min(bt.len() / 2, pos)`. This collapses the stock resolve's three range compares and removes both the absolute candidate and its window index from the loop state. The candidate's ring pair is read as one unaligned 8-byte load at the top of the step, before the child-order branch, and the next link is selected from that pair after the compare. The stored link is `q - d`, which is the entry already read, so the parent-link store no longer repacks the candidate. An insert-only `compare_from_ord` returns a plain `bool`, taking the fallback ordering byte below `count_limit` and skipping it at the cap where the walk exits. A single signed accumulator `cov = max(cov, ml - d - 8)` replaces `best_len`/`match_end`, with a cold `ml > 384` branch for the length cap, and the compare budget counts down at the loop foot.

**Measured.** The coded frames are byte-identical to the base: `prof enc` reports the same `xor=` on `textreal` and `dll100` at l17 and l19, the two target cells' bulk runs included. The counters read:

<!-- prettier-ignore -->
| cell | instructions | branches | branch misses | cycles |
|---|---:|---:|---:|---:|
| `textreal.l17` ST | 37.611G (-1.69%) | 5.904G (+1.75%) | 279.5M (+0.17%) | 26.964G (+0.83%) |
| `dll100.l17` MT8 | 55.289G (-1.92%) | 8.850G (+1.54%) | 359.0M (+0.11%) | 32.783G (+1.67%) |
| `textreal.l19` ST | 59.915G (+0.04%) | 9.703G (+0.01%) | 457.8M (+0.69%) | 48.090G (+0.99%) |
| `textreal.l19` MT8 | 59.921G (+0.04%) | 9.703G (+0.01%) | 455.8M (+0.22%) | 48.304G (+0.74%) |
| `dll100.l19` ST | 96.282G (-0.14%) | 15.583G (+0.18%) | 601.5M (+0.21%) | 55.781G (-0.96%) |
| `dll100.l19` MT8 | 96.301G (-0.14%) | 15.585G (+0.18%) | 601.7M (+0.31%) | 54.979G (-3.29%) |

The two l17 rows cut 1.7 to 1.9 percent of whole-cell instructions while cycles rise 0.8 to 1.7 percent. The branch count rises 1.5 to 1.8 percent because the foot test splits `nb == 0` from the entry validity check, and branch misses stay flat or rise slightly because the hoisted pair read touches terminal candidates whose child link the stock loop skipped at the ring floor.

Position-balanced interleaved wall samples on core 16 under both machine locks, one `prof enc` or `prof enc-stream-read` iteration per sample, first position alternating per pair:

<!-- prettier-ignore -->
| cell | pairs | base s | candidate s | median | mean | range |
|---|---:|---:|---:|---:|---:|---:|
| `dll100.opt.mt8` | 8 | 6.195 | 6.156 | 0.993 | -0.63% | 0.958..1.044 |
| `textreal.opt.mt8` | 8 | 5.227 | 5.200 | 0.994 | -0.49% | 0.962..1.022 |
| `textreal.l19` | 4 | 9.174 | 9.228 | 0.999 | +0.61% | 0.995..1.031 |
| `textreal.l17` | 4 | 5.210 | 5.191 | 1.002 | -0.35% | 0.968..1.015 |

**Mechanism.** Annotation of the rewritten symbol on `textreal.l17` ST moves 67.7 percent of its cycles onto the consumer of the ring pair load and only 8.1 percent onto the window compare; the two parent-link stores carry 1.3 and 1.6 percent and the trailing zero stores 1.9 percent. One step is a pointer chase through the 32 MiB ring: `d` addresses the 8-byte link pair, the pair selects `entry_next`, and `entry_next` addresses the next pair. The hoisted read exposes that chase as the whole chain, while the window loads issue in parallel and hide behind it. The length of the chain is the ring's L2 and L3 miss latency, so removing 20 instructions per step from around it barely moves the wall. The two `dll100.l19` cycle deltas, -1.0 and -3.3 percent at flat instruction counts, are process-to-process clock drift.

**Verdict: no encoder code lands; the tree returns to `11db1136`.** A predicted exit split that restores the skipped terminal pair read keeps the instruction cut and removes the extra ring reads; the measured conversion of 0.3 to 0.35 wall percent per whole-cell instruction percent still prices the result under the 2 percent bar.

**Reopen condition.** A node form whose ring link pair and candidate word share one cache line so a step reads one line, the parent form of the `r140-mt-strip-fill-descent-volume` condition; a host where the ring and window loads reach DRAM; or a byte-identical insert form that removes the ring link load from the per-step chain and clears 2 percent wall on `dll100.opt.mt8` or `textreal.opt.mt8` in eight position-balanced pairs with the l19 and l13 controls inside 1 percent.

Reproduction. Base and candidate binaries are `zstdx-targets/r151-ao/target-base/release/zstdx-bench` and `target-cand/release/zstdx-bench`, with `-C debuginfo=2` builds in `target-dbg`. The wall and counter drivers are `out/wall.sh` and `out/st.sh`; `out/wall.log`, `out/st.log` and `out/s-*.csv` hold the samples, and `out/p-*.data` and `out/pd*.data` hold the perf records.
## R151 lane AQ: two fold entries for the steady level-1 pair loop

Base `43073404` carries lane M's pair-constant loop, lane W's covered-fill unroll and lane AH's extend mask. A 4 MiB `textreal` encode under callgrind reads 177,445,598 instructions total and 101,359,575 in `start_matching_fast::<false, false, 0, false, false>`. The scan's region split is 30.2 percent for the hash prefix and table update, 9.3 for the repcode prefilter, 21.3 for candidate resolution and the fold branch, and 39.2 for the emission arms. The loop reentry after an emission materializes about 13 instructions per emission, because both the emit path and the miss path converge on the loop head and spill the same state. Callgrind's branch model counts 14,021,509 branches and 824,914 misses overall (5.9 percent), 555,171 of them inside the scan.

The measured form split the steady pair loop into two fold entries while keeping one shared emission dispatch. A post-emission entry uses `pos == anchor`, so it selects `pidx = idx0 + 1` without the compare and takes the miss step from a known `miss_count == 0`. A miss-run entry uses `pos > anchor`, selects `pidx = idx0`, and loops with the general step. Both entries break to the same emission arms on `(m0 == 0) | (m1 == 0) | rep1_armed`. Probe order, table insert order, candidate set and emission order are unchanged, so the output stays byte-identical: all level 1, 3 and 9 bulk and stream frames match the base dump.

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | delta | base scan Ir | cand scan Ir | delta | base MiB/s | cand MiB/s | delta |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal.l1 (4 MiB) | 177.45M | 179.41M | +1.11% | 101.36M | 103.32M | +1.94% | 318.5 | 316.7 | -0.6% |
| text.l1 (32 MiB) | | | | | | | 367.7 | 362.0 | -1.5% |

The wall columns are six position-balanced interleaved pairs of the 32 MiB benches (`matrix --mode enc-st --level fastest --parallel 1 --budget-ms 300`). The duplicated probe prefix and repcode prefilter add about 800 instructions of code, extra spills into the shared dispatch, and one percent of instructions; the emission arms keep their earlier cost, so the split loses before branch behavior can pay it back. The candidate's branch-miss count was not recorded, so the predicted fold-branch reduction is unverified.

The remaining byte-identical surface inside this loop is thin. The 39.2 percent emission region is extend, backward extend, `rep1_chain` and the state update, all carried work. The reentry shuffle is about 2.2 percent of the encode's instructions. The fold branch already absorbs the two candidate compares, and lane AL measured that merging the two admissions further loses wall on all three shapes. A split entry duplicates more work than the shuffle it removes. **Reopen condition:** a single-entry steady loop whose reentry drops the duplicated state without duplicating the probe or rep prefilter, or hardware counters showing the fold branch below the 0.40 misses per pair that lane AL measured on textreal, which would leave a miss budget the current branch layout hides.

Reproduction. `zstdx-targets/r151-aq/base/release/zstdx-bench` is the `43073404` build, `r151-aq/cand` the two-entry build, `out/cg.base.out` and `out/cg.cand.out` the callgrind profiles of `prof enc 1 1 out/textreal4m.raw`, `out/ab6.txt` the wall pairs, and `out/parse_fast.new.rs` the candidate source.
## R151 lane AU: level-3 dfast pair-loop refactors

Base was `ad0d008f` on `jsonreal.l3`. `perf stat -x, -e instructions,cycles,branches,branch-misses,L1-dcache-load-misses` over four 32 MiB encodes read 1,764.62M instructions, 973.59M cycles, 223.34M branches, 11.78M branch misses and 62.67M L1D load misses. `perf record -e cycles:u -F 4000` attributed 81.68 percent of samples to `start_matching_dfast::<false,false,17,16,false>`, 7.84 to `encode_sequences`, 2.25 to `choose_tables_fast`, 1.69 to `write_packed_codes_dual_bmi2` and 1.07 to `build_table_body`. Annotation put 11.80 percent of cycles on the long-probe hit branch, 7.25 on the short-probe miss branch, 3.58 on the long entry load for the prepared position and 3.41 on the pair step's register copy. The compiled pair body reloads the long prime, short mask and short prime from immediates, spills `ip1`, `reach_plus` and the two table bases, and reloads the table base twice per miss step.

Four byte-identical refactors were timed in position-balanced interleaved pairs on one core, with ratios below as candidate seconds over base seconds, so a value above 1 is slower. A split the seeded and steady pair loops, hoisted the pair state and shared one probe macro. B kept A's split and compared the rep candidate through `(v0 >> 8) as u32`, reusing the loaded window word. C changed only the rep compare to `(v0 >> 8) as u32`. D started from C and moved the long entry load for the current pair from the tail to the loop head before the stores, sinking the second table lookup into the short-probe hit block.

<!-- prettier-ignore -->
| variant | cell | pairs | median | mean | range |
|---|---|---:|---:|---:|---|
| A | `jsonreal.l3` | 8 | 1.04993 | 1.05167 | 1.03939 .. 1.07034 |
| A | `textreal.l3` | 6 | 1.03008 | 1.03239 | 1.02794 .. 1.03924 |
| A | `text.l3` | 4 | 1.03822 | 1.03603 | 1.02406 .. 1.04360 |
| B | `jsonreal.l3` | 8 | 1.03794 | 1.03780 | 1.01775 .. 1.05488 |
| B | `textreal.l3` | 4 | 1.03414 | 1.03368 | 1.03003 .. 1.03640 |
| C | `jsonreal.l3` | 8 | 1.02286 | 1.02208 | 1.00604 .. 1.03354 |
| C | `textreal.l3` | 6 | 1.01059 | 1.00896 | 0.99303 .. 1.01831 |
| D | `jsonreal.l3` | 8 | 1.00307 | 1.00085 | 0.97892 .. 1.01869 |
| D | `textreal.l3` | 6 | 0.99800 | 0.99756 | 0.98014 .. 1.01113 |

A grew the dfast monomorphizations from 0x6d89..0x868a bytes to about 0x92aa..0xb859, so splitting the steady and sparse phases duplicated the loop and cost 3.0 to 5.0 percent wall. B's rep reuse recovered about 1.2 points on `jsonreal` inside that duplicated body. C shows the same reuse alone costs 2.29 percent on `jsonreal` and 1.06 on `textreal`, which rules out the shift as a free replacement for the probe load. D recovered 1.94 points on `jsonreal` and 1.23 on `textreal` over C. Its total table lookups match C's: the current-pair load moved from the tail to the head, and the second lookup moved into the hit block, so the gain came from removing one loop-carried register and its spill traffic. D still ends at parity.

Variant E is D without the rep reuse: it keeps only the entry-load rotation, sinks the upgrade lookup and leaves the original probe load. Its dfast monomorphizations are 0x6ca7..0x869c bytes, 226 bytes smaller at the hot instantiation. The paired C and D deltas predict about 1.9 percent wall improvement, but E could not be timed in this round because sibling lanes held the machine locks for the rest of the window. It is unmeasured and no code lands. No dumps were generated for an unmeasured candidate; the tree is back at `ad0d008f` with only this record.

**Verdict: no encoder code lands.** The level-3 dfast pair loop is dominated by loop-carried state pressure, not instruction count: the retry variants that add duplicated loop bodies or replace the rep load with a dependent shift lose 1.0 to 5.0 percent wall, while the one change that drops a carried table entry recovers most of that loss.

**Reopen condition.** Measure E first on an idle machine: twelve position-balanced pairs on `jsonreal.l3` must clear 2 percent and `textreal.l3`, `text.l3`, `json.l3`, `skewed.l3` and `dll100.l3` must stay within 1 percent, with both dumps byte-identical. Any wider four-position or software-pipelined pair rewrite needs the compiled hot monomorphization within 2 percent of 0x6d89 bytes and must reduce the live loop-carried vector without adding a per-pair table lookup; both were required to beat the parity bound here.

Reproduction. Base and candidate binaries and the pair driver are in `zstdx-targets/r151-au`: `bench-{base,A,B,C,D,E}`, `measure.sh`, `screen-status`, `screen2-status`, `stat-base-jsonreal.csv`, `perf-base-jsonreal.data` and `annot-base-jsonreal.txt`.
## R151 lane AV: eight-lane AVX-512 hash batches in the Fastest covered fill

Base `28749ec3` holds the pair-unrolled scalar dense fill and the clean Fastest row. `perf record` at level 1 puts the covered fill at 14.13 percent of `textreal` self samples and 21.77 percent of `text`. The `scan_census` build reads 2,434,333 sequences on `textreal` and 4,835,922 on `text`, with 5.71 and 8.25 covered inserts per sequence, 0.062 and 0.137 long fills, and short-fill spans averaging about 6.0 and 9.2 bytes. The all-sequence mean match lengths are 9.57 and 11.97 bytes.

The candidate batches the 5-byte multiply-shift hashes of eight consecutive covered positions. A 64-byte permute index builds eight overlapping windows in `zmm`, `vpmullq` multiplies by `HASH_PRIME`, `vpsrlvq` applies the runtime table shift, and eight scalar lane extracts store the packed positions into the head table in ascending order. The order preserves the scalar collision winner, and every table entry matches the scalar fill. The vector block handles `floor(span / 8)` groups of eight positions, two groups being the maximum for the `match_len <= 16` arm, and leaves the existing scalar pair loop for the tail. Dispatch uses the shared `ZSTDX_SIMD_FORCE` tier clamp and `avx512f`/`avx512dq`/`avx512bw`/`avx512vbmi` checks, resolved once in a `OnceLock`.

Both block forms are byte-identical on level 1: the seven bulk frames and 28 stream frames match `zstdx-targets/r151-base` with `dump` and `dump --stream` exit status zero and zero differing files. The source is reverted after the wall result, so no code change reaches the tree.

`perf stat` over eight level-1 encodes of `textreal` and 24 of `text`, pinned to one core under both machine locks:

<!-- prettier-ignore -->
| cell | instructions | cycles | branches | branch misses | L1 load misses |
|---|---:|---:|---:|---:|---:|
| `textreal.l1` | 11.9267G -> 12.2272G (+2.52%) | 4.2827G -> 4.5518G (+6.28%) | 1.1147G -> 1.1261G (+1.03%) | 44.263M -> 44.333M (+0.16%) | 241.49M -> 243.62M (+0.88%) |
| `text.l1` | 29.6594G -> 30.5228G (+2.91%) | 11.2723G -> 11.8693G (+5.30%) | 2.7488G -> 2.8093G (+2.20%) | 136.72M -> 136.65M (-0.06%) | 562.74M -> 563.71M (+0.17%) |

Position-balanced interleaved wall pairs on the release binaries, candidate over base elapsed time (positive speed delta is faster):

<!-- prettier-ignore -->
| cell | pairs | base median | candidate median | speed delta |
|---|---:|---:|---:|---:|
| `textreal.l1` | 12 | 0.4025 s | 0.4210 s | -4.22% |
| `text.l1` | 12 | 0.3520 s | 0.3705 s | -5.26% |
| `jsonreal.l1` | 8 | 0.1360 s | 0.1420 s | -4.18% |
| `json.l1` | 8 | 0.1815 s | 0.1865 s | -2.68% |
| `dll100.l1` | 6 | 0.3190 s | 0.3195 s | -0.16% |
| `skewed.l1` | 8 | 0.0470 s | 0.0470 s | 0.00% |
| `zeros.l1` | 6 | 0.0020 s | 0.0030 s | -20.00% |
| `text.l3` | 4 | 0.1845 s | 0.1840 s | +0.27% |
| `text.l6` | 4 | 0.2405 s | 0.2410 s | -0.00% |
| `text.l9` | 4 | 0.0355 s | 0.0325 s | +9.23% |
| `text.l13` | 4 | 0.1695 s | 0.1730 s | -3.70% |

The `zeros` and deep-level entries sit on millisecond rounding and unaffected rows: `zeros` reads 2 to 3 ms per four-iteration run, and the level-9 and level-13 cells never enter `insert_covered_fast`. The two level-1 prose cells move in the same direction as their instruction and cycle counts.

The rejected shape is a call-frame regression, not a hash-work shortfall. The scalar base function pushes and pops only `rbp` and `rbx`, four stack instructions per call. Inlining the vector batch raises the live set to `rbx`, `rbp` and `r12` through `r15` plus a 24-byte stack slot: six pushes, one `sub rsp`, one `add rsp` and six pops, ten extra instructions on every covered fill call before the span test. The dispatched block itself is 44 instructions for the first eight positions, of which the permute, multiply and shift are three; the eight qword extracts, eight stores, eight position increments and the loop branch carry the rest. On `text`, the ten extra frame instructions across 4.836M sequences account for 48.4M instructions per encode, while the observed net rise is 36.0M, so the eight-position batches recover only about 12.4M and the frame cost dominates. On `textreal` the frame adds 24.3M against an observed rise of 37.6M, with the remaining excess in the reshuffled scalar loop. An earlier `#[target_feature]` helper that kept the eight stores inside the outlined vector function read +3.95 percent cycles on `textreal` and +3.85 percent on `text`; it was dropped before the wall sweep.

**Verdict: no encoder code lands.** The measured form loses 4.2 to 5.3 percent wall on the two target cells and raises their instructions by 2.5 to 2.9 percent. Both copies of the eight-position per-fill block are refused: the inlined form raises the callee-save frame on every call, and the outlined form pays call and stack round-trip per batch. The covered fill at this span distribution has no eight-lane vector win.

**Reopen condition.** A batch form that keeps `insert_covered_fast`'s two-push frame intact and removes the per-call span, bound and feature tests on sub-eight fills, or a block-scope schedule that collects several fills before one vector hash pass so one frame serves multiple batches. A single-fill kernel needs a span distribution with most calls at two or more batches (span at least 16) and a scatter or lane repair that stores eight slots without eight scalar extracts; the current short-fill means of about 6.0 on `textreal` and 9.2 on `text` leave too many calls with one batch or less.

Reproduction. Base binary is `zstdx-targets/r151-au/bench-base`, candidate `zstdx-targets/r151-av/bench-c3`, and the final logs `zstdx-targets/r151-av/final-stat-*.csv`, `final.status`, `wall.tsv` and `run-body.sh`. The operation dump logs are `final-dump1.log` and `final-stream1.log`.
## R151 lane AW: the opt insert descent child prefetch

Base `325b581b` carries lane AS's child-pair prefetch in the search walk of `opt::Finder::get_all_matches`. The fill's `update_tree` calls `insert_bt1` through `fill_sweep`, and the strip crossing `update_tree_strip` is inlined into `run_once`. The opt rows fill with `insert_log = search_log - 1`, which is 128 compares at level 19 and 32 at level 17.

**Attribution.** `perf record -e cycles:u` and `perf record -e ls_dmnd_fills_from_sys.all:u` on the release base, one `prof enc <level> 1` pass for the single-threaded cells and one `prof enc-stream-read <level> 1 bench/big/dll100.raw 8 owned` pass for the MT cells. The table gives each symbol's share of the sampled cycles and of the sampled L1D demand fills:

| cell | `update_tree` cycles | cycle share in `get_all_matches` | `update_tree` fills | fill share in `get_all_matches` |
|---|---:|---:|---:|---:|
| `dll100.l19` ST | 7.04% | 53.52% | 11.90% | 59.59% |
| `dll100.l19` MT8 | 7.68% | 53.33% | 11.29% | 58.72% |
| `textreal.l19` ST | 1.64% | 63.97% | 1.16% | 81.03% |
| `textreal.l17` ST | 26.52% | 45.19% | 42.71% | 41.22% |
| `dll100.l17` MT8 | 30.78% | 36.89% | 41.20% | 32.14% |
| `dll100.best` MT8 | 0 | 0 | 0 | 0 |

`dll100.best` MT8 is level 13, whose DUBT finder produces no `opt::Finder` frame in the profile. On both l19 target cells the insert descent holds under 8 percent of cycles and under 12 percent of L1D demand fills, while the search walk holds 53 to 64 percent of cycles and 59 to 81 percent of fills. The insert-heavy cells are the l17 rows.

**Candidate.** `insert_bt1` reads both child slots of the current ring pair before `compare_from` and hints both child ring nodes through `ring_slot_of_entry`. The stored form is `pos + origin + POS_BIAS`, so `(entry - (origin + POS_BIAS)) & bt_mask` recovers the candidate's low ring bits, and each hint drops one subtract relative to seeking through `q - entry` and `pos - dist`. `get_all_matches` uses the same helper. The tree writes, candidate order and hint-visible state stay unchanged, and both dump ladders are byte-identical to `zstdx-targets/r151-base`.

**Measured.** Position-balanced interleaved `prof enc 19 1` under both machine locks, first position alternating per pair:

| cell | pairs | base s | cand s | ratio median | ratio mean | gain median |
|---|---:|---:|---:|---:|---:|---:|
| `dll100.l19` ST | 8 | 10.184 | 10.159 | 0.99146 | 0.99156 | +0.85% |
| `textreal.l19` ST | 4 | 8.485 | 8.359 | 0.98517 | 0.98464 | +1.48% |

The `dll100.l19` MT8 profile has the same 7.68 percent insert cycle share as the ST cell, so the eight-pair ST run carries the verdict for that row.

One `perf stat` pass per side reads:

| cell | instructions | cycles | L1D demand fills |
|---|---:|---:|---:|
| `dll100.l19` ST | 106.67G to 107.00G (+0.31%) | 54.56G to 54.35G (-0.40%) | 405.3M to 384.2M (-5.21%) |
| `textreal.l19` ST | 66.91G to 66.88G (-0.05%) | 46.00G to 44.96G (-2.27%) | 305.2M to 296.4M (-2.88%) |
| `textreal.l17` ST | 41.06G to 42.79G (+4.22%) | 26.09G to 25.14G (-3.64%) | 265.4M to 203.9M (-23.18%) |

The fill counts and instruction counts are stable columns. The cycle column is one pass per side and carries the process clock drift the position-balanced wall table cancels.

**Verdict: no encoder code lands; the tree returns to `325b581b`.** `dll100.l19` gains 0.85 percent median over eight pairs and `textreal.l19` gains 1.48 percent over four, both under the 2 percent bar. The hints do remove demand fills where the insert walk matters: `textreal.l17` reads 23.2 percent fewer L1D fills, 26.4 percent fewer CCX fills and 36.4 percent fewer DRAM fills, at 4.2 percent more instructions and 3.6 percent fewer cycles in the same pass. At l19 the insert share caps the win, and the remaining misses sit in the search walk, which AS already covers. The origin-bias hint address arithmetic alone leaves the search-dominated `textreal.l19` cell half a point under the bar.

**Reopen condition.** A byte-identical insert form that removes the ring link load from the per-step chain, such as a node layout that puts the link pair and the candidate window word in one cache line, or a round whose target is the l17 opt cells, where the insert descent holds 26 to 31 percent of cycles and 41 to 43 percent of fills. Another hint placement inside the l19 insert walk has no remaining headroom: both children are already requested one step ahead, and the target's insert share bounds the possible wall gain.

Reproduction. Base and candidate release binaries are `zstdx-targets/r151-aw/base-target/release/zstdx-bench` and `cand-target/release/zstdx-bench`, the candidate diff is `zstdx-targets/r151-aw/cand.patch`, and the drivers are `prof.sh`, `fillprof.sh`, `diag.sh`, `dump.sh` and `tests.sh` with logs and `rep-*`/`frep-*` under `zstdx-targets/r151-aw/out/`.
## R151 lane AY: measured level-3 dfast entry rotation (variant E)

Base `2534da08` carries lane AU's record and lane AS's opt prefetch. This pass times AU's variant E on that head. E reads the current pair's long-hash entry at the loop head, ahead of the two head stores, and moves the next-position long-hash read into the short-probe hit block. The loop-carried `entry_l0` and its tail update disappear. The entry sequence is unchanged: the head read of the next iteration still follows the current iteration's stores, so every read returns the value the removed tail read returned.

**Output.** Bulk levels 1, 3, 9 and 13 over the seven corpus shapes (28 frames) and stream levels 1 and 3 with four workers (56 frames) are byte-identical to `zstdx-targets/r151-base`.

**Wall.** Position-balanced interleaved `prof enc <level> <iters>` A/B of the two release binaries on core 16 under both machine locks, with the base and candidate order swapped every pair. The ratio is candidate seconds over base seconds, so a value below 1 favors E.

<!-- prettier-ignore -->
| cell | iters | pairs | median | mean | range |
|---|---:|---:|---:|---:|---|
| `jsonreal.l3` | 8 | 12 | 0.99391 | 0.99676 | 0.98485 .. 1.01238 |
| `textreal.l3` | 4 | 8 | 0.99195 | 0.99221 | 0.98397 .. 0.99798 |
| `text.l3` | 4 | 8 | 1.00407 | 0.99845 | 0.97305 .. 1.01667 |
| `json.l3` | 4 | 8 | 0.98264 | 0.98108 | 0.96907 .. 1.00353 |
| `skewed.l3` | 2 | 8 | 1.00182 | 1.00543 | 0.98936 .. 1.03597 |
| `dll100.l3` | 2 | 6 | 0.99157 | 0.99083 | 0.97150 .. 1.00243 |
| `jsonreal.l1` | 4 | 6 | 1.00373 | 1.00373 | 0.99265 .. 1.01481 |
| `jsonreal.l6` | 2 | 6 | 1.00000 | 1.00078 | 0.99533 .. 1.00469 |
| `jsonreal.l9` | 2 | 6 | 0.99052 | 0.99180 | 0.98106 .. 1.00000 |
| `jsonreal.l13` | 1 | 4 | 1.00380 | 1.00237 | 0.97393 .. 1.02795 |

E gains 0.61 percent median on `jsonreal.l3` and 0.80 percent on `textreal.l3`. Every control row stays inside 1 percent of parity, with `json.l3` the largest gain at 1.74 percent. The `jsonreal.l3` mean gain is 0.32 percent, and `text.l3` and `skewed.l3` sit on parity.

**Counters.** Interleaved `perf stat -x` medians of three pairs, eight encodes per sample on `jsonreal` and four on `textreal`:

<!-- prettier-ignore -->
| cell | instructions | cycles | branches | branch misses |
|---|---:|---:|---:|---:|
| `jsonreal.l3` base | 3,470.8M | 1,827.2M | 432.7M | 22.05M |
| `jsonreal.l3` E | 3,441.7M (-0.84%) | 1,820.8M (-0.35%) | 439.0M (+1.46%) | 21.94M (-0.53%) |
| `textreal.l3` base | 5,573.1M | 2,753.4M | 683.8M | 24.15M |
| `textreal.l3` E | 5,517.8M (-0.99%) | 2,737.7M (-0.57%) | 697.1M (+1.94%) | 23.86M (-1.16%) |

The hot monomorphization `start_matching_dfast::<false,false,17,16,false>` shrinks from 0x6d89 to 0x6ca7 bytes and its static conditional-branch count rises from 659 to 661. Retired instructions fall by 0.84 and 0.99 percent, which prices the removed tail read and the dropped loop-carried value. Executed branches rise 1.46 and 1.94 percent, so the cycle gain stays near half a percent and matches the wall measurement. The 1.9 percent estimate from the paired C and D deltas did not hold: D's recovery over C came from the same loop-carried reduction that E already contains.

**Verdict: no encoder code lands; the tree stays at `2534da08`.** The rotation is a real 0.5 to 0.6 percent gain on the level-3 dfast row, below the 1.5 percent level that would justify another rewrite on top of it.

**Reopen condition.** A level-3 dfast change on a different axis: it must clear 2 percent median wall on `jsonreal.l3` with the mean in the same direction over at least twelve position-balanced pairs, keep `textreal.l3`, `text.l3`, `json.l3`, `skewed.l3`, `dll100.l3` and the `jsonreal` levels 1, 6, 9 and 13 inside 1 percent, and keep both dumps byte-identical. The entry rotation alone leaves about 1.4 percent to find, and any further candidate that leans on the same loop-carried entry can start from variant E here.

Reproduction. `zstdx-targets/r151-ay/` holds `parse_dfast_base.rs`, `parse_dfast_E.rs`, the release binaries `bench-base` and `bench-E`, the pair driver `measure.sh`, and the logs `run1.out`, `stat2.out` and `gate.log`.

### The Best tier's long-compare volume and the certified-equality reuse form (R152)

Recorded 2026-12-16 (R152). The [step census and certified-equality probe](../perf/matchers.md#the-best-tiers-compare-volume-by-descent-step-and-the-certified-equality-probe-r152) split the Best tier's compare volume by descent step, attributed its wall share, and built one structural reuse form. This pass lands no encoder code; the form is byte-identical and refused below the round's 2 percent wall bar.

**The recorded state was pre-cap.** The lane's target numbers (`dll100.best` x1.079 bulk-st, x1.56 stream-mt8, `textreal.l13` x1.285) predate the R146 sort-age cap and the R151 byte-zero compare. At base `c7c2036c` one `matrix --mode enc-st --level best` pass reads `dll100.best` x0.992 ±0.028 (n=2), `textreal.best` x1.062 ±0.008 (n=2), `jsonreal.best` x0.943, `text.best` x1.090 and `json.best` x0.422. The compare volume the census names is still the sort's (63 to 98 percent of each cell's compare bytes are in the >64 B band of `insert_dubt1`), but the wall that volume costs has moved: on `dll100` the long band runs through `count_from_long`'s AVX-512 kernel at 64 B per step for 4.0 percent of the cell's cycles, and `textreal`, the largest remaining ST deficit, holds only 2.8 percent of its compare bytes in the long band and none of its deficit in compare length.

**(a) A subtree prefix bound carried down the walk has no volume under it.** The sound bound for a compare at a descent node is `min(resolved LCP of both interval endpoints)`, libzstd's `commonLengthSmaller`/`commonLengthLarger` carry, which R151 removed and measured as a loss. A stored per-node subtree prefix would be the stronger form, and the measured ceiling on the bound's own field refutes it: the maximum bytes any prefix-carrying bound could skip, taken with the unsound running maximum of the descent's earlier steps as the bound, is 1.09 GB of `dll100`'s 8.95 GB (12.1 percent) and 1.24 GB of `jsonreal`'s 4.22 GB (29.4 percent). On `textreal` the same ceiling reads 75 percent only because it shaves bytes off 8-byte compares that the two-word prime already resolves without touching them; its long-band bytes are 30.9 MB. The stored state itself is closed twice over: R141 priced a `u32` per ring position for the subtree field at 1.09 and 1.98 percent of the two cells' read path for a prune that removes 5.5M of 145.5M count calls, and R140's key8 and pad16 forms measured +16.9 and +15.4 percent of the wall for the wider ring; the window's most repetitive runs verify the same equality at one fixed distance and mismatch point, which is what the certificate below reuses, and no bound a path carries reaches them.

**(b) The certified-equality reuse form clears the byte axis and misses the wall bar.** A compare that resolves `(curr, curr - d)` at `ml` proves the equality at that distance over `[curr, curr + ml)`, and on a mismatch it resolves the order byte there. In repetitive content the chain-predecessor distance repeats across consecutive positions and the mismatch sits on the same absolute byte, so one `(d, p, t, order)` entry answers every later pair at the same `d` with `curr` in `[p, t)`. Eight direct-mapped slots live in `DubtFinder` (per block, zero ring bytes, no pooled state), the probe runs only after the two-word prime matched, and the frames stay byte-identical. Measured at L13 on the build `r152-cert.patch`: the form hits 358,488 of 12.53M probes on `dll100` for 5.61 GB of skipped compare bytes (62.7 percent), 930,759 of 14.41M on `jsonreal` for 1.64 GB (38.9 percent), 97,659 on `textreal` for 9.8 MB, 53,238 on `text` for 6.4 MB, and none at all on `json` (10.75M probes). Eight-pair position-balanced interleaved A/B of `prof enc 13 1` reads `dll100` 0.9858 median (mean 0.9831, all eight pairs inside 0.958 to 1.005), `jsonreal` 0.9913, `textreal` 1.0208, `text` 1.0303 and `json` 1.0159 against an A/A control of 1.0016, 0.9883, 0.9968 and 1.0000. `json`'s regression is the probe itself: 10.75M probes at ~8 instructions with no certificate to hit. `dll100`'s gain is bounded by the kernel share it skips: 5.61 GB at the AVX-512 kernel's ~0.03 cycles per byte is about 0.2G cycles of its 14.5G.

**Verdict: refused, no code lands.** A compare-volume form cannot move `textreal`, whose 5.17 descent steps per search at 8.0 B per compare put its deficit in the walk's per-step volume and ring latency (the `tree-row-descent-codegen` class), and it cannot move `dll100` past 2 percent while the AVX-512 kernel serves the long band at one 64 B step per compare. A gated probe would recover the controls' regressions (skip the probe in blocks that never recorded a certificate) and leave `dll100` at its 1.4 percent, still under the bar. **Reopen condition:** a cell whose compare kernel share exceeds its walk share, meaning a host without the 32/64 B vector tier where the scalar loop serves the tail, or an operator-accepted landing of the certificate form as a `jsonreal`-class lever on its own (it reads 0.9913 median, inside the session's spread). The patch is `zstdx-targets/r152-dubt/r152-cert.patch` (with `r152-cert-base.patch` against base `c7c2036c`) beside `out/bench-cert` and `out/ab2.log`; the step-share census landed in the `scan_census` module so the next lane reads the split without a probe build.

Reproduction. Census build `zstdx-targets/r152-dubt/census3/` from the tree's `scan_census` feature, `prof enc 13 1` per payload; certificate census build `census2/` from `r152-cert-census.patch`; A/B and A/A drivers and logs in `zstdx-targets/r152-dubt/out/`; `perf` captures in `zstdx-targets/r152-dubt/prof/`.

## R152 lane 3: dfast probe admission select forms

The R152 lane 3 attribution (perf page, 'The dfast long probe's selectAddr admission') reads 32 MiB level-3 `perf stat` events showing the `jsonreal` deficit is branch misses: base 9.81M misses against a libzstd 1.6.0 `-O2 -g` harness at 6.12M with base carrying 3.5 percent fewer instructions, while `textreal` is closer (20.98M against 18.82M). The landed form applies libzstd's `selectAddr` admission to the long probe only. Two wider or unprepared hostings were measured and refused.

**All-probe selectAddr.** Extending the branchless select to the short and short-upgrade probes as well, with the window bar moved into each hit path, stays byte-identical on the quick bulk levels 1, 3 and 4 and stream levels 1 and 3 gates. `perf stat -e cycles,instructions,branches,branch-misses` over four encodes: `textreal` 5,453.5M -> 5,611.5M instructions (+2.90 percent), 655.2M -> 563.1M branches (-14.06), 20.90M -> 19.25M misses (-7.90), 2.505G -> 2.612G cycles (+4.29); `jsonreal` 1,689.2M -> 1,770.2M instructions (+4.80), 205.3M -> 180.2M branches (-12.23), 9.80M -> 5.84M misses (-40.39), 836.2M -> 777.2M cycles (-7.05). Four-pair position-balanced wall: `textreal.l3` 0.4950 -> 0.5090 s (ratio 1.02423, -2.37 percent), `jsonreal.l3` 0.1650 -> 0.1525 s (ratio 0.91816, +8.91 percent). The `jsonreal` gain is larger, but the `textreal` loss exceeds the 1 percent control and the round's gate, and the added admission work across the higher-density text pair loop is real; the long-only form lands at `jsonreal.l3` +8.55 and `textreal.l3` +1.22 percent over eight pairs. Patch: `zstdx-targets/r152-dfast/patches/sel8-full-select.patch`; binary: `zstdx-targets/r152-dfast/out/bench-sel8`.

**Rust-only select without asm scheduling.** Writing the same select in plain Rust with `if word == v0 && valid` let LLVM fold the admission check back ahead of the word compare (the `if valid { win + idx } else { dummy }` select and the short-circuit condition), and the pointer select cost spilled the loop: `start_matching_dfast::<false,false,17,16,false>` grew from 0x6d89 to 0x714c bytes, four-encode instructions rose 5,453.5M -> 5,711.1M on `textreal` (+4.72 percent) and 1,689.2M -> 1,781.3M on `jsonreal` (+5.45), `jsonreal` branch misses rose 9.78M -> 10.12M (+3.49), and the wall read `textreal` 1.03236 (-3.13 percent) and `jsonreal` 1.03416 (-3.30 percent). The landed helpers pin the compare/cmov select and the candidate load in inline asm so LLVM keeps the one-branch word-compare shape. Binary: `zstdx-targets/r152-dfast/out/bench-sel`.

**Reopen condition.** A selectAddr or equivalent branchless admission applied to the short probe needs to remove its bound branches without raising the text pair-loop instructions; the measured form added 2.9 percent instructions on `textreal` and lost 2.4 percent wall. The long-only form's reopen is a short-probe form that cuts branch misses on the high-pair-count text cell at zero instruction growth.

## R152 lane 4: the opt insert descent prefetch on l17 (R151 AW reopen)

Base `142b6709` carries lane X's two-word compare and lane AS's search-walk child prefetch, whose `ring_slot_of` derived each hint address from `q - entry` and `pos - dist` per child. The R151 AW reopen asked for the insert descent's both-child prefetch on the l17 cells with the cheapest origin-offset ring index and a position-balanced wall A/B. The selected form replaces the helper with `ring_slot_of_entry(entry, origin_bias, bt_mask) = 2 * ((entry - (origin + POS_BIAS)) & bt_mask)`, hoists the origin bias once per call and in the fill loop, and adds the `insert_bt1` pair load plus both child hints before `compare_from`; both entries stay live into the ordering arms so the selected child resolves without a second ring load. An alternative form let the loaded pair die after the hints and reloaded the selected child in the arms; it cut `textreal.l17` instructions a further 0.85 percent without moving fills, and its single-pass cycles and four-pair wall probe read no better, so it was dropped before the cell A/B. Both forms are hint-only and change no tree write, candidate order or output byte.

**Counters.** One `perf stat -x, -e instructions,cycles,branches,branch-misses,ls_dmnd_fills_from_sys.all` pass per side on core 16 under the exclusive machine lock. The instruction and L1D-fill columns are stable; the cycle column carries run-to-run drift (two `textreal.l17` candidate passes read 26.13G and 30.50G against the base's 29.07G), so the wall table below is the verdict.

<!-- prettier-ignore -->
| cell | instructions | cycles | branch misses | L1D demand fills |
|---|---:|---:|---:|---:|
| `textreal.l17` base | 41.53G | 29.07G | 294.65M | 285.0M |
| `textreal.l17` cand | 42.80G (+3.08%) | 26.13G / 30.50G | 282.95M (-3.97%) | 200.6M (-29.62%) |
| `dll100.l17` ST base | 59.65G | 35.42G | 367.79M | 295.9M |
| `dll100.l17` ST cand | 62.43G (+4.66%) | 33.03G | 367.63M (-0.05%) | 231.9M (-21.64%) |
| `dll100.l17` MT8 base | 59.96G | 33.84G | 375.54M | 298.0M |
| `dll100.l17` MT8 cand | 62.94G (+4.98%) | 33.66G | 379.43M (+1.04%) | 249.1M (-16.38%) |
| `textreal.l19` base | 66.87G | 49.48G | 463.91M | 308.2M |
| `textreal.l19` cand | 66.92G (+0.07%) | 49.21G | 465.61M (+0.37%) | 300.6M (-2.44%) |

**Wall.** Position-balanced interleaved release-build A/B on core 16 under the exclusive machine lock, with base and candidate order alternating per pair and each cell's pair run under one lock hold. Single-threaded cells use `prof enc <level> 1` and its millisecond timer; the MT8 cell uses `prof enc-stream-read 17 1 bench/big/dll100.raw 8 owned` and external millisecond wall around the process, with startup-only `iters=0` passes reading 114-116 ms base and 110-115 ms candidate. Ratio is candidate seconds over base seconds, below one favoring the candidate.

<!-- prettier-ignore -->
| cell | pairs | base median | cand median | ratio median | ratio mean | gain median / mean | pair range |
|---|---:|---:|---:|---:|---:|---:|---:|
| `textreal.l17` ST | 12 | 4.9605 s | 4.8625 s | 0.99146 | 0.98969 | +0.85% / +1.03% | 0.9329 .. 1.0229 |
| `dll100.l17` ST | 12 | 6.1230 s | 6.0885 s | 0.99762 | 0.99767 | +0.24% / +0.23% | 0.9861 .. 1.0098 |
| `dll100.l17` MT8 | 12 | 6608.5 ms | 6542.5 ms | 0.99832 | 0.99918 | +0.17% / +0.08% | 0.9320 .. 1.0468 |
| `textreal.l19` ST (control) | 8 | 8.6710 s | 8.6925 s | 0.99558 | 0.99571 | +0.44% / +0.43% | 0.9782 .. 1.0158 |
| `dll100.l19` ST (control) | 8 | 10.0355 s | 10.0750 s | 1.00194 | 1.00160 | -0.19% / -0.16% | 0.9931 .. 1.0115 |
| `textreal.l13` ST (control) | 8 | 2.2080 s | 2.2235 s | 1.00099 | 1.00608 | -0.10% / -0.61% | 0.9646 .. 1.0827 |
| `dll100.l13` ST (control) | 8 | 2.6660 s | 2.6730 s | 1.00132 | 1.00148 | -0.13% / -0.15% | 0.9872 .. 1.0180 |

The l17 targets read 0.17 to 0.85 percent median (means +0.08 to +1.03 percent) at the paired statistic, below the 2 percent bar, and every l19 and l13 control stays inside 1 percent. The fills cut 29.62 percent on `textreal.l17`, 21.64 percent on `dll100.l17` ST and 16.38 percent on `dll100.l17` MT8, while the instruction price is +3.08 to +4.98 percent and the wall conversion stays near 1 percent. The hint arithmetic is already minimal: the origin bias is hoisted, the mask runs in 32 bits, and the ring index folds into the prefetch addressing's scale-8 operand, leaving one subtract and one mask per child plus the hint and the pair load. Dropping the retained pair cut the instruction cost to +2.21 percent on `textreal.l17` at the same fills; its four-pair wall probe and single-pass cycles read no better.

**Verdict: no encoder code lands; the tree stays at `142b6709`.** The R151 AW reopen premise that the l17 cells' 26 to 31 percent insert cycle share would convert the 21 to 30 percent fill cut into a 2 percent wall gain is falsified by the twelve-pair cell A/B: every l17 target cell lands at 0.1 to 1.0 percent with the l19 and l13 controls inside 1 percent. Output stays byte-identical: `dump --all-levels` over the 98-frame bulk ladder and `dump --stream --all-levels --workers 4` over the 392-frame stream ladder both diff empty against the lane baseline. The candidate is `zstdx-targets/r152-opt/r152-opt-insert-l17-prefetch.patch` with binaries `base-target/zstdx-bench` and `v1-target/zstdx-bench`, the dead-hint reload variant `patches/vb.patch`, and the logs and CSV counters under `zstdx-targets/r152-opt/{out,log}`.

**Reopen condition.** The l17 insert prefetch family stays closed at this geometry: the per-child hint address is at its origin-offset minimum and the fill cut does not convert into wall. Reopening needs a byte-identical insert form that removes the ring link load from the per-step chain (the R151 AW node-layout condition, link pair and window word sharing one line) or a l17 form that cuts cycles without the +3 to +5 percent instruction price the two child hints add; another hint placement or address spelling has no room left, and no fill-count cut in this walk reaches a 2 percent l17 wall bar.

## R152 lane 10: the row band's per-probe forms refused

Recorded 2026-12-16 (R152). The [row family's R152 re-attribution](../perf/matchers.md#the-row-familys-level-6-and-level-9-wall-at-r152-r152-lane-10) re-measured the two prose row cells at base `e549415d` and priced seven forms against the packed 4-byte row. No encoder code lands.

**The state.** At this base the bulk-ST row cells against the harness's bundled libzstd 1.6.0 read `textreal.l6` x1.062, `textreal.l9` x1.056 and `text.l6` x1.035, with `json`, `jsonreal` and `dll100` ahead on both levels and `text.l9` the W26 artifact at x0.651. The cell is still the row body: 4,754.4M instructions, 1,660.5M cycles, 17.39M branch misses and 204.6M frontend-stalled cycles per `textreal.l6` encode, with 8.76M searches at 4.87 candidates each and 31.2M covered-fill inserts; level 9 doubles the candidates to 10.05 per search over 11.01M searches. In `start_matching_row`'s cycle profile the search's two copies hold 44 percent of the function (phase 1 14.3, phase-2 loops 14.0 with their hit branches 8.9, extends 10.2, mask/setup 5.4), the covered fill 17.7 and the lazy walk, price gate and emit prep the rest.

**The forms, all exact by construction and refused on the counters or the wall.**

- **The u16/u32 mask rotate** replaces the shift-or-mask pair with one `rorw`/`rord` per search. It is byte-identical on the rows-5-8 bulk dump, reads -0.31 and -0.68 percent instructions and cycles at level 6 and -0.11 and -1.63 at level 9, and is flat-to-worse on wall: eight pairs of `prof enc 1` read -0.12 percent mean at level 6 and +1.01 mean / +0.55 median at level 9, and six `matrix --mode enc-st` pairs read x medians 1.066 against 1.070 at level 6 and 1.067 against 1.061 at level 9. The rotation sat off the critical chain.
- **The branchless probe-0 bitmask** forms the initial beat checks into a `u64` and verifies the set bits. It reads +14.51 percent instructions and +14.12 percent cycles at level 6 (+22.19 / +17.01 at level 9) with branch misses flat at 35.00M against 34.79M: the mask loop and the set-bit loop add two variable-trip exits where one hit branch left, and LLVM's variable-shift mask loop costs about twelve instructions per candidate against six.
- **The backward candidate-slot index** makes the remaining budget the write slot so the collection loop carries no cursor. LLVM materialises the post-loop `remaining == 0` value with a `mov $0x0` inside the loop, cancelling the removed `inc`, and the reversed slice costs the rest: +1.96 percent instructions and +1.49 cycles at level 6, +1.16 and +2.23 at level 9.
- **The unconditional extend with a select best update** drops the beat check and the carried probe. LLVM kept a `ja` on `ml > best_len` to guard the block-end break, so the mispredicting branch survived and every candidate paid an extend: +8.17 percent instructions and +4.82 cycles at level 6, +17.50 and +7.48 at level 9, branch misses +2.9 percent on both.
- **The phase-2 end sentinel** writes the searched position into slot `n`, whose word always equals the carried probe word, so the miss path shrinks to load, advance, compare, branch in the disassembly (4 instructions against 6) and the trip-count branch disappears. The register re-roll around it costs more than the loop saves: +1.82 percent instructions and +0.90 cycles at level 6, -0.49 and -0.07 at level 9 with branch misses +2.62 percent. This is the same placement class the R146 l9search record established for the collection loop.
- **The rep-probe candidate prefetch** issues the probe's random window line under the row search: +1.19 percent instructions and -0.75 cycles at level 6, +0.78 and -0.79 at level 9, wall flat-to-worse. `rep[0]`'s candidate line is usually already hot.
- **The tag-carrying pos32 entry** is the R146 packing-floor record's f1 form on the R151 T admission base. It is **not byte-identical**: 16 of the 112 rows-5-8 bulk frames differ (`textreal.l6` 11,001,818 to 11,016,566 B, `text.l6` +13,397 B, `jsonreal.l6` +31,765 B, `json.l6` -5,368 B), first difference at compressed byte 5,545,845 of `textreal.l6`. The stock masked distance wraps an entry that sits ahead of the search position modulo 2^24 into a small `t` and admits it as its in-period phantom candidate; the tag-cancelling subtraction leaves that case as a borrow above `reach` and rejects it. The R146 record priced the form on instructions and never ran the dump gate; its "It is exact ... the same unsigned compare rejects it" claim is false for the wrap case, which is byte-load-bearing.

**Verdict: no encoder code lands; the tree stays at `e549415d`.** Every byte-identical form either adds instructions/cycles or lands inside the wall noise, and the two largest remaining shares are the covered fill (17.7 percent of the level-6 cell, whose instruction cuts the R151 AE/AI records already measured as non-converting) and the phase-2 beat-check and loop-exit branches, whose mispredicts cannot be removed without adding an equivalent variable-trip exit or paying an unconditional extend per candidate. **Reopen condition:** a byte-identical form that removes the phase-2 beat-check branch's mispredict without adding a variable-trip branch of its own (for example a fixed-trip verify whose padding costs less than the branch), a phase-1 form that cuts per-collected-candidate instructions at the current packed entry without a `mov $0x0`-class materialisation or variable-shift mask loop (the R146 floor stands and the f1 family now also fails on bytes), or a placement-stable way to shrink the phase-2 loop control that survives the register re-roll the end-sentinel form paid. The reopen is priced on `textreal.l6` and `textreal.l9` with `prof enc` interleaved pairs and the rows-5-8 bulk and stream dump gates.

The candidate patches are `zstdx-targets/r152-row/variants/r152-row-{rotate,branchless-probe0,end-sentinel,rep-prefetch,tag-carry-f1}.patch` (all apply to base `e549415d`) beside `zstdx-bench-base`, `zstdx-bench-cand` (rotate) and `zstdx-bench-f1`, with the profile outputs in `out/` and `cg/`.

## R152 lane 11: the Fastest row's post-R151 fill and fold forms

Recorded 2026-12-16 (R152). The post-R151 [cell split](../perf/matchers.md#the-fastest-rows-post-r151-cell-split-r152-lane-11) pins the prose cells at base `5138c3c2`: `textreal.fastest` 1,461.8M Ir (spine 55.5 percent, fill 13.5 percent, 6.47M mispredicts of which 4.44M spine and 1.62M fill) and `text.fastest` 1,222.3M (spine 53.9 percent, fill 18.6 percent, 6.53M mispredicts of which 3.97M spine and 2.34M fill). Two byte-identical forms were built and refused; no encoder code lands.

**(a) Exact-span straight-line dense fill.** The dense 1..=16 arm was replaced by a straight-line table over the actual clamped span, with the window slice and packed-position base hoisted so each covered slot lowered to a displaced hash load, mask, multiply, shift, position add and store (6 instructions per slot against the rolled pair loop's 7.5). `text` callgrind reads 1,189.4M Ir against 1,222.3M (-2.69 percent), the fill 194.6M against 227.5M (-14.5 percent), branches 90.40M against 96.92M (-6.72 percent) and simulated mispredicts 6.27M against 6.53M (-4.0 percent). The hardware does not follow: `perf stat` over four `prof enc 1 4` encodes reads 4,855.8M instructions against 4,985.7M (-2.60 percent), 441.6M branches against 468.2M (-5.67 percent), branch misses 23.53M against 23.94M (-1.69 percent) and cycles 2.040G against 1.959G (+4.12 percent). Position-balanced interleaved `prof enc 1 4` over eight pairs a side reads `text.l1` 365.1 to 350.5 MiB/s (mean -4.00 percent, median -3.84, range -4.89..-3.29) and `textreal.l1` 318.8 to 310.5 (mean -2.59, median -2.66, -3.74..-1.26). The mechanism is the per-call dispatch: the match introduces 2.09M indirect jumps with 1.79M callgrind mispredicts (85 percent, and a higher pipeline penalty than the loop exit it replaces) and grows the outlined fill from 0.42 to 3.6 KiB, so the instruction cut loses on cycles. The frames stay byte-identical (`xor` 9,329,932 on `text` and 13,561,072 on `textreal`).

**(b) Deferred second-position resolve.** The first-position hash probe was moved ahead of the second position's candidate resolve, so an `m0 == 0` pair emits and restarts without computing `cand1`/`m1` (31 percent of pairs on `textreal`, 45 percent on `text`). Callgrind on `text` reads 1,203.5M Ir against 1,222.3M (-1.54 percent), the spine 640.2M against 659.0M (-2.86 percent), branches 93.15M against 96.92M (-3.89 percent) and mispredicts 6.60M against 6.53M (+1.1 percent); on `textreal` it reads 1,445.0M against 1,461.8M (-1.15 percent), the spine 794.5M against 811.2M (-2.07 percent), branches 109.54M against 114.24M (-4.12 percent) and mispredicts 6.68M against 6.47M (+3.4 percent). One `perf stat` pass over four `text` encodes reads 4,914.96M instructions (-1.42 percent), 453.99M branches (-3.03 percent), 24.04M branch misses (+0.42 percent) and 1.953G cycles (-0.32 percent; the wall verdict below is the paired reading). Position-balanced interleaved `prof enc 1 4` over eight pairs a side in two sessions reads `text.l1` 368.5 to 360.9 (-2.06 mean, -2.43 median, -3.23..0.00) then 367.6 to 362.4 (-1.43 mean, -1.36 median), and `textreal.l1` 322.0 to 315.1 (-2.13 mean, -2.02 median, -3.41..-0.94) then 320.5 to 315.6 (-1.52 mean, -1.41 median). The wall loses despite the instruction cut because the second candidate's load now issues behind the `m0` branch; on every `m0 != 0` pair the second position's L2 hit and mask chain extend the serial admission path, the same latency class R146's fold-hoist refusal measured from the other side. Frames stay byte-identical.

**Verdict: refused, no encoder code lands.** Both forms are byte-identical and both lose wall on the target cells: the exact-span fill pays its per-call indirect dispatch and 3.6 KiB footprint, and the deferred resolve serializes the second candidate behind the first admission. The remaining byte-identical surface this split names is the fold's resolve chain (the two serial cmovs per candidate before the candidate load) and the fill's per-call fixed cost; neither has a measured form under the 2 percent wall bar.

**Reopen condition.** A covered-fill form that cuts the fill's slot cost without a per-call branch or indirect dispatch and keeps the outlined body near its current 0.42 KiB footprint, e.g. a store schedule or hash recomputation that holds the table state and leaves the dense loop's 15 instructions at or below 13; or a spine form that shortens the `resolve` critical path (combining the two range checks into one selection or removing a spill from the pair head) while holding the current register allocation and the measure/no-defer admission order, with `m1` staying overlapped ahead of the `m0` branch. Any landing needs at least 8 position-balanced pairs at >=2 percent wall on `textreal.fastest` or `text.fastest` bulk-st, with l3/l6/l9/l13 controls inside 1 percent and byte-identical dumps. Artifacts: patches `zstdx-targets/r152-fast/patches/exact-span-fill.patch` and `deferred-m1.patch`, binaries `zstdx-bench-exactspan` and `zstdx-bench-deferm1`, baseline `base-zstdx-bench`, callgrind and perf captures under `zstdx-targets/r152-fast/out/`, and the pre-edit bulk/stream dump baselines under `zstdx-targets/r152-fast/base-dump*`.

## R152 lane 19: the Fastest row's post-R151 resolve and covered-fill call forms

Recorded 2026-12-16 (R152). This lane continued the R152 lane 11 reopen on base `e7965946`: the Fastest row's prose cells at `prof enc 1` (`textreal.l1` and `text.l1`), the folded pair loop's resolve chain and the covered fill's per-call fixed cost. Three byte-identical forms were built and refused; no encoder code lands.

**Base readings.** Callgrind on the 1 MiB `textreal` slice (`prof enc 1 1`) reads 44,647,040 Ir, 3,850,678 branches and 219,162 mispredicts; the outlined `insert_covered_fast` including its inlined hash helpers is 6,314,773 Ir (14.1 percent of the slice). Median `perf stat` over three interleaved `prof enc 1 4` passes reads `textreal` 2,221,779,993 cycles, 5,965,794,970 instructions, 554,500,870 branches and 22,801,900 branch misses, and `text` 1,924,625,291 cycles, 4,982,402,032 instructions, 467,436,827 branches and 23,826,598 branch misses.

**(a) Covered fill carrying the packed position as the window index.** The dense and strided loops carried the packed position and a window index cursor, so the tail rebuilt its window index from `win_base` after its `movabs`/`imul` chain and the outlined body saved `rbp`/`rbx`. The form carries the packed value `q = abs + 1` alongside the window pointer: the dense loop stores `q` and `q + 1` directly, the strided loop stores its two packed values directly, and the tail writes `end` (`pack_pos(end - 1)`) through a borrow-selected tail pointer. The dense loop keeps 15 instructions per pair and the strided loop drops from 18 to 15; the body drops both callee-saved push/pop pairs and shrinks from 0.42 to 0.34 KiB with no per-call dispatch, while keeping the same insert positions, order and newest-wins state. The 98-frame bulk ladder and 392-frame stream grid (`--workers 4`) diff empty against the baseline dumps. On the 1 MiB slice the fill reads 5,446,003 Ir against 6,314,773 (-13.8 percent), the cell 43,778,381 against 44,647,040 (-1.95 percent), branches 3,845,252 against 3,850,678 and mispredicts 219,088 against 219,162. Median `perf stat` reads `textreal` 2,183,716,234 cycles (-1.7 percent), 5,847,261,940 instructions (-2.0 percent), 551,836,485 branches (-0.5 percent) and 22,819,145 branch misses (+0.1 percent); `text` 1,918,461,873 cycles (-0.3 percent), 4,877,052,091 instructions (-2.1 percent), 459,027,277 branches (-1.8 percent) and 23,857,538 branch misses (+0.1 percent). Position-balanced interleaved wall `prof enc 1 16` over eight pairs a side reads `textreal.l1` 321.8 to 326.1 MiB/s (+1.37 mean, +1.09 median, -0.62..+3.75) and `text.l1` 371.6 to 373.8 (+0.57 mean, +0.67 median, 0.00..+0.81); `prof enc 1 4` over sixteen pairs reads `textreal.l1` +1.27 mean / +0.62 median (one 271 MiB/s base outlier, -2.20..+18.45) and `text.l1` +0.55 mean / +0.41 median (-0.27..+1.65). The fill cut converts at roughly half the cell's 0.4 percent wall-per-percent-Ir exchange (13.8 percent of fill, 2.0 percent of the cell, buys 0.6 to 1.1 percent wall), and the pair loop's 15 instructions per two inserts remain the hash/store floor; the form is refused on the 2 percent bar. Four-pair single-encode controls (`prof enc <level> 1`) read `textreal.l3` -0.77 mean / -0.58 median, `l6` -0.23 / 0.00, `l9` +1.08 / +1.43 and `l13` +2.24 / +4.17 percent; those cells do not call the fast fill and their integer-MiB/s readings quantize at 0.16 to 2.8 s per encode, so they are not gate evidence either way.

**(b) Distance-form resolve.** Replacing the entry-domain closure with `dist = pos + 1 - entry` and `reach = min(idx, max_window)` removes the second chained cmov from the candidate's path (one range compare and cmov per position) and the `lo` constant load. The 1 MiB slice reads 45,027,580 Ir (+0.85 percent against base), 3,850,681 branches and 219,393 mispredicts; one four-encode `perf stat` pass on `textreal` reads 6,019,624,784 instructions against 5,990,884,375 (+0.48 percent), 563,481,865 branches (+0.57 percent), 22,845,522 branch misses (-2.6 percent) and 2,271,734,055 cycles (-0.09 percent), and the single-pass wall reads 311 against 316 MiB/s. The `min` and candidate subtraction add instructions without shortening the measured cycles; refused before a wall session.

**(c) Split admission control flow.** With the fill form above in place, the outer `(m0 == 0) | (m1 == 0)` wrapper and its `!rep1_armed` else-break were removed so the loop tests `m0 == 0`, then `rep1_armed`, then `m1 == 0`, falling through to the miss path when all are false. The rewrite is byte-identical by construction (same emission order and fallthrough; no fresh dump gate was spent after the counter sign). On the 1 MiB slice it reads 43,366,415 Ir (-0.94 percent against the fill form, -2.87 percent against base), 3,750,620 branches (-2.46 percent against fill) but 222,087 callgrind mispredicts (+1.4 percent against fill). Median `perf stat` reads `textreal` 2,206,860,359 cycles (fill-only 2,183,716,234, base 2,221,779,993) at 5,793,583,856 instructions (-2.89 percent against base), 537,324,588 branches (-3.1 percent) and 22,902,725 branch misses (+0.4 percent); `text` reads 1,929,520,312 cycles (fill 1,918,461,873, base 1,924,625,291) at 4,828,767,994 instructions (-3.1 percent), 445,940,398 branches (-4.6 percent) and 23,786,019 branch misses (-0.2 percent). Removing the duplicate tests leaves the admission branch misses flat and raises cycles over the fill-only build, the same trade lane R151 AL measured from the merged side; refused before a wall session.

**Verdict: refused, no encoder code lands.** The covered-fill call-cost form is byte-identical, shrinks the outlined body to 0.34 KiB with no per-call dispatch, cuts the fill 13.8 percent and the cell 2.0 percent in instructions, and still lands at only +0.6 to +1.1 percent wall; the two spine forms either add instructions (distance resolve +0.85 percent Ir, flat cycles) or trade branches for cycles (split admission -0.94 percent Ir yet +1.1 percent cycles over fill-only with hardware misses flat at 22.90M against 22.82M).

**Reopen condition.** Covered fill: a form that removes the dense loop-exit mispredict (0.98 per call, 2.34M on `text`) without a per-call branch or indirect dispatch and without growing the outlined body past 0.42 KiB, or a bytes-preserving insert-count reduction, which is an operator ratio trade; further instruction cuts in the slot loops stay under the 2 percent wall bar. Spine: a form that cuts the hardware admission miss rate below the 0.456-per-pair static-bias floor without adding an instruction to the pair's critical path, or removes a pair-head spill with the current register allocation; instruction cuts alone convert at 0.4 to 0.5 percent wall per percent cell Ir. Artifacts: patches `zstdx-targets/r152-fast2/patches/{covered-fill-packed-index-v2,distance-resolve,admission-split}.patch`, binaries `base-zstdx-bench`, `cand-zstdx-bench` (fill form), `zstdx-bench-distance-resolve` and `zstdx-bench-admission`, baseline and candidate bulk/stream dumps under `zstdx-targets/r152-fast2/{base-dump*,cand-dump*}`, and callgrind/perf captures and A/B scripts under `zstdx-targets/r152-fast2/{out,ab.py,perfab.py}`.

## R153 lane 1: whole-function BMI2+AVX2 multiversioning refused

Recorded 2026-12-16 (R153). This lane priced runtime whole-function CPU feature multiversioning on the Fastest and Fast row bodies at base `93349bc7` on a Zen 5 host with AVX-512. Four hostings were built and refused, so no encoder code lands and the tree stays at `93349bc7`.

**Method.** Each hosting moved the target body into an `#[inline(always)]` impl, kept the public entry as a dispatcher that checks `is_x86_feature_detected!("bmi2")` and `is_x86_feature_detected!("avx2")` under the existing `common::simd` clamp, and called an `unsafe fn` with `#[target_feature(enable = "bmi2,avx2")]` that calls the impl. The scan then compiles once baseline and once with features, and the dispatcher runs per block, not per search. Each hosting was built in isolation against the base binary and measured under the exclusive machine lock with `matrix --mode enc-st --parallel 1 --budget-ms 200` over `textreal,jsonreal,json,text` and `--file bench/big/dll100.raw` at levels 1 and 3, alternating the binary order per round. The dfast hosting also ran a same-binary toggle with a dedicated test-only env gate, because the shared `ZSTDX_SIMD_FORCE` clamp also switches `is_uniform`'s AVX-512 kernel and `histogram_literals`'s AVX-512 kernel, which moved whole-encode instructions by up to 3.7 percent on `dll100` and contaminated the forced-scalar arm.

**Hosting (a): `start_matching_fast` scan body.** The baseline body is `0x960c` and the feature body `0x9569`, with 39 `shrx`/`shlx` instructions and no `shr %cl`. On `prof enc 1 4 bench/corpus/textreal.raw`, three interleaved `perf stat` passes read 5,843.72M to 5,823.65M instructions (-0.34%), 525.43M to 544.20M branches (+3.57%) and 19.60M to 19.35M branch misses. The three-round matrix read candidate-over-base throughput ratios at level 1 of `textreal` 0.982, `text` 0.987, `jsonreal` 1.009, `json` 1.000 and `dll100` 1.002, with every level-3 control inside 0.992 to 1.012. A four-round same-binary toggle read every level-1 cell between 0.985 and 1.006, with `json.fastest` at 0.985. The prose cells lose 1.3 to 1.8 percent, the rest is flat, and the branch growth offsets the instruction cut. Refused.

**Hosting (a2): `insert_covered_fast` body.** The fill is an `#[inline(never)]` outlined call in `tables.rs`, so the scan attribute does not reach it. Feature-compiling the fill through a per-call dispatch raised instructions 1.30 percent on `textreal.l1` (5,931.97M to 6,009.26M) and 1.36 percent on `jsonreal.l1` (1,991.67M to 2,018.81M) in the same-binary toggle, because every emission pays the dispatch plus one extra call. The compiled feature body itself is `0x1a5` against the base `0x1a3`, and its dense loop replaces each `shr %cl` with an equal-count `shrx`. The shift count already stays live in `%cl` across the loop, so the body has no instruction cut for a block-scope dispatch to recover. Refused.

**Hosting (b): `compress_fastest` whole block.** `compress_fastest` delegates the scan, emission and entropy work to the outlined `start_matching_codes`, `compress_block` and `encode_staged_block` calls, so the attribute covers only the 5.3 KiB header and table-adoption body. That body gains AVX `vmovups` and `vzeroupper` sequences, while `prof enc 1 4` on `textreal.l1` reads 5,843.73M against 5,843.75M instructions with flat branches, branch misses and cycles. Whole-block hosting needs those callees inlined or attributed individually, and the current cross-module call boundaries put them outside this attribute. Refused on counters before a wall sweep.

**Hosting (c): `start_matching_dfast` whole function.** The feature body is `0x6b5e` against the base `0x6c02`, with 17 `shrx` and 17 `shlx` instructions and AVX VEX encodings for the 128-bit compares (`vpcmpeqb`/`vpmovmskb`). On `prof enc 3 4`, three passes read instructions `textreal` 5,471.3M to 5,465.1M (-0.11%), `jsonreal` 1,713.5M to 1,705.9M (-0.44%) and `dll100` 10,333.3M to 10,312.1M (-0.20%), with branch misses mixed inside 2 percent. The base arm ran first in that perf loop, so its cycle column is not separable from order effects and the paired toggle below is the verdict. The clean same-binary toggle ran five position-alternating rounds at the same matrix settings, with throughput in MiB/s and on/off median ratios.

<!-- prettier-ignore -->
| cell | off | on | on/off median | per-round ratios |
|---|---:|---:|---:|---|
| `textreal.fast` | 261 | 265 | 1.015 | 1.000, 1.042, 1.019, 1.015, 0.989 |
| `text.fast` | 347 | 352 | 1.015 | 1.006, 1.023, 1.015, 0.994, 1.023 |
| `jsonreal.fast` | 777 | 782 | 1.013 | 1.026, 0.996, 1.013, 1.016, 1.009 |
| `dll100.fast` | 490 | 496 | 1.012 | 1.037, 0.998, 1.006, 1.012, 1.016 |
| `json.fast` | 450 | 453 | 1.007 | 1.002, 1.024, 1.016, 1.007, 0.991 |
| level-1 controls | | | 0.994 to 1.003 | max drift 0.6% |

The two-binary six-round A/B across two sessions read `dll100.fast` +1.4% median with per-round ratios 1.029, 0.992, 1.027, 1.002, 0.996 and 1.039, `jsonreal.fast` +1.4% with 1.013, 1.009, 0.997, 1.019, 1.014 and 1.019, and every other fast cell +0.6% or less. The first session's `dll100.fast` reading of +2.7% did not reproduce in the second session (+0.2%), and the `dll100.fastest` level-1 control read -1.16%. The row is positive but below the 2 percent bar on every cell. Refused.

**Hosting (d): AVX-512 addition to dfast.** Adding `avx512f,avx512bw,avx512vl` to the dfast feature set switches the compare to `vpcmpneqb`/`kmovd`/`kortestw` and grows the body from `0x6b5e` to `0x6c3f`. Instructions read `dll100` 10,332.6M to 10,307.2M (-0.25%) and `jsonreal` 1,713.5M to 1,701.1M (-0.72%), while `textreal` rises 5,471.3M to 5,510.5M (+0.72%). Refused on counters before a wall sweep.

**Verdict: refused, no encoder code lands.** The dfast row is the only hosting with a consistent positive read, +0.7 to +1.5 percent wall on the four fast cells in the clean same-binary toggle, and it sits below the 2 percent bar on every cell. The fast scan body is flat to negative, the covered fill has no instruction cut in its feature body, and the whole-block attribute cannot reach the outlined scan, emission or entropy bodies. The mechanism is small on this host because the scan's runtime shifts are limited to the two per-pair hash shifts and the sequence pack, and the outlined fills already keep their shift count live in `%cl`. Byte identity held: candidate (c) bulk `dump --all-levels --parallel 2` over 98 frames and `dump --stream --levels 1,3 --parallel 1` over 56 frames diff empty against the base dumps.

**Reopen condition.** A byte-identical hosting that cuts at least 2 percent wall on `textreal.l3`, `jsonreal.l3` or `dll100.l3` with every level-1 control inside 1 percent, or a hosting that brings the outlined emission and entropy callees into the same feature body and cuts whole-cell instructions by at least 5 percent, or a measured multi-uop variable-shift population in the block body on another host generation. The fast row needs a feature-body form that removes the branch increase and the code-layout loss before its prose cells can reopen.

**Reproduction.** `/root/programs/fork/zstdx-targets/r153-wholefn/` holds binaries `zstdx-bench-{base,a,b,c,d,e}`, patches `{a,b,c2}.patch`, the `matrix_ab.sh` and `matrix_env_ab_onoff.sh` drivers, and raw matrix logs under `logs/`. Hosts run `cargo build --release -p zstdx-bench` under `flock -s /tmp/myflock.lock`, benchmarks under `flock -x /tmp/myflock.lock`, and the same-binary toggle uses the test-only `ZSTDX_WHOLEFN_OFF` gate that patch `c2` adds.
## R153 lane 5: the row band's const-profile attempts and width forms

Recorded 2026-12-16 (R153). The landed row-band const profiles in [matchers](../perf/matchers.md#the-row-bands-compile-time-scan-profiles-r153-lane-5) restrict attempt constants to the 8-attempt rows (`L5`, `L6`, `L9_LIGHT`). Two wider const forms were built on the same profile dispatch and refused; no encoder code from them lands.

**(a) Constant `attempts = 15` on the level-9 profile.** With `hash_log 21`, `lazy_depth 2`, `min_match 5` and `max_window 16 MiB` held constant, setting `attempts = 15` raised one 32 MiB `textreal.l9` encode from 6,659.5M to 6,818.2M instructions (+158.7M, +2.4 percent over the same profile without the attempt constant, +0.84 percent over the base 6,761.1M), while conditional branches fell 15.5M and branch misses stayed flat. The constant makes LLVM emit a `mov $0xf` trip counter without unrolling the 15-copy phase-1 loop; the eight-copy unroll the level-6 row gets at attempts 8 does not fit the unroll threshold. Callgrind line annotation puts +95.4M of the loss in compiler-generated spill traffic, with the rest spread across the lazy-walk and backward-extension lines. `#[inline(never)]` on the profile body does not recover it (6,850.5M with the constant against 6,692.7M without). The form is refused even though its branch count improves.

**(b) Constant `ChainHashWidth::Five` on the profile bodies.** The profile presets always carry a narrow (non-dictionary) hash width, so folding `width.mask()` to `0x00ff_ffff_ffff` was tried alongside the landed constants under a `!dict_row` dispatch guard. It raised `textreal.l6` from 4,469.7M to 4,487.4M instructions (+0.39 percent) and `textreal.l9` from 6,655.3M to 6,709.9M (+0.82 percent), because the 40-bit mask materializes per use where the runtime register-held mask costs one AND. Refused before any dump gate.

**Reopen condition.** A byte-identical phase-1 collection form whose constant-15 trip count unrolls without the spill re-roll, such as a fixed-trip collection that uses the eight-attempt row's register shape, priced on `textreal.l6` and `textreal.l9` with the rows-5-8 bulk and stream dumps; or any row-profile form that lifts `textreal.l9` from its current -1.01 percent instructions / -0.05 percent mean wall to the 2 percent wall bar while holding the l1, l3, l13 and l17 controls.
## R153 lane 2: whole-function CPU feature multiversioning on the deep rows

Recorded 2026-12-16 (R153 lane 2). Every encoder hot body builds for baseline x86-64, so variable shifts lower through `%cl`, the BMI2 shifts and the AVX2 vector unit stay unavailable to the compiler, and the target_feature kernels remain separate calls. This lane tested whether copying a whole hot body into a `#[target_feature(enable = "bmi2,avx2")]` function behind one block-level or call-level dispatch lets LLVM compile the complete inlined descent, insert, compare and DP body under the wider features. Both families are refused below the 2 percent wall bar and no encoder code lands. Each arm kept identical frame bytes (`xor` equal on the measured cells), and the same-binary `ZSTDX_WHOLEFN=off` latch isolated the feature codegen from the single-CGU layout roll.

### (a) The DUBT descent, batch sort and fill (`textreal.l13`, `dll100.l13`)

`fill_to_inner` and `find_best_inner` got `#[target_feature(enable = "bmi2,avx2")]` copies over an identical macro-expanded body, and the baseline `find_best_inner` stayed a separate outlined function. `perf stat -e instructions:u` on one full-payload `prof enc 13 1` pass read `textreal` 12,587,284,418 to 12,503,928,685 (-0.66 percent) and `dll100` 18,178,863,646 to 18,074,318,283 (-0.58 percent). Position-balanced `prof enc 13 1` pairs on the same binary read `textreal` a +0.05 percent median gain over 6 pairs (mean +0.02, range -5.04 to +4.55), and `dll100` -2.02 percent median over 4 pairs (mean -1.55, range -3.25 to +1.11). A second build with `insert_dubt1` forced inline into the body raised instructions in the feature arm: `textreal` 12,132,045,849 to 12,221,068,083 (+0.73 percent) and `dll100` 17,612,514,317 to 17,754,232,556 (+0.80 percent). The copy edits also re-rolled the baseline arm's inlining, which read +3.5 percent instructions on `textreal` and +3.9 percent on `dll100` against the stock binary in the inline-insert form, so only the same-binary latch pairs are verdict evidence.

The instruction budget explains the ceiling. The DUBT body's variable shifts are one tree-hash shift per search and two in the fill pair. `first_diff_byte` already emits the `tzcnt` encoding on the baseline target for the nonzero xor its callers provide, the compare run is the baseline-instruction inline asm `count_run_aligned`, and the body carries no vectorizable loop for AVX2. At the recorded 0.2 to 0.37 cycles per removed instruction (R136, R142) a 0.6 percent instruction change sits under 0.3 percent of cycles.

### (b) The opt and ultra descents and DP (`textreal.l17/l19`, `dll100.l17/l19`)

The feature copies covered `Finder::get_all_matches`, `Finder::update_tree`, `Finder::update_tree_strip`, `Finder::fill_sweep`, `Finder::insert_bt1` and `run_once`, selected once per parse through the same latch with the baseline functions left source-identical. `perf stat -e instructions:u` over 1 MiB slices read:

| cell (1 MiB slice) | scalar arm | feature arm | delta | stock build |
|---|---:|---:|---:|---:|
| `textreal.l17` | 993,045,749 | 992,417,923 | -0.06% | 982,684,367 |
| `textreal.l19` | 1,745,508,183 | 1,786,075,458 | +2.33% | 1,744,253,096 |
| `dll100.l17` | 882,393,513 | 881,727,878 | -0.08% | 872,471,092 |
| `dll100.l19` | 1,625,619,855 | 1,661,076,738 | +2.18% | 1,625,740,363 |

Callgrind on the `textreal` 1 MiB slice locates both deltas. At l19 the total moved 1,746.1M to 1,786.6M: `get_all_matches` 1,213.7M against `get_all_matches_fast` 1,233.2M (+1.60 percent), `update_tree` 45.2M against `update_tree_fast` 46.3M (+2.46 percent), and the DP body `run_once` 213.2M against `run_once_fast` 202.8M plus a newly outlined `ll_inc_price::<true>` at 30.3M, +9.4 percent together. The AVX2 price kernel held at 216.1M on both arms. At l17 `update_tree_fast` cut the insert descent 268.1M to 261.9M (-2.32 percent, 0.63 percent of the slice), while `run_once_fast` rose 221.5M to 225.8M (+1.95) and `get_all_matches_fast` 452.3M to 453.6M (+0.28), leaving the net cell flat.

This agrees with R151 lane AF, where a price-kernel-inlined parse body cut the `textreal.l19` 1 MiB slice 3.9 percent in whole-process instructions and converted to a -0.66 percent median wall over three pairs. Here the feature target raises the tree descents' instruction counts and breaks the DP inlining, so the wider body does not even cut slice instructions.

**Verdict: refused, no encoder code lands.** The variable-shift and vectorizable share of these bodies is under one percent of whole-cell instructions, and the wider target re-rolls the descents upward. Priority 3's structural alternatives are closed on record: R131 puts the DUBT and opt event counts at libzstd parity, R137 and R141 show a skipped descent step changes the threaded insertion path and candidate set, R143 refused the descent loop-layout form, R151 lane A refused the 6-byte and widened ring layouts, and R144 refused the pair-as-work forms. A fan-out or shallower-tree replacement therefore moves bytes and belongs to the operator ratio bar. **Reopen condition:** a target body whose dynamic mix is dominated by variable shifts or vectorizable compares, or an explicit SIMD algorithm matched to byte-identical compare output that clears 2 percent wall on `textreal.l13` or `textreal.l19` with every l13, l17 and l19 control inside 1.5 percent and byte-identical dumps. A `#[target_feature]` wrapper around the stock scalar bodies has a measured ceiling under 1 percent of instructions on both families.
## R153 lane 10: the chain and row 10-12 profile variants

Recorded 2026-12-17 (R153). The landed lane-10 profiles in [matchers](../perf/matchers.md#the-row-and-chain-bands-compile-time-scan-profiles-r153-lane-10) fold the dictionary flag, attempt budget and ramp gate. Three sibling variants were measured on the same dispatch and refused.

**(a) Runtime dictionary flag on the `ROW_LOG` 5/6 profiles.** Keeping `dict_row` runtime while folding `attempts` 31/63, `hash_log 21/22`, lazy 2, min match 5 and 4 MiB raised `textreal.l10/l11/l12` instructions above the base body by +0.70/+3.70/+3.85 percent (`instructions:u` one encode), because the constant trip count with the live dictionary branch re-rolls the phase-1 register allocation; folding `dict_row` false removes the branch and the `!dict_row` pays-gate test. Refused.

**(b) Constant `ChainHashWidth::Five` on the new profiles.** The lane-5 width refusal extends to the level-9 chain profiles and the row 10-12 profiles: with `width.mask()` folded to `0x00ff_ffff_ffff`, `json.l9` read 3,140.8M instructions against 3,138.3M with the runtime register-held mask, and `textreal.l10/l11/l12` read 8,661.1/11,601.2/12,701.0M against 8,638.1/11,547.7/12,637.2M. The 40-bit immediate materialization costs more than the held register mask, so the landed profiles keep `ChainHashWidth::of(self.dict_row)`.

**(c) `ROW_LOG` 5/6 wall below the 2 percent bar on `textreal.l10/l12`.** The instruction cuts convert to a positive but sub-bar wall direction on `textreal.l10` (-0.80 percent mean, -0.33 median) and a mixed `l12` (-1.74 mean, -2.33 median) while `textreal.l11` clears the bar at -2.56 mean / -2.25 median; the row level-9 twins carry the row-side wall verdict through the ramp binding. No separate profile form was built for the two cells, since the shift is bounded by the same phase-1 loop shape.

**Reopen condition.** A `ROW_LOG` 5/6 phase-1 collection form that unrolls or shrinks the 31/63-copy trip without the spill re-roll, or a chain profile extension for the deep narrow rows' 4 MiB reach (`L9_KEEP`) with the same wall read on a quiet machine; price with the rows-10-12 bulk and stream dump gates.

## R154 lane A: the DUBT batch-sort hint variants

Recorded 2026-12-17 (R154). Base `da9b8fd8`. The landed form in [matchers](../perf/matchers.md#the-dubt-batch-sorts-ring-line-hints-r154-lane-a) extends the slot-pair read and two child ring-line hints to `insert_dubt1`. Three variants were measured and rejected.

**Ungated hints on the Near profile.** Applying the hints to every profile moved `json.l13` from 0.345 to 0.351 s, +1.6 percent over eight position-balanced pairs with every pair between 1.0116 and 1.0203. `json` resolves Near and its 32 KiB ring stays in L1, so the added instructions land on an issue-bound cell. The landed form gates the hints to `BT_LOG >= 22`, where `json.l13` reads +1.16 percent under the layout roll alone.

**Candidate window-line prefetch during the chain walk.** Prefetching the head, walked-node and boundary-candidate window lines in `find_best_inner` cut demand fills further but read +0.71 percent slower than the landed form over twelve position-balanced `prof enc 13 1 textreal` pairs (mean of position medians, 1.0071). Ungated it also cost `json.l13` +1.45 percent wall. Rejected.

**Pair and hints above the compare.** Loading the node pair and issuing both hints at the loop top before `cidx` and the compare cut `textreal.l13` instructions 0.75 percent (11,338.3M to 11,252.9M) and read +0.12 percent slower over eight pairs. The live pair across the compare costs more than the added lead. Rejected.

## R154 lane E: the level-6 chain arm and structural alternatives refused

Recorded 2026-12-17 (R154). Base `fac6c1e9`, after the R153 row profiles. Five forms were measured on the level-6 cells and all are refused; no encoder code lands. Wall deltas are candidate over base unless a table names the opposite direction.

**The chain-row substitution at the band's W21 window.** R150 measured eight arms on json, text, jsonreal and textreal before the R151 and R153 row landings. This lane rebuilt the R129 throwaway `apply_level` latch on the current tree, one release binary toggled by `ZSTDX_L6_ARM`, and ran `matrix --mode enc-st --full-ladder --level 5,6,7,9 --shape json,text,jsonreal,textreal --file bench/big/dll100.raw --parallel 1 --budget-ms 150`, two position-balanced rounds per arm, medians, adding `dll100.l6` which R150 did not measure. The arm is `chain(H19, C21, W21, 8, lazy 1)`. Speed is MiB/s of raw; chord is the shipped ladder's interpolation at the arm's own frame size from the same session's stock rungs; margin is the arm's speed against that chord.

<!-- prettier-ignore -->
| shape | stock.l6 bytes | stock.l6 MiB/s | C21 bytes | C21 MiB/s | bytes Δ | speed Δ | chord MiB/s | margin |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `json` | 5,033,697 | 198.0 | 4,957,110 | 119.0 | -1.52% | -39.9% | 169.2 (l7-l9) | -29.7% |
| `text` | 7,458,974 | 138.5 | 7,463,152 | 102.0 | +0.06% | -26.4% | 139.2 (l5-l6) | -26.7% |
| `jsonreal` | 3,348,276 | 304.0 | 3,357,218 | 278.5 | +0.27% | -8.4% | 309.9 (l5-l6) | -10.1% |
| `textreal` | 11,001,814 | 108.5 | 10,933,481 | 70.5 | -0.62% | -35.0% | 104.7 (l6-l7) | -32.7% |
| `dll100` | 28,324,150 | 180.0 | 28,099,415 | 112.0 | -0.79% | -37.8% | 168.9 (l6-l7) | -33.7% |

The chain arm is sparser on text and jsonreal and denser by only 0.62 to 1.52 percent on the other three, and it loses 8.4 to 39.9 percent of wall on every cell. Both R150 kill conditions fail by a wide margin: `textreal.l6` reads 70.5 MiB/s against the 92 bar and `text.l6` 102.0 against 116. C18, worse than C21 in R150, was not rebuilt. The class axis stays closed.

**The covered fill's prefetch forms.** R151 AI refused a `prefetcht0` block of four on the covered fill (+2.20 percent instructions, +2.15 percent cycles at `textreal.l6`) and located the fill's cost in the entry store's write-allocate traffic. This lane built three forms on the dense fill's `ROW_LOG == 4` arm. The write-intent forms issue `prefetchw` through inline asm around the row base, available on this AMD host: a one-ahead pipeline that hashes the next position before the current insert, and a block-of-four that requests four row lines before inserting them. The read form is the same one-ahead pipeline with `prefetcht0`. All three preserve the insert order and bytes by construction, and the write-intent forms diff empty on `dump --levels 6 --parallel 2` over the seven-shape corpus. Ratios are position-balanced `prof enc 6 2` four-pair medians over the five level-6 cells.

<!-- prettier-ignore -->
| form | `textreal` | `text` | `json` | `jsonreal` | `dll100` |
|---|---:|---:|---:|---:|---:|
| `prefetchw` one-ahead | +1.53% | 0.00% | +0.31% | +0.49% | +0.64% |
| `prefetchw` block-of-four | +2.13% | +2.78% | +2.30% | +0.95% | +1.36% |
| `prefetcht0` one-ahead | +0.09% | -0.96% | -1.38% | -3.34% | -0.50% |

The write-intent hint loses to the read hint at equal pipeline, and both block forms add issue work the fill cannot hide. The read one-ahead form is the first fill prefetch that moves a level-6 cell past the wall bar, `jsonreal.l6` at -3.34 percent with four pairs between -4.25 and -1.44 percent, and it also lifts `json.l6` -1.38 and `text.l6` -0.96 percent, while `textreal.l6` stays flat at +0.09 percent and `dll100.l6` moves -0.50 percent. The target prose cells stay under the 2 percent bar and the controls are mixed: three-pair `prof enc` controls read level 5 slower on all four shapes (+1.45 percent `textreal`, +0.60 `text`, +0.41 `json`, +0.61 `jsonreal`), level 7 `textreal` +0.15, `text` -1.29, `json` -0.78, `jsonreal` -3.33, level 8 -1.05 to -1.94, and level 9 `textreal` -1.43, `text` +3.12 on a 64 ms cell whose pairs span -1.5 to +3.2, `json` +0.30 and `jsonreal` -2.73. The form is refused under this lane's wall gate and the mixed control direction; it is kept as the checked candidate `zstdx-targets/r154-e/row-fill-prefetcht0-1ahead.patch` for an operator jsonreal-class decision.

**The `row(H20)` geometry with a const profile.** R150 priced `row(H20, r4, W21, 8, lazy 1)` with the runtime body and refused it on json. This lane added a throwaway `L6_H20` const profile (hash_log 20, attempts 8, lazy 1, 2 MiB) in the same arm-latch binary so both arms carry the R153 immediate-shift and eight-copy phase-1 codegen, and ran the same five-shape matrix against the same stock rounds.

<!-- prettier-ignore -->
| shape | stock.l6 bytes | stock.l6 MiB/s | H20 bytes | H20 MiB/s | bytes Δ | speed Δ | chord MiB/s | margin |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `json` | 5,033,697 | 198.0 | 4,857,447 | 138.5 | -3.50% | -29.5% | 176.3 (l7-l9) | -21.4% |
| `text` | 7,458,974 | 138.5 | 7,397,411 | 132.0 | -0.83% | -3.6% | 129.9 (l6-l7) | +1.6% |
| `jsonreal` | 3,348,276 | 304.0 | 3,337,772 | 295.0 | -0.31% | -3.1% | 296.3 (l6-l7) | -0.5% |
| `textreal` | 11,001,814 | 108.5 | 10,872,144 | 106.5 | -1.18% | -2.3% | 100.4 (l6-l7) | +6.1% |
| `dll100` | 28,324,150 | 180.0 | 28,090,621 | 175.0 | -0.82% | -4.1% | 166.9 (l6-l7) | +4.8% |

H20 is denser by 0.31 to 3.50 percent on every cell and slower by 2.3 to 4.1 percent on the four wide shapes and 29.5 percent on json. It clears the 92 and 116 MiB/s absolute floors at denser bytes on the two prose cells and sits above the shipped chord on textreal (+6.1 percent), dll100 (+4.8 percent) and text (+1.6 percent), but it is dominated on json (-21.4 percent) and sits 0.5 percent under the chord on jsonreal, and it slows the target cells themselves by 2.3 to 3.6 percent. A wide-alphabet per-class gate would still leave a prose/dll ratio trade that slows the target cells and a jsonreal arm on the chord, so the form is refused under the ladder-wide curve rule and the wall bar.

**The `L5`-`L9` dictionary-flag fold.** R153 lane 10 folded the dictionary flag in the `ROW_LOG` 5/6 profiles but the dispatch also excludes dictionary rows from the `L5`-`L9` profiles, whose `folds_dict_row` still read false. Extending the fold to `L5`-`L9` and `L9_LIGHT` is byte-identical by the dispatch guard. Four-pair `prof enc 6 2` deltas: `textreal` -0.17%, `text` -0.21%, `json` -0.44%, `jsonreal` +0.48%, `dll100` -0.77%; the profile body grew 0x61e6 to 0x6291. Sub-bar and mixed, so refused.

**The seedless phase ablation.** `start_matching_row_impl` expands the scan macro twice, once for the gated job-start phase and once for the steady phase. On bulk single-thread frames `rep_pending` and `seed_offset` are zero at every block, so the gated body is dead there. Two ablations cut `start_matching_row_impl::<19, 2, 4, false, false>` from 0x61e6 to 0x30bf (loop removed, seed state still live) and 0x307a (loop and seed locals removed). Both are byte-identical on `dump --levels 5,6,7,8 --parallel 2` over the seven-shape corpus (28 frames). Six-pair `prof enc 6 2` deltas for the first and second forms: `textreal` +0.34% and +0.09%, `text` -0.42% and +0.32%, `json` -1.52% and -1.54%, `jsonreal` 0.00% and +0.24%, `dll100` -0.86% and +0.05%. The prose targets stay flat and the cold duplicate carries no executed instructions or fetch stalls, so the code-size cut is refused.

**Verdict: refused, no encoder code lands; the tree stays at `fac6c1e9`.** The level-6 row's remaining prose deficit sits in the byte-identical per-probe work the R151, R152 and R153 records leave open: the two inlined search copies at 44 percent of the function, the covered fill at 17.7 percent, and the lazy walk, price gate and emit prep in the remainder, each with its rejected spellings on record. **Reopen condition:** a byte-identical form inside `start_matching_row` that cuts the steady scan's executed per-probe instructions at the stock geometry and clears 2 percent wall on `textreal.l6` or `text.l6` over at least eight position-balanced pairs with l1, l3, l9 and l13 controls inside 2 percent, or a class substitution that is non-dominated on the five-shape ladder at denser-or-equal bytes. Artifacts: `zstdx-targets/r154-e/` holds `base-zstdx-bench`, `zstdx-bench-{armlatch,armlatch2,prefetchw-1,prefetchw-b4,prefetcht0-1,folddict,noseed,noseed2}`, the patches `chain-arm-latch.patch`, `arm-latch2.patch`, `row-fill-prefetchw-1ahead.patch`, `row-fill-prefetchw-block4.patch`, `row-fill-prefetcht0-1ahead.patch`, `row-profile-fold-dict.patch`, `row-seedless-ablation.patch` and `row-seedless2-ablation.patch`, and the session logs under `out/`.
||||||| parent of 343a020c (docs(matchers): refuse the Fastest row's tagged table slot (R154))

## R154 lane F: the Fastest row's tagged table slot refused

Recorded 2026-12-17 (R154). Base `639c2ae5`. The Fastest row's per-pair critical chain ends in the hash fold, which waits on the random candidate word load `read8(win, cand)` behind the table load (R151 lane R priced the two fold shifts at 22.3 percent of the scan's cycles). A tagged table slot removes that load from the chain: the entry keeps the epoch-local position in 28 bits and a 4-bit candidate tag above it, the fold compares the tag against the probe word, and only a tag match enters the byte verify (a tag collision is the rare reject). A false reject cannot occur: the tag folds byte 0 and byte 5 (`((v >> 40) ^ v) & 0xf`), so an equal six-byte prefix — the plain row's accept bar — always yields an equal tag. The small-wide instantiation keeps the unconditional word compare because its four-byte bar sits below the tag's byte span.

**Entry layout and epoch roll.** `entry = ((local + 1) << 4) | tag`; zero stays the dead sentinel. The 28 position bits cover every fast row's window with a rebasing epoch roll (`fast_tagged_advance`): when `pos - shift` passes 64 MiB plus the row's reach, every entry above the step moves down by it (tag kept, position minus the step), entries at or below it die because the trigger puts them beyond reach, and the step caps at the window base so the read window never slices. Fill writers anchor the epoch under the strip (`base` for a plain strip, `end - step - reach` for the windowed capture band), both at or below the adopted window floor, so the 28 bits hold the widest forced window (128 MiB) with room for the block. The tag costs one shift, one xor and one mask per position, the store places the position with shifts, and the fold unpacks with a shift and a mask.

**Exactness.** The form is byte-identical: 14 bulk frames at levels 1-2 and 56 stream frames (`--workers 4`, levels 1-2) diff empty against the base binary, and the level-1 frames of the 100 MiB `dll100` and a 200 MiB concatenation carry equal `prof` xors (24066444 and 45418518), exercising the roll rebase across one and three epoch rolls.

**Counters.** `perf stat -x, -e cycles,instructions,branches,branch-misses,L1-dcache-load-misses` over `prof enc 1 2` of each 32 MiB payload, base against candidate:

| cell | instructions | cycles | branches | branch misses | L1D load misses |
|---|---:|---:|---:|---:|---:|
| `textreal` | 2,923.1M -> 3,394.0M (+16.1%) | 1,131.2M -> 1,211.5M (+7.1%) | 279.0M -> 294.0M (+5.4%) | 12.00M -> 13.66M (+13.9%) | 61.7M -> 46.4M (-24.8%) |
| `text` | 2,449.4M -> 2,935.2M (+19.8%) | 1,005.8M -> 1,053.8M (+4.8%) | 239.1M -> 247.7M (+3.6%) | 12.64M -> 13.22M (+4.6%) | 48.7M -> 41.4M (-15.0%) |
| `jsonreal` | 1,009.0M -> 1,167.0M (+15.7%) | 437.7M -> 466.1M (+6.5%) | 105.4M -> 109.1M (+3.5%) | 5.00M -> 5.42M (+8.6%) | 20.0M -> 17.0M (-14.9%) |
| `json` | 1,819.8M -> 2,155.7M (+18.5%) | 550.5M -> 609.3M (+10.7%) | 179.0M -> 181.0M (+1.1%) | 4.19M -> 4.56M (+8.8%) | 19.3M -> 15.1M (-21.8%) |

Callgrind over a 2 MiB `textreal` slice splits the growth: the scan 50.20M to 58.16M (+15.9%, simulated mispredicts 274,553 to 340,707) and `insert_covered_fast` 12.23M to 18.94M (+54.8%); the two bodies grow from 0x960c to 0x974b and from 0x1a3 to 0x248 bytes. The disassembly adds 13 instructions to the steady pair head and 4 to the fold block, about 6.5 per probed position, and about 8.5 per covered insert.

**Wall.** Position-balanced interleaved `prof enc 1 6`, six pairs per cell, candidate over base elapsed time: `text.l1` 533.5 to 568.0 ms (+6.31 mean, +6.19 median, range +6.00..+6.95) and `textreal.l1` 610.5 to 653.5 ms (+6.88 mean, +6.93 median, +5.14..+8.46).

**Mechanism.** The probe head and the covered fill are instruction-bound at the margin: one instruction at the pair head costs about a cycle (R151 lane R), and the cell's recorded exchange rate is 0.4 to 0.5 percent wall per percent of instructions. The tag removes 25 percent of `textreal`'s L1D load misses and takes the candidate load off the fold's chain, but the minimum cost is four extra instructions per position for the tag and the packed store, and the verify branch adds 0.15 to 0.32 branch misses per pair on the prose cells. Even a best-shaped layout (tag bits placed where no separate xor is needed, so about 7 percent more instructions instead of 16) stays negative: the verify branch alone prices at about 2.4 percent of cycles from the measured miss growth, against the 25 percent L1-miss cut.

**Adjacent families stay closed on the same numbers.** The table geometry sweep (2^14/2^13/2^16) stays refused: at 2^14 `text.l1` grows 2.16 percent and flips the +0.09 percent zstd-1 parity to -2.03, `dll100.l1` grows 4.41 percent, the dominated rung the curve rule refuses. A two-entry bucket (2^14 buckets of 8 bytes) changes bytes and adds a second resolve and candidate compare to every rejected probe; its density gain is bounded above by the 2^16 table's -1.06 percent on text and -2.40 on dll100, which already cost 6.5 to 7.0 percent cycles.

**Verdict: refused, no encoder code lands; the tree stays at `639c2ae5`.** The patch is `zstdx-targets/r154-f/tagged-slot-v1.patch`, the candidate binary `zstdx-targets/r154-f/zstdx-bench-tag1` with `zstdx-bench-base`, the drivers `ab.sh` and `stat.sh`, and the callgrind and perf captures under `zstdx-targets/r154-f/out/`.

**Reopen condition.** A slot form whose position and tag unpack costs nothing in the pair head and the covered fill (a free-bit layout) and whose verify needs no second branch, with at least eight position-balanced pairs clearing 2 percent wall on `textreal.l1` or `text.l1` plus byte-identical bulk and stream dumps; or a measured candidate-load cut that lowers the cell's cycles at zero instruction growth. The fill floor (15 instructions per pair of inserts at the current 0.42 KiB body) and the 0.456 admission-miss floor remain the two priced barriers of this row.

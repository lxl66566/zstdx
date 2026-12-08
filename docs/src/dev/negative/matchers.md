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

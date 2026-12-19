# Falsified directions: entropy, checksum and misc

Every entry here is backed by A/B data. If the premises change, such as the table structure, window, corpus or CPU, re-evaluation is allowed, but new decomposition evidence must come first. The differential-testing discipline is in [benchmarking methodology](../bench/methodology.md), and the rules are in the [index](../negative.md).

## Block decisions

### Block-level pre-gate

The idea was to sample whole-block entropy and emit the block raw when the sample crossed a threshold, skipping the scan. It is infeasible because a byte histogram cannot distinguish pure randomness from randomness containing long-distance repeats. libzstd likewise applies `suspectUncompressible` only to literals.

### Json.opt density gap

The json.opt density gap was hunted in the search and parse. A reference-frame block dump falsified that: the reference emits 447 blocks for our 257, because libzstd's `ZSTD_deriveBlockSplits` cuts nearly every json 128K block at entropy shifts. The gap is a missing feature, block splitting gated on `strategy>=btopt && windowLog>=17`, and not a parameter. The serialization alignment closed everything else, from -0.31% to -0.06%.

### Post-parse splitter expansion

The idea was to expand the landed post-parse splitter beyond its gate, with more rows and shapes and a C-side A/B through a parameter-switch tool over libzstd 1.5.7, run on 2026-09-23. The post-split measurement through `ZSTD_c_splitAfterSequences` reads 0.0000% net on every corpus cell, json, text, skewed and dll100 at L9, L13, L17 and L19, because the sequences-entropy estimator never found a net-positive split beyond the default. C's own splitter is at its corpus optimum, and our remaining json and text deltas are byte-parity residues, not headroom. Do not retune thresholds or widen the gate.

### Superblock splitting

The idea was to port `ZSTD_compressSuperBlock`'s sub-block splitting for the small-data ratio, with several sub-blocks per block: the first carries the entropy tables, the rest repeat or go treeless, and the raw tail block closes it. The experiment ran on 2026-10-01. The CLI's own superblock output loses on the ratio path, with json 64K at +150/+104/+85/+125 B at l1/l3/l9/l19 and text 64K likewise. At 1K and 4K it never splits because `estBlockSize < targetCBlockSize`, and its -7 to -8 B win is the single-sub-block literals layout alone, landed standalone as `LitStreams`.

`targetCBlockSize` serves fixed-size transport chunks with a minimum `ZSTD_n_MIN` of 1340, and not ratio. Per-sub-block entropy decisions cost more than shared tables save on every measured shape. The proposed two-block form of a raw literals block followed by a sequences-only block is strictly dominated by the in-block raw literals section we already emit, which adds 3 B of extra block header and 1 B of empty literals section. Do not port the splitting machinery for ratio. Revisit it only behind an explicit `targetCBlockSize` API.

### Sub-cap block grids

The idea was to treat the block-size cap as a ratio knob, swept over 32, 64 and 128 KiB, with the level ladder's geometry held fixed and both directions priced on 7 shapes at levels 1, 3, 9 and 13. The census ran on 2026-12-10 and is recorded in [encoding](../perf/encoding.md). The cap is the densest cell on 27 of the 28 cells: -0.5% to -1.9% per halving on json and text, -0.1% to -1.9% on the real axes, -0.03% to -0.17% on skewed and -0.007% on random, and it is also the fastest outside three readings, against 0.6% to 30% of wall. The marginal 128 KiB block is worth 4 B on zeros through 14 to 19 B on text and skewed, 39 to 44 on json and 65 on jsonreal.l9, so a sub-cap grid pays that per cut and no measured cell recovers it. `textreal.l1` reads 2,113 B denser at 64 KiB, 0.016%, the only cell whose legal-direction curve is not monotone. The above-cap direction is not frameable: a block over 128 KiB both fails `Block_Maximum_Size` on decode and cannot be built, from the ML code 52 match cap in `seq_codes`, the 262,143-literal cap in `compress_literals` and a raw fallback at 512 KiB, and its surviving json cells read +0.038% (l3) to +0.145% (l13). The l9 cell that reads -1.20% there is the reach probe's verdict, recorded in [Level-9 block-size peak](#level-9-block-size-peak). Do not reopen block size as a ratio lever; a per-level cap has the same answer because the cap is the per-level optimum at every level.

### Level-9 block-size peak

The idea was that the level-9 block-size curve peaks at the 128 KiB cap, which would mean a per-block parse state costs that cell about 1 percent. The bisect ran on 2026-12-15 with the block cap overridden, one 32 MiB bulk single-thread encode per cell, checksums off, and the l3 and l13 cells as controls. The recorded 256 KiB cell resolves a different frame-level reach verdict: level-9 json runs `reach_probe`, the 128 KiB frame takes Shrink (W12) and the 256 KiB frame takes Keep (W22). Forcing either verdict separates the families.

<!-- prettier-ignore -->
| cap | json.l3 B | json.l9 B | json.l13 B | text.l9 B | l9 verdict | l9 Keep B | l9 Shrink B |
|---|---:|---:|---:|---:|---|---:|---:|
| 8 KiB | 6,521,704 | 4,872,635 | 4,876,194 | 702,247 | Shrink | 4,935,829 | 4,872,635 |
| 16 KiB | 6,415,101 | 4,750,055 | 4,754,864 | 669,645 | Shrink | 4,777,891 | 4,750,055 |
| 32 KiB | 6,366,371 | 4,696,557 | 4,685,426 | 653,592 | Shrink | 4,720,082 | 4,696,557 |
| 64 KiB | 6,346,081 | 4,668,887 | 4,648,379 | 646,369 | Shrink | 4,704,862 | 4,668,887 |
| 128 KiB | 6,336,103 | 4,661,008 | 4,635,395 | 642,448 | Shrink | 4,707,627 | 4,661,008 |
| 192 KiB | 6,333,724 | 4,659,332 | 4,630,916 | n/a | Shrink | 4,714,209 | 4,659,332 |
| 208 KiB | 6,333,721 | 4,711,761 | 4,631,013 | n/a | Keep | n/a | n/a |
| 224 KiB | 6,333,390 | 4,714,338 | 4,630,392 | n/a | Keep | 4,714,338 | 4,658,672 |
| 256 KiB | 6,333,639 | 4,717,544 | 4,630,076 | n/a | Keep | 4,717,544 | 4,658,169 |

The Shrink family covers the whole legal range and is monotone there: 4,872,635 B at 8 KiB down to 4,661,008 B at 128 KiB. Forced Shrink at 256 KiB reads 4,658,169 B, 2,839 B under the 128 KiB cell for 128 fewer blocks, which is 22 B per block against the description census's 5,538 B on this cell, whose 273 counted blocks are the frame's 257 plus the probe's discarded 16-block keep span. The Keep family reads 4,707,627 B at 128 KiB and 4,717,544 B at 256 KiB, with its shallow minimum at 64 KiB (4,704,862 B), so its whole response to those two halvings is 12,682 B, 0.27%. The flip is the probe's fixed `FEEDBACK_PROBE`: `feedback_gain_with` measures the Keep side's entropy-feedback gain over 4 blocks at the 128 KiB cap and 2 or 3 blocks at 208 to 256 KiB, so the gain falls from 3.45% to 2.46% and the Shrink edge falls from 2.51% to 1.85% against the fixed 2% `SHRINK_MARGIN_PCT`. The verdict crosses the margin between 192 and 208 KiB and oscillates on the prefix's block quantization (208 KiB Keep, 216 KiB Shrink, 224 KiB Keep). The two matcher-side candidates are priced by the same split: `catch_up_insertions` runs only after an incompressibility-gated block, and this frame's 257 blocks are all compressed, none gated, while the block-anchored literal-price and deferred-position state is bounded by the Keep family's own 0.27% response. text is the control: its level-9 row takes the row twin with no probe, so its curve stays monotone to the cap (8 KiB 702,247 B, 128 KiB 642,448 B). The legal curve has no peak, and the stock 128 KiB cell already takes the denser verdict, so there is nothing to recover. Reopen only if a block cap above 128 KiB becomes decodable, where the probe's gain estimate would need re-keying to the frame's block size.

### Pre-split detector beyond its rows

The idea was to arm the pre-splitter where its per-row table exempts it, and separately to open the alphabet screen that keeps it dead, priced on the same 7 shapes at levels 1, 3, 9 and 13. It ran on 2026-12-10 with the census build, recorded in [encoding](../perf/encoding.md). Lifting only the row table is byte-identical on every cell of that grid, and disabling the detector outright is byte-identical too: no shape but the dll class ever cuts, and the real payloads' first four eligible blocks are under the 128-symbol bar although later blocks reach 136 and 149. Opening the screen moves bytes only where the detector fires, and it costs the cells a content-shift boundary would have to win: jsonreal.l9 +0.284%, jsonreal.l13 +0.278%, text.l13 +0.051% and text.l9 +0.062% larger, against jsonreal.l1 +0.128%, textreal.l1 +0.067%, text.l1 +0.020% and l3 +0.041% smaller. The wall of the armed form reads 6% to 19% down on json, text and the real payloads at l1 and l3. Do not retune the screen bar or widen the row table.

### Post-parse splitter below the opt rows

The idea was to widen the landed post-parse splitter past its `Strategy::Opt` gate, priced at levels 9, 13, 17 and 19 on json, text, skewed and the two real payloads. It ran on 2026-12-10 and is recorded in [encoding](../perf/encoding.md). The landed gate pays and is kept: disarming it at the opt rows costs json.l17 0.066% and l19 0.026%, text.l17 0.039% and l19 0.044%, jsonreal.l17 0.028% and l19 0.024%, and textreal.l17 and l19 0.003%. Widening it above its window bar reads json.l9 0.107%, text.l9 0.073% and text.l13 0.088% denser against jsonreal.l9 0.031% and jsonreal.l13 0.005% sparser, with textreal at +0.006%, and costs json.l9 4.6% and jsonreal.l9 8.0% of wall. The synthetic gain does not survive on the real axis, which is the axis the splitter would have to win, so the C-side switch measurement of 2026-09-23 stands with an in-tree confirmation on our own parses.

## Scan and insertion

### Speculative uniform scanning

The idea was to scan uniformly, roll back and rescan on a mismatch. It cost text 8%, because 47% of bytes are long runs at block starts and rollback re-hashing doubles the cost. The correct semantics are absorb and continue.

### AVX-512 insertion loop

The idea was to vectorize the 16-or-fewer full-density insertion loop with AVX-512 vpmullq. The hash microbenchmark ran 2.2x faster with no gain on the full loop, because the bottleneck is random store throughput into the 256 KB table, the store floor. Approaches that only optimize hash computation are all ineffective.

This was re-confirmed on 2026-09-11 on the outlined `insert_covered`, with a vpermb 16 B load, 8 lanes, vpmullq, a stack spill and 8 scalar stores. It cost +3.4% instructions against the scalar loop, because the 64 B stack round-trip plus eight extract-loads costs more than the scalar per-position sequence. It was re-confirmed again with a leaner srlv-built-lane variant using 2 u64 loads, vpsrlvq, vpandq, vpmullq and scalar stores. That variant cost +3.6% Ir and moved json.fastest wall from 532 to 504 MiB/s. With at most 2 batches per call and ml at most 16, the dependent vector chain never amortizes. Do not retry.

### Cheaper exact binning

The idea was cheaper exact binning of the gate histogram through wider lanes, u64-load extract feeds or a deeper unroll. It was falsified on paper after perf-annotate on 2026-09-12. The 4-lane loop already runs at the x86 mem-op floor, with 3 mem-ops per byte from a movzbl load and an RMW load plus store, at 3 mem-ops per cycle, giving the measured 1.04 cycles per byte. u64-load extracts trade byte loads for shift uops that LLVM load-narrowing undoes, and unrolling only drops ALU loop overhead off the port-bound path. An exact per-byte count cannot go below 1 RMW per byte, so the pass can only be skipped through the sticky hold, never cheapened.

## Sequence encoding and table selection

### Fastest non-match serial ceiling

The textreal.fastest ST residue after the per-sequence emit trim was decomposed on 2026-11-28 before choosing another pipeline change. The locked matrix read 247 MiB/s at x1.825 and 13,561,072 bytes; the unchanged final build repeated at 247 MiB/s and x1.837 while the reference moved from 451 to 454 MiB/s. One 32 MiB level-1 encode under Callgrind cost 1,643,559,851 Ir: match search and covered insertion took 74.57%, `encode_sequences` 233,717,801 Ir (14.22%), `compress_literals` 121,695,330 Ir (7.40%), fast sequence-table choice 1.60% plus FSE table construction 0.38%, and frame/block feed 1.17%. The literal split was 80,171,514 Ir for Huffman coding and 28,583,210 Ir for the exact histogram. Locked perf-record attribution put sequence emission at 9.24% of wall cycles, Huffman coding at 4.01%, the histogram at 2.17%, and table choice at 1.74%. With the checksum sidecar enabled, eight-encode perf-stat rounds read 247 MiB/s against 248 without it and added about 21.3M aggregate instructions per frame; checksum work is off the critical path on this cell.

No serial replacement outside match search clears a credible 3% whole-cell ceiling. Sequence emission is the only individual non-search term with enough headroom, but the zstd 1.5.7 CLI's `ZSTD_encodeSequences_bmi2` costs 211,542,300 Ir on the same input against our 233,717,801, so complete sequence-kernel parity is worth only 1.35% of our total instructions. Our literal coding plus histogram already costs 108.8M Ir against that reference's 160.3M. Removing staged literals could at most eliminate the 2.17% histogram and part of the 0.88% shared `memcpy` wall term; the resulting sub-3.05% bound includes unrelated copies and does not pay for per-literal-run reverse encoding. A byte-identical scoped-thread literal/sequence overlap probe was also rejected as an ST result: per-block spawning read 237-241 MiB/s against 246-247 for the serial base, and moving entropy work to another core is outside this cell's contract. Keep the packed `SeqWord` and contiguous literal stream; reopen this budget only with a serial dataflow whose measured avoidable work, rather than its enclosing function, exceeds 3%. No encoder source changed, and the final 42-frame bulk and 168-frame stream all-level dumps are byte-identical to the baseline.

### Transition-row prefetch

Prefetching the `encode_sequences` transition row with prefetchT0 raised instructions 3.5% with no cycle improvement. ILP already covers the latency, and the prefetch only adds noise.

### Package-merge buffer reuse

The idea was to reuse the package-merge back-walk buffer with two swapped u32 Vecs instead of a fresh Vec per level, in borrow-iter and drain-iter variants. It removed 9 malloc and free pairs per table, but text fastest and fast Ir rose +0.08 to +0.14% at 1 MiB and the text-4K wall rose +0.5%, within noise. The by-value fresh-Vec pattern of `for id in active` plus `active = next` codegens measurably better, because the move lets LLVM drop buffer state across iterations. Allocation count is not the walk's cost.

### SeqWord 24 to 16 bytes

The idea was to pack `add_nb` into the codes word's high byte and drop the field. json.fast Ir rose +1.12% and text.fast +0.97%, because the packing cost of a width sum and a shift-or lands in the matcher's emit path, whose per-sequence weight exceeds `encode_sequences`'. The consumer only trades one byte load for one shift. Operand-supply savings must not be bought inside a hotter producer.

### choose_tables_fast residue

The -1 formatted fast-row residue was hunted in `choose_tables_fast`'s dictionary-seeded sequence conversion, covering repeat gating, predefined preemption and the treeless cost model against `ZSTD_selectEncodingType`. A per-block decomposition on 2026-09-18 falsified it: sequence sections were 259 B ahead of the CLI, which used 155 blind `set_repeat`s against our cost-picked 116 Rep, 20 Pre and 15 RLE. The entire +2.0% sat in the literals sections, with 24 raw blocks against the CLI's 51 treeless, behind the gates' flat description term. The cost compare is a favorable deviation from C's fast heuristic of `nbSeq < 1000` leading to `set_repeat`. Do not port the blind repeat. The landed fix is the literals-gate repricing in [encoding](../perf/encoding.md).

### Blind repeat on dictionary frames

The idea was to port C's blind repeat of live FSE tables below 1000 sequences to dictionary frames anyway. It ran on 2026-09-18 with the fast rows' `staticFse_nbSeq_max` shortcut on top of the width-4 parse. Fixture holdout on formatted dicts read -3 +101 B and -5 +93 B summed, or +8/+9 B per file. This encoder's parse distributions fit the dict-seeded tables worse than libzstd's own parses do, and C's blind accept wins because its rows emit the parses the dict tables were trained on. Keep the landed three-way cost compare.

### Exact fresh-table pricing

The idea was exact fresh-table pricing in the dictionary-seeded FSE selection, building the normalized table and costing the histogram through its real probabilities instead of the entropy bound plus description term. No decision flips on the fixture's fast rows on 2026-09-18. On these small histograms the bound understates the fresh bitstream by a near-constant margin, so bound against exact moves both contenders together. The landed compare is decision-equal at a fraction of the cost.

### Frame-level table plan

The idea was a frame-level entropy plan: choose the block table modes across a frame's blocks behind a short lookahead instead of taking each block's local greed, so one description is paid and carried while the content holds. libzstd picks every block's sequence and literal tables from that block's own histogram, and this encoder ports the same shape, so the pattern is a hole in both.

The census counts what the descriptions cost. Per-block records of the emitted mode and the description bits actually written, one single-threaded 32 MiB encode per cell, levels 9, 13 and 19 of json, text, jsonreal and textreal, checksums off, on 2026-12-11. A fresh sequence table writes its NCount stream, a repeat table writes nothing, and a fresh literal table writes its weight description. The counters lived behind a temporary feature that is out of the tree, so no encoder path changed.

<!-- prettier-ignore -->
| cell | frame B | blocks | sequences | seq desc B | literal desc B | total desc B | share | seq share | literal share |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| json.l9 | 4,661,008 | 273 | 1,369,223 | 1,434 | 4,104 | 5,538 | 0.119% | 0.031% | 0.088% |
| json.l13 | 4,635,395 | 257 | 1,137,349 | 4,090 | 4,369 | 8,459 | 0.182% | 0.088% | 0.094% |
| json.l19 | 4,519,442 | 318 | 1,119,899 | 6,167 | 1,752 | 7,919 | 0.175% | 0.136% | 0.039% |
| text.l9 | 642,448 | 256 | 196,216 | 1,015 | 1,364 | 2,379 | 0.370% | 0.158% | 0.212% |
| text.l13 | 620,501 | 256 | 184,076 | 1,032 | 1,341 | 2,373 | 0.382% | 0.166% | 0.216% |
| text.l19 | 566,477 | 261 | 198,636 | 1,167 | 1,246 | 2,413 | 0.426% | 0.206% | 0.220% |
| jsonreal.l9 | 2,829,985 | 256 | 664,390 | 13,448 | 17,869 | 31,317 | 1.107% | 0.475% | 0.631% |
| jsonreal.l13 | 2,865,174 | 256 | 665,028 | 12,665 | 18,043 | 30,708 | 1.072% | 0.442% | 0.630% |
| jsonreal.l19 | 2,631,253 | 290 | 723,983 | 15,792 | 14,715 | 30,507 | 1.159% | 0.600% | 0.559% |
| textreal.l9 | 10,388,175 | 256 | 3,000,860 | 13,022 | 21,104 | 34,126 | 0.329% | 0.125% | 0.203% |
| textreal.l13 | 10,031,681 | 256 | 2,777,761 | 12,535 | 21,299 | 33,834 | 0.337% | 0.125% | 0.212% |
| textreal.l19 | 9,111,221 | 273 | 2,960,084 | 14,257 | 19,297 | 33,554 | 0.368% | 0.156% | 0.212% |

The emitted modes, as predefined/fresh/repeat counts over the frame's blocks. The RLE mode never fired, and the literal column counts fresh tables, treeless blocks and blocks whose literals went raw or RLE (`LIT` records exist only past the entropy gate).

<!-- prettier-ignore -->
| cell | LL | ML | OF | literals fresh/treeless/other |
|---|---|---|---|---:|
| json.l9 | 1/39/233 | 1/13/259 | 1/32/240 | 220/52/0 |
| json.l13 | 1/3/253 | 1/89/167 | 1/77/179 | 196/60/0 |
| json.l19 | 1/36/281 | 1/147/170 | 1/25/292 | 174/143/0 |
| text.l9 | 233/23/0 | 233/11/12 | 233/22/1 | 21/2/233 |
| text.l13 | 233/23/0 | 233/12/11 | 233/21/2 | 21/2/233 |
| text.l19 | 233/27/1 | 233/16/12 | 233/25/3 | 26/2/233 |
| jsonreal.l9 | 0/144/112 | 0/174/82 | 0/209/47 | 256/0/0 |
| jsonreal.l13 | 0/141/115 | 0/156/100 | 0/206/50 | 256/0/0 |
| jsonreal.l19 | 0/239/51 | 0/204/86 | 0/237/53 | 289/1/0 |
| textreal.l9 | 0/256/0 | 0/171/85 | 0/252/4 | 256/0/0 |
| textreal.l13 | 0/255/1 | 0/151/105 | 0/253/3 | 256/0/0 |
| textreal.l19 | 0/272/1 | 0/231/42 | 0/265/8 | 273/0/0 |

The whole description budget is 0.12% to 0.18% of a json frame, 0.33% to 0.43% on the text and textreal axes and 1.07% to 1.16% on jsonreal. Its geo-mean over the twelve cells is 0.391%, and that is the plan's ceiling under the impossible assumption that table streams cost nothing: a plan that carries a table over blocks pays at least the block's own table stream cost and pays more wherever the carried table fits the block's histogram worse. The literal side shows the mechanism that caps it. A Huffman code is per symbol, so a table can only carry over a block whose symbols it already codes, and the level-13 cells reject the previous table on 191 of 256 json blocks, 254 of 256 jsonreal and 255 of 256 textreal. A plan that would make the previous literal table cover again has to build it over the frame's union alphabet.

Every override was then measured end to end on the same cells, each one forcing one decision for the whole frame against the landed one:

- Forcing the previous sequence table wherever it covers reads json l9 +1.285%, json l13 +0.059%, text l13 +0.965%, jsonreal l13 +0.560% and textreal l13 +0.271% larger.
- Forcing a fresh sequence table reads +0.014% to +0.249% larger on every measured cell, json l9 +0.249%, json l13 +0.194%, json l19 +0.200%, text +0.026% to +0.033%, jsonreal +0.091% to +0.113%, textreal l9 +0.014%.
- Forcing the predefined sequence table wherever it covers reads json l9 +21.71%, json l13 +18.53%, text l13 +16.07%, jsonreal l13 +9.83% and textreal l13 +16.30% larger.
- Forcing a fresh literal table reads json l9 +0.009% and json l13 +0.017% larger, text l13 -0.006% smaller, and byte-equal on both real axes.
- Building every literal table over the frame's union alphabet, which restores the previous table's coverage, reads json l9 -0.024% and json l13 -0.030% smaller, json l19 +1.082% larger, text -0.001% to +0.041% larger, jsonreal +0.162% to +0.246% larger and textreal +0.006% to +0.025% larger.
- Pricing the fresh sequence table by its measured cost instead of the entropy bound reads +0.004% to +0.110% larger on all twelve cells.

The last override is also the plan's own term made visible: the fresh sequence decisions cost 3 to 79 B more than repeating on their own block by measured cost on json, jsonreal and textreal, so moving every decision to its measured-cheaper side gains at the block and loses the frame, because the following blocks then compare against a stale table. The inter-block term the plan would exploit reads negative on every measured cell, and the two ways to change it, carrying longer or rebuilding sooner, are the two sequence overrides above, both larger.

The plan's remaining form needs block k+1's histogram before block k's tables are written. The encoder stages one block at a time, so that form buffers a second block of sequences and literals per frame in flight, about 1 MiB at 128 KiB blocks, and forks the staging of the slice, stream and MT paths. The ceiling for that change is 0.39% geo-mean before a single stream bit of its own cost, so it stays out.

A min-cost symbol-to-state assignment for the FSE table construction, the second candidate, is size-neutral by construction. An entry's width is its normalized probability's `deltaNbBits`, a per-symbol constant, and the spread only decides which states carry a symbol. No assignment moves one bit of the stream, so the cost dimension of that candidate is decode-side layout alone.

The remaining slice, measured-cost repeat pricing inside a bounded tie band, is priced in [Measured-cost repeat tie band](#measured-cost-repeat-tie-band).

### Measured-cost repeat tie band

The slice priced the repeat-versus-fresh sequence-table decision with the per-block measured fresh cost, paying the extra table build only on blocks whose decision sits inside a tie band. The landed decision compares `H*n + desc_est` against the repeat ideal cost. With one single-threaded bulk encode per cell on the four 32 MiB corpus shapes plus dll100 at levels 3, 9, 13 and 19, checksums off, the estimate misses the measured fresh model `desc_real + sum c*log2(T/q) + L` by +60.2, +31.2, +48.3 and +10.9 bits per block mean, with worst blocks 413, 298, 287 and 1,643 bits over 2,901, 3,225, 2,328 and 16,883 decision points. The error decomposes into the normalization overhead `sum c*log2(T/q) - H*n` at +72.2, +43.6, +51.8 and +28.3 bits mean, the final-state `L` bits at +8.6, +8.2, +8.6 and +7.8, and the description estimate bias `desc_real - desc_est` at -12.0, -12.1, -3.5 and -16.8 bits. The two sides stay in one unit only after the fresh side includes `L` and `desc_real`, both measured per block. The exact serialized model replaces `sum c*log2(T/q)` with the actual per-channel transition bit count plus `acc_log`; its residual against the ideal model reads -61.1, -30.5, -44.6 and -30.9 bits mean and 430, 920, 482 and 426 bits worst, inside a 512-bit band.

Three models were priced end to end on 16 cells (json, text, jsonreal and textreal at levels 3, 9, 13 and 19, bulk single-thread, checksums off), each cell as frame size delta against the landed encoder, negative meaning smaller. dll100 at the same four levels adds the 20th cell.

<!-- prettier-ignore -->
| model | band 8 | band 16 | band 32 | band 64 | band 128 | band 256 | band 512 |
|---|---:|---:|---:|---:|---:|---:|---:|
| entropy bound | +0.00010% | -0.00064% | -0.00162% | -0.00311% | -0.00401% | -0.00440% | -0.00450% |
| exact serialized | - | - | -0.00228% | - | -0.00449% | - | -0.00513% |

The FSE bit-cost model reads -0.00221% at band 512 and at the unbounded band, with its worst cell json.ultra +210 B (+0.00465%). All three sequence models saturate at the 512-bit band: bands 512 and 1e9 emit identical frames on all 16 cells. The 20-cell geo-mean gain is 0.00376% for the entropy-bound model and 0.00432% for the exact serialized model; dll100 moves -134/-197/-199/-103 B and -221/-235/-223/-157 B at levels 3, 9, 13 and 19. The worst cell for the entropy-bound and exact models is json.balanced +241 B (+0.00517%). Exact pricing raises the 16-cell gain from 0.00450% to 0.00513%, so model choice moves the decision ceiling by 0.0006%.

The literal decision was priced the same way. Its landed compare uses the entropy estimate, and exact per-stream byte accounting changes the decision on 14 of 150 tie-band hits over the 16 cells, 10 B of local gain with a worst comparison error of 2 B. The frame delta is +0.00002% on 16 cells, worst json.best +11 B, so the literal tie band is a net regression on these cells.

A 512-bit band already holds every observed flip for all three sequence models. At the current estimate error, the exact per-block decision ceiling is 0.0051% of 16-cell geo-mean gain and 0.0043% including dll100, about 20x below the 0.1% gate. Reopen this slice only if a change to the sequence estimate or the table description model cuts the per-block comparison error by about 20x, which puts the mean error near 3 bits per block; a narrower band, an exact fresh model or an exact serialized fresh model cannot reach the gate. The frame-level table plan records no open slice, so todo `r137-frame-entropy-plan-known-cost` is closed.

R152 lane 7 rebuilt the probe on base `8135cab5` from the landed heuristic path (`r152-tie-band.patch` under `/root/programs/fork/zstdx-targets/r152-entropy/`): when the estimate's repeat and fresh sides are within 512 bits, it builds the fresh normalized table and prices it by `repeat_bit_cost` through that table, its serialized NCount description from `write_table`, and the channel's final-state bits against the repeat table's transition cost plus its final-state bits. The band check is a fixed bit threshold on the existing estimate and adds no state; the patch stays out of the tree.

The 20-cell band census (json, text, jsonreal and textreal at levels 3, 9, 13 and 19 plus dll100 at the same levels, one single-threaded bulk encode per cell, checksums off) reads 11,974 repeat/fresh decision points. Points inside 8/16/32/64/128/256/512 bits read 508/1,140/2,235/4,319/7,046/9,420/10,593, so 88.5% of decision points rebuild a fresh table; the measured compare flips 1,329 decisions (1,178 to repeat, 151 to fresh), 12.5% of the in-band points, and all 20 frames move.

Frame deltas match the earlier entropy-bound model: the 16-cell geo-mean gain is 0.00450% and the 20-cell gain is 0.00376%, with four-level sums -14 B json, -116 B text, -673 B jsonreal, -5,493 B textreal and -633 B dll100. The per-cell range is -2,168 B (-0.01822%, textreal.l3) to +241 B (+0.00517%, json.l9); textreal is denser at all four levels (-2,168/-1,406/-790/-1,129 B) while jsonreal reads -260/-132/-366/+85 B, so the real-axis landing condition fails on jsonreal.l19 (+0.00323%). The gain remains about 80x under the round's 0.3% bar and 20x under the 0.1% gate.

Locked position-balanced interleaved bulk A/B (`prof enc`, core 16, candidate/base median with mean in parentheses, negative means candidate faster) reads textreal.l9 +0.32% (-0.26%), l13 -2.56% (-2.75%), l19 -1.44% (-0.78%), jsonreal.l9 +0.19% (+0.62%), l13 -0.20% (-0.43%), l19 -1.40% (-0.76%), json.l9 -0.31% (-0.05%) and the unaffected text.l9 control 0.00% (-0.03%). The extra table builds sit inside codegen and session noise, and no affected cell regresses 2%. The 21 candidate frames at levels 9, 13 and 19 pass the dump roundtrip gate through both in-process decoders and the zstd CLI.

Verdict: refused, no code lands. `r152-tie-band.patch`, `zstdx-bench-base`, `zstdx-bench-cand`, `zstdx-bench-census` and the `run/` and `log/` records stay under `/root/programs/fork/zstdx-targets/r152-entropy/`. The reopen condition stays a change to the sequence estimate or the table description model that cuts the per-block comparison error near 3 bits mean (about 20x) or a frame whose table descriptions exceed 0.5% of the frame; a real-axis landing also needs the jsonreal.l19 loss removed.

### Unconditional lazy+ selection on multi-block frames

The idea was to port libzstd's unconditional lazy+ exact three-way sequence selection to multi-block no-dict frames at levels 6 and above everywhere, as C runs it. The experiment ran on 2026-09-23. On the 32 MiB corpus, json read l9 +4423, l13 +3179, l17 +2108 and l19 +6037 B, skewed read l13 +33, l17 -9823 and l19 -6926 B in a mixed result, and text l19 +2 B. On 1 MiB json, l9 and l19 read +68/+94 B. This encoder's parses fit repeated tables worse than libzstd's own, the no-dict twin of the dictionary-side finding. The heuristic's rebuild bias is ratio-safe on multi-block frames, and the exact arm stays gated to single-block frames of at most 128 KiB, where only the predefined or fresh choice diverges.

### Sequence-writer arena and branchless forms (R154 lane H)

The sequence writer is the largest entropy kernel on the fast rows. Callgrind on 4 MiB level-3 slices reads `encode_sequences_bmi2` at 34.92M of 159.77M Ir on textreal (21.9 percent, 82.0 Ir per sequence over 425,817 sequences), 10.15M of 58.30M on jsonreal (17.4 percent) and 21.59M of 90.40M on json (23.9 percent). Cycle samples over 32 MiB encodes put the kernel at 16.4 percent on textreal, 15.4 on text and 9.5 on jsonreal at level 3, and 3.35 on textreal at level 9.

Two byte-preserving forms were built on base `2875fd0b`, and neither clears the 2 percent wall bar. Both pack the three channel views into one stack arena per block (`3 * 256` transition u64s plus a zeroed `3 * 512` state u16 area, 9 KiB of copy and clear) so the loop addresses every channel at a fixed offset, and both replace `push_add`'s per-field split with 28-bit wire chunks.

**(a) Arena with an outlined wide path.** The per-sequence width check stays in the loop and the wide path is an outlined `#[cold] #[inline(never)]` helper returning the running state by value. Callgrind reads the textreal slice 152.66M against 159.77M Ir (-4.45 percent) and the kernel 27.68M against 34.92M (-20.7 percent). Three interleaved `perf stat` passes over four 32 MiB encodes read textreal 5.241G to 5.010G instructions (-4.4 percent) and 2.484G to 2.448G cycles (-1.5 percent), json 2.816G to 2.671G instructions (-5.1 percent) with cycles flat at 1.437G against 1.444G. Position-balanced `prof enc 3 4` wall speedups (candidate over base) over six rounds read textreal +1.97 mean / +2.10 median (range +0.76 to +3.45), text +1.10 / +1.14, json -0.03 / 0.00 and jsonreal +0.15 / +0.44.

**(b) Branchless combined path (upper bound).** Dropping the per-sequence width check and the cold call entirely keeps all three tANS states in registers and removes the last state stack spill. Callgrind reads the textreal slice 152.24M (-4.71 percent) and the kernel 27.26M (-21.9 percent), json the slice 90.40M to 86.06M (-4.80 percent). `perf stat` reads textreal 5.241G to 4.996G instructions (-4.7 percent) and 2.510G to 2.453G cycles (-2.3 percent), json 2.816G to 2.663G instructions (-5.4 percent) and 1.428G to 1.405G cycles (-1.6 percent). Six-round wall speedups read textreal +1.78 mean / +1.87 median (range +1.26 to +2.31), text +1.83 / +1.83 (range +0.84 to +2.54), json +1.60 / +1.48 (range +0.37 to +2.60) and jsonreal +0.95 / +0.63 (range +0.63 to +1.90). This form is an upper bound only: it has no width guard, so an add payload past the 56-bit cap would lose bits. The per-block max add width was instrumented over the 32 MiB l3 cells: textreal passes 256 of 256 blocks at max add width 29, json 257 of 257 at 23, jsonreal 172 of 256 with 84 blocks one to four bits over the table-log headroom, so a max-add scan in `choose_tables_fast` or a per-block fallback is required for correctness and would land below this probe.

The same arena copy is a fixed per-block tax of about 9 KiB. On the small band it reverses: five pinned `prof enc` pairs read json-1k l1 -3.26 mean / -2.99 median, text-1k l1 -2.25 / -1.26, json-4k l1 -0.40 / +0.13 and text-4k l3 +1.11 / +0.89. Any landing therefore gates the form above a sequence-count threshold and keeps the stock loop for short blocks.

The general Huffman writer was priced from the same profiles before a packer build. Its instruction share is 2.04 percent on the 4 MiB textreal l3 slice, 3.54 on jsonreal l3, 3.22 on json-4k l1 and 4.11 on text-4k l3, and cycle share is 3.8 percent on textreal l1. The scalar dual-accumulator loop already runs at about 5 instructions per symbol with two table loads and no spills, so even a 2x gather or multi-symbol packer bounds at under 1 percent of wall on the l3 cells and about 1.5 percent on the small cells. That ceiling stays below the bar before its runtime dispatch and per-block pair-table cost.

Verdict: refused, no encoder code lands; the tree stays at `2875fd0b`. The two refused forms are `zstdx-targets/r154-h/c7.patch` (arena plus outlined wide path; safe but state-reload bound) and `zstdx-targets/r154-h/c12.patch` (branchless upper bound; unguarded). Callgrind, perf, wall, small-band and block-width captures stay under `zstdx-targets/r154-h/` in `cg-*`, `ps-*`, `p-c7/`, `p-c12/`, `s-c7/` and `seqstat-*`. Reopen condition: a byte-identical sequence form whose width guard costs at most 0.2 percent of the cell (a matcher-side max add width or a bound that holds all blocks), whose arena copy is gated below short blocks, and which reaches 2 percent wall on textreal.l3 or text.l3 over at least eight position-balanced pairs with l1, l6, l9 and json/jsonreal controls inside noise; or a Huffman writer packer whose instruction cut clears the same bar after its pair-table or gather cost.

## Literals and Huffman

### Big-Huffman-block residue

The +2 to +3 B per big Huffman block residue was hunted as a Huffman stream or tree divergence on 2026-09-16. Weight-table decoding falsified it: block-level description dumps show the streams within 1-2 B and the length assignments equal-cost. The gap was the weight FSE description built by the legacy normalization, and the aligned port is described in [encoding](../perf/encoding.md). The tree-shape tie residual of about 1 B per fresh table, from package-merge against `HUF_buildCTable` ordering, is accepted. Aligning tie-breaks would fork the length assignment for no measurable corpus gain.

### Blind treeless acceptance for literals

The idea was to port libzstd's `HUF_flags_preferRepeat` blind treeless acceptance for literals, which applies to rows below `ZSTD_lazy` and `srcSize <= 1024` in `ZSTD_compressLiterals` and accepts any live covering table after the histogram heuristics. It is the Huffman counterpart of the two FSE blind-repeat falsifications above. The no-dict corpus was byte-identical everywhere the code can fire, over a 5-shape by level-1-to-22 full-ladder dump and a 120-cell sweep including MT and stream. dll100 read l1 +57 B and l2 +56 B, or +0.0001%, and l3 to l5 were identical. The dict holdout formatted rows were all worse: -1 +5 B, -2 +5 B, -4 +4/+5 B and -5 +5 B, while raw-dict and no-dict rows stayed unchanged. A small band of 1K to 64K at fastest and fast over 3 interleaved rounds read geo-mean -0.21% with mixed signs and no speed change.

The blind accept fires exactly where the landed exact treeless-against-fresh comparison already chose a fresh table, so overriding it keeps a worse table. No threshold in the family wins, because a smaller one shrinks toward zero overrides. The exact compare is the family's optimum wherever it is affordable, and it is affordable: our fresh build runs at 0.57x C's own, and the regime is rare without a dict, since 32 MiB shapes produce no block with literals of at most 1 KiB and a live table at any level. The -1 and -2 entropy-side dictionary residue is not the treeless acceptance semantics, as established on 2026-09-21.

### Small-payload gap

The small-payload gap of text 1-64K at +7.5 to +13.7% on l1 and l9 was hunted in the entropy sections: FSE tableLog scaling at low nseq, the predefined-against-fresh bar, the literals reject-floor margins in `compress_literals` and `sampled_gate_rejects`' flat description term, window and table clamping at wLog 10-12, and checksum-flag parity. Frame-parser section diffs on 2026-09-21 falsified it. Sequence sections were at parity on every diffed cell, the reject margins moved at most 10 B, both CLIs default the checksum on with a 4 B constant on both sides, and `adjust_params` already matches `ZSTD_adjustCParams`' clamp. The gap decomposed onto frame shape at +4 B per frame, the srcSize-keyed cParams row, and the l1 parse bars. The entropy side keeps only the tail: literal Huffman descriptions at +6 to +10 B, where the `HUF_optimalTableLog` cap landed, and the json l1 1-4K residue at +29 to +112 pm, from description bytes at tiny sizes, recorded in [encoding](../perf/encoding.md).

## Bit I/O, histograms and dispatch

### Residual byte stores in write_bits_64_cold

Turning the residual bytes of `write_bits_64_cold` into stores made wall clock swing wildly with instructions unchanged. A hotspot below 0.5% is scheduling noise, and the change wrecks instruction layout.

### Histogram counter width

Changing histogram counters from u64 to u32 is flat. On x86, `inc qword` and `inc dword` have identical throughput.

### Removing checks from the Uniform-4 loop

Removing the checks from the Uniform-4 bulk loop cut instructions 19% but cost wall clock 7%. Branch prediction is free, and the microarchitectural change degrades instruction addressing and pipeline scheduling.

### PGO

Profile-guided optimization trained on the full corpus gave zero gain. It is not worth the build-chain complexity.

### Integerizing the entropy pre-check

Integerizing the entropy pre-check left instructions flat. 92% of the time is in the histogram `incq`, and the f64 entropy computation is near 0%.

### Entropy-scratch pooling on random cells

The effect of entropy-scratch pooling on the raw-heavy random cells was measured on 2026-09-16. random-8K wall fell 5% with flat Ir at -0.09%, while random-4K read +0.9% Ir and wall within plus or minus 2%. The movement is a codegen layout shift and not work, because the change touches none of random's paths and raw blocks build no tables. Gate this class of change on Ir plus the json, text and skewed band, and not on single raw-cell wall numbers.

### AVX2 tier for the LDM checksum mask

The idea was an AVX2 tier for the LDM `checksum_mask`, with four quarter-bucket loads and `vpsrlq`, `vpcmpeqq` and `vmovmskpd` per quarter, run on 2026-10-01. On dll100.fast the cell was flat: forced AVX2 read 448, forced scalar 450 and default AVX-512 453 MiB/s, as medians of 6 interleaved same-binary env-flip rounds with overlapping ranges. Ir read -0.30%, from 15.912G to 15.864G per 5 passes, against a total tier gap of -0.83% on the cell. The inherited perf-record attribution of +2.3% of cycles inside `ldm_generate` does not survive to end-to-end wall. The cell's whole SIMD tier spectrum is worth at most 0.8% Ir and 0.7% wall, so no AVX2 kernel lands, and the decode-side sibling reached the same no-tier verdict for its sites. The kernel's unit test matched the scalar mask exactly, so the falsification is cost-side and not correctness-side.

## Residual attribution

### Text Opt and Ultra parser residue

The text Opt and Ultra ratio residue was hunted as a parser-side divergence in the opt price model, match finder, rep injection and backtracking against `zstd_opt.c`. It was falsified by decomposition on 2026-09-16. `seqstats --ref-frame` at l17 and l19 showed 12 sequences differing out of 27k, with the entropy bound 12 B better for us. Block-aligned payload diffs showed the sequence sections byte-identical with +2 B on every near-empty literals block. The residue was `raw_literals`'s hardcoded 20-bit size format, and the landed ladder is in [encoding](../perf/encoding.md). The opt parse is parity-verified against C at the event and byte level, so do not reopen the price-model or finder audit space for this symptom.

# Falsified directions: entropy, checksum and misc

Each entry is backed by A/B data. Re-evaluate only when the premises change (table structure, window, corpus or CPU) and bring new decomposition evidence first. See [benchmarking methodology](../bench/methodology.md) for differential testing and the [index](../negative.md) for the rules.

## Block decisions

### Block-level pre-gate

Sampling whole-block entropy and emitting the block raw on a threshold was meant to skip the scan. A byte histogram cannot distinguish pure randomness from randomness with long-distance repeats, and libzstd applies `suspectUncompressible` only to literals.

### Json.opt density gap

A reference-frame block dump falsified the search/parse hunt: libzstd emits 447 blocks against our 257 because `ZSTD_deriveBlockSplits` cuts nearly every json 128K block at entropy shifts. The missing feature is block splitting gated on `strategy>=btopt && windowLog>=17`, not a parameter. Serialization alignment closed the remaining `-0.31%` to `-0.06%`.

### Post-parse splitter expansion

Widening the post-parse splitter through a C-side parameter-switch A/B over libzstd 1.5.7 on 2026-09-23 reads `0.0000%` net with `ZSTD_c_splitAfterSequences` on every json, text, skewed and dll100 cell at L9, L13, L17 and L19: the sequences-entropy estimator found no net-positive split beyond the default. Remaining json and text deltas are byte-parity residues. Do not retune thresholds or widen the gate.

### Superblock splitting

Porting `ZSTD_compressSuperBlock` sub-block splitting was measured on 2026-10-01. The CLI's superblock output loses on ratio: json 64K `+150/+104/+85/+125 B` at l1/l3/l9/l19 and text 64K likewise. At 1K and 4K it never splits (`estBlockSize < targetCBlockSize`), and its `-7` to `-8 B` win is the single-sub-block literals layout alone, landed as `LitStreams`.

`targetCBlockSize` serves fixed-size transport chunks with `ZSTD_n_MIN` 1340, not ratio. Per-sub-block entropy decisions cost more than shared tables save on every measured shape. The two-block raw-literals-plus-sequences form is dominated by our in-block raw literals section, adding 3 B block header and 1 B empty literals section. Revisit only behind an explicit `targetCBlockSize` API.

### Sub-cap block grids

A 32/64/128 KiB cap sweep on 2026-12-10 held ladder geometry fixed, priced on 7 shapes at levels 1, 3, 9 and 13, recorded in [encoding](../perf/encoding.md). The cap is densest on 27 of 28 cells: `-0.5%` to `-1.9%` per halving on json and text, `-0.1%` to `-1.9%` on the real axes, `-0.03%` to `-0.17%` on skewed and `-0.007%` on random, and fastest outside three readings against 0.6% to 30% wall. The marginal 128 KiB block is worth 4 B on zeros through 14-19 B on text/skewed, 39-44 on json and 65 on jsonreal.l9, so a sub-cap grid pays that per cut with no cell recovering it. `textreal.l1` is the only legal non-monotone cell (2,113 B denser at 64 KiB, 0.016%).

Above the cap is not frameable: a block over 128 KiB fails `Block_Maximum_Size` on decode and cannot be built (ML code 52 match cap in `seq_codes`, 262,143-literal cap in `compress_literals`, raw fallback at 512 KiB). Surviving json cells read `+0.038%` (l3) to `+0.145%` (l13); the l9 `-1.20%` cell is the reach probe's verdict under [Level-9 block-size peak](#level-9-block-size-peak). A per-level cap has the same answer because the cap is the per-level optimum at every level.

### Level-9 block-size peak

A 2026-12-15 bisect overrode the block cap, one 32 MiB bulk single-thread encode per cell with checksums off and l3/l13 controls. The recorded 256 KiB cell resolves a frame-level reach verdict: level-9 json runs `reach_probe`, the 128 KiB frame takes Shrink (W12) and 256 KiB takes Keep (W22). Forcing either verdict separates the families.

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

Shrink is monotone over the legal range, 4,872,635 B at 8 KiB to 4,661,008 B at 128 KiB. Forced Shrink at 256 KiB reads 4,658,169 B, 2,839 B under the 128 KiB cell for 128 fewer blocks, 22 B per block against the description census's 5,538 B on this cell whose 273 counted blocks are the frame's 257 plus the probe's discarded 16-block keep span. Keep reads 4,707,627 B at 128 KiB and 4,717,544 B at 256 KiB, minimum at 64 KiB (4,704,862 B), 12,682 B (0.27%) response to the two halvings. The flip is `FEEDBACK_PROBE`: `feedback_gain_with` measures Keep's entropy-feedback gain over 4 blocks at 128 KiB and 2-3 at 208-256 KiB; gain falls 3.45% to 2.46% and Shrink edge 2.51% to 1.85% against fixed 2% `SHRINK_MARGIN_PCT`. The verdict crosses between 192 and 208 KiB and oscillates on prefix block quantization (208 Keep, 216 Shrink, 224 Keep). Matcher candidates share the split: `catch_up_insertions` runs only after a gated block and all 257 here are compressed; block-anchored literal-price and deferred-position state is bounded by Keep's 0.27% response. Text's level-9 row takes the row twin with no probe and stays monotone (8 KiB 702,247 B, 128 KiB 642,448 B). The legal curve has no peak and stock 128 KiB already takes the denser verdict. Reopen only if a block cap above 128 KiB becomes decodable, where the probe gain estimate needs re-keying to frame block size.

### Pre-split detector beyond its rows

Lifting the row table and opening the 128-symbol alphabet screen was priced on 2026-12-10 on the same 7 shapes/l4 grid with the census build, recorded in [encoding](../perf/encoding.md). Lifting only the row table is byte-identical everywhere, and disabling the detector is byte-identical too: only dll cuts, and real payloads' first four eligible blocks stay under the 128-symbol bar although later blocks reach 136 and 149. Opening the screen moves bytes only where the detector fires and costs jsonreal.l9 +0.284%, jsonreal.l13 +0.278%, text.l13 +0.051% and text.l9 +0.062%, against jsonreal.l1 +0.128%, textreal.l1 +0.067%, text.l1 +0.020% and l3 +0.041% smaller, while losing 6% to 19% wall on json, text and real payloads at l1 and l3. Do not retune the screen bar or widen the row table.

### Post-parse splitter below the opt rows

Widening the landed post-parse splitter past its `Strategy::Opt` gate was priced on 2026-12-10 at levels 9, 13, 17 and 19 on json, text, skewed and the two real payloads, recorded in [encoding](../perf/encoding.md). Disarming it at opt rows costs json.l17 0.066% and l19 0.026%, text.l17 0.039% and l19 0.044%, jsonreal.l17 0.028% and l19 0.024% and textreal.l17/l19 0.003%. Widening above the window bar reads json.l9 0.107%, text.l9 0.073% and text.l13 0.088% denser against jsonreal.l9 0.031% and jsonreal.l13 0.005% sparser and textreal `+0.006%`, while costing json.l9 4.6% and jsonreal.l9 8.0% wall. The synthetic gain does not survive on the real axis; the 2026-09-23 C-side measurement stands.

## Scan and insertion

### Speculative uniform scanning

Scanning uniformly, rolling back and rescanning cost text 8%: 47% of bytes are long runs at block starts and rollback re-hashing doubles the cost. The correct semantics are absorb and continue.

### Small-wide fast const-log reroll (R158 lane M)

A const hash-log 15 instantiation of `start_matching_fast`'s small-src wide plain body, selected on the 32-128 KiB clamped row log, was built on base `fe165907` and measured against the saved base binary on pinned core 16 with eight interleaved rounds. Text-64K l1 read 145.3 to 146.6 us (+1.16% median, +0.52% mean), while the untouched json-64K l1 control read -1.38% and text-1K l1 +0.42% from layout. The runtime-log body has no measured shift cost at this cell; refused.

### Small-wide fast scan and covered-fill forms (R158 lane O)

At `45913a0f` the text-64K l1 cell read 2.97M instructions, 50k L1d load misses and 3.3k branch misses per call against the zstd crate one-shot probe's 1.92M, 23.6k and 566; `start_matching_fast` held 51.2% of cycles and `insert_covered_fast` 23.3%. Four forms were priced on pinned core 16 against the saved base binary. A probe control-flow simplification on top of repcode pair-word reuse cut instructions 1.8% and read +0.04% median wall over 8 rounds. The 32-bit small-wide fold plus pair-word reuse cut instructions 1.5%, branches 4.8% and branch misses 8%, reading text-64K l1 -2.01% on the first 8-round session, -0.67% on a second 10-round session and -1.16% over 24 rounds. Adding the covered-fill duplicate skip (`PRE` const on the outlined fill, skipping 1-2 scan-stored leading positions of short matches) cut instructions 3.7%, branches 10.8% and fill Ir 8.7% with branch misses +3.4%; 12-round wall read text-64K l1 -1.25%, text-1K -1.63%, text-4K -1.19%, json-1K -0.05%, json-4K -0.08%, with controls json-64K +0.35%, text-64K l3 +0.26% and text-1K l3 +0.63%. The small-src level-1 fast H13 table cap (libzstd's <= 128 KiB L1 row) cut L1 misses 29% but raised instructions 1.0% and branch misses 19%, leaving text-64K l1 cycles flat (-0.09% median over 8 rounds) while moving text-8K -2.32%, text-16K -4.11%, text-32K -3.71% and json-64K -1.83% and costing text-64K +1.72% bytes (+1.94% at 128K, still -2.53% against zstd); combined with the fold and skip, 16-round text-64K l1 read -1.14%. A single-range resolve rewrite regressed instructions 0.25%. All forms stayed under the 2% wall bar on the target cell; refused and reverted.

### AVX-512 insertion loop

AVX-512 `vpmullq` vectorization of the 16-or-fewer full-density insertion loop ran 2.2x faster in the hash microbenchmark with no full-loop gain because random store throughput into the 256 KB table is the store floor. Re-confirmed on 2026-09-11 on outlined `insert_covered` with `vpermb` 16 B load, 8 lanes, `vpmullq`, a stack spill and 8 scalar stores: `+3.4%` instructions against scalar. A leaner `srlv`-built-lane variant (2 u64 loads, `vpsrlvq`, `vpandq`, `vpmullq`, scalar stores) cost `+3.6%` Ir and moved json.fastest wall 532 to 504 MiB/s. With at most 2 batches per call and ml at most 16, the dependent vector chain never amortizes. Do not retry.

### Cheaper exact binning

Wider lanes, u64-load extracts or deeper unroll for exact gate-histogram binning were falsified on paper after perf-annotate on 2026-09-12. The 4-lane loop already runs at the x86 mem-op floor, 3 mem-ops per byte from a `movzbl` load plus RMW load/store at 3 per cycle, 1.04 cycles per byte. u64-load extracts trade byte loads for shift uops LLVM load-narrowing undoes; unrolling only drops ALU overhead off the port-bound path. An exact per-byte count cannot go below 1 RMW per byte; skip the pass through the sticky hold, never cheapen it.

### Dfast attached dictionary probe preloads (R158 lane A)

The R157 lane H WIP preloaded the attached dfast dictionary long and short entries (`dict_l0`, `dict_s0`, `dict_l1`) ahead of the repcode and hash probes so the read-only dictionary fallback read overlapped their latency. Pinned-core 16 position-balanced cross-binary A/B, eight interleaved rounds on the 110 KiB formatted dictionary fixture, base `fdf63134`: json 1K L1 +2.6%, json 1K L3 +4.6%, json 4K L1 +0.1%, json 4K L3 +6.1%, text 1K L1 +0.7%, text 1K L3 +5.2%, text 4K L1 +0.1%, text 4K L3 +7.5% (base medians 2.48 to 7.84 us, frame bytes identical). The unconditional dictionary loads add work on live payload slots and the overlap does not pay; refused.

### Fast attached covered-fill prefill skip (R158 lane H)

The attached fast covered fill re-indexes the probed pair's positions that the scan stored just before the probe. Skipping that leading prefix (`prefill` 1 or 2 in dense spans, with the final duplicate store dropped) was built and byte-verified. `perf record` on json 4 KiB level 1 moved the fill function from 16.9% to 15.1% of cycles while the scan rose from 35.9% to 39.5% and total cycles moved from 2.196G to 2.245G. Pinned-core 16 position-balanced cross-binary A/B, eight interleaved rounds on the 110 KiB formatted dictionary fixture, base `dictprobe-cand` (constant-log attach, no prefill) to the prefill build: json 1K L1 2515 to 2531 ns (+1.4% median, +0.8% mean), json 4K L1 7006 to 7162 (+2.1%, +2.1%), text 1K L1 3600 to 3627 (+1.6%, +0.9%), text 4K L1 7254 to 7402 (+2.4%, +3.8%), frame bytes identical. The prefill branch inlined into every scan emit site costs more than the saved stores; refused.

## Sequence encoding and table selection

### Fastest non-match serial ceiling

The textreal.fastest ST residue after the per-sequence emit trim was decomposed on 2026-11-28: locked matrix 247 MiB/s at x1.825 and 13,561,072 B, final build 247 at x1.837 while reference moved 451 to 454. One 32 MiB l1 Callgrind encode cost 1,643,559,851 Ir: match search plus covered insertion 74.57%, `encode_sequences` 233,717,801 Ir (14.22%), `compress_literals` 121,695,330 (7.40%), fast sequence-table choice 1.60% plus FSE table construction 0.38%, frame/block feed 1.17%. Literals split into 80,171,514 Ir Huffman coding and 28,583,210 exact histogram. Locked perf-record: sequence emission 9.24% of wall cycles, Huffman 4.01%, histogram 2.17%, table choice 1.74%. Checksum sidecar enabled: eight perf-stat rounds 247 against 248 MiB/s and about 21.3M aggregate instructions per frame extra; checksum work is off the critical path.

No serial replacement outside match search clears a credible 3% whole-cell ceiling. Sequence emission is the only non-search term with headroom, but zstd 1.5.7's `ZSTD_encodeSequences_bmi2` costs 211,542,300 Ir against our 233,717,801, worth only 1.35% of total instructions. Our literal coding plus histogram already costs 108.8M Ir against reference 160.3M. Removing staged literals could at most eliminate the 2.17% histogram and part of the 0.88% shared `memcpy` term; the sub-3.05% bound includes unrelated copies and misses per-literal-run reverse encoding cost. Scoped-thread literal/sequence overlap read 237-241 against 246-247 serial, and moving entropy work to another core is outside this cell's contract. Keep packed `SeqWord` and contiguous literal stream. Reopen only with a serial dataflow whose measured avoidable work exceeds 3%. No encoder source changed; 42-frame bulk and 168-frame stream all-level dumps byte-identical.

### Transition-row prefetch

Prefetching the `encode_sequences` transition row with prefetchT0 raised instructions 3.5% with no cycle improvement; ILP already covers latency.

### Package-merge buffer reuse

Reusing the package-merge back-walk buffer with two swapped u32 Vecs instead of a fresh Vec per level (borrow-iter and drain-iter variants) removed 9 malloc/free pairs per table, but text fastest/fast Ir rose `+0.08` to `+0.14%` at 1 MiB and text-4K wall `+0.5%`, within noise. The by-value fresh-Vec pattern `for id in active` plus `active = next` codegens better because the move drops buffer state across iterations. Allocation count is not the walk's cost.

### SeqWord 24 to 16 bytes

Packing `add_nb` into the codes word's high byte raised json.fast Ir `+1.12%` and text.fast `+0.97%`, because packing cost lands in the hotter matcher emit path. The consumer only trades one byte load for one shift. Operand-supply savings must not be bought inside a hotter producer.

### choose_tables_fast residue

A 2026-09-18 per-block decomposition falsified the -1 formatted fast-row residue in dictionary-seeded sequence conversion: sequence sections were 259 B ahead of the CLI, which used 155 blind `set_repeat` against our cost-picked 116 Rep, 20 Pre and 15 RLE. The `+2.0%` sat in literals, with 24 raw blocks against CLI 51 treeless, behind the gates' flat description term. The cost compare is a favorable deviation from C's `nbSeq < 1000` heuristic. Do not port blind repeat; landed fix is the literals-gate repricing in [encoding](../perf/encoding.md).

### Blind repeat on dictionary frames

Porting C's blind repeat below 1000 sequences to dictionary frames with the fast rows' `staticFse_nbSeq_max` shortcut on top of the width-4 parse was measured on 2026-09-18: formatted-dict holdout `-3 +101 B` and `-5 +93 B` summed, `+8/+9 B` per file. Our parse distributions fit dict-seeded tables worse than libzstd's, and C's blind accept wins because its rows emit the parses the tables were trained on. Keep the landed three-way cost compare.

### Exact fresh-table pricing

Exact fresh-table pricing (real probabilities instead of entropy bound plus description term) flips no fast-row decision on the fixture on 2026-09-18. On small histograms the bound understates the fresh bitstream by a near-constant margin, moving both contenders together. Landed compare is decision-equal at lower cost.

### Frame-level table plan

A frame-level plan choosing block table modes behind a short lookahead was counted on 2026-12-11 (one single-threaded 32 MiB encode per cell at levels 9/13/19 of json, text, jsonreal, textreal, checksums off). Counters lived behind a temporary out-of-tree feature; no encoder path changed.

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

Emitted modes as predefined/fresh/repeat counts; RLE never fired. Literal column counts fresh/treeless/other (`LIT` records exist only past the entropy gate).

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

The whole description budget is 0.12-0.18% of a json frame, 0.33-0.43% on text/textreal and 1.07-1.16% on jsonreal; 12-cell geo-mean 0.391%, the plan's ceiling assuming zero-cost streams. A Huffman code is per symbol, so a table carries only over a block whose symbols it codes; level-13 cells reject the previous literal table on 191/256 json blocks, 254/256 jsonreal and 255/256 textreal. Restoring coverage requires building the table over the frame's union alphabet.

Every override was measured end to end, each forcing one decision for the whole frame:

- Previous sequence table wherever it covers: json l9 +1.285%, json l13 +0.059%, text l13 +0.965%, jsonreal l13 +0.560%, textreal l13 +0.271% larger.
- Fresh sequence table: +0.014% to +0.249% larger on every cell (json l9 +0.249%, l13 +0.194%, l19 +0.200%, text +0.026% to +0.033%, jsonreal +0.091% to +0.113%, textreal l9 +0.014%).
- Predefined sequence table wherever it covers: json l9 +21.71%, json l13 +18.53%, text l13 +16.07%, jsonreal l13 +9.83%, textreal l13 +16.30% larger.
- Fresh literal table: json l9 +0.009%, l13 +0.017%, text l13 -0.006%, byte-equal on both real axes.
- Every literal table over the frame's union alphabet: json l9 -0.024%, l13 -0.030%, l19 +1.082%, text -0.001% to +0.041%, jsonreal +0.162% to +0.246%, textreal +0.006% to +0.025%.
- Fresh sequence table priced by measured cost instead of entropy bound: +0.004% to +0.110% larger on all twelve cells.

The last override exposes the plan's term: fresh sequence decisions cost 3-79 B more than repeating on their own block by measured cost on json, jsonreal and textreal, so moving every decision to its measured-cheaper side gains at the block and loses the frame as later blocks compare against a stale table. The inter-block term reads negative on every cell; carrying longer or rebuilding sooner are the two sequence overrides above, both larger.

The remaining form needs block k+1's histogram before block k's tables are written; with one-block staging it buffers a second block per frame in flight (about 1 MiB at 128 KiB blocks) and forks slice/stream/MT staging. Its ceiling is 0.39% geo-mean before any stream cost, so it stays out. A min-cost symbol-to-state FSE assignment is size-neutral: entry width is the per-symbol `deltaNbBits` constant and the spread only picks which states carry a symbol. The remaining slice, measured-cost repeat pricing inside a bounded tie band, follows.

### Measured-cost repeat tie band

The slice priced repeat-vs-fresh sequence-table selection with per-block measured fresh cost, building fresh only on tie-band blocks. Landed decision compares `H*n + desc_est` against repeat ideal cost. One ST bulk encode per cell on four 32 MiB shapes plus dll100 at levels 3/9/13/19, checksums off: estimate misses measured fresh model `desc_real + sum c*log2(T/q) + L` by +60.2, +31.2, +48.3 and +10.9 bits per block mean, worst blocks 413, 298, 287 and 1,643 bits over 2,901, 3,225, 2,328 and 16,883 decision points. Error decomposes into normalization overhead `sum c*log2(T/q) - H*n` (+72.2, +43.6, +51.8, +28.3 bits), final-state `L` (+8.6, +8.2, +8.6, +7.8) and bias `desc_real - desc_est` (-12.0, -12.1, -3.5, -16.8). Both sides need `L` and `desc_real` measured per block. Exact serialized model replaces `sum c*log2(T/q)` with per-channel transition bit count plus `acc_log`; residual reads -61.1, -30.5, -44.6, -30.9 bits mean and 430, 920, 482, 426 bits worst, inside a 512-bit band.

Three models priced end to end on 16 cells (json, text, jsonreal, textreal at levels 3/9/13/19, bulk ST, checksums off), each cell as frame size delta against landed encoder (negative means smaller); dll100 adds a 20th cell.

| model | band 8 | band 16 | band 32 | band 64 | band 128 | band 256 | band 512 |
|---|---:|---:|---:|---:|---:|---:|---:|
| entropy bound | +0.00010% | -0.00064% | -0.00162% | -0.00311% | -0.00401% | -0.00440% | -0.00450% |
| exact serialized | - | - | -0.00228% | - | -0.00449% | - | -0.00513% |

FSE bit-cost model reads -0.00221% at band 512 and unbounded, worst json.ultra +210 B (+0.00465%). All three models saturate at 512 bits (bands 512 and 1e9 emit identical frames on all 16 cells). 20-cell geo-mean gain 0.00376% (entropy) and 0.00432% (exact serialized); dll100 moves -134/-197/-199/-103 B and -221/-235/-223/-157 B at l3/9/13/19. Worst cell both is json.balanced +241 B (+0.00517%). Exact pricing raises 16-cell gain 0.00450% to 0.00513%, moving the decision ceiling 0.0006%.

Literal decision priced the same way: landed entropy estimate changes decision on 14 of 150 tie-band hits over 16 cells, 10 B local gain, worst comparison error 2 B, frame delta +0.00002% on 16 cells, worst json.best +11 B, so literal tie band is a net regression. A 512-bit band holds every observed flip for all three sequence models. Exact per-block decision ceiling is 0.0051% of 16-cell geo-mean gain (0.0043% including dll100), about 20x below the 0.1% gate. Reopen only if an estimate or table-description change cuts per-block comparison error about 20x to near 3 bits mean; a narrower band or exact fresh model cannot reach it. Todo `r137-frame-entropy-plan-known-cost` is closed.

R152 lane 7 rebuilt the probe on base `8135cab5` from the landed heuristic path (`r152-tie-band.patch` under `/root/programs/fork/zstdx-targets/r152-entropy/`): within 512 bits it builds the fresh normalized table and prices it by `repeat_bit_cost`, its serialized NCount description from `write_table`, and final-state bits against repeat's transition plus final-state bits. The band check is a fixed threshold with no state; patch stays out of tree.

The 20-cell band census (same shapes/levels plus dll100, checksums off) reads 11,974 decision points; inside 8/16/32/64/128/256/512 bits read 508/1,140/2,235/4,319/7,046/9,420/10,593, so 88.5% rebuild fresh. Measured compare flips 1,329 decisions (1,178 to repeat, 151 to fresh), 12.5% of in-band points, and all 20 frames move. Frame deltas match the earlier model: 16-cell geo-mean 0.00450%, 20-cell 0.00376%, four-level sums -14 B json, -116 B text, -673 B jsonreal, -5,493 B textreal, -633 B dll100. Per-cell range -2,168 B (-0.01822%, textreal.l3) to +241 B (+0.00517%, json.l9); textreal denser at all four levels (-2,168/-1,406/-790/-1,129 B), jsonreal -260/-132/-366/+85 B, so real-axis landing fails on jsonreal.l19 (+0.00323%). Gain stays about 80x under the 0.3% bar and 20x under 0.1% gate.

Locked position-balanced interleaved bulk A/B (`prof enc`, core 16, candidate/base median with mean in parentheses, negative = faster): textreal.l9 +0.32% (-0.26%), l13 -2.56% (-2.75%), l19 -1.44% (-0.78%), jsonreal.l9 +0.19% (+0.62%), l13 -0.20% (-0.43%), l19 -1.40% (-0.76%), json.l9 -0.31% (-0.05%), text.l9 control 0.00% (-0.03%). Extra table builds sit inside codegen/session noise; no affected cell regresses 2%. The 21 candidate frames at levels 9/13/19 pass dump roundtrip through both in-process decoders and zstd CLI.

Verdict: refused, no code lands. `r152-tie-band.patch`, `zstdx-bench-base`, `zstdx-bench-cand`, `zstdx-bench-census` and `run/`/`log/` stay under `/root/programs/fork/zstdx-targets/r152-entropy/`. Reopen on a sequence estimate or description model change cutting per-block comparison error near 3 bits mean (~20x), or a frame whose table descriptions exceed 0.5% of frame; a real-axis landing also needs the jsonreal.l19 loss removed.

### Unconditional lazy+ selection on multi-block frames

Porting libzstd's unconditional lazy+ exact three-way selection to multi-block no-dict frames at levels 6+ everywhere was measured 2026-09-23. 32 MiB corpus: json l9 +4423, l13 +3179, l17 +2108, l19 +6037 B; skewed l13 +33, l17 -9823, l19 -6926 B; text l19 +2 B; 1 MiB json l9 +68, l19 +94 B. Our parses fit repeated tables worse, the no-dict twin of the dictionary finding. The heuristic's rebuild bias is ratio-safe on multi-block frames; exact arm stays gated to single-block frames of at most 128 KiB, where only predefined/fresh diverges.

### Sequence-writer arena and branchless forms (R154 lane H)

The sequence writer is the largest entropy kernel on fast rows. Callgrind on 4 MiB l3 slices: `encode_sequences_bmi2` 34.92M of 159.77M Ir on textreal (21.9%, 82.0 Ir/sequence over 425,817), 10.15M of 58.30M jsonreal (17.4%), 21.59M of 90.40M json (23.9%). Cycle samples over 32 MiB puts it at 16.4% textreal, 15.4 text, 9.5 jsonreal at l3, 3.35 textreal at l9.

Two byte-preserving forms were built on base `2875fd0b`, neither clears 2% wall. Both pack three channel views into one stack arena per block (`3 * 256` transition u64s plus zeroed `3 * 512` state u16 area, 9 KiB copy/clear), and replace `push_add`'s per-field split with 28-bit wire chunks.

**(a) Arena with outlined wide path.** Width check stays in loop, wide path is `#[cold] #[inline(never)]` returning state by value. Callgrind textreal slice 152.66M against 159.77M Ir (-4.45%), kernel 27.68M against 34.92M (-20.7%). Three interleaved `perf stat` passes over four 32 MiB encodes: textreal 5.241G to 5.010G instructions (-4.4%), 2.484G to 2.448G cycles (-1.5%); json 2.816G to 2.671G instructions (-5.1%), cycles flat 1.437G against 1.444G. Six-round position-balanced `prof enc 3 4` speedups: textreal +1.97 mean / +2.10 median (range +0.76 to +3.45), text +1.10/+1.14, json -0.03/0.00, jsonreal +0.15/+0.44.

**(b) Branchless combined path (upper bound).** Dropping width check and cold call keeps three tANS states in registers and removes last state spill. Callgrind textreal slice 152.24M (-4.71%), kernel 27.26M (-21.9%), json slice 90.40M to 86.06M (-4.80%). `perf stat`: textreal 5.241G to 4.996G instructions (-4.7%), 2.510G to 2.453G cycles (-2.3%); json 2.816G to 2.663G instructions (-5.4%), 1.428G to 1.405G cycles (-1.6%). Six-round wall speedups: textreal +1.78/+1.87 median (range +1.26 to +2.31), text +1.83/+1.83 (+0.84 to +2.54), json +1.60/+1.48 (+0.37 to +2.60), jsonreal +0.95/+0.63 (+0.63 to +1.90). Upper bound only: no width guard, so an add payload past 56 bits loses bits. Per-block max add width on 32 MiB l3 cells: textreal 256/256 at 29, json 257/257 at 23, jsonreal 172/256 with 84 blocks one to four bits over table-log headroom. A max-add scan in `choose_tables_fast` or per-block fallback is required and would land below this probe.

The arena copy is a fixed ~9 KiB per-block tax; on small band it reverses: five pinned `prof enc` pairs json-1k l1 -3.26 mean/-2.99 median, text-1k l1 -2.25/-1.26, json-4k l1 -0.40/+0.13, text-4k l3 +1.11/+0.89. Any landing gates above a sequence-count threshold and keeps stock loop for short blocks.

The general Huffman writer was priced from the same profiles: instruction share 2.04% on 4 MiB textreal l3, 3.54 jsonreal l3, 3.22 json-4k l1, 4.11 text-4k l3, cycle share 3.8% on textreal l1. The scalar dual-accumulator loop already runs about 5 instructions per symbol with two table loads and no spills, so a 2x gather or multi-symbol packer bounds under 1% wall on l3 cells and about 1.5% on small cells, below bar before runtime dispatch and pair-table cost.

Verdict: refused, no encoder code lands; tree stays `2875fd0b`. Forms `zstdx-targets/r154-h/c7.patch` (arena plus outlined wide path; safe but state-reload bound) and `zstdx-targets/r154-h/c12.patch` (branchless upper bound; unguarded). Captures stay under `zstdx-targets/r154-h/` in `cg-*`, `ps-*`, `p-c7/`, `p-c12/`, `s-c7/`, `seqstat-*`. Reopen on a byte-identical sequence form whose width guard costs at most 0.2% of the cell, arena copy gated below short blocks, and reaching 2% wall on textreal.l3 or text.l3 over at least eight position-balanced pairs with l1/l6/l9 and json/jsonreal controls in noise; or a Huffman writer packer clearing that bar after pair-table/gather cost.

R157 lane J met this reopen condition on base `3523a0fc` and landed the guarded combined writer. The form is byte-identical on the 28-frame level 1, 3, 6 and 9 dump, its AVX-512 max-add guard reads +0.16 percent of `textreal.l3` cell Ir and +0.19 percent of `json.l3`, blocks below 512 sequences keep the stock loop, and pinned-core tourbillon `--compare-bin` pairs read `textreal.l3` -3.98 percent confirmed (-4.16 percent confirmation) and -2.57 percent confirmed (-2.10). The 16 s control session puts every l1, l6 and l9 control's settled draw inside 0.9 percent. The record is in [encoding](../perf/encoding.md), "Combined arena writer (R157 lane J)".

## Literals and Huffman

### Big-Huffman-block residue

The +2 to +3 B per big Huffman block residue was hunted as a stream/tree divergence on 2026-09-16. Weight-table decoding falsified it: description dumps show streams within 1-2 B and equal-cost length assignments. The gap was the weight FSE description built by legacy normalization, aligned in [encoding](../perf/encoding.md). The ~1 B per fresh table tree-shape tie between package-merge and `HUF_buildCTable` ordering is accepted; aligning tie-breaks forks length assignment for no measurable corpus gain.

### Blind treeless acceptance for literals

Porting libzstd's `HUF_flags_preferRepeat` blind treeless acceptance (below `ZSTD_lazy`, `srcSize <= 1024` in `ZSTD_compressLiterals`) is the Huffman counterpart of the FSE blind-repeat falsifications. The no-dict corpus was byte-identical everywhere it can fire over a 5-shape by level-1-to-22 full-ladder dump and a 120-cell sweep with MT and stream. dll100 l1 +57 B, l2 +56 B (+0.0001%), l3-l5 identical. Formatted-dict holdout rows were all worse: -1 +5 B, -2 +5 B, -4 +4/+5 B, -5 +5 B, while raw-dict and no-dict rows stayed unchanged. 1K-64K small band at fastest/fast over 3 interleaved rounds: geo-mean -0.21%, mixed signs, no speed change.

The blind accept fires exactly where the landed exact treeless-against-fresh comparison chose fresh, so overriding keeps a worse table. No threshold wins because smaller shrinks toward zero overrides. Exact compare is optimal wherever affordable, and it is affordable: our fresh build runs at 0.57x C's, and the regime is rare without a dict (32 MiB shapes produce no block with literals at most 1 KiB and a live table at any level). The -1 and -2 entropy-side dictionary residue is not treeless acceptance semantics (2026-09-21).

### Small-payload gap

Text 1-64K at +7.5% to +13.7% on l1/l9 was hunted in entropy sections: FSE tableLog scaling at low nseq, predefined-against-fresh bar, literals reject-floor margins in `compress_literals` and `sampled_gate_rejects`' flat description term, window/table clamping at wLog 10-12, checksum-flag parity. Frame-parser section diffs on 2026-09-21 falsified it: sequence sections at parity, reject margins moved at most 10 B, both CLIs default checksum on with 4 B constant, `adjust_params` already matches `ZSTD_adjustCParams` clamp. Gap decomposed onto frame shape at +4 B/frame, srcSize-keyed cParams row and l1 parse bars. Entropy keeps only the tail: literal Huffman descriptions +6 to +10 B, where `HUF_optimalTableLog` cap landed, and json l1 1-4K residue +29 to +112 pm from description bytes at tiny sizes, recorded in [encoding](../perf/encoding.md).

### Shared entropy restore skips on dictionary small cells (R158 lane A)

The R157 lane H WIP skipped redundant `Arc::clone` calls in seed restore when the live entropy slot or dictionary attach already shared the same pointer, skipped clearing empty tree buffers on non-tree family restores, and skipped copying empty row heads. Pinned-core 16 position-balanced cross-binary A/B, eight interleaved rounds on the 110 KiB formatted dictionary fixture, base `fdf63134`: json 1K L1 -0.2%, json 1K L3 +0.1%, json 4K L1 -1.0%, json 4K L3 -0.3%, text 1K L1 -0.1%, text 1K L3 -0.3%, text 4K L1 -0.7%, text 4K L3 +0.2% (median ratios 0.993 to 1.003, frame bytes identical). Restore holds 0.35% to 1.5% of cycles after the R156/R157 entropy attach, so pointer refcounts and empty-buffer moves do not hold a 2% cell; refused.

## Bit I/O, histograms and dispatch

### Residual byte stores in write_bits_64_cold

Turning residual bytes of `write_bits_64_cold` into stores made wall swing wildly with unchanged instructions; a hotspot below 0.5% is scheduling noise and the change wrecks instruction layout.

### Histogram counter width

u64 to u32 histogram counters is flat: x86 `inc qword` and `inc dword` have identical throughput.

### Removing checks from the Uniform-4 loop

Removing checks from the Uniform-4 bulk loop cut instructions 19% but cost 7% wall; branch prediction is free and the change degrades addressing/scheduling.

### PGO

Profile-guided optimization trained on the full corpus gave zero gain and is not worth build-chain complexity.

### Integerizing the entropy pre-check

Integerizing the entropy pre-check left instructions flat: 92% of time is histogram `incq`, and f64 entropy computation is near 0%.

### Entropy-scratch pooling on random cells

Entropy-scratch pooling on random cells was measured 2026-09-16: random-8K wall -5% with flat Ir (-0.09%), random-4K +0.9% Ir and wall within ±2%. Movement is a codegen layout shift, not work: the change touches none of random's paths and raw blocks build no tables. Gate this class on Ir plus json/text/skewed band, not single raw-cell wall numbers.

### AVX2 tier for the LDM checksum mask

AVX2 tier for LDM `checksum_mask` (four quarter-bucket loads plus `vpsrlq`, `vpcmpeqq`, `vmovmskpd`) was tested 2026-10-01. On dll100.fast the cell was flat: forced AVX2 448, forced scalar 450, default AVX-512 453 MiB/s (medians of 6 interleaved env-flip rounds, overlapping ranges). Ir -0.30% (15.912G to 15.864G per 5 passes) against total tier gap -0.83% on cell. Perf-record attribution of +2.3% cycles inside `ldm_generate` does not survive to end-to-end wall. SIMD tier spectrum is worth at most 0.8% Ir and 0.7% wall, so no AVX2 kernel lands; decode-side sibling reached the same verdict. Unit test matched scalar mask exactly, so the falsification is cost-side.

### Shared entropy build form refusals (R158 lane V)

Two byte-preserving forms built on base `e0a509fe` were priced with callgrind and refused. Replacing `build_from_weights_slice`'s sorted symbol scatter with per-weight running codes in one symbol pass (storing each bucket's first code and incrementing per live symbol) raised build instructions per 4 KiB block from 2,031 to 2,234 on json 1 KiB l1, 2,012 to 2,242 on json 4 KiB l3, 2,406 to 2,736 on text 1 KiB l1 and 3,451 to 4,036 on text 4 KiB l3; the extra per-symbol code load, store and bit-width computation cost more than the removed scatter loop. The change was reverted. A BMI2 target-feature copy of `write_ncount` with one flush per symbol raised `write_ncount` instructions per block from 3,286 to 3,450 on text 4 KiB l3 and from 3,231 to 3,382 on json 4 KiB l3; the per-call feature dispatch and duplicated code shape outweighed the `shlx` shift-count moves, so the change was reverted and `write_ncount` carries no lane change.

## Residual attribution

### Text Opt and Ultra parser residue

Text Opt/Ultra ratio residue was hunted as parser divergence in opt price model, match finder, rep injection and backtracking against `zstd_opt.c`; decomposition falsified it 2026-09-16. `seqstats --ref-frame` at l17/l19 showed 12 sequences differing out of 27k with the entropy bound 12 B better for us; block-aligned payload diffs showed sequence sections byte-identical with +2 B on every near-empty literals block. Residue was `raw_literals`'s hardcoded 20-bit size format, landed in [encoding](../perf/encoding.md). Opt parse is parity-verified against C at event and byte level; do not reopen price-model or finder audit for this symptom.

### Shared entropy build residue forms (R158 lane AA)

Four byte-preserving forms on base `a6ad4bcf` were priced with callgrind on the current tree and refused. The clean-binary per-call totals are json 1 KiB l1 56,312, text 1 KiB l1 91,783, json 4 KiB l1 160,619 and text 4 KiB l3 241,014. (1) Replacing the dead-alphabet scan in `build_from_weights_slice`'s scatter pass with the plan's live symbol list cut 427, 350, 419 and 740 instructions per call, so `build_from_weights_slice` read 2,031 to 1,604 on json 1 KiB l1, 2,406 to 2,056 on text 1 KiB l1, 2,007 to 1,588 on json 4 KiB l1 and 3,451 to 2,711 on text 4 KiB l3. (2) Reordering `take_lowest` updates with wrapping arithmetic, replacing the bounds-checked `set_max_height` hot loops with unchecked accesses and adding `#[repr(align(8))]` to `NodeElt` cut `build_lengths_weights_into` by 110, 332, 278 and 427 instructions per call. (3) Const accuracy-log weight FSE table builders for logs 5 and 6 removed 64, 65, 63 and 66 instructions per call from `build_table_from_probabilities_into_no_low`; the log-6 BMI2 weight body matched the log-5 body on core cells only as completeness because weight descriptions with five or more weights all normalize to log 5. (4) A sparse rank-bitset walk replacing `huf_sort`'s dense suffix loop cut 151 instructions on json 4 KiB l1 and 208 on text 4 KiB l3, and regressed 136 on json 1 KiB l1 and 17 on text 1 KiB l1 where the rank range is short, so it was dropped before the combined run.

The combined candidate read 56,312 to 55,725 (-1.04 percent) on json 1 KiB l1, 91,783 to 91,050 (-0.80) on text 1 KiB l1, 160,619 to 159,872 (-0.46) on json 4 KiB l1 and 241,014 to 239,794 (-0.51) on text 4 KiB l3. The lane V fold converted its 3.8 to 6.9 percent instruction cuts into about 2 percent median wall across the eight 1 KiB and 4 KiB cells, so a 0.5 to 1.0 percent cut stays well under the 2 percent wall bar. The candidate was not wall-timed or dump-gated and the tree was reverted. On 32 MiB text l3 the whole literal table group is about 0.82 percent of 791.3M instructions, and the fresh/previous decision accounts for under 10K instructions across 21 calls (`literal_reuse_decision` 777, `desc_length_floor` 8,981), so that decision holds no wall lever. Wall timing of the landed fold on the 32 MiB l3 cells (base `e0a509fe` to `a6ad4bcf`, locked `lanes --compare-bin`, 8 s budget, at least 8 samples) read `bulk/json/l3` +0.15 percent unchanged, `bulk/text/l3` -0.68 percent inconclusive at the cap and `bulk/jsonreal/l3` -1.11 percent inconclusive at the cap. Artifacts are under `/root/programs/fork/zstdx-targets/r158-aa/`.

## Dictionary opt long compare form (R158 lane R)

The dictionary small-payload opt rows take the long compare form's slice kernel for compares that pass the 64-byte switch. A pointer-form long variant (`compare_from_opt` with `count_from_long` fallback, gated to the dictionary profiles) read on pinned core 16, four interleaved rounds, base `cand5` to the variant: json 1 KiB L13 -0.8%, json 4 KiB L13 -0.6%, text 1 KiB L13 +1.2%, text 4 KiB L13 +0.4% and json 4 KiB L15 -0.2%, every frame byte identical. The opt tree compares against the dense dictionary resolve inside the first primed words, so the kernel path does not pay and the extra form costs text comparisons; the variant was reverted and no code landed.

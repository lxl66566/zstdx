# Decode Gap Against libzstd

This page answers where the single-thread decode gap against libzstd came from, what closed it, and what remains. The x notation is our time divided by the reference time, so values above 1 mean we are slower. The reference is libzstd, through the zstd crate in the matrix, where zstd-sys 2.2.0 resolves it to 1.6.0 as a gcc build, and as a locally built 1.5.7 static library in the solo measurements, which the compiler differential builds twice.

## The reference-compiler differential

Until 2026-11-02 the fused sequence loop read x1.17 to 1.38 on json, skewed and dll. Rounds of single-change experiments had left it marked as a floor, because every instruction cut lost cycles to a register-allocation re-roll. The differential that broke this built libzstd 1.5.7's decoder twice from the same source, once with gcc 16.2 and once with clang 21.1.8, both at `-O3`, and timed both against zstdx on one pinned core. The table reads bulk decode into a reused buffer, best of 25, in MiB/s.

| frame | libzstd gcc | libzstd clang | zstdx before |
|---|---:|---:|---:|
| json.zst3 | 1808 | 1724 | 1500 |
| skewed.zst3 | 1575 | 1528 | 1282 |
| dll100.zst3 | 1645 | 1574 | 1269 |
| json.zst19 | 2622 | 2467 | 2315 |

Clang costs libzstd only 3% to 6%, while zstdx trailed the clang build by 14% to 19%. LLVM therefore compiles libzstd's loop structure well, and the gap belonged to our structure, not to the backend. Per-decode `perf stat` deltas against the clang build put zstdx at 1.24x the cycles and 1.13x the instructions on json.zst3, and at 1.25x and 1.22x on dll100.zst3. Branch misses were 1.78x and 1.72x, about 30% of the cycle gap at roughly 13 cycles each. The largest miss source was a branch on `ll > 0` ahead of the literal copy. json averages 0.63 literals per sequence, so that branch is close to a coin flip, and libzstd has no such branch.

## The libzstd-shaped loop

`execute_decoded_flat_inner` now follows `ZSTD_decompressSequences_body` as one structure:

- Each entry is read field by field through `EntryRef`, in libzstd's `ZSTD_seqSymbol` order.
- Repcodes resolve while decoding, through the `ofBits > 1` real-offset branch, and the history lives in locals for the block.
- Each add-bits field is a separate read behind a zero-width branch. A mid-sequence reload fires at 31 total bits.
- Literals copy 16 bytes unconditionally, and a zero length leaves garbage that the match overwrites.
- One combined check, literals past their end or a sequence end past the wildcopy limit, sends every edge case to the out-of-line exact path `exec_sequence_end`.
- A single compare against the active generation's start guards the match source. The window check and the wrapped-source copy run only behind it.

The batched single-read decode stays in `decode_step` for the staging paths, because MT stage A cannot resolve repcodes and keeps wire values.

Per-decode counts after the port, against the clang build of libzstd:

| frame | cycles | instructions | branch misses |
|---|---:|---:|---:|
| json.zst3 | 82.7M against 97.0M | 322M against 368M | 0.76M against 0.73M |
| dll100.zst3 | 329M against 339M | 1178M against 1215M | 3.08M against 2.64M |
| skewed.zst3 | 112.7M against 112.4M | 422M against 412M | 1.11M against 1.00M |

The `dec-st` matrix moved as follows, with x before and after:

| cell | bulk | stream |
|---|---|---|
| json.zst1 | 1.276 to 1.034 | 1.227 to 1.046 |
| json.zst3 | 1.375 to 0.988 | 1.313 to 1.021 |
| json.zst9 | 1.324 to 0.968 | 1.276 to 1.013 |
| json.zst19 | 1.177 to 0.996 | 1.173 to 1.041 |
| text.zst1 | 1.080 to 0.928 | 1.201 to 1.047 |
| text.zst3 | 1.001 to 0.954 | 1.072 to 1.020 |
| skewed.zst3 | 1.275 to 1.088 | 1.184 to 1.036 |
| skewed.zst9 | 1.362 to 0.906 | 1.283 to 0.961 |
| dll100.zst1 | 1.330 to 1.133 | 1.252 to 1.109 |
| dll100.zst3 | 1.377 to 1.070 | 1.315 to 1.068 |
| dll100.zst9 | 1.362 to 1.061 | 1.298 to 1.067 |
| dll100.zst19 | 1.350 to 1.032 | 1.307 to 1.050 |

Every piece of this structure had been tried alone on the old batched-read loop and recorded as falsified: the unconditional literal copy, the field-per-load entry, register-resident repcodes and libzstd's wildcopy issue order. Each one re-rolled register allocation inside a saturated loop and lost to the text-stream placement gate. The structure won as a whole by 14% to 51% on the dense shapes, with text gaining as well. When a hot loop is far from a reference implementation, the reference-compiler differential decides whether the gap is codegen or structure, before any single-change A/B closes it as a floor.

## The bulk cell's reference handicap

Before 2026-11-01 the matrix bulk cell's zstd closure called `zstd::bulk::decompress`, which allocates a fresh output vector per iteration, while our side reused its decoder and buffer. A fresh 33.55 MB allocation costs about 7,920 minor faults per decode, and the fault handlers read as reference-side time: 34% on skewed, 40% on json, 69% on text and random and 76% on zeros. The cell now reuses the reference's decoder and buffer through `decompress_to_buffer`, the same form the gungraun benches use, and its bulk and stream columns agree.

## What remains

- skewed.zst1 bulk read x1.30 against libzstd and lost to our own stream path, because the frame is 246 pure-literals blocks of 256 with 13 sequences in 32 MiB: decode was the X2 Huffman loop at 69%, the staging-to-output literals copy at 17%, the block-body staging copy at 7% and xxh64 at 11%. A zero-sequence peek now decodes such a block's literals straight into the flat target, the X2 loop dispatches through the BMI2 tier, and the one-shot path parses block bodies in place off the input slice. The bulk cell reads x1.09, skewed.zst3 bulk x1.00, json.zst3 bulk x0.90 and text.zst1 bulk x0.90, and gungraun l1 skewed reads 6.359M against libzstd's 6.362M Ir, from 8.680M.
- skewed.zst19 bulk read x1.25 after the 2026-11-03 table-build round. The 2026-11-04 decomposition split the gap per 32 MiB round into cycle deltas against libzstd: the X2 Huffman loop +5.3M cycles (ours 47.5M against 42.2M, x1.13), the sequence executor with its staged literals copy +5.0M (10.5M against 5.5M, x1.9, with 81 percent of our executor's samples in the 16-byte literal chunk loop), xxh64 at parity and the FSE builds diffuse. The loop and the executor each held about half the gap. The X2 loop's residue was codegen volume, not its dependency chain: the Rust body ran 243 instructions per iteration against the amd64 asm loop's about 200, at about 4.5 IPC for both, and a two-load Rust form that reached the asm's chain length re-rolled the register allocator and measured flat. The BMI2 tier now runs the loop as an inline-asm stretch in the asm loop's shape (`x2_inner_asm`), 202 instructions per iteration with the count byte feeding shlx straight off its load, and the Rust body stays as the scalar tier and the reference. Gungraun reads skewed l1 -14.5 percent Ir and l9 -1.55, and the locked matrix moved skewed.zst19 bulk to x1.137, skewed.zst19 stream to x0.978, skewed.zst1 bulk to x0.972 and skewed.zst9 bulk to x0.914, with json and text cells unchanged. The zst19 bulk residue was the staged literals copy, closed on 2026-11-04 by staging the literals inside the output buffer. The decomposition first pinned the mechanism: the executor's literal chunk loop ran at 4.0 B/c against libzstd's 14.2 B/c at equal whole-decode instruction counts (229.6M against 228.6M per round), the frame's 30.8K literal runs average 1084 B with a 1 to 2 KiB median bucket, and a kernel replay over the recorded run list held every schedule from the landed 1x16 loop through libzstd's 2x16 wildcopy, 32-byte chunks, memcpy forms and an AVX2 kernel inside 44 to 59 ps/B, so the loop shape was not the binding resource. The binding resource was the staging address: a separate 128 KiB staging buffer leaves every output line absent, and the copy pays a write-allocate DRAM fill per 64 B at the about 4 B/c per-core fill ceiling, while libzstd's `ZSTD_in_dst` arrangement decodes each block's literals into the output buffer past the block's write limit, which makes every output line cache-present before the executor writes it and moves the remaining fills into the X2 loop, which has about four times the cycles to hide them.

The flat one-shot path now ports that arrangement: blocks carrying at least 64 KiB of literals decode them into `out[written + block_out_max + 16 ..]` when the target holds the region with its pad and over-read tail, and the block executes through an out-of-line twin of the block body so the staged call site keeps its register allocation. The MT port of the same arrangement was measured on 2026-11-04 and falsified, because the staging core and the executing core differ there and the warmth crosses cores; the placement contract and the A/B are in [negative](../negative/decoding.md). The HEADROOM streaming paths refuse the placement, because the windowed buffer's previous generation physically sits above the write cursor where the staging region would, the same refusal as libzstd's `not_streaming` gate. json.zst3's 2.1M runs all sit at or below 32 B, so its executor keeps the scratch path at instruction parity, and a 2x16 chunk schedule that won skewed 3 percent was withdrawn after it re-rolled the fused loop and cost json 4.5 percent wall (the falsification is in [negative](../negative/decoding.md)).

The locked matrix batch, four position-balanced invocations per side against base d1b9f1aa, moved skewed.zst19 bulk from x1.135 to x1.045 with our absolute side reading 2629 to 2855 MiB/s at a reference side that drifted about 18 percent across the batch; a pinned-core interleaved pair read base 2602 to 2606 against branch 2750 to 2754, a 6 to 7 percent win. json.zst3, json.zst19, text.zst3 and skewed.zst1, zst3 and zst9 read flat on our absolute side, with the batch's x drift on those cells tracking the reference draws, and gungraun reads skewed l3 -1.05 percent Ir and l9 -0.54 with json and text within plus or minus 0.004 percent. The loop itself sits at asm parity.
- dll100 reads x1.02 to 1.05 on both paths after the 2026-11-03 table-build round. The 2026-11-02 attribution sampled `prof dec bench/big/dll100.zst3` (40 iters, one sample per 4003 misses) and a solo one-shot loop over the same frame against the gcc-built libzstd at `/root/programs/fork/zstd/lib`, and read 3.17M against 2.61M misses per decode, 1.22x. The same recipe re-run around the rank fill reads 3.29M before and 3.07M after against 2.70M for libzstd in that session, 1.22x to 1.14x. The lumps decompose by sampled symbol, with shares of each side's own total:

| miss source | before | after | libzstd |
|---|---:|---:|---:|
| Huffman table build | 0.22M (6.6%) | 0.03M (0.9%) | 0.018M (0.7%) |
| FSE sequence table builds | 0.27M (8.3%) | 0.26M (8.5%) | 0.17M (6.4%) |
| match copy loops, 16-byte chunk plus overlap8 | 0.56M | 0.56M | 0.50M |
| wrapped-generation streaming copy | 0.07M (2.3%) | 0.07M (2.4%) | none |

The Huffman lump closed the same round: `build_table_from_weights` now fills rank by rank, the port of libzstd's `HUF_readDTableX1_wksp` fill, and the build's own misses dropped from about 270 to 35 per rebuild over the frame's about 800 rebuilds, with the structure and the equivalence gate on the [decoding](../perf/decoding.md) page. The dll100 bulk cells moved from x1.03-1.07 to x1.02-1.03 and the stream cells from x1.05-1.07 to x1.04-1.05. The item is closed; the later table-build diet is recorded in [decoding](../perf/decoding.md).

The X1 rebuild chain took the same round's diet (2026-11-08, R107). `build_decoder` carried two redundant passes: the `Entry` view duplicating every packed u16 slot, and a full-table `resize(dummy)` plus `resize(0)` that the rank fill overwrote slot for slot. The table now keeps `packed` only, `decode_symbol` and `next_state` unpack it, and the fill sizes the vector with `set_len` behind the Kraft equality, so each rebuild writes half the slots and no pre-fill. Callgrind Ir over a full streaming decode of dll100 reads -1.205 percent at level 1, -1.051 at 3, -1.017 at 9 and -0.614 at 19, with json -0.046, text -0.087 and skewed, random and zeros flat at -0.001 percent. The remaining excess sits in passes the reference also runs: the weights-stat pass reads 3265 Ir per build against 295 for the code-length materialization and 504 for the rank counts, out of about 29.4K per rebuild, so fusing the count into the stat pass saves about what the deleted rank pass costs, and the row closes as parity rather than waste.

The FSE builds keep a +0.09M excess on the same algorithm. The spread's data-dependent trip counts are the wire format's own position sequence, so no regrouping exists, and the low-probability arm's slice-width division became a shift on 2026-11-03 because `num_state_slices` is a power of two by construction, pinned by a division-reference test. The residue was structural: the spread wrote symbols one field at a time into an 8-byte `Entry` where libzstd writes a 4-byte one, and a second pass behind it computed the baselines the decode loop's multiply-add entry form consumes, with a third pass packing the entries into the slots. The reference's two-pass build landed on 2026-11-08 and deletes the `Entry` table, its zero fill and the pack pass: the spread stages each state's symbol in the packed slot's own `base` field and the second pass reads it back, computes the baseline and folds the code pair in. A full `dll100.zst3` decode reads 2,781,496,177 against 2,742,330,731 Ir, −1.41 percent, with the sequence-table chain 167.0M to 137.9M: `build_packed_table` 110.08M plus the outlined `hoist_spread_info` 12.15M against the base's 107.87M build pass, the pack pass and `SeqDecoder::new`'s glue 43.81M to 0.56M, and `__memset_avx2_unaligned_erms` 48.50M to 35.01M. The single-pass fusion that carried the code fold in the spread is the falsified shape above it, and the attribution and the equivalence gate are in [negative](../negative/decoding.md).

The hoist residue behind that split closed on 2026-11-18 against 829da5e0, in the reference's own per-slot form. The spread loops of `build_packed_table` now start each live symbol's running FSE state at its probability, one u16 slot in a 256-wide counter, and the second pass derives both baseline fields from the running state through one `highest_bit_set` plus a shift and a subtract, reading the same slot it increments. The per-symbol spread constants and the pass that computed them keep only the `Entry` view's fill, and the `symbol_info` field stays in `FSETable`, so no `FSEScratch` or `FrameDecoderState` field moved. A first candidate that rebuilt `prob + count` per slot out of the distribution returned most of the deleted hoist to `build_packed_table`, 5.47M Ir against the 11.08M the sequence side of the hoist paid on a full `dll100.zst3` decode; carrying the sum in the counter deletes that give-back and lands the fill pass itself below the constants form.

A full `dll100.zst3` streaming decode reads 2,713,703,208 against 2,695,773,235 Ir, −0.66 percent: `build_packed_table` 110.08M to 103.29M and `hoist_spread_info` 12.15M to zero, while every decode loop, Huffman build and memop keeps its exact instruction count. The gungraun dll cells read −0.702 percent at level 1, −0.660 at 3, −0.543 at 9 and −0.559 at 19, with json −0.46 to −0.79, text −0.70 to −0.79, skewed l1 exactly flat and l3, l9 at −0.45 and −0.24, zeros −0.53, and random exactly unchanged at every level. An exhaustive test pins the running-state derivation against the constants form over every table size, probability and count, a reuse test drives pooled tables through shrinking and growing wire descriptions, and the dual-path equivalence gate over the 150 pseudo-random distributions, the spread classes and the RFC defaults passes unchanged.

The copy loops hold the largest single executor lump, 18.4% of the executor's samples in the 16-byte match chunk loop against libzstd's 12.6%, with the offset-class split at 16 and the `ml mod 16` back-edge trip both data-dependent per sequence. The copy-kernel family is falsified as a whole, so no lever exists there. The wrapped-generation copy is the two-generation streaming model's own cost, which the reference's one-shot loop never pays. The sequence loop's decode-side branches no longer hold a top lump, which matches json.zst3 already reading 0.76M against 0.73M: the port closed the loop, and the residue moved to the per-block table builds. The remainder, about 0.14M, is diffuse executor traffic that sampling with skid cannot assign to one side.
- The stream cells read x1.01 to 1.05 on json and text, where the bulk cells win. The difference is the streaming pair's drain copy, which both sides pay.
- Text's long matches run the 16-byte copy loop at about 10 bytes per cycle, the per-core L3 bandwidth for its 2.3 MiB window. A trace replay of its 151 tile copies of about 112 KB each found no faster kernel: libzstd's 2x16 schedule read -3.5% copy-only, and AVX2, AVX-512, libc memcpy and non-temporal stores all lost.

## The textreal decode band

The real axis where decode reads a lead: textreal x0.88 to 0.99 against libzstd, both paths, from the 2026-11-25 release pass. The 2026-11-26 R123 decomposition put callgrind Ir on both sides of the full 33.6 MB frames at zst1/zst3/zst9 through a throwaway two-implementation driver — the same reused-decoder bulk shape and 64 KiB-pull streaming shape the matrix cells time, ours and the reference through the same buffer protocol — reading each cell at one and three iterations and taking per-function 3-minus-1 diffs so the fixed input cost drops out. The band reproduced on the base tree at bulk x0.977/0.890/0.888 and stream x0.985/0.907/0.907.

The census first, because both sides must pay the same wire work before the split means anything: 834/786/996 entropy-coded blocks at zst1/zst3/zst9, every block carrying a fresh Huffman description, 831/738/36 X2-mode and 3/48/957 X1-mode literals sections, and three explicit sequence-table descriptions per block (2,502/2,358/2,988) with no Repeat-mode stream. The reference reads the same description bytes on the same layout.

Per-decode Ir, ours against libzstd, with the component splits read off the same diffs:

| component | zst1 | zst3 | zst9 |
|---|---:|---:|---:|
| sequence executor | 124.0M vs 132.9M | 207.8M vs 225.2M | 186.8M vs 202.8M |
| X2 literal loop | 40.5M vs 38.0M | 11.8M vs 11.1M | — |
| X1 literal loop | — | — | 9.0M vs 7.7M |
| sequence FSE chain | 7.9M vs 5.4M | 7.3M vs 5.2M | 8.4M vs 5.9M |
| Huffman rebuild chain | 7.3M vs 3.2M | 7.0M vs 2.8M | 4.0M vs 2.1M |
| whole decode | 195.5M vs 196.6M | 249.8M vs 261.8M | 224.1M vs 236.0M |

The premise inverted: whole-frame Ir sits 4 to 5 percent below the reference at zst3/zst9 (parity at zst1), so the x0.89 band is cycle- and memory-side, and the executor's port win carries it. The literal loops sit at their recorded parities (the X2 asm stretch, the X1 cycle limit), and the two our-side excesses are both per-block setup. The sequence FSE chain reads 3.2/3.1/2.8K Ir per table against the reference's 2.15/2.2/2.0K — the two-pass form the 2026-11-18 fold landed re-priced on textreal's wider table logs, where dll100 read 1.1x and textreal reads 1.4x. The Huffman rebuild chain reads 8.7/8.9/4.0K per literals section against 3.8/3.7/2.1K, because every compressed-literals section pays the full X1 `build_decoder` fill — 4.1K per section at zst3 — before `build_x2_table` converts it, where `HUF_readDTableX2_wksp` builds the double-symbol table straight off the weights and rank counts. The weights-FSE decode loop inside the chain prices about 0.15 percent of the frame in outlining candidates and stays.

The X2 fill diet (2026-11-26, R123) took the chain's largest dietable share. `build_x2_table` read 50.8K Ir per build against `HUF_readDTableX2_wksp`'s 18.4K, the excess being per-symbol-pair slice bounds, iterator machinery and a per-build heap sort vector. The fill now derives its rank statistics off the `bit_ranks` the X1 fill already counts, keeps the sorted symbols in a stack array, hoists the span width, continuation offset and packed bit fields once per (rank, rank) pair, and writes through a raw cursor in the reference's own span-switched shape — 1/2/4/8 paired stores as unaligned 64-bit writes with the doubling copy `HUF_fillDTableX2` uses. A per-symbol-pair reference stays in the source behind `cfg(test)`, and an equivalence test builds both ways over 409 weight distributions. The fill reads 37.8K per build, and the full frames read −0.69/−0.48/−0.02 percent Ir at zst1/zst3/zst9 bulk (−0.59/−0.41/−0.02 stream).

Gungraun against the pre-change baseline credits text −0.687/−0.350/−0.192 percent Ir at l1/l3/l9, dll l1 −0.262 with l3 and l9 exactly flat, own_fastest and own_balanced text −0.512/−0.400, skewed −0.03 to −0.09, and json +0.05 to +0.28 percent on cells the X2 path never touches (codegen drift, sub-gate). The locked interleaved wall A/B — position-balanced driver rounds, the base tree at 3b649be2 — moved textreal.zst1 bulk +1.68 percent and zst3 bulk +0.47/+0.49 percent across two independent runs, jsonreal +0.47 to +0.66 percent on both paths, with textreal.zst9 flat, the stream cells flat inside the ±0.8 percent noise band, and the text, json and skewed controls flat within ±1 percent. The locked matrix moved every textreal cell: bulk x0.977 to 0.975, 0.890 to 0.895, 0.888 to 0.897 and stream 0.985 to 0.982, 0.907 to 0.910, 0.907 to 0.912, with every control inside its recorded band.

The X2-direct build (2026-11-26, R126) closed the chain's structural excess. `prepare_section_table` builds only the table the section decodes through, through `HuffmanTable::build_decoder_selected`: an X2-selected description builds the double-symbol table alone, skipping the X1 materialization exactly as `HUF_readDTableX2_wksp` does, and a pairing-rejected or X1-armed description builds the single-symbol table alone (the pairing gate was removed in R152, see "The R152 dll100.zst1 literal-loop selection cut"). The decode paths that read the X1 table regardless of the selection — the slow 4-stream fallback and the single-stream path, both through `HuffmanDecoder` — re-derive it lazily through `materialize_x1_table`, an idempotent rank fill over the retained `bits` and `bit_ranks`; on textreal every section passes the interleaved fast gate, so the lazy path never runs there. `reinit_from` copies `bit_ranks` so a pooled clone of an X2-built table can still materialize, and `build_decoder` keeps its two-table contract for the dictionary loader and the huff0 round-trips. The per-decode chain reads 7.28M to 3.87M at zst1 and 6.70M to 3.56M at zst3, both −47 percent, with the whole frame −1.50/−1.05/−0.24 percent Ir at zst1/zst3/zst9 bulk; the zst9 control stays near flat because 957 of its 996 sections are X1. Gungraun against the pre-change baseline credits text −0.861/−0.421/−0.235 percent Ir at l1/l3/l9, json −0.19 to −0.31, dll −0.03, skewed −0.02 to −0.07, with every non-text control inside 0.38 percent. The locked interleaved wall A/B moved textreal.zst1 bulk +1.28 percent and zst3 bulk +0.84 percent, and every X2-bearing control improved — text.zst3 stream +2.59, json.zst3 bulk +1.76, jsonreal bulk +1.19 — with the X2-poor cells flat inside overlapping noise bands and no cell regressed. The locked matrix moved every textreal cell again: bulk x0.975 to 0.956, x0.895 to 0.870 and x0.897 to 0.877 at zst1/zst3/zst9, stream x0.982 to 0.977, x0.910 to 0.900 and x0.912 to 0.906, and jsonreal.zst3 bulk crossed to x0.997, with the core controls inside their recorded bands.

The band stays open as a cycle-side lead with one named Ir excess, tracked as todo 44: the widened two-pass FSE residue, 1.4x per table. The R130 diet below re-priced the same ratio on dll100 and cut every per-build rate; the residue that stays is per-slot Rust body volume rather than wide-table geometry.

### The R141 re-measurement and the reference-compiler differential

The 2026-12-13 R141 pass re-read the six textreal cells and priced them against libzstd 1.5.7 built twice from the tag in the reference checkout, gcc 16.2 and clang 18.1.8, both at `-O3`. The driver carries the matrix's two cell shapes in one process, the reused-decoder bulk decode against `ZSTD_decompressDCtx` and the 64 KiB-pull streaming decode against `ZSTD_decompressStream`, and runs six position-alternated rounds of four decodes per side, medians in MiB/s.

<!-- prettier-ignore -->
| cell | zstdx | 1.5.7 gcc | x | 1.5.7 clang | x |
|---|---:|---:|---:|---:|---:|
| textreal.zst1 bulk | 1803 | 1681 | 0.932 | 1719 | 0.954 |
| textreal.zst1 stream | 1720 | 1643 | 0.955 | 1680 | 0.977 |
| textreal.zst3 bulk | 1578 | 1368 | 0.867 | 1453 | 0.921 |
| textreal.zst3 stream | 1495 | 1298 | 0.868 | 1386 | 0.927 |
| textreal.zst9 bulk | 1644 | 1408 | 0.856 | 1501 | 0.964 |
| textreal.zst9 stream | 1486 | 1308 | 0.880 | 1448 | 0.974 |

The matrix's own reference is the zstd crate's zstd-sys 2.2.0 at libzstd 1.6.0, which is a gcc build and reproduces the 1.5.7 gcc column on every cell, within 2 percent on five of the six and 3.6 percent on zst9 bulk, so the two reference columns isolate the compiler. Clang costs libzstd 2.3 percent on textreal's zst1 cells, 1681 to 1719 bulk and 1643 to 1680 stream, and 6 to 11 percent on the zst3/zst9 ones, 1368 to 1453 and 1408 to 1501 bulk, 1298 to 1386 and 1308 to 1448 stream. The lead textreal reads against the shipped reference is therefore 14 to 17 percent at zst3/zst9 and 5 to 7 at zst1 on the bulk cells, and its same-backend lead is 3 to 9 percent on those cells and 2 to 5 on zst1. The direction holds on all six cells against both builds.

`perf stat -e cycles:u,instructions:u,branch-instructions:u,branch-misses:u` over five decodes a side, per decode, ours against the clang build:

<!-- prettier-ignore -->
| cell | cycles | x | instructions | x | IPC | ref IPC | branch misses | x |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal.zst1 bulk | 97.6M | 0.955 | 379.6M | 1.019 | 3.89 | 3.65 | 0.713M | 1.058 |
| textreal.zst1 stream | 99.8M | 0.983 | 401.6M | 1.073 | 4.02 | 3.68 | 0.750M | 1.039 |
| textreal.zst3 bulk | 111.1M | 0.899 | 489.1M | 1.007 | 4.40 | 3.93 | 0.386M | 1.046 |
| textreal.zst3 stream | 114.2M | 0.924 | 530.2M | 1.081 | 4.64 | 3.97 | 0.552M | 0.905 |
| textreal.zst9 bulk | 113.0M | 0.856 | 440.8M | 1.007 | 3.90 | 3.31 | 0.469M | 1.042 |
| textreal.zst9 stream | 116.2M | 0.930 | 483.0M | 1.086 | 4.16 | 3.56 | 0.728M | 0.903 |

The cycle win does not come from an instruction cut: we execute 0.7 to 8.6 percent more instructions than the reference on every cell and retire them 1.7 to 14 percent faster, 4.0 to 4.6 IPC against 3.3 to 4.0. Branch misses run above the reference by 4 to 6 percent on the bulk cells and below it by 10 percent on the stream cells, so the class that decided the 2026-11-02 port is no longer the binding one. A textreal instruction diet has nothing to buy on the whole-frame count, and the frame's cycle side already belongs to us.

The callgrind attribution, one and three iterations of the same driver with per-function 3-minus-1 diffs, per decode, names the regions. Shares are of the side's own total:

<!-- prettier-ignore -->
| region | zst1 bulk | zst1 stream | zst3 bulk | zst3 stream | zst9 bulk | zst9 stream |
|---|---:|---:|---:|---:|---:|---:|
| fused executor, ours | 248.0M 65.5% | 266.1M 59.3% | 415.5M 85.1% | 444.5M 77.4% | 373.5M 84.9% | 398.0M 75.4% |
| fused executor, reference | 245.8M 66.1% | 246.1M 60.6% | 412.9M 85.2% | 414.5M 79.4% | 371.9M 85.1% | 374.3M 78.7% |
| X2 literal loop, ours | 75.0M | 75.0M | 21.6M | 21.6M | 0.8M | 0.8M |
| X2 literal loop, reference | 72.7M | 72.7M | 21.9M | 21.9M | - | - |
| X1 literal loop, ours | - | - | - | - | 17.6M | 17.6M |
| X1 literal loop, reference | - | - | - | - | 15.9M | 15.9M |
| checksum absorb, ours | 23.1M | 23.1M | 23.1M | 23.1M | 23.1M | 23.1M |
| checksum absorb, reference | 32.5M | 32.5M | 32.5M | 32.5M | 32.5M | 32.5M |
| rebuild chain, ours | 26.0M | 26.0M | 24.1M | 24.1M | 23.7M | 23.7M |
| rebuild chain, reference | 17.0M | 17.0M | 16.3M | 16.3M | 15.3M | 15.3M |
| drain `memcpy`, ours | - | 47.8M | - | 45.9M | - | 44.3M |
| drain `memcpy`, reference | - | 34.0M | - | 35.8M | - | 36.5M |
| wrapped match copy, ours | - | 2.3M | - | 10.6M | - | 16.2M |
| per-decode total, ours | 378.7M | 448.8M | 488.2M | 574.2M | 439.9M | 527.5M |
| per-decode total, reference | 371.7M | 406.0M | 484.6M | 522.2M | 436.9M | 475.9M |

The region is the fused executor, and it sits at instruction parity on the bulk cells, 415.5M against 412.9M at zst3, with the cycle win coming from its issue rate. The two literal loops hold their recorded parities. The checksum absorb is 30 percent below the reference's at the same 0.688 against 0.970 Ir/B. Every our-side excess is per-block setup or the streaming model's own copies: the rebuild chain reads 1.48x per frame at zst3 and 1.53x at zst1, 23.7 to 26.0M against 15.3 to 17.0M instructions, and the streaming cells add 7.8 to 13.8M of drain copy and 2.3 to 16.2M of wrapped-generation match copy that the reference's one-shot loop never pays.

The executor is at parity and outruns the reference on IPC, so no lever there survives its own arithmetic. The rebuild residue is todo 44's fenced class, which the R130, R131 and R133 rounds dieted and whose remaining forms (the single-pass fused build, the entry narrowing, the X2 fill's class-pair form) are falsified at the wall. The drain and wrapped copies are the two-generation streaming model's own cost with the hand-off and kernel families falsified in [negative](../negative/decoding.md). The axis needs no lever, and the refusal is recorded there with its reopening condition.

## The jsonreal decode band

The real axis where decode trails: jsonreal reads x1.01 to 1.05 bulk and 1.03 to 1.08 stream against libzstd on every cell and pull, the widest unattributed decode deficit on record, while textreal reads ahead at x0.88 to 0.99, [matrix](matrix.md) and [snapshot](snapshot.md). The 2026-11-26 R127 decomposition prices it with the textreal band's method, at jsonreal.zst1, zst3 and zst9, with textreal measured as the contrast through the same driver.

The harness is a throwaway two-implementation driver: the reused-decoder bulk shape (`FrameDecoder::decode_all` into one reused output slice against `zstd::bulk::decompress_to_buffer`), the 64 KiB-pull streaming shape, each cell at one and three iterations under callgrind with per-function 3-minus-1 diffs so the fixed input cost drops out, plus `perf stat` over cycles, instructions, branch misses and cache misses at forty bulk and twenty-five stream iterations and `perf record` lumps on the same cells at 20 kHz pinned to one core. The driver takes the raw output length from its caller, so no calibration decode of either implementation lands inside a measured process. It reproduces the matrix cells, which verify the checksum on both sides: jsonreal x1.04/1.01/1.01 bulk and 1.05/1.02/1.03 stream against the recorded 1.05/1.01/1.02 and 1.07/1.03/1.04, textreal x0.97/0.88/0.89 and 0.97/0.90/0.91 against 0.977/0.870/0.877 and 0.985/0.900/0.906.

The census first, because both sides must pay the same wire work before the split means anything. Every jsonreal frame is per-block unique work: not one sequence description and not one Huffman tree description repeats inside a frame at any level, so the keyed table cache's whole ceiling on this axis is the weights-FSE table, whose repeats run 15 to 34 percent and price at about 0.3 to 0.5 percent of the frame's instructions. The Huffman population splits 43/240 X1/X2 at zst1, 114/156 at zst3 and 297/57 at zst9, off the same cost model the reference runs.

| frame | blocks | sequence descriptions (LL/OF/ML) | seq repeats | Huffman rebuilds (X1/X2) | Huffman repeats | weights-FSE rebuilds (repeats) |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 284 | 284/284/284 | 0 (0.0%) | 283 (43/240) | 0 (0.0%) | 283 (96, 33.9%) |
| jsonreal.zst3 | 271 | 271/271/271 | 0 (0.0%) | 270 (114/156) | 0 (0.0%) | 270 (66, 24.4%) |
| jsonreal.zst9 | 379 | 322/290/175 | 0 (0.0%) | 354 (297/57) | 0 (0.0%) | 354 (52, 14.7%) |
| textreal.zst1 | 278 | 278/278/278 | 0 (0.0%) | 278 (1/277) | 0 (0.0%) | 278 (169, 60.8%) |
| textreal.zst3 | 262 | 262/262/262 | 0 (0.0%) | 262 (17/245) | 0 (0.0%) | 262 (134, 51.1%) |
| textreal.zst9 | 343 | 342/311/309 | 0 (0.0%) | 332 (321/11) | 0 (0.0%) | 332 (70, 21.1%) |

The description counts below the block count at zst9 are the streams that carry no explicit description: 57 blocks of jsonreal.zst9 hold no sequence section, and the OF and ML streams of the rest fall to RLE or predefined modes at the deep levels.

The instruction split per decode, ours against libzstd, with the components read off the same diffs:

| component | jsonreal zst1 | jsonreal zst3 | jsonreal zst9 |
|---|---|---|---|
| sequence executor | 115.3M vs 122.5M | 121.2M vs 128.8M | 106.8M vs 112.9M |
| X2 literal loop | 19.1M vs 17.6M | 8.2M vs 7.5M | 2.4M vs 2.3M |
| X1 literal loop | 1.9M vs 1.6M | 5.0M vs 4.3M | 8.5M vs 7.3M |
| sequence FSE chain | 13.6M vs 9.6M | 13.4M vs 9.5M | 10.6M vs 7.4M |
| Huffman rebuild chain | 12.6M vs 5.2M | 9.8M vs 4.3M | 9.3M vs 4.2M |
| FSE description parse | 4.3M vs 1.5M | 4.1M vs 1.4M | 3.8M vs 1.4M |
| checksum | 23.1M vs 32.5M | 23.1M vs 32.5M | 23.1M vs 32.5M |
| whole decode | 192.4M vs 190.9M (x1.008) | 186.7M vs 188.6M (x0.990) | 165.8M vs 168.3M (x0.985) |

The checksum row is not a like-for-like column: ours is its own symbol where the reference's sits inlined in its frame loop, so its number is the reference's no-checksum frame delta, 0.97 Ir/B against our 0.69 over the same 33.55 MB of output. The premise inverts as it did on textreal: whole-frame Ir sits at parity or below the reference in bulk, so no instruction lever closes a bulk cell. The stream cells read +4.4 to +5.2 percent for the mirror reason: the same +14.1M of rebuild chains against the checksum's -9.6M, the executor's +3.0M of wrapped-generation copies that the reference's one-shot loop never pays, and 2.7M more drain memcpy instructions over the same sinks, 41.5M against 38.8M.

Per-decode cycles, `perf stat` medians over five interleaved draws with the checksum on, in the x notation:

| cell | bulk cycles | bulk instructions | bulk branch misses | stream cycles | stream instructions | stream branch misses |
|---|---|---|---|---|---|---|
| jsonreal.zst1 | 1.042 | 0.997 | 1.158 | 1.051 | 1.047 | 1.132 |
| jsonreal.zst3 | 1.014 | 0.981 | 1.120 | 1.022 | 1.042 | 1.075 |
| jsonreal.zst9 | 1.013 | 0.980 | 1.178 | 1.032 | 1.044 | 1.115 |
| textreal.zst1 | 0.966 | 0.980 | 1.184 | 0.975 | 1.029 | 1.145 |
| textreal.zst3 | 0.882 | 0.945 | 1.085 | 0.899 | 1.013 | 0.931 |
| textreal.zst9 | 0.892 | 0.944 | 1.071 | 0.908 | 1.017 | 0.917 |

The band is cycle-side, +1 to +5 percent, and the branch-miss column is the one ratio the two shapes share, +7 to +18 percent on every checksummed cell. Cache misses run the other way, 0.84 to 1.00 of the reference's, so no memory-side residue exists either.

The checksum is no part of it, priced by running checksum-free frames of the same content through both sides: the absorb costs 8.5M cycles against the reference's 8.7M at zst1 bulk, 8.2 to 8.9M against 7.6 to 9.1M across the six cells, 0.24 to 0.26 cycles per byte on both sides, with our loop carrying 23.1M instructions against the reference's 32.5M.

The cycle shares on jsonreal.zst1 bulk put the split on one component: the sequence executor reads 59.2 percent against the reference's 65.3 (36.5M cycles against 38.6M), the literal loops 10.9 against 11.4 (6.70M against 6.71M), the three entropy rebuild chains 14.5 against 8.3 (8.95M against 4.90M), and the checksum with its frame loop 14.5 against 14.2 (8.9M against 8.4M). The chains' +4.1M cycles exceed the +2.5M band, and the executor's -2.1M is what masks it down to the recorded x1.04. Per build, from the census's rebuild counts:

| rebuild | jsonreal zst1 | ratio | jsonreal zst3 | ratio | jsonreal zst9 | ratio |
|---|---|---|---|---|---|---|
| sequence FSE build | 15.9K vs 11.3K | 1.41x | 16.3K vs 11.6K | 1.40x | 13.3K vs 9.4K | 1.42x |
| X2 Huffman fill | 28.9K vs 13.0K | 2.23x | 25.4K vs 12.6K | 2.01x | 23.3K vs 11.8K | 1.97x |
| X1 Huffman fill | 6.6K vs 4.2K | 1.59x | 7.2K vs 4.2K | 1.70x | 6.3K vs 4.2K | 1.49x |
| weights-FSE decode | 7.9K vs 3.7K | 2.15x | 7.8K vs 3.7K | 2.12x | 7.2K vs 3.5K | 2.05x |
| FSE description parse | 3.8K vs 1.1K | 3.51x | 3.8K vs 1.1K | 3.51x | 3.4K vs 0.9K | 3.62x |

The sequence FSE build's 1.41x is todo 44's named residue, the two-pass form the 2026-11-18 fold landed, now priced on a second real shape at the ratio textreal records; the X2 fill's 2.0 to 2.2x is the R123 diet's remainder; the weights-FSE decode and the NCount reader are the same class of Rust-body volume against compact C loops. None of the five is wire-unique work, so the R107 census class does not describe this band.

The copy lumps next, because the corpus residue sat in them. The flat executor's own trace, over the `seq_dump` hook, prices jsonreal's copies as lighter than textreal's at every level: 856K sequences averaging 35.6 match bytes and 3.5 literals in 2.29M 16-byte chunk trips at 13.3 B per trip at zst1, against textreal's 2.00M sequences at 10.6 match bytes and 6.2 literals in 2.21M trips at 9.5 B per trip. The sub-16 offset class, the 8-byte `overlap_copy8` path, is 0.14 percent of jsonreal's match bytes against 0.7 percent of textreal's, and its literals are 9 percent of its output against textreal's 37, which locates the two shapes' executor difference in the work between the copies rather than in the copy kernels the record already falsifies as a family, [negative](../negative/decoding.md). The executor's instruction count agrees: 134.7 Ir per sequence against the reference's 143.1 on jsonreal, and 124.3 against 133.1 on textreal.

What the split leaves is the shape difference, and it is arithmetic on the cycle totals rather than a second mechanism. The per-frame setup is the same absolute cost on both shapes, the three rebuild chains at 8.7M cycles on textreal against 8.95M on jsonreal and the checksum at 8.4M on both, while jsonreal's reference-side frame costs 42 percent fewer cycles, 59.1M against 101.8M at zst1 bulk. The chains' excess, +4.1M cycles on jsonreal and +3.2M on textreal, is therefore 6.9 percent of the former's frame against 3.1 percent of the latter's, which is why one reads x1.01 to 1.05 and the other x0.88 to 0.99 on the same absolute excess.

The band closes as a floor attribution rather than a lever row. Its one named component is the per-block entropy rebuild machinery, +4.1M cycles and +14.1M instructions on jsonreal.zst1, and every one of its five rebuild rates lands in a residue class the record already carries: todo 44's two-pass FSE build at 1.41x, the R123 X2 fill's remainder at 2.0 to 2.2x, and the description-parse and weights-FSE readers at 3.5x and 2.1x, all passes the reference also runs rather than wire work. The avenues the probe's recipe named are closed by its own numbers: the keyed table cache's reopen condition counts zero repeated sequence and Huffman descriptions in every jsonreal frame, the copy-kernel family is falsified and the executor already reads below the reference, and the checksum prices at parity on both sides. The reopening condition is the one todo 44 names, a build-side diet landing those five rates inside the record's per-build bands without reopening the falsified single-pass fusion, the R124 dispatch classes or the entropy-side closures, [negative](../negative/decoding.md). The R130 round ran that diet: it landed the zero pre-fill, the NCount window, the X2 wide-span form and the spread's unchecked slot cursor, and re-priced all five rates (see the per-block entropy rebuild diet below).

### The R142 streaming re-measurement and the wrap instantiation

The 2026-12-13 R142 pass re-ran the differential on jsonreal with the R141 textreal recipe: libzstd 1.5.7 built from the reference checkout with gcc 16.2 and clang 18.1.8, both at `-O3`, against one throwaway two-implementation driver that carries the matrix's bulk cell (`FrameDecoder::decode_all` into one reused buffer against `ZSTD_decompressDCtx`) and its 64 KiB-pull streaming cell (`StreamingDecoder`'s `io::Read` against `ZSTD_decompressStream`), six position-alternated rounds of four decodes a side, medians in MiB/s. x is unchanged: our time over the reference time.

<!-- prettier-ignore -->
| cell | zstdx | 1.5.7 gcc | x | 1.5.7 clang | x |
|---|---:|---:|---:|---:|---:|
| jsonreal.zst1 bulk | 2927.6 | 2943.8 | 1.006 | 2938.4 | 0.993 |
| jsonreal.zst1 stream | 2797.9 | 2898.2 | 1.036 | 2743.7 | 1.057 |
| jsonreal.zst3 bulk | 3015.0 | 2940.6 | 0.975 | 2929.4 | 1.028 |
| jsonreal.zst3 stream | 2839.4 | 2860.6 | 1.008 | 2829.6 | 1.034 |
| jsonreal.zst9 bulk | 3235.5 | 3280.3 | 1.014 | 3365.0 | 0.996 |
| jsonreal.zst9 stream | 3087.6 | 3141.1 | 1.017 | 3078.1 | 1.046 |

The bulk cells straddle parity in both reference columns, while every stream cell trails in both: per-round pair ratios run 0.923 to 0.996 on the six stream cells, i.e. no round reverses, and the medians read 1.008 to 1.057. The band therefore reproduces above the cell's own spread and it is the streaming path's shape, not a jsonreal-wide one. Its instructions, `perf stat -e cycles:u,instructions:u,branch-misses:u` over five decodes a side against the clang build, per decode:

<!-- prettier-ignore -->
| cell | cycles | x | instructions | x | branch misses | x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 bulk | 60.94M | 0.996 | 185.6M | 1.006 | 0.698M | 1.086 |
| jsonreal.zst1 stream | 60.72M | 1.047 | 196.5M | 1.061 | 0.738M | 1.091 |
| jsonreal.zst3 bulk | 60.16M | 0.965 | 181.6M | 1.001 | 0.650M | 1.065 |
| jsonreal.zst3 stream | 60.78M | 1.034 | 195.3M | 1.066 | 0.745M | 1.058 |
| jsonreal.zst9 bulk | 56.97M | 1.053 | 162.1M | 0.997 | 0.555M | 1.110 |
| jsonreal.zst9 stream | 57.77M | 1.082 | 175.3M | 1.064 | 0.651M | 1.072 |

The stream cells execute 6.1 to 6.6 percent more instructions than the reference at 185.3 to 183.1M, while the bulk cells sit at 0.997 to 1.006 of it, so the deficit is instruction-side and the whole of it sits in the streaming path. The zst9 bulk cycle reading of 1.053 at parity instructions is box co-tenant load, not a mechanism: the same run's stream cells read cycle ratios between their instruction ratios.

The callgrind split, one and three iterations of the same driver with per-function 3-minus-1 diffs, names it. Per decode, ours against the reference and our streaming cell against our own bulk cell:

<!-- prettier-ignore -->
| region | zst1 stream | zst1 bulk | zst3 stream | zst3 bulk | zst9 stream | zst9 bulk |
|---|---:|---:|---:|---:|---:|---:|
| fused executor, ours | 123.04M | 115.32M | 128.83M | 121.13M | 112.76M | 106.77M |
| fused executor, reference | 115.15M | 115.29M | 121.06M | 120.98M | 106.61M | 106.47M |
| wrapped match copy, ours | 2.18M | - | 4.88M | - | 6.11M | - |
| drain and staging `memcpy`, ours | 38.13M | 0.35M | 37.61M | 0.2M | 36.54M | 0.2M |
| drain and staging `memcpy`, reference | 34.05M | 0.2M | 34.52M | 0.2M | 34.48M | 0.2M |
| checksum absorb, ours | 23.08M | 23.08M | 23.08M | 23.08M | 23.08M | 23.08M |
| checksum absorb, reference | 32.52M | 32.52M | 32.52M | 32.52M | 32.52M | 32.52M |
| rebuild chain (listed sites), ours | 23.7M | 23.7M | 21.4M | 21.4M | 17.6M | 17.6M |
| rebuild chain (listed sites), reference | 15.7M | 15.7M | 14.1M | 14.1M | 11.6M | 11.6M |

Two frame-level terms cancel on both paths and are not part of the streaming band: the rebuild chain's +8.0, +7.3 and +6.0M per frame against the checksum's -9.4M, the todo 44 residue the section above prices; the chain reads the same on the stream cell as on the bulk cell by construction. The executor is at parity on bulk, 115.32M against 115.29M, and its streaming instantiation costs 7.7, 7.7 and 6.0M more than the same loop on bulk, where the reference's streaming instantiation is flat against its bulk: the multi-generation mapping (`FlatView`'s generation floor in the active generation's address frame) is carried through the fused loop and spills the repcode triplet. The wrapped match copy's 2.2 to 6.1M and the streaming drain are the two-generation model's own terms; the drain itself reads 33.6M on both sides (1.0 Ir/B of the 32 MiB handed out) and is not a lever. The remaining 4.1M of the memcpy column is the reader entry's per-block body staging: `decompress_block_flat` copies each compressed block body into `block_content_buffer`, where the one-shot slice entries parse it in place, so the streaming cell pays one compressed-frame copy (4.3 MB at zst1) the reference's pointer-shaped input never does.

Three byte-exact forms were built on the loop and refused. Outlining the wrapped step so the loop keeps only `prefix_start` cuts the executor to 115.46M at zst1 stream, exactly our bulk loop's cost and -3.3 percent of the frame's instructions, and it reads +4.7 percent instructions on the bulk cells (967.60M against 927.86M over five decodes), the added function's placement re-laying the shared loop: refused on that control before a wall A/B. Deriving the floor inside `copy_wrapped_match` and the exact path with no new function keeps the same shape in the loop, reads -1.5 percent stream instructions at +0.5 percent on bulk, and reads -2.2 to -2.9 percent wall on the three stream cells and -2.0 to -2.9 percent on bulk. The lazy in-branch mapping reads +2.0 percent instructions, the register re-roll class. Removing the reader staging buffer's zero fill (`resize(n, 0)` before `read_exact`) removes 0.6M valgrind instructions and 4.3 MB of stores per frame; two six-round sessions read +0.6 to +1.6 percent on the three stream cells with the bulk control flat at -0.5 to +0.1, then +0.3 to +0.7 with the bulk control at -0.5 to -2.3, so the form stays inside the build-to-build placement band.

The band stays open as a streaming-path instruction deficit with three priced terms, all recorded classes: the fused loop's multi-generation instantiation at 4 percent of the stream frame, the wrapped match copy at 1 to 3, and the reader entry's compressed-body staging at 2.2. The reopening condition is one of those forms converting outside the placement band: a wrap instantiation whose cold-path state costs the loop nothing without an outlined call per wrapped match, a wrapped-copy kernel that reaches the call's own cost, or a streaming entry that hands the block body over as a slice, which Rust's orphan rules bar for a generic `Read` source and which would take a source-typed constructor. Record in [negative](../negative/decoding.md).

### The R143 re-measurement of the wrap instantiation and the placement band

The 2026-12-14 R143 lane re-ran the R142 arms against one fresh base build in a single session and measured the band they were refused on. The driver is the R141 probe: our bulk cell is `FrameDecoder::decode_all` into one reused buffer, our streaming cell is `StreamingDecoder`'s `io::Read` at 64 KiB pulls, each against libzstd 1.5.7's clang 18.1.8 build (`ZSTD_decompressDCtx`, `ZSTD_decompressStream`). Instruction counts are `perf stat -e cycles:u,instructions:u,branch-misses:u` over five decodes a side plus callgrind `--dump-instr=yes` per-function 3-minus-1 diffs, so every cell below carries the attribution's own events. Walls are six position-alternated rounds of four decodes a side under `flock -x`, medians in MiB/s. Five lanes shared the box, so this session's absolute side reads 2200 to 2880 MiB/s against R142's 2930 to 3360.

The band first, because it decides every verdict. A second checkout of the same commit built in the same session reads 927,860,483 against 927,860,957 instructions over five bulk decodes at zst1 (0.00005 percent) and 982,720,252 against 982,721,594 on stream, so an identical-source rebuild cannot move the instruction count. Its wall per-round ratios run 0.92 to 1.12 with per-cell medians 0.996, 1.000, 1.005, 1.007, 1.018 and 1.021, i.e. the resolvable wall band on this box is about 2 percent on a median and 10 percent on a single round.

The executor per decode, callgrind 3-minus-1 diffs, for the base tree and the three instantiations this round built on it:

<!-- prettier-ignore -->
| executor per decode | zst1 bulk | zst1 stream | zst3 bulk | zst3 stream | zst9 bulk | zst9 stream |
|---|---:|---:|---:|---:|---:|---:|
| base | 115.32M | 123.04M | 121.13M | 128.83M | 106.77M | 112.76M |
| `prefix_start` loop, exact path from `virt_base` | 115.48M | 120.07M | 121.24M | 125.69M | 106.87M | 110.18M |
| `prefix_start` loop, exact path rebuilt from it | 117.03M | 118.29M | 122.94M | 124.03M | 108.34M | 108.91M |
| one instantiation, no never-wrapped copy | 125.57M | 128.50M | 132.32M | 134.97M | 116.56M | 118.54M |
| stream minus bulk, base | +7.72M | | +7.70M | | +5.99M | |
| stream minus bulk, `virt_base` form | +4.59M | | +4.45M | | +3.31M | |
| stream minus bulk, rebuilt form | +1.26M | | +1.09M | | +0.57M | |
| stream minus bulk, one instantiation | +2.93M | | +2.65M | | +1.98M | |

The whole frame follows the executor, and the arms' own walls, medians of the per-round ratio to base where above 1 is faster:

<!-- prettier-ignore -->
| arm | zst1 bulk Ir | zst1 stream Ir | zst3 bulk Ir | zst3 stream Ir | zst9 bulk Ir | zst9 stream Ir |
|---|---:|---:|---:|---:|---:|---:|
| `virt_base` form | +0.08% | -1.55% | +0.06% | -1.71% | +0.06% | -1.61% |
| rebuilt form | +0.92% | -2.46% | +1.00% | -2.56% | +0.97% | -2.34% |
| one instantiation | +5.52% | +2.73% | +6.16% | +3.04% | +6.04% | +3.16% |
| lazy in-branch mapping | +0.00% | +2.28% | +0.00% | +2.30% | +0.00% | +1.97% |
| no staging zero fill | +0.00% | -0.01% | +0.00% | -0.01% | +0.00% | -0.02% |

<!-- prettier-ignore -->
| arm | zst1 bulk wall | zst1 stream wall | zst3 bulk wall | zst3 stream wall | zst9 bulk wall | zst9 stream wall |
|---|---:|---:|---:|---:|---:|---:|
| `virt_base` form | 0.967 | 0.998 | 0.980 | 0.989 | 0.985 | 0.985 |
| rebuilt form | 0.985 | 1.012 | 0.985 | 1.006 | 0.988 | 1.014 |
| one instantiation | 0.978 | 0.999 | 1.001 | 0.992 | 1.003 | 0.992 |
| lazy in-branch mapping | 1.005 | 0.946 | 0.996 | 0.953 | 0.992 | 0.953 |
| no staging zero fill | 0.999 | 1.005 | 0.987 | 1.009 | 0.998 | 1.014 |

The `virt_base` row is R142's form (b), and form (a)'s outlined wrapped step compiles to the same instruction counts on this tree because the loop's wrapped branch is already one call; the rebuilt row differs only in where the exact path rebuilds the generation base. Form (c), the lazy in-branch mapping, reproduces its recorded +2.0 percent instruction class at +2.0 to +2.3 and, unlike its R142 reading, converts to wall: -4.7 to -5.4 percent on the three stream cells at flat bulk, which is the register re-roll tax stated as a wall. Form (d), the staging zero fill, reads 0.01 percent of the frame: `Vec::resize(n, 0)` writes only the blocks whose body grew over the previous block's, about 0.7 MB of stores per frame, not the compressed frame R142 priced. Its wall stays inside the band at +0.5 to +1.4 percent.

None of the three instantiations converts. The `virt_base` form removes 2.97, 3.14 and 2.68M of the executor's 7.72, 7.70 and 5.99M instantiation excess, 2.4 percent of the stream executor, at +0.06 to +0.14 percent bulk, and it reads 0.2 to 1.5 percent slower on the stream cells and 1.5 to 3.3 percent slower on bulk, both signs inside or at the band edge. The rebuilt form removes 4.75, 4.80 and 3.85M of the stream executor and leaves the stream-minus-bulk gap at 1.26, 1.09 and 0.57M, 84 to 90 percent of it closed, at +0.9 to +1.0 percent bulk instructions, and reads 0.6 to 1.4 percent faster on stream at 1.2 to 1.5 percent slower on bulk. The one-instantiation form removes the never-wrapped copy entirely and reads +5.5 to +6.2 percent instructions on bulk, its single loop taking the multi-generation register allocation for both paths. Every arm's bulk-side cost is a placement draw: the same NOWRAP loop text compiles to 115.32M in the base tree, 115.48M with the out-of-line exact path taking `virt_base`, and 117.03M with it rebuilding that base from `prefix_start`, at identical hot-loop source. No form converts, and the lane lands no executor change.

The two remaining terms, priced separately per decode on the base tree. The wrapped match copy reads 2.18, 4.88 and 6.11M instructions, 0.9, 2.1 and 2.9 percent of the stream frame, and carries 27,125, 65,564 and 82,217 wrapped sequences, 3.2, 7.2 and 10.5 percent of each frame's 856,107, 906,934 and 786,000 executed matches, over 1.46, 2.27 and 2.78 MB of match bytes: 80.4, 74.4 and 74.3 instructions per wrapped sequence and 28.0, 27.9 and 27.9 per 16-byte copy trip, where the in-generation wildcopy loop pays about 2. The class is short-match heavy, 2,777 of zst1's 27,125 sequences under 8 match bytes and 12,301 under 16, so the call's own cost and its fast-path classification dominate the copy work and a kernel cannot reach it. The staging copy is the reader entry's one compressed-frame `read_exact` into `block_content_buffer`: the streaming memcpy column reads 38.13, 37.61 and 36.54M against bulk's 0.35, 0.33 and 0.27M, the drain is 33.55M of it at 1.0 Ir/B of the 32 MiB handed out, and the remainder tracks the compressed frame's 4.28, 3.71 and 3.16 MB at the same Ir/B, i.e. 4.3, 3.7 and 3.2M instructions or 1.8, 1.6 and 1.5 percent of the frame.

The band stays open on the R142 terms, with the reopening condition unchanged: a wrap instantiation whose cold-path state costs the loop nothing, which the `virt_base` form reaches at +0.14 percent bulk and 2.4 percent of the stream executor, a wrapped-copy kernel that reaches the call's own 74 to 80 instructions per wrapped sequence, or a streaming entry that hands the block body over as a slice. The refusal is recorded in [negative](../negative/decoding.md).

### The R145 rebuilt instantiation on the literal-heavy real axes

The 2026-12-14 R145 lane re-checked the real axes and then re-priced the rebuilt instantiation where its absolute term is largest: R143's wall A/B covered jsonreal only, while textreal and dll100 carry three to five times its sequence count and were never wall-priced. The base tree's interleaved `dec-st` cells read textreal 0.877 to 0.960 and dll100 0.958 to 0.974, both leads, with jsonreal the one real-axis deficit, 1.013 to 1.036 stream and 0.974 to 1.011 bulk, so the axis is not uniformly behind and the open terms are the three R143 priced.

The tax is per sequence. `prof dec` minus `prof dec-bulk` whole-frame instructions over the same bytes, `perf stat -e instructions:u` on the base build, per decode (the streaming loop carries one calibration decode, so its count divides by `iters + 1`):

| frame | sequences | stream Ir | bulk Ir | stream - bulk | per sequence |
|---|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 856,107 | 196.6M | 184.8M | +11.8M | 13.8 |
| textreal.zst1 | - | 401.8M | 379.0M | +22.8M | - |
| textreal.zst3 | 3,416,508 | 530.3M | 488.4M | +41.9M | 12.3 |
| textreal.zst9 | - | 483.1M | 440.1M | +43.0M | - |
| dll100.zst3 | 6,010,000 | 1181.3M | 1111.4M | +69.9M | 11.6 |

R141's split puts the executor's share at 29.0M of textreal.zst3's 41.9M, 69 percent, and that term scales with the sequence count at 8.5 to 9.0 instructions per sequence (7.72M over 856K at jsonreal, 29.0M over 3.42M at textreal); the wrapped copy and the staging copy are the two costs that do not scale with it.

The form is R143's rebuilt spelling, rebuilt from the record and tightened once: the hot loop carries only `prefix_start`, the wrapped-source window check moves into the cold `copy_wrapped_match` (its generic walk already reports the identical `reach = virt_base + pos - prev_origin`), and `exec_sequence_end` rebuilds `virtual_start = prefix_start + prev_origin - origin` and `folded_base = out_base - virtual_start` from `prefix_start` and `view`. Byte-exact by construction, and it reproduces R143's jsonreal arm at -2.34 percent against the recorded -2.46 percent stream instructions:

| frame | stream base | stream form | x | bulk base | bulk form | x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 196.6M | 192.0M | 0.977 | 184.8M | 188.4M | 1.019 |
| textreal.zst1 | 401.8M | 391.7M | 0.975 | 379.0M | 387.0M | 1.021 |
| textreal.zst3 | 530.3M | 515.2M | 0.971 | 488.4M | 502.2M | 1.028 |
| textreal.zst9 | 483.1M | 471.0M | 0.975 | 440.1M | 452.4M | 1.028 |
| dll100.zst3 | 1181.3M | 1155.1M | 0.978 | 1111.4M | 1135.5M | 1.022 |

The locked interleaved A/B, twelve position-alternated rounds of six per binary at a 250 ms per-side budget and `--parallel 1`, run twice in the same session. Per cell the two sessions' medians of our MiB/s at base and form, and the form's wall delta in each session:

| cell | base s1 | form s1 | base s2 | form s2 | delta s1 | delta s2 |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 bulk | 2936 | 2884 | 2938 | 2896 | -1.77 | -1.41 |
| jsonreal.zst1 stream | 2808 | 2830 | 2810 | 2836 | +0.80 | +0.89 |
| jsonreal.zst3 bulk | 2961 | 2892 | 2962 | 2900 | -2.35 | -2.08 |
| jsonreal.zst3 stream | 2828 | 2842 | 2830 | 2846 | +0.48 | +0.57 |
| jsonreal.zst9 bulk | 2967 | 2922 | 2977 | 2922 | -1.53 | -1.85 |
| jsonreal.zst9 stream | 3081 | 3094 | 3082 | 3106 | +0.41 | +0.80 |
| textreal.zst1 bulk | 1798 | 1776 | 1803 | 1778 | -1.28 | -1.39 |
| textreal.zst1 stream | 1712 | 1717 | 1708 | 1717 | +0.29 | +0.53 |
| textreal.zst3 bulk | 1555 | 1536 | 1556 | 1535 | -1.25 | -1.38 |
| textreal.zst3 stream | 1492 | 1494 | 1492 | 1496 | +0.13 | +0.27 |
| textreal.zst9 bulk | 1658 | 1646 | 1658 | 1646 | -0.72 | -0.75 |
| textreal.zst9 stream | 1484 | 1492 | 1484 | 1492 | +0.61 | +0.54 |
| dll100.zst3 bulk | 1742 | 1732 | 1741 | 1729 | -0.63 | -0.69 |
| dll100.zst3 stream | 1672 | 1657 | 1669 | 1670 | -0.90 | +0.06 |
| json.zst3 bulk | 2095 | 2090 | 2104 | 2094 | -0.21 | -0.52 |
| json.zst3 stream | 1864 | 1882 | 1866 | 1882 | +0.97 | +0.86 |
| text.zst3 bulk | 1708 | 1688 | 1716 | 1700 | -1.20 | -0.93 |
| text.zst3 stream | 1663 | 1666 | 1662 | 1670 | +0.15 | +0.48 |
| skewed.zst3 bulk | 1648 | 1645 | 1650 | 1646 | -0.21 | -0.24 |
| skewed.zst3 stream | 1557 | 1570 | 1562 | 1578 | +0.83 | +1.02 |

Nothing converts. The form removes 48 to 60 percent of the tax, 4.4 instructions per sequence at textreal.zst3 and dll100 and 5.4 at jsonreal.zst1, and cuts 2.2 to 2.9 percent of the streaming frame's instructions, but every bulk instantiation pays 1.9 to 2.8 percent and the wall reads +0.1 to +1.0 percent on nine of the ten stream cells against -0.2 to -2.4 percent on all ten bulk cells, with both sessions agreeing on every sign; the tenth stream cell, dll100.zst3.stream, reads -0.90 then +0.06. The literal-heavy cells' instruction cut does not reach their wall at all: textreal.zst3.stream takes -2.85 percent instructions for +0.13 and +0.27 percent wall, and dll100.zst3.stream -2.22 for -0.90 and +0.06, so the streaming cell on the real axes is not bound by this loop's instruction volume even where the volume is largest. The rebuilt form's bulk-side cost is the same placement draw R143 measured, now with the seven bulk cells of the real axes inside it. The three R142 terms are therefore priced on both real axes and refuse on the same control, and the lane lands no executor change; the diff and the binary it was measured as are `/root/programs/fork/zstdx-targets/r145-d/r145-decstream-rebuilt.patch` and `.../zstdx-bench-cand`, with the base build beside them as `.../zstdx-bench-base`, and the record is in [negative](../negative/decoding.md).

### The R146 streaming attribution: instruction and branch terms

The 2026-12-14 R146 lane priced where jsonreal's 1.3 to 3.6 percent streaming wall sits at instruction and event level, against the same reference the matrix reads: the zstd crate's `stream::read::Decoder` at libzstd 1.6.0 built by zstd-sys with gcc. The harness is a throwaway one-side-per-process driver (`dec-driver <zx|ref> <frame> <iters> <pull>`), no calibration decode on either side, 64 KiB pulls, 20 decodes per process, so `perf stat` counts only the measured decodes. The level-13 frame is generated with `zstd -13` from the same `jsonreal.raw`; the corpus carries only zst1/3/9.

`perf stat -e cycles:u,instructions:u,branches,branch-misses`, per decode:

<!-- prettier-ignore -->
| cell | cycles | x | instructions | x | IPC | ref IPC | branches | x | branch misses | x |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 stream | 60.33M | 1.022 | 195.19M | 1.019 | 3.24 | 3.24 | 23.46M | 1.323 | 0.767M | 1.084 |
| jsonreal.zst13 stream | 55.58M | 1.021 | 173.88M | 1.023 | 3.13 | 3.12 | 20.58M | 1.333 | 0.643M | 1.127 |

The reference side reads 59.03M cycles, 191.49M instructions and 17.73M branches at zst3 and 54.44M cycles, 170.02M instructions and 15.44M branches at zst13. The band is therefore instruction-side at parity IPC, not a stall or memory residue: `minor-faults` is 2,231 against 2,230 over the 20 decodes, and the whole +3.7M instruction and +1.3M cycle excess is accounted for by a newly named term. We retire 5.7M more branch instructions per decode, +32 to +33 percent, while retiring 2.0M fewer non-branch instructions, so the net +3.7M is a branch-stream excess. The reference's branch count is not a symbol artifact: the branch-event `perf record` attributes 66.9 percent of its 17.73M to `ZSTD_decompressSequences_bmi2`, where ours splits the same class over the executor (61.0), the FSE build (11.0), the two NCount/weights readers (6.6), the wrapped copy (4.3) and the X2 fill (2.1), consistent with the reference folding those bodies into two symbols. The branch-miss excess, +0.06 and +0.07M, prices at under 1 percent of the frame at the box's miss cost and is not the term.

The cycle shares, `perf record -F 8000 -e cycles:u` over 100 decodes of jsonreal.zst3, ours against the reference:

<!-- prettier-ignore -->
| region | ours | reference |
|---|---:|---:|
| fused executor | 55.79 | 60.00 (`ZSTD_decompressSequences_bmi2`) |
| checksum absorb | 16.28 | 15.81 (`ZSTD_decompressContinue`) |
| sequence FSE build | 6.37 | 5.31 |
| output copy (`__memmove`) | 5.38 | 7.33 |
| X2 literal loop | 5.88 | 1.05 (`HUF_readDTableX2`) |
| wrapped-generation match copy | 2.34 | - |
| section/table readers | 3.88 | 0.72 |

We hold the smaller executor share and pay 2 points less in the output copy, which is the flat-buffer drain against the reference's in-`Continue` hand-off; the rebuild-chain and X2 regions run above the reference's symbol shares, the recorded per-block setup excesses. The `perf record -e instructions:u` shares repeat the split (`execute_decoded_flat_bmi2` 54.45, checksum 15.08, FSE build 5.92, wrapped copy 4.82, X2 loops 7.36, memmove 3.05 against the reference's executor 61.84, `Continue` 13.77, memmove 7.17, FSE build 5.25).

The largest streaming-only instruction term after the executor is the wrapped-generation copy, whose call site is not rare on this shape: it is reached on 3.2 to 10.5 percent of sequences. `copy_wrapped_match` carried `#[cold]`, so the call is placed in `.text.unlikely` and the caller's whole branch is treated as unlikely. Removing the attribute is byte-identical and moves the instruction counts by more than the wall band, but in opposite directions on the two instantiations of the same generic loop:

<!-- prettier-ignore -->
| frame | stream base | stream form | x | bulk base | bulk form | x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 195.19M | 189.97M | 0.973 | 180.69M | 188.18M | 1.041 |
| jsonreal.zst13 | 173.88M | 170.31M | 0.980 | 159.70M | 166.21M | 1.041 |

The form removes 5.22M and 3.56M instructions from the stream frame, 2.7 and 2.1 percent, and adds 7.48M and 6.51M to the bulk frame at identical hot-loop source, because the attribute on the out-of-line callee changes the shared generic loop's codegen for both monomorphizations. That is R143's placement draw, not a cheaper copy. A position-balanced `flock -x` session (four alternating rounds a side, 200 ms per cell, `--parallel 1`, the generated zst13 frames plus dll100.zst3; the zst1/3/9 corpus cells were not selected because the driver ran from the target directory) reads the two sides' medians in MiB/s:

<!-- prettier-ignore -->
| cell | base | form | delta |
|---|---:|---:|---:|
| jsonreal.zst13 stream | 3122 | 3137 | +0.48% |
| textreal.zst13 stream | 1448 | 1456 | +0.55% |
| dll100.zst3 stream | 1655 | 1682 | +1.63% |
| jsonreal.zst13 bulk | 2992 | 3040 | +1.59% |
| textreal.zst13 bulk | 1653 | 1613 | -2.42% |
| dll100.zst3 bulk | 1729 | 1656 | -4.19% |

The stream gains stay inside the 2 percent band, and the bulk cells that carry the form's +4 percent instruction tax read -2.4 and -4.2 percent, so the form is refused on the wall as well as on its instruction control. The diff and the binary it was measured as are `/root/programs/fork/zstdx-targets/r146-j/r146-j-decwrap-nocold.patch` and `.../zstdx-bench-cand`, with the base build beside them as `.../zstdx-bench-base`.

The lane lands no decode change. The branch-stream excess is the one term this round names without a mechanism: it is spread across the executor and the per-block entropy readers in the event samples, and the executor-side part sits in the same fused loop whose every instruction cut has re-rolled placement. Reopening for the band stays the R142/R143 conditions; the added one is a symbol split of the +5.7M branch instructions at a sampling period that resolves the fused loop, then a form that removes branches there without moving the never-wrapped instantiation.

### The R147 literal-loop census: the X2 share is a symbol split

The 2026-12-14 R147 lane read the X2 literal term by shape rather than size, because R146 put the X2 literal loop at 5.88 percent of our cycles against the reference's 1.05, a ratio that would mean a loop-structure difference. The ratio is an attribution artifact. The reference's literal decode is the hand-written amd64 asm pair, `HUF_decompress4X1_usingDTable_internal_fast_asm_loop` and its 4X2 twin, and `perf` leaves those samples in a raw-address bucket (`[unknown]` in `perf script -F ip,sym`): 2.25 percent of cycles resolve into the 4X1 asm loop's range and 2.86 into the 4X2 one's at zst3, 5.1 in total at zst13, against the process's `MMAP2` text base because the `.S` functions carry no line or unwind info at the recorded offsets. R146's 1.05 percent is `HUF_readDTableX2_wksp`, the double-symbol *table build*. Counted whole, the literal decode loops read 6.89 percent of cycles against the reference's 6.68 at zst3, and 5.1 against 5.7 at zst13; the X2 loop alone reads 3.64 percent (2.29 fast plus 1.35 tail) against 3.77 (2.86 asm plus 0.91 wrapper).

The harness is R146's one-side-per-process driver (`dec-driver <zx|ref> <frame> <iters> <pull>`), 64 KiB pulls, no calibration decode, at `/root/programs/fork/zstdx-targets/r146-l/driver`, with the corpus's `jsonreal.zst3` and the generated `jsonreal.zst13`. `perf stat -e cycles:u,instructions:u,branches:u,branch-misses:u` over 20 decodes a side, pinned to one core, per decode (x is zstdx over the reference throughout):

<!-- prettier-ignore -->
| cell | cycles | x | instructions | x | branches | x | branch misses | x |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 stream | 59.55M | 1.010 | 195.19M | 1.019 | 23.27M | 1.326 | 0.743M | 1.081 |

The reference side reads 58.94M cycles, 191.49M instructions and 17.54M branches, which reproduces R146's own row within a percent. The cycle shares, `perf record -F 6000 -e cycles:u` over 60 decodes a side, ours against the reference: fused executor 57.37 against 62.48 (`ZSTD_decompressSequences_bmi2`), checksum 13.70 against 13.83 (`ZSTD_decompressContinue`), sequence FSE build 5.61 against 4.82, output copy 4.58 against 8.32, wrapped-generation copy 4.48 against none, X1 literal loop 3.25 against 0.51 (`HUF_decompress4X1_usingDTable_internal_fast`), X2 literal loop 2.29 against 0.91, X2 tail 1.35 against none, section table selection 1.81 against none, and the reference's asm loops as the 5.26 `[unknown]` bucket. The literal decode is therefore at parity in cycles and the R146 term is closed.

Branch counts, `callgrind --tool=callgrind --branch-sim=yes` on the same driver at three decodes a side, per decode (the Bc column is executed conditional branches; the hardware event also counts unconditional ones, which is why the whole-process totals differ in scale):

<!-- prettier-ignore -->
| region | ours Bc | reference Bc | ours Ir | reference Ir |
|---|---:|---:|---:|---:|
| fused executor | 15.26M | 12.81M | 128.83M | 128.66M |
| wrapped match copy | 0.50M | inline in the executor | 4.88M | - |
| literal X1 loop | 49,800 | 37,461 | 4.99M | 4.26M |
| literal X2 loop | 44,459 | 83,475 | 7.05M | 7.50M |
| literal X2 tail | 210,726 | in the X2 wrapper | 1.14M | 0.65M |
| section table selection | 445,626 | folded into the readers | 2.99M | - |
| process total excluding libc `memcpy`/`memset` | 19.47M | 15.77M | 193.07M | 188.78M |

The libc `memcpy` loop's simulated branch count (37.6M and 37.3M per decode) sits outside these totals: it is the streaming drain copy and `rep`-style vector decoding inflates its branch simulation.

Per literal block, the literal decode pays 437 branches per X1 section (114 sections) against the reference's 329, and 285 in the X2 fast loop plus 1,351 in the X2 tail against the reference's 535 per X2 section (156 sections). Per long-literal run, the fused executor pays one branch on `ll > 16` and one branch per 16-byte wildcopy trip on both sides, so the literal path inside the executor is symmetric: `copydump` censuses 906,934 literal runs of 1,700,757 bytes, 947,341 literal copy trips and 40,407 wildcopy trips beyond the unconditional first 16 bytes, i.e. the gate is taken on under 4.5 percent of runs and the literal copy reads 947K branches in both loops.

The loop assembly holds the same shape. Our X1 loop decodes 20 symbols per round, five per stream, with four reloads and one conditional back-edge (`jb` from `0x9ae2d` into the unrolled body at `0x9ab60`, 189 instructions per round, with no branch inside a lookup); the reference's `4X1_loop_body` runs about 200 instructions per round with the identical `ja` bottom. Our X2 stretch is the ported `4X2_loop_body` shape, 20 lookups and four reloads behind one `cmp`/`jb`. Both sides branch once per 20 symbols, roughly once per 30 bytes of literals; no branch sits inside a lookup or inside the copy. The literals' end test is the per-sequence gate `i_lit_end > lit_end || o_match_end > oend_w`, two conditional branches, the same position as the reference's `UNLIKELY` trip, and the RLE literal case is one match on the section type per block: `decode_literals` reads 4,961 branches and 48,122 instructions per decode, 0.02 and 0.03 percent of the frame.

The whole-process conditional-branch excess is 3.70M per decode and the literal decode contributes 0.18M of it, 5.0 percent: 49,800 plus 44,459 plus 210,726 against 37,461 plus 83,475. The rest is the fused executor's per-sequence edges (+2.45M, at instruction parity: 128.83M against 128.66M), the streaming-only wrapped copy (+0.50M) and the per-block entropy readers (+1.2M). No form lands: a literal-loop edit is bounded by 5 percent of a 1.010 cycle band, the X2 tail is the largest literal term at 210,726 branches and 1.14M instructions, 0.58 percent of the frame's instructions, so it cannot reach the 2 percent wall band either, and the executor forms stay refused with their records.

Reopening condition: a symbol split that resolves the out-of-line wrapped copy and the fused loop separately on the hardware branch event, then a form that removes executor branches without moving the never-wrapped instantiation's codegen; or a streaming entry that hands the block body over as a slice. The reference's literal loops must be priced through their `[unknown]` sample bucket, never through the table-build symbols.

### The R148 executor branch census: the match copy's loop shape

The 2026-12-14 R148 lane turned R147's fused-executor branch term (15.26M against 12.81M Bc at instruction parity, +2.45M) into a per-test census: `callgrind --dump-instr=yes --branch-sim=yes` on R146's one-side-per-process driver at `/root/programs/fork/zstdx-targets/r146-e/driver`, one jsonreal.zst3 decode a side, the per-instruction Bc joined to the annotated source line (`census.py`, `annotate.py`, `lines.py` in that directory), 271 blocks and 906,934 sequences a decode. x is zstdx over the reference throughout.

Per-test conditional-branch executions per decode, ours against the reference, with the test naming the source gate:

<!-- prettier-ignore -->
| test | ours | reference |
|---|---:|---:|
| loop entry / back edge | 907,205 | 906,934 |
| offset tier (`of_bits > 1`) | 906,934 | 906,934 |
| repcode select (`of_bits == 0`) | 117,989 | 117,989 |
| repcode zero rejection (`offset == 0`) | 117,989 | folded into a cmov |
| match-length bits (`ml_bits > 0`) | 906,934 | 906,934 |
| reload gate (31 against 38 accumulator) | 906,934 | 906,934 |
| literal-length bits (`ll_bits > 0`) | 906,934 | 906,934 |
| transition gate (`rem != 0` / `!isLastSeq`) | 906,934 | 906,934 |
| edge path (`lit_end` / `oend_w`, two tests) | 1,813,868 | 1,813,868 |
| literal wildcopy trip | 66,976 | inside `ZSTD_wildcopy` |
| short literal (`ll > 16`) | 906,934 | 906,934 |
| wrapped dispatch | 906,934 | 906,934 |
| wrapped window / extDict pair | 196,683 | 196,692 |
| reload bodies (two tests a call) | 1,814,042 | 1,817,719 |
| match-copy distance (`offset >= 16`) | 906,934 | 841,379 + 1,682 |
| match-copy loop edge | **3,328,489** + 7,690 | **859,257** + 2,217 |

Every per-sequence test is at parity; the offset tier, the repcode chain and the reload are not the excess. The one term is the match copy: our `wildcopy_match` runs a 16-byte-chunk loop that covers the whole match length, so a short match pays one loop-edge conditional and a long one `ceil(ml/16)`; the reference's `ZSTD_wildcopy` copies the first 16 bytes before the loop, returns on `16 >= length`, and runs two 16-byte chunks per trip, one conditional per 32 bytes. R148 landed that shape. `WILDCOPY_SLACK` grows 16 to 32 for the 31-byte overshoot, the executor's non-HEADROOM gate moves to `out_end - 32` and the MT stage-B `OutRegion` cap and the piece read-top arithmetic follow it; output bytes are unchanged (`parity --cases 1000 --mt 2,4` clean, `mtcheck` on the corpus plus dll100.zst3 and the two zst13 real axes clean on every worker count).

The census of the landed build, same driver and frame:

<!-- prettier-ignore -->
| quantity | base | landed | delta |
|---|---:|---:|---:|
| match-copy loop edge | 3,328,489 | 907,886 | -2,420,603 |
| match-copy short gate (`ml > 16`) | - | 903,161 | +903,161 |
| whole-frame conditional branches | 57,427,487 | 55,910,355 | -1,517,132 |
| whole-frame mispredicts | 1,357,069 | 1,190,941 | -166,128 |
| fused executor Bc | 15.76M | 14.25M | -1.52M |

The wall, twelve position-alternated rounds of six a side, `flock -x`, `--parallel 1`, 200 ms cells, medians in MiB/s, base against landed:

<!-- prettier-ignore -->
| cell | base | landed | delta |
|---|---:|---:|---:|
| jsonreal.zst3 stream | 2851 | 2918 | +2.35% |
| jsonreal.zst13 stream | 3142 | 3206 | +2.05% |
| jsonreal.zst3 bulk | 2926 | 3037 | +3.78% |
| jsonreal.zst13 bulk | 2915 | 3031 | +3.96% |
| textreal.zst3 stream | 1479 | 1508 | +1.96% |
| textreal.zst13 stream | 1455 | 1479 | +1.62% |
| textreal.zst3 bulk | 1554 | 1600 | +2.96% |
| textreal.zst13 bulk | 1667 | 1738 | +4.26% |
| dll100.zst3 stream | 1671 | 1695 | +1.44% |
| dll100.zst3 bulk | 1746 | 1776 | +1.72% |
| json.zst3 stream | 1856 | 1895 | +2.13% |
| json.zst3 bulk | 2069 | 2179 | +5.32% |
| text.zst3 stream | 1651 | 1706 | +3.33% |
| text.zst3 bulk | 1710 | 1786 | +4.45% |
| skewed.zst3 stream | 1572 | 1577 | +0.29% |
| skewed.zst3 bulk | 1657 | 1679 | +1.30% |

All 44 cells of the session moved with the change except `skewed.zst19.bulk` at -0.09 percent, so the term converts on its own control and not as a placement draw: the cut is 1.52M of the 3.70M whole-frame conditional-branch excess at +1.9 percent instructions, and the bulk cells gain more than the stream cells, which is the same copy running at both ends.

The two other shapes were priced and refused before the edit. An offset or sequence-length tier that the reference folds into a table or an arithmetic bound does not exist: the offset tier, both length gates and the transition gate read identical counts on both sides, so the whole tier class is worth 0 branches. The repcode chain's test order is worth 117,989 branches, the `offset == 0` rejection the reference spells as a cmov, which is 0.2 percent of the frame's conditional branches and under 0.1 percent of its wall. The band's share of the 2.45M executor term is the pricing unit: the located excess costs 1.30M cycles over 3.70M branches, about 0.35 cycles each, so 2 percent of the reference's 59.03M-cycle frame is roughly 3.3M conditional branches, which is more than the executor term could ever recover; only a form that removes most of a term clears the band, which is what the match-copy loop does at 2.42M of its own 3.34M trips.

The session's cells are `/root/programs/fork/zstdx-targets/r146-e/ab-*.log`, the binaries `.../zstdx-bench-base` and `.../zstdx-bench-cand`, the callgrind outputs `.../cg/{zx1,ref1,cand1}.out` with the annotated sources beside them.

## Uniform code literals

The skewed corpus has 16-symbol alphabets whose weights are all equal, so every literal code has length 4. That uniform code is the whole gap on `skewed.zst19`: callgrind on the R151 baseline attributes 64.34% of a streaming decode's 787.7M instructions to `decompress_4streams_interleaved_x2_bmi2` and 80.00% of a bulk decode's 422.4M, with `xxh64::Xxh64::absorb` at 8.79% and 10.93% and `execute_decoded_flat_bmi2` at 6.25% and 7.69%.

`build_flat_tables` (2026-12-16, R151 lane AR) recognizes a uniform code space up to length 5 and stores the code-ordered symbols plus a `2L`-bit pair table. The 4-stream path validates each lane's byte length and stop bit against `n*L` bits before decoding `K` pair windows per 64-bit load, and writes unaligned `u16` pairs; anything whose geometry differs falls back to the generic X1/X2 loops. Three interleaved `dec-st` matrix rounds per side read:

| cell | base | candidate | delta | x |
|---|---:|---:|---:|---:|
| skewed.zst1 bulk | 3159 | 5032 | +59.3% | 0.969 to 0.610 |
| skewed.zst1 stream | 3014 | 4651 | +54.3% | 0.932 to 0.603 |
| skewed.zst3 bulk | 1674 | 1934 | +15.5% | 0.945 to 0.812 |
| skewed.zst3 stream | 1539 | 1823 | +18.5% | 0.976 to 0.821 |
| skewed.zst9 bulk | 1010 | 1017 | +0.7% | 0.788 to 0.794 |
| skewed.zst9 stream | 830 | 836 | +0.7% | 0.863 to 0.858 |
| skewed.zst19 bulk | 2903 | 4274 | +47.2% | 1.023 to 0.692 |
| skewed.zst19 stream | 2732 | 3975 | +45.5% | 0.981 to 0.670 |

skewed.zst9 moves 0.7% because its uniform literals are a few percent of the frame. The json and text controls stay within 0.6% on every cell, and both default and paranoid test suites pass with the generic fallback unchanged.

## The R152 dll100.zst1 literal-loop selection cut

The 2026-12-16 R152 lane 20 re-read the single-thread `dec-st` matrix after the R151 uniform-Huffman path, one 500 ms locked serial run over the core three shapes at zst1/3/9/19 and the real axes plus dll100 at zst1/3/9/19. Every core cell now leads: json reads x0.872 to 0.965, text x0.875 to 0.966 and skewed x0.597 to 0.849 over bulk and stream, the skewed cells carried by the uniform flat path and the rest by the accumulated table and copy rounds. The only cells at or above x1 on the base tree 8ef4d717 were the real axis's `jsonreal.zst1.stream` at x1.010 (0.987 bulk) and the dll100 level-1 pair:

<!-- prettier-ignore -->
| cell | bulk x | stream x |
|---|---:|---:|
| jsonreal.zst1 | 0.987 | 1.010 |
| jsonreal.zst3 | 0.967 | 0.991 |
| jsonreal.zst9 | 0.967 | 0.997 |
| textreal.zst1 | 0.933 | 0.946 |
| textreal.zst3 | 0.859 | 0.867 |
| textreal.zst9 | 0.848 | 0.880 |
| dll100.zst1 | 1.002 | 1.012 |
| dll100.zst3 | 0.946 | 0.968 |
| dll100.zst9 | 0.935 | 0.965 |
| dll100.zst19 | 0.924 | 0.958 |

The throwaway two-implementation driver (`dec-driver` rebuilt against this tree, `StreamingDecoder` at 64 KiB pulls against the zstd crate's `stream::read::Decoder`, five decodes a side, the matrix's own libzstd 1.6.0 gcc reference) puts `jsonreal.zst1.stream` at cycle and instruction parity, 58.83M against 58.85M cycles and 192.9M against 193.1M instructions per decode, so its matrix x1.010 is the cell's fixed construction and pull overhead, not a loop gap. The same driver prices `dll100.zst1.stream` at 1.830B against 1.805B cycles (x1.014), 6.179B against 6.059B instructions (x1.020), 540.4M against 459.6M branches (x1.176) and 18.03M against 16.90M branch misses (x1.067).

The callgrind per-function 3-minus-1 diffs name the mechanism on `dll100.zst1.stream` (per decode; valgrind's memcpy counts inflate both sides' copy rows, so the hardware `perf stat` totals are the whole-frame reference here):

<!-- prettier-ignore -->
| component | ours | libzstd |
|---|---:|---:|
| literal X1 loop | 358.3M | 126.8M (asm loop `0x8bc80`) |
| literal X2 loop | 39.5M | 222.0M (asm loop `0x8c0fd`) |
| literal X2 finish/wrapper | 4.1M | 6.3M |
| fused executor | 652.2M | 678.3M (normal plus split-lit-buffer) |
| fused total, per decode | 1,394.4M | 1,390.7M |

`perf record -F 4000 -e cycles:u` over 20 decodes gives the cycle split: our literal loops hold 29.45 percent of the frame (26.81 in the Rust X1 loop and 2.64 in the asm X2 loop) against the reference's 27.12 percent (25.72 in the two asm loops' raw-address bucket plus 1.40 in the X2 wrapper), a +9.6M cycle deficit on a frame whose whole deficit is 5M cycles. The loop counts overshoot because the table build's selection differs: a throwaway census on the same frame counts 1,146 compressed-literals sections, of which `select_x2_table`'s `HUF_selectDecoder` cost model selects X2 for 554 covering 29.4M literals; the extra 80% pairing gate inside `build_x2_table` then rejects 381 of those 554, covering 23.8M of the frame's 44.9M literal bytes, with eligible-slot fractions 0.55 to 0.79 (p10 0.59, p50 0.75, p90 0.79; 374 at tl=11, six at tl=10 and one at tl=9). Only 173 sections built an X2 table, while libzstd's `HUF_readDTableX2_wksp` builds one for all 554 selected sections. The gate was calibrated while the X2 loop was the Rust body; the asm X2 stretch changed that cost, and the rejected sections spent their cycles in the slower X1 body.

The landed cut removes the 80% gate from `build_x2_table` and its test reference, leaving table selection wholly to `select_x2_table`, and `build_decoder_selected` now takes the X1 fill only when `use_x2` is false. Output is byte-identical by construction, the decoders and output addresses unchanged. On the same throwaway build, callgrind per decode reads 1,397.0M to 1,382.7M instructions, −14.3M or −1.0 percent: X1 loop −217.2M, X2 loop +189.5M, X2 finish +7.6M, `prepare_section_table` (with the inlined X2 build) +8.5M and `fill_decode_tables` −2.65M. Hardware `perf stat` reads 1.236B to 1.222B instructions per decode, −1.1 percent, over three decodes a side.

The locked position-balanced `dec-st` A/B ran 16 alternating invocations, eight per side, at a 250 ms per-side budget and `--parallel 1` over json, text and skewed at every curated level, jsonreal and textreal at zst1/3/9 and dll100 at zst1/3, medians of the per-invocation MiB/s:

<!-- prettier-ignore -->
| cell | base | candidate | delta | base x | candidate x |
|---|---:|---:|---:|---:|---:|
| dll100.zst1 bulk | 1514.0 | 1548.5 | +2.28% | 1.000 | 0.981 |
| dll100.zst1 stream | 1447.5 | 1477.0 | +2.04% | 1.014 | 0.996 |
| dll100.zst3 bulk | 1765.5 | 1778.0 | +0.71% | 0.944 | 0.940 |
| dll100.zst3 stream | 1678.0 | 1697.0 | +1.13% | 0.970 | 0.962 |
| jsonreal.zst1 stream | 2881.0 | 2892.5 | +0.40% | 1.009 | 1.007 |
| jsonreal.zst3 stream | 2892.5 | 2910.0 | +0.61% | 0.991 | 0.986 |
| jsonreal.zst9 stream | 3153.5 | 3174.5 | +0.67% | 1.000 | 0.994 |

Every other control cell stays inside ±1 percent: the largest moves are `skewed.zst19.stream` −0.98, `skewed.zst3.bulk` −0.82 and `json.zst19.bulk` −0.77 percent, with json, text and skewed at zst1/3/9/19 and the real bulk cells inside their noise. The four-invocation pre-run read the target at +2.66 percent bulk and +2.14 percent stream. The gates were byte-identical and clean: `parity` 0 hard divergences (804 oneshot-asymmetry, 374 block-cap), parity forced to both `ZSTDX_DEC_SIMD_TIER=scalar` and `=bmi2`, `tierdiff` over 32 corpus and big frames in 96 cells ALL OK, `mtcheck` over corpus and big ALL OK, corruption smoke 128 rounds on six frames, and the debug, no-default-features and paranoid test suites.

The target cells cross from deficit to lead, x1.014 to x0.996 stream and x1.000 to x0.981 bulk, and the remaining open streaming deficit is `jsonreal.zst1.stream` at x1.007, whose named terms stay with the open `jsonreal-stream-wrap-instantiation` item. The candidate was measured as `/root/programs/fork/zstdx-targets/r152-decst/zstdx-bench-base` and `.../zstdx-bench-cand`, logs `ab-*.log`; the source diff is `.../r152-decst-x2-pairing-threshold.patch`.

## The per-block entropy table census

The table machinery prices at about 5.5 percent of the dll100 decode wall, and one dll100.zst3 decode pays about 3.9K sequence-table and 1.2K X1 Huffman rebuilds, so a per-decoder cache of built tables keyed on the description bytes looked like it could cut repeated work. A throwaway build instrumented every rebuild site of the one-shot single-threaded path, hashed the description bytes each rebuild consumed together with the table kind and its accuracy log or table log, and counted per frame how many rebuilds receive a description byte-identical to an earlier one of the same kind. The share is 3 percent of the sequence rebuilds and 0.4 percent of the Huffman rebuilds: the descriptions are per-block unique work, and the cache's whole ceiling is 0.20 percent of the frame's instructions, about 0.1 percent of its wall.

| frame | blocks | seq rebuilds | seq repeats | X1 rebuilds | X1 repeats | weights FSE rebuilds | weights FSE repeats |
|---|---:|---:|---:|---:|---:|---:|---:|
| dll100.zst1 | 1171 | 3487 | 111 (3.2%) | 1146 | 18 (1.6%) | 1146 | 465 (40.6%) |
| dll100.zst3 | 1756 | 4028 | 123 (3.1%) | 1178 | 5 (0.4%) | 1178 | 289 (24.5%) |
| dll100.zst9 | 1883 | 3289 | 100 (3.0%) | 1057 | 0 (0.0%) | 1057 | 185 (17.5%) |
| dll100.zst19 | 2494 | 5352 | 142 (2.7%) | 1138 | 0 (0.0%) | 1138 | 449 (39.5%) |
| json.zst3 | 257 | 771 | 1 (0.1%) | 229 | 27 (11.8%) | 229 | 200 (87.3%) |
| json.zst9 | 257 | 478 | 6 (1.3%) | 222 | 3 (1.4%) | 222 | 185 (83.3%) |
| text.zst3 | 257 | 33 | 6 (18.2%) | 8 | 0 (0.0%) | 8 | 0 (0.0%) |
| skewed.zst3 | 256 | 768 | 180 (23.4%) | 4 | 3 (75.0%) | 4 | 3 (75.0%) |
| skewed.zst9 | 256 | 768 | 302 (39.3%) | 2 | 1 (50.0%) | 2 | 1 (50.0%) |
| random.zst3 | 256 | 0 | 0 | 0 | 0 | 0 | 0 |
| zeros.zst3 | 256 | 3 | 0 (0.0%) | 0 | 0 | 0 | 0 |

dll100.zst3 holds 1756 blocks over its 104.9 MB of output, not the about 800 the 128 KiB block cap suggests, because entropy-coded blocks average 60 KB; the census counts 3928 explicit descriptions plus 100 predefined installs, where the R106 mapping recorded 3,903 for this side and 3,928 for libzstd, so the census reproduces the mapping's second column exactly and the repeat share holds either way. Every dll100.zst3 block re-describes all three sequence tables, with no Repeat-mode stream in the frame at all; dll100.zst9 and zst19 do carry the wire's own reuse, 91/139/145 and 86/184/129 Repeat-mode streams, and still repeat only 3.0 and 2.7 percent of their explicit descriptions. The dll100.zst3 repeats split 51 of 1339 LL, 32 of 1350 OF and 40 of 1339 ML, and they sit far apart: an LRU of 32 entries catches 26, 12 and 26 of them, and most land 64 or more blocks after their twin, so even the recurring descriptions are not recent.

The one class with a large repeat share is the weights FSE table that decodes a Huffman description, 289 of 1178 on dll100.zst3 and 200 of 229 on json.zst3. It is the table of at most 64 entries that the weights header builds, about 3K Ir per build and 0.3 percent of the frame, so its 289 repeats buy 0.07 percent; the Huffman description that owns it repeats 5 times.

Priced on the three frames the build was profiled on, callgrind Ir split by function: dll100.zst3 reads 17.9K Ir per sequence rebuild and 44.1K per Huffman rebuild of 1187.1M total, json.zst3 22.6K and 11.4K of 329.3M, skewed.zst3 21.4K of 387.2M.

| frame | seq repeats | X1 repeats | ceiling Ir | share of the frame's Ir |
|---|---:|---:|---:|---:|
| dll100.zst3 | 123 | 5 | 2.42M | 0.20% |
| json.zst3 | 1 | 27 | 0.33M | 0.10% |
| skewed.zst3 | 180 | 3 | 3.85M | 1.00% |

skewed is the best shape the census found, its 180 ML repeats giving 23.4 percent of the sequence rebuilds, and it prices at 1.0 percent of the frame's instructions on a shape outside the dll band. The wire's own reuse already costs nothing: a Repeat-mode stream skips the rebuild, and the predefined installs collapse to 100 builds per dll100.zst3 frame behind the existing flag. What the census leaves is the per-block build itself, 3928 distinct descriptions over 1756 blocks, which no cache can remove. The falsification and its reopening condition are on the [negative](../negative/decoding.md) page.

## The per-block entropy rebuild diet

The 2026-11-29 R130 round priced the rebuild chains function by function with the R127 driver re-run on the current tree: callgrind at one and three iterations with the fixed input cost dropped, the same reused-decoder bulk shape, both implementations through it, and the per-function 3-minus-1 diffs. It also re-read dll100, which the record had at 1.1x per sequence build: the same driver prices dll100.zst3 at 12.8K against libzstd's 9.0K per build, the 1.4x jsonreal and textreal read, so the per-build excess is a shape-independent Rust-body volume residue, not a wide-table-geometry or cache-line one. The five passes and their counts per jsonreal.zst1 frame (852 sequence tables, 240 X2 and 43 X1 Huffman tables, 283 weights-FSE tables, 852 sequence descriptions and 283 weight descriptions):

| rebuild | before | after | libzstd | before x | after x |
|---|---:|---:|---:|---:|---:|
| sequence FSE build | 15.88K | 14.20K | 11.29K | 1.41 | 1.26 |
| X2 Huffman fill | 28.9K | 24.0K | 12.96K | 2.23 | 1.85 |
| X1 Huffman fill | 6.60K | 6.60K | 4.16K | 1.59 | 1.59 |
| weights-FSE decode | 13.07K | 9.82K | 6.75K | 1.94 | 1.45 |
| FSE description parse | 4.39K | 2.94K | 1.43K | 3.07 | 2.05 |

Per decode the chains read 30.5M against the reference's 16.0M instructions before the diet and 23.4M after, and the whole frame 192.4M against 190.9M before and 185.8M after, x1.008 to x0.973. dll100.zst3 reads the same shape: the sequence build 12.82K to 11.44K per build against libzstd's 9.04K, x1.42 to x1.27, the description parse 3.73K to 2.48K against 1.29K, x2.9 to x1.9, and the whole decode 1141.3M to 1124.3M instructions, x1.019 to x1.004.

Four changes landed, all byte-identical by construction. The X1 and X2 fills sized their tables through `Vec::resize(_, 0)` and paid an 8 KiB and 2 KiB zero fill per rebuild that the rank spans then overwrote slot for slot; both now write through `spare_capacity_mut` and publish the length behind the Kraft equality, which deletes 2.16M instructions per jsonreal.zst1 decode (`__memset_avx2_unaligned_erms` 4.32M to 0.16M over two decodes) and the whole of dll100's pre-fill. The NCount description reader was the generic forward `BitReader`, whose per-call `Result`, byte-relative index arithmetic and branch ladder cost 3.07x the reference; `read_probabilities` now reads a 64-bit little-endian window refilled as the cursor crosses a byte boundary and zero padded past the end, in `FSE_readNCount_body`'s own shape, with the one-bit short-form tolerance and the truncation error points preserved (pinned by `ncount_parse_matches_bit_reference` against a bit-at-a-time reference over every encoder description and every truncation of it). The `BitReader` it replaced has no other caller and left the tree. The X2 wide-span fill doubled a seeded eight-entry prefix through `copy_to_nonoverlapping` per doubling step; it now writes four 64-bit stores per iteration in `HUF_fillDTableX2ForWeight`'s shape, 28.9K to 24.0K per build. The sequence spread's two stored-slot sites and its code-pair lookup indexed slices, paying a bounds check per slot; they now write through a raw cursor and read the pair unchecked behind the reader's `max_symbol` cap, 15.88K to 14.20K per build.

The gungraun decode cells against the pre-diet tree's saved baseline read -1.95 percent at l1 json, -1.92 at l1 text and -0.21 at l1 skewed, with -1.47 at l3 json and -1.38 at l3 text, and the reference side of every cell unchanged: the diet is whole-frame visible wherever entropy rebuilds occur and flat on the shapes that carry none.

The cycle side does not follow the instructions. The locked position-balanced `dec-st` A/B (four alternating invocations, 500 ms per side, `--parallel 8`) moved jsonreal.zst1 bulk x1.029/1.024 to x1.017/1.017 and left its absolute side 2825/2877 to 2912/2916 MiB/s, about 3 percent faster, while jsonreal.zst1 stream, zst3 and zst9 and every textreal cell stayed inside their noise bands (jsonreal.zst1 stream x1.046/1.039 to 1.046/1.047, textreal.zst1 bulk x0.962/0.953 to 0.953/0.952). `perf stat` over 20 streaming decodes of jsonreal.zst1 reads 4258.9M to 4164.6M instructions (-2.2 percent) at flat cycles, 1302.2M against 1302.3M: the deleted work is off the streaming path's critical chain and hidden by its pull loop. The bulk cell, which runs the same blocks into a flat buffer, is where the diet converts.

The X2 fill's class-pair hoist (R131, 2026-11-29) closed the reopening condition the R130 record named, at its instruction half. `build_x2_table`'s paired arm dispatched the span width through `fill_x2_span`'s `match` once per second symbol; the dispatch now sits once per class pair, the dominant width two writing its 64-bit pair store in a dedicated loop (`fill_x2_pair_span2`) and every other width keeping the runtime span, the reference's `HUF_fillDTableX2ForWeight` shape. The fill reads 14.2K Ir per build against the reference's 12.96K, 24.0K before the hoist, and jsonreal.zst1's whole decode 934.4M against 941.5M over three `prof dec` iterations, -2.36M per decode and -1.3 percent. The gungraun corpus cells read text.l1 -0.19, json.l1 +0.004, text.l3 -0.08, json.l3 -0.001, text.l9 -0.07, json.l9 +0.01 percent, with random and zeros exactly flat. The locked position-balanced `dec-st` A/B (four invocations, 500 ms per side) reads jsonreal.zst1 bulk +1.44 and stream +1.67 percent, zst3 +0.30/+0.11 and zst9 flat inside the cell's noise, every textreal cell inside +/-1 percent, so the instruction cut carries part of the jsonreal band's cycle side rather than staying hidden. One corpus control pays a placement tax: text.zst3.stream reads 10,724 to 10,974 MiB/s, +2.3 percent, reproduced at +2.7 with the const-generic fill shape and +2.4 with an `#[inline(never)]` helper boundary, while that cell's X2 rebuilds are about 1.3 percent of its 7.4M Ir and its instruction count falls 0.2 percent. The tax is recorded as a placement class in [negative mt-stream](../negative/mt-stream.md); its reopening condition is an isolated codegen unit for the fill. The fuller const-generic form read 12.1K per build at the same wall, so the smaller 14.2K body landed.

The round's X1 half hoisted the span-width dispatch out of the per-symbol iteration the same way. `fill_decode_tables` wrote each placed symbol's rank span through `[MaybeUninit<u16>]::fill`, so every symbol paid the slice fill's setup, two bounds checks against the spare capacity and, on a wide rank, two-byte stores; the width now dispatches once per rank through a raw cursor, the reference's `HUF_readDTableX1_wksp` `switch (length)`: one 16-bit store at width one, one 32-bit store at width two, 64-bit chunks at width four and eight and sixteen-entry chunks above. The X1 fill reads 6,589 to 4,852 Ir per build on jsonreal.zst1 bulk against libzstd's 4,160, 1.59x to 1.17x, and the profile 746.95M to 746.68M Ir over the same two decodes, exactly the fill's own share. Priced per component on that build: the counting-sort placement pass holds at 2,530 Ir (12 Ir per placed symbol over the 211 symbols the shape places) and the once-per-call code at 198, so the rank stores fall from 18.3 to 10.1 Ir per placed symbol. The placement pass is what stays, now 52 percent of the fill, and its reopening condition is an unchecked cursor behind the format's 11-bit weight cap and the 256-symbol bucket, [negative](../negative/decoding.md). Byte-identical behind `rank_grouped_fill_matches_scatter`, which now carries a mixed-span set (weights 7/6/5/4/3/1/1/1 tile 2^7 slots as spans 64/32/16/8/4 plus three single-slot ranks) so every store shape of the dispatch runs. The gungraun decode cells read text l3 -0.027 and text l9 -0.038 percent, the only two 1 MiB cells that build an X1 table, with every other zx cell and every reference cell bit-flat, and the locked position-balanced `dec-st` A/B (four interleaved invocations, 500 ms per side) reads jsonreal.zst1 bulk +0.89 and stream -0.68, zst3 +1.01/-1.38, zst9 0.00/-1.31 percent, every textreal control inside +/-0.3 percent.

What stays is per-slot Rust body volume on the two fills and the spread, and the per-entry remainder of each is fenced: the single-pass fused sequence build (R107, it gives the code fold back to the pass that walks the position sequence), the entry narrowing, the X1 BMI2 loop, the batched sequence decode and the four-symbol Huffman tier all stay falsified, [negative](../negative/decoding.md). The reopening condition is a form that removes per-slot indexing volume without reopening them, which for the spread means a symbol-staging field narrower than the packed slot, and for the X2 fill a class-pair loop that hoists the span-length dispatch out of the per-symbol iteration.

### The two above-parity sites' symbol split

The R130 diet left two rates above parity, the weights-FSE decode at 1.45x and the NCount description parse at 2.05x, and the R131 lane K round split both at symbol level to find what the per-build totals hide. The method is callgrind `--dump-instr=yes` on a `bench`-profile build (debug info is what names the inlined Rust bodies) with two harnesses: `zstdx-bench files bench/corpus/jsonreal.zst1 --budget-ms 1` for our side alone, and one `matrix --mode dec-st --shape jsonreal --budget-ms 5` process for both implementations, so libzstd's paths are priced on the same frames in the same run. The per-build figure is a call-graph arc's inclusive cost divided by its call count, which is iteration-independent, so no 3-minus-1 subtraction is needed. On jsonreal zst1/3/9 the two sides rebuild the same wire work, and per build:

<!-- prettier-ignore -->
| component | ours | libzstd | x |
|---|---:|---:|---:|
| weights description total (`read_weights` vs `HUF_readStats`) | 12,875 | 8,032 | 1.60 |
| ... NCount parse (`read_probabilities` vs `FSE_readNCount`) | 2,325 | 1,275 | 1.82 |
| ... FSE table build (`build_decoding_table` vs `FSE_buildDTable`) | 1,901 | 976 | 1.95 |
| ... weights decode loop, the residual | 8,649 | 2,773 | 3.12 |
| sequence FSE build (`build_packed_table` vs `ZSTD_buildFSETable`) | 13,526 | 10,764 | 1.26 |
| X1 Huffman fill (`fill_decode_tables`) | 4,588 | 4,160 | 1.10 |

The weights decode loop is the largest single residue of the two sites: libzstd's `FSE_decompress_usingDTable_generic` writes four symbols per iteration out of a raw cursor and reads one 4-byte table entry per symbol, where our loop pays `Vec::push`'s capacity check, two `Entry` loads and two recomputed `bits_remaining` per symbol pair. On jsonreal.zst1 bulk that site prices at 13,343 Ir per build, and its parse at 2,464 against 1,274 for `FSE_readNCount` on the mixed run above. The call counts land on the R130 census' frame (284 blocks, 852 sequence and 283 weight descriptions, 283 Huffman trees): 1,114 weights builds, 4,474 NCount parses and 154 X1 fills over the four `decode_all` calls of that run, the descriptions a block inherits from the running chain excluded on both sides.

One candidate per site was built and both were killed by the wall. The weights loop in `FSE_decompress_usingDTable_generic`'s shape (spare-capacity output cursor, one folded entry read and the termination test kept in a register) cuts `read_weights` 13,343 to 10,034 Ir per build at unchanged build counts, and on the locked position-balanced `dec-st` A/B (six interleaved rounds, 700 ms per cell) reads jsonreal zst1/zst3/zst9 bulk -0.41/-0.74/-0.60 and stream -0.84/-0.68/-0.43 percent. The NCount window's `load_window` copied the next 8 bytes through `copy_from_slice` on every refill (19 `__memcpy_avx_unaligned_erms` calls per parse); as an unaligned 8-byte load with the zero-padded copy left to the tail, the reference's `MEM_readLE32` shape, it cuts `read_probabilities` 2,464 to 2,055 Ir per parse and the decode's memcpy calls from 23.0K to 1.2K, and reads bulk +0.25/-0.13/-0.08 and stream -1.07/-0.89/-1.00 percent. Together they cut the whole 4-decode profile 747.1M to 741.6M Ir and read bulk -0.58/-0.86/-0.69 and stream +0.09/+0.05/+0.11 percent, with a second four-round A/B carrying the controls at json, text, skewed and dll100 inside +/-1.3 percent except the bimodal skewed.zst9.bulk and text.zst19.stream cells. A batched trailing-zero scan for the zero-run codes, the reference's `ZSTD_countTrailingZeros32(~bitStream)` shape, measured +8.2 percent on the parse site and was dropped in the same round: the real frames' runs are one to three codes, where the scan costs more than the walk. All three forms are byte-identical by construction, and the combined build passed `files`, `tierdiff`, `parity --cases 2000`, `mtcheck` and the corruption smoke, so the kills are placement-side: the two sites hold 1.3 and 1.4 percent of a jsonreal decode's instructions and the two cuts hold 0.5 and 0.25 percent of the frame each, under the build-to-build placement band, the class [negative mt-stream](../negative/mt-stream.md) already carries. The record and the reopening conditions are in [negative decoding](../negative/decoding.md).

## The description-ahead decomposition

The R130 diets left the per-block entropy rebuild chains as the jsonreal band's one named component, +4.1M cycles and +14.1M instructions, and the row that followed (todo 54) assumed the residue was latency, since the instruction cuts converted on the bulk cell and not on the streaming ones. The R131 probe attributes the chains cycle by cycle before any prefetch form was built, and the split inverts that assumption.

The method is the R127 driver's shape without the reference side: `perf record -e cycles:u` samples on the same solo decode the callgrind run profiles, so the cycle share and the instruction share of each rebuild site come off one code path and one build. The bulk side is `zstdx-bench files <frame>` (the reused-decoder `FrameDecoder::decode_all` loop the matrix bulk cells time) and the streaming side is `zstdx-bench prof dec <frame> 150` (64 KiB pulls), the two shares normalized on the decode symbols alone (`zstdx::decoding`, `huff0`, `fse`, `xxh64`) so the harness's allocation, page-fault and comparison samples drop out; the streaming runs carry an exact decode count (151 per process, the calibration decode included), which is what makes the per-build cycle figure below absolute.

Per-cell, with the chain taken as the three fills, the two description readers, the weights-FSE decode and the packed-table machinery:

<!-- prettier-ignore -->
| cell | path | chain cycles (% of decode) | chain Ir (% of decode) | cycles/Ir | executor (% of decode) |
|---|---|---|---|---:|---:|
| jsonreal.zst1 | bulk | 12.60 | 13.23 | 0.95 | 73.6 |
| jsonreal.zst1 | stream | 13.71 | 12.59 | 1.09 | 71.0 |
| jsonreal.zst3 | bulk | 13.27 | 12.45 | 1.07 | 72.3 |
| jsonreal.zst3 | stream | 13.07 | 11.65 | 1.12 | 71.5 |
| jsonreal.zst9 | bulk | 14.02 | 12.01 | 1.17 | 69.4 |
| jsonreal.zst9 | stream | 11.49 | 11.27 | 1.02 | 71.5 |
| textreal.zst1 | bulk | 8.56 | 6.92 | 1.24 | 82.0 |
| textreal.zst1 | stream | 7.76 | 6.50 | 1.19 | 83.4 |
| textreal.zst3 | bulk | 6.73 | 4.98 | 1.35 | 84.8 |
| textreal.zst3 | stream | 6.77 | 4.60 | 1.47 | 85.4 |

The chains are volume-proportional, not latency-bound. Their cycle share tracks their instruction share within 5 percent on jsonreal.zst1 bulk (0.95) and their largest deviation anywhere is 1.47x on textreal.zst3 stream, where the whole chain is 6.8 percent of the frame; a latency-bound pass would show its cycles far above its instruction share, as the copy-bound text cells do. The per-site split says the same thing on both shapes, cycles against instructions as shares of the decode:

<!-- prettier-ignore -->
| site | jsonreal.zst1 bulk | jsonreal.zst1 stream | textreal.zst1 bulk |
|---|---|---|---|
| sequence FSE build | 6.13 / 6.56 | 6.87 / 6.24 | 4.21 / 3.32 |
| FSE description parse | 2.16 / 1.35 | 1.52 / 1.29 | 0.98 / 0.62 |
| X2 Huffman fill | 1.80 / 2.56 | 2.43 / 2.41 | 1.74 / 1.66 |
| weights-FSE decode | 1.01 / 1.50 | 1.50 / 1.44 | 0.85 / 0.75 |
| X1 Huffman fill | 1.05 / 0.87 | 0.92 / 0.83 | 0.52 / 0.43 |
| weights-FSE build | 0.28 / 0.29 | 0.37 / 0.28 | 0.26 / 0.14 |
| X1 rank fill (lazy) | 0.17 / 0.10 | 0.10 / 0.11 | 0 |

The cache side closes the question. Under `perf record -e L1-dcache-load-misses` the chains carry 5.54 percent of the decode-only samples on jsonreal.zst1 bulk where they carry 12.60 percent of its cycles, 5.41 against 13.71 on the stream cell, and 3.53 against 8.56 and 3.75 against 7.76 on textreal.zst1, so their miss density is 0.39 to 0.48 of the frame's and the miss-heavy regions are elsewhere: the executor holds 69.1 percent of those samples on the bulk cell and the streaming drain copy 56.3 on the stream cell. The chains are ALU and dependency bound inside bodies of a few hundred bytes, which is the same per-slot Rust volume the diet rounds are already pricing, not an address-latency residue a prefetch can hide.

The absolute scale on jsonreal.zst1 stream: 60.6M cycles and 196.6M instructions per decode at IPC 3.24, with the chain's 8.31M cycles spread over about 2,270 rebuild sites, 3.7K cycles per site.

## The description-ahead prototype

Jsonreal's block descriptions are self-delimiting and every jsonreal block re-describes all three sequence tables and its Huffman tree, so a pass can locate and build block i+1's tables off the input slice without executing anything, and the block bodies then decode through the prefetched tables instead of rebuilding inline. That is a route libzstd never walks, because its decode is one serial build-then-execute chain per block. The form was built for the one-shot flat slice path (`decode_frame_flat`, which the bulk matrix cells and `decode_all` use): `decompress_block_flat_slice` consumes a `PrefetchedBlock` slot ringed in the decoder scratch, the block-body parse skips the descriptions it was handed and reads their recorded lengths instead, and the frame loop prefetches block i+1 at the end of block i. Blocks whose sequence streams are Predefined, RLE or Repeat, whose literals section is Raw, RLE or Treeless, or whose tables would have to inherit the running chain's state keep the inline rebuild, which owns the error positions; every jsonreal.zst1/zst3/zst9 block takes the prefetched path and the output stays byte-identical (`files` checks every corpus frame against its raw counterpart).

It is a loss on every real cell. The locked position-balanced A/B, four alternating rounds per side at a 300 ms per-cell budget on the bulk cell, medians in MiB/s:

<!-- prettier-ignore -->
| cell | base | prefetch | delta |
|---|---:|---:|---:|
| jsonreal.zst3 | 3091 | 3014.5 | -2.5% |
| json.zst3 | 2071 | 2017 | -2.6% |
| textreal.zst3 | 1646.5 | 1618 | -1.7% |

The single-thread hoist cannot pay because it creates no overlap: the tables are built earlier in program order, but the block body's execute loop is hundreds of thousands of instructions, far past any reorder window, so the same serial work moves and the pass adds the duplicate section-header parse on top. The prefetch is therefore a falsification with its numbers, and the form that could overlap is a producer off the executing thread, priced by the cycle shares above at 12.6 to 14.0 percent of a jsonreal decode and fenced by the per-block table handoff: the consumer reads its block's whole packed slot set (10 KB of sequence slots plus the Huffman table) out of the producer's core, the ownership-transfer class R130's in-dst zone entry measured. The record is in [negative decoding](../negative/decoding.md).

## The per-site rebuild attribution

Todo 54 carried the chains' remaining cycle excess as latency and asked for a per-site miss and stall attribution before another instruction diet. The R131 probe had already read the chains as volume-proportional; the 2026-12-08 R133 probe re-measured the same question per site and per cache level on this host, so the row closes on a measurement rather than on an inference.

The harness is one throwaway binary carrying both implementations, which removes the cross-process differential: our side decodes through `FrameDecoder::decode_all` and through `StreamingDecoder` with 64 KiB pulls, the reference through the zstd crate's `bulk::Decompressor::decompress_to_buffer` and `stream::read::Decoder`, the exact forms the matrix cells time, so the reference column here is the matrix's own libzstd 1.6.0 and not a second build. Every process knows the raw length from its caller and runs no calibration decode, so callgrind's per-function costs divide straight to per decode. Callgrind runs at one and three iterations with `--cache-sim=yes --branch-sim=yes` and the box's cache geometry (D1 32 KiB 8-way, LL 32 MiB 16-way = its L3), and every figure below is the per-function 3-minus-1 diff. `perf stat` runs in four-event groups so nothing is multiplexed, twenty iterations per cell. `perf record` samples at 8 kHz with `--inline` for the stall and miss shares, six iterations per cell.

The frames are the same 33.55 MB of output at jsonreal.zst1/3/9 and textreal.zst3, over 284/271/379/262 entropy-coded blocks, so a block averages 118.1/123.8/88.5/128.1 KiB of output and 15.1/13.7/8.3/45.4 KiB of compressed input. Every figure labelled per block below is the per-decode figure divided by that count.

Per decode, both sides and both shapes, from `perf stat`:

| cell | side | cycles | Ir | IPC | branch misses | frontend stalls | L1 load misses | L2 misses | DRAM fills | dTLB misses |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 bulk | ours | 67.9M | 189.9M | 2.80 | 829K | 10084K | 2464K | 118K | 661K | 13K |
| jsonreal.zst1 bulk | ref | 65.3M | 196.0M | 3.00 | 736K | 8840K | 2402K | 122K | 770K | 13K |
| jsonreal.zst1 bulk | x | 1.04 | 0.97 | 0.93 | 1.13 | 1.14 | 1.03 | 0.97 | 0.86 | 1.00 |
| jsonreal.zst3 bulk | ours | 66.3M | 185.9M | 2.80 | 781K | 9623K | 2734K | 201K | 961K | 13K |
| jsonreal.zst3 bulk | ref | 65.8M | 193.9M | 2.95 | 717K | 8664K | 2675K | 216K | 1067K | 13K |
| jsonreal.zst3 bulk | x | 1.01 | 0.96 | 0.95 | 1.09 | 1.11 | 1.02 | 0.93 | 0.90 | 1.01 |
| jsonreal.zst9 bulk | ours | 61.8M | 166.4M | 2.69 | 679K | 9013K | 2742K | 316K | 961K | 13K |
| jsonreal.zst9 bulk | ref | 61.5M | 173.4M | 2.82 | 596K | 7892K | 2675K | 337K | 1071K | 13K |
| jsonreal.zst9 bulk | x | 1.01 | 0.96 | 0.95 | 1.14 | 1.14 | 1.03 | 0.94 | 0.90 | 1.00 |
| textreal.zst3 bulk | ours | 116.4M | 494.1M | 4.24 | 530K | 8088K | 5018K | 327K | 3241K | 15K |
| textreal.zst3 bulk | ref | 131.3M | 528.1M | 4.02 | 497K | 7869K | 5049K | 320K | 3289K | 15K |
| textreal.zst3 bulk | x | 0.89 | 0.94 | 1.05 | 1.07 | 1.03 | 0.99 | 1.02 | 0.99 | 0.99 |
| jsonreal.zst1 stream | ours | 64.9M | 199.3M | 3.07 | 811K | 8440K | 3474K | 99K | 1852K | 5K |
| jsonreal.zst1 stream | ref | 63.1M | 195.9M | 3.11 | 721K | 7942K | 3425K | 102K | 1890K | 8K |
| jsonreal.zst1 stream | x | 1.03 | 1.02 | 0.99 | 1.12 | 1.06 | 1.01 | 0.97 | 0.98 | 0.63 |
| jsonreal.zst3 stream | ours | 64.6M | 198.2M | 3.07 | 817K | 8363K | 3768K | 221K | 2180K | 24K |
| jsonreal.zst3 stream | ref | 64.8M | 194.6M | 3.00 | 767K | 8680K | 3700K | 248K | 2181K | 27K |
| jsonreal.zst3 stream | x | 1.00 | 1.02 | 1.02 | 1.06 | 0.96 | 1.02 | 0.89 | 1.00 | 0.87 |
| jsonreal.zst9 stream | ours | 60.8M | 178.5M | 2.93 | 732K | 8451K | 3802K | 344K | 2211K | 30K |
| jsonreal.zst9 stream | ref | 59.6M | 174.7M | 2.93 | 668K | 8131K | 3667K | 346K | 2159K | 29K |
| jsonreal.zst9 stream | x | 1.02 | 1.02 | 1.00 | 1.10 | 1.04 | 1.04 | 0.99 | 1.02 | 1.06 |
| textreal.zst3 stream | ours | 121.8M | 533.9M | 4.38 | 650K | 7794K | 6375K | 390K | 4637K | 55K |
| textreal.zst3 stream | ref | 136.3M | 532.3M | 3.90 | 700K | 9035K | 6428K | 494K | 4715K | 69K |
| textreal.zst3 stream | x | 0.89 | 1.00 | 1.12 | 0.93 | 0.86 | 0.99 | 0.79 | 0.98 | 0.80 |

The band reproduces on this driver: jsonreal reads x1.04/1.01/1.01 on the bulk cell's cycles and x1.03/1.00/1.02 on the stream cell's, with whole-frame Ir at 0.96 to 0.97 of the reference's in bulk and 1.02 in stream, so the bulk side's instruction premise inverts exactly as the R127 and R130 rounds recorded. The two counters that run above the reference on every jsonreal cell and both shapes are branch misses, 1.06 to 1.14, and frontend stalls, 1.03 to 1.14, which is where the bulk cell's whole cycle band lives. The memory side runs the other way: L1 load misses 0.99 to 1.04, L2 missing requests 0.89 to 1.02, DRAM fills 0.86 to 1.02 and dTLB misses at parity, so no memory-side residue exists at the whole-decode scale either. textreal.zst3 wins the band its own way, x0.89 on cycles with 0.94 to 1.00 of the reference's instructions.

The per-site chain split, jsonreal.zst1 bulk, both sides, with the calls the wire format dictates. Our inlined bodies are the two sites callgrind folds into their caller, `read_weights` and `build_x2_table`, so their rows come from a measurement-only build with `#[inline(never)]` on exactly those two functions; every other row is the live build. The patch moves the two call boundaries and nothing else, and the chain's own total reads 24.9M Ir on it against 25.1M on the live build:

| site | builds/block | our Ir/build | ref Ir/build | x | our Ir/block | L1 misses/block | L3 misses/block | store misses/block |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| literals header parse + dispatch (`prepare_section_table` self, `parse_sections_body`) | 1 | 5,094 | 119 | — | 5.1K | 3.1 | 1.1 | 3.0 |
| weights description (`read_weights` vs `HUF_readStats_wksp`) | 1.00 | 12,953 | 8,212 | 1.58 | 12.9K | 3.2 | 1.2 | 25.0 |
| X2 Huffman fill (`build_x2_table` vs `HUF_readDTableX2_wksp` net of its `readStats`) | 0.85 | 19,804 | 12,970 | 1.53 | 16.7K | 0.9 | 0 | 148 |
| X1 Huffman fill (`fill_decode_tables`) | 0.15 | 4,531 | 4,176 | 1.09 | 0.7K | 0.3 | 0 | 7.7 |
| sequence description parse (`read_probabilities` vs `FSE_readNCount`) | 3.00 | 3,013 | 1,313 | 2.29 | 9.0K | 2.3 | 1.2 | 13.8 |
| sequence FSE build (`build_packed_table` vs `ZSTD_buildFSETable_body`) | 3.00 | 14,252 | 11,273 | 1.26 | 42.8K | 14.7 | 0.03 | 149 |
| per-block reset (`SeqDecoder::new` + `FSEDecoder::init_state`) | 1 | 349 | 119 | 2.93 | 0.4K | 2.0 | 1.2 | 1.0 |
| chain total | | | | 1.53 | 87.6K | 24.6 | 3.6 | 332 |

Per decode that is 24.9M instructions of rebuild machinery, 25.1M including the sequence section's own glue, against the reference's 16.4M, x1.53, and per block 87.6K against 57.9K. The per-build ratios land where the round's diet left them: the sequence FSE build at 1.26x, the X1 fill at 1.09x, the weights description at 1.58x, the sequence description parse at 2.29x, the X2 fill at 1.53x on this build. The shapes agree: jsonreal.zst3 x1.51, jsonreal.zst9 x1.55 and textreal.zst3 x1.53 on the same chain total, so nothing here is a jsonreal-specific geometry.

Where the misses and the stalls land, per block, from the callgrind cache model and the `perf` samples on the same decode. The chain is 12.6 percent of the decode's cycles and 13.2 percent of its instructions, but it takes 24.6 of the frame's 1789 L1 load misses, 3.6 of its 235 L3 misses and 332 of its 2369 store-allocate misses per block, so its miss density is 0.01 to 0.14 of the frame's and the misses sit in the two places the R131 probe named: the executor, 59.5 percent of the L1-load-miss samples, and the checksum's sequential reread of the output, 22.7 percent, with the X2 literal loop taking 4.8. The stall classes split the same way: the executor carries 85.8 percent of the frontend-stall samples, 68.9 percent of the no-retire-load class and 55.2 percent of the no-retire-other class, and the four rebuild symbols together carry 4.0 percent of the frontend-stall samples and 10.2 percent of the no-retire-other class against their 12.6 percent cycle share, both below it, with the inlined fills resolving to their caller in the unwind and so under-reading in these shares. One site runs above the chain's own figures: the sequence FSE build holds 9.5 percent of the no-retire-other class at a 4.5 percent cycle share, 2.1x, which is the spread's data-dependent position walk and is worth at most 0.4M cycles of the 3.85M that class reads per decode.

That fixes the dependency chain's length in misses per block, which is what the row asked for: parse to weights to Huffman to sequence tables to decode is 24.6 L1 load misses and 3.6 L3 misses per block in total, and no stage carries more than 1.2 L3 misses, because the whole descriptor set of one block is 100 to 200 bytes, two to three lines, and it arrives in the same block-body fetch the section parse reads. Priced at the box's ~300-cycle DRAM latency the chain's entire memory bill is under 1.1K cycles per block against 87.6K instructions at the chain's measured 0.95 to 1.07 cycles/Ir, about 29K cycles. The chain is 26x more issue-bound than latency-bound, and the remaining per-build excess is per-slot body volume: the sequence spread's two passes over 512 slots, the X2 fill's class-pair stores and the two description readers' per-code walks. That closes the row's latency assumption as falsified and leaves the chain where the diet rounds put it, an instruction-volume residue inside a frame that already reads below the reference's instruction count.

The three candidate forms the row named are priced against those numbers on the [negative](../negative/decoding.md) page: a cross-block software-pipelined rebuild, a one-pass table representation, and a prefetch of the next block's description bytes. None clears its own arithmetic and none was built.

## The copy census

The executor owns 59.5 percent of the frame's L1-load-miss samples and 85.8 percent of its frontend-stall samples, and the copy loops are its largest single lump, 18.4 percent of the executor's samples on dll100 in the 16-byte match chunk loop. The 2026-12-08 R134 round censused that lump at cell scale before touching a kernel: jsonreal.zst1/zst3/zst9 and textreal.zst3, bulk and stream, every match the executor ran bucketed by match length and by its copy kernel, with the trips, the bytes and the literal and drain copies each class pays.

The instrument is the `seq_dump` hook extended with the kernel class and the match's absolute output position (`ExecMatch`, `CopyForm`), read by `zstdx-bench copydump <frame>`. The kernel class is the executor's own source-to-destination distance decision: `chunk16` (in-generation source at distance >= 16, the 16-byte chunk loop), `chunk8` (distance 8..16, the 8-byte kernel after the offset is lifted), `overlap8` (distance < 8, the `dec32` overlap-adjustment copy and then the 8-byte kernel), `wrapped` (source in the wrapped-away previous generation, `copy_wrapped_match`) and `exact` (the out-of-line `exec_sequence_end`). Trips are the chunk iterations each kernel runs (`ceil(ml/16)` for the 16-byte kernels, `1 + ceil((ml-8)/8)` for the two sub-16 ones, `1 + ceil((ll-16)/16)` for a literal run's unconditional 16-byte head plus its continuation loop, one `memcpy` per pulled buffer for the stream drain). Literal runs come off consecutive match positions, so a run straddling a block boundary counts as one and the boundary moves at most one trip per block. The bulk shape is `prof dec-bulk` (a reused decoder and one exact-size buffer, no allocation inside the loop); the stream shape is the matrix cell's 64 KiB pulls.

Per decode, 33.55 MB of output:

<!-- prettier-ignore -->
| frame | path | matches | match B | 16-byte trips | B/trip | chunk8 trips | overlap trips | wrapped trips | wrapped B | literal runs | literal B | literal trips | drain |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| jsonreal.zst1 | bulk | 856,107 | 30.54M | 2,285,135 | 13.3 | 5,582 | 1,518 | - | - | 856,107 | 3.02M | 949,580 | - |
| jsonreal.zst1 | stream | 856,107 | 30.54M | 2,190,190 | 13.3 | 5,582 | 1,518 | 103,676 | 1.46M | 856,107 | 3.02M | 949,580 | 518 calls |
| jsonreal.zst3 | bulk | 906,934 | 31.85M | 2,414,905 | 13.1 | 4,554 | 1,436 | - | - | 906,934 | 1.70M | 947,341 | - |
| jsonreal.zst3 | stream | 906,934 | 31.85M | 2,250,216 | 13.1 | 4,554 | 1,436 | 175,152 | 2.27M | 906,934 | 1.70M | 947,341 | 514 calls |
| jsonreal.zst9 | bulk | 786,001 | 32.34M | 2,401,249 | 13.4 | 2,466 | 1,496 | - | - | 786,001 | 1.22M | 800,877 | - |
| jsonreal.zst9 | stream | 786,001 | 32.34M | 2,191,273 | 13.5 | 2,466 | 1,496 | 218,702 | 2.78M | 786,001 | 1.22M | 800,877 | 515 calls |
| textreal.zst3 | bulk | 3,416,508 | 30.31M | 3,637,017 | 8.3 | 22,566 | 3,060 | - | - | 3,425,159 | 3.23M | 3,425,159 | - |
| textreal.zst3 | stream | 3,416,508 | 30.31M | 3,467,850 | 8.3 | 22,566 | 3,060 | 169,640 | 1.42M | 3,425,159 | 3.23M | 3,425,159 | 512 calls |

The class shares of match bytes and trips say where the mass is. The 16-byte chunk loop carries 99.4 percent of jsonreal's match bytes and 99.5 of textreal's; the sub-16 *distance* classes (`chunk8` plus `overlap8`) are 0.14 percent of jsonreal's match bytes and 0.49 of textreal's, i.e. the 8-byte overlap kernel is not where jsonreal's copy work sits, which is the R127 census re-read at cell scale. The wrapped class is the stream shapes' own addition: 4.8, 7.1, 8.6 and 4.7 percent of match bytes at jsonreal zst1/zst3/zst9 and textreal zst3, in 104K to 219K trips, and the drain copies the whole output once in 512 to 518 64 KiB `memcpy` calls.

The match-length buckets, all classes together, per class in bytes and in trips:

<!-- prettier-ignore -->
| frame | path | 0-7 B | 0-7 trips | 8-15 B | 8-15 trips | 16-63 B | 16-63 trips | 64-255 B | 64-255 trips | 256+ B | 256+ trips |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | bulk | 1.88% | 83,664 | 11.01% | 321,379 | 45.12% | 1,066,728 | 14.83% | 307,919 | 27.15% | 521,276 |
| jsonreal.zst3 | bulk | 3.03% | 170,611 | 9.91% | 302,197 | 40.90% | 1,009,346 | 15.61% | 337,068 | 30.55% | 612,136 |
| jsonreal.zst9 | bulk | 3.31% | 189,369 | 6.31% | 190,453 | 37.75% | 935,551 | 17.61% | 385,860 | 35.02% | 712,704 |
| textreal.zst3 | bulk | 28.14% | 1,523,990 | 54.22% | 1,701,057 | 15.48% | 394,306 | 1.85% | 37,954 | 0.30% | 5,809 |

The sub-16 *length* class is 9.6 to 12.9 percent of jsonreal's match bytes but 15.7 to 19.4 percent of its match trips, and 82.4 percent of textreal.zst3's bytes and 88.1 of its trips, because every one of those matches pays one 16-byte store and the short buckets cannot amortize it.

Where the class cycles go, from a measurement-only build with `#[inline(never)]` on `wildcopy_match` and `wildcopy16` and a `perf record -F 8000` on the same cells (shares of the whole decode's cycles; the call boundary moves the totals by 0.3 to 9.9M cycles and 1.5 to 4.1 percent of the instructions, so each share carries that much inflation and the executor residual is a lower bound):

<!-- prettier-ignore -->
| cell | path | decode cycles | match copies | wrapped | drain (`memmove`) | executor residual |
|---|---|---:|---:|---:|---:|---:|
| jsonreal.zst1 | bulk | 69.3M | 23.9% | - | 0.2% | 37.5% |
| jsonreal.zst1 | stream | 69.1M | 16.8% | 0.9% | 4.2% | 42.9% |
| jsonreal.zst3 | bulk | 65.6M | 27.0% | - | 0.3% | 39.6% |
| jsonreal.zst3 | stream | 68.5M | 19.2% | 1.5% | 5.0% | 43.6% |
| jsonreal.zst9 | bulk | 61.3M | 27.7% | - | 0.4% | 37.7% |
| jsonreal.zst9 | stream | 64.3M | 20.2% | 2.9% | 4.6% | 39.9% |
| textreal.zst3 | bulk | 115.0M | 13.0% | - | 0.1% | 66.1% |
| textreal.zst3 | stream | 132.3M | 7.8% | 2.5% | 3.0% | 68.4% |

The three candidates the round priced are then decidable on the census. The length-specialized dispatch (a) removes no trip and no store: every match still pays one load and one store per chunk, and the only work left at the short end is the loop entry, so its ceiling is 1 to 3 instructions per sub-16 match. It was built and measured twice (see [negative](../negative/decoding.md)). The zero-copy stream hand-off (b) is fenced by the consumer contract, not by the ring: `StreamingDecoder` is `io::Read`, so the bytes must land in the caller's slice, and the same copy is contractual for the FFI's `ZSTD_decompressStream`. The wrapped class it would target is 0.9 to 2.9 percent of the stream decode's cycles and the drain's excess over the reference is 2.7M instructions, 1.2 percent of the cell; a slice hand-off would be additive API surface that no timed cell reads. The distance-specialized overlap adjustment (c) is bounded statically at 0.01 to 0.02 percent of a decode: the sub-16 distance classes are 687 to 792 sequences (10.4, 9.4 and 9.9 KB) and 1,436 to 1,518 trips on jsonreal and 2,596 sequences (17.6 KB) and 3,060 trips on textreal.

The two bands then split on one class each. The copy *list* is wire-dictated: both decoders run the same frame, so both execute the same match triples, offsets and lengths, and the trips in the table above are the reference's trips too. A copy class can therefore only differ by its kernel, and the copy-kernel family is falsified as a family; the bulk band cannot sit on the copies at all, and it stays where R133 lane E put it, on the branch and frontend class at 0.96 to 0.97 of the reference's instructions. The stream band is the wrapped class plus the drain's instruction excess: 0.9, 1.5 and 2.9 percent of the cycle share at jsonreal zst1/zst3/zst9 against a stream-minus-bulk differential of 2.5, 2.4 and 4.1 ratio points in the round's own `dec-st` A/B, and 2.4 percent at textreal.zst3 against 1.8 points. The wrapped-generation copy is the two-generation streaming model's own cost, the reference's one-shot loop never pays it, and the census now prices it per level.

### The length-specialized dispatch, priced twice

The one candidate with a plausible mechanism is a match-copy kernel that skips the wide path for the short lengths: a match is at least 3 bytes and only one 16-byte chunk is needed up to 16 bytes, so the wide arm's `while d < end { copy16 }` pays a loop entry that a peeled first chunk would not. Two forms were built and both were measured on the locked position-balanced interleaved `dec-st` A/B, eight rounds per side at 500 ms per cell over jsonreal and textreal, plus an interleaved fixed-iteration `perf stat` A/B (ten decodes per cell) that cancels the harness's own overhead.

The peeled arm copies the first chunk unconditionally and keeps the loop for the rest, the literal runs' own shape. It reads, as ours against base in MiB/s:

<!-- prettier-ignore -->
| cell | run 1 | run 2 |
|---|---:|---:|
| jsonreal.zst1 bulk | -0.41% | -0.60% |
| jsonreal.zst1 stream | +1.85% | +2.10% |
| jsonreal.zst3 bulk | -0.58% | -0.46% |
| jsonreal.zst3 stream | +1.92% | +2.31% |
| jsonreal.zst9 bulk | -1.06% | -1.26% |
| jsonreal.zst9 stream | +1.65% | +1.88% |
| textreal.zst1 bulk | -0.94% | -1.02% |
| textreal.zst1 stream | +2.88% | +3.10% |
| textreal.zst3 bulk | -2.78% | -2.30% |
| textreal.zst3 stream | +3.29% | +3.71% |
| textreal.zst9 bulk | -1.98% | -2.04% |
| textreal.zst9 stream | +2.78% | +2.86% |

The sign flips with the caller shape and reproduces across the two runs, so the split was re-read at instruction level: the peeled build pays *more* instructions on the bulk instantiations (+1.52 to +2.12 percent) and *fewer* on the streaming ones (-1.93 to -4.05), with the cycle deltas tracking them (+0.31 to +1.18 percent bulk, -2.00 to -3.90 stream). A copy-kernel change that adds instructions on one instantiation of the same function is a register-roll difference between the monomorphizations, not a cheaper kernel.

The second form confines the peeled arm to the streaming instantiations through the existing `HEADROOM` const generic, which leaves the bulk instantiation's source path untouched. Its bulk instruction counts come back identical to base (0.03 to 0.10 percent) and its bulk cycles still read +0.38, +2.77, +2.57 and +1.36 percent, so that arm is a pure identical-code control: the build-to-build placement band on these cells is up to 2.8 percent of their cycles. Against it the streaming cells read +1.59 to +3.09 percent *slower* with +1.28 to +1.57 percent more instructions, i.e. the unconfined form's stream win was the joint roll and not the kernel. Both forms are recorded as falsified with their numbers in [negative](../negative/decoding.md); the reopen condition is a short-match form that removes instructions from the instantiation it targets, which this one does not.

### The R149 hardware branch census and the refused branchless add-bits

The R146 and R147 rounds established the jsonreal stream band as a branch stream at parity IPC. The 2026-12-15 R149 lane re-read that term on the hardware event instead of through callgrind's simulated conditional counts, then priced the executor's dispatch forms against it. The driver is a throwaway two-implementation binary (`/root/programs/fork/zstdx-targets/r147-ds/driver`), one side per process, no calibration decode, the reused-decoder bulk shape and the 64 KiB-pull streaming shape, three decodes per cell; `perf stat` runs the four events in one group so nothing is multiplexed, and every figure below is per decode. Payloads and fingerprints:

<!-- prettier-ignore -->
| payload | bytes | fingerprint |
|---|---:|---|
| jsonreal.zst3 | 3,711,858 | e81db975372b217c |
| textreal.zst3 | 11,903,909 | 96cb6b6b7ab40baa |
| json.zst3 | 6,324,942 | 44f82114ed0294e7 |
| text.zst3 | 8,398,976 | a441fd40d07af286 |
| skewed.zst3 | 17,470,652 | 90000ca61e20f667 |
| random.zst3 | 33,555,214 | 37228fd71300f394 |
| dll100.zst3 | 32,860,974 | 060a13686c0491b7 |

`branch-instructions:u`, `cycles:u`, `instructions:u` and `branch-misses:u`, per decode, ours against libzstd 1.6.0 gcc:

<!-- prettier-ignore -->
| cell | Ir ours | Ir ref | Bc ours | Bc ref | Bc x | IPC ours | IPC ref | Bmiss ours | Bmiss ref | Bc/B ours | Bc/B ref |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 bulk | 175.3M | 188.8M | 20.31M | 16.98M | 1.196 | 3.06 | 2.93 | 0.63M | 0.60M | 0.116 | 0.090 |
| jsonreal.zst3 stream | 190.3M | 191.6M | 21.30M | 17.57M | 1.212 | 3.16 | 3.12 | 0.72M | 0.69M | 0.112 | 0.092 |
| textreal.zst3 bulk | 468.6M | 522.4M | 59.97M | 51.55M | 1.163 | 3.58 | 3.46 | 0.39M | 0.36M | 0.128 | 0.099 |
| textreal.zst3 stream | 510.8M | 528.6M | 61.64M | 52.97M | 1.164 | 4.36 | 3.88 | 0.56M | 0.60M | 0.121 | 0.100 |
| dll100.zst3 bulk | 717.8M | 763.4M | 78.85M | 67.70M | 1.165 | 3.46 | 3.45 | 1.81M | 1.71M | 0.110 | 0.089 |
| dll100.zst3 stream | 764.4M | 768.4M | 80.51M | 68.73M | 1.171 | 3.63 | 3.48 | 1.90M | 1.83M | 0.105 | 0.089 |
| json.zst3 bulk | 101.0M | 114.3M | 13.09M | 11.34M | 1.154 | 2.87 | 3.35 | 0.25M | 0.24M | 0.130 | 0.099 |
| text.zst3 bulk | 377.2M | 423.4M | 48.55M | 42.17M | 1.151 | 3.55 | 3.91 | 0.67M | 0.66M | 0.129 | 0.100 |
| skewed.zst3 bulk | 365.5M | 386.4M | 30.35M | 26.80M | 1.133 | 3.48 | 3.50 | 1.11M | 0.92M | 0.083 | 0.069 |
| random.zst3 bulk | 24.8M | 34.2M | 0.69M | 1.22M | 0.57 | 1.06 | 1.55 | 0.01M | 0.01M | 0.028 | 0.036 |

The R146 term reproduces and is larger on the hardware event than in callgrind's conditional count: ours executes 13.3 to 21.2 percent more branch instructions than the reference on every non-literal cell, at IPC at or above the reference's on nine of the ten and 5.7 to 8.6 percent fewer instructions on the six cells where it leads. Per output byte the excess is structural, 0.116 against 0.090 on jsonreal bulk and 0.128 against 0.099 on textreal bulk, and it is carried by frames that already beat the reference on retired instructions, so it is the dispatch and the copy, not the wire work. The one control that runs the other way is `random.zst3`, whose 32 MiB of incompressible literals decode through the X2 loop with almost no sequences: 0.69M against 1.22M branches at 0.57x, which keeps the executor as the locus. The wall, `dec-st` at 200 ms cells, `--parallel 1`, in MiB/s of raw, ours and the reference side of the same cell:

<!-- prettier-ignore -->
| cell | ours bulk | ref bulk | ours stream | ref stream |
|---|---:|---:|---:|---:|
| jsonreal.zst3 | 2895 | 2844 | 2869 | 2824 |
| textreal.zst3 | 1654 | 1421 | 1495 | 1289 |
| json.zst3 | 2156 | 1875 | 1905 | 1733 |
| text.zst3 | 1885 | 1631 | 1692 | 1496 |
| skewed.zst3 | 1654 | 1573 | 1533 | 1470 |
| random.zst3 | 7816 | 7811 | 8794 | 7123 |
| dll100.zst3 | 1770 | 1665 | 1692 | 1616 |

The decode-MT cells at 100 ms, ours only (`matrix --mode dec-mt` has no reference and no `--file` axis, so dll100 is not in it; that reading is stream-MT solo-only by the R148 note): jsonreal.zst3 mt8 4289 and mt16 4015, textreal.zst3 mt8 2110 and mt16 2732, json.zst3 mt8 2764 and mt16 3201, text.zst3 mt8 2857 and mt16 2977, random.zst3 mt8 5882 and mt16 7609 MiB/s, against the same run's own ST bulk 2877/1607/2112/1610/5620. The section carries no skewed.zst3 cell and its skewed.zst9 cells read mt8 1030 and mt16 1161 against ST bulk 995.

The callgrind census of the base build, one jsonreal.zst3 stream decode through the same driver, `--dump-instr=yes --branch-sim=yes`, reads 55.90M conditional branches for the whole frame against the reference's 53.67M, and the executor's inclusive self cost is 14.25M Bc of 61.4M Ir, the R148 landing. The per-sequence gates are at the reference's dynamic counts: offset tier 906,934, repcode select 117,989, both length gates 906,934 each, the reload gate 906,934, the transition gate 906,934, the edge pair 1,813,868 and the match copy's distance test 906,934, short gate 903,161 and loop edge 907,886. The two length gates are the only per-sequence conditional branches that do not guard a structural alternative: each selects between a zero-width read and an add-bits read of the same field.

Three dispatch forms were priced in the order the lane named them.

The repcode arm split is worth 117,989 conditional branches, 0.8 percent of the executor and 0.2 percent of the frame, which is the R148 arithmetic; a separate tight repcode loop cannot remove the `of_bits > 1` test that selects it because the class changes every 1.16 sequences on jsonreal (117,989 repcodes over 906,934 sequences, interleaved with real offsets), so the loop boundary would pay the same conditional the arm pays now. Refused without a build.

The branchless length dispatch was built twice and refused. `read_bits`'s masked form (`ml += read_bits(win, &consumed, ml_bits)`, whose `wrapping_shr(64 - 0)` wraps to a shift by zero and whose zero-width mask is 0) removes both gates' conditionals at byte-identical output, and a second spelling with two 32-bit shifts (`((*win >> 32) >> (32 - n))`, exact for every `n` in 0..31 without a mask) removes more. On jsonreal.zst3 bulk, three decodes per process, `perf stat` per decode:

<!-- prettier-ignore -->
| build | cycles | instructions | IPC | branch instructions | branch misses |
|---|---:|---:|---:|---:|---:|
| base | 58.08M | 175.31M | 3.02 | 20.31M | 0.63M |
| masked read | 66.15M | 209.53M | 3.17 | 18.49M | 0.62M |
| two-shift read | 63.48M | 195.89M | 3.09 | 17.59M | 0.62M |

Both forms move the branch term the right way, -8.9 and -13.4 percent, at a branch-per-byte ratio of 0.088 and 0.084 against the reference's 0.090, i.e. below the reference for the first time. They also add 20.6 to 34.2M retired instructions per decode, 11.4 to 18.9 per sequence on a read that should cost two, because the unconditional read keeps the bit window live across both fields and the loop's register roll changes with it; the wall follows, +9.3 and +15.6 percent cycles. A branch reduction at *falling* IPC is the opposite of the measured premise, so neither form lands, and the same form is not re-openable on branch counts alone. The second spelling's source and diff stay in `/root/programs/fork/zstdx-targets/r147-ds/sequence_execution.branchless.rs` and `r147-ds-branchless-addbits.patch`.

The fused copy-and-advance iteration is already the base: R148 landed libzstd's `ZSTD_wildcopy` shape, and the census above reads its loop edge at 907,886 against the reference's 859,257 with the short gate at parity. No third copy form was built because the copy-kernel family and the length-specialized dispatch are both falsified with their A/Bs on this page, and the loop already runs two 16-byte chunks per trip.

What the census leaves is the wrapped-generation copy's 0.50M branches (R147's split) plus the two length gates, which no dispatch spelling can remove without moving the loop's register allocation; the record and the reopening condition are in [negative](../negative/decoding.md).

The locked position-balanced session for the two-shift spelling, twelve alternated rounds of six a side at 200 ms cells, `flock -x`, `--parallel 1`, medians in MiB/s of raw; the reference column is the same invocation's libzstd side and stays inside 0.6 percent on every cell but textreal.zst3.bulk's +3.78, which is that cell's placement band:

<!-- prettier-ignore -->
| cell | base bulk | cand bulk | delta | base stream | cand stream | delta |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 2972 | 2750 | -7.47% | 2920 | 2618 | -10.34% |
| jsonreal.zst1 | 2990 | 2804 | -6.22% | - | - | - |
| textreal.zst3 | 1578 | 1359 | -13.91% | 1515 | 1273 | -15.97% |
| textreal.zst1 | 1826 | 1654 | -9.42% | - | - | - |
| json.zst3 | 2166 | 1894 | -12.56% | 1920 | 1616 | -15.79% |
| text.zst3 | 1728 | 1512 | -12.50% | 1706 | 1434 | -15.92% |
| skewed.zst3 | 1669 | 1546 | -7.40% | 1558 | 1442 | -7.48% |
| dll100.zst3 | 1776 | 1618 | -8.89% | 1702 | 1522 | -10.60% |
| random.zst3 | 8867 | 8732 | -1.52% | 10856 | 10856 | +0.01% |

The literal-only control moves 1.5 percent on bulk and nothing on stream, so the loss is the per-sequence dataflow and not a placement draw. The wall verdict is unanimous and at the wrong scale for a form whose only claim is a branch cut.

### The R154 wrapped fast path and outlined instantiation

The 2026-12-17 R154 lane built the structural combination the R142, R143 and R145 wrap records left open: the whole wrapped instantiation runs as its own `#[target_feature(enable = "bmi2")] #[inline(never)]` function so its register allocation is independent, the hot loop carries `prefix_start` only and derives `virtual_start` and `folded_base` at the cold call sites, and the previous generation's non-straddling fast path (`d >= ml && offset + ml <= seg_a_end`) is inlined ahead of `copy_wrapped_match`. The shared `execute_decoded_flat_inner`, `execute_decoded_flat_impl` and `execute_decoded_flat_bmi2` stay unchanged, so the never-wrapped bulk machine code is unchanged. The dispatch in `execute_decoded_flat` routes `view.origin != 0` to the specialized function and leaves the one-shot and first-generation path on the original code.

The instruction side moves on every streaming frame. `perf stat -e instructions:u,branch-instructions:u` on `zstdx-bench prof dec` at five iterations plus its calibration decode, per decode, base against form:

<!-- prettier-ignore -->
| frame | Ir base | Ir form | x | Bc base | Bc form | x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 192.883M | 189.973M | 0.985 | 21.070M | 19.687M | 0.934 |
| jsonreal.zst3 | 190.998M | 185.750M | 0.973 | 21.488M | 19.930M | 0.927 |
| jsonreal.zst9 | 171.510M | 165.440M | 0.965 | 19.158M | 17.711M | 0.924 |
| textreal.zst3 | 511.612M | 498.379M | 0.974 | 61.824M | 57.580M | 0.931 |
| dll100.zst3 | 1141.977M | 1124.240M | 0.985 | 121.870M | 113.138M | 0.928 |

The `prof dec-bulk` control on jsonreal.zst3 reads 880,046,836 against 880,061,511 instructions over five decodes, +0.002 percent, so the bulk instantiation is untouched. A `perf record -F 8000 -e cycles:u` over 30 streaming iterations drops `copy_wrapped_match` from 5.9 percent of samples to below 1 percent, while the executor symbol rises from 56.7 percent to 60.9 percent once the separate first-generation symbol is included; the removed call's cycles overlap the remaining copy work.

The wall does not follow. Two locked position-balanced `dec-st` sessions, `flock -x /tmp/myflock.lock`, `--parallel 1`, base against form in MiB/s with the same invocation's reference `x`:

The first session is twelve alternating invocations, six a side, at `--shape jsonreal --level 1,3,9 --budget-ms 300`:

<!-- prettier-ignore -->
| cell | base | form | delta | base x | form x |
|---|---:|---:|---:|---:|---:|
| jsonreal.zst1.bulk | 3003.0 | 3015.5 | +0.42% | 0.987 | 0.983 |
| jsonreal.zst1.stream | 2897.0 | 2864.0 | -1.14% | 1.006 | 1.016 |
| jsonreal.zst3.bulk | 3019.0 | 3034.0 | +0.50% | 0.966 | 0.962 |
| jsonreal.zst3.stream | 2913.5 | 2904.5 | -0.31% | 0.988 | 0.990 |
| jsonreal.zst9.bulk | 2996.5 | 3020.5 | +0.80% | 0.968 | 0.962 |
| jsonreal.zst9.stream | 3176.5 | 3188.0 | +0.36% | 0.994 | 0.990 |

The second session is eight alternating invocations, four a side, at `--shape jsonreal,textreal --level 1,3,9 --file bench/big/dll100.zst3 --budget-ms 150`:

<!-- prettier-ignore -->
| cell | base | form | delta | base x | form x |
|---|---:|---:|---:|---:|---:|
| dll100.zst3.bulk | 1769.0 | 1767.0 | -0.11% | 0.942 | 0.942 |
| dll100.zst3.stream | 1697.0 | 1669.0 | -1.65% | 0.962 | 0.977 |
| textreal.zst1.bulk | 1830.0 | 1832.5 | +0.14% | 0.936 | 0.933 |
| textreal.zst1.stream | 1733.0 | 1711.0 | -1.27% | 0.946 | 0.963 |
| textreal.zst3.bulk | 1589.5 | 1585.0 | -0.28% | 0.859 | 0.859 |
| textreal.zst3.stream | 1523.0 | 1516.5 | -0.43% | 0.864 | 0.869 |
| textreal.zst9.bulk | 1708.5 | 1715.0 | +0.38% | 0.851 | 0.849 |
| textreal.zst9.stream | 1510.5 | 1522.0 | +0.76% | 0.881 | 0.871 |

Every stream cell stays in -1.65 to +0.76 percent and every bulk control in -0.28 to +0.80 percent, inside the placement band the identical-code bulk control measures. The instruction and branch cuts convert on neither jsonreal nor the literal-heavy axes. The gates are byte-identical: `tierdiff` 32 files and 96 cells ALL OK, `mtcheck` on `bench/corpus` and `bench/big` ALL OK, `parity --cases 2000 --mt 2,4` 0 hard divergences with 37 oneshot-asymmetry and 16 block-cap cases, and the debug and paranoid test suites pass. The patch and both binaries stay at `/root/programs/fork/zstdx-targets/r154-c/` (`r154-c-wrapped-fastpath-outline.patch`, `zstdx-bench-base`, `zstdx-bench-cand`, `ab-*.log`, `jr2-*.log`), and the refusal is in [negative](../negative/decoding.md#the-wrapped-fast-path-and-outlined-instantiation-at-the-streaming-wall-r154).

### The R154 mirrored ring output window

Recorded 2026-12-17 (R154 lane D). The form is the structural reopening the R142, R143, R145 and R154 lane C records named: remove the wrapped-generation branch and copy from the streaming hot loop by changing the output window's address geometry. On Linux the streaming flat buffer is a periodically mapped ring (`decoding/mirror_ring.rs`): one `memfd` range of `period` bytes is mapped four times back to back, the logical output position advances monotonically across the physical ring boundary, and every match source at `cursor - offset` is a plain pointer subtraction. `FlatOut::exec_base` passes the generation-pair reach floor (`old generation length + active offset`) as `virt_base`, so the acceptance check and wrap threshold stay libzstd's generation model while `FlatView::origin == 0` selects the same never-wrapped executor instantiation bulk decode runs. The streaming executor no longer executes a wrapped branch, a `copy_wrapped_match` call or the multi-generation live set; the bulk instantiation's machine code is unchanged.

`period` is `page_align(cap + dict_prefill + WILDCOPY_SLACK)` and must exceed the output cap so an in-window source is intact when read. Mappings at or under 6 MiB serve the ring; the 8 MiB-window frames keep the two-generation `Vec` layout because two virtual copies of an 8 MiB window exceed the core's L2 TLB reach and the literal-heavy `skewed.zst19.stream` cell read -5.5 percent in the matrix A/B. Never-wrapping frames (a declared FCS covered by the cap), non-Linux targets, mapping failures and `BlockDecodingStrategy::All` growth also use `Vec`; migrating a ring to `Vec` on force growth copies the retained history and preserves the output stream. A bounded per-thread pool (four entries, 32 MiB of periods) reuses exact-period mappings, so repeated `StreamingDecoder` constructions do not refault the pages, and the mappings reserve in a dedicated high virtual range so a retained ring does not move later anonymous mappings. Within one period the previous generation stays physically distinct from the active one, so out-of-window corrupt sources resolve from intact history instead of the Vec layout's wrapped-ring overwrite; accepted offsets past one period only arise on corrupt frames and land on aliased newer bytes. The pinned alias frame now matches the one-shot bytes on the ring path, the acceptance boundary is unchanged, and the parity and window-semantics pins hold.

`perf stat -e instructions:u,branch-instructions:u` on `prof dec` at ten iterations plus its calibration decode, per decode:

<!-- prettier-ignore -->
| frame | Ir base | Ir ring | x | Bc base | Bc ring | x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 stream | 190.919M | 176.427M | 0.924 | 21.473M | 20.659M | 0.962 |
| textreal.zst3 stream | 511.533M | 464.835M | 0.909 | 61.809M | 60.330M | 0.976 |
| dll100.zst3 stream | 1141.898M | 1069.734M | 0.937 | 121.854M | 120.289M | 0.987 |
| jsonreal.zst3 bulk | 159.912M | 159.912M | 1.000 | 18.619M | 18.620M | 1.000 |

The locked position-balanced `dec-st` A/B, twelve alternating invocations (six a side), `flock -x`, `--parallel 1`, `--budget-ms 300`, MiB/s of raw with the same invocation's reference `x`:

<!-- prettier-ignore -->
| cell | base | ring | delta | base x | ring x |
|---|---:|---:|---:|---:|---:|
| dll100.zst3.bulk | 1778.0 | 1773.0 | -0.28% | 0.938 | 0.942 |
| dll100.zst3.stream | 1692.5 | 1760.0 | +3.99% | 0.962 | 0.925 |
| jsonreal.zst1.bulk | 3005.0 | 3000.0 | -0.17% | 0.988 | 0.992 |
| jsonreal.zst1.stream | 2889.0 | 3002.5 | +3.93% | 1.011 | 0.970 |
| jsonreal.zst3.bulk | 3021.5 | 3019.5 | -0.07% | 0.966 | 0.970 |
| jsonreal.zst3.stream | 2911.0 | 3122.0 | +7.25% | 0.986 | 0.920 |
| jsonreal.zst9.bulk | 3026.5 | 3019.0 | -0.25% | 0.964 | 0.969 |
| jsonreal.zst9.stream | 3179.5 | 3452.5 | +8.59% | 0.994 | 0.913 |
| textreal.zst1.bulk | 1829.0 | 1827.5 | -0.08% | 0.937 | 0.938 |
| textreal.zst1.stream | 1739.5 | 1810.0 | +4.05% | 0.946 | 0.909 |
| textreal.zst3.bulk | 1591.0 | 1591.5 | +0.03% | 0.859 | 0.861 |
| textreal.zst3.stream | 1522.0 | 1665.0 | +9.40% | 0.865 | 0.790 |
| textreal.zst9.bulk | 1711.5 | 1706.5 | -0.29% | 0.851 | 0.854 |
| textreal.zst9.stream | 1512.5 | 1698.0 | +12.26% | 0.879 | 0.780 |

A second locked session (eight alternating invocations, four a side, `--budget-ms 150`) covered the core shapes and the deep rows. Stream cells gained +3.9 to +15.3 percent on json zst1/3/9, +3.9 to +10.6 on text zst1/3/9, +4.0 on skewed.zst3, +19.7 on skewed.zst9, +3.9 to +12.4 on the real cells and +1.0 on zeros.zst3; skewed.zst1 read -0.7, random.zst3 -1.5, skewed.zst19 and the 8 MiB-window json/text zst19 cells sat at 0.0 (Vec layout). Bulk controls stayed inside -1.6 to +1.5 percent, with skewed.zst9 and zeros carrying their recorded noise, and the identical-code `prof dec-bulk` control differs by 0.0002 percent instructions.

The gates are byte-identical: `tierdiff --emit-hashes` over every `bench/corpus` and `bench/big` frame diffs empty against the base binary, `tierdiff` 32 files and 96 cells ALL OK, `mtcheck` on both directories ALL OK, `parity --cases 2000 --mt 2,4` reads 0 hard divergences (37 oneshot-asymmetry, 16 block-cap), `corrupt --rounds 128` on five frames reports no panic, and default (655 lib tests plus integrations and doctests), paranoid (655 lib), release (650 lib) and no-default-features (345 lib) suites pass; no-default, Windows and Darwin `cargo check` builds pass. The binaries and logs stay under `/root/programs/fork/zstdx-targets/r154-d/` (`zstdx-bench-base`, `zstdx-bench-mirror4`, `zstdx-bench-final`, `ab3-*.log`, `abc4-*.log`, `abf-*.log`, `perf-ab-final.log`, gate logs); an eight-invocation confirmation on the final binary reads stream +3.46 to +11.86 percent and bulk -0.53 to +0.64 percent.

R154 lane I re-priced the excluded large-window class and kept the cap. Raising the four-copy ring to 8 MiB windows read `json.zst19.stream` +5.78 and `text.zst19.stream` +1.18 percent against `skewed.zst19.stream` -4.72; a lazily repeated monotonic mapping read `skewed.zst19.stream` -5.27 percent because a 32 MiB frame touched 8192 unique virtual pages and added compulsory L2 TLB walks; `MADV_HUGEPAGE` advice on the Vec buffer cut L2 TLB misses 43 percent in `prof dec` but moved the interleaved cells by +0.94, +0.15 and -0.14 percent, so the TLB term does not convert to the wall. The corpus box's shmem THP setting is `never` and `MADV_COLLAPSE` on a populated 2 MiB-aligned memfd period costs 2.8 ms per 10 MiB, above the cell's TLB price. Reopening needs fault-time hugepage backing for the aliased mapping or a layout whose virtual reach stays within the L2 TLB; the measurements and refusal are in [negative](../negative/decoding.md#the-large-window-mirror-ring-and-hugepage-backed-output-r154-lane-i).

### The R154 description-keyed table cache and table-build diet

Recorded 2026-12-17 (R154 lane O). The lane L record's reopening named a description-keyed decode-table cache across frames, priced with exact-byte keys, cold-decode regression and pooled-state lifetime. The cache is two-stage. `FSEScratch` and `HuffmanScratch` each keep one cache per table kind (LL, ML, OF and Huffman). The first sight of a description copies its exact bytes into a bounded open-addressed seen set while the table builds as before. A repeated key promotes the built table into an open-addressed cache of 1024 slots capped at 384 live entries per kind, storing the full packed sequence slot region with its distribution and accuracy log, or the Huffman snapshot with the cost model's X1/X2 selection. A lookup hashes a 64-byte source prefix to pick the probe start, compares the exact stored description bytes, and restores the cached table without parsing or filling. The cache lives in the decoder scratch and the pooled MT segment scratch, survives frame resets, and is bounded. A frame with more distinct descriptions per kind than the 384-entry cap is marked oversized for the frame and stays uncached, so `dll100`'s 1.3K sections per stream never promote a partial set. Cache keys and payload vectors are armed with the debug poison wall through `stream::encoder_core::vec_poison` on store and checked on restore.

Callgrind Ir on `textreal.zst3` bulk prices the cache alone. The base decode reads 470,490,118 instructions, a cold cache decode 470,992,477 (+0.107 percent), the promotion decode 472,393,342 (+0.69 percent over the base steady decode 469,171,684), and a steady hit decode 444,669,539 (-5.22 percent). Two fresh-decoder `jsonreal.zst1` stream decodes read 437,880,773 against the base 436,789,685 (+0.25 percent), since each `StreamingDecoder` constructs a fresh scratch. The cache hit gain therefore lands on reused decoders and pooled workers.

The cache was combined with the lane L diet, which replaces `build_packed_table`'s second-pass occurrence arithmetic with a static per-log occurrence table and pre-packed code pairs, fuses the Huffman `bit_ranks` census into the bits fill and hoists the X2 span dispatch out of the symbol loops. The locked position-balanced `dec-st` A/B ran eight alternating invocations, four pairs, at `--budget-ms 200 --parallel 1` against base 25baa6ca, medians in MiB/s:

<!-- prettier-ignore -->
| cell | base | candidate | delta |
|---|---:|---:|---:|
| dll100.zst3.bulk | 1775.5 | 1800.0 | +1.49% |
| dll100.zst3.stream | 1771.5 | 1780.5 | +0.56% |
| jsonreal.zst1.bulk | 2992.5 | 3290.0 | +9.78% |
| jsonreal.zst1.stream | 3008.0 | 3062.5 | +1.78% |
| jsonreal.zst3.bulk | 3001.0 | 3245.5 | +7.70% |
| jsonreal.zst3.stream | 3119.0 | 3173.0 | +1.70% |
| jsonreal.zst9.bulk | 3007.0 | 3142.5 | +4.93% |
| jsonreal.zst9.stream | 3443.0 | 3493.0 | +1.52% |
| textreal.zst1.bulk | 1826.0 | 1928.5 | +5.50% |
| textreal.zst1.stream | 1800.0 | 1833.0 | +1.83% |
| textreal.zst3.bulk | 1570.5 | 1618.0 | +3.10% |
| textreal.zst3.stream | 1663.5 | 1685.0 | +1.39% |
| textreal.zst9.bulk | 1708.5 | 1781.0 | +4.37% |
| textreal.zst9.stream | 1691.5 | 1706.0 | +0.86% |

The cache-only build before the diet moved the three `jsonreal` bulks +10.00/+8.10/+6.21 percent and the three `textreal` bulks +5.64/+2.38/+4.51 percent, with the streaming cells at -0.03 to -0.93 percent except `dll100.zst3.stream` at +0.34, and `dll100.zst3.bulk` at -0.99 percent from the cold path and code layout. Combining the diet lifts the streaming cells and `dll100` to the deltas above.

The four-invocation control session over `json`, `text`, `skewed`, `random` and `zeros` at levels 1, 3 and 9 stayed inside -1.1 to +5.6 percent. The `json`, `text` and `skewed` bulks gained 0.7 to 5.6 percent from the shared table-build work, `random` and `zeros` stayed inside -0.7 to +1.3 percent, and the only negative cell past 1 percent was `skewed.zst3.stream` at -1.05 percent on that shape's recorded drift band.

The gates are byte-identical and green: `tierdiff` over 32 files and 96 cells reads ALL OK, `mtcheck` over `bench/corpus` and `bench/big` reads ALL OK, `parity --cases 2000 --mt 2,4` reads 0 hard divergences with 37 oneshot-asymmetry and 16 block-cap cases, `corrupt --rounds 128` on `jsonreal.zst3`, `textreal.zst3`, `skewed.zst3`, `json.zst3` and `dll100.zst3` reports no panic, the default (662 lib tests plus integration and doctests), release (657 lib) and no-default-features (351 lib) suites pass, and the paranoid lib suite passes 661 tests with the `encoding::ldm::tests::the_fill_registration_spans_the_scan` scheduling flake passing alone under `-- --test-threads=1`. The patch, binaries and logs stay under `/root/programs/fork/zstdx-targets/r154-o/`: `r154-o-table-cache-and-diet.patch`, `zstdx-bench-base`, `zstdx-bench-final`, `ab5/`, `ab6/`, `ab-ctrl/` and `gate-*.log`.

### The R154 lane Q cache admission and probe form

Recorded 2026-12-17 (R154 lane Q). The lane O record left two cache residues open: the byte-wise FNV seen-key hash, and the 384-entry per-kind cap that marks wider frames oversized so `dll100` never promotes. The landing replaces the seen set with an open-addressed set of 64-bit key hashes. First sight hashes the exact description key with a word-wise xxhash-shaped function over u64 words plus a length-mixed little-endian tail and a final avalanche; single-use descriptions copy no key bytes. A repeated hash sets the promotion pending state, and the promoted slot stores the exact description bytes under the four-byte probe hash. Admitted keys are at least four bytes, so the probe input is always key bytes and one description picks the same probe start wherever it occurs; exact stored bytes resolve collisions, and the hit path skips parsing and spreading.

The promoted cache cap is 2048 live entries per kind with up to 4096 open-addressing slots. The slot tables start at 64 slots and double when live exceeds half load, so a fresh frame with a few in-frame repeats allocates only the start while `dll100`'s working set reaches the cap. Per-frame oversized state is gone: promotions past the cap are dropped, which keeps the cache bounded and removes the stale oversized flag the MT segment scratch never reset. Promoted sequence payloads store only the `1 << accuracy_log` packed entries the decode loop can reach instead of the full slot slice, and the restore copies only that prefix; the cached distribution and accuracy log ride along unchanged. Keys, pending keys and payload vectors keep the debug poison wall through `stream::encoder_core::vec_poison`, and the hash-only seen table holds only its full-length u64 slot array. Cold cache entry points and hash helpers carry `#[inline(never)]` after perf counters attributed a streaming delta to frontend footprint.

Memory and promotion priced on `dll100.zst3`: the promoted payload reads 4.01 MB LL, 4.22 MB ML, 2.36 MB OF and 4.67 MB Huffman for 1285, 1297, 1314 and 1173 entries, about 15.3 MB plus 2.4 MB of slot tables at the 4096 growth, bounded at the 2048 cap. `dll100.zst1` carries about 18.5 MB of payload. Fresh `jsonreal` and `textreal` streams promote nothing and allocate no slot table; `dll100.zst3`'s first frame promotes 26 in-frame repeat keys into 64-slot tables. The promotion frame pays a one-time snapshot, reading candidate x0.967 to 0.972 against the steady hit x0.878 to 0.887 on `dll100.zst3.bulk`. At `--budget-ms 200` the cell's n=3 rounds can land the median on that promotion round; the harness default 500 ms budget gives n=9, one promotion and eight hit rounds, so the hit median is the reading.

The locked position-balanced `dec-st` A/B against base `7d623882`, four alternating invocations (two per side) at the default 500 ms budget, `--parallel 1`, `--shape jsonreal,textreal --level 1,3,9 --file bench/big/dll100.zst3`, medians in MiB/s:

<!-- prettier-ignore -->
| cell | base | candidate | delta | x base | x candidate |
|---|---:|---:|---:|---:|---:|
| dll100.zst3.bulk | 1803.0 | 1873.0 | +3.88% | 0.925 | 0.893 |
| dll100.zst3.stream | 1784.0 | 1801.0 | +0.95% | 0.909 | 0.903 |
| jsonreal.zst1.bulk | 3282.5 | 3280.0 | -0.08% | 0.905 | 0.905 |
| jsonreal.zst1.stream | 3047.5 | 3068.5 | +0.69% | 0.954 | 0.946 |
| jsonreal.zst3.bulk | 3239.0 | 3251.5 | +0.39% | 0.897 | 0.895 |
| jsonreal.zst3.stream | 3149.5 | 3180.5 | +0.98% | 0.913 | 0.899 |
| jsonreal.zst9.bulk | 3142.5 | 3194.5 | +1.65% | 0.917 | 0.908 |
| jsonreal.zst9.stream | 3476.0 | 3497.0 | +0.60% | 0.906 | 0.899 |
| textreal.zst1.bulk | 1936.5 | 1932.0 | -0.23% | 0.885 | 0.887 |
| textreal.zst1.stream | 1824.5 | 1836.5 | +0.66% | 0.899 | 0.891 |
| textreal.zst3.bulk | 1639.5 | 1614.5 | -1.52% | 0.831 | 0.839 |
| textreal.zst3.stream | 1684.5 | 1680.0 | -0.27% | 0.780 | 0.777 |
| textreal.zst9.bulk | 1783.0 | 1778.0 | -0.28% | 0.817 | 0.818 |
| textreal.zst9.stream | 1703.5 | 1708.5 | +0.29% | 0.778 | 0.774 |

An eight-invocation session over all four `dll100` levels at the same budget, taken before the inline outline, reads `dll100.zst1` bulk +4.76 and stream +0.52, `zst3` bulk +4.98 and stream +0.20, `zst9` bulk +5.34 and stream +0.23, and `zst19` bulk +5.61 and stream -1.33 percent; the 2048 cap admits every `dll100` level's working set. The final four-invocation control session over `json`, `text`, `skewed`, `random` and `zeros` at levels 1, 3 and 9, `--budget-ms 200`, stays inside -0.93 to +4.57 percent. The three `skewed.zst19` cells gain +4.57 bulk, +1.46 stream and `skewed.zst3.stream` +2.74 from within-frame repeats now hitting the four-byte probe index; the worst negative cells are `skewed.zst1.bulk` -0.93 and `json.zst1.bulk` -0.59 percent.

Callgrind against base `7d623882` prices the cold path at parity: `textreal.zst3` first bulk decode reads 462,203,367 to 462,211,332 instructions (+0.0017 percent), and one fresh streaming decode of `jsonreal.zst1` reads 210,963,059 to 210,981,163 (+0.0086 percent). The wall gain comes from the admitted large-frame hits and the within-frame hits, not from a cold instruction cut. The `dll100.zst19` streaming cell keeps a residual frontend tax: `perf stat` on the five-decode cell read 124,354 against 92,436 `l1-icache-load-misses`, 13,323 against 6,937 `itlb-load-misses` and 222.9M against 205.2M `stalled-cycles-frontend`. Outlining the cache entry points recovered part of the cell, leaving a 0.8 to 1.1 percent stream deficit in a two-pair reading; it is recorded as a code layout tax with the reopening condition of an isolated codegen unit for the cache helpers.

The gates are green on the final binary: `tierdiff` over 32 files and 96 cells reads ALL OK, `mtcheck` over `bench/corpus` and `bench/big` reads ALL OK, `parity --cases 2000 --mt 2,4` reads 0 hard divergences with 37 oneshot-asymmetry and 16 block-cap cases, `corrupt --rounds 128` on `jsonreal.zst3`, `textreal.zst3`, `skewed.zst3`, `json.zst3` and `dll100.zst3` reports no panic, `cargo test -p zstdx` passes 663 lib tests, the 2 `decoder_alloc` and 14 `mt_piece_decode` integration tests, one ignored `giant_stream` and 25 doctests, the paranoid lib suite passes 662 tests with the `encoding::ldm::tests::the_fill_registration_spans_the_scan` scheduling flake passing alone under `-- --test-threads=1`, and `cargo check --no-default-features` passes. Binaries, logs, callgrind files and the patch stay under `/root/programs/fork/zstdx-targets/r154-q/`: `r154-q-cache-admission.patch`, `zstdx-bench-base`, `zstdx-bench-final`, `ab-final/`, `ab-def/`, `ab-ctrl/`, `cg/` and `gate-*.log`.

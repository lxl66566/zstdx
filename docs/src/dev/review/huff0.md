# Huffman coder review

Scope: `crates/zstdx/src/huff0/` (`huff0_decoder.rs`, `huff0_encoder.rs`, `mod.rs`), `crates/zstdx/src/bit_io/` (`bit_reader_reverse.rs`, `bit_reader.rs`, `bit_writer.rs`, `mod.rs`), plus call-site contracts in `decoding/literals_section_decoder.rs` and `encoding/block_enc/compressed.rs`. Reference: libzstd `entropy_common.c` HUF_readStats, `huf_decompress.c` X1/X2 DTable builds and 4-stream loops, `huf_compress.c` HUF_writeCTable_wksp and HUF_compressWeights. Every fix touches malformed-input handling or unreachable-path hardening; encoder output stays the same for every valid stream.

## Bugs fixed

### Weight count bound

`read_weights`' interleaved loop checks `weights.len() > 255` only at iteration end, and the two stream-exhaustion `break`s skip it. A crafted stream exhausting right after `dec1.update_state` at len 254 escapes with 256 weights; `build_table_from_weights` fills a 257-entry `bits` array and `symbol as u8` wraps 256 onto 0. The decode is wrong, with no UB. libzstd caps the count at hwSize-1 (255) and errors. A post-loop bound check now rejects the stream; the in-loop check stays as the liveness guard against 0-bit FSE states that would otherwise push without bound.

### Rank-1 validity

C's `HUF_readStats` rejects `(rankStats[1] < 2) || (rankStats[1] & 1)`: maximum weight 1, with the inferred last weight included, must hold an even count of at least two symbols. Complete but non-canonical weight sets passed via exact Kraft matching and built a working table; for example raw `[2,2]` closing with inferred 3, whose maximum length is below its tableLog. Both checks stay for structural parity with C. The `< 2` half adds rejecting power; the odd half is implied by the leftover power-of-two gate. No encoder can emit a violating set because every complete prefix code has at least two max-depth leaves and real encoders set tableLog to the maximum code length.

## Hardening

### Table descriptor header range

The FSE form's wide-alphabet gate at `n > 128`, unconditional once built, had no `fse_len < 128` bound. A value of at least 128 pushes a header byte the decoder parses as raw form, silently corrupting the stream; the phantom-weight fallback could then reach raw form with `n > 128`, where the debug-assert-only guard lets `n as u8 + 127` wrap in release. The case is unreachable in practice: a Kraft-valid table's weight stream is bounded by class entropy, at most about 1.9 bits per symbol over at most 255 symbols with mass at most 2^12. The Lagrange optimum is about `[42,53,47,40,31,16,4,1]` over weights 1 to 8, about 61 B payload plus at most about 25 B FSE table and quantization, far below 128 B. An explicit `fse_len < 128` gate and hard `assert!(n <= 128)` make the invariant fail loudly.

## Refactors

The zero-skip-then-consume-one loop was open-coded five times (weights parse, both literals decode paths, both round-trip helpers); error paths always reported `skipped_bits == 9` because the loop exits past 8 only when the first 8 bits are zero. It now calls `BitReaderReversed::skip_padding_marker()`. `encode4x_only`'s `assert!(data.len() >= 4)` understated the real floor: the quarter split panics at 5 to 8 because `3*ceil(n/4) > n`, so the assertion now states 6 (three quarters plus the fourth stream's end marker). The caller's one-versus-four gate only passes at 256 or more.

## Verified correct

### X2 table build

Line-by-line port of `HUF_readDTableX2_wksp` and `HUF_fillDTableX2`, using `rescale = targetLog-tableLog-1` and `scaleLog = nbBitsBaseline-targetLog`. It clamps `minWeight` to 1 and fills one symbol across the span below `rankVal[minWeight]`. Level-2 spans use `1 << (targetLog - totalBits)` at `start + rankVal[w2]` with a single-symbol else branch. The `eligible_slots` 80% cutoff was a zstdx-specific perf gate, not format; R152 removed it, so `build_x2_table` builds every section the ratio cost model selects, matching libzstd.

### X1 table fill

Computes `tableLog = highbit32(weightTotal)+1`, matching `highest_bit_set`. Rank span starts accumulate inside the fill, and `build_table_from_weights`' leftover power-of-two and weight-one checks pin Kraft exactness before sizing the packed view. Rejecting weight above 11 has the same net effect as libzstd's weight at most 12 plus tableLog at most 11, because weight 12 forces tableLog at least 12, which the max-bits check kills.

### Weight parsing

Raw-weights bounds match C: `iSize+1 > srcSize` against `bytes_needed`. FSE branch bounds also match: `header <= fse_stream.len()`, descriptor at most header, stream length equal to header minus descriptor, and `1 + header` matches C's `iSize+1`.

### Four-stream loops

The 4-stream interleaved fast loops for X1 and X2 are sound. Since 2026-11-04 the X2 loop's BMI2 tier runs its hot stretch as an inline-asm block (`x2_inner_asm` in `literals_section_decoder.rs`) in the reference amd64 loop's shape: three loads per entry with the count byte feeding shlx directly, 202 instructions per 20-lookup iteration, `ip[]` pointers in xmm slots, and an exact `iters` counter replacing the asm's olimit. The block is a pure state transformer over (table, ip, op, bits, iters); every bound check, crossing error and scalar tail stay in the Rust caller, which derives `iters` from the same `(ip[0]-base)/7` and `(oend[s]-op[s])/10` envelope as the Rust body. Equivalence gates are the forced-tier pair `ZSTDX_DEC_SIMD_TIER=scalar|bmi2` over corpus, mtcheck and corrupt (scalar runs the pure-Rust body), plus standard suites. The design uses the `| 1` marker and a `trailing_zeros` reload. `iters` is precomputed from the input-byte bound divided by 7 and output bounds divided by 5 or 10. Loops check ip-crossing corruption; `finish_streams` accounts foreign bits correctly, where the window may extend at most 8 bytes below stream start, with the `ext`/`foreign` math checked. The X2 u16 write cannot spill into the next segment because the iteration bound keeps lookups at least 1 byte from `seg_end` and the final byte goes through the scalar finish.

### BitWriter

The cold-path unaligned u64 store is reserve-covered. Published length is the output buffer's length, so the index derives from it with no second copy. Every batched loop establishes one covering reserve through its `HotWriter` view, sized from the loop's position, and publishes its end through the same view. `flush`'s byte-alignment assert holds at every call site because `change_bits` callers are the aligned jump-table and size-field writes. Uniform4 AVX2 and AVX512 packers store within the bulk reserve and are bit-identical to the scalar group loop, covered by a randomized AVX2-versus-scalar test and the tier-forced dump gate.

### BitReaderReversed

Refill handles short-window cases (partial last window or past-end zero fill), keeps `bits_consumed < 8` after refill and accounts `extra_bits`. The `from_parts` contract `index + 8 <= len` is upheld by `finish_streams` through the `ip <= end-8` invariant of the reload discipline.

### Call sites

`block_decoder/mt.rs` pre-validates literal-section sizes before slicing, so Raw and RLE indexing cannot panic. A treeless block cannot reuse a stale X2 table across fresh builds because `build_table_from_weights` clears x2 first; reuse within a treeless run is valid because weights stay the same. `reinit_from` copies x2 together with the weights it was built from.

## Accepted limits

`MAX_MAX_NUM_BITS` in the decoder and `MAX_CODE_LENGTH` in the encoder are two names for the same 11; unifying them would couple hot code for no behavioral value. The X1/X2 entry-packing literals `& 0x3f`, `>> 53`, `<< 16` and `<< 24` stay documented; constants risk codegen churn in the hottest decode loop.

`HuffmanDecoder::init_state` returns `num_bits`, constant per table, and every caller ignores it; harmless API vestige. `GetBitsError::TooManyBits` mixes `usize` and `u8` fields; internal error type, churn exceeds value.

The `n > 128` FSE acceptance is looser than libzstd's `hSize < maxSymbolValue/2` gate by deliberate choice: raw form is impossible there and FSE form is valid per spec. `BitReaderReversed::get_bits(n > 56)` would underflow the peek shift; the internal contract documents at most 56 bits and all callers stay at 22 or below.

## Tests added

- `rejects_weight_sets_without_rank_one_symbols` and `accepts_canonical_weight_sets` cover raw-weight forms including single-weight and header-128 edges in `huff0_decoder`.
- `fse_weights_decode_count_bound` feeds FSE-crafted weight streams through the encoder pipeline: 255, the legal maximum, decodes; 256 rejects with `TooManyWeights(256)`.
- `wide_alphabet_table_desc_stays_fse_addressable` uses a shuffled near-max-entropy Kraft-exact 234-weight multiset, which takes the FSE form with a header below 128 and parses back into the same weights.
- `padding_marker_skips_zeros_then_one` covers the folded reader helper.

## Commits

- c812950c fixes the weight-count bound and the rank-1 validity check
- 70ab5f6c adds the table-descriptor header range gate
- 0785ed78 folds the padding-marker skip and states the `encode4x_only` floor

## Verification

Baseline and post-change suites were green with `cargo test` in debug, `--release` and `--no-default-features`, with 16 result lines each. Clippy reported zero warnings.

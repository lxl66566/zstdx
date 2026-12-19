# FSE core review

Scope: `crates/zstdx/src/fse/` (`fse_decoder.rs`, `fse_encoder.rs`, `mod.rs`, 1978 lines), plus call-site contracts in `decoding/sequence_section_decoder.rs` table modes and packed layout, the huff0 weight FSE path, and dictionary finalize NCount writes. Reference: libzstd at `/root/programs/fork/zstd`, with `FSE_readNCount`/`FSE_buildDTable` in `entropy_common.c`/`fse_decompress.c` and `FSE_writeNCount`/`normalizeCount`/`normalizeM2`/`optimalTableLog`/`buildCTable`/`compress_usingCTable` in `fse_compress.c`. Format reference: RFC 8878.

## Exactness against libzstd

Line-by-line comparison found no behavior to change.

### NCount reader

`read_probabilities` matches `FSE_readNCount_body`: identical value, threshold and max algebra. The `bits_to_read == nbBits` proof rests on `threshold <= remaining < 2*threshold`. Short, mid and long branches match, including `return_bits(1)`. The zero-run 2-bit markers match C's ctz fast path. `remaining` stays bounded, so `counter <= sum` and `value <= remaining` hold on all branches. Error classes differ: C breaks on `charnum > maxSV` and reports corruption or `maxSymbolValue_tooSmall`; this port reads to the sum or input exhaustion and reports `TooManySymbols` or `GetBitsError`. Work is input-bounded because every iteration consumes a bit or advances the counter.

### Decoding table

`build_decoding_table` matches `FSE_buildDTable`: -1 symbols sit at the top through `highThreshold`, the positive spread uses `position = (position+step) & mask` and skips the -1 region, and per-occurrence baseline and `num_bits` are identical. `SymbolSpreadInfo` formulas equal C's `newState = (nextState << nbBits) - tableSize` for every occurrence k: for k below R-p the double form holds as `base_d + k*2*sw == (p+k)*2*sw - ts`, and the single form as `(k-num_double)*sw == (p+k-R)*sw`. `soa_matches_reference` and `tables_equal` pin both.

### Interleaved encoder

`encode_interleaved` matches `FSE_compress_usingCTable` on the wire, including the parity-dependent init swap (C2 to last for even srcSize, C1 to last for odd plus an extra join step) and the mod-4 join. Final state write order matches: data[1] chain state first, data[0] chain state last, the order the decoder reads. Traces on even, odd and mod-4 cases verified this. Single-state `encode` matches FSE encode semantics, pinned by `round_trip`.

### Normalization

`normalize_count` and `normalize_m2` match `FSE_normalizeCount` and `FSE_normalizeM2`, including `RTB_TABLE`, the `-stillToDistribute >= norm[largest]>>1` corner, and the `total==0` and all-poor paths. C's in-loop `count[s]==total` RLE early return is unreachable because both callers gate RLE with `most_frequent == nb_seq` before normalizing. Missing C tableLog validation is caller-guaranteed: `optimal_table_log` clamps to at least 5.

### Table log

`optimal_table_log` and `min_table_log` match C, including the wrap of `highbit(src_size-1)-2`. C clamps to FSE_MAX_TABLELOG=12, matching Rust `clamp(5, 12)`; maxTableLog does not apply.

### NCount writer

`write_ncount` matches `FSE_writeNCount`, including threshold, max, value and bit accounting and zero-run marker order. The `(4+15*nsym)/8+16` bound is safe: worst case is 13 bits per live symbol and 2 bits per zero, and stores stay inside the reserve.

### Unsafe audit

Sound. `write_ncount` raw-pointer stores are covered by the loop's covering reserve for `pos+8`, with no realloc between pointer derivation and the view's `publish`; aliasing is sound. `build_table_body` casts a `tab_len = 448 + ceil(ts/2)` u64 buffer's head to a `#[repr(C)]` struct holding tt, probs and start, whose size const-asserts to 3584 bytes, and derives the trailing state table from the same base. Regions are disjoint and u64-aligned and every offset follows from the struct size. Spread run stores have `ts+8` slack; `tab_parts` and `state_table` slices are in bounds. No UB found. Each site documents its contract: dead-symbol tt entries hold stale pooled data, and `step` on a dead symbol stays in bounds through the dead fill.

### Call-site contracts

Sequence table modes cover RLE through `pack_rle_entry` self-transition, predefined rebuild gating, and the RFC max_log values 9, 9 and 8. `LL_CODES`, `ML_CODES` and `OF_CODES` are sized to the MAX_* codes, so `pack_seq_table`'s `codes[sym]` lookup is bounds-safe. Huff0 weights call `build_decoder(.., 6)`, the RFC weight max log. Dictionary finalize writes NCount with logs of at least 5.

## Bugs fixed

The NCount reader rejected valid streams: the final symbol of a short-form NCount ends its read one bit past the last byte. libzstd accepts this through its zero-padded read window because net consumption stays within the stream, while the Rust bounds check errored before the branch could call `return_bits(1)`. Any encoder can emit this form, including libzstd's own writeNCount, and a random distribution found it within 44 cases. The fix adds `BitReader::get_bits_zero_padded` with slack 1 and a post-branch truncation guard, which truncates a read that keeps the padding bit. Decoder-only; no encoder bytes change.

## Hardening

`write_ncount`'s accumulator could overflow: 47 pending bits plus 4 header bits gives 51, and a 13-bit first symbol at acc_log 12 reached nb=64, shifting `acc >> 64` (panic in debug, silent wrap in release). Current callers cannot reach it because acc_log stays at most 9. A post-header `flush!()` now prevents it while preserving the bit sequence, and byte-identity suites stay green. `write_ncount`'s `acc_log - 5` underflowed for acc_log below 5. `rle_table` builds acc_log-0 tables that are never serialized because RLE writes a raw byte, but nothing guarded the serializer. Codec halves now share `ACC_LOG_OFFSET` in `fse/mod.rs`, and `debug_assert!((ACC_LOG_OFFSET..=12).contains(&acc_log))` guards the serializer.

## Shared definitions

The predefined distributions existed twice as encoder `LL/ML/OF_DIST` and decoder `*_DEFAULT_DISTRIBUTION`, with no test pinning equality; drift would break predefined-mode interop. They now live in `blocks::sequence_section` next to the MAX_*_CODE constants, and the copy-pasted match-length doc on the OF distribution is fixed. Byte-neutral.

## Accepted limits

`ProbabilityCounterMismatch` is unreachable because the loop exits only with counter equal to sum and values bounded by `remaining`. It stays as defense in depth, the analog of C's post-loop `remaining != 1` check, which is reachable in C through its in-loop maxSV break. If the bound proof regresses, the error prevents `build_decoding_table` from walking an over-subscribed spread and underflowing `negative_idx`. The site documents this. The weight FSE table was built with `FSETable::new(255)`. libzstd's real cap is HUF_TABLELOG_MAX-1, 11, reached through FSE workspace sizing in HUF_readStats; FSE_readNCount has no such check. A declared-but-never-emitted maxSV of at least 12 is a class no weight-set bound can reject, and zstdx accepted it. Accepted this round and closed on 2026-10-23 in [decode cleanup review](declean.md): `FSETable::new(11)` rejects the class at NCount read, and every libzstd-accepted header stays unchanged, verified with the C probe.

`mod.rs`'s `round_trip` returns early for `data.len() < 2`, subsumed by the later `< 64` check; test-only and harmless.

## Tests added

`ncount_roundtrip` covers 300 cases over acc 5..=12, -1 weights, interior runs past 24 producing packed 0xFFFF markers, trailing dead symbols, byte-count equality, and decode-table identity against `build_from_probabilities`, plus lookahead and truncation cases. `Entry` gained `PartialEq, Eq`.

## Commits

- 8d8541f fse: share the predefined sequence distributions between encoder and decoder
- c0ce8bc fse: harden write_ncount's accumulator invariant
- 5061157 fse: accept the NCount final short-form one-bit lookahead

## Verification

Full `cargo test` in debug, `--release` and `--no-default-features` was green before and after each change: 368 lib tests including the 3 new ones.

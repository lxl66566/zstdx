# Decode core cleanups

This page records three decode-core follow-ups, each landed as its own commit: the Huffman weight alphabet cap, removal of `BlockDecoder`'s state machine, and the `LiteralsSection::parse_from_header` byte parser. Reference: libzstd v1.5.7 at `/root/programs/fork/zstd`.

## Weight-table NCount alphabet cap

Libzstd caps the weight alphabet at 11 inside `FSE_readNCount`, not 12 as an earlier note said. `HUF_readStats`' FSE branch calls `FSE_decompress_wksp_bmi2(huffWeight, hwSize-1, ip+1, iSize, 6, ...)` with a workspace of `HUF_READ_STATS_WORKSPACE_SIZE_U32 = FSE_DECOMPRESS_WKSP_SIZE_U32(6, HUF_TABLELOG_MAX-1)`, sized for maxSymbolValue 11. The call sites are `HUF_readStats`' stack workspace and `HUF_readDTableX1/X2_wksp`'s `statsWksp` and `calleeWksp`.

`readNCount` writes the charnum minus 1 into `maxSVPtr`, then rejects `FSE_DECOMPRESS_WKSP_SIZE(tableLog, maxSV) > wkspSize` with `tableLog_tooLarge`. The formula is strictly increasing in maxSV above 11 because each extra symbol costs half a U32. Headers with maxSV at most 11 are accepted; maxSV at least 12 is rejected regardless of emitted weights. A C probe against `libzstd.a` confirmed it: symbol 11 was accepted with nbSymbols 254 and tableLog 8, while symbols 12 and 13 were rejected.

The declared-never-emitted symbol is the interesting class: it never enters the weight set, so Kraft and tableLog bounds on emitted weights cannot reject it. zstdx previously accepted such headers whenever the emitted set was Kraft-valid, proven through its encoder pipeline with `norm[13]=1`. `HuffmanTable::new` now builds its weight `FSETable` at `FSETable::new(11)` rather than 255. Over-range declarations fail at the NCount read with `TooManySymbols`, wrapped as `HuffmanTableError::FSETableError`, the same layer where libzstd rejects.

No valid stream regresses. Every libzstd-accepted weights header declares maxSV at most 11. The cap also makes weight value 12 unreachable through the FSE form, matching libzstd; the raw 4-bit form still carries weight 12 and keeps its build-time checks. `weight_fse_alphabet_cap` covers the change through `fse_table_with_declared`: a declared-never-emitted 11 parses with an exact weight round trip, and 12 reports `TooManySymbols(13)`. `fse_weights_decode_count_bound` stays green because its NCount maxSV is 2.

## BlockDecoder state machine

`decoding/block_decoder.rs` drops `enum DecoderState`, its `internal_state` field and transition writes. `Failed` was never set, which its TODO admitted. `ExpectedHeaderOfPreviousBlock` was unreachable: every `decode_block_content` call site, the ring loop and the MT fallback in `frame_decoder.rs`, constructs a fresh decoder and goes through `read_block_header` first, and `decompress_block_flat` never consulted the state.

`reset_buffer()`, a 3-byte zeroing of `header_buffer` after every header, was dead: `read_block_header` fully overwrites the buffer through `read_exact` before `is_last`, `block_type` or `block_content_size` read it. `DecodeBlockContentError::{DecoderStateIsFailed, ExpectedHeaderOfPreviousBlock}` is removed; the enum is `#[non_exhaustive]`, so the removal is compatible. `BlockDecoder` now holds only `header_buffer`. Header-then-body ordering is structural: each frame gets a fresh decoder and each loop keeps read and decode pairs together. The flat path was already stateless, and the removed match sat at the once-per-block ring entry, never in a symbol loop.

## LiteralsSection header parse

`parse_from_header` read the 2-bit type and 2-bit size_format through a `BitReader`, then re-derived fields with raw byte arithmetic. The reader's only real contribution was the empty-input error. The function now uses plain byte arithmetic: `let Some(&first) = raw.first() else`, `section_type(first)`, and `(first >> 2) & 3`. Empty input returns the identical `GetBitsError::NotEnoughRemainingBits { requested: 2, remaining: 0 }`. The `BitReader` import is gone.

Field arithmetic, error classes and check ordering are unchanged, including rejection of truncation before any multi-byte field read. `raw_rle_header_forms`, `compressed_header_forms`, `header_bytes_needed_matches_parse` and `short_header_is_an_error` stay green, and the empty-input case is pinned to the exact variant.

## Verification

Full debug workspace `cargo test` was green after each commit. Final release and `-p zstdx --no-default-features` runs passed. `cargo clippy -p zstdx` reported zero warnings. With `--all-targets`, clippy still shows one pre-existing `items_after_statements` in `reserved_and_oversized_are_rejected` from the [Block layer review](blocks.md).

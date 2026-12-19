# mzstd decode-side review

This page records the R86 Track 4 audit of [mzstd](https://github.com/M-Compressors/mzstd), a safe-Rust zstd reimplementation with byte-identical frame output and a reported decode median of 1.5x the C library. Our streaming decode ran at 1.17 to 1.32x C on dense shapes at the time. Five decode-side techniques were checked against our code and measurements. None transfers: two are already implemented here in stronger form, one is superseded by our raw-pointer executor, and two have no exposure in our build. Review source was read at the repository tip of 2026-11-01.

## History and Sink delivery

Their streaming decoder regenerates every block into a self-owned `History` vector that doubles as the window, delivers through a `Sink` trait instantiated per destination, and supports uninitialized caller memory through `BorrowedBuf` (`src/decompressor/core/history.rs`, `stream.rs`). The buffer grows without bound between compactions and drops all but the last window only after growing another window past it, so each byte moves at most once and history never wraps.

Our output path is ahead. The streaming model ports libzstd's outBuff design with a two-generation virtual-mapping wrap that keeps a globally monotonic address, so there are zero sliding copies and a flush leaves no window behind, while dictionary-free slice decoding writes blocks directly into the caller's target. The wrapper's residual cost against our bulk path measured 2.2% on json.zst3, 1408 against 1439 MiB/s, and the wrapper sits at parity with libzstd's in the dec-gap decomposition. Nothing in the Sink structure applies.

## 32-bit index masking

Every index their copies see is masked through `idx`, which ANDs with `u32::MAX`, under a compile-time assertion that `2^window_log + 8*block_max < 2^32` (`src/decompressor/core/copy.rs`). The mask changes no value; it lets the compiler prove `index + 32` cannot wrap, leaving one bounds compare per access instead of two. Our executor runs raw pointers under one combined per-sequence check against literal end and wildcopy limit, with wrapped sources outlined cold, so it already has that property by construction.

## Sentinel bit reader

Their Huffman fast loops read through a `Sentinel` container that keeps unread bits at the top of a u64 and a `1` marker below, shifted up with every read, so consumed count is the marker's `trailing_zeros` position and a lookup is one shift (`src/decompressor/core/bits.rs`). The refill retreats by consumed whole bytes and clamps to a precomputed limit, and the loop counts affordable rounds up front. Our X1 and X2 interleave loops already run the same structure ported from C: the 1-marker window with `trailing_zeros`, the five-lookups-per-round schedule, and the precomputed round bound (`decompress_4streams_interleaved` and `decompress_4streams_interleaved_x2` in `crates/zstdx/src/decoding/literals_section_decoder.rs`). Equivalence, already in place.

## BitCount as a 32-variant enum

Their sequence table row carries `extra_bits` and `nb_bits` as a `#[repr(u8)]` enum with one variant per count 0 to 31 (`src/decompressor/core/fse.rs`), so a load carries range information and reads shifted by the count need no shift-amount mask. Our flat executor reads the same four fields in libzstd's `ZSTD_seqSymbol` order through `EntryRef`, and its add-bits reads shift by `64 - n` through BMI2's `shrx`, which masks the count in hardware. No shift-amount mask remains for a range-carrying type to remove.

## AVX-512 downgraded to AVX2 for block decode

Their backend runs block decode loops at AVX2 even when the host reports AVX-512 (`src/backend.rs`, `block_decode_level`), because AVX-512 gathers lead the compiler to vectorize the four Huffman streams' independent lookups across lanes, lengthening every stream's dependency chain, measured 101.8 against 87.2 microseconds on their benchmark. Our decode dispatch is explicit BMI2-gated `#[target_feature]` wrappers over a shared inlined body, with no SIMD abstraction layer, and the decode tier switch knows only scalar and bmi2. A disassembly sweep of the release bench binary over the zstdx decode region on 2026-11-01 found zero gather instructions in any decode symbol. The five hot decode functions contain only the SSE `movups` pairs of wildcopy kernels; the sole AVX-512 in the swept region is the encoder's explicit `uniform4_pack_avx512` kernel. No exposure.

## Verdict

mzstd's loop bodies are ports of libzstd's shapes: field-per-load sequence rows, split read-plus-execute and mid-stream reload. On our batched-read loop each piece had lost when landed alone. The 2026-11-02 port of libzstd's whole loop structure then moved every dense shape by 14% to 51%, as recorded in [dec-gap](../bench/dec-gap.md). The shape was the lever, and it transfers only whole.

# R158 lane AD audit: the AVX2 length-4 uniform literal lane kernel

Scope: R158 lane W's landing `a542c63b`, merged as `1c89e3e6`, in `crates/zstdx/src/decoding/literals_section_decoder.rs` and `crates/zstdx/src/decoding/simd_tier.rs`: `decode_flat_lane4_avx2`, its dispatch in `try_decompress_4streams_flat` and the `avx2()` tier clamp. The audit checked symbol and byte order against `decode_flat_lane::<4, 8>`, lane lengths and alignments, input and output bounds, pointer arithmetic, stop-bit and head handling, the runtime tier clamp and the cross-platform cfg gates. No production defect was found. This commit adds adversarial tests and the audit record only; production code is unchanged.

## Verdicts

- Kernel geometry and byte order: clean. A length-4 lane with `n` symbols carries `4n` data bits, and `try_decompress_4streams_flat` already pins the lane byte length to `floor(n / 2) + 1` and the stop bit at bit `4n`. An odd lane's head symbol is the low nibble of byte `floor(n / 2)`. The remaining `floor(n / 2)` bytes decode from high index to low, high nibble first. `decode_flat_lane::<4, 8>` consumes the head through `flat_read_field`, then consumes 8-pair windows and a scalar tail in that descending order. `decode_flat_lane4_avx2` reads the same head from `stream[ip]`, sets `ip = floor(n / 2)` and `o = n & 1`, reverses each 16-byte fragment, splits nibbles with `srli_epi16` plus the `0x0f` mask, looks both nibbles up through `pshufb` against the 16-byte `flat_syms`, interleaves high-nibble-first pairs and permutes the two 128-bit lanes so the later-addressed input bytes come first. The 32-byte loop stores the upper input fragment first and the lower fragment second, the 16-byte loop stores its low and high eight-pair halves in the same order, and the tail writes high nibble then low nibble for each remaining byte. Exact 16, 32 and 48 symbol boundaries, odd and even lanes, head symbols and sub-32-symbol scalar lanes all match the scalar reference and an independent expected-byte builder. The scalar `K` window loop and leftovers are untouched by the vector kernel.

- Bounds, alignment and provenance: clean. With `ip` in input bytes and `o` in output symbols the kernels maintain `o + 2 * ip == n`. Every 32-byte loop iteration requires `ip >= 32`, so `o + 64 <= n`; every 16-byte iteration requires `ip >= 16`, so `o + 32 <= n`; the tail writes `o` and `o + 1` while `ip > 0`, so `o + 2 <= n`. Every store stays inside the lane's `out` slice. The vector loads read `stream[ip - 32 .. ip]` or `stream[ip - 16 .. ip]`; since `ip` is at most the data byte count `floor(n / 2)`, those loads never touch the stop byte. The only stop-byte read is the odd-lane head low nibble, which is data. All vector accesses are unaligned intrinsics operating on pointers derived from the input and output slices, and the reads and writes stay inside their slice allocations. The debug poison wall in the staging path would report a write past `out.len()`; the paranoid suite and the new sentinel checks both pass. `flat_syms` length is 16 for `flat_len == 4` by `HuffmanTable::build_flat_tables`, and the cache snapshot copies `flat_len` with `flat_syms` and `flat_pairs`.

- Runtime dispatch: clean. `simd_tier::avx2()` caches `bmi2() && std::is_x86_feature_detected!("avx2")`. `ZSTDX_DEC_SIMD_TIER=scalar` makes `bmi2()` false, so the AVX2 arm cannot run; `bmi2` forces the clamp open and still feature-checks AVX2; an invalid value warns once and falls back to detection; unset detects. The dispatch condition combines `l == 4`, `simd4` and `dst.len() >= 32`, so other `flat_len` values, lanes below 32 symbols and the forced scalar tier keep the scalar pair loop. On ten `skewed.zst1` bulk decodes `perf stat` reads 326,701,900 instructions under the default tier and 326,702,280 under forced `bmi2`, against 1,055,418,690 under forced `scalar`, matching the recorded vector and scalar counts. `ZSTDX_DEC_SIMD_TIER=bogus` printed the warning and passed the corruption smoke.

- Cross-platform cfg: clean. `simd_tier` and `decode_flat_lane4_avx2` are both gated on `target_arch = "x86_64"` with `feature = "std"`, and the dispatch arm carries the same gate. Non-x86_64 and no-default builds compile the scalar branch only. `cargo check -p zstdx --lib` passes for `x86_64-pc-windows-msvc`, `x86_64-apple-darwin`, `aarch64-unknown-linux-gnu`, `aarch64-apple-darwin`, `i686-unknown-linux-gnu` and `s390x-unknown-linux-gnu`.

## Tests added

- `flat_lane4_avx2_random_tables_match_scalar` compares `decode_flat_lane::<4, 8>` and `decode_flat_lane4_avx2` against an independent expected-byte builder over 36 symbol tables (all 16 cyclic code shifts, reverse order, the affine mapping, duplicate zeros, a multiplication mapping and 16 Fisher-Yates permutations), 59 lane lengths from 1 through 2049 covering every small length and the 16, 32, 48 and larger chunk boundaries, stream alignments 0 through 32, output alignments 0 through 32 and 32 bytes of sentinel after the output slice.
- `flat_uniform_code_decodes_lane_length_range` now also walks the 30 to 34, 46 to 50 and 62 to 63 lane boundaries through the full `decode_literals` path for `flat_len` 1 through 5.
- `skewed_small_frame_mixes_short_and_vector_lanes` decodes a four-stream frame whose segment lengths are `[32, 32, 32, 30]`, so three lanes take the vector arm and the fourth stays scalar.
- `small_skewed_uniform_frame_roundtrip` encodes a 4 KiB sixteen-symbol payload with the in-tree encoder and decodes it through `FrameDecoder::decode_all` and `bulk::decompress`.

## Integration and gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | exit 0 |
| `cargo test -j 4 -p zstdx --lib literals_section_decoder::tests::` | 11 passed, 0 failed |
| same targeted module under `ZSTDX_DEC_SIMD_TIER=scalar` and `=bmi2` | 11 passed each |
| `cargo nextest run -j 4 -p zstdx` (debug) | 775 passed, 1 skipped, 113.200 s |
| `cargo nextest run -j 4 -p zstdx --release` | 770 passed, 1 skipped, 54.862 s |
| `cargo nextest run -j 4 -p zstdx --no-default-features` | 398 passed, 0 skipped, 11.161 s |
| `cargo nextest run -j 4 -p zstdx --cargo-profile paranoid` | 775 passed, 1 skipped, 45.009 s |
| `cargo test -j 4 --doc -p zstdx` | 25 passed |
| `cargo clippy -j 2 -p zstdx --all-targets` | exit 0, pre-existing warnings only |
| `cargo check -p zstdx --lib --target <six targets>` | exit 0 on all six |
| `tierdiff` (default corpus and `bench/big`) | ALL OK (32 files, 96 cells) |
| `mtcheck bench/corpus` and `mtcheck bench/big` | ALL OK each |
| `parity --cases 2000 --mt 2,4` | 2029 cases, 0 hard, 37 oneshot-asymmetry, 16 block-cap, PARITY OK |
| `corrupt --rounds 128` on `skewed.zst1/3/19` | 128 rounds each, clean=128, panicked=0 |
| `ZSTDX_DEC_SIMD_TIER` default/`bmi2`/`scalar` instruction check | 326,701,900 / 326,702,280 / 1,055,418,690 instructions over ten `skewed.zst1` bulk decodes |
| `todograph doctor` | exit 0 |

Logs and the audit binary live at `/root/programs/fork/zstdx-targets/r158-ad/` (`tierdiff.log`, `mtcheck-*.log`, `parity.log`, `corrupt.log`, `env-tiers.log`, `perfstat-tiers.log`, `nextest-*.log`, `clippy2.log`, `cross.log`, `doctest.log`).

## Residual notes

- No production source changed, so the release code generation matches `ee17e6cd`.
- `crates/zstdx-bench/Readme.md` line 11 and the AVX2 intermediate-tier entry in `docs/src/dev/negative/decoding.md` still say an invalid `ZSTDX_DEC_SIMD_TIER` value panics. The decoder has warned and fallen back to detection since `0de026d8`; the lane W changes kept that behavior. Those two documentation lines remain stale outside this lane's landing.
- The direct kernel tests call `decode_flat_lane4_avx2` without the tier clamp, so they exercise the vector body even under `ZSTDX_DEC_SIMD_TIER=scalar`. The clamp itself is covered by the forced-tier module runs, the instruction-count check and `tierdiff`.
- The AVX2 arm exists only for `x86_64` with `std`; non-x86_64 and no-default builds keep the scalar lane, with compile checks only.
- Lanes below 32 symbols and every non-4 `flat_len` have no vector kernel; the scalar pair cursor remains their path.

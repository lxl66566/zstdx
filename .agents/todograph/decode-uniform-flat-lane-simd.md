---
id: decode-uniform-flat-lane-simd
description: "Uniform literal flat lane: scalar cursor and AVX2 length-4 nibble kernel landed; cache-helper layout refused"
status: open
priority: 2
type: task
tags: [perf, decode, lever]
created_at: 2026-12-19T12:48:56.402843781Z
updated_at: 2026-12-19T15:06:08.499116161Z
---
## Current state

Uniform code literals (`flat_len != 0`) decode through the scalar pair cursor (R158 lane U) or, for length 4 on x86_64 with AVX2, the nibble kernel `decode_flat_lane4_avx2` (R158 lane W). Other `flat_len` values, lanes under 32 symbols, non-AVX2 CPUs and `ZSTDX_DEC_SIMD_TIER=scalar` keep the scalar lane. The R154-Q cache-helper layout slice was priced and refused (R158 lane X).

## Next slice

Cache helper layout is refused: the cache path is 1.85M instructions per decode (0.17 percent of frame) and helpers hold 2.67 percent of L1I miss samples. Reopening needs a cache-path form removing at least 1 percent of `dll100.zst19.stream` cycles, which helper layout and lookup site volume cannot reach. Other flat-len kernels (non-4 uniform lengths) remain unbuilt if a skewed-class payload names one.

### R158 lane W (2026-12-19)

Landed `decode_flat_lane4_avx2` in `crates/zstdx/src/decoding/literals_section_decoder.rs`: a 16-byte lane load reverses its bytes, splits high and low nibbles, looks up both symbols through `pshufb` against the 16-byte `flat_syms` table and interleaves them into 32 output bytes; a 32-byte loop handles two fragments per pass, while the odd-length head symbol and sub-16-byte tail stay scalar. AVX2 rides the decode BMI2 tier in `decoding/simd_tier.rs` (`avx2()` requires the `ZSTDX_DEC_SIMD_TIER` clamp and the CPU feature; invalid values still warn and fall back to detection).

Locked position-balanced `dec-st` A/B against base 675a4a90 (eight alternating pairs, 300 ms, `--parallel 1`) reads skewed.zst1 bulk +43.84 and stream +103.32 percent, skewed.zst19 bulk +28.99 and stream +64.64, skewed.zst3 bulk +9.32 and stream +15.41, skewed.zst9 bulk +1.26 and stream +0.64. Forty control cells over json, text, random, zeros, jsonreal, textreal and dll100 stay inside -1.39 to +1.51 percent (core controls -0.87 to +0.81; repeat real session -0.95 to +0.91). Per decode on skewed.zst1 bulk, perf stat reads 32.67M against 105.54M instructions, 19.39M against 29.62M cycles and 1.16M against 2.73M branches; skewed.zst1 stream reads 38.76M against 118.91M instructions and 16.63M against 33.81M cycles. Gates: tierdiff 32 files/96 cells, mtcheck corpus/big, parity 2000 MT 2,4, corrupt 128 rounds on skewed zst1/3/19 and jsonreal.zst3, default/release/paranoid/no-default suites. Records in `docs/src/dev/perf/decoding.md`, `docs/src/dev/bench/dec-gap.md` and `docs/src/dev/negative/decoding.md`.

### R158 lane U (2026-12-19)

R158 lane U landed the unchecked pair cursor in `decode_flat_lane` (`crates/zstdx/src/decoding/literals_section_decoder.rs`). Uniform literals (`flat_len != 0`) decode through raw stream, pair-table and output pointers behind the lane geometry gate, dropping the per-lookup pair-table bounds check and the per-window slice range check. The pair table length belongs to `HuffmanTable::flat_pairs` (`1 << (2 * flat_len)` entries when `flat_len != 0`), checked under `debug_assert` and preserved by the cache snapshot.

Locked position-balanced `dec-st` A/B against base 9c013b6e (8 alternating pairs, 300 ms, `--parallel 1`) reads skewed.zst1 bulk +18.19 and stream +19.11 percent, skewed.zst19 bulk +14.42 and stream +16.53, skewed.zst3 bulk +4.31 and stream +5.24, and skewed.zst9 stream +0.30 percent. Forty control cells over json, text, random, zeros, jsonreal, textreal and dll100 stay inside -0.42 to +0.51 percent. Per decode on skewed.zst1 bulk the lane drops 23.70M to 2.73M branch instructions and 155.86M to 105.54M instructions. A scalar byte-index form was refused at -5.37 to -12.54 percent wall despite -21.9 percent instructions; the record is in `docs/src/dev/negative/decoding.md`.

R158 lane X priced the cache-helper layout slice and refused it. Two byte-identical forms on HEAD 675a4a90 moved the table-cache helpers into `.text.unlikely` and `.text.unlikely.cold` link sections behind a Linux and Android cfg with `#[inline(never)]` and an inline empty-table lookup short-circuit. The second form added `#[cold]` on promotion, restore, pending-copy and growth bodies and a last-eight-byte tail load in `cache_hash`. The hot helper group packs into one 1.4 KB page and the cache path falls 5.48M to 3.69M instructions over two fresh `dll100.zst19` streaming decodes, while frame instructions fall 0.09 percent and cycles stay flat. Locked eight-pair `dec-st` A/B over 16 real and dll100 cells reads `dll100.zst19.stream` -0.60 and +0.11 percent across the two forms with all cells inside 1.6 percent, and the control session puts `skewed.zst9.bulk` -6.60 percent where the hit-heavy `restore` path was cold-marked. Perf L1I sampling puts 2.67 percent of miss samples on the cache helpers against 13.1 on the Huffman fill, 11.7 on the executor and 11.0 on `xxh64::absorb`, and single-event counts are about 12K misses per decode, so helper footprint cannot carry the named 0.8 to 1.1 percent residual. Multiplexed L1I counter groups read 134,856 to 72,504, 84,866 to 91,992 and 70,178 to 82,480 single-event for the same pair, so frontend counts need single-event groups or callgrind. Records: `docs/src/dev/bench/dec-gap.md` "The R158 cache helper layout pricing (R158 lane X)" and `docs/src/dev/negative/decoding.md` "The cache helper cold-section layout (R158 lane X)".

Artifacts: `/root/programs/fork/zstdx-targets/r158-w/` (`zstdx-bench-{base,cand}`, `ab-skew-final2/`, `ab-ctrl-core/`, `ab-ctrl-real/`, `ab-ctrl-real2/`, `perfstat.log`, `final-*.log`), `/root/programs/fork/zstdx-targets/r158-u/` (`zstdx-bench-{base,final,cand5}`, `ab-skew-final2/`, `ab-ctrl-core/`, `ab-ctrl-real/`, `ab-byteload-refusal/`) and `/root/programs/fork/zstdx-targets/r158-x/` (`r158-x-cache-helper-layout.patch`, `zstdx-bench-{base,cand2,cand3,cand4}`, `ab8-*`, `perf-l1i-*.data`, `cg-*.out`).

### R158 lane AD audit (2026-12-19)

Audited `decode_flat_lane4_avx2`, its dispatch in `try_decompress_4streams_flat` and the `simd_tier::avx2()` clamp without finding a production defect. Added randomized scalar-versus-AVX2 differential tests over 36 symbol tables, 59 lane lengths and alignments 0 through 32, plus mixed short/vector lanes and a small skewed frame roundtrip. Ten `skewed.zst1` bulk decodes read 326.7M instructions under the default and forced `bmi2` tiers against 1,055.4M under forced `scalar`. Record in `docs/src/dev/review/r158-simd-flat-audit.md`.

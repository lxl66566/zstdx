---
id: decode-uniform-flat-lane-simd
description: "Uniform literal flat lane: unchecked pair cursor landed; AVX2 nibble kernel remains, cache-helper layout refused"
status: open
priority: 2
type: task
tags: [perf, decode, lever]
created_at: 2026-12-19T12:48:56.402843781Z
updated_at: 2026-12-19T14:34:17.113818349Z
---
## Current state

R158 lane U landed the unchecked pair cursor in `decode_flat_lane` (`crates/zstdx/src/decoding/literals_section_decoder.rs`). Uniform literals (`flat_len != 0`) decode through raw stream, pair-table and output pointers behind the lane geometry gate, dropping the per-lookup pair-table bounds check and the per-window slice range check. The pair table length belongs to `HuffmanTable::flat_pairs` (`1 << (2 * flat_len)` entries when `flat_len != 0`), checked under `debug_assert` and preserved by the cache snapshot.

Locked position-balanced `dec-st` A/B against base 9c013b6e (8 alternating pairs, 300 ms, `--parallel 1`) reads skewed.zst1 bulk +18.19 and stream +19.11 percent, skewed.zst19 bulk +14.42 and stream +16.53, skewed.zst3 bulk +4.31 and stream +5.24, and skewed.zst9 stream +0.30 percent. Forty control cells over json, text, random, zeros, jsonreal, textreal and dll100 stay inside -0.42 to +0.51 percent. Per decode on skewed.zst1 bulk the lane drops 23.70M to 2.73M branch instructions and 155.86M to 105.54M instructions. A scalar byte-index form was refused at -5.37 to -12.54 percent wall despite -21.9 percent instructions; the record is in `docs/src/dev/negative/decoding.md`.

R158 lane X priced the cache-helper layout slice and refused it. Two byte-identical forms on HEAD 675a4a90 moved the table-cache helpers into `.text.unlikely` and `.text.unlikely.cold` link sections behind a Linux and Android cfg with `#[inline(never)]` and an inline empty-table lookup short-circuit. The second form added `#[cold]` on promotion, restore, pending-copy and growth bodies and a last-eight-byte tail load in `cache_hash`. The hot helper group packs into one 1.4 KB page and the cache path falls 5.48M to 3.69M instructions over two fresh `dll100.zst19` streaming decodes, while frame instructions fall 0.09 percent and cycles stay flat. Locked eight-pair `dec-st` A/B over 16 real and dll100 cells reads `dll100.zst19.stream` -0.60 and +0.11 percent across the two forms with all cells inside 1.6 percent, and the control session puts `skewed.zst9.bulk` -6.60 percent where the hit-heavy `restore` path was cold-marked. Perf L1I sampling puts 2.67 percent of miss samples on the cache helpers against 13.1 on the Huffman fill, 11.7 on the executor and 11.0 on `xxh64::absorb`, and single-event counts are about 12K misses per decode, so helper footprint cannot carry the named 0.8 to 1.1 percent residual. Multiplexed L1I counter groups read 134,856 to 72,504, 84,866 to 91,992 and 70,178 to 82,480 single-event for the same pair, so frontend counts need single-event groups or callgrind. Records: `docs/src/dev/bench/dec-gap.md` "The R158 cache helper layout pricing (R158 lane X)" and `docs/src/dev/negative/decoding.md` "The cache helper cold-section layout (R158 lane X)".

## Next slice

1. Uniform length-4 lane SIMD kernel: one 16-byte input load expands to 32 output bytes through a nibble split and `pshufb` code-to-symbol lookup. After the landing the scalar flat lane still holds 68.9 percent of skewed.zst1.bulk and 46.7 percent of skewed.zst19.stream cycles, and the scalar byte-index form showed load ports bound a load-heavy rewrite. The encode side already runtime-gates AVX2 through `common::simd`; adding a decode-tier kernel needs the operator decision on a new SIMD path in the decoder.
2. Cache helper layout is refused: the cache path is 1.85M instructions per decode (0.17 percent of frame) and helpers hold 2.67 percent of L1I miss samples. Reopening needs a cache-path form removing at least 1 percent of `dll100.zst19.stream` cycles, which helper layout and lookup site volume cannot reach.

Artifacts: `/root/programs/fork/zstdx-targets/r158-x/` (`r158-x-cache-helper-layout.patch`, `zstdx-bench-{base,cand2,cand3,cand4}`, `base-cells/`, `ab8-cand3/`, `ab8-cand4/`, `ab2-ctrl-cand4/`, `perfstat2-*`, `p4-*`, `perf-l1i-*.data`, `cg-*.out`, `ab-skew` logs under `../r158-u/` for lane U: `zstdx-bench-{base,final,cand5}`, `ab-skew-final2/`, `ab-ctrl-core/`, `ab-ctrl-real/`, `ab-byteload-refusal/`, perf records and logs).

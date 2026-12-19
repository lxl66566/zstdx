---
id: decode-uniform-flat-lane-simd
description: "Uniform literal flat lane: unchecked pair cursor landed; AVX2 nibble kernel and cache-helper layout remain"
status: open
priority: 2
type: task
tags: [perf, decode, lever]
created_at: 2026-12-19T12:48:56.402843781Z
updated_at: 2026-12-19T12:55:12.230535665Z
---
## Current state

R158 lane U landed the unchecked pair cursor in `decode_flat_lane` (`crates/zstdx/src/decoding/literals_section_decoder.rs`). Uniform literals (`flat_len != 0`) decode through raw stream, pair-table and output pointers behind the lane geometry gate, dropping the per-lookup pair-table bounds check and the per-window slice range check. The pair table length belongs to `HuffmanTable::flat_pairs` (`1 << (2 * flat_len)` entries when `flat_len != 0`), checked under `debug_assert` and preserved by the cache snapshot.

Locked position-balanced `dec-st` A/B against base 9c013b6e (8 alternating pairs, 300 ms, `--parallel 1`) reads skewed.zst1 bulk +18.19 and stream +19.11 percent, skewed.zst19 bulk +14.42 and stream +16.53, skewed.zst3 bulk +4.31 and stream +5.24, and skewed.zst9 stream +0.30 percent. Forty control cells over json, text, random, zeros, jsonreal, textreal and dll100 stay inside -0.42 to +0.51 percent. Per decode on skewed.zst1 bulk the lane drops 23.70M to 2.73M branch instructions and 155.86M to 105.54M instructions. A scalar byte-index form was refused at -5.37 to -12.54 percent wall despite -21.9 percent instructions; the record is in `docs/src/dev/negative/decoding.md`.

## Next slice

1. Uniform length-4 lane SIMD kernel: one 16-byte input load expands to 32 output bytes through a nibble split and `pshufb` code-to-symbol lookup. After the landing the scalar flat lane still holds 68.9 percent of skewed.zst1.bulk and 46.7 percent of skewed.zst19.stream cycles, and the scalar byte-index form showed load ports bound a load-heavy rewrite. The encode side already runtime-gates AVX2 through `common::simd`; adding a decode-tier kernel needs the operator decision on a new SIMD path in the decoder.
2. Decode table cache helper code layout: `dll100.zst19.stream` still carries the R154 lane Q 0.8 to 1.1 percent frontend tax (84,449 l1-icache-load-misses and 9,455 itlb-load-misses over five decodes on HEAD); reopening remains an isolated codegen unit or cold-section placement for the cache helpers.

Artifacts: `/root/programs/fork/zstdx-targets/r158-u/` (`zstdx-bench-{base,final,cand5}`, `ab-skew-final2/`, `ab-ctrl-core/`, `ab-ctrl-real/`, `ab-byteload-refusal/`, perf records and logs).

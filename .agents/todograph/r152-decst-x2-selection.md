---
id: r152-decst-x2-selection
description: "R152 decode: remove the temporary 80% X2 pairing gate, matching libzstd's ratio cost model; dll100.zst1 bulk +2.28 and stream +2.04 percent"
status: done
priority: 2
type: task
tags: [perf, decode, lever]
created_at: 2026-12-16T11:20:00Z
updated_at: 2026-12-16T11:20:00Z
done_at: 2026-12-16T11:20:00Z
---
The R152 lane 20 re-measured single-thread decode after the R151 uniform-Huffman path. Every core cell leads; the only base deficits were jsonreal.zst1.stream at x1.010 (driver parity: 58.83M against 58.85M cycles and 192.9M against 193.1M instructions, so the matrix cell carries fixed overhead rather than a loop gap) and dll100.zst1 at x1.002 bulk and x1.012 stream.

The `dll100.zst1` stream attribution names the temporary 80% pairing gate in `build_x2_table`. Callgrind per decode puts our literal loops at 401.9M instructions (358.3M X1 Rust, 39.5M X2 asm, 4.1M finish) against libzstd's 355.1M (126.8M X1 asm, 222.0M X2 asm, 6.3M wrapper), and `perf record` puts them at 29.45 percent of cycles against 27.12. A census counts 1,146 compressed-literals sections; `select_x2_table` (libzstd's `HUF_selectDecoder` ratio model) picks X2 for 554 covering 29.4M literals, and the extra 80% gate rejected 381 of those, covering 23.8M of 44.9M literal bytes, while libzstd builds X2 for all 554.

The landed cut removes the gate in `build_x2_table` and its test reference, so `build_decoder_selected` fills X1 only when `use_x2` is false. Output is byte-identical. Instructions fall 1,397.0M to 1,382.7M per decode by callgrind (-1.0%) and 1.236B to 1.222B by `perf stat` (-1.1%). The locked position-balanced A/B, sixteen matrix invocations (eight per side), 250 ms cells, `--parallel 1`: dll100.zst1 bulk 1514.0 to 1548.5 MiB/s (+2.28 percent, x1.000 to 0.981) and stream 1447.5 to 1477.0 (+2.04, x1.014 to 0.996); every control cell is inside 1.2 percent, the largest being dll100.zst3.stream +1.13 and skewed.zst19.stream -0.98. Gates: fmt, debug/no-default/paranoid tests, parity default and forced scalar/bmi2 tiers 0 hard divergences, tierdiff 32 files 96 cells ALL OK, mtcheck corpus and big ALL OK, 128-round corrupt smoke on six frames.

Record: `docs/src/dev/bench/dec-gap.md` 'The R152 dll100.zst1 literal-loop selection cut'; `docs/src/dev/perf/decoding.md` Huffman literals; `docs/src/dev/pitfalls/decoding/blocks.md`. Binaries and logs under `/root/programs/fork/zstdx-targets/r152-decst/`. Remaining open decode deficit: jsonreal.zst1.stream x1.007, tracked by `jsonreal-stream-wrap-instantiation`.

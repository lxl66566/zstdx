---
id: r153-entropy-emit-fold
description: "R153 encode: BMI2 encode_sequences copy plus entropy table-build cuts; small json 1K/4K +3% wall, 4K -5% Ir, all gates byte-identical"
status: done
priority: 2
type: task
tags: [perf, encode, entropy, emit]
created_at: 2026-12-17T01:25:00Z
updated_at: 2026-12-17T01:25:00Z
done_at: 2026-12-17T01:25:00Z
---
The R153 lane 7 entropy and emit pass landed on base `93349bc7` worktree `r153-entropy-emit`. It combines a whole-function BMI2 copy of `encode_sequences` behind the per-block dispatch with structural table-build cuts: direct small-literal histogram below 4096 literals, inverse fixed-step permutation on the FSE state-table pass, unchecked proven bounds in the Huffman builder, and the folded Huffman suffix-sum and cursor seed pass.

Callgrind on the 4K json level-1 and text level-3 cells reads `encode_sequences` 17.1% fewer instructions and whole per-call instructions 5.2% and 5.0% lower. The locked five-round position-balanced matrix A/B over json, text, jsonreal, textreal and dll100 at levels 1, 3, 6 and 9 keeps every cell at or above 0.9925, with `textreal.l3` +1.5% raw and +2.9% x-scaled, `textreal.l1` +2.5%, `jsonreal.l9` +2.5% and `dll100.l1` +1.6%; pinned alternating `prof enc` loops read `json-1k` l1 +3.2% and `json-4k` l1 +3.0% (five of five positive), `text-1k` l1 +1.5% and `text-4k` l3 +0.6%. `perf stat` on 32 MiB textreal l3 reads instructions -4.1% at flat cycles.

Gates: bulk `dump --all-levels` (98 frames) and stream `dump --stream --all-levels` (392 frames) diff empty; the 120-cell ratio sweep reports identical sizes at +4.03% geo-mean; debug, release (644 tests) and paranoid (649 tests) suites pass; `cargo fmt` clean. Record: `docs/src/dev/perf/encoding.md` R153 entropy and emit instruction fold. Artifacts: `/root/programs/fork/zstdx-targets/r153-entropy/`.

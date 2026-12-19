---
id: r154-l-table-build-diet
description: R154 lane O landed the sequence and Huffman table-build diet combined with a description-keyed decode-table cache
status: done
priority: 3
type: task
tags: [perf, decode, entropy, wall]
created_at: 2026-12-17T07:07:08Z
updated_at: 2026-12-17T08:42:06.585147678Z
done_at: 2026-12-17T08:42:06.585147678Z
---
State: refused below the 2 percent wall bar. The byte-identical diet cuts jsonreal.zst1 stream/bulk Ir -4.05/-4.06 percent, textreal.zst3 -1.64/-1.63 and dll100.zst3 -2.31/-2.30 over five decodes, but the eight-invocation locked `dec-st` A/B moves jsonreal +1.88/+2.30, +2.13/+2.38 and +0.56/+1.89, dll100 +0.99/+2.37, textreal zst1 +1.67/+2.31, zst3 +1.09/+1.42 and zst9 +1.00/+1.46 percent bulk/stream. The sequence half replaces `build_packed_table`'s per-slot baseline arithmetic with a static per-log occurrence table and pre-packed code pairs (5.5 to 3.0 percent of frame Ir on jsonreal); the Huffman half fuses the bit-rank census into the bits fill and hoists the X2 span dispatch out of the symbol loops, 1.3M Ir per textreal decode.

Record: `docs/src/dev/negative/decoding.md` "The sequence and Huffman table-build diet (R154 lane L)". Artifacts: `/root/programs/fork/zstdx-targets/r154-l/r154-l-table-build-diet.patch`, `zstdx-bench-base`, `zstdx-bench-final`, `ab4/`, `ab3-tr/`, `perf-final.log`.

Reopen: a byte-identical per-decode form that cuts roughly another 2 percent of frame instructions on `textreal.zst3`/`zst9` or `dll100.zst3.bulk`, where the rebuild chain is 2.3 to 4 percent of the frame; candidates are the remaining pass-one spread (~3.9M Ir per jsonreal decode), a halved Huffman rebuild chain (~10M Ir per textreal decode), or a description-keyed table cache priced with exact-byte lifetime, cold-decode overhead and poison.

R154 lane O landed this diet combined with a description-keyed decode-table cache across frames against base `25baa6ca`: textreal.zst3 bulk +3.10 and stream +1.39, textreal.zst9 bulk +4.37 and stream +0.86, jsonreal zst1/3/9 bulks +9.78/+7.70/+4.93, dll100.zst3 bulk +1.49 and stream +0.56 percent, every real stream cell positive. Record: `docs/src/dev/bench/dec-gap.md` "The R154 description-keyed table cache and table-build diet" and `docs/src/dev/perf/decoding.md` "Entropy table cache". Artifacts: `/root/programs/fork/zstdx-targets/r154-o/r154-o-table-cache-and-diet.patch`, `zstdx-bench-final`, `ab5/`, `ab6/`, `ab-ctrl/`, `gate-*.log`.

---
id: r158-v-entropy-build-residue
description: "Shared entropy build residue: AA pricing refused the named table-build forms; landed fold wall stayed flat on 32 MiB l3"
status: done
priority: 2
type: task
tags: [perf, encode, entropy]
created_at: 2026-12-19T14:03:50.874681871Z
updated_at: 2026-12-19T15:20:20.374313595Z
done_at: 2026-12-19T15:20:20.374313595Z
---
## Current state

R158 lane AA re-profiled the constant literal table build after R158 lane V at `a6ad4bcf` on the 1 KiB/4 KiB cells and 32 MiB text l3, wall-timed the landed fold on `bulk/json/l3`, `bulk/text/l3` and `bulk/jsonreal/l3` (locked `lanes --compare-bin`, base `e0a509fe`, 8 s budget, at least 8 samples), and priced four byte-preserving forms. The fold read `bulk/json/l3` +0.15% unchanged (64 pairs), `bulk/text/l3` -0.68% inconclusive (cap, 48 pairs) and `bulk/jsonreal/l3` -1.11% inconclusive (cap, 112 pairs). The literal table group is 7.3 to 8.1 percent of 1 KiB/4 KiB per-call instructions and about 0.82 percent of a 32 MiB text l3 frame; `literal_reuse_decision` and `desc_length_floor` hold under 10K instructions across 21 calls there.

Four priced forms were refused: live-symbol scatter in `build_from_weights_slice` (-427/-350/-419/-740 per call), `build_tree` selection with unchecked `set_max_height` loops and aligned `NodeElt` (-110/-332/-278/-427 in `build_lengths_weights_into`), const-log 5/6 weight FSE table builds and a log-6 weight body (-64/-65/-63/-66, log 6 unused on core cells), and a sparse rank-bitset `huf_sort` (regressed 1 KiB json +136 and text +17). The combined candidate cut only 1.04/0.80/0.46/0.51 percent of per-call instructions on json 1 KiB l1, text 1 KiB l1, json 4 KiB l1 and text 4 KiB l3, below the lane V wall conversion bar; no candidate was wall-timed or dump-gated and the tree was reverted. Numbers: `docs/src/dev/perf/encoding.md`, section `Shared entropy build residue pricing (R158 lane AA)`, and `docs/src/dev/negative/entropy.md`, subsection `Shared entropy build residue forms (R158 lane AA)`. Artifacts under `/root/programs/fork/zstdx-targets/r158-aa/`.

## Next slice

Reopen only for a form that removes several thousand instructions per 1 KiB call or a broad lever outside the literal table build; the named `build_tree`, `build_from_weights_slice`, log-6 body and fresh/previous decision forms are priced and refused.

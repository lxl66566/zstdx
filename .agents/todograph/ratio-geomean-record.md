---
id: ratio-geomean-record
description: "The ratio sweep's geo-mean is corpus-keyed: +4.02% at a generated corpus against the recorded +9.45%, which came from a stale bench/corpus/text.raw"
status: done
priority: 2
type: task
tags: [bench, measurement]
created_at: 2026-12-08T00:00:00Z
updated_at: 2026-12-08T19:20:00Z
---
Item: ratio geo-mean record.

The R133 gate reproduced the base's 120 ratio cells byte for byte and printed a +4.02 percent geo-mean (per mode bulk-st +2.23, bulk-mt +5.84, stream-st +2.20, stream-mt +5.85) where the 2026-11-30 and 2026-12-07 passes recorded +9.51 and +9.45 percent. Both sweeps are internally consistent: each total equals the geo-mean of its four per-mode groups, and the per-shape groups reproduce json +7.05, skewed +2.78 and zeros +2.06 exactly, so the aggregation and the filters are not at fault.

State: done, resolved as a corpus mismatch. `bench/gen_corpus.sh` writes each shape only when it is missing, so the recorded passes measured a persistent `bench/corpus/text.raw` predating the current source tree, and that copy's repeat period sits under libzstd's fast-tier window: text.fastest.bulk-st reads 108,509 B for us and 108,613 B for libzstd there, against 9,331,386 and 9,550,721 B at a corpus generated from this tree. The text shape's geo-mean reads +39.84 percent there and +8.42 percent here, which carries the 120-cell total from +9.45 to +4.02. Regenerating the corpus at f81b654d reads the same +8.41 for the shape, so no recorded tree reproduces the +9.45 sweep; the recorded per-cell rows remain the passes' own and no byte moved.

The record quotes the reproducible +4.02 percent over the same 120 cells, two runs in one session read byte-identical rows, and `zstdx-bench ratio` prints each shape's raw length and one corpus fingerprint in its header, so a geo-mean quote carries its corpus. A cross-round ratio reading diffs the per-cell rows at one corpus rather than comparing geo-means across corpora.

Evidence: `docs/src/dev/bench/matrix.md`, `docs/src/dev/bench/snapshot.md`, `docs/src/dev/bench/methodology.md`, `docs/src/dev/research.md` (R133 gate), `crates/zstdx-bench/src/cmd/ratio.rs`.

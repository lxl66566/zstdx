---
id: best-tree-domain-head-blind-spot
description: The Best rows' landed head statistic cannot separate prose from record repetition, so a sparse head with real multi-megabyte twins loses its far class
status: open
priority: 2
type: task
tags: [encode, matchers, tree-rows]
created_at: 2026-12-08T11:21:27.99471339Z
updated_at: 2026-12-08T11:21:27.99471339Z
---
R134 lane 1 landed the Best rows' per-frame tree-domain rule on a bounded head statistic (`bt_domain_class`'s 8-byte-key scan over the first 128 KiB, two common-length bars), and the rule carries one measured blind spot.

The statistic reads the head's repeat density at a 32-byte common length, which separates the jsonreal class (5.6 to 18.5 percent of samples over three regions) from textreal (0.34 to 0.54) by an order of magnitude, but it cannot separate `text` (0.83 to 0.88) from `textreal` (0.34): text's repeats are one 512 KiB period that the head sees as tiny-distance twins, textreal's are prose-length and sparse over many distances. The ordering is the wrong way round for a monotone bar, so any verdict that arms text also arms textreal, and the operator took that pair as one decision (2.94 textreal density points for 1.54x/1.80x/2.02x wall at rows 13/14/15).

The residue is the shape that pair hides: a frame whose head is sparse but whose body repeats in multi-megabyte blocks (duplicated payload regions, a tar of identical members) is armed to 4 MiB and loses the far class it could have served. The measured corpus carries no such shape, and the loss is bounded by the cell's own far class, which the frontier prices at 2.94 to 9.93 points on the two real cells.

The reopen condition is a bounded statistic that reads twin length and distance together without a per-byte pass over the frame: a sampled band probe whose lattice survives misalignment (a rolling fingerprint over a fixed 64-byte tile, or a sparse index over the frame's first 16 MiB built during the size screen), or a head-level declaration that separates prose-length from record-length repetition. R134 priced the four predictor families and the candidates that must be re-derived from scratch (a two-pass domain probe is null by construction, the far band's 8-byte-key population is inverted against the ratio effect, and the twin-length-weighted band needs a per-byte gear hash over 16 MiB) in docs/src/dev/negative/matchers.md ('The Best tier's tree-domain predictor candidates'), with the landed rule in docs/src/dev/perf/matchers.md ('The Best tier's tree domain as a per-frame decision').
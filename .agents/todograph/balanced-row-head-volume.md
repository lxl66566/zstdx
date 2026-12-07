---
id: balanced-row-head-volume
description: "The balanced cells' instruction residue is the RowHead cold-start head, not the row matcher"
status: open
priority: 2
type: task
tags: [encode, matchers, balanced]
created_at: 2026-12-07T18:10:00.000000000Z
updated_at: 2026-12-07T18:10:00.000000000Z
---
The R131 lane N per-symbol split of 8 MiB `bench/corpus/jsonreal.raw` and `textreal.raw` slices at level 9 (libzstd 1.6.0 from the `zstd-sys` 2.2.0 sources, events pinned by throwaway counter builds on both sides) puts the row matcher at or below C's per-event cost: 392 against 534 Ir per search and 50 against 88 per verified candidate on jsonreal, 439 against 503 and 44 against 56 on textreal, at 0.5-0.8x its searches, with the entropy side also cheaper. The whole-encode excess is the `BalancedStore::RowHead` cold-start head, 184.3M Ir on jsonreal (24.7% of the encode) and 417.5M on textreal (18.6%), which libzstd does not run at all. The head is the class verdict's ratio buyer (+2.5% textreal size without it), so the item is not "remove the head" but "price the head per byte and per emitted byte against the row's own scan".

The lane landed only the candidate buffer's per-search zeroing (-0.68% and -0.87% whole-encode Ir, wall flat) and falsified the rest of the row-body candidates, so the reopening condition is a head-side accounting: the head parses the first 1.125 MiB through the DUBT tree at 156 and 354 Ir per byte on jsonreal and textreal against the row's 59, and the catch-up fill it hands over costs the same 26.0M on both shapes. A candidate has to show which share of that is the tree's search depth, the S4 ladder's fill, or the handoff, on the same counter build so the events stay pinned. The tables are in docs/src/dev/perf/matchers.md and the falsified row-body shapes in docs/src/dev/negative/matchers.md.

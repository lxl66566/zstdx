---
id: r150-dfast-real-cell-decomposition
description: The dfast row's four real cells are the only encode cells with neither a decomposition nor an item; 0.024 s per 32 MiB, unpriced
status: open
priority: 3
type: task
tags: [perf, encode, matchers, fast-row]
created_at: 2026-12-15T03:45:15.001833259Z
updated_at: 2026-12-15T03:45:15.001833259Z
---
The dfast row's real cells have no attribution. Every real-axis decomposition on record is level 1, 9 or 13: the balanced row's per-symbol split, the Fastest prose spine, the Best tier's descent and the level-9 row search. Level 3 reads `jsonreal` x1.149 at 750 MiB/s, `textreal` x1.083 at 242, `json` x1.048 at 446 and `text` x1.036 at 330 in the R146 census, 6.4, 11.0, 3.4 and 3.5 ms per 32 MiB by the census's own `(x-1)*32/ours` formula, and the dfast row's own decoded geometry (H17/H18 dual table at W21) has no measured per-event ledger against libzstd's dfast.

## Next slice

One callgrind session on the R141 lane C method: whole-program `--tool=callgrind` over the full 32 MiB `jsonreal` and `textreal` payloads at level 3, with the reference built from the same session, the scan body split by inline symbol and the event counts (probes, extends, emits, covered inserts) counted on both sides. The split names a term or closes the row as floor. The Fastest row's method applies unchanged, including its own register-famine caveat.

## Expected gain

Unpriced until the split; the ceiling is the four cells' 0.016 s per 32 MiB. The R146 census ranks them below its top ten, so this is the smallest of the round's unowned encode rows.

## Blocker

No attribution exists, so no mechanism can be priced. The row is libzstd's `ZSTD_dfast` class at the same W21 window with a wider hash log, so the per-event comparison is the same shape as the Fastest row's, whose answer was that the reference's per-position price is matched and the excess is the Rust-core arithmetic and the covered fill libzstd has no counterpart for. The same answer here would close the row as floor.

## Evidence

- docs/src/dev/perf/matchers.md `### The R146 encode-speed census`
- docs/src/dev/negative/matchers.md `### The level-1 real-shape candidates at cell scale (R133)` (the method)

---
id: r143-grid-fill-access-floor
description: "R143: the l9 chain grid fill is at its two-store floor; its whole table interaction is under a third of the span"
status: open
priority: 3
type: task
tags: [encoder, mt-stream, perf]
created_at: 2026-12-13T17:03:31.657280894Z
updated_at: 2026-12-13T17:03:31.657280894Z
---
The fill writes 1,398,101 head read-modify-writes (one line touch, the load is covered by the store's write-allocate) plus 1,398,101 link stores per job at l9 w16. Measured in the cell: both tables masked to one line each reads -19 to -30 percent of the grid_fill span, the head line set cut 8x and 64x reads flat and leaves perf's cache misses at 907.5M/981.8M against 936.9M/947.0M. The whole table interaction is 8.1 ms of a 27 ms span, 1.4 percent of the wall at the 0.7 follow.

Reopen on a byte-identical form that writes fewer than two u32 stores per grid position, or on a grid geometry change (PREFILL_STRIDE or the chain reach), which moves bytes. The staged line-ordered sort stays priced in docs/src/dev/negative/mt-stream.md: 11 MiB per worker, three passes, no span to claim.

Record: docs/src/dev/perf/mt-stream.md, the l9 field cell's grid fill access bill (R143).
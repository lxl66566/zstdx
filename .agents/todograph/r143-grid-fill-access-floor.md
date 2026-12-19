---
id: r143-grid-fill-access-floor
description: "R143: the l9 chain grid fill is at its two-store floor; its whole table interaction is under a third of the span"
status: done
priority: 3
type: task
tags: [encoder, mt-stream, perf]
created_at: 2026-12-13T17:03:31.657280894Z
updated_at: 2026-12-19T05:57:34.471043077Z
done_at: 2026-12-19T05:57:34.471043077Z
---
The fill writes 1,398,101 head read-modify-writes (one line touch, the load is covered by the store's write-allocate) plus 1,398,101 link stores per job at l9 w16. Measured in the cell: both tables masked to one line each reads -19 to -30 percent of the grid_fill span, the head line set cut 8x and 64x reads flat and leaves perf's cache misses at 907.5M/981.8M against 936.9M/947.0M. The whole table interaction is 8.1 ms of a 27 ms span, 1.4 percent of the wall at the 0.7 follow.

Reopen on a byte-identical form that writes fewer than two u32 stores per grid position, or on a grid geometry change (PREFILL_STRIDE or the chain reach), which moves bytes. The staged line-ordered sort stays priced in docs/src/dev/negative/mt-stream.md: 11 MiB per worker, three passes, no span to claim.

Record: docs/src/dev/perf/mt-stream.md, the l9 field cell's grid fill access bill (R143).
R143 priced the write-combining link store (`_mm_stream_si32` on the fill's link store, fence per fill): the span medians 24.1 ms per fill at w16 against 22.9 and 12.6 against 11.6 at w8, +9.8 and +11.2 percent on six paired rounds a side, wall flat. A 64-byte link line's 16 slots are named by positions a megabyte apart (a slot `s` is named by `s + k*2^20`, and `2^20` is 1 mod 3, so a third of the slots take two stores), so the line's writes arrive in three or four bursts and a streaming store pays one masked DRAM write per burst where the temporal store pays one fetch plus one writeback. The fetch it deletes is the job's own next read of the line: the fill spans exactly the candidate window the first searches open on. Reopen on a link geometry that names each line once, or on a store that fills a whole line from registers.R144 priced the store that fills a whole line from registers: the line-major twin stages every link value, then writes each 64-byte line with one store. The field cell's grid fill span reads 304.36 against the stock scatter's 285.31, and the feed cells are flat (dll100 feed-mt16 235.5 against 233.5, mixed feed-mt16 730.0 against 735.0). The stage buffer's extra pass prices above the write-allocate it saves, and the 4 MiB grid does not fit in cache. Forms and binaries in zstdx-targets/r144-grid/, record in docs/src/dev/negative/mt-stream.md, 'The chain grid fill line-major transpose reaches each line once and loses (R144)'.

R156 lane O re-measured the row-family shared grid fill on base `6f7dd8c2`: the 28 MiB union is 7.34M stride-4 inserts at 12.30 to 14.32 ms, about 1.7 ns per insert, against six snapshot copies at 1.31 to 2.22 ms. The row fill writes one head byte and one packed u32 entry per position, the same two-store floor class as the chain grid fill, and the named working-set and parallel forms are priced in `docs/src/dev/negative/mt-stream.md`, R156 lane O. Reopen unchanged: a form that writes fewer than two stores per position or divides the stores without a whole-span pass or staged buckets; records in `docs/src/dev/perf/mt-stream.md`, R156 lane O.

Closed 2026-12-19 R157 lane D docs audit: chain and row grid fills sit at their two-store floor with line-major and streaming forms refused.
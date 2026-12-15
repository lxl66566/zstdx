---
id: far-screen-twin-scan-cost
description: The head's twin-density scan charged jsonreal and dll32 fast cells 2.5-2.7 percent wall; the lag-keyed bar and the coarser grid closed it
status: done
priority: 2
type: task
tags: [perf, encode, ldm]
created_at: 2026-12-11T11:07:03.183786272Z
updated_at: 2026-12-11T14:10:00Z
done_at: 2026-12-11T14:10:00.000000000Z
---
The R137 far-screen landing keys the capture on the frame head content-aligned twin density, and its paying side is textreal 2.06x on the fastest stream cell. The gate ABBA against the base binary reads jsonreal.fastest bulk-st x1.217 to 1.247 (+2.5 percent) and dll32.fastest x0.635 to 0.652 (+2.7), with jsonreal stream-st +1.2 and its mt4 +0.9 inside the spread.

Closed 2026-12-11 (R138), in the same landing as `r137-capture-twin-distance-key`. The attribution is the walked span alone: per frame the pass costs the sample walk at 1.6 GiB/s plus one table probe per trigger, and the R137 bar sat high enough on a 1-in-64 trigger grid to put dll32's accept at 3.55 MiB and jsonreal's at 0.93 MiB of the 4 MiB sample (2.31 and 0.69 ms, against 0.92 and 0.05 at the pre-R137 256 bar).

The landed form coarsens the trigger grid to 1 in 256 bytes and scales the bar with it (`TRIGGER_MASK` top 8 bits, `TWIN_ACCEPT` 512, the same density class: textreal 277, dll100 3,627, jsonreal 5,317 twins), then walks the sample's 1 MiB opening first and the rest from both ends inward (`WALK_CHUNK`, `twin_chunk`). A twin needs both of its copies, so every chunk is primed with the 64 bytes below it and the count is the straight walk's; only the exit moves. The lag boundary and the bar are re-derived on that grid: jsonreal fills at 0.52 MiB inside the boundary, dll32 at 3.86 MiB past it.

Against the base binary (`64007fef`, core-pinned, `perf stat` over ten `prof enc 1` iterations): dll32.fastest bulk-st reads 1.3 percent fewer instructions and 2.3 percent fewer cycles, jsonreal 1.2 percent more instructions but 1.7 percent fewer cycles, and the no-hint textreal cell reads 1.98x the base's wall (1,417 against 716 MiB/s). The same form demotes jsonreal, so its walk is paid for by 3.04x the open stream-mt wall at level 1 (see `r137-capture-twin-distance-key`).

Two cheaper forms were measured and refused. Folding the fingerprint into the gear state the walk already carries (58 bits at a trigger instead of a 64-byte window read) saves 5 percent of the scan, because the table probe and not the window read is the cost. Direct-mapped insert in place of the linear probe saves 11 percent and loses duplicates that a later collision evicts, and shrinking the table changes nothing.

Residual trade: the prose margin over textreal's head is 1.85x instead of 4.7x, and the accept span of a mid-density class grows with the bar it must clear.

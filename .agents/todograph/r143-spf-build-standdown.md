---
id: r143-spf-build-standdown
description: "The finish tail's shared prefix fill is stood down: reopen it on a faster build scan"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, lever]
created_at: 2026-12-13T17:27:59.161148788Z
updated_at: 2026-12-13T18:46:13.30994379Z
---
The finish tail's shared prefix fill is stood down: reopen it on a faster build scan.

R143 re-priced the build's scan and cut it to the LDM half (the grid fill and the per-snapshot table clones are gone; snapshots are `LdmPrefixSnapshot`s and adopters run their stock table half, byte-identical). The build reads 77.8 ms at w8 and 140.6 at w16 against 133 ms before on a quieter box, with 30.9/30.4 ms of LDM ingest and 47/110 ms of snapshot publish. The latched wall A/B still reads `dll100 l9 w8` 576.0 against 489.8 ms and `w16` 592.7 against 483.8, and the read-pump cells are parity, so the gate stays down.

The field cell's six mid-stream tail jobs keep their stock strips and set the makespan, so the reopen needs the build to serve mid-stream strips too (a byte-affecting bucket-phase adoption, the operator's call), and the publish's per-snapshot hugepage mapping (0.77-0.9 GB/s) needs a single snapshot arena or a recycled publish buffer. The LDM gear walk's single lane needs a staged whole-prefix scan if the segmented form stays. See docs/src/dev/negative/mt-stream.md, 'The finish-tail shared prefix fill came out behind the stock fills (R143)'.
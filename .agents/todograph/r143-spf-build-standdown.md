---
id: r143-spf-build-standdown
description: "The finish tail's shared prefix fill is stood down: reopen it on a faster build scan"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, lever]
created_at: 2026-12-13T17:27:59.161148788Z
updated_at: 2026-12-14T09:30:18.462780488Z
---
The finish tail's shared prefix fill is stood down: reopen it on a faster build scan.

R143 re-priced the build's scan and cut it to the LDM half (the grid fill and the per-snapshot table clones are gone; snapshots are `LdmPrefixSnapshot`s and adopters run their stock table half, byte-identical). The build reads 77.8 ms at w8 and 140.6 at w16 against 133 ms before on a quieter box, with 30.9/30.4 ms of LDM ingest and 47/110 ms of snapshot publish. The latched wall A/B still reads `dll100 l9 w8` 576.0 against 489.8 ms and `w16` 592.7 against 483.8, and the read-pump cells are parity, so the gate stays down.

The field cell's six mid-stream tail jobs keep their stock strips and set the makespan, so the reopen needs the build to serve mid-stream strips too (a byte-affecting bucket-phase adoption, the operator's call), and the publish's per-snapshot hugepage mapping (0.77-0.9 GB/s) needs a single snapshot arena or a recycled publish buffer. The LDM gear walk's single lane needs a staged whole-prefix scan if the segmented form stays. See docs/src/dev/negative/mt-stream.md, 'The finish-tail shared prefix fill came out behind the stock fills (R143)'.

R144 pooled the publish: snapshot tables recycle through a process-wide pool keyed by length (`snapshot_pool` in `ldm.rs`), so the publish reads 47 to 3.2 ms at w8 and 110 to 7.0 at w16 and the LDM ingest's 30.9/30.4 ms is the build's whole residue. The pool still loses the cells that publish most: `dll100 l9 mt16` 198.5 to 204.0 and `dll400 l9 mt16` 336.5 to 345.5 over six rounds a side, because a snapshot's mapping is already warm where the pool adds a mutex and a clone. It stays out of the tree; the patch is `zstdx-targets/r144-publish-snapshot-pool.patch`. See docs/src/dev/negative/mt-stream.md, 'The pooled publication buffer pays on its own pass and loses the cell (R144)'.

The gate still reads no: `dll100 l9` measures 596 to 600 ms engaged against the stand-down's 483.8 at w16, because six mid-stream tail jobs keep their stock 64 MiB strips and set the makespan. Reopen needs the one-lane segmented LDM ingest replaced by the staged whole-prefix scan, and adoption for mid-stream strips (byte-affecting, the R130 bucket-phase class, operator's call).
R146 decomposed the build's serial LDM ingest. It is 78 percent the gear scan's dependent `lea` chain (1.5 cycles per byte, 0.47-0.50 ms per MiB) and 11 percent its 3.2 ns table stores; the lane count is the free resource (the same box's three-lane stock fills read 0.25-0.28 ms per MiB). The R143 staged three-lane scan prices at 16-18 ms against 30 and buys 8-10 ms of wall at the 0.7 follow, while the latched A/B reads `dll100 l9 w16` 602.2 against 511.8 ms and w8 591.9 against 539.4, so the residue stays 80 and 44 ms after the best byte-identical form and the field cell still needs the byte-affecting mid-stream adoption. The publish is not zero in this tree: the fresh hugepage mappings read 7.4-13 ms in a warm process and 30-44.5 on a 4 KiB-page fallback, so the ingest is 73 percent of the median build span. No code lands; the R146 decomposition is in docs/src/dev/perf/mt-stream.md, the refuse in docs/src/dev/negative/mt-stream.md.
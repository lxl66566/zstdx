---
id: r154-p-dict-table-restore-floor
description: "The dictionary restore still copies the search tables per call: level 3's Dfast tables are 768 KiB of a 22.4 us call; needs a dual match state"
status: open
priority: 3
type: task
tags: [perf, encode, dict]
created_at: 2026-12-17T09:20:28.170216136Z
updated_at: 2026-12-17T09:20:28.170216136Z
---
The dictionary restore no longer copies the window content or the gate probe table, and the small-src BtLazy rows reuse a cached dictionary prefix fill. The search tables themselves are still copied per frame: level 3's Dfast head and short tables are 768 KiB and read 11.6 of the 22.4 microseconds of the 4 KiB dictionary call in `HeadTables::restore`, level 1's fast head table is 128 KiB, and the opt rows restore 0.5 to 1 MiB of filled tree tables.

Reopen: a dual match state where `EncDictionary` owns the read-only dictionary tables and the frame searches its own payload tables beside them, libzstd's CDict attach model, which removes the per-frame table copy without changing a frame byte. The seed-image design was built as CDict digesting without that attach model.

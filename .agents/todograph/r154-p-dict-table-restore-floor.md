---
id: r154-p-dict-table-restore-floor
description: Fast/dfast dictionary tables attach read-only since R155; chain/row/BtLazy/opt table copies remain
status: open
priority: 3
type: task
tags: [perf, encode, dict]
created_at: 2026-12-17T09:20:28.170216136Z
updated_at: 2026-12-17T17:11:24.564933508Z
---
The dictionary restore no longer copies the window content or the gate probe table, and the small-src BtLazy rows reuse a cached dictionary prefix fill. The search tables themselves are still copied per frame: level 3's Dfast head and short tables are 768 KiB and read 11.6 of the 22.4 microseconds of the 4 KiB dictionary call in `HeadTables::restore`, level 1's fast head table is 128 KiB, and the opt rows restore 0.5 to 1 MiB of filled tree tables.

Reopen: a dual match state where `EncDictionary` owns the read-only dictionary tables and the frame searches its own payload tables beside them, libzstd's CDict attach model, which removes the per-frame table copy without changing a frame byte. The seed-image design was built as CDict digesting without that attach model.

R155 lane E landed the fast/dfast attach: the seed image owns the dictionary-filled table as a read-only Arc (DictMatchTables) and the frame searches its payload table beside it with a per-frame generation tag (payload_tag); restore advances the tag instead of copying. Attached on fast payload <= 8 KiB and dfast dict-row payload <= 32 KiB under a 16 MiB span; plain reset materializes the exact single-tree residue. Measured 4 KiB json over the 110 KiB dict: L1 10.00 -> 8.78 us (-12%), L3 22.00 -> 8.48 us (-61%); levels 9/13/15/19 flat; 64 KiB payload flat. Remaining: chain (256 KiB H15/C15 copy at levels 4-8, calls 120-624 us), BtLazy skip-shape cached DUBT fill copy (~90 us call), opt tree tables 0.5-1 MiB (~1-2% of 630-670 us calls), row family, unpledged streaming (span unknown), and MT job zero (fresh reset, no seed cache). Reopen on a byte-neutral chain/row or tree merge proof or a copy-bound dict call in those rows. Record: docs/src/dev/perf/encoding.md "Dictionary match-table attach for fast and dfast (R155)"; artifacts /root/programs/fork/zstdx-targets/r155-e/.

R155 lane J priced the remaining rows. A chain dual-state attach was implemented and verified byte-identical (C15 link-slot shadowing plus a +1 link-cell bias; patch archived at /root/programs/fork/zstdx-targets/r155-j/chain-attach-refused.patch), but pinned-core 16 A/B on 4 KiB json over the 110 KiB dict regressed L4 (130.3 -> 141.3 us, +8.8%), L5 (+11.1%), L6 (+13.3%), L7 (+12.9%) and L8 (623.5 -> 691.1 us, +11.2%); the branchless both-loads variant regressed +21 to +25%. `perf record` puts the 256 KiB restore copy at 3.3% of L4 cycles and 0.8% of L8 cycles, so chain attach is refused on price. Base copy decomposition: L9 18.1% of cycles (1 MiB cached DUBT fill, ~17 us of the 92.8 us call), L13 2.4% and L19 3.6% of the 630 to 654 us opt calls. Tree and row attaches are refused on the candidate-order obstruction: payload insertion mutates shared DUBT/opt child links and ring slots or advances per-row cycling heads and slot eviction, so a frozen dictionary overlay cannot preserve single-tree candidate order without replaying those mutations. Reopen conditions are recorded in docs/src/dev/negative/dict.md and docs/src/dev/perf/encoding.md; artifacts under /root/programs/fork/zstdx-targets/r155-j/.

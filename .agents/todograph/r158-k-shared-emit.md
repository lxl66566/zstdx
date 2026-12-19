---
id: r158-k-shared-emit
description: "Shared emit writer: small-block combined arena, row-pointer state steps, byte-code histograms and Huffman max-length rounds"
status: done
priority: 2
type: task
tags: [perf, encode, entropy, emit]
created_at: 2026-12-19T10:08:28.657469951Z
updated_at: 2026-12-19T19:10:00Z
done_at: 2026-12-19T19:10:00Z
---
Landed on base fbc759db: the combined arena writer copies 64-code transition spans and state-table prefixes with per-code row pointers, drops `COMBINED_MIN_SEQ` to 64 with a wide per-sequence split path, reads SeqWord code bytes through const-asserted offsets, and the Huffman packed writer selects its container round from the table log with a branchless flush. `bulk/json/l3` -8.59%, `bulk/text/l3` -4.04% and `bulk/textreal/l3` -3.11% wall; debug 718, release 713, no-default 370, paranoid 718 tests pass; 98-frame bulk and 392-frame stream dumps byte-identical. Record: docs/src/dev/perf/encoding.md "Shared sequence and literal emit cuts (R158 lane K)".
---
id: prefix-key-three-consumers-refused
description: "A cross-consumer prefix key is refused: no shared per-position bytes exist, the row cannot carry it, and the sort's copy is as cold as its original."
status: open
priority: 3
type: decision
tags: [perf, matcher]
created_at: 2026-12-14T11:58:54.441934333Z
updated_at: 2026-12-14T11:58:54.441934333Z
---
R146-keycache record (docs/src/dev/negative/matchers.md, 'One prefix key for the row, the sort and the search (R146)').

(a) The tier holds no per-position window bytes: the DUBT ring's 8 B per position are links and the row's 4 B entry is 8 hash-tag bits plus a 24-bit biased position; the tag is a hash prefix and answers equality only, never the order a sort needs.
(b) The row cannot read a byte key: its entries are not position-addressable, and an 8-byte entry is the two-line row the R146 level-6 record refused.
(c) The sort's key is the refused R146 prefix-key form, now from the consumer side: co-located it doubles the Dense ring 32 to 64 MiB per finder (512 MiB at eight workers) and costs +67 percent of the fill's store volume; a table of its own costs the same and adds a demand per compare. Measured read ages on `dll100` L13: 49 percent of reads past L1d, 9 percent past L2, at the coldness of the window line they would replace. Benefit bounded at 88.4 percent of calls but 4.7 percent of bytes.
(d) The MT term the key was aimed at is the 1-8 MiB candidate-age bucket (8.55x the bytes, flat call counts), which no fixed width reaches.

Reopen: a key that costs no ring bytes beyond the existing 8 per position, or an operator-authorized entry width with a measured frontier point.
---
id: best-tree-ring-six-byte-pair
description: 24-bit ring-local link pair fits 6 B for the current <=2^23 domains, cutting the ring 32 to 24 MiB byte-identically
status: open
priority: 2
type: task
tags: [perf, encode, matchers, tree-rows]
created_at: 2026-12-18T08:03:07.984803989Z
updated_at: 2026-12-18T08:03:07.984803989Z
---
R156 lane E closed the compare-volume class's dll wall by narrowing its tree domain to 2 MiB (`BtDomain::DenseCompare`, record in docs/src/dev/perf/matchers.md). The byte-identical footprint route remains unbuilt.

The re-encoding: the DUBT ring stores two u32 slots per position, but only the low `bt_log` bits of each slot name the ring position; a live candidate is within one ring period of its owner, so a slot can store the ring index plus an explicit null code (`0`) and, in slot 1, an explicit unsorted mark. For every current class `bt_log` is at most 23 (Far 23, Dense 22, DenseCompare 21, Near 12, the small-src and row-9 rows lower), so each slot needs at most 23 position bits + null + unsorted = 24 bits: 48 bits, or 6 bytes per position, with 3 spare bits. The R133 49-bit floor was derived at the retired 2^24 domain and does not bind after R135's 8 MiB knee and this landing. A 6-byte pair takes the DenseCompare ring from 16 to 12 MiB and the Dense ring from 32 to 24 MiB at the same candidate set and bytes; the ring read is the dominant miss term (16.5 percent of stream-mt8 cycles at the 8-byte layout).

The work: encode each link relative to its owning ring index in `fill_range`, the chain walk and both descents, reconstruct the candidate index from the parent plus the masked ring difference, re-derive the sentinel proofs (null code 0, unsorted 0xFF_FFFF), and handle the unaligned 6-byte pair load (one in eleven straddles a 64-byte line). Measure first on `dll100` stream-mt8 and `textreal` bulk-st since the decode arithmetic lands on the dependent step chain; if the ring-byte cut converts, it also halves the difference the 2 MiB domain bought without moving any byte.

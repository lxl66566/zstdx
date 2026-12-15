---
id: fastest-emit-tail-branch
description: "The Fastest row's emit tail: the ll==0 branch is a 50/50 test worth 2.3 percent of textreal and 1.2 of jsonreal"
status: open
priority: 3
type: task
tags: [perf, encode, matcher, fastest]
created_at: 2026-12-10T09:32:35.510270301Z
updated_at: 2026-12-10T09:32:35.510270301Z
---
Item: the Fastest row's emit tail, `ll == 0`.

State: open. Priced by R135 lane A's branch attribution; kept out of the accept-bar fold landing because it is below the round's 3 percent bar on its own.

Mechanism: `push_seq_packed`'s empty-literal-run test is a ~50/50 branch. Callgrind on 32 MiB level-1 bulk single-thread reads it at 921,693 mispredicts of textreal's 12.20M (7.55 percent, ~2.3 percent of the cell at 17 cycles per miss) and 149,827 of jsonreal's 3.69M (4.07 percent, ~1.2 percent), with the `lits.len() <= 8` test behind it another 426,487 and 79,790.

Form: store the anchor's 8-byte word unconditionally inside the block's established overrun reserve and publish `end + min(ll, 8)`, then continue with the rare `ll > 8` path. Byte-identical by construction; an empty run publishes no advance, so the overrun is overwritten by the next sequence or cut off at the block end. The open question is whether the added load of the anchor word on empty runs (+1 load per rep sequence) converts into wall at textreal's shape, where half the sequences are rep chains.

Landing needs the dump ladders, the locked A/B and the emit-path regression tests.

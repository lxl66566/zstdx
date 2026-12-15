---
id: pledged-stream-reach-band-wall
description: The per-start reach-band prefix buys 0.31-0.58 percent bytes for 11-34 percent wall on the pledged stream
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-11T14:03:33.832685385Z
updated_at: 2026-12-11T14:03:33.832685385Z
---
The R138 pledged reach-band form (`r138-d`, `d341981e`, unmerged) drops the union entries above each adopting job start: jsonreal -0.58 percent and textreal -0.31 against their bulk twins, at jsonreal w4 478 to 424 MiB/s and w8 647 to 429, textreal w4 159 to 146 and w8 216 to 182. The cost is the caller-thread fill plus one table clone per publish.

Reopen condition: a publish that costs no clone per adopting job, or dropping the union phantom entries inside the existing bulk build rather than by a second per-start fill. The bar is half a percent of bytes without the wall leaving the spread.
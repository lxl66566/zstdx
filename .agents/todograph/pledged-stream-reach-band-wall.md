---
id: pledged-stream-reach-band-wall
description: The pledged reach band buys 0.3-0.65 percent bytes for 10-30 percent wall; the serial prefix fill is the wall
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-11T14:03:33.832685385Z
updated_at: 2026-12-11T15:26:20.463251204Z
---
The R138 pledged reach-band form (`r138-d`, `d341981e`, unmerged) drops the union entries above each adopting job start: jsonreal -0.58 percent and textreal -0.31 against their bulk twins. The R138-g form (`r138-g-form`, `5b405ec2`) takes the reopen's no-second-fill half: the per-start publish already ends at the job's start, so the adopter drops its stock-strip replay and reads jsonreal 2,835,507 and textreal 10,411,288 B, 0.65 and 0.30 percent under the twins.

The wall is the fill, not the publish. The pump's band work prices at 25 ms of grid fill and 6 to 7 ms of publish clones per 32 MiB frame against a 51 to 67 ms main wall, and the no-replay form reads 411 against 496 MiB/s on jsonreal w4 and 453 against 646 at w8. A publish that cost nothing would leave 444 and 502 by that price, so the reopen condition as written is falsified.

Reopen condition: the prefix fill off the adopters' critical path, either a threaded pump fill the adopters read as it advances, or a far band a job's stock strip does not have to wait for. The bar stays half a percent of bytes without the wall leaving the spread.
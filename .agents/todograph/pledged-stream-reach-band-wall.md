---
id: pledged-stream-reach-band-wall
description: "R152 refused the pledged reach-band stream port on its wall: 0.3-0.65 percent bytes for 10-30 percent wall"
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-11T14:03:33.832685385Z
updated_at: 2026-12-16T10:35:00Z
done_at: 2026-12-16T10:35:00Z
---
The R138 pledged reach-band form (`r138-d`, `d341981e`, unmerged) drops the union entries above each adopting job start: jsonreal -0.58 percent and textreal -0.31 against their bulk twins. The R138-g form (`r138-g-form`, `5b405ec2`) takes the reopen's no-second-fill half: the per-start publish already ends at the job's start, so the adopter drops its stock-strip replay and reads jsonreal 2,835,507 and textreal 10,411,288 B, 0.65 and 0.30 percent under the twins.

The wall is the fill, not the publish. The pump's band work prices at 25 ms of grid fill and 6 to 7 ms of publish clones per 32 MiB frame against a 51 to 67 ms main wall, and the no-replay form reads 411 against 496 MiB/s on jsonreal w4 and 453 against 646 at w8. A publish that cost nothing would leave 444 and 502 by that price, so the reopen condition as written is falsified.

Reopen condition: the prefix fill off the adopters' critical path, either a threaded pump fill the adopters read as it advances, or a far band a job's stock strip does not have to wait for. The bar stays half a percent of bytes without the wall leaving the spread.

## R152 refusal (2026-12-16)

The reach band's stream port (recorded at `142b6709`) was probed and refused on its wall; no code lands. The form arms the bulk `shared_row_strip_arms` class on pledged fixed-grid wide-head row-9 frames, widens the job overlap to `BALANCED_ROW_REACH`, and publishes a row-prefix table at every adopting job's own start. The 392-frame stream dump moves exactly two pledged level-9 frames: jsonreal 3,014,432 to 2,835,507 B (-5.94 percent, 0.65 under its bulk twin) and textreal 10,488,783 to 10,411,288 B (-0.74 percent, 0.30 under its twin), with the text control byte-identical at 642,473 B. The locked same-binary A/B refuses every moved cell: jsonreal pledged 520 to 464 MiB/s at w4 and 643 to 449 at w8, textreal 178 to 155 and 229 to 198, and the text control 742 to 705 and 713 to 680. `jobdecomp` prices the builder at 51.4 to 58.0 ms per 32 MiB frame (19.5 to 22.9 ms fill plus 31.9 to 35.1 ms of seven per-start snapshot clones) against the stream pump's ~5 ms feed, and the widened 16 MiB reach raises jsonreal's per-job parse from 32 to 73 ms. Full record: `docs/src/dev/negative/mt-stream.md` `## The reach band's stream port (R152)` and `docs/src/dev/perf/mt-stream.md` `## The reach band's stream port refused on its wall (R152)`. Reopen with a stream form whose fill is not serialized ahead of adopting jobs (a row fill partition that divides the aggregate store cost, or a build overlapped with the adopters' parses) plus a priced answer to the 16 MiB reach's per-job parse cost, or a cheaper candidate population that closes the byte gap; a content key excluding the text class while keeping jsonreal remains a third condition.

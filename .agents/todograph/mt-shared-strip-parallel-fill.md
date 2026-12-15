---
id: mt-shared-strip-parallel-fill
description: The reach-band build's parallel partition costs 7 percent wall on the cells it serves
status: open
priority: 2
type: task
tags: [perf, encode, mt]
created_at: 2026-12-11T18:26:11.079177863Z
updated_at: 2026-12-11T18:26:11.079177863Z
---
The R138 partition (`r138-k`, `9839e2ba`, unmerged) splits the reach-band shared build across the first wave by position: byte-identical on the whole 392-frame stream grid, and 573 against 610 MiB/s on `text.balanced.mt8` in three alternating pairs, a 7 percent regression. The serial form itself reads the build at 21.0 to 24.1 ms per 32 MiB frame, 23.5 percent of jsonreal w4 and 40.9 percent of text w4, with the first wave parked 16 ms.

Reopen with the merge off the critical path, or with the slice census shared between participants instead of summed after the fill. The bar is the serial form wall plus the build share, measured as an interleaved A/B on `text.balanced.mt8` and `jsonreal.balanced`.
---
id: r147-seam-equal-best-grid
description: "Seam-parallel encode priced: the equal-segment Best grid is dominated-free, the 4 MiB seam is dominated on dll100.l9"
status: open
priority: 1
type: decision
tags: [encode, mt, grid, operator-decision, r147]
created_at: 2026-12-14T15:56:55.588722797Z
updated_at: 2026-12-14T15:56:55.588722797Z
---
R147-seam measured the seam-parallel encode (N equal segments, a W-byte warm window per seam, one legal frame) against the shipped serial ladder on textreal.l13/.l9, text.l9, jsonreal.l9, json.fastest, dll100.l9/.l6 at W=4 MiB, N=2/8, base 08cf3fe2. Operator decision. (1) The Best row's pinned 16 MiB MT grid (btlazy_job_size = 4 strips) is the one arm that buys wall for free: on a 32 MiB prose frame N=2 and N=8 read identical bytes (10,073,852 B) at 17.4-17.6 MiB/s, while the equal-segment grid reads 17.7 and 33.9 MiB/s at +0.072 and +0.513 percent size, so the equal grid is 1.95x wall for +0.44 points on textreal.l13 and 1.22x for +0.45 at l9. (2) At fixed wall the seam arm is denser than the shipped ladder on textreal.l13 (+1.4 percent), textreal.l9 (+14.3 percent) and extends the json.fastest frontier, so it is not dominated there. (3) It is dominated on dll100.l9, where the forced 4 MiB warm window drops the deep-LDM job class: the arm reads 4.74:1 at 196 MiB/s against serial l3's 4.98:1 at 441 MiB/s and its own serial l9's 5.36:1 at 152 MiB/s, so the dll row needs the row window rather than a 4 MiB seam. The trade this item carries is worker-derived equal Best jobs instead of the pinned grid. Record: docs/src/dev/perf/matchers.md 'The seam-parallel encode, priced (R147)'.
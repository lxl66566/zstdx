---
id: opt-row-job-head-residue
description: Opt rows' MT job head keeps 44 KB of the schedule term after the dense strip and the price seed
status: open
priority: 2
type: task
tags: [perf, encode, mt, size]
created_at: 2026-12-12T16:45:33.955079013Z
updated_at: 2026-12-12T16:55:17.66110195Z
---
Current state: R140 landed the dense MT strip and the job-head price seed, which closed 75 to 98 percent of the opt and ultra rows' stream-MT schedule term (docs/src/dev/perf/mt-stream.md, 'The opt rows strip density and job-head price seed'). What remains on the opt row is 44,059 B on jsonreal.opt w8 and 43,394 on textreal.opt w8 against the single-threaded frame, plus 20,998 and 22,138 at w4. The per-band decomposition against the frame-continuous parse puts the mass in each job's first 4 MiB band and it survives both a dense fill and a seeded head, so it is neither table density nor the price basin; the row terms (jsonreal +0.22 percent, textreal +0.73) are separate.

Next slice: price the head's own reach. The candidates are the ring bound at the head (row 17 fills one 4 MiB ring, the reach is 8 MiB) and the head table's density beyond the ring, both measurable through the same per-band literal excess on a latched arm.
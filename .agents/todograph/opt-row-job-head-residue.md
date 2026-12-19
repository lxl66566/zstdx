---
id: opt-row-job-head-residue
description: Opt rows' MT job head keeps 44 KB of the schedule term after the dense strip and the price seed
status: open
priority: 2
type: task
tags: [perf, encode, mt, size]
created_at: 2026-12-12T16:45:33.955079013Z
updated_at: 2026-12-17T17:01:03.561081917Z
---
Current state: R140 landed the dense MT strip and the job-head price seed, which closed 75 to 98 percent of the opt and ultra rows' stream-MT schedule term (docs/src/dev/perf/mt-stream.md, 'The opt rows strip density and job-head price seed'). What remains on the opt row is 44,059 B on jsonreal.opt w8 and 43,394 on textreal.opt w8 against the single-threaded frame, plus 20,998 and 22,138 at w4. The per-band decomposition against the frame-continuous parse puts the mass in each job's first 4 MiB band and it survives both a dense fill and a seeded head, so it is neither table density nor the price basin; the row terms (jsonreal +0.22 percent, textreal +0.73) are separate.

R152 priced and refused the reach head fill (`r152-opthead-headfill-refused.patch` under `/root/programs/fork/zstdx-targets/r152-opthead/`). A stride-4 head-only fill over row 17's older 4 MiB reach, with no insert descents, recovered 77 and 85 percent of `jsonreal.opt`'s w8/w4 residue (2,802,746 to 2,768,638 B, 2,779,685 to 2,762,934) but only 22 and 21 percent of `textreal.opt`'s (9,453,787 to 9,444,298, 9,432,531 to 9,427,848). Locked position-balanced pairs read +2.2 to +3.4 percent wall on `textreal.opt` w8 and +1.9 to +2.2 on `jsonreal.opt` w8 against a 0.98 to 1.01 control band (inert ultra cell, fast/balanced controls, ST l19), so the form fails the 2 percent flat-wall bar; the fixture's period 5 to 9 MiB edit is dropped with the code. Recorded in docs/src/dev/negative/mt-stream.md, 'The opt rows reach head fill refused on its wall (R152)'.

Next slice: reopening needs a reach-candidate source cheaper than the per-job 1M-write head sweep plus the added far-candidate compare on every bucket the 4 MiB ring tail does not hit, and it must keep `textreal.opt` w8 inside the 2 percent wall bar while moving its bytes. The coarser-stride and partial-reach byte points in the saved mode sweep are not yet priced on wall.
R155 lane G (2026-12-17): the open opt rows' sparse-wide tiled class now pins the grid at two tree-fill strips per job (`Fixed(opt_pinned_job_size)`), closing the sub-strip job-head duplication on `text.opt` l16-19: w8 l17 +5.0%, w16 l17 +15.3%, w8 l16 +16.3% and l18 +28.6%, bytes denser by 29 to 1,397 B. The row-level real-payload residue (jsonreal.opt 44,059 B, textreal.opt 43,394 B w8) is unchanged: those heads do not take the sparse-wide tiled key (farther/real axes keep their byte gaps and the R152 reach head fill stays refused).

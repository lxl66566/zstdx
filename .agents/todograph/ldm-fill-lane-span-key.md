---
id: ldm-fill-lane-span-key
description: "LDM fill lanes for the light rows' capture burst: the split counts concurrent fills, not their spans"
status: open
priority: 3
type: task
tags: [perf, encode, mt, stream, ldm]
created_at: 2026-12-10T09:46:36.749069295Z
updated_at: 2026-12-10T09:46:36.749069295Z
---
The lane count now divides the machine's cores over the fills running concurrently (R135), which resolves the light rows' six-job burst to three lanes each. What it still cannot see is how long each fill will run: the burst's three eligible fills are 8, 20 and 28 MiB, and a 32-core box under a six-job burst has room for three lanes on more fills than the formula grants at higher concurrency.

## Expected gain

The makespan job of textreal.fastest.stream-mt8 is the 8 MiB job at [20, 28) with a 20 MiB prefix, 47.1 ms of which the prefix is about 22 ms; its fill and the tail job's 28 MiB fill take the same three lanes. The cell reads 742 MiB/s against its own 951 MiB/s bulk-mt8 ceiling, so the split's remaining term is bounded by the prefix fill's volume rather than by its lane count.

## Blocker

Any span-aware form has to key on a quantity known before the fill runs, and the two candidates are both measured. A per-fill span key (grant more lanes to the longer fill) needs a reservation that inverts the current first-come split and would have to keep the byte contract, which is free because the lane count is position-pure. A per-burst reservation (the encoder publishing its worker count so `parallel_fill_lanes` can subtract the pool) needs the pool width plumbed into `ldm.rs`, which sees only the machine's cores today.

## Evidence

- `docs/src/dev/perf/mt-stream.md` (the LDM fill's core-keyed lane split)
- `docs/src/dev/negative/mt-stream.md` (the fixed fill-lease cap)

## Notes

The lane-ceiling sweep on the target cell reads 686 MiB/s at two lanes, 739 at three, 727 at five and 728 at eight, so the ceiling stays three; this item is about how many fills get them, not how many there are.
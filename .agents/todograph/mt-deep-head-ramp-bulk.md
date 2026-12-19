---
id: mt-deep-head-ramp-bulk
description: The head ramp removes the job-zero makespan on the open stream; the bulk planner's makespan is a body band and no content-independent lattice transfers
status: open
priority: 2
type: task
tags: [perf, encode, mt]
created_at: 2026-12-12T18:33:44.256517392Z
updated_at: 2026-12-17T13:44:47.671820948Z
---
State: priced, unlanded. R148 priced the bulk cell through a temporary boundary list and refuses the general transfer. `dll100.l13` bulk runs seven jobs of 16 MiB. Its makespan is the body band [48,64) at w4 (2164 of the cell's 2165 ms) and at w8 (2636 of 2636), and job zero holds 12.7 percent of the summed job time against the open stream's 39 percent. The open ramp shape reads 3.8 percent slower at w8 and 7.1 at w4, the capture lattice's `len/8` density 2.0x and 2.5x. A split of the make-span band at 48 and 56 MiB reads -15.5 percent at w8 and -3.7 at w4 for +5,225 B (+0.027 percent) with a flat DUBT volume, and that cut is the payload's density boundary: a 2 MiB lattice reads spikes at [10,14), [40,42) and [88,90) at fixed payload offsets. The same kind of cut at 12 MiB on `dll32` (the byte-identical 32 MiB prefix of `dll100`) lengthens the batch sort's mean compare 88x and doubles the cell.

Next arm, the only one that survives: an operator decision to fit the measured cut as a constant on the dll pin, `3*size + size/2` on the deep band's body when the frame runs past `4*size`. It is a no-op on `dll32` and on every corpus cell, unpriced on the 400 MB class, and pays the R93 pledged-equals-bulk divergence on the deep class because the pledged stream keeps the egal grid. Gates: the R85 grid sweep over the moved deep cells and the pledged-equals-bulk re-derivation. Without that decision the item closes.

Evidence: docs/src/dev/negative/mt-stream.md `## The bulk deep cell's job grid keeps its pin (R148)` and docs/src/dev/perf/mt-stream.md `## The deep rows' head ramp on the open stream (R140)`.

R155 lane D (2026-12-17): the open head ramp this item priced is retired. The R141 `JobGrid::Deep` doubling-head 17/16 body lattice was measured on the legacy live `dll100.raw`; on the pinned payload the open deep band now resolves to the same `Fixed(btlazy_job_size(overlap))` grid as bulk and pledged. R155 A/B: `dll100.best` w8 +3.5% mean / +4.0% median and -19,752 B (-0.101%); `dll32.best` w8 +69% median at +966 B (+0.023%); `dll400.best` w8 +7.3% and -84,011 B (-0.115%). The operator constant cut this item carries remains a separate body-band decision now shared by all three entries; see docs/src/dev/perf/mt-stream.md `## The open btlazy stream's pinned grids (R155 lane D)`.
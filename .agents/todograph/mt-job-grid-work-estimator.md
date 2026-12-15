---
id: mt-job-grid-work-estimator
description: Price MT job boundaries from a per-band work estimate; the measured cost is superlinear and spiky at a scale a frame-head sample cannot resolve
status: open
priority: 3
type: task
tags: [perf, encode, mt]
created_at: 2026-12-12T18:33:53.962771671Z
updated_at: 2026-12-12T18:33:53.962771671Z
---
State: refused for now. The direction was to price a cheap per-band work estimate and cut MT job boundaries where the estimate says the work is dense (the pinned lattice's equal-byte split leaves the dll cells one job at the makespan). Measured on dll100.raw md5 153849be1a1a8863bd59683835330fd9, open stream, level 13, per-job walls at eight workers (posting-thread instrument, three iterations):

Pinned 16 MiB lattice, job span to wall: [0,16) 2988/2970/2983 ms, [16,32) 575/586/520, [32,48) 413/447/393, [48,64) 1507/1489/1491, [64,80) 1131/1082/1007, [80,96) 533/589/582, [96,100) 561/551/494. Sum 7.71 s, max 2.99 s, cell wall 3.03 s.

4 MiB lattice, two runs, band to walls: [0,4) 1.96/1.97 s, [4,8) 1.45/1.40, [8,12) 0.108/0.108, [12,16) 7.38/7.18, [16,20) 0.314/0.338, [20,24) 0.392/0.382, [24,28) 0.160/0.178, [28,32) 0.315/0.319, [32,36) 0.046/0.035, [36,40) 0.024/0.024, [40,44) 2.354/2.370, [44,48) 2.560/2.582, [48,52) 0.555/0.479, [52,56) 0.660/0.370, [56,60) 0.634/0.561, [60,64) 0.322/0.332, [64,68) 0.221/0.199, [68,72) 0.439/0.294, [72,76) 0.364/0.378, [76,80) 0.344/0.324, [80,84) 0.134/0.127, [84,88) 1.792/1.811, [88,92) 0.425/0.450, [92,96) 0.740/0.805, [96,100) 0.475/0.538. Sum 24.7 s, max 7.18 s.

Cliff A/B (interleaved `emitframe` walls, eight workers, four rounds, one window): stock 3552/3318/3194/3391 ms; cut at 8 MiB 3158/9725/3310/3341 (-1 percent); cut at 12 MiB 7247/7631/7308/7424 (2.2x worse); head 4+4+8 2124/2151/2172/2777 (1.55x, the landed form); head 1+1+2+4+8 1889/2463/2455/2254 (1.42x); body cut at 56 MiB 3127/3176/3184/3208 (-5 percent).

Why an estimator cannot place these cuts: per-byte job cost is superlinear in span (head band 0.187 s/MiB at 16 MiB, 0.39 at 8, 0.49 at 4), so no repartition preserves the summed work; the measured cost field has 2 to 68x spikes at a granularity a frame-head sample cannot resolve (the 12, 40, 44 and 84 MiB bands); and the winning boundary set is three offsets off the frame start that the deep band's own head screen already names. A sampled twin-density statistic over the same bands does not separate the [12,16) cliff from its neighbours, whose byte statistics are 22 percent zeros and 88 percent distinct 8-byte windows, the same as the rest.

Next slice: reopen with a statistic that predicts a band's cost from its first block only (a cheap row's emission over the band head), and price it on a boundary list that leaves the measured discontinuities untouched; the head ramp belongs to the schedule until then. Evidence: docs/src/dev/perf/mt-stream.md `## The deep rows' head ramp on the open stream (R140)`.
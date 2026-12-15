---
id: r139-raw-block-stream-wall
description: "R139: raw-block frames read x2.04 at stream-mt8 on the balanced chain row against 0.88 at stream-mt4"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, wall]
created_at: 2026-12-11T16:41:28.552059635Z
updated_at: 2026-12-12T18:51:20.598326986Z
---
State: target. On incompressible input the balanced row flips between ahead and 2x behind with the worker count, at an identical byte delta of 0.00 percent:

- random.balanced.stream-mt8 x2.036 [1.85..2.34], second window 2.042
- random.balanced.stream-st x1.509 [1.18..1.63], second window 1.516
- random.balanced.stream-mt4 x0.881
- random.balanced.bulk-st x0.672

The parameter is the l9 chain row with the plain-lattice store and its 4 MiB chain reach. The 4 MiB job floor yields eight 4 MiB jobs at both worker counts, so w4 runs two waves of four and w8 one job per worker. zstdx reads 1202 MiB/s at w4 and 481 at w8 while libzstd stays flat at 1054 and 984, so the single-wave schedule is the wall at an unchanged frame. The same single-wave shape carries dll100.fastest.stream-mt8 x1.852 against mt4 1.487 at eight 12.5 MiB jobs on both counts.

Evidence: docs/src/dev/bench/r139-targets.md.Current state: the per-job half landed (R140, docs/src/dev/perf/mt-stream.md "The MT job strip's deferred table fill"). The row family's job strip prefill now waits for the job's first table-touching block, so an incompressible frame indexes nothing: two 32 MiB frames at eight workers read 2,053.04M to 199.16M user instructions, random.balanced.stream-mt8 x1.855 to x0.365 and stream-mt4 x0.782 to x0.374, byte-identical at 33,555,206 B. The compressible balanced mt8 cells moved up (json 345 to 424, text 566 to 612, skewed 640 to 745, zeros 6633 to 7205 MiB/s) since the fill now re-reads the strip warm.

Next slice: the caller-side half. shared_row_strip_arms still publishes the union build before any job's first scan and every adopter waits at job entry, so an all-raw frame pays the 24 to 32 ms build plus the per-adopter clone and replay (jobdecomp: 32.4 ms build, 5.4 clone, 13.5 replay, 3.4 LDM per adopter on the bulk twin). The publish has to stand down when no job reaches a scan, which needs a demand-driven build or an abortable one.
Per-job half landed as R140: 2,053.04M to 199.16M user instructions on two 32 MiB random frames at w8, random.balanced.stream-mt8 415 to 2727 MiB/s (x1.855 to x0.365) and stream-mt4 1208 to 2617 (x0.782 to x0.374) at byte-identical 33,555,206 B. Remaining: the caller-side union build and per-adopter wait in the bulk twin, plus the same deferral for the eager gate replay and seed scan (r140-job-strip-seed-gate-deferral).
---
id: r139-raw-block-stream-wall
description: "R139: raw-block frames read x2.04 at stream-mt8 on the balanced chain row against 0.88 at stream-mt4"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, wall]
created_at: 2026-12-11T16:41:28.552059635Z
updated_at: 2026-12-11T16:43:59.50151271Z
---
State: target. On incompressible input the balanced row flips between ahead and 2x behind with the worker count, at an identical byte delta of 0.00 percent:

- random.balanced.stream-mt8 x2.036 [1.85..2.34], second window 2.042
- random.balanced.stream-st x1.509 [1.18..1.63], second window 1.516
- random.balanced.stream-mt4 x0.881
- random.balanced.bulk-st x0.672

The parameter is the l9 chain row with the plain-lattice store and its 4 MiB chain reach. The 4 MiB job floor yields eight 4 MiB jobs at both worker counts, so w4 runs two waves of four and w8 one job per worker. zstdx reads 1202 MiB/s at w4 and 481 at w8 while libzstd stays flat at 1054 and 984, so the single-wave schedule is the wall at an unchanged frame. The same single-wave shape carries dll100.fastest.stream-mt8 x1.852 against mt4 1.487 at eight 12.5 MiB jobs on both counts.

Evidence: docs/src/dev/bench/r139-targets.md.
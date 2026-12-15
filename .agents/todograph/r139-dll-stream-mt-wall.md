---
id: r139-dll-stream-mt-wall
description: "R139: dll100 stream-MT reads x1.49-1.85 at fastest and 1.30-1.63 at best against 0.92 bulk-st"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, wall]
created_at: 2026-12-11T16:44:04.651228847Z
updated_at: 2026-12-11T16:44:04.651228847Z
---
State: target. The DLL payloads lose their lead on the streaming MT schedule while the same rows stay ahead single-threaded:

- dll100.fastest.stream-mt8 x1.852 [1.64..2.04], second window 1.928
- dll100.fastest.stream-mt4 x1.487 [1.34..1.60], second window 1.368
- dll100.best.stream-mt8 x1.561 [1.53..1.58], second window 1.630
- dll100.best.stream-mt4 x1.304
- dll100.fastest.bulk-st x0.923, dll100.best.bulk-st x1.076
- dll32.fastest.stream-mt8 x1.403, stream-mt4 x1.156 with a 0.98..1.58 round range

The parameter is the MT stream grid on a 100 MB payload: the W26 window arms from the length, the fastest row 12.5 MiB jobs give eight jobs at both counts (two waves at w4, one at w8) and the best row 16 MiB BtLazy jobs give seven. The fastest row single wave at eight workers and the best row seven jobs on eight workers are the two weakest shapes.

Evidence: docs/src/dev/bench/r139-targets.md.

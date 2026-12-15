---
id: r139-dll-stream-mt-wall
description: "R139: dll100 stream-MT reads x1.49-1.85 at fastest and 1.30-1.63 at best against 0.92 bulk-st"
status: in_progress
priority: 2
type: task
tags: [perf, encode, mt, stream, wall]
assignee: r141-g
created_at: 2026-12-11T16:44:04.651228847Z
updated_at: 2026-12-13T13:43:20.155003186Z
---
State: target. The DLL payloads lose their lead on the streaming MT schedule while the same rows stay ahead single-threaded:

- dll100.fastest.stream-mt8 x1.852 [1.64..2.04], second window 1.928
- dll100.fastest.stream-mt4 x1.487 [1.34..1.60], second window 1.368
- dll100.best.stream-mt8 x1.561 [1.53..1.58], second window 1.630
- dll100.best.stream-mt4 x1.304
- dll100.fastest.bulk-st x0.923, dll100.best.bulk-st x1.076
- dll32.fastest.stream-mt8 x1.403, stream-mt4 x1.156 with a 0.98..1.58 round range

The parameter is the MT stream grid on a 100 MB payload: the W26 window arms from the length, the fastest row's pledge grid is 12.5 MiB jobs at eight jobs while its open stream runs the banded capture lattice (`JobGrid::Capture`, ten jobs of 4 4 4 8 8 8 16 16 16 16 MiB), and the best row's 16 MiB BtLazy jobs give seven. The fastest row's open single wave at eight workers and the best row seven jobs on eight workers were the two weakest shapes.

Evidence: docs/src/dev/bench/r139-targets.md.


## R141-G: the open deep band's body step

The open-stream half of this item is landed. `JobGrid::Deep` now widens the body step to 17/16 of the pinned job size, anchored at the pinned size, so `dll100.best`'s 100 MB open stream cuts eight jobs instead of nine and `dll32` keeps its pinned lattice. `dll100.best.stream-mt8` 51 to 70.5 MiB/s and `stream-mt4` 43 to 66 (six-round medians), +38 and +53 percent, at +21,314 B (+0.109 percent) on the open frame; the second window `dll32` is flat. The uniform 8 MiB body split is refused (31 MiB/s against 52) and the unanchored step family is refused for splitting the 32 MiB class. Record: docs/src/dev/perf/mt-stream.md `## The deep band's open body step (R141)` and docs/src/dev/negative/mt-stream.md. Remaining on this item: the pledged stream and the bulk planner still run the pinned lattice (`mt-deep-head-ramp-bulk`), and the fastest row's eight-job lattice shares the w8 shape.

## R141-fast2: the fastest row's open capture lattice, refused

The open fastest stream does not run the pledge grid the parameter line above describes: with no declared length the fast capture arms at the 4 MiB far screen and cuts ten jobs of 4, 4, 4, 8, 8, 8, 16, 16, 16 and 16 MiB (`JobGrid::Capture`, bands of three doubling to the 16 MiB cap) at both worker counts. Every job cold-fills its clamped W26 window's LDM strip, 14.11 ms of per-job fixed cost at w8 (34.3 percent of the job) against 0.229 ms on the unarmed growing grid, and one body job sets both walls (`[52,68)` is 78.8 of 103.1 ms at w8 and 73.8 of 105.3 at w4). A sixteen-arm band/cap sweep finds no worker-independent constant that moves the w8 cell outside its session spread while the w4 cell wants the opposite granularity: the 8-job wide-cap arm reads +5.9 percent at w4 and -3.8 at w8 (and -22 percent on dll32), the 12 MiB caps +1 to +2 at w8 in one session and -3 in the second at -13 percent on w4. The cell sits at 94 percent of its own bulk-mt8 ceiling (1031 against 1099 MiB/s), and 2.53x zstdmt's cycles on the frame bound the schedule term. Record: docs/src/dev/perf/mt-stream.md `## The fastest row's open capture lattice (R141)`, docs/src/dev/negative/mt-stream.md, todograph `fastest-open-capture-grid`.
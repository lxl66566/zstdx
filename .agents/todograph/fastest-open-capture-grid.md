---
id: fastest-open-capture-grid
description: "The fastest row's open capture lattice: no worker-independent band constant moves the cell; the schedule is bounded by the row's own bulk ceiling"
status: open
priority: 3
type: task
tags: [perf, encode, mt, stream, refused]
assignee: r141-fast2
created_at: 2026-12-13T13:32:57.9442192Z
updated_at: 2026-12-15T18:58:02.054542215Z
---
State: refused. `dll100.fastest.stream-mt8` (R139 x1.852 [1.64..2.04]) runs `JobGrid::Capture`, not the 12.5 MiB pledge grid `emitframe` echoes: ten jobs of 4, 4, 4, 8, 8, 8, 16, 16, 16 and 16 MiB, at both worker counts. Every job cold-fills its clamped W26 window's LDM strip, 14.11 ms of per-job fixed cost at w8 (34.3 percent of the job) against 0.229 ms (2.7 percent) on the unarmed growing grid, and one body job sets both walls: `[52,68)` is 78.8 of 103.1 ms at w8 and 73.8 of 105.3 at w4.

The sixteen-arm band/cap sweep is in docs/src/dev/perf/mt-stream.md `## The fastest row's open capture lattice (R141)`. The w4 winners (8 jobs of 4 8 16 16 16 16 16 8, +3.7 and +5.9 percent, +0.119 percent bytes; 9 jobs of 4 4 8 8 16 16 16 16 12, +0.6 and +8.6) read flat to -4 percent at w8 and the first costs dll32 22 percent of its wall; the w8 winners (12 MiB caps, +1 to +2 percent in one session) read -1 to -3 percent in the second and cost the w4 cell 7 to 14 percent. No arm gains more than 2 percent on w8 in any session.

The bound: zstdmt level 1 runs fifty 2 MiB jobs with a 64 KiB overlap, and one 100 MB frame at eight workers costs us 6.34e9 instructions and 3.21e9 cycles against its 3.22e9 and 1.27e9, so 2.53x the cycles fixes the schedule term. The row's own bulk-mt8 ceiling reads 1099 MiB/s against the cell's 1031.

Reopen: a worker-keyed band count (the armed lattice is offset-keyed today, so the open frame's bytes cannot move with `--workers`), or a length-aware open arm that pins the pledge lattice the bulk twin runs, plus a boundary that splits the expensive `[52,68)` band. The per-job W26 window fill (28.5 percent of job time) is the larger term and belongs to the far-class model. Record: docs/src/dev/negative/mt-stream.md `### The fastest row's open capture lattice (R141)`.
## R151 AX cold-fill result (2026-12-15)

The remaining open-capture lever was tested on `dll100 fastest stream-mt8`: w1 reads 637 MiB/s, w4 1299 and w8 1310, with the critical `[52,68)` job claimed at 15.1 ms and retired at 83.1 ms. An early cold-fill share of 12 MiB reads 1289.6 to 1276.5 MiB/s over eight position-balanced pairs (-1.0 percent) and adds 5.2 percent instructions and 11.4 percent cycles. Extending the cutoff to 52 MiB changes the frame from 24,083,464 to 24,088,256 bytes because a removed ticket drops a walk boundary through `win_base`; shorter cutoffs matched only on content. The cold-fill family is refused; reopen only with a walk-preserving ticket schedule or an explicit byte trade.

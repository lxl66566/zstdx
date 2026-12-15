---
id: r135-deep-stream-mt-decomposition
description: The deep rows' streaming-MT cells (dll100.best x1.59, text.ultra x1.25) have no per-job span split; decompose before any lever
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-10T08:57:19.325025661Z
updated_at: 2026-12-10T08:57:19.325025661Z
---
## Current state

The best and ultra tiers' streaming-MT cells are the pass's largest class-A wall deficits outside the best-tier real ST cells: `dll100.best.stream-mt8` reads 52 against 83 MiB/s (x1.59, 227.5 ms per 32 MiB), `text.ultra.stream-mt8` 47 against 58 (x1.25, 137.9 ms) and `text.best.stream-mt8` 156 against 168 (x1.08, 15.2 ms), `docs/src/dev/bench/matrix.md` `## Encode streaming`. The pass carries no per-job decomposition for any of them. `jobdecomp` exists for the field shapes and the bulk ladder, and the recorded deep-row MT work only prices the field l9 open grid: per-job LDM ingest 69.2 ms of a 338.5 ms job, prefill 37.0 percent of job time, and deleting the ingest moves the cell wall by 1.0 percent because the caller thread is the wall, `docs/src/dev/perf/mt-stream.md` `### The open stream's strip-scale LDM ingest is not a wall lever` and `docs/src/dev/bench/ffi-stream-gap.md` `### The caller-thread delivery budget`.

## Next slice

Run `jobdecomp --pledge` and `jobdecomp --hint` on dll100 at row 13 and text at row 19, workers 8 and 16, with the timeline on: the strip tree fill, in-job block refills, hash3 ingestion, per-job reset, LDM prefill and head clear, plus the job sum against the caller wall. The verdict is the per-job fixed share and whether the summed job time reaches the wall.

## Reopen condition

A per-job fixed share at or above 20 percent of summed job time with the job sum at or above 80 percent of the wall prices a job-boundary lever. A caller-bound split at parity with the field shape closes the row with its attribution recorded.

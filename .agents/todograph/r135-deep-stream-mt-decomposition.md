---
id: r135-deep-stream-mt-decomposition
description: The deep rows' streaming-MT cells (dll100.best x1.59, text.ultra x1.25) have no per-job span split; decompose before any lever
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-10T08:57:19.325025661Z
updated_at: 2026-12-10T11:20:09.213153779Z
done_at: 2026-12-10T11:20:09.213153779Z
---
## Current state

Decomposed 2026-12-10 on the release tree with `jobdecomp --features job_trace` at rows 13/17/19 and workers 4/8/16, its `ZSTDX_TRACE_TIMELINE` schedule lines, `perf record`, and the cells' clean walls through `prof enc-stream-read`. The split and the verdicts are landed in `docs/src/dev/perf/mt-stream.md` `## The deep rows' streaming-MT per-job decomposition (R135)`.

`dll100.best.stream-mt8`: 7x16 MiB jobs, job sum 11.3 s against a 1.92 s wall, per-job fixed 2.3 percent, 97.7 percent parse and emit, and the makespan is the whale job (per-job walls 1.07 to 2.56 s). The cell reads 52 MiB/s against its own bulk-mt8 ceiling of 54, so its 227.5 ms is the btlazy row's MT scaling, not the stream core. `text.best.stream-mt8`: 2.2 percent fixed, 97.8 percent parse, and the wall is job zero's own dense-head content (215 of 220 ms). `text.ultra.stream-mt8`: per-job fixed 83.6 percent, of which the strip crossing holds 74.0 percent of the cell's cycles in the clean perf profile.

## Next slice

None on this item. The stream-owned residue is the unpledged grid's job-size-to-strip ratio, filed as `r135-deep-row-tail-slice-key`; the per-cell numbers are closed.

## Reopen condition

A per-job fixed share at or above 20 percent of summed job time with the job sum at or above 80 percent of the wall prices a job-boundary lever: `text.ultra` meets both halves (83.6 percent, 6.6x) and the lever is its crossing volume, which is the row's own job-size-to-strip geometry. A caller-bound split closes the row with its attribution: the caller side reads 2.1 to 12.9 ms of `source.read` and 0.00 ms of prefix build on all three cells.

---
id: r155-b-row-tail-share-delay
description: "Open row-tail shared strip: jsonreal w8 late-job build delay (-4 pct) and far-alive/capture row cells remain"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
assignee: r155-b
created_at: 2026-12-17T13:59:53.619427234Z
updated_at: 2026-12-17T13:59:53.619427234Z
---
## Current state

R155 lane B landed the open far-dead row-twin finish tail shared row-strip build (`StreamRowBuild` in `stream/encoder_mt.rs`): text l9 read w8 +12.9 percent, textreal w8 +4.3 percent, and three moved bytes (+245/+142/-223 B) with the bulk dump and 120-cell sweep unchanged. The builder is serial on the caller in finish-drain slices after adopter demand, publishing per-job-start `RowSharedStrip` snapshots at `PREFILL_STRIDE` 3.

## Next slice

The jsonreal w8 cell loses 3.8 percent full against the byte-identical hybrid filter (share only `start <= reach` jobs, which reads text w8 at only +3.4 percent): the full prefix build reaches 28 MiB while the last job stock-fills 16 MiB, so parse-bound frames pay the serial build delay. Reopen needs a build schedule that does not delay the last adopter (a non-serial partition or a per-class schedule choice) and a port to the far-alive/capture row frames (dll100 balanced stream-mt8 x1.06 is untouched by this landing). Cost and byte tables are in `docs/src/dev/perf/mt-stream.md` `## The open row twin's shared tail strip (R155 lane B)`.

---
id: r155-b-row-tail-share-delay
description: "Closed: row-tail build stride 4 and streaming snapshot copies landed; far-alive row tail refused"
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream]
assignee: r155-b
created_at: 2026-12-17T13:59:53.619427234Z
updated_at: 2026-12-18T08:30:00.071046412Z
done_at: 2026-12-18T08:30:00.071046412Z
---
## Current state

R155 lane B landed the open far-dead row-twin finish tail shared row-strip build (`StreamRowBuild` in `stream/encoder_mt.rs`): text l9 read w8 +12.9 percent, textreal w8 +4.3 percent, and three moved bytes (+245/+142/-223 B) with the bulk dump and 120-cell sweep unchanged. The builder is serial on the caller in finish-drain slices after adopter demand, publishing per-job-start `RowSharedStrip` snapshots at `PREFILL_STRIDE` 3.

## Next slice

The jsonreal w8 cell loses 3.8 percent full against the byte-identical hybrid filter (share only `start <= reach` jobs, which reads text w8 at only +3.4 percent): the full prefix build reaches 28 MiB while the last job stock-fills 16 MiB, so parse-bound frames pay the serial build delay. Reopen needs a build schedule that does not delay the last adopter (a non-serial partition or a per-class schedule choice) and a port to the far-alive/capture row frames (dll100 balanced stream-mt8 x1.06 is untouched by this landing). Cost and byte tables are in `docs/src/dev/perf/mt-stream.md` `## The open row twin's shared tail strip (R155 lane B)`.

## R156 lane G landing (2026-12-18)

The open row-tail build now fills at `SHARED_PREFILL_STRIDE` 4 (7.34M inserts over the 28 MiB union) and `HeadTables::reuse_from` copies snapshot spares through `common::nt_copy::copy` streaming stores. Locked A/B on `prof enc-stream-read 9`: jsonreal w8 +5.74 percent paired median (10 pairs, 1.013..1.149), textreal w8 +2.03 and +3.09 median over 12 and 16 pairs, text w8 +2.54 (10 pairs), dll100 w8 +1.87 (8 pairs, 3 iters, unchanged code path and byte-identical) and json control 0.998. Moved bytes are jsonreal stream-mt8 +6,515 B, textreal stream-mt8 +22,652 B and textreal stream-mt4 +12,364 B; the 98-frame bulk and 392-frame stream dumps move only those frames and the 120-cell ratio sweep is identical. The far-alive row-tail forms (whole-prefix tables, serial LDM prefix build, prefix-only share, cap-and-continue and the prefix hybrid) were priced and refused. Decomposition, wall table and refusal are in `docs/src/dev/perf/mt-stream.md` and `docs/src/dev/negative/mt-stream.md`. Reopen: a cheaper LDM insert join or a per-job row-table working-set cut.

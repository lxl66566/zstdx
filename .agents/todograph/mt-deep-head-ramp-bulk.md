---
id: mt-deep-head-ramp-bulk
description: The head ramp removes the job-zero makespan on the open stream; the bulk planner and the pledged stream still run the plain pinned lattice
status: open
priority: 2
type: task
tags: [perf, encode, mt]
created_at: 2026-12-12T18:33:44.256517392Z
updated_at: 2026-12-12T18:33:44.256517392Z
---
State: priced, unlanded. The landed head ramp (`JobGrid::Deep`, see `mt-stream-deep-head-ramp`) covers the open stream only, so the open deep arm's bytes diverge from the bulk planner's and the pledged stream's pinned lattice on the same frame, and the open stream now reads 53 MiB/s against its own 33 MiB/s bulk-mt ceiling (dll100 best, level 13). Both the bulk cell (`dll100.best.bulk-mt8`, 2.5 to 2.9 s in the R85 window) and the pledged stream cells carry the same job-zero makespan the ramp removes.

What the move pays: (1) a non-uniform boundary list through `compress_slice_mt` and the pledged stream port, which today share `job_size`/`n_jobs` as scalars and the `const _` grid asserts; (2) `mt_job_size_for` and the `emitframe` job-size echo become a list, and `piecepipe --job-size` cuts uniform pieces at that number; (3) the pledged-equals-bulk byte contract has to be re-derived on the armed class rather than held by construction; (4) a re-run of the R85 grid sweep and the level 13 stream dump diff over the moved set. The byte delta of the same lattice on the dll cells is already measured: +2,046 B on both payloads.

Next slice: price the bulk cell first (one `matrix --mode enc-bulk`/`jobdecomp` A/B on a temporary boundary list) before touching the shared interface. Evidence: docs/src/dev/perf/mt-stream.md `## The deep rows' head ramp on the open stream (R140)`.
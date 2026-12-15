---
id: mt-stream-deep-head-ramp
description: Open deep-band stream grid cuts its head job at the search domain and twice it; dll cells 1.4-1.6x wall for 0.01-0.05 percent bytes
status: done
priority: 1
type: task
tags: [perf, encode, mt, stream]
assignee: r140-k
created_at: 2026-12-12T18:33:41.049702606Z
updated_at: 2026-12-12T18:33:56.023553624Z
done_at: 2026-12-12T18:33:56.023553624Z
---
State: landed R140 (commit with this file). `JobGrid::Deep` in `crates/zstdx/src/stream/encoder_mt.rs`: the open deep-band frame's grid ends a job at one search domain (4 MiB), twice it (8 MiB) and the pinned `btlazy_job_size` (16 MiB), then steps at the pinned size. The screen is `resolve_deep_ldm`'s unchanged head check at the staging span, run once per frame on the posting thread; the pledged and bulk paths keep the plain pinned lattice.

Measured (dll100.raw md5 153849be1a1a8863bd59683835330fd9, `matrix --mode enc-stream --parallel 1` level 13, same-binary env A/B): dll100.best.stream-mt8 33 to 53 MiB/s (x2.195 to x1.315), dll32 11 to 17 (x5.688 to x3.478), dll100 w4 34 to 48 (x1.927 to x1.273), dll32 w4 11 to 17. Bytes 19,686,626 to 19,688,672 (+0.010 percent) and 4,307,468 to 4,309,514 (+0.047 percent); corpus cells byte-identical (level 13/19 stream dump diff empty, 220-cell ratio geo-means equal). The stock makespan was job zero: 2.99 s of a 3.03 s w8 cell.

Pin: `pooled_deep_head_ramp_is_per_frame`.

Next slice: `mt-deep-head-ramp-bulk` (bulk and pledged), and `mt-job-grid-work-estimator` reopens the per-band estimator if the boundary set ever has to be content-priced per frame. Evidence: docs/src/dev/perf/mt-stream.md `## The deep rows' head ramp on the open stream (R140)`.
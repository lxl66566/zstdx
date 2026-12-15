---
id: r140-job-strip-seed-gate-deferral
description: "The MT job strip's gate replay and seed scan run eagerly: 56 percent of an all-raw frame's remaining instructions"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-12T18:51:22.237989409Z
updated_at: 2026-12-12T18:51:28.071954993Z
---
Filed from the R140 per-job table-fill deferral (docs/src/dev/perf/mt-stream.md). After it landed, an all-raw 32 MiB random frame at w8 spends its remaining user instructions on seed_gate_probe 37.4 percent, skip_if_incompressible 26.1, seed_scan_avx512 19.1 and the emit memmove 10.5. The gate replay and the seed scan both walk the whole job strip and only a searching job reads either, so the same DeferredStrip form applies: arm at prefill_job_strip, flush at the first table-touching block. The gate's probe table write is the one shared resource to keep honest (seed_gate_probe fills self.probe, which reset clears per frame).
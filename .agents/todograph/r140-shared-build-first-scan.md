---
id: r140-shared-build-first-scan
description: The reach-band shared build and its per-adopter wait run before any job's first scan, so an all-raw frame's bulk twin pays the whole build
status: open
priority: 2
type: task
tags: [perf, encode, mt, bulk]
created_at: 2026-12-12T18:51:22.245597835Z
updated_at: 2026-12-12T18:51:24.511949331Z
---
Filed from the R140 per-job deferral landing (docs/src/dev/perf/mt-stream.md). The bulk twin's schedule: mt::compress_slice_mt publishes the union build on the calling thread and run_claimed_job's JobSpf::Shared arm waits for it at job entry (prefill_row_strip_shared, then SharedRowStripGate::wait, then adopt_row_strip_shared). An all-raw frame reads none of it. jobdecomp on a 32 MiB random frame at w8 bulk-mt: 32.4 ms caller-side row build, and per adopter 5.4 ms clone, 13.5 ms replay, 3.4 ms LDM. Needs a publish that stands down when no job reaches a scan (demand-driven build, or an abortable one), which no byte-neutral form has yet.
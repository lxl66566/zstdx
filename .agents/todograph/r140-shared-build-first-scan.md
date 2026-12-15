---
id: r140-shared-build-first-scan
description: The reach-band shared build and its per-adopter wait run before any job's first scan, so an all-raw frame's bulk twin pays the whole build
status: done
priority: 2
type: task
tags: [perf, encode, mt, bulk]
created_at: 2026-12-12T18:51:22.245597835Z
updated_at: 2026-12-15T08:34:57.357205945Z
done_at: 2026-12-15T08:34:57.357205945Z
---
Filed from the R140 per-job deferral landing (docs/src/dev/perf/mt-stream.md). The bulk twin's schedule: mt::compress_slice_mt publishes the union build on the calling thread and run_claimed_job's JobSpf::Shared arm waits for it at job entry (prefill_row_strip_shared, then SharedRowStripGate::wait, then adopt_row_strip_shared). An all-raw frame reads none of it. jobdecomp on a 32 MiB random frame at w8 bulk-mt: 32.4 ms caller-side row build, and per adopter 5.4 ms clone, 13.5 ms replay, 3.4 ms LDM. Needs a publish that stands down when no job reaches a scan (demand-driven build, or an abortable one), which no byte-neutral form has yet.

Landed R151 (2026-12-15): the publish is demand-driven. `SharedStripPublish` in `match_generator` holds the snapshot, a `demanded` flag, an `aborted` flag and the adopter finish count. `arm_job_strip_shared` defers the table half and the LDM strip fill; `flush_deferred_strip` demands and waits at the first table-touching block; `finish_deferred_strip` reports an untouched adopter at job end; `await_shared_strip_demand` lets the caller skip the build when all adopters finish untouched. `jobdecomp random.balanced` bulk-mt8 moves wall 60.30 to 16.36 ms, row build 22.60 to 0, adopter clone 43.70 to 0 and replay 127.28 to 0. `matrix` random.l9.mt8 reads 637 to 1821 MiB/s, x1.737 to 0.626. The bulk (98 frames) and stream (392 frames) dumps diff empty against the R151 baseline. Record: `docs/src/dev/perf/mt-stream.md` "The reach-band shared build's demand-driven publish (R151)". Pin: `shared_row_strip_all_gated_frame_is_pooled_deterministic`.
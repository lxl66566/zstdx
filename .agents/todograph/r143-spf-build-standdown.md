---
id: r143-spf-build-standdown
description: "The finish tail's shared prefix fill is stood down: reopen it on a faster build scan"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, lever]
created_at: 2026-12-13T17:27:59.161148788Z
updated_at: 2026-12-13T17:27:59.161148788Z
---
R143 stood the finish-tail shared prefix fill down (`SPF_BUILD_ENGAGED` in stream/encoder_mt.rs): its serial 64 MiB fill reads 70 to 152 ms on the posting thread (0.4 to 0.9 GB/s) while the nested per-job fills it deletes cost the workers one job's prefix each, so `dll100 l9 w16 --hint` reads -22.3 percent wall without it and no cell loses.

## Expected gain

The build span off the caller: up to 100 ms of the one-epoch field shape's wall.

## Blocker

Reopening needs the build's scan to reach the stock fills' rate: one `ldm_seek_freeze` plus `ldm_insert_splits` pass per `SPF_SEG` segment on a 20 MiB table set, against 6.9 ms for the same 64 MiB filled once on an idle box. The two parallel forms (segment-parallel build, speculative prefill) are refused in the negative record on the verdict's memory system. If the machinery stays unengaged, delete `SpfPlan`, `SpfSnapshot` and the `JobSpfStream::Whole` adoption arm.

## Evidence

- docs/src/dev/negative/mt-stream.md `### The finish-tail shared prefix fill came out behind the stock fills (R143)`
- docs/src/dev/perf/mt-stream.md `## The MT caller's span and the finish-tail build's stand-down (R143)`
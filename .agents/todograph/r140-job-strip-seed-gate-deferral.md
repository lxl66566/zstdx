---
id: r140-job-strip-seed-gate-deferral
description: The seed scan is deferred with the table fill (R141); the gate replay stays eager because the gate reads self.probe on every block
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-12T18:51:22.237989409Z
updated_at: 2026-12-13T06:36:02.913357885Z
done_at: 2026-12-13T06:36:02.913357885Z
---

The seed scan landed in R141: `flush_deferred_strip` runs it after the grid inserts, so a gated-only job reaches neither and `prefill_job_strip` leaves nothing pending past its blocks. `seed_offset`'s only readers are the four parse bodies, and the flush reproduces the eager span from the same base. Two 32 MiB random frames at eight workers read 122.2M to 65.9M instructions per frame (-46.1 percent) at the unchanged 33,555,206 B, and the position-balanced 8-round medians read 5382 to 5554 MiB/s (+3.2 percent).

The gate replay is refused and the mechanism is recorded in docs/src/dev/negative/mt-stream.md "The MT job strip's gate replay stays eager (R141)": `skip_if_incompressible` reads `self.probe` on every non-uniform block, so a replay deferred to the first table-touching block decides the gated prefix's verdicts against a probe without the strip's samples, and the verdict decides which block is the flushing one. It is now 27.2 percent of the all-raw cell's cycles.

Next slice: the cell's wall is the emit copy. perf on `prof enc-stream-read 9 40 bench/corpus/random.raw 8 owned` puts memmove at 42.1 percent of cycles against seed_gate_probe 27.2 and skip_if_incompressible 13.2, so the raw-block path's copies bound the cell (`r139-raw-block-stream-wall`).
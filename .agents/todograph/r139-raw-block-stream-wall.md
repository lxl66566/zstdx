---
id: r139-raw-block-stream-wall
description: "R139: raw-block frames read x2.04 at stream-mt8 on the balanced chain row against 0.88 at stream-mt4"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, wall]
created_at: 2026-12-11T16:41:28.552059635Z
updated_at: 2026-12-13T06:36:07.493772925Z
---

Evidence: docs/src/dev/bench/r139-targets.md.Current state: the per-job half landed (R140, docs/src/dev/perf/mt-stream.md "The MT job strip's deferred table fill"). The row family's job strip prefill now waits for the job's first table-touching block, and R141 moved the seed scan into the same flush, so an incompressible frame indexes nothing and seeds nothing: two 32 MiB frames at eight workers read 2,053.04M to 199.16M user instructions at R140 and 122.2M to 65.9M per frame at R141, random.balanced.stream-mt8 x1.855 to x0.365 at R140 (byte-identical 33,555,206 B).

The remaining wall is the copies, not the parse. After the seed-scan landing perf puts libc memmove at 42.1 percent of `prof enc-stream-read 9 40 bench/corpus/random.raw 8 owned`'s cycles against `seed_gate_probe` 27.2, `skip_if_incompressible` 13.2 and `clear_highpages_kasan_tagged` 2.4, while the instruction count halved and the wall moved +3.2 percent (position-balanced 8 rounds per side, medians 5382 to 5554 MiB/s). A 33,555,206 B frame is 256 raw blocks: the per-job raw emit into the job Vec, the ordered assembly into the caller's output and the 64 KiB pull all copy it.

Next slice: the bulk twin's caller-side half. shared_row_strip_arms still publishes the union build before any job's first scan and every adopter waits at job entry, so an all-raw bulk frame pays the 24 to 32 ms build plus the per-adopter clone and replay (jobdecomp: 32.4 ms build, 5.4 clone, 13.5 replay, 3.4 LDM on the bulk twin), which is the 362 MiB/s bulk-mt8 ceiling against 5554 on the read stream cell. The build needs a demand-driven or abortable publish; the adopter's clone plus replay is deferrable by the same argument the stream side already uses.
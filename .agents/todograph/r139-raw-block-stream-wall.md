---
id: r139-raw-block-stream-wall
description: "R139: raw-block frames read x2.04 at stream-mt8 on the balanced chain row against 0.88 at stream-mt4"
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream, wall]
created_at: 2026-12-11T16:41:28.552059635Z
updated_at: 2026-12-15T18:58:02.001682573Z
done_at: 2026-12-15T18:58:02.001682573Z
---

Evidence: docs/src/dev/bench/r139-targets.md.Current state: the per-job half landed (R140, docs/src/dev/perf/mt-stream.md "The MT job strip's deferred table fill"). The row family's job strip prefill now waits for the job's first table-touching block, and R141 moved the seed scan into the same flush, so an incompressible frame indexes nothing and seeds nothing: two 32 MiB frames at eight workers read 2,053.04M to 199.16M user instructions at R140 and 122.2M to 65.9M per frame at R141, random.balanced.stream-mt8 x1.855 to x0.365 at R140 (byte-identical 33,555,206 B).

The remaining wall is the copies, not the parse. After the seed-scan landing perf puts libc memmove at 42.1 percent of `prof enc-stream-read 9 40 bench/corpus/random.raw 8 owned`'s cycles against `seed_gate_probe` 27.2, `skip_if_incompressible` 13.2 and `clear_highpages_kasan_tagged` 2.4, while the instruction count halved and the wall moved +3.2 percent (position-balanced 8 rounds per side, medians 5382 to 5554 MiB/s). A 33,555,206 B frame is 256 raw blocks: the per-job raw emit into the job Vec, the ordered assembly into the caller's output and the 64 KiB pull all copy it.

Next slice: the bulk twin's caller-side half. shared_row_strip_arms still publishes the union build before any job's first scan and every adopter waits at job entry, so an all-raw bulk frame pays the 24 to 32 ms build plus the per-adopter clone and replay (jobdecomp: 32.4 ms build, 5.4 clone, 13.5 replay, 3.4 LDM on the bulk twin), which is the 362 MiB/s bulk-mt8 ceiling against 5554 on the read stream cell. The build needs a demand-driven or abortable publish; the adopter's clone plus replay is deferrable by the same argument the stream side already uses.

R151 update (2026-12-15): the bulk twin's caller-side half is closed by the demand-driven shared publish. On `random.balanced` bulk-mt8 the wall moves 60.30 to 16.36 ms (531 to 1956 MiB/s), row build 22.60 to 0, adopter clone 43.70 to 0 and replay 127.28 to 0; `matrix random.l9.mt8` reads 637 to 1821 MiB/s, x1.737 to 0.626. Both dump ladders are byte-identical. The remaining wall on the bulk all-gated frame is the raw emit (16.90 ms of the 27.13 ms job sum), the assembly copies and the eager `seed_gate_probe` (4.25 ms). A direct raw-block emit bypass is the next lever for this item; the stream cell still carries the same per-job emit and assembly copies.
## R151 landing: the bulk and stream raw-block copies are deferred (2026-12-15)

The bulk raw-block path stopped writing raw payloads into each job's `Vec` in `add47c37`: `block_enc/raw_out.rs` keeps an inline segment list and the ordered assembly copies each raw run from the frame source into the final output. `random.balanced.mt8` reads 1822.2 to 2033.0 MiB/s over six interleaved pairs (ratio mean 1.1159, median 1.1194), and the checksummed `random` bulk MT8 shape reads 60.29 to 55.65 ms.

The stream path stopped copying raw payloads at delivery in `4973b3f6`: `OutSeg::Deferred` keeps the job's source view, materializes only when a buffer recycle needs it, and copies at the final consumer. Ten interleaved pairs of `prof enc-stream-read 9 20 bench/corpus/random.raw 8` read 4202.8 to 6998.9 MiB/s (ratio mean 1.6775, median 1.6835), and eight checksummed `prof enc-stream 9 10 ... 8` pairs read 1269.2 to 1505.4 MiB/s (ratio mean 1.1869, median 1.1769). Controls stay within 1.5 percent and both dump ladders are byte-identical. The raw-block stream wall is closed; the remaining stream work is the parse and schedule, owned by the other open items.

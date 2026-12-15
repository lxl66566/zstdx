---
id: opt-strip-fill-pooled-test
description: The keyed opt strip fill has no in-process pooled sequence test
status: done
priority: 3
type: task
tags: [test, mt, matchers]
created_at: 2026-12-11T08:55:17.159803991Z
updated_at: 2026-12-11T09:48:50.507220048Z
done_at: 2026-12-11T09:48:50.507220048Z
---
`OptStripFill` is per-frame state on the pooled matcher (`opt_strip_fill`, default `Ring` at `reset`), set by `set_opt_strip_fill` in every job path before the first parse. A stale verdict cannot cross a frame today because the reset default is the static R135 bound, but the pooled-state discipline asks for an in-process sequence test and the field had none: `pooled_ladder_sweep` and `pooled_row_geometry` run single-threaded cells at 512 B to 4 KiB, and every existing pooled MT test sits at level 9, so no test encoded a tiled head and then a twinless head at row 16 in one process and compared each against its fresh frame.

The pin landed as `pooled_opt_strip_fill_is_per_frame` (`src/tests/encode_edges.rs`). Level 16 is the ladder's only row whose two bounds differ, and a 5 MiB frame holds two jobs at the row's 4 MiB job floor, so the second job's history strip is the span the two bounds disagree on. A twinless-head `text` frame (the half reach) and a tiled-head `run_mix` frame (the ring) alternate through the bulk MT path, the MT stream core and the ST stream core in one process, and every frame must equal the frame the same entry produces as its first frame on a fresh thread with the process-global worker-state pool emptied first. The tiled frame carries the bytes: it reads 496,050 B and 496,134 once a verdict carried over from the twinless frame reaches it.

Teeth: hoisting the verdict into a thread-local memo, the stale-verdict class this item names, fails the tiled cell at round 0. Dropping the per-frame resolution stays green because the synthetic twinless frame's bytes are bound-neutral at this scale; json's 454 B needs a corpus frame, which the in-tree fixtures cannot reproduce. Recorded in [mt-stream](../../docs/src/dev/perf/mt-stream.md#row-16s-mt-strip-coverage).

Reopen condition: a twinless in-tree fixture whose level-16 frame is bound-sensitive, or a landing that moves the verdict off a per-frame head resolution.

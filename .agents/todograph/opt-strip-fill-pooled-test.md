---
id: opt-strip-fill-pooled-test
description: The keyed opt strip fill has no in-process pooled sequence test
status: open
priority: 3
type: task
tags: [test, mt, matchers]
created_at: 2026-12-11T08:55:17.159803991Z
updated_at: 2026-12-11T08:55:17.159803991Z
---
`OptStripFill` is per-frame state on the pooled matcher (`opt_strip_fill`, default `Ring` at `reset`), set by `set_opt_strip_fill` in every job path before the first parse. A stale verdict cannot cross a frame today because the reset default is the static R135 bound, but the pooled-state discipline asks for an in-process sequence test and the new field has none: `pooled_ladder_sweep` and `pooled_row_geometry` run single-threaded cells at 512 B to 4 KiB, and every existing pooled MT test sits at level 9, so no test encodes a tiled head and then a twinless head at row 16 in one process and compares each against its fresh-process frame.

Next slice: encode `text`-class then `json`-class then `text`-class 32 MiB frames at level 16 through `compress_slice_mt` in one process and require the first and third to be byte-equal, beside the frame `dump --workers 4` produces.

Reopen condition: a landing that adds per-frame state to the pooled matcher, or a pooled sequence test that covers level 16.

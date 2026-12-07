---
id: const-eval-lint-budget
description: Silence the long_running_const_eval warning on the ladder geometry proof
status: done
priority: 3
type: task
tags: [encoder, tooling]
assignee: "null"
created_at: 2026-11-29T16:56:20.883043583Z
updated_at: 2026-12-07T13:59:59.550466292Z
done_at: 2026-12-07T13:59:59.550466292Z
---
`crates/zstdx/src/encoding/match_generator/params.rs` pins the ladder geometry with `const LADDER_ROW_COLLISIONS: usize = prove_ladder_geometry();`. On rustc 1.102.0-nightly the const evaluator exceeds the lint's step budget and prints `long_running_const_eval` on every build of zstdx.

The lint's span sits inside core's `uint_impl!` macro (`ctlz`), so an `#[allow(long_running_const_eval)]` on the const, on the module and on the crate root leaves the warning in place. The attribute above the const has no effect.

Directions to measure: shrink the proof's step count below the lint budget (the comment above the const records the growth to 12444 verdict cells), or move the count check out of const evaluation into a test or a build-time script.Resolution (R132 lane G): the grid walks distinct geometry only, 30 x 53 x 23 = 36,570 cells. A known length clamps a forced window to `min(window_log, src_log)`, so the window axis stops at the cell's own log; the length axis walks one representative per class (the small-src and level-4 thresholds, the unknown length and the widest length). The `#[allow(long_running_const_eval)]` is gone, the relations and the pair walk are unchanged, `LADDER_ROW_COLLISIONS` moves 12444 to 2520 (still exactly 3 x 840), and a clean build drops from 23 warnings to 22 with the const-eval warning gone. Bound: the lint trips between 131,100 and 151,620 walked cells on rustc 1.102.0-nightly, so the grid keeps about 3.6x headroom. Contract in docs/src/dev/perf/matchers.md (R132 section) and docs/src/dev/review/hardening.md.
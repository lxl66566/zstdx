---
id: const-eval-lint-budget
description: Silence the long_running_const_eval warning on the ladder geometry proof
status: open
priority: 3
type: task
tags: [encoder, tooling]
assignee: "null"
created_at: 2026-11-29T16:56:20.883043583Z
updated_at: 2026-11-29T16:56:20.883043583Z
---
`crates/zstdx/src/encoding/match_generator/params.rs` pins the ladder geometry with `const LADDER_ROW_COLLISIONS: usize = prove_ladder_geometry();`. On rustc 1.102.0-nightly the const evaluator exceeds the lint's step budget and prints `long_running_const_eval` on every build of zstdx.

The lint's span sits inside core's `uint_impl!` macro (`ctlz`), so an `#[allow(long_running_const_eval)]` on the const, on the module and on the crate root leaves the warning in place. The attribute above the const has no effect.

Directions to measure: shrink the proof's step count below the lint budget (the comment above the const records the growth to 12444 verdict cells), or move the count check out of const evaluation into a test or a build-time script.
---
id: gungraun-020-reupgrade
description: Re-pin zstdx-gungraun to gungraun 0.20+ once the perf-harness stable-channel resolution bug is fixed
status: open
priority: 2
type: task
tags: [bench, deps]
created_at: 2026-12-08T19:59:50.500138435Z
updated_at: 2026-12-08T19:59:50.500138435Z
---
gungraun 0.20.1 library_benchmark generates the InternalBenchRunMode perf harness, which misresolves on stable/beta rustc (E0425 `__arg`, nondeterministic counts, 1.100/1.101 verified) and compiles clean on every nightly and under RUSTC_BOOTSTRAP=1. zstdx-gungraun is pinned to 0.19.4; re-test with a plain stable toolchain (no RUSTC_BOOTSTRAP) before unpinning, and keep the runner version matched.

2026-12-08: recorded in docs/src/dev/pitfalls/workflow/toolchain.md.
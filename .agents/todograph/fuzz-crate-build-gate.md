---
id: fuzz-crate-build-gate
description: No gate compiles crates/zstdx-fuzz, so a rustfmt-mangled literal left the decode_mt target unbuildable for 11 days
status: open
priority: 2
type: task
tags: [fuzz, ci]
created_at: 2026-12-07T12:21:58.757173226Z
updated_at: 2026-12-07T12:21:58.757173226Z
---
The fuzz crate is its own workspace, so `cargo build`, `cargo test`, clippy and the CI job all skip it. A `cargo fmt` run on 2026-11-26 (c7108291) folded a long escaped `format!` literal into a `\\` continuation, which is a literal backslash followed by a closing quote: `cargo fuzz build decode_mt` has failed to parse since, so no campaign could cover the MT decode staging pool in that window and only the R132 pass noticed.

## Expected gain

Fuzz-target rot is caught at the commit that causes it.

## Blocker

The build needs the nightly fuzzing flags (sancov, ASAN), so a plain `cargo build` on the crate does not exercise a target; `cargo fuzz build <target>` per target is the check. A cheap gate compiles the crate without instrumentation (`cargo check --manifest-path crates/zstdx-fuzz/Cargo.toml --bins`), which parses and type-checks every target and would have caught this class.

## Evidence

- `crates/zstdx-fuzz/fuzz_targets/decode_mt.rs` (the split literal and its comment)
- `docs/src/dev/pitfalls/workflow/fuzzing.md` (the R132 pass)
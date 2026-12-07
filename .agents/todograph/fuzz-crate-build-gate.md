---
id: fuzz-crate-build-gate
description: No gate compiles crates/zstdx-fuzz, so a rustfmt-mangled literal left the decode_mt target unbuildable for 11 days
status: done
priority: 2
type: task
tags: [fuzz, ci]
created_at: 2026-12-07T12:21:58.757173226Z
updated_at: 2026-12-07T12:50:52.900436693Z
done_at: 2026-12-07T12:50:52.900436693Z
---
The fuzz crate is its own workspace, so `cargo build`, `cargo test`, clippy and the CI jobs all skip it. A `cargo fmt` run on 2026-11-26 (c7108291) folded a long escaped `format!` literal into a `\\` continuation, which is a literal backslash followed by a closing quote: `cargo fuzz build decode_mt` has failed to parse since, so no campaign could cover the MT decode staging pool in that window and only the R132 pass noticed.

## Expected gain

Fuzz-target rot is caught at the commit that causes it.

## Blocker

The build needs the nightly fuzzing flags (sancov, ASAN), so a plain `cargo build` on the crate does not exercise a target; `cargo fuzz build <target>` per target is the check. A cheap gate compiles the crate without instrumentation (`cargo check --manifest-path crates/zstdx-fuzz/Cargo.toml --bins`), which parses and type-checks every target and would have caught this class.

## Evidence

- `crates/zstdx-fuzz/fuzz_targets/decode_mt.rs` (the split literal and its comment)
- `docs/src/dev/pitfalls/workflow/fuzzing.md` (the R132 pass)

## Resolution

The gate is `cargo check --manifest-path crates/zstdx-fuzz/Cargo.toml --bins`, run under the shared machine lock as `bench/pass.sh`'s preflight before the pass's release build. The placement follows the repo's structure: the workflows fire on tag pushes only, so a job there reports the rot at release time, weeks after the commit; `bench/pass.sh` is the local driver a contributor runs, and `smoke.sh` is a campaign tool, instrumented and minutes per target. The check takes no instrumentation flags, so it compiles on stable as well as nightly and the crate needs no nightly toolchain to be checked; `cargo fuzz build <target>` remains the instrumented step, nightly-only, for the target a change touches. Measured cost 0.6 s on a warm compiler cache (0.34 s after touching `crates/zstdx/src/lib.rs`), 26 s cold.

Evidence run on the gate as wired, from the repository root: `flock -s /tmp/myflock.lock cargo check --manifest-path crates/zstdx-fuzz/Cargo.toml --bins --target-dir target` reads `Finished dev profile ... in 0.01s`, exit 0. Replayed against `c7108291`'s `decode_mt.rs`, the same check fails in 0.2 s with `error: unknown start of token: \` and `error: could not compile zstdx-fuzz (bin "decode_mt")`, so a folded literal of this class stops the pass.
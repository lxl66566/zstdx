# R152 audit lane 18: reach-band shared row strip prefix snapshots

Scope: the merged-tree landing `8b79b450` (`SharedStripPublish::snapshots`, `SharedRowStripGate::demand`, `fill_row_strip_shared_segment`, `row_strip_snapshot`, `adopt_row_strip_shared`, `mt::compress_slice_mt`'s boundary loop, and the new test pins) read against the encoder invariants and the hardening checklist at base `4dfb906a`. One repo-management defect landed with the commit: the rewritten `description` value in `.agents/todograph/mt-shared-strip-parallel-fill.md` contained an unquoted `: `, so `todograph doctor` failed to parse the item; it is fixed here. The encoder code is clean, and two stale comments from the same landing are corrected. No encoder behavior changes.

## Verdicts

| landing | subject | verdict |
|---|---|---|
| `8b79b450` | prefix snapshot publication and boundary fill | clean: exact grid cut, single-monitor publication, panic/poison wake paths and row-domain adoption all hold |
| `8b79b450` | `.agents/todograph/mt-shared-strip-parallel-fill.md` frontmatter | **holed, fixed**: unquoted colon made the YAML invalid and `todograph doctor` exit 1 |

## Ownership, wakeups and panic protocol

`SharedStripPublish` is the single owner of the publish list and its `upto` keys: the builder pushes `Arc<RowSharedStrip>` under `gate.lock()` in ascending job-start order, and each adopter takes exactly its own snapshot with `swap_remove` under the same lock. Every adopter job `k` requests `p.base + p.len`, which is its job start `k * job_size`, and the loop publishes every `k in 1..n_jobs`; the mapping is bijective, so no adopter can wait for a boundary that will not arrive. A job whose blocks all gate never calls `demand` and reports through `finish_without_demand`; the caller's `await_shared_strip_demand` returns false only once every adopter has finished without demanding. On a build panic the `catch_unwind` arm sets `aborted` under the monitor lock, notifies all waiters, and resumes into `run_caller_builds`, which parks the payload in the pool poison slot and broadcasts it across every monitor. A waiter for a not-yet-published later boundary wakes on the poison check and returns `None` to the stock fill; a waiter for an already-published snapshot still takes it because the snapshot lookup precedes the abort/poison checks. The before-publish panic wake count is pinned by `caller_build_panic_surfaces_and_pool_recovers`; the after-partial-publish path has no dedicated test injection, but the unconditional `aborted = true` arm and demand's poison recheck cover it. Lock order is one-sided (monitor then poison on the waiter side, poison released before `broadcast_poison` takes the monitor), matching the pre-existing prefix-build waiters.

## Segment equivalence and table state

`fill_row_strip_shared_segment` resumes at `(from - HASH_READ).div_ceil(PREFILL_STRIDE) * PREFILL_STRIDE`, which is the first stride-3 grid index the from-scratch fill of the longer prefix would next take, so the first segment's `StripFill::Snapshot` clear plus the later segments' inserts reproduce a whole-prefix fill at every cut; `incremental_shared_row_fill_matches_from_scratch_prefixes` pins aligned and unaligned cuts over a fixture that cycles the row heads past capacity. Because the insert stream is the global stride-3 grid starting at zero, each boundary snapshot depends only on the prefix `[0, upto)` and not on earlier boundary positions, which also keeps the per-job table independent of job-grid cuts. The snapshot clones both the packed entry table and the cycling `row_heads`; the adopter replaces both, keeps the stock-span seed scan (`acquire_seed`), and relies on `arm_job_strip_shared`'s already-run LDM restart, gate replay and latch reset. Row entries store frame-absolute 24-bit positions and the search domain is bounded by the 16 MiB reach, so prefix entries older than the reach wrap and fail the distance/window check or alias to verified in-window positions, the documented row-clamp class; no origin or epoch field needs to cross the adoption. Builder and adopting jobs share level, shape, `bal_head`, `bt_domain`, `opt_strip_fill` and `LdmArming::Job` (the shared arm excludes spf, opt feed, deep LDM, dictionary and donation classes), so table geometry and row counts agree; `tables.clone_from` and `row_heads.clone_from_slice` match those geometries. Snapshot storage is immutable and exactly sized (`HugeBuf<u32>` + `Vec<u8>`), and the only new list is the `Arc` vector, so there is no new mutable slack needing a debug poison wall; no new `unsafe` block lands, and the existing posting-scope raw-pointer contract in `flush_deferred_strip` is unchanged.

## Residual notes

- An adopter that never demands leaves its published snapshot in `SharedStripPublish::snapshots` until the frame's gate drops; the retained set is bounded by the adopter count (normal armed frames consume snapshots as jobs claim). This is a bounded peak-memory note, not a correctness or leak issue.
- The build panic injection test exercises the before-publish arm only; the after-partial-publish arm is covered by code inspection of the `Err(payload)` branch and demand's poison check rather than by a separate injected panic.
- The synthetic `text` corpus differs from the landing record's size because `bench/gen_corpus.sh` tiles this tree's own sources and the encoding files changed in the landing; the synthetic/real shapes independent of the tree (json, skewed, random, zeros, jsonreal, textreal) reproduce the recorded `--workers 8` sizes exactly.

## Gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --workspace --all-targets -j 4` | exit 0; pre-existing warnings in `ldm.rs`, `stream/encoder_mt.rs` and `stream/tests.rs` only |
| `cargo clippy -p zstdx --no-default-features --all-targets -j 4` | exit 0; pre-existing `BALANCED_ROW_REACH` unused import and `ldm.rs` pointer cast only |
| `cargo test -p zstdx -j 4` | 648 lib + 2 decoder_alloc + 14 mt_piece + 1 ignored giant_stream + 25 doctests pass |
| `cargo test -p zstdx --no-default-features -j 4` | 341 lib + 2 decoder_alloc + 23 doctests pass |
| `cargo test --profile paranoid -p zstdx -j 4` | 648 lib + 2 decoder_alloc + 14 mt_piece + 1 ignored giant_stream + 25 doctests pass |
| `zstdx-bench dump --levels balanced --workers 8` | 7/7 frames gated and emitted; jsonreal 2,835,507 B and textreal 10,411,288 B match the landing record; two identical runs diff empty |
| `zstdx-bench dump --all-levels` | 98/98 frames gated and emitted, exit 0 (83 s) |
| `zstdx-bench dump --stream --all-levels --workers 4 --parallel 2` | 392/392 frames gated and emitted, exit 0 (9 m 22 s); an earlier default-width run was terminated at 348/392 under co-tenant memory pressure |
| `todograph doctor --dir <worktree>` | failed before the fix on the unquoted description YAML; exit 0 after the fix |

## Commits

- `0323e5ee` fix(todograph): quote the parallel-fill description value
- `9eddbd50` docs(mt): align the prefix-snapshot comments with the boundary loop

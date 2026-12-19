# R154 audit: the merged landings and the round regression gates

Scope: the merged R154 landings on branch `r154-n` at `3e446395` — `fac6c1e9` (DUBT batch-sort ring hints), `9ec94935` (Linux mirrored-ring streaming window and fallback), `dbb9681e` (balanced-row strip fill floor) and `83f3a58f` (large-window ring refusal and test hardening) — read against the encoder invariants and the hardening checklist. This pass checks memory-safety invariants, debug poison coverage, cross-target cfg paths, pool lifetime and drop, acceptance behavior and doc/comment accuracy. The audit fixes land in `80f65063`; the encoder landings and the test hardening are clean, and the mirrored-ring landing needed the fixes below.

## Verdicts

| landing | subject | verdict |
|---|---|---|
| `fac6c1e9` | DUBT batch-sort child ring hints | clean: the 8-byte pair read stays inside the slot pair, the big-endian half swap matches the sorted descent, and `BT_LOG >= 22` keeps the Near and runtime profiles on plain loads |
| `9ec94935` | Linux mirrored-ring streaming window | **holed, fixed**: ring geometry, reach bound and acceptance hold, but the landing failed the 32-bit Linux check, dropped the `Vec` buffer across resets, bypassed the chain write point and had stale comments and a dead field; the non-Linux cfg warnings, `MFD_CLOEXEC` and the pool teardown path are also fixed |
| `dbb9681e` | balanced-row strip fill floor | clean: skipped grid positions sit beyond every reach for all job scan positions, the row age order is unchanged and shared snapshots stay whole-prefix |
| `83f3a58f` | large-window ring refusal and test hardening | clean: the alias pin follows the mapping probe, the 8 MiB layout pin and the memory-gate release match the ring pool |

## `fac6c1e9`: the batch-sort ring hints

The pair read at `bt.add(2 * (v & bt_mask()))` covers two adjacent `u32` slots; the mask keeps the pair inside the ring, and the unaligned `u64` read is valid on the ring's native-endian storage. The low half is the lower-address slot on little-endian; the `target_endian = "big"` `rotate_left(32)` restores the same low/high mapping before the branch select, matching `find_best`'s sorted-descent form. The prefetch addresses pass through `PackedPos::ring_base(self.bt_mask())`, so the null link (slot 0) only hints the ring base and every other slot stays inside `bt`. The `BT_LOG >= 22` gate folds at compile time: Near resolves at 12 and the runtime profile at 0, so both keep the previous plain loads. The hints precede the ordering compare and only add prefetches; the output stays byte-identical. The target checks cover big-endian Linux (`s390x`), `aarch64`, `i686`, Windows and Darwin.

## `9ec94935`: the mirrored-ring streaming window

The ring period is `page_align(max(cap, block_max) + dict.len() + WILDCOPY_SLACK)` capped at 6 MiB; `cap` exceeds `block_max` for every window, so `period > cap` always and the invariant assert holds. `MirrorRing` asserts `len <= period` and `offset + len <= 4 * period` in every slice entry; the block target is `block_max + 32 <= period`, pending spans stay under `cap + dict < period`, and checksum spans stay inside one block.

The reach floor matches the two-generation layout. Ring `exec_base` is `seg_a_end + end`, so `reach = seg_a_end + end + written + ll`, the same value the wrapped `Vec` path gets from `oLitEnd - virtualStart`. In the first generation `seg_a_end == 0` and `end + block_max <= cap + dict`, so `reach <= cap + dict <= period`. After a wrap `seg_a_end <= cap`, `end + block_max <= cap` and `reach <= 2 * cap`. The minimum source pointer offset inside the mapping is `2 * period + phase - (seg_a_end + end)`, at least `2 * period - 2 * cap + block_max > 0` because `period >= cap + 32`. The maximum destination and source pointer stays below `4 * period`. Accepted valid offsets stay at or below the window, below `period`, so the ring phase is the exact logical source and the acceptance boundary is unchanged. Accepted corrupt offsets past one period are the only layout-defined case: they read aliased newer bytes of the same frame, which is qualified in the perf and bench records.

The pool is a per-thread list bounded by four entries and 32 MiB of periods, keyed by exact period. A matching period replaces the held entry, a larger candidate can replace the largest held entry only when it is smaller and within the byte bound, and every rejected or dropped ring reaches `Drop`, which unmaps. `FlatOut` recycles on reset and on `Drop`, and the test memory gate releases the thread's pool. The pool now uses `try_with`, so a `FlatOut` dropped after the thread-local destructor unmaps its ring instead of panicking.

The fixes applied here: `reset_with_dict` reused the existing `Vec` instead of allocating a fresh one each frame, restoring the pre-R154 capacity reuse on large-window, never-wrapping and non-Linux paths (pinned by `vec_storage_keeps_its_buffer_across_resets`); `switch_to_vec` writes the reset generation chain through `set_generation_chain`; the write-only `dict_total` field is removed and the stale `origin + end - dict_total` and force-growth comments are corrected; the descriptor conversion uses `try_from` instead of a cast that fails `i686-unknown-linux-gnu` under `deny(trivial_numeric_casts)`; the memfd passes `MFD_CLOEXEC`; and the ring-only locals moved under `cfg(target_os = "linux")` to clear the non-Linux warnings.

Debug poison: no new wall is added, for the same reason the R150 audit recorded for the flat window. The block target is the next write destination, so the slack is legally written; the read side is bounded by the reach check and the slice span asserts. Pooled ring pages are not a residue input for accepted reads: every accepted source sits at or above `prev_origin >= 0` and below the write cursor, so its logical position was written in this frame, and the only reads past the cursor are wildcopy overshoot bytes the later output overwrites.

## `dbb9681e`: the balanced-row strip fill floor

`strip_fill_floor(last)` aligns the reach tail up to the stride grid, so every skipped grid position sits below `floor` by one or more strides. A job's scan positions start at `base + data.len()` while the fill's insert bound is `len - HASH_READ`, and the scan reaches no further than `reach`; the minimum distance from any scan position to any skipped grid position is `len - (floor - stride) = reach + HASH_READ + stride - delta` with `delta <= 2`, at least `reach + 9`, so every skipped position fails the row search's reach test for every scan position. For the prefix it does cover, the row's cycling head keeps the newest entries in insert order; skipping older inserts leaves unused capacity slots after the live age order, which a tag-0 search skips as the zero sentinel and any other tag rejects by tag. The observable candidates, their lengths and the emitted bytes stay identical.

The row grid fill uses the floor only for `FillGrid::Strip` with a non-snapshot fill; `fill_row_strip_shared_build` keeps `StripFill::Snapshot` at zero and `fill_row_strip_shared_segment` resumes through `row_grid_fill` without a floor, so incremental prefix snapshots keep their exactness contract. Dictionary grids still start at zero. The new fixture `row_strip_floor_preserves_reachable_candidates` crosses an 18 MiB strip against the 16 MiB row reach and compares full and floored search results on dead and live body copies. The row tables are exactly sized and the fill adds no unsafe access, so no new poison wall applies.

## `83f3a58f`: the large-window refusal and test hardening

The Linux alias pin probes `ring_mapping_available(3168)` before choosing between the intact-history and wrapped-ring byte relations, so a mapping failure takes the `Vec` fallback branch instead of failing falsely under the ring expectation. The added `large_window_uses_vec_storage` pin covers the 8 MiB window's cap over the 6 MiB ring ceiling, and `release_window_pool_for_tests` is called from the test memory gate's pinned-pool release. The refusal record and measurements match the lane I patch set. No further issues found.

## Parallel-lane boundaries

This audit changes only `crates/zstdx/src/decoding/flat_buffer.rs` and `crates/zstdx/src/decoding/mirror_ring.rs` plus the two decoding record lines. The merged `match_generator`, `stream` and `mt-stream` paths are untouched by the fixes, and no unmerged decoding, Huff0 or FSE lane files are modified.

## Residual notes

- Corrupt frames can have accepted offsets beyond one ring period because the generation-pair reach can approach `2 * cap`; those reads land on aliased newer bytes of the same frame. Valid frames stay at or below the window and below the period, and the acceptance boundary is unchanged.
- `cargo test --profile paranoid -p zstdx` ran the full lib suite twice and failed only the pre-existing scheduler-sampling test `encoding::ldm::tests::the_fill_registration_spans_the_scan` (`the fill finished without holding its registration`); the test passes alone and its own comment records that concurrent libtest scheduling can deschedule the sampler. The debug, release and no-default-features suites are green.
- The final-binary rerun of the 392-frame stream dump reached 380/392 frames with no content differences before a co-tenant memory pressure kill; the full 392/392 run on the candidate binary before the two compile-only portability fixes was diff-empty against the base binary, and the final binary's bulk dump rerun was diff-empty. The ratio sweep ran before the same compile-only fixes; its 120 cell sizes are deterministic and matched the base binary line for line.
- `todograph doctor` still reports one pre-existing issue: `r153-opt-const-profiles` has a 168-character description against the 160-character limit. The workspace's remaining open items (33, 42, 43, `r146-dll100-best-body-wall`, `tree-row-descent-codegen`, `r154-large-window-ring-refusal`) carry the R154 records and stay open.
- The release build carries one pre-existing warning in `decoding/mt.rs` (`staging_put` unused `mut`), outside this audit's diff.

## Gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo build --release -p zstdx-bench -j 4` | exit 0; one pre-existing `mt.rs` `unused_mut` warning |
| `cargo test -p zstdx -j 4` | 659 lib + 2 `decoder_alloc` + 14 `mt_piece_decode` + 25 doctests pass; `giant_stream` 1 ignored |
| `cargo test -p zstdx --no-default-features -j 4` | 348 lib + 2 `decoder_alloc` + 23 doctests pass |
| `cargo test --release -p zstdx -j 4` | 654 lib + 2 `decoder_alloc` + 14 `mt_piece_decode` + 25 doctests pass; `giant_stream` 1 ignored |
| `cargo test --profile paranoid -p zstdx -j 4` | 658 lib pass, 1 failed (`the_fill_registration_spans_the_scan`, pre-existing flake); solo rerun 1/1 pass |
| `cargo check -p zstdx --target s390x-unknown-linux-gnu \| aarch64-unknown-linux-gnu \| i686-unknown-linux-gnu \| x86_64-pc-windows-gnu \| x86_64-apple-darwin` | exit 0 each |
| `zstdx-bench dump --all-levels` vs base `da9b8fd8` binary | 98/98 frames; `diff -rq` empty |
| `zstdx-bench dump --stream --all-levels` vs base binary | 392/392 frames on the candidate binary; `diff -rq` empty; final binary rerun 380/392 matched, interrupted by co-tenant memory pressure |
| `zstdx-bench ratio` vs base binary | 120 cells; geo-mean +4.03% on both; all cell sizes identical; wall 61.7 s vs 56.7 s |
| `zstdx-bench parity --cases 2000 --mt 2,4` | 2029 cases; 0 hard divergences, 37 oneshot-asymmetry, 16 block-cap; `PARITY OK` |
| `todograph doctor` | 1 pre-existing issue (`r153-opt-const-profiles` description length) |

## Commits

- `80f65063` fix(decoding): harden the mirrored ring and Vec window fallback

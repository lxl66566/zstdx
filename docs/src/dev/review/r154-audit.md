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

- `80f65063` fix(decoding): harden the mirrored ring and Vec window fallback<<<<<<< ours

## R154 lane R: lane M's resident row tables and shared strip build

Recorded 2026-12-17 (R154 lane R). This pass audits `c64dcec6` (`perf(encoding): keep MT row tables resident and cheapen shared strip build`) against the encoder invariants and the hardening checklist: `reset_balanced` / `reset_frame`, the unreset state takes, `SHARED_ROW_SPARE`, `publish_row_strip_snapshot_move` / `row_strip_snapshot_move`, `row_grid_fill_shared` at `SHARED_PREFILL_STRIDE = 4`, and `flush_own_strip`'s head clear.

**Verdict: clean, with one regression pin and a doc wording fix.** No memory-safety or pooled-residue defect was found in the landing.

The kept row pair is cleared, adopted, or rebuilt before every read. A plain row job arms `DeferredKind::Own`, whose `flush_own_strip` clears the full row table and the cycling heads before `row_grid_fill_at` and `acquire_seed`. A shared adopter replaces both through `adopt_row_strip_shared`, and an aborted or poisoned shared job falls back to the same `flush_own_strip`. A job whose blocks all gate never touches a table, and its deferred borrow dies at `reset_frame`. Frame resets keep the row pair only when the previous and incoming parameters share the same row strategy, hash log, and window; a chain frame, another strategy family, a level change, or any other resize goes through `HeadTables`' paired resize entries and starts from a zeroed buffer. `reset_balanced` applies the frame-head verdict once, matching the old reset-then-`consider_balanced_store` parameters and clearing the pending attempts verdict as the resolve did. The `Row` strategy's invariant that `HeadTables::second == buf.len()` holds on every allocation, rebuild, `rehead`, and restore path, so `clear_table(self.tables.heads_mut())` covers the whole packed table.

The snapshot ownership paths are sound. `row_strip_snapshot_move` swaps the builder's live `HeadTables` and `row_heads` into the snapshot and takes the spare pair into the builder, so each allocation has one owner and moves without a copy or double free. The spare filter checks both table length and head length, which fixes the row layout for a power-of-two hash log; a mismatched spare falls back to the copy form and the old pair drops. `publish_row_strip_snapshot_move` drops the queue lock around the move, so no adopter can hold a reference into either pair. `SHARED_ROW_SPARE` is one thread-local spare pair seeded into the next armed frame's queue; the spare is fully overwritten by `reuse_from` and `clone_from_slice` before an adopter can read it, or becomes the builder's resident pair and is cleared by the next frame's fill. Timing only chooses whether the last boundary moves or copies; every boundary's bytes depend only on the prefix grid. `clear_row_strip_spare_for_tests` is wired into the memory gate's `release_pinned_pools`, and a thread's spare drops with the thread.

`SHARED_PREFILL_STRIDE = 4` keeps the incremental boundary contract: `row_grid_fill_shared` resumes at the smallest multiple of four at or above `from - HASH_READ`, the next index a from-scratch fill of the longer prefix would take. The existing incremental-prefix test pins cuts against from-scratch fills and the level-9 stream and bulk gates confirm worker-count determinism where the grid is fixed. The recorded size trade reproduces exactly: the 98-frame bulk w8 dump moves only `jsonreal.raw.l9.zst` 2,835,507 to 2,842,022 B (+0.230 percent) and `textreal.raw.l9.zst` 10,411,288 to 10,433,940 B (+0.218 percent), the other 96 frames diff empty against base, the 98-frame single-threaded dump diffs empty, the 120-cell core ratio sweep and the real-shape w4/w8 cells are unchanged, and the stream level-9 dumps at w4 and w8 diff empty against base.

No new unsafe block is added. The new items are std-gated where they touch `thread_local` or the shared monitor; `reset_frame` and `reset_balanced` compile on the no-default surface. Table buffers and the head vector are exactly sized, so no new slack poison wall applies; the owned-window wall is unchanged. Cross-target checks pass on s390x, aarch64, i686, Windows, and Darwin.

**Fix.** `flush_own_strip`'s added head clear had no direct regression test. `shared_abort_fallback_clears_stale_row_tables_and_heads` seeds a reset-balanced driver with a filled row pair, arms an aborted shared gate, and checks the fallback lands the fresh driver's tables, heads, and seed. The perf and todograph wording was tightened from "every bulk and stream pooled state" to a pooled bulk-MT or stream-MT job state on a repeated row geometry; the single-threaded slice and stream cores still reset through the chain default.

**Gates.**

| gate | result |
|---|---|
| `cargo test -p zstdx --lib -j 4` | 666 passed |
| `cargo test --profile paranoid -p zstdx --lib -j 4` | 665 passed, 1 failed (`encoding::ldm::tests::the_fill_registration_spans_the_scan`, pre-existing scheduler flake); solo rerun 1/1 pass |
| `cargo test -p zstdx --no-default-features -j 4` | 352 lib + 2 integration + 23 doctests pass |
| release targeted filters `row_strip`, `shared_row_strip`, `pooled_job_strip_deferral` | 8 + 3 + 1 passed |
| `cargo fmt --all -- --check` | clean |
| `cargo check -p zstdx` cross targets | s390x, aarch64, i686, x86_64-pc-windows-gnu, x86_64-apple-darwin exit 0 |
| 98-frame `dump --all-levels --workers 8` vs base `zstdx-bench-base` | only jsonreal/textreal l9 moved; sizes match the recorded trade |
| 98-frame `dump --all-levels` single-threaded vs base | diff empty |
| `dump --stream --levels 9 --workers 4` and `--workers 8` vs base | both 28-frame sets diff empty |
| `ratio --no-ref --parallel 4 --mt-workers 4` | 120 cells identical to base |
| `ratio --no-ref --shape jsonreal,textreal --level balanced --mode bulk-mt` | w4 and w8 both 2,842,022 / 10,433,940 B |
| `emitframe --level balanced` jsonreal/textreal w4/w8/w16/w8 repeat | sha256 `0259c989...` and `5431b8f2...` stable |

**Residual notes.** The serial 7.34M grid inserts and six snapshot copies plus the last move remain the build's wall residue, as recorded in the landing. The full release lib suite was cut by the command timeout during this audit; the paranoid profile covers the same release codegen with every debug wall enabled, and the targeted release filters above pass.
||||||| original

=======

## Lane S: dictionary restore diet integration audit

Scope: the merged lane P landing `600dbe00` (original `cae4a595`) on top of lane M's resident row tables `c64dcec6`. The audit checks the token and fill-cache integration against the encoder invariants, the pooled-state sequences and the dictionary and small-payload gates.

Verdict: clean. Lane P's `gates.rs`, `parse_btlazy.rs`, `dictionary.rs` and `dict_test.rs` files are byte-identical to `cae4a595`. The merge moved P's reset hunks into lane M's `reset_frame`, which serves both `reset` and `reset_balanced`, so no bump or cache reset was lost. No product code changed in this audit; the new test `seed_image_tokens_advance_on_window_and_probe_writers` pins the writer coverage.

### Token coverage

`win_gen` advances on every writer that can change the captured window prefix: `reset_frame`, `load_dictionary`, both `apply_level` capacity branches, `block_tail` compaction and the copy branch of `restore_seed_image`. `probe_gen` advances on every gate-probe writer: the `reset_frame` zero fill, `seed_gate_probe` (including the dictionary-load replay), one `skip_if_incompressible` pass and `restart_shrunk`, and the copy branches of the restore. Remaining `win` and `probe` mutations are tail staging past the captured prefix, debug poison margins and the restore copies themselves. `adopt_window` only sets the borrowed view; no seed-cache state enters a borrowed-window path, and `restore_seed_image` restores `ext` to `None`.

### BtLazy fill cache

`reset_frame` and `load_dictionary` clear `dict_btlazy_fill` with `dict_btlazy_allowed` and `dict_keep`; `canonicalize_for_seed_capture` sets the allowance only for the BtLazy small-src skip shape. A restore sets `dict_btlazy_allowed` and `dict_keep = image.pos` and keeps the cache only for that skip shape. `BtlazyDictFill::covers` checks the tree width, target, head-table length and ring length, and the fill reads only `win[..keep]` at positions below `keep - HASH_READ`, so the cached bytes are a pure function of the restored dictionary prefix and table geometry. The pooled dictionary, stream-core plain interludes, `FrameCompressor` reuse, key-length class and width-flip tests all pass.

### Gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo test -p zstdx -j 4` | 665 lib pass, 1 failed: the recorded pre-existing `encoding::ldm::tests::the_fill_registration_spans_the_scan` scheduler flake; solo rerun 1/1 pass; the new token test passes debug and release targets |
| `cargo test --release -p zstdx -j 4` | 661 lib + 2 `decoder_alloc` + 14 `mt_piece_decode` + 25 doctests pass; `giant_stream` 1 ignored |
| `cargo test --profile paranoid -p zstdx -j 4` | 666 lib + 2 `decoder_alloc` + 14 `mt_piece_decode` + 25 doctests pass; `giant_stream` 1 ignored |
| `cargo test -p zstdx --no-default-features -j 4` | 352 lib + 2 `decoder_alloc` + 23 doctests pass |
| 1,898-cell dictionary fixture sweep vs base `b98ac112` binary | 1,898 cells; 0 mismatches |
| `zstdx-bench dump --all-levels` vs base `b98ac112` build | 98/98 frames; `diff -rq` empty |
| `zstdx-bench dump --stream --all-levels` vs base stream hashes | 357/357 emitted frames match the base SHA-256 set; the run was killed at 357/392 under co-tenant memory pressure, leaving 35 deep real-shape and late-level frames unemitted |
| dictionary probe 4 KiB json over 110 KiB formatted dict, 5 position-balanced rounds on core 16 vs base `b98ac112` | L1 14,948 to 9,922 ns (-33.6%), L3 26,100 to 22,275 (-14.7%), L9 154,255 to 92,442 (-40.1%), L13/L15/L19 flat within 1% |
| plain `small` 1K and 4K json/text at levels 1 and 9, 3 alternating rounds on core 16 | base and merged medians within 1.4% on every cell |

The recorded lane P gains hold on the merged tree: L1 -33.6% against the recorded -35%, L3 -14.7% against -15%, L9 -40.1% against -41%. The level 13, 15 and 19 cells stay at the swapped opt row's parse cost as P recorded.

Residuals: the merged stream dump did not complete its last 35 frames because of the co-tenant kill; P's own base and candidate stream dumps matched on all 392 frames. The pre-existing `mt.rs` `unused_mut` and the lane M `super::HASH_READ` qualification warning sit outside this audit's diff.

## Lane S commit

- `test(dict): pin seed-image token writer coverage`
>>>>>>> theirs

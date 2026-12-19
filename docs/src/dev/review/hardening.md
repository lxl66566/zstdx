# Encode-path hardening

This page records the structural answer to the three bugs found in the [encoder edges](encparity.md) review. Each recent memory-safety bug fell into one of three classes, and each exposed a blind spot of an existing gate. The round built one wall per blind spot, zero-cost in the shipped release profile, and added the fuzz dimension that catches pool-residue bugs, which fresh-process replay cannot see.

## Blind spots

An overread past a buffer's logical length that lands inside its allocation is invisible to ASAN. Paired or derived state stored as independently writable fields can desync, as `tables.len()` and `second` did. A u64 cursor subtraction wraps under release codegen while debug overflow checks pass through a different execution path.

## Walls

### Compile-time types

`IdxRange` provides wrap-proof spans for same-domain cursor arithmetic. Every fill bound, rep-tail scan bar and `insert_max` producer goes through it, or carries a proof comment or loop-bar invariant; per-byte scan loops keep naked arithmetic under their bars.

The merged sequence add width is pinned in `seq_codes`: a `const _` grid over every LL/ML base pair fitting one block asserts `ln + mn <= 31`, so the block encoder's per-field split push (`push_add`) is sufficient under the w27 offset cap, and `hot_push_raw` debug-asserts the 56-bit payload cap at entry.

The btlazy selection's absent candidates are unrepresentable since 2026-10-24. `Found`'s two argmaxes are `Option`s, `Scored` pairs the literal-offset candidate and its score, and the driver's incumbent is an `Option<Scored>` destructured at the lazy bar. Every construction site guarantees `len >= MIN_MATCH`, pinned by `scale_value`'s assert. Gungraun reads best json and text at -0.7% and -0.6% Ir at byte-identical dumps.

The tree matchers' stored entries are their own domain since 2026-10-31. `PackedPos` wraps the u32 the DUBT heads and ring and the opt tree hold, with packing, resolving and ring-slot derivation as methods, so a stored value cannot stand in for a ring index or absolute position. The trees differ on purpose: the DUBT ring is keyed by the packed value, the opt tree by absolute position (`Finder::ring_base`). Gungraun reads best at -0.04% to -0.05% Ir and opt/ultra flat at byte-identical dumps. Typing `insert_dubt1`'s chain-link local instead of only its pack/unpack crossings re-rolled the inlined body's register allocation at +1.4% Ir on json.best, so that local keeps the raw slot value.

The matcher resolve sites carry admitted distances as `NonZero` since 2026-10-31: chain walk, row scan and LDM convert after admission compares that already reject zero (`dist - 1 < reach`, `dist == 0 || dist > window`). Conversions fold into the compares they follow; every gungraun tier reads flat at byte-identical dumps.

The `LdmSeq` offset joined the `NonZero` set on 2026-11-03, and only repcode history stays plain u32, because the decoder-side offset history owns that boundary. The field converts at the bucket scan's single production site: admission proved nonzero and the row window's 27-bit clamp makes the u32 narrowing lossless, so an `unsafe` conversion behind that proof stores `NonZero<u32>` at zero cost. Consumers unwrap at boundaries, covering fast/dfast gap scans, chain/row/btlazy wholesale emissions and the opt cursor's candidate load. The opt cursor's `active` tuple keeps a raw u32 from that load to the `Match` store because typing the tuple re-rolled `LdmCursor::add` inlined codegen at +0.14% to +0.78% Ir on opt rows. Gates: bulk and stream dump ladders byte-identical; gungraun flat on fastest, fast and balanced, -0.25% to -0.36% on opt, -0.36% to -0.75% on ultra, +0.03% to +0.13% on best, a placement residue with the tier sum better.

The chain and row searches take their scan position as a `WinPos` domain since 2026-11-03. It carries the absolute position and the window base, so the window-index form exists only as a derivation off one constructor. Bodies destructure to raw locals at entry. Gungraun reads balanced bulk rows and stream-encode cells at identical Ir except text stream at -0.0004%, over byte-identical dumps.

The insert helpers' `idx`/`abs` pairs joined the same domain the same day. `insert_at`, `put_both`, `insert_linked_at` and the two dictionary backfills take a `WinPos` plus the fast/dfast tables' `fast_shift` epoch; the chain helpers take the position alone, so the packed value exists only as `pos.abs() - shift` inside the two fast/dfast helpers. The `- shift` callers spelled themselves folded into the helpers; the misses included the chain parse's dictionary catch-up, its 512-byte fill and `insert_covered`'s `put!` macro. The covered-fill and fast/dfast fill loops hoist one `WinPos::new` per iteration or grid position and stay byte-identical. Gates: both dumps byte-identical, gungraun flat on fastest, fast and balanced, best +0.003%, and opt a further -0.43% to -1.13% Ir from the folded subtraction.

The decoder side's offset resolution carries `NonZero` since 2026-11-03. `do_offset_history` returns `Option<NonZero<u32>>`: a wire value past the +3 bias resolves provably nonzero through an `unsafe` conversion, and a repcode resolving to zero is the malformed-dictionary class, named by `None` for every caller. The staged executor's inline selector resolves straight to `NonZero<usize>` past its zero check, and its cold path's resolved-and-nonzero contract became the parameter's type. A differential test drives `execute_blocks` over the full repcode grid (both ll0 flags, wire values 1 through 7, three seed histories including a zero-seeded one) against a `do_offset_history` reference, closing the pin gap from the sequence-loop review. The flat ST loop's inline rotation keeps end-to-end-only pinning. Gungraun covers the reachable boundary cells; the staged executor has no single-threaded cell.

### Compile-time structure

`HeadTables` puts `tables` and `second` behind private fields with one mutation entry per resize shape, making the desync class unrepresentable.

The bit writer's published length and reserve baseline are one value since 2026-12-10. `BitWriter` keeps no byte index: published length is the output buffer's length and the index derives from it plus pending bits. Batched loops reach the buffer only through `HotWriter`: `enter` hands out accumulator and entry position, `reserve` covers the loop's span from the loop's own position (the `Vec::reserve` baseline is the published length, which the loop has not reached yet), and `publish` lands the end in length and accumulator together. `out()` used to hand out `&mut Vec<u8>`, so a loop could reserve from the published length while its stores addressed a position ahead of it. The five reserve sites each recomputed the delta by hand: `write_uniform4_bulk`'s bulk store needed the subtraction, and the other four were no-ops only while the loop's position equalled the published length. This closes the recorded reserve-against-len bug in [pitfalls/encoding](../pitfalls/encoding/memory-safety.md). Two in-process sequences pin it: `hot_reserve_covers_the_loop_position` runs 64 reserve-and-store rounds over one writer, and `index_reports_the_published_length` walks scalar, cold-path and flush publishes.

### Compile-time constant proof

The ladder geometry in `params_for_*` and `adjust_params` is `const fn`. A `const _` walk over level 0..=22 and src_log 2^10..=2^27 asserts every relation `resize_tables` relies on. A pair walk pins `LADDER_ROW_COLLISIONS`, the same row count at different hash logs and the precondition of the third defect in [encparity](encparity.md), and the Row arm cites it. A bad ladder edit fails the build. The walk covers distinct geometry only: 36,570 cells, one length representative per class and the windows that class can clamp. Verified live with a corrupted row and a shifted hash, both tripped.

### Debug detection

Poison margins live in `encoding::poison` under `cfg(debug_assertions)`. They cover the owned streaming window, with a fill at `block_tail` staging and asserts at block commit and call exits. They also cover ST and MT stream cores' `staged`, `output`, per-job and donation slack, the LDM split staging batches and the pooled `BlockScratch` staging. An intra-allocation touch past a logical length panics with a checkpoint name. Overrun asserts also pin each parse site's staging reserve; the ultra seed parse stages a wider span into the block literals buffer, and its own reserve keeps the 8-byte literal stores inside the allocation.

### Release-codegen detection

`[profile.paranoid]` inherits release and enables `debug-assertions` and `overflow-checks`, so walls and overflow checks run over release codegen where wrap bugs manifest. CI job `.github/workflows/paranoid.yml` runs it, and the paranoid dump is byte-equal to release.

### Fuzz dimensions

`encode` and `encode_stream` walk a multi-payload ladder of `[level, opts, k, chunks...]`, with chunk i at level `(level+i)%23` through one thread, so pooled carryover is a fuzz dimension. The artifact walker runs forward and reverse in-process. `pooled_ladder_sweep` pins every level pair at the `adjust_params` clamp boundaries. The sweep found two pre-existing MT bugs every prior gate missed.

## Bugs fixed

Both reproduced on the pre-hardening base and sat in the flush and short-window corner no prior gate drove.

`run_inline_job`'s view was anchored at the buffer instead of the strip head. The inline twin sliced `buf[..hi - buf_base]` while its `first` counts from `strip_lo`, every posted job's convention. After a mid-stream flush under a window shorter than the flush offset, with a forced window_log of 9 or 10, the whole post-flush span re-encoded stale earlier bytes. The frame still decodes, and only a checksum or byte compare catches it, so this was silent corruption without a checksum.

A flush-regridded Growing-grid post could cross its epoch end. `post_ready` computed `end = job_start + epoch_size` against a gate keyed on the epoch boundary, and a mid-epoch flush parks `job_start` where the two disagree. Release would freeze a view reading bytes that were never staged. `post_job`'s debug assert caught it under the walls. Mechanisms are in [pitfalls/encoding](../pitfalls/encoding/memory-safety.md); fixes are no-ops on untouched grids and the dumps are byte-identical.

## Gate numbers and coverage gaps

- Tests with every wall armed: debug 416+12+21, release 411+12+21, no-default-features 240, zstdx-cli 99, paranoid 416+12+21.
- Dump byte differential against pre-round base is byte-identical for bulk and stream `--all-levels` grids. The two MT fixes sit off the dump lattice and tests pin them.
- gungraun Ir against base reads +0.004% for fastest json (flat) and +0.438% for balanced json, decomposing to `HeadTables` accessor placement on the once-per-parse chain path. A semantically identical rep-tail body swung about 3% Ir either way without executing, a placement effect; the landed shape keeps the base loop and clamps post-emit in `68c0d81c`. A wall A/B closed the residue on 2026-10-24: four order-swapped interleaved `prof enc 9` runs on json gave a base median 155.5 against 159 MiB/s for HEAD, every pair favoring HEAD.
- Fuzz smokes under ASAN ran `encode` 15,366 runs and `encode_stream` 4,300 runs with zero findings.
- Poison overhead took the debug suite from 54.0 to 65.2 s; the sweep takes about 1 s for 966 cells with option bits rotated one per cell. Release is unaffected and `nm` on the release rlib shows zero wall symbols.

Coverage gaps: the committed-length to staged-end zone of the owned window is caller-live by `frame_compressor`'s pre-split carry convention and cannot be poisoned without a caller-contract change, though full-block commits still land the wall past block end. The block_enc bitwriter's `hot_push_raw` writes past the semantic end inside its reserved span, documented discipline. The MT accumulate buffer's spare is the read pump's destination. LDM tables and buckets and matcher hash, row and tree tables are exact-sized. Bulk input slices are caller-borrowed and ASAN-visible at the allocation end. `parse_chain`'s `next - 512` wrap is flagged byte-load-bearing with a do-not-fix note in `29d8399b`. Poison asserts fire at checkpoints, so a touch whose evidence is legitimately overwritten before the next checkpoint escapes; checkpoints sit at every staging boundary.

## Historical bugs and their walls

| Historical bug | Wall |
|---|---|
| reserve baseline, len against pos | one length plus `HotWriter`'s reserve-and-publish entry |
| HASH_READ tail lockstep and catch-up fill margin | poison, window past logical end |
| insert_max underflow, `(end-p)&1` peel, rep-tail bars | IdxRange, empty-span floor |
| dist-0 self-compare | wrapping-resolve helper |
| origin sentinel phantom | coordinate-cap invariant, landed with the epoch roll |
| `second` and `tables.len()` desync | HeadTables plus const collision count |
| head-link induction break | pooled tests, landed with encoder-edge round |
| exit-contract divergence | skill checklist, not cheaply typeable |
| MT inline view and epoch straddle | poison sweep and pooled sweep |
| merged add width past `hot_push_raw`'s 56-bit cap | per-field split push, `seq_codes` const grid, entry debug assert |
| finish's last-block patch over drained bytes | `out_read` guard on the patch arm, empty-block fallback |

Follow-ups: the balanced-Ir placement residue is closed by the wall A/B. The compile-time menu is fully landed: `PackedPos`, admitted-distance `NonZero`, `LdmSeq` offset, `WinPos` scan position with insert helpers, and decoder-side resolved-offset `NonZero`. Enum rep-bases over `Match::off` are declined on width: a safe enum over the four-way domain sizes at 8 bytes even with a `NonZero<u32>` payload because one niche folds one unit variant, so `Match` grows 8 to 12 bytes and the opt DP's matches array 32 to 48 KiB. The only width-neutral encoding is hand-packing into the u32 wire value, which the +3 bias already is. The unpoisonable carry zone and the `-max_len` campaign above 4096 stay open; the `encode_stream` part is closed.

## Commits

- 8e9e7e11 enc: debug poison-margin helpers
- 29d8399b enc: wrap-proof IdxRange for matcher span arithmetic
- 1b005bdc enc: HeadTables owns the fused head/second table pair
- 659e465d enc: poison margins on the owned streaming window
- 8a99388c enc: const proof of the ladder's table geometry
- 68c0d81c enc: keep the rep-tail loops' base shape under the wrap clamp
- 827f77d3 / 7ccf6e5e / 97e63721 / b323d67b enc: poison walls over ST/MT stream cores, ldm staging, block scratch
- d641e06c test: poison-wall sweep over both cores and the level ladder
- a54737e4 fix: anchor the mt inline job's view at the strip head
- c248f074 fix: clamp a flush-regridded growing-grid post to its epoch end
- 4f0eef59 fix: link std in the poison helper's no-default-features tests
- 60f37fa5 fmt: zstdx-fuzz targets
- b75081a6 fuzz: encode target walks multi-payload pooled level ladder
- 4d73e225 test: pooled ladder sweep at the adjust_params clamp boundaries
- 16b1209e fuzz: encode_stream target on the multi-payload ladder layout
- 5bb703e0 build: paranoid profile + CI job running it
- merges 4fdc6016 / cb2f1154 / e2e3a536

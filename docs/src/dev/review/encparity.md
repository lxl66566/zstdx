# Encoder edges

This page records the audit of the encoder emit path and the defects found by the `encode_edges` differential suite and extended `encode` fuzz target.

## Scope

A wire-format audit covered the emit chain and found nothing: `seq_codes` LL and ML ladders and merged add-bits packing, `frame_header` FCS and dictID field classes plus the under-256 FCS drop on windowed frames, `block_header` 21-bit size caps, `block_enc/compressed.rs` literals size formats, FSE table-mode selection, backward-interleaved sequence encode and hot-path reserves, `levels/fastest.rs` raw fallback and block-size guard, `frame_compressor.rs` single_segment rule, emit split and reach-probe donation, and `do_offset_history` against `ZSTD_updateRep` including the repCode==3 pseudo-slot. The empirical half, `encode_edges` plus the extended `encode` fuzz target, found three defects within about 25 minutes of fuzzing.

## Defects fixed

- `RowEmit::emit` in `parse_row.rs` could clamp `insert_max` below a match's start. The one-ahead rep probe and rep continuation start matches inside the final HASH_READ span, so `end_abs - from` wrapped. Debug builds panicked; release builds ran peel and fill loops over about 96 positions whose row hash reads 8 bytes past the window. A guard now returns the post-match cursor when `from >= end_abs`, with no fill, because those positions leave no table entries and the scan tail never searches one.
- `rep1_row` and `rep1_chain` read past the window at exactly MIN_MATCH bytes of block left. `read4`'s fourth compare byte lies past the window, the next block's first byte mid-frame and foreign memory at the tail. `rep1_row` also row-inserted the probe, and `row_hash_at`'s masked u64 load reads HASH_READ bytes, an 8-byte overread at unaligned tails. Both now use a bounded 3-byte head compare at the tail, and the row insert is skipped when `pidx + HASH_READ > win.len()`.
- The `resize_tables` Row branch in `mod.rs` lost the head-table span. The Row family keys its keep decision on row count alone, but two row levels share a row count at different hash logs once the source-length clamp shrinks the head table: level 10's rowLog 5 at srcLog 11 and level 5's rowLog 4 at srcLog 10 both give 128 rows, and stock logs 7 and 8 against 11 collide the same way. The kept-rows branch resized `tables` while `second` still named the old span. The per-thread pooled bulk state carried the stale pair into a later Fast frame, whose heads-kept truncate cannot grow, and `parse_fast` sliced `tables[..second]` past the buffer with `range end index 4096 ... length 2048`. `second` now follows the head span and `debug_assert!(second <= tables.len())` guards the resize exit.

All three are reliability bugs causing panics or out-of-bounds reads. Every emitted frame decoded before and after, so there was no silent corruption.

## Verification and pitfalls

Each crash input replayed clean under ASAN. A 10-minute ASAN session on the extended target ran 1,256,670 runs with no findings; the earlier `crash-6532` stop was rss-limit creep at 4096 MB and the artifact passes replay. Long sessions want `-rss_limit_mb=8192`. The byte differential compared `dump --all-levels` and `dump --stream --all-levels` between pre-fix and post-fix builds and both grids are byte-identical. Gates were zstdx debug 407, release 406, no-default-features 234 and zstdx-cli 91.

- A crash artifact whose input passes standalone points to pooled state. The per-thread bulk pool carries `tables` and `second` across calls, so poisoner and victim are different inputs in one thread, which fresh-process replay cannot see. `encode_edges::pooled_row_geometry` with level 10 at 1500 B, level 5 at 750 B, then level 1 at 1500 B reproduces the exact 4096/2048 panic before the fix. This follows the pooled-residue discipline in [pitfalls](../pitfalls/encoding/memory-safety.md).
- The row matcher re-implements every chain fill and emit contract. Chain tail-margin fixes, the HASH_READ fills and inclusive-`insert_max` empty-range guard, must be mirrored in `RowEmit` and `rep1_row`; two of the three defects are the row twins of recorded chain pitfalls.

Open items: the `encode_stream` fuzz target still runs the old option surface and should take the ladder and options like `encode`. The fuzz ladder compresses payloads of at most 4096 bytes, the libFuzzer default `max_len`; a `-max_len=` or dict-seeded campaign would reach the multi-block window and adoption edges.

## Commits

- b7964afb fuzz: encode target walks the level ladder and option surface
- 67442a5b enc: bound row-tail rep reads, guard row emit's clamped span
- e88a0755 enc: keep row head-table span in lockstep on rows-kept resizes
- eb812386 test: encoder edge differential against the reference libzstd

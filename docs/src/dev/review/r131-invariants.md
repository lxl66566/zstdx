# R131 review: the engine landings against the invariants

Scope: the round's engine landings read against `zstdx-encoder-invariants` and the poison-wall protocol — the compare run's word prime (`2632fe00`, `encoding/opt.rs`), the tree descent's distance-domain resolve (`861bd08e`, `encoding/dubt.rs`), the pledged publisher's single-scan segment (`cf75eefb`, `encoding/ldm.rs`, `encoding/match_generator/mod.rs`, `stream/encoder_mt.rs`) and the retired generation's uncovered-page release (`f706beb5`, `stream/encoder_mt.rs`). The round was byte-gated and suite-green as landed; this pass asks whether each landing kept the contract it touches, not whether it met its wall. The fixes below are one arithmetic hardening, one debug-layer wall, one no-rewind pin, one differential test and two comment corrections.

## Contract audit

| contract | location | verdict |
|---|---|---|
| same-domain cursor differences go through `IdxRange` or carry a one-line proof | `dubt.rs:306` `curr - unsort_limit`, `dubt.rs:517` `pos - unsort_limit`, `dubt.rs:559` `pos - m.dist(pos)`, `encoder_mt.rs:4604` `uncovered_spans` (was the inline `lo - old_base` / `hi - old_base`) | violated in form, fixed: four of the five differences had no proof, and the two in `wrap_generation` had no proof *and* only a half clamp behind them (finding 1). Every difference is wrap-free in fact, and the proofs now ride the sites |
| distance resolves exclude dist 0 through `dist.wrapping_sub(1) < reach` | `dubt.rs:309`/`:584` `d - 1 >= span_d - 1` (break form), `dubt.rs:520`/`:541` `d - 1 >= unsort_span_d - 1` | honored: all four keep-conditions are the wrapping-sub form, so a stale slot holding the scan position's own form (`d == 0`, the self-compare) is rejected in every domain state, and the subtraction wraps instead of panicking on exactly that case |
| the resolve's sentinel stays dead by arithmetic | `dubt.rs:154` `dist`, `dubt.rs:537-549` nullify | unchanged, verified: `NULL.dist(pos) = pos mod 2^32` is the *distance* of the old `pos - (pos mod 2^32)` rebuild, so the u32 port's phantom band (`pos mod 2^32 < max_window`, one band per 4 GiB) is neither widened nor narrowed; recorded as todo `dubt-null-link-phantom-band` |
| job views anchor at `strip_lo` | `encoder_mt.rs:4134`, consumed by `frozen_coverage` (`:3241`) | honored: the census reads the posted `view_base`, it does not re-derive the view head. `[view_base, view_base + src.end)` is the whole view (`FrozenSrc::freeze` at `:664` pins `off + end <= buf.len()`) |
| the post and gate boundary clamps stay shared | `encoder_mt.rs:2975-2978` (`end = pos.min(cap)`, `soft = (upto + SPF_SEG).min(stop)`) | honored, untouched by the round: `seek_freeze`/`insert_splits` split the fill *inside* the same clamped segment, and the commit condition (`count == BATCH_SIZE && pos >= soft`) is the fill's own |
| `tables`/`second` written only through the `HeadTables` mutation entries | — | not applicable: the round writes the LDM's own bucket table (`LdmState::insert`), no head-table resize or write |
| the poison protocol: a producer fills its margin on exit, a consumer asserts it on entry | `ldm.rs:1023` `seek_freeze` | violated, fixed: the new direct `gear_scan` consumer skipped the `batch_poison` fill/assert pair every other consumer carries (finding 2) |
| a new search exit restates the exit contract (insert + `next_update`) | `dubt.rs:471-486` rep early exit | honored, untouched: the distance resolve moved the checks, not the arm |
| `debug_assert` placement: the proof must not live only in the caller | `dubt.rs:304` `debug_assert!(curr > unsort_limit)` | violated in form, fixed: the assert was the only statement of a proof held by the caller's range check; the proof now rides the assert. The round also *deleted* the probe/fill pin `debug_assert_eq!(filled, Some(freeze))` from the pledge walk (finding 3) |
| the parked class keeps its no-rewind property | `ldm.rs:1063-1072` | unpinned, fixed: the `None` arm now asserts the fill state it depends on (finding 2) |
| the compare reads stay inside the window and `cand <= idx` | `opt.rs:759` `mismatch_in_word` | honored, verified: the prime's single word runs under the caller's own `start + 8 <= room`, the identical bound `count_run` already reads, so no new exposure (finding 5) |

## Findings

### 1. Low — the retired release's byte spans trusted a one-ended clamp (fixed)

`frozen_coverage` clamped only the high end (`hi.min(base + len)`) and `wrap_generation` derived both release offsets from it: `(lo - old_base) as usize` and `old_len.saturating_sub((hi - old_base) as usize)`. A `lo` above `base + len` — a view posted into a generation the wrap has not yet installed, reachable by one reordering of the post path, not by today's order — would have produced `head > old_len` with `tail = 0`, and `release_uncovered` would then have named the range `[align_up(base + head), …)` inside whatever mapping follows the allocation. `MADV_DONTNEED` zeroes whatever is mapped in the range it is given, so the failure is a silent hole in a neighbouring allocation, not an error return. The clamp was asymmetric because only `hi` was obviously about to be used as an end.

The fix makes a census outside the generation release nothing (a range the allocation does not own must never reach `madvise`), clamps the ends that are inside it, moves the conversion into `uncovered_spans` with the containment proof on the function, and asserts `head + tail <= buf.len()` at the release entry. `frozen_coverage_spans_the_unfinished_views` now pins the pair *and* the derived spans, including the end clamp (`frozen_coverage(0, 32)` reads `(2, 32)` for a view at 40, whose spans are `(2, 0)`) and a census wholly outside the generation (`None`), so an end-to-end offset drift has a checkpoint.

### 2. Low — the parked scan carried neither the batch wall nor the no-rewind assertion (fixed)

`seek_freeze` is the first `gear_scan` consumer outside `gear_feed`, and it skipped the `batch_poison` pair every other site carries (`ldm.rs:867`, `:1002`, `:1187`): nothing poisoned the batch array's `[count, BATCH_SIZE)` slack, so a consumer reading past `count` picked up the previous batch's splits (a wild position, loud only downstream). It now re-arms the slack after each scan exactly as `gear_feed` does and asserts it after the staging (`ldm.rs:1058`, checkpoint `ldm seek_freeze batch`). The first form of this wall poisoned the array once before the loop; the debug suite flagged it at `slot 0 past 27` on `pledged_windowed_capture_matches_bulk`, which is the array's own reuse across a segment's batches, not a scan writing past its count.

The park is the second half of the same contract. The walk re-runs the scan from the same `base` once the buffer grew, and its comment relies on "the probe consumed nothing"; nothing asserted that. The `None` arm now asserts `self.fed == base` and `self.rolling == rolling` (captured before the scan), so a future edit that advances either on the short path fails at the probe instead of misaligning the segment that later commits. `seek_freeze_stages_the_inline_fills_segment` (`ldm.rs:1736`) drives the parked shape twice from one state and requires the snapshot to be unchanged.

### 3. Low — the scan-verdict vs insert-verdict pin was deleted, not restated (fixed)

The old pair ran `probe_freeze` and then `fill_to_freeze` and closed with `debug_assert_eq!(filled, Some(freeze), "the probe's freeze is the one the inserted fill lands on")`. The split form cannot compare two runs, so that assert went away with the redundancy it guarded — but the property it guarded is still the pair's contract: `seek_freeze`'s staged splits and freeze must be the ones `insert_splits` reproduces as `fill_to_freeze`. `seek_freeze_stages_the_inline_fills_segment` is that differential over three window bases (including a non-zero `win_base` and a mid-stream `base`), two span lengths and two seeds: the freeze positions must be equal, and after `insert_splits` the inline and staged states must be `same_as` in the table, `fed` and `rolling`.

The equivalence rests on the split set being position-pure: `gear_scan` reads the gear state only, `insert` never touches `arm`, so the `floor = self.arm.max(win_base)` `fill_to_freeze` recomputes per batch is constant and hoisting it changes nothing; the staged `Vec` keeps the scan's position order, which is the order the round-robin `bucket_offsets` needs. That is what the test pins, at one pass instead of two.

### 4. Low — `FrozenSrc`'s safety note described the pre-copy-on-wrap contract (fixed)

The `Send`/`Sync` note read "buffer moves (wrap) and reallocations happen only at quiescence, after every job reading the buffer has completed". That was already false for the wrap (it copies instead of moving) and the release makes it wrong in a new way: the retired allocation's uncovered pages are zeroed *while* its readers run. Rewritten to the current contract and pointed at the census: the allocation stays alive until the readers drain (`reap_generations`), a realloc waits quiescence, and the release drops only the pages outside every unfinished view's span, so the reader's own bytes stay as posted.

### 5. Coverage — the only wrap-driving test fed an all-zero payload (fixed)

`huge_single_write_bounds_reserve` writes `BUF_CAP_MAX + BUF_CAP_MAX/4` bytes in one `write`, and that single write is the only in-process sequence that laps the buffer with four workers posting into it — the shape the release runs on. Its payload was `vec![0u8; len]` and its decode compared against zeros, so a release that zeroed a live reader's page (or any other input corruption) decoded equal and the test stayed green. The payload is now a 251-byte ramp and the decode compares against it, which makes the test a real end-to-end gate on the release at no extra allocation cost (the payload replaces the temporary all-zero `Vec`).

## Verified without action

- **The distance-form range checks are the absolute ones.** `d - 1 < span_d - 1` with `span_d = pos - floor` keeps exactly `floor < cand < pos` over all four candidate classes: inside the span, at or below the floor (the subtraction wraps past the span), at the scan position (`d == 0`) and a phantom rebuilt from an earlier 4 GiB period (`d` lands past the span). `insert_dubt1`'s `d >= unsort_d` is `cand <= unsort_limit` the same way, and the ring budget (`d >= ring_half`) is `cand <= bt_low`.
- **The distances bound every derivation inside the body.** The chain's check admits only `d < span_d`, and `span_d = pos - unsort_limit` with `unsort_limit >= floor = max(pos - max_window, win_base)`, so `pos - d > floor >= win_base` (the absolute position stays inside the window) and `idx - d`, `curr_idx - d` cannot underflow. `pos - m.dist(pos)` is the same argument at the one call site: only nodes that passed the check are threaded onto the backtrack chain.
- **`unsort_d`'s proof is the caller's, at one call site.** `insert_dubt1` is called only from the batch sort, for nodes the unsorted-chain check admitted, so `curr > unsort_limit` holds by construction; the assert now states it where the arithmetic is.
- **The release cannot cross a live reader.** `MADV_DONTNEED` rounds both ends inward to the page boundary, so the page holding `lo` and the page holding `hi` stay resident; the head ends at `align_down(base + lo) <= lo` and the tail starts at `align_up(base + len - tail) >= hi`. It also runs after the copy-on-swap's `extend_from_slice`, so the copy source is already read.
- **The released allocation stays usable.** `MADV_DONTNEED` keeps the mapping valid and re-faults zero-filled, so the retired `Vec`'s `set_len(init_len)` claim, the pool's reuse and the `unsafe impl Send for FrozenSrc` all stay sound; the page-table cost is 21 us per MiB and the field cell reads inside its spread (measured in `perf/mt-stream.md`).
- **The census is the reader set.** `retired`'s reader list and `frozen_coverage` scan the same `pending` deque, and both skip by the same `is_done` flag (`done` is published after the last read and before assembly), so a job's covered span cannot be released under it.
- **`seek_freeze` vs `fill_to_freeze` on the parked shape**: both stop at `end` with nothing inserted, so `None` means the same thing on both sides; the staged `Vec` is cleared on entry and on the `None` arm, so a parked span leaves no residue for the next segment.
- **The word prime's semantics.** `mismatch_in_word` returns `start + first_diff_byte(diff)`, the full length from offset zero, exactly what the `count_run` mismatch arm computes (`len - 8 + first_diff_byte`); a matching word advances `start` by 8 so the run never re-reads it, which is the R87 peel's failure mode avoided by construction (that form sat *above* a loop that re-read the word). `count_from_prime_matches_the_scalar_reference` pins both forms against `count_from_scalar` for a mismatch planted at every offset, at starts on and off the word grid, and for runs that drain the room.
- **`insert_splits` hashes the same window it staged**: it is called with the segment's own `data`/`win_base`, so `window_hash(win, (split - win_base))` reproduces the scan's fingerprint; the caller (`encoder_mt.rs:2995`) passes the same slice `seek_freeze` saw.

## Gates

The fixes are non-hot-path arithmetic, a debug-only wall and tests; the only engine-touching one (the clamp and `uncovered_spans`) is byte-identical by construction and measured:

- `dump --all-levels` over 42 frames and `dump --stream --all-levels` over 168, `diff -r` empty against the base build `4f37aef7` (the base binary was built and dumped before the edits, both ladders then diffed again).
- `cargo test -p zstdx` in debug (`599` lib), `--release` (`594`), `--no-default-features` (`325`) and `--profile paranoid` (`599`), every wall armed, plus the workspace's 2 + 14 + 25 auxiliary tests in each std profile. The three added tests are the only count change (`596` to `599` debug), the block-stream pin landing after this record.
- No fuzz smoke: no hot-path semantic changed (the release and the staging are exercised by the 168-cell pledge ladder and the heavy wrap test), and the new debug walls cannot fire in a release build.

## Residuals and todos

- `todo:dubt-null-link-phantom-band` — the null link's range-check band is pre-existing (the u32 port's `unpack` doc already names "a stale entry from an earlier 4 GiB period rebuilds as a phantom inside that band"). `NULL.dist(pos)` is `pos mod 2^32`, so within `max_window` below a 4 GiB boundary the null link passes the range check and the nullify block consults ring slot 0, whose `UNSORTED` mark decides. Wasted work or a lost chain, not a foreign read; the distance form neither widens nor narrows it.
- `todo:release-uncovered-page-size` — `release_uncovered` rounds to a 4 KiB mask, which is the mask the x86_64 target's page size matches. A kernel with 16 or 64 KiB pages rejects the unaligned range (`madvise` returns `EINVAL`) and the release is a no-op there: the memory row would silently not reproduce. Deriving the page size (a lazily resolved `sysconf`/`getpagesize`) is the fix; the release is best-effort, so the current call ignores the return.

## Commits

- `2632fe00` perf(encode): prime the compare run's first word
- `861bd08e` perf(encode): resolve the tree descent in the distance domain
- `cf75eefb` perf(mt-stream): stage the pledged publisher's segment in one scan
- `f706beb5` perf(mt-stream): drop the retired generation's uncovered pages

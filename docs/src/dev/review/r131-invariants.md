# R131 review: the engine landings against the invariants

Scope: four landings at `4f37aef7` read against `zstdx-encoder-invariants` and the poison-wall protocol: compare word prime (`2632fe00`), tree descent in distance domain (`861bd08e`), pledged publisher one-scan segment (`cf75eefb`), retired generation's uncovered-page release (`f706beb5`). All were byte-gated alone; this pass checks the contracts and fixes one arithmetic clamp, one debug wall, one deleted pin, one test payload and two comments.

## Findings

1. Low, fixed: `frozen_coverage` clamped only the high end, and `wrap_generation` derived both release offsets from it. A `lo` above `base + len` would make `release_uncovered` name a range outside the allocation, and `MADV_DONTNEED` would silently hole a neighbouring mapping. The fix clamps both ends, releases nothing outside the generation, moves conversion into `uncovered_spans` with its containment proof, and asserts `head + tail <= buf.len()` at release. `frozen_coverage_spans_the_unfinished_views` pins spans and both clamp directions.
2. Low, fixed: `seek_freeze` skipped the `batch_poison` fill/assert pair and had no no-rewind assertion. It now re-arms the batch slack and asserts `fed == base` and `rolling` unchanged; `seek_freeze_stages_the_inline_fills_segment` drives the parked shape twice.
3. Low, fixed: the scan-verdict versus insert-verdict pin was deleted with the old pair. The differential test now requires equal freeze positions and `same_as` table/`fed`/`rolling` state after `insert_splits` across three window bases, two spans and two seeds.
4. Low, fixed: `FrozenSrc`'s safety note described the pre-copy-on-wrap contract; rewritten to the current copy-on-wrap and uncovered-page release contract.
5. Coverage, fixed: `huge_single_write_bounds_reserve` only wrote zeros, so a page corruption decoded equal. The payload is now a 251-byte ramp compared on decode.

## Verified without action

- Distance-form checks keep exactly `floor < cand < pos` across all four candidate classes; `d == 0` and phantom rebuilds reject.
- Distances bound every derivation; `insert_dubt1`'s `curr > unsort_limit` is caller-proved and now asserted at the site.
- `MADV_DONTNEED` rounds inward to page boundaries and runs after the copy source read; the retired allocation stays valid and reuse sound.
- The census is the reader set; both `retired` and `frozen_coverage` scan the same pending deque and skip by `is_done`.
- Word-prime semantics match `count_run`'s mismatch arm; `count_from_prime_matches_the_scalar_reference` pins every offset and grid position.
- `insert_splits` hashes the same window it staged.

## Gates and commits

`dump --all-levels` 42 frames and `dump --stream --all-levels` 168 diff-empty against base `4f37aef7`; debug 599, release 594, no-default 325 and paranoid 599 lib tests pass. Commits: `2632fe00`, `861bd08e`, `cf75eefb`, `f706beb5`.

## Residuals

- `todo:dubt-null-link-phantom-band`: null link range-check band at 4 GiB boundaries; wasted work or lost chain, not a foreign read (closed in R132 lane C).
- `todo:release-uncovered-page-size`: `release_uncovered`'s hard-coded 4 KiB mask on wider-page kernels makes the release a no-op (closed in R132 lane C).

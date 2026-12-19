# R132 lane C: the retired release's page size and the DUBT null link

Scope: the two correctness-shaped items R131 opened, `release-uncovered-page-size` and `dubt-null-link-phantom-band`, byte-gated against `3467e134`.

## The retired release rounds to the kernel's page size

The release previously rounded `madvise(MADV_DONTNEED)` spans with a hard-coded 4 KiB mask. Linux rejects unaligned ranges with `EINVAL`, so on 16 or 64 KiB page kernels the release was a silent no-op while byte gates stayed green. The page size now resolves once per process (`sysconf(_SC_PAGESIZE)` through `OnceLock`), spans round both ends inward, and a failed advice is reported through a `debug_assert_eq!` on the `madvise` return; a failed `sysconf` gives 0 and rounds every span away. `release_spans_round_inward_to_the_page_size` injects 4, 16 and 64 KiB plus unusable page sizes; `huge_single_write_bounds_reserve` exercises the lapping stream end to end.

## The DUBT null link is rejected by its stored form

`PackedPos::NULL`'s zero resolves to `pos mod 2^32`, which the distance form `d - 1 < span_d - 1` admits within `max_window` below every 4 GiB boundary. An admitted null link is compared at absolute position `2^32 k`, so the compare can verify and the walk then threads ring slot 0 and stale links; `count` can report a match whose first bytes were never compared. Admission now goes through `PackedPos::admit(pos, span_d)` at all four sites (`insert_dubt1` chain descent, `find_best` unsorted-chain walk, nullify block and sorted descent), rejecting stored 0 and requiring the stored form strictly inside the span. `null_link_is_dead_at_the_4_gib_boundary` pins rejection at `2^32`, `2^33` and `2^40` scales with a synthetic `2^20` span; no 4 GiB frame is built.

## Discipline and gates

No new unchecked state: the page size is one immutable `usize`, admission is a pure function, and release behavior stays best effort. `dump --all-levels` 42, `dump --all-levels --workers 4` 42 and `dump --stream --all-levels` 168 frames all diff-empty against `3467e134`; `tierdiff` 96 cells and `mtcheck` corpus/big ALL OK; debug 617, release 612, no-default 328 and paranoid 617 tests pass (parallel paranoid runs hit the documented earlyoom condition; serial `-j 1` is green).

Residual: `hugepage-advice-page-size`, closed in R132 invariants review.

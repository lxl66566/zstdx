# R132 lane C: the retired release's page size and the DUBT null link

Scope: the two correctness-shaped items the R131 audit opened, `release-uncovered-page-size` and `dubt-null-link-phantom-band`. Both are byte-gated against `3467e134` (the lane's base) and neither is a benchmark lane.

## The retired release rounds to the kernel's page size

The release handed `madvise(MADV_DONTNEED)` spans rounded to a hard-coded 4 KiB (`0xfff` mask). Linux rejects a range that is not aligned to the running kernel's page size with `EINVAL`, and 16 and 64 KiB page kernels exist, so on those the whole release was a rejected no-op: every byte gate stayed green, the release only drops resident pages, and the memory row in [mt-stream](../perf/mt-stream.md) would claim a cut the platform does not deliver.

The contract is now: the page size resolves `sysconf(_SC_PAGESIZE)` once per process (`OnceLock`), the span rounding step rounds both ends of a span inward to it (the low end up, the high end down, so a page that only partly covers a dead span stays resident), and a rejected advice is reported at the platform layer through a `debug_assert_eq!` on the `madvise` return. The rounding the kernel honors is exactly this one: `MADV_DONTNEED` requires its address to be page-aligned and its length to be a page multiple, and both ends of a range therefore have to land on the kernel's granularity, not on a constant. A failed `sysconf` leaves 0, which rounds every span away rather than misrounding.

The pin is `release_spans_round_inward_to_the_page_size` (`stream/encoder_mt.rs`), which injects 4, 16 and 64 KiB page sizes plus unusable ones (0 and a non-power-of-two), so it does not read the host's page size. The end-to-end path is exercised by `huge_single_write_bounds_reserve`, whose lapping stream wraps a generation and releases real spans under the armed `madvise` check.

## The DUBT null link is rejected by its stored form

`PackedPos::NULL`'s stored 0 resolves to `pos mod 2^32`, the distance to the 4 GiB floor of the scan position. The distance form `d - 1 < span_d - 1` therefore admits it for every scan position in `(2^32 k, 2^32 k + max_window)`: a live, in-window distance. That band matters because it is not residue: an MT job or a streamed strip whose window base sits just above a 4 GiB boundary starts from a freshly cleared head table, so most buckets' heads are the null link by construction.

Priced against the byte verify: it does not reject the phantom in every reachable case. The admitted null link is compared at absolute position `2^32 k`, which is real window memory while the window reaches back to the boundary, so the compare can verify and the walk then treats ring slot 0 (the sentinel's `ring_base`) as the node and continues from position 0's stale links. `count` runs from the inherited prefix `common_smaller.min(common_larger)`, which trusts the tree order, so a descent threaded through a foreign chain can report a match whose first bytes were never compared. That is a decode-invalid reuse class, not the recorded "wasted work or a lost chain".

The invariant is fixed in the admission, not in the verify: `PackedPos::admit(pos, span_d)` returns the distance only for a stored form that is strictly inside the span and not the null link, and the four admission sites use it (the `insert_dubt1` chain-link descent, `find_best`'s unsorted-chain walk, its nullify block and its sorted descent). No admission site keeps its own comparison. The predecessor comment that the range checks reject it "by arithmetic alone" was the recorded assumption and is gone.

The pin is `null_link_is_dead_at_the_4_gib_boundary` (`encoding/dubt.rs`): it asserts the distance form admits the sentinel (`d - 1 < span - 1`) and the admission rejects it, at the 2^32, 2^33 and 2^40 boundary scales with a synthetic 2^20 span. Scale covered: the resolve and the admission arithmetic at the true 4 GiB boundary, not an end-to-end frame — a 4 GiB input is impractical, and no test builds one. The invariant is therefore pinned at the site where it was broken and at the scale where it breaks; the walks themselves are covered by the existing ladder and pooled-state suites at frame scale.

## Discipline

- No new unchecked state: the page size is one lazily initialized immutable `usize`, and the admission is a pure function of the stored form and the span.
- No debug-only behavior in release paths: the release's rejection is reported by a `debug_assert_eq!` and the release stays best effort; `admit` is release code (the sentinel test is part of the correctness condition), only the report is armed.
- Armed debug checks: one added (`madvise` return), none removed or weakened. The `debug_assert!`s at the release entry and in `uncovered_spans` are unchanged.
- Cost: the admission adds the sentinel compare to each walk step. Not measured here by design (no benchmark lane); bytes are gated, and the walk's shape is otherwise unchanged.

## Gates

- Base build `3467e134` in a separate worktree. `dump --all-levels` 42 frames, `dump --all-levels --workers 4` 42 frames and `dump --stream --all-levels` 168 frames all `diff -r` empty against it.
- Decode side: `tierdiff` ALL OK (32 files, 96 cells), `mtcheck bench/corpus` and `mtcheck bench/big` ALL OK.
- Suites: nextest `-p zstdx` debug 617 passed (1 skipped), release 612, no-default-features 328, `--cargo-profile paranoid` 617. The parallel paranoid runs lost a cap-scale stream test to earlyoom twice; it passes standalone and the serial (`-j 1`) run is green, the documented memory condition on this host and not a test failure.

## Residuals

- `hugepage-advice-page-size`: `advise_hugepages` still rounds its range with the same 4 KiB mask, so on wider-page kernels the `MADV_HUGEPAGE` advice is rejected the same way. Recorded as a todo; that path is a placement hint, not a release.

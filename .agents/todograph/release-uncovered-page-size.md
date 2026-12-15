---
id: release-uncovered-page-size
description: "The retired generation's release rounds to a 4 KiB mask: a 16 or 64 KiB-page kernel rejects the unaligned madvise and the release silently no-ops"
status: done
priority: 3
type: task
tags: [memory, stream, portability]
created_at: 2026-12-07T09:02:49.141994261Z
updated_at: 2026-12-13T08:20:13.683353357Z
done_at: 2026-12-07T10:40:11.361409286Z
---
Item: the retired generation's uncovered-page release is page-size blind.

`release_uncovered` (`crates/zstdx/src/stream/encoder_mt.rs`) rounds both ends with a hard-coded `PAGE_MASK: usize = 0xfff`, which is the 4 KiB page the x86_64 target runs. Linux `madvise` requires its address to be page-aligned and returns `EINVAL` otherwise, so on a kernel with 16 or 64 KiB pages every range this helper builds is rejected and the release is a no-op: the memory row (item 35) would silently not reproduce there while every byte gate stays green, because the release only drops resident pages.

Found in the R131 invariants review (`docs/src/dev/review/r131-invariants.md`), which clamped both ends into the generation and pins the derived spans, but left the page-size assumption in place. The fix resolves the page size once (a lazy `sysconf(_SC_PAGESIZE)` / `getpagesize` behind `std`, a `OnceLock` or an atomic) and rounds with it; the call stays best-effort, so the return value remains ignored.
2026-12-13: the landed fix reads the kernel's page size once per process (`page_size`, `sysconf(_SC_PAGESIZE)` behind a `OnceLock`), rounds both span ends inward with `rounded_span(lo, hi, page)` and keeps the rejection as a debug assert; `release_spans_round_inward_to_the_page_size` and `hugepage_advice_rounds_to_the_injected_page_size` pin the 4, 16 and 64 KiB classes on the injected size. Those two inject the size, so nothing read the derivation itself: `page_size_resolves_to_a_usable_alignment` (827e14ce) asserts the host value is a power of two of at least the 4 KiB class and rounds a whole span, which is the guard against the 0 a failed query returns.
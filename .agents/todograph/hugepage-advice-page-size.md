---
id: hugepage-advice-page-size
description: advise_hugepages rounds its madvise(MADV_HUGEPAGE) range with the same hard-coded 4 KiB mask, so a 16 or 64 KiB page kernel rejects the advice
status: done
priority: 3
type: task
tags: [memory, stream, portability]
created_at: 2026-12-07T10:40:12.963132065Z
updated_at: 2026-12-07T13:59:59.551799718Z
done_at: 2026-12-07T13:59:59.551799718Z
---
Item: the hugepage advice is page-size blind.

`advise_hugepages` (`crates/zstdx/src/stream/encoder_mt.rs`) rounds its range with `& !0xfff` and hands the length to `madvise(MADV_HUGEPAGE)`. `madvise` requires a page-aligned address and a page-multiple length, so on a 16 or 64 KiB page kernel the range is rejected (`EINVAL`) and the accumulate buffer keeps its 4 KiB faults: the placement hint silently does nothing there, while the THP section in docs/src/dev/perf/mt-stream.md describes the fault cut the advice buys.

The release path already resolves the kernel page size (`page_size` in the same file), so the fix is to reuse it and round the advice range with it; `MADV_HUGEPAGE` is advisory, so the return can stay ignored. Found while closing `release-uncovered-page-size` (see docs/src/dev/review/r132-edges.md).Resolution (R132 lane G): `advise_hugepages` rounds its range through `hugepage_advice_span` and the release's `page_size()` resolver, so the advice covers the page-aligned part of the buffer capacity on 4, 16 and 64 KiB page kernels. The return stays unchecked on purpose: a kernel built without THP rejects `MADV_HUGEPAGE` with `EINVAL` by design, so an armed debug check would fire on a legitimate environment, and nothing correctness-bound reads the hint (the release keeps its armed check). Pin: `hugepage_advice_rounds_to_the_injected_page_size` injects 4/16/64 KiB plus unusable page sizes. Contract recorded in docs/src/dev/perf/mt-stream.md (THP section); bulk, mt4 and stream dumps diff-empty.
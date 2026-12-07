---
id: hugepage-advice-page-size
description: advise_hugepages rounds its madvise(MADV_HUGEPAGE) range with the same hard-coded 4 KiB mask, so a 16 or 64 KiB page kernel rejects the advice
status: open
priority: 3
type: task
tags: [memory, stream, portability]
created_at: 2026-12-07T10:40:12.963132065Z
updated_at: 2026-12-07T10:40:12.963132065Z
---
Item: the hugepage advice is page-size blind.

`advise_hugepages` (`crates/zstdx/src/stream/encoder_mt.rs`) rounds its range with `& !0xfff` and hands the length to `madvise(MADV_HUGEPAGE)`. `madvise` requires a page-aligned address and a page-multiple length, so on a 16 or 64 KiB page kernel the range is rejected (`EINVAL`) and the accumulate buffer keeps its 4 KiB faults: the placement hint silently does nothing there, while the THP section in docs/src/dev/perf/mt-stream.md describes the fault cut the advice buys.

The release path already resolves the kernel page size (`page_size` in the same file), so the fix is to reuse it and round the advice range with it; `MADV_HUGEPAGE` is advisory, so the return can stay ignored. Found while closing `release-uncovered-page-size` (see docs/src/dev/review/r132-edges.md).
---
id: r145-rle-gate-stream-form
description: "The RLE gate's streaming form: after the vector kernel the 32 MiB cell reads the L3 stream, not the compare"
status: open
priority: 3
type: task
tags: [encode, rle, wall]
created_at: 2026-12-14T07:19:58.04757813Z
updated_at: 2026-12-14T08:47:18.959272625Z
---
R145 replaced the 32-byte u64 batch in `encoding::util::is_uniform` with a 64-byte AVX-512 mask compare, which moves zeros.fastest x0.204 to 0.161 and fast x0.176 to 0.137. The gate now reads 61,687 MiB/s on 32 MiB of zeros against 58,674 at 4 MiB and 59,812 at 256 KiB through the portable body, so the residual is the 32 MiB read stream: the loop is instruction-bound inside L2, at 13.3 B/cycle, and loses 21 percent once the payload sits in L3. Price a prefetch or a wider access form on the 32 MiB cell before adding kernel width; instruction cuts have no room left at 6 instructions per 64 bytes.

R146 folded four 64-byte blocks into one branch (four loads, three `kand`s, one test) and moved the cells 5 to 6.7 percent: zeros.fastest 57,907 to 61,764, fast 57,521 to 60,960, balanced 33,763 to 35,452, early-exit controls flat. The 32 MiB payload still reads 65,547 MiB/s against 111,418 at 4 MiB, and the residue is priced as the caller frame's cache state, not the loop: one gate pass per frame at identical instructions and L1 misses, and a reused-buffer sweep reads the pre-R146 kernel at 91.5 GiB/s at every size. Three memory-side forms were measured and refused on the 32 MiB cell: a 512-byte per-block T0 prefetch reads 0.848 of the landed build, four 2 KiB prefetches per four-block group 0.821, and a two-cursor split 0.850, all from explicit requests and extra streams contending with the demand stream for fill buffers. Reopen only with a host whose uncore events expose LLC traffic so a form can be priced on the miss class; record in docs/src/dev/negative/matchers.md#the-rle-gates-memory-side-forms-r146.
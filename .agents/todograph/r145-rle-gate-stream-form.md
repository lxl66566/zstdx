---
id: r145-rle-gate-stream-form
description: "The RLE gate's streaming form: after the vector kernel the 32 MiB cell reads the L3 stream, not the compare"
status: open
priority: 3
type: task
tags: [encode, rle, wall]
created_at: 2026-12-14T07:19:58.04757813Z
updated_at: 2026-12-14T07:19:58.04757813Z
---
R145 replaced the 32-byte u64 batch in `encoding::util::is_uniform` with a 64-byte AVX-512 mask compare, which moves zeros.fastest x0.204 to 0.161 and fast x0.176 to 0.137. The gate now reads 61,687 MiB/s on 32 MiB of zeros against 58,674 at 4 MiB and 59,812 at 256 KiB through the portable body, so the residual is the 32 MiB read stream: the loop is instruction-bound inside L2, at 13.3 B/cycle, and loses 21 percent once the payload sits in L3. Price a prefetch or a wider access form on the 32 MiB cell before adding kernel width; instruction cuts have no room left at 6 instructions per 64 bytes.
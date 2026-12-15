---
id: r147-literal-stream-count-band
description: "Operator decision: take the one-stream literals form in the 256..1023 band (0.005-0.008 percent of a frame) against decoder parallelism"
status: done
priority: 3
type: decision
tags: [encoding, entropy, r147]
created_at: 2026-12-14T18:03:20.652761683Z
updated_at: 2026-12-14T19:08:02.110425656Z
done_at: 2026-12-14T19:08:02.110425656Z
---
A literal section of 256 to 1,023 bytes fills both 10-bit size fields, so it may legally take the one-stream form; the stock layout takes four streams for decoder parallelism and pays a 6-byte jump table plus three stream tails the one-stream form does not. Measured on the same cells, counting only band sections whose four-stream form won the raw size comparison: 62-65 bits per section, 0.0007 percent of a textreal.l19 frame to 0.0078 percent of a dll100.l19 frame (170 sections, 1,297 B), 0.0048 on dll100.l6 and 0.0059 on l9. Above 1,023 literals the one-stream form is not expressible. Encoding does less work, single-stream decoding of those sections loses the four-way parallelism. R147 entropy census: docs/src/dev/perf/matchers.md.
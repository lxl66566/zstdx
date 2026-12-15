---
id: jsonreal-stream-wrap-instantiation
description: "The jsonreal streaming band: the wrap instantiation's 4 percent instruction excess, three byte-exact forms refused"
status: open
priority: 2
type: task
tags: [perf, decode, lever]
created_at: 2026-12-13T14:43:37.608289528Z
updated_at: 2026-12-13T14:43:37.608289528Z
---
The R142 re-measurement (libzstd 1.5.7 at -O3 with gcc 16.2 and clang 18.1.8, six position-alternated rounds) reproduces jsonreal's real-axis deficit in the streaming path alone: bulk straddles parity (x0.975 to 1.028), all six stream cells trail (x1.008 to 1.036 against gcc, 1.034 to 1.057 against clang) with no round reversing, and `perf stat` reads 6.1 to 6.6 percent more instructions on stream at 0.997 to 1.006 on bulk. The callgrind split puts the excess in the fused executor's multi-generation instantiation: 123.04M against its own bulk loop's 115.32M at zst1 (128.83 against 121.13 at zst3, 112.76 against 106.77 at zst9), while the reference's streaming instantiation is flat against its bulk. The wrapped match copy (2.2, 4.9 and 6.1M) and the drain (33.6M on both sides) are the two-generation model's own terms; the reader entry also stages each compressed block body into `block_content_buffer`, one compressed-frame copy the reference's pointer-shaped input never pays.

Three byte-exact forms are refused with their A/Bs in docs/src/dev/negative/decoding.md ('The jsonreal streaming band's wrap instantiation (R142)'): (a) outlining the wrapped step cuts the executor to 115.46M (-3.3 percent of the frame) but reads +4.7 percent instructions on the bulk cells (967.60M against 927.86M over five zst1 decodes), the new function re-laying the shared loop; (b) the same shape with the floor derived inside `copy_wrapped_match`, no new function, reads -1.5 percent stream instructions at +0.5 percent on bulk and -2.2 to -2.9 percent wall on the stream cells at -2.0 to -2.9 on bulk; (c) lazy in-branch derivation reads +2.0 percent instructions. The reader staging zero fill's removal (-0.6M valgrind instructions, 4.3 MB of stores) reads +0.6 to +1.6 percent stream with the bulk control flat at -0.5 to +0.1, then +0.3 to +0.7 with the bulk control at -0.5 to -2.3, inside the placement band.

Reopen condition: a wrap instantiation whose cold-path state costs the loop nothing without an outlined call per wrapped match, a wrapped-copy kernel whose call cost reaches the spill work it saves, or a streaming entry that hands the block body over as a slice (barred for a generic `Read` source; takes a source-typed constructor). Method and tables: docs/src/dev/bench/dec-gap.md '### The R142 streaming re-measurement and the wrap instantiation'.
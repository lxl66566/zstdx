---
id: jsonreal-stream-wrap-instantiation
description: "The jsonreal streaming band: the wrap instantiation's 4 percent instruction excess, every wrap form refused and the band measured"
status: open
priority: 2
type: task
tags: [perf, decode, lever]
created_at: 2026-12-13T14:43:37.608289528Z
updated_at: 2026-12-13T17:16:10.151141772Z
---
The R142 re-measurement reproduces jsonreal's real-axis deficit in the streaming path alone: bulk straddles parity, all six stream cells trail with no round reversing, `perf stat` reads 6.1 to 6.6 percent more instructions on stream at 0.997 to 1.006 on bulk, and the callgrind split puts the excess in the fused executor's multi-generation instantiation (123.04M against its own bulk loop's 115.32M at zst1, 128.83 against 121.13 at zst3, 112.76 against 106.77 at zst9) while the reference's streaming instantiation is flat against its bulk.

The R143 lane rebuilt every form against one fresh base build in one session and measured the band: an identical-source rebuild moves instructions by 0.00005 percent and reads wall per-round medians 0.996 to 1.021 with single rounds 0.92 to 1.12, so a wall claim below about 2 percent on a median is unresolvable on this box. A loop carrying only `prefix_start` with the exact path taking `virt_base` removes 40 to 45 percent of the excess (120.07M stream at zst1) at flat bulk instructions and reads 0.2 to 1.5 percent slower on stream, 1.5 to 3.3 slower on bulk; the same shape rebuilding the exact path's base from `prefix_start` removes 84 to 90 percent (118.29M) at +0.9 to +1.0 percent bulk instructions and reads 0.6 to 1.4 percent faster on stream at 1.2 to 1.5 percent slower on bulk; one merged instantiation reads +5.5 to +6.2 percent on bulk. The lazy in-branch mapping converts to wall at -4.7 to -5.4 percent on stream and is refused on its own control. The staging zero fill is 0.01 percent of the frame (the growing per-block deltas, about 0.7 MB), not the compressed frame R142 priced. Nothing converts and no executor change landed.

The two remaining terms are priced separately: the wrapped match copy at 2.18, 4.88 and 6.11M instructions (0.9 to 2.9 percent of the frame) over 27,125, 65,564 and 82,217 wrapped sequences, 74 to 80 instructions per sequence and 28 per 16-byte trip where the in-generation loop pays 2, short-match heavy enough that a kernel cannot reach the call's price; the reader's staging copy at 4.3, 3.7 and 3.2M instructions (1.8 to 1.5 percent of the frame) at the drain's 1.0 Ir/B.

Reopen condition: a wrap instantiation whose whole-frame stream cut clears the 2 percent wall band, a wrapped-copy kernel that reaches the 74 to 80 instructions per wrapped sequence the call already costs, or a streaming entry that hands the block body over as a slice (barred for a generic `Read` source; takes a source-typed constructor). Tables: docs/src/dev/bench/dec-gap.md '### The R143 re-measurement of the wrap instantiation and the placement band', refusal in docs/src/dev/negative/decoding.md '### The wrap instantiation re-measured against the placement band (R143)'.
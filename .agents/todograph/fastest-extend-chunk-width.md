---
id: fastest-extend-chunk-width
description: "The Fastest row's forward extend: the accept-bar word is a free first chunk, +0.5 to +1.2 percent and refused under the bar"
status: done
priority: 3
type: task
tags: [perf, encode, matcher, fastest]
created_at: 2026-12-10T09:32:35.517287125Z
updated_at: 2026-12-11T08:46:31.378076415Z
done_at: 2026-12-11T08:46:18.342062108Z
---
Item: the Fastest row's forward extend chunk width.

State: closed, refused under the round's 2 percent bar with its ceiling measured. The reopen condition the R135 record named, a chunked compare whose short-run path costs the 8-byte case nothing, exists: the accept-bar fold already computes the extend's first 8-byte chunk. It reads +0.5 to +1.2 percent on the prose cell at identical bytes, inside the row's A/A width, so it is recorded rather than landed. Record: `docs/src/dev/negative/matchers.md`, "The Fastest row's emit tail and forward extend (R137)".

Mechanism: `x = read8(win, cand) ^ read8(win, pos)` is what admits a candidate at both hash probes, so `first_diff_byte(x)` answers every run below 8 bytes without entering the asm compare, and a zero word continues as `8 + extend_match(win, pos + 8, cand + 8)`. Byte-identical: the bulk `dump --all-levels` ladder over 77 cells diffs empty. Callgrind reads textreal 1,613.7M -> 1,572.8M instructions (-2.53 percent) at flat mispredicts, 142.6M -> 137.7M branches. Two locked A/B sessions read textreal.fastest 293 -> 296.5 MiB/s (+1.2 percent, x 1.545 -> 1.525) and 291.5 -> 293 (+0.5 percent, x 1.5475 -> 1.539), jsonreal +0.4 and -0.3, the synthetic pair +0.7 and flat. Eleven of twelve paired rounds agree in direction, so the mechanism is real and the magnitude is a percent: 2.5 percent of instructions is worth about a percent of wall here.

The chain-walk twin, `rep1_chain`'s `read4` head test lifted to a word, is refused by its own measurement: -1.4 percent textreal and -1.7 jsonreal, because it adds a block-end word guard and the word's liveness to a six-instruction loop body.

Reopen: a session on a quiet host that can resolve a sub-percent effect, or a form that also shrinks the emit path's shared tail.
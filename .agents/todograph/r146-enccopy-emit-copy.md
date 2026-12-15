---
id: r146-enccopy-emit-copy
description: The encoder's emit copy is the literal staging store; the two-chunk form cuts 0.44 percent of a level-9 frame against a 2 percent band
status: done
priority: 3
type: task
created_at: 2026-12-14T09:54:53.114795613Z
updated_at: 2026-12-14T16:55:17.553323182Z
done_at: 2026-12-14T16:55:02.203239116Z
---
## Current state

The encoder has no match copy: `push_seq_packed` stages each sequence's literal run out of the window, and that store is the whole per-emit copy. Its shape is one 8-byte overrun store for runs of 8 bytes or less (the modal class at level 9) and an out-of-line libc `memcpy` above, so there is no 16-byte chunk loop for the R148 match-copy shape to halve. The two-chunk form (a 16-byte load-store pair plus a second unconditional one for runs of 9 to 32 bytes, the reference wildcopy's head-plus-chunk shape at one loop-free step) was built and priced at levels 1, 3 and 9 on textreal: -0.40, -2.25 and -0.44 percent instructions against +0.5, +3.1 and +0.3 percent hardware branches, byte-identical on 21 bulk and 84 stream frames. The wall session reads -1.3 to +0.8 percent on the four named ST cells and 4.9 to 7.3 percent on the two MT cells inside a cell class the measurement page calls one-core placement. Refused on the 2 percent band and on the adverse branch sign.

## Next slice

A form here has to move the staging bytes rather than the store shape: the emit copy is 1.8 percent of a level-1 frame's instructions and 0.04 percent of a level-9 one, so the family's ceiling is under the band everywhere. The two-pass staging structure that owns it is refused in `docs/src/dev/negative/matchers.md` (the level-1 emit's two-pass fusion, R146). Reopen with a scan-side emit that keeps the literals' single consumer, on a level-9 shape whose frame is literal-dominated, or on a second position-balanced session that reproduces the MT cells' 5 to 7 percent under its own placement control.

## R147 closure

The staging bytes cannot move. `census lit:` measures the level-1 literal section at 40,093 bytes staged and 40,093 re-read by each of the histogram and the Huffman writer per section on textreal, with 1,024 of 1,025 sections Huffman-coded, so the destination holds codes and not literal bytes; a raw section's body offset additionally depends on a header width chosen from the total literal count. The reachable saving is the copy alone, 23.4M Ir, 1.45 percent of the cell. The refusal is in `docs/src/dev/negative/matchers.md` (the literal staging's single-touch form, R147) and the counter table in `docs/src/dev/perf/matchers.md`.

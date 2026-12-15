---
id: r135-deep-row-tail-slice-key
description: The finish tail's epoch-size slice gains on text, zeros, skewed and random and loses on textreal, json and jsonreal; no pre-first-post head key separates them
status: open
priority: 2
type: task
deps: [r135-deep-stream-mt-decomposition]
tags: [perf, encode, mt, stream]
created_at: 2026-12-10T11:20:11.776899472Z
updated_at: 2026-12-11T07:03:24.072432147Z
---
## Current state

The epoch-size finish-tail slice is now priced over every corpus shape (R137, `docs/src/dev/negative/mt-stream.md` `### The deep rows' tail slice content key`). The gain class is `text` (+14 to +30 percent at 32 to 4,546 B denser frames), `zeros` (+30), `skewed` (+21) and `random` (+22), the loss class is `textreal` (-20 at 93,458 B denser), `json` (-18 to -28) and `jsonreal` (-24), and `dll100` is flat. `textreal` is prose with a wide alphabet and it loses, so the prose-versus-record split the Best row's head-twin statistic suggested does not hold.

No pre-first-post head statistic separates the classes. Priced and refused: the 128 KiB head class (`text` and `textreal` both Dense, twin shares 0.83 to 0.88 against 0.34, both under the far bar), the sampled alphabet (`json` 38, `text` 67, `textreal` 69), the 4 MiB far screen (rejects `text` and `json` alike, arms the losing `textreal` and `jsonreal`), byte entropy (4.64 to 5.13 bits across the set), the head's own l19 ratio (13.45 percent on `text` against 13.61 on `json`), and `far_repeat_dominant` at 1, 2 and 4 MiB reaches (false everywhere, its 4 KiB stride never aligns with `text`'s 2,932,084-byte tiling period).

The item's second form has no wave to read. The deep rows' epoch job size is 8 MiB (opt and ultra) and 4 MiB (btlazy), so a 32 MiB open stream lands whole inside epoch zero at w8 and w16, nothing posts before the stream end, and the tail slice is the entire grid.

## Next slice

A key that prices parse cost per byte, the quantity the arm's sign follows, or a schedule that slices the tail after the first tail job's own byte-deterministic output ratio. The latter needs a mid-tail barrier the finish path does not have, and its discriminator would still arm `random` (a 22 percent gainer with no parse).

## Reopen condition

A parse-cost statistic cheaper than a full parse, validated on the census's gainers (`text`, `zeros`, `skewed`, `random`) and losers (`textreal`, `json`, `jsonreal`), with the bar that the `json` cells stay within 2 percent of stock and `dll100` flat.

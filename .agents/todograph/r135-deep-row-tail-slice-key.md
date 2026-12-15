---
id: r135-deep-row-tail-slice-key
description: The finish tail's epoch-size slice is content-keyed; refused, no head statistic separates the classes and the adaptive form's mid-tail barrier costs the gain
status: done
priority: 2
type: task
deps: [r135-deep-stream-mt-decomposition]
tags: [perf, encode, mt, stream]
created_at: 2026-12-10T11:20:11.776899472Z
updated_at: 2026-12-11T08:28:01.343758886Z
done_at: 2026-12-11T07:56:53.096270009Z
---
## Current state

Both forms of this item are priced and refused.

The epoch-size finish-tail slice is priced over every corpus shape (R137, `docs/src/dev/negative/mt-stream.md` `### The deep rows' tail slice content key`). The gain class is `text` (+14 to +30 percent at 32 to 4,546 B denser frames), `zeros` (+30), `skewed` (+21) and `random` (+22), the loss class is `textreal` (-20 at 93,458 B denser), `json` (-18 to -28) and `jsonreal` (-24), and `dll100` is flat. `textreal` is prose with a wide alphabet and it loses, so the prose-versus-record split the Best row's head-twin statistic suggested does not hold.

No pre-first-post head statistic separates the classes. Priced and refused: the 128 KiB head class (`text` and `textreal` both Dense, twin shares 0.83 to 0.88 against 0.34, both under the far bar), the sampled alphabet (`json` 38, `text` 67, `textreal` 69), the 4 MiB far screen (rejects `text`, `json` and `textreal` at the landed bar, arms `jsonreal` alone), byte entropy (4.64 to 5.13 bits across the set), the head's own l19 ratio (13.45 percent on `text` against 13.61 on `json`), and `far_repeat_dominant` at 1, 2 and 4 MiB reaches (false everywhere, its 4 KiB stride never aligns with `text`'s 2,932,084-byte tiling period).

The realized-evidence form is refused too (same page, `### The deep rows' tail slice adaptive form`). The deep rows' epoch job size is 8 MiB (opt and ultra) and 4 MiB (btlazy) over `burst_jobs` jobs, so epoch zero ends at 64 MiB at w8 and 128 MiB at w16: a 32 MiB open stream assembles no job before the stream end and the tail slice is the entire grid. A realized ratio therefore needs a mid-tail barrier, and the barrier costs the one crossing wave the epoch slice saves. `text.ultra` w8 reads 38 with an epoch-size probe job and 43 with a 1 MiB probe against the epoch slice's 57 and stock's 48, while a barrier followed by the correct worker-filling slice still loses 30 to 42 percent on the loss class.

## Refused statistic

The realized output-to-input ratio interleaves the two classes over its whole range: 0.003 percent on `zeros`, 6.7 on `text`, 50 on `skewed` and 100 on `random` for the gainers, against 9.3 on `jsonreal`, 13.6 on `json` and 28.2 on `textreal` for the losers. The 1 MiB probe inverts `text` against `json` outright at 19.9 and 13.6 percent. The fill-to-parse share that does order the classes is a duration, and a schedule input that reads it makes the frame bytes depend on timing.

## Reopen condition

A deterministic parse-cost statistic cheaper than a full parse, validated on the census's gainers (`text`, `zeros`, `skewed`, `random`) and losers (`textreal`, `json`, `jsonreal`), with the bar that the `json` cells stay within 2 percent of stock and `dll100` flat, and a use for it that does not need a mid-tail barrier.

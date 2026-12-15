---
id: block-size-l9-peak
description: The level-9 block-size 128 KiB peak is the reach probe's frame-level verdict
status: done
priority: 2
type: task
tags: [encode, floor, question]
created_at: 2026-12-10T08:28:31.615139341Z
updated_at: 2026-12-15T04:44:31.628321308Z
done_at: 2026-12-15T04:43:06.37264084Z
---
Item: the level-9 block-size curve peaks at the 128 KiB cap.

State: closed. The peak is the reach probe's frame-level verdict. Level-9 json is a 32 MiB declared frame on the chain row, so `reach_probe` resolves its chain reach from the first 2 MiB before the header: the 128 KiB cell runs the Shrink parse (W12) and the 256 KiB cell runs the Keep parse (W22).

## Measurements

Block-cap bisect of the 32 MiB json (bulk single-thread, one encode per cell, checksums off, 2026-12-15), with the l3 and l13 cells as controls and the verdict forced both ways:

| cap | json.l3 | json.l9 | json.l13 | l9 verdict | l9 Keep | l9 Shrink |
|---|---:|---:|---:|---|---:|---:|
| 8 KiB | 6,521,704 | 4,872,635 | 4,876,194 | Shrink | 4,935,829 | 4,872,635 |
| 16 KiB | 6,415,101 | 4,750,055 | 4,754,864 | Shrink | 4,777,891 | 4,750,055 |
| 32 KiB | 6,366,371 | 4,696,557 | 4,685,426 | Shrink | 4,720,082 | 4,696,557 |
| 64 KiB | 6,346,081 | 4,668,887 | 4,648,379 | Shrink | 4,704,862 | 4,668,887 |
| 128 KiB | 6,336,103 | 4,661,008 | 4,635,395 | Shrink | 4,707,627 | 4,661,008 |
| 192 KiB | 6,333,724 | 4,659,332 | 4,630,916 | Shrink | 4,714,209 | 4,659,332 |
| 208 KiB | 6,333,721 | 4,711,761 | 4,631,013 | Keep | n/a | n/a |
| 224 KiB | 6,333,390 | 4,714,338 | 4,630,392 | Keep | 4,714,338 | 4,658,672 |
| 256 KiB | 6,333,639 | 4,717,544 | 4,630,076 | Keep | 4,717,544 | 4,658,169 |

The legal range is monotone and every legal cell takes Shrink: 4,872,635 B at 8 KiB down to 4,661,008 B at 128 KiB. Forced Shrink at 256 KiB reads 4,658,169 B, 2,839 B under the 128 KiB cell for 128 fewer blocks, which is 22 B per block against the description census's 5,538 B on this cell, whose 273 counted blocks are the frame's 257 plus the probe's discarded 16-block keep span. Forced Keep reads 4,707,627 B at 128 KiB and 4,717,544 B at 256 KiB, with its shallow minimum at 64 KiB (4,704,862 B), so its whole block-size response over those two halvings is 12,682 B, 0.27%.

## Mechanism

`reach_probe::decide_donated` rescales the donated Keep cost with `feedback_gain_with`, measured on a fixed `FEEDBACK_PROBE` of 512 KiB, which holds 4 blocks at the 128 KiB cap and 2 or 3 blocks at 208 to 256 KiB. The gain falls from 3.45% to 2.46%, the Keep cost's feedback-free rescale follows, and the Shrink decision edge falls from 2.51% to 1.85% against the fixed 2% `SHRINK_MARGIN_PCT`. The verdict crosses between 192 and 208 KiB and oscillates on the prefix's block quantization (208 KiB Keep, 216 KiB Shrink, 224 KiB Keep). Forced Keep already reads 46,619 B sparser than the stock cell at 128 KiB, which is 82% of the recorded 128-to-256 gap; the Keep family's own 128-to-256 response adds 9,917 B (0.21%) while the Shrink family gains 2,839 B over the same halving. The two matcher-side candidates are priced by the same split: `catch_up_insertions` runs only after an incompressibility-gated block and this frame's 257 blocks are all compressed, none gated, while the block-anchored literal-price and deferred-position state is bounded by the Keep family's own 0.27% response.

## Outcome

No lever. The legal curve has no peak, and the stock 128 KiB cell already takes the denser verdict, so there is nothing to recover. The 256 KiB reading compares two frame-level reach parses at an undecodable cap. The `LdmState` and the balanced storage substitution were already excluded: json's head is narrow, so the frame keeps the stock chain row with no store twin. Recorded in `docs/src/dev/perf/encoding.md` (`## Block partition geometry`) and `docs/src/dev/negative/entropy.md` (`### Level-9 block-size peak`). Reopen only if a block cap above 128 KiB becomes decodable, where the probe's gain estimate needs re-keying to the frame's block size.

## Evidence

- `docs/src/dev/perf/encoding.md` (`## Block partition geometry`, the l9 bisect table)
- `docs/src/dev/negative/entropy.md` (`### Level-9 block-size peak`)
---
id: block-size-l9-peak
description: "The level-9 block-size curve peaks at the 128 KiB cap: the 256 KiB cell reads 1.20% sparser on json"
status: open
priority: 2
type: task
tags: [encode, floor, question]
created_at: 2026-12-10T08:28:31.615139341Z
updated_at: 2026-12-10T08:28:31.615139341Z
---
Item: the level-9 block-size curve peaks at the 128 KiB cap.

State: open, unexplained. The block-partition census of 2026-12-10 (docs/src/dev/perf/encoding.md, `## Block partition geometry`) reads json at level 9 as 4,661,012 B on 128 KiB blocks against 4,717,548 B on 256 KiB blocks, +1.20 percent, while the same sweep gains from the larger block at levels 1 (+0.087 percent), 3 (+0.038) and 13 (+0.115). A per-block entropy description cost cannot produce that sign: halving the block count saves 128 descriptions of about 46 B each on json, so the level-9 parse loses roughly 63 KB of content coding to the larger block instead.

## Expected gain

Unpriced. If a per-block reset costs the level-9 parse at every block size, removing it would raise the level-9 cell without touching anything else; the census bounds the whole question at about 1 percent of `json.balanced`, which is a headline cell at x0.78.

## Blocker

The direction is not frameable: a 256 KiB block breaks `Block_Maximum_Size` and the emitter (ML code 52 in `seq_codes` panics on text, the 262,143-literal ladder in `compress_literals` panics on a literal-full 256 KiB block, a 512 KiB text frame raw-falls-back), so only json's cells can be measured and the mechanism cannot be isolated by bisecting block sizes on a shape that panics. LDM disarm leaves both cells byte-identical, so the `LdmState` is not it. The balanced row's storage substitution keys on the frame head (`consider_balanced_store`), not the block, so it is not it either.

## Evidence

- `docs/src/dev/perf/encoding.md` (`## Block partition geometry`, the census table)
- `docs/src/dev/negative/entropy.md` (`### Sub-cap block grids`, `### Post-parse splitter below the opt rows`)

## Notes

The candidates left are the chain row's per-block catch-up fill and the parse's block-anchored state, both matcher-side. The sibling conclusion from the same census is that the whole partition axis is worth at most 0.15 percent, so this item is the axis's only remaining reading above noise.

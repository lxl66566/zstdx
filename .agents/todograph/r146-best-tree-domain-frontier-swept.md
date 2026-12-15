---
id: r146-best-tree-domain-frontier-swept
description: "The Best tier's tree-domain frontier swept at level 13: the Dense class's 2 MiB point is 0.72x wall for +2.04 percent size, vetoed by text at +1005.9 percent"
status: open
priority: 2
type: decision
tags: [encode, matchers, tree-rows, ratio, decision]
created_at: 2026-12-14T11:04:33.464902825Z
updated_at: 2026-12-14T11:04:33.464902825Z
---
## Current state

R146 swept the Best rows' domain frontier over five arms of the one knob that moves it, `BtDomain`'s (`bt_log`, `chain_reach`) pair, on `textreal`, `json`, `text` and `jsonreal` at 32 MiB level 13 plus the `textreal` streaming twin, with the sizes and the level-13 geo-means from `ratio`. Record: `docs/src/dev/perf/matchers.md` `### The Best tier's tree-domain frontier, swept (R146)`; latch patch `zstdx-targets/r146-v/r146-bt-reach-log-latch.patch` with binary `zstdx-bench-latch`; proposed arm patch `r146-domainfront-2mib-dense.patch` with binary `zstdx-bench-2mib-dense`. The arms' sizes reproduce the record exactly (textreal 10,031,681 / 9,869,358 / 9,746,812 B and jsonreal 3,011,620 / 2,865,174 / 2,749,265 B at 4 / 8 / 16 MiB), and the shipped arm is the per-shape class mix byte for byte.

Measured exchange rates against the shipped arm, wall multiple and size points: `textreal` 0.19x/+44.17, 0.72x/+2.04, 1.00x/0, 1.31x/-1.62, 1.56x/-2.84 for reach 4 KiB, 2, 4, 8 and 16 MiB; `json` 1.00x/0, 2.22x/+2.83, 2.91x/+3.41, 3.95x/+3.94, 5.38x/+4.43; `text` byte-identical from 4 MiB up, +1,005.9 percent at 2 MiB and +1,586.9 at 4 KiB (its 2,932,084 B tile period); `jsonreal` 0.46x/+150.21, 0.77x/+11.50, 0.88x/+5.11, 1.00x/0, 1.15x/-4.05. Level-13 `ratio` geo-mean over eight cells: shipped +6.57, 16 MiB +7.28, 8 MiB +5.98, 4 MiB +4.37, 2 MiB -43.81, 4 KiB -61.84 percent.

The recommendation is the 2 MiB `Dense` point (0.72x wall for +2.04 points on the census's named `textreal.l13` cell, 0.70x on its streaming twin), gated by its class mate `text` (8.89x wall, +1,005.9 percent) and by the aggregate geo-mean (-43.81 percent), because no head statistic separates prose from the tiled shape (see `best-tree-domain-head-blind-spot`). The knob is exhausted as a per-class constant: the frontier is monotone with a decelerating rate (1.39x, 1.31x and 1.19x of wall per ring doubling for 2.04, 1.64 and 1.24 points), so the residue is a content key and not another domain point.

## Next slice

The operator prices the four live points against the shipped mix and either accepts the 2 MiB point behind a prose/record discriminator or keeps the mix. The `jsonreal` far class's 16 MiB point (1.15x for -4.05) and its `Dense` point (0.88x for +5.11) are the sibling `r135-jsonreal-tree-domain-trade`'s and stay that item's.

## Reopen condition

An operator bar on this table lands one of the five arms; a bounded statistic that separates `text` from `textreal` reopens the lane work, since the 2 MiB point is refused only by that key.

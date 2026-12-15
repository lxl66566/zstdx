---
id: r147-dominance-dll-deep
description: Measure the deep dll100 rungs 17-22 and close the ladder domination verdict
status: open
priority: 2
type: task
tags: [perf, encode, ladder, measurement, r147]
created_at: 2026-12-14T18:04:10.676863623Z
updated_at: 2026-12-14T18:04:10.676863623Z
---
State: open. The R147 domination pass measured rungs 1-16 on all five payloads and 17-22 on textreal/text/jsonreal/json, but the 100 MiB dll100 rows 17-22 were starved by the machine's exclusive lock (four lanes queued) and stayed unmeasured. Within the measured grid no rung is dominated on all payloads, so nothing was remapped; see docs/src/dev/perf/matchers.md, section 'The ladder's rung-by-rung table against libzstd, and the domination verdict (R147, domination)'.

## Expected gain

A domination among dll100 l17-l22 or of l18 by l19 would retire a rung from the product ladder; on the four 32 MiB payloads l19 is at least as dense as l18 and ties its rounded speed, so the deep dll100 cells decide it. The serial near-miss l8/l9 (l9 denser on all five, faster on three, slower on textreal/jsonreal by 1-2 percent) also needs one serial confirmation run before it is called a domination.

## Blocker

Lock starvation of the 100 MiB payload's deep rungs: one `matrix --mode enc-st --full-ladder --level 17,18,19,20,21,22 --shape zeros --file bench/big/dll100.raw` hold was repeatedly killed before acquiring the exclusive lock. Re-run at `--parallel 1` inside a <=3 min `flock -x` hold, one or two rungs per hold.

## Steps

1. `zstdx-bench matrix --mode enc-st --full-ladder --level <rungs> --shape zeros --file bench/big/dll100.raw --parallel <n> --budget-ms 20` inside an exclusive hold; keep the zeros cells as filler and read only the dll100 lines.
2. Fold the rows into the R147 table and re-run the domination check over all five payloads.
3. If l18 is dominated by l19 (or any deep pair qualifies), remap the dominated level's LEVEL_PARAMS entry to the dominator's and run the dump/parity test gate; otherwise close this item with the verdict recorded.
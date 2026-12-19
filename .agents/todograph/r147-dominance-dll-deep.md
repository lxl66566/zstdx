---
id: r147-dominance-dll-deep
description: Measure the deep dll100 rungs 17-22 and close the ladder domination verdict
status: done
priority: 2
type: task
tags: [perf, encode, ladder, measurement, r147]
created_at: 2026-12-14T18:04:10.676863623Z
updated_at: 2026-12-16T06:59:43.455936551Z
done_at: 2026-12-16T06:59:43.455936551Z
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

R152 lane 9 closed this item. The deep dll100 rows 17-22 were measured on base 71bb2882 with the recorded recipe at `--parallel 1 --budget-ms 20`, one rung per serial exclusive-lock hold (interleaved A/B medians, 2 rounds per side): l17 17,398,450 B at 16 against 14 MiB/s x0.857, l18 16,611,509 B at 10 against 10 x0.998, l19 16,584,145 B at 9 against 9 x0.946, l20 19,144,802 B at 9 against 8 x0.859, l21 18,825,120 B at 9 against 7 x0.810 and l22 16,585,226 B at 9 against 5 x0.610. Folded into the R147 table, the domination check over all five payloads finds no dominated rung: l19 cannot take l18 (l18 faster on text, 58 against 54 MiB/s, and dll100, 10 against 9; R135 exact bytes also put l18 274 B denser on json), l22 cannot take l21 (slower on json, 1 against 2 MiB/s), and no other deep pair clears both axes everywhere. The serial l8/l9 confirmation (five alternating rounds per payload on base 71bb2882) reproduces l9 denser on all five and faster on text, jsonreal, json and dll100 at 0.10x, 0.90x, 0.82x and 0.71x l8's wall, but still 1.022x l8's wall on textreal (per-round 1.004 to 1.029 in both orders), so l9 does not dominate l8 either. No LEVEL_PARAMS entry was remapped and no encoder code changed. Record: docs/src/dev/perf/matchers.md, section 'The ladder's rung-by-rung table against libzstd, and the domination verdict (R147, domination)'; logs bench/scratch/r152-ladder/{dll100-l17.log..dll100-l22.log,l8l9.log}.
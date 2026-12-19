---
id: opt-st-row-term
description: The opt rows' ST real-payload byte terms (jsonreal lane K loss, textreal fill depth) stay open after the R156 lane F refusal
status: open
priority: 2
type: task
tags: [perf, encode, opt, size]
created_at: 2026-12-18T16:40:00.000000000Z
updated_at: 2026-12-18T16:40:00.000000000Z
---
Current state: the opt rows' ST frames remain at `jsonreal.opt` l17 bulk-ST 2,811,332 B (+2.13 percent against zstd-17's 2,751,723 B, dominated by the R155 lane K emitted-match fill skip; no-skip 2,758,687 B) and `textreal.opt` l17 bulk-ST 9,414,625 B (+0.78 percent against zstd-17's 9,341,776 B, the fill descent depth) at base `60c363e3`.

R156 lane F priced fill budget 18/20/24/32: textreal 9,388,085 / 9,370,748 / 9,354,166 / 9,347,121 B and jsonreal 2,809,606 / 2,809,228 / 2,808,845 / 2,808,441 B. Selective descent budgets never beat the uniform budget's ~5.9 B per added fill step (extend while best compare <32 B recovers 99.2 percent of budget-32 bytes but extends 98.4 percent of binding walks; age and child-validity keys spend more steps than full budget 32; early stop on long compares loses bytes faster than steps). Clean insert variants against base over 6 pinned-core pairs: `bcd18` (child-prefetch + hoisted origin bias + budget 18) reads textreal +1.54 percent, jsonreal +0.95 percent at -26,540 / -1,726 B, with the same-profile json control at +2.18 percent on the `cand18` arm and host pair spreads of +-3 to +-9 percent; budget 20 reads +3.12 / +2.33 percent. The byte-identical insert forms separate cleanly: child-prefetch helps across the opt cells, the same-direction link-store elision raises instructions (+0.41G textreal, +0.20G jsonreal), and dropping the carried common-prefix bound cuts textreal instructions 3.9 percent but costs jsonreal +7.75 percent.

Lane K interior recovery is also wall-priced: head-local sparse anchors are about 25x more byte-efficient per anchor than the whole-interior stride (head W=256/S=4 reads 2,780,820 B against stock 2,811,332) but recover near candidates that make the DP emit more short near matches, raising `jsonreal.l17` fill walks from 7.51M to 9.01M at head W=64/S=4 and 10.74M at head W=32. Record: docs/src/dev/negative/matchers.md, 'R156 lane F: the opt rows' ST fill depth, selective descent budgets and interior recovery refused'.

Next slice: reopen with a byte-identical insert descent form that cuts per-step instructions or fill steps without the jsonreal compare-length regression, enough to fund budget 20 or deeper inside the 2 percent wall bar on both real ST cells and json; or an interior candidate source that recovers the lane K positions without changing the emitted parse's fill volume. Any landing still needs the bulk 98-frame and stream 392-frame dump gates, opt ratio sweep, mtcheck, standard suites and locked position-balanced A/B on jsonreal.opt and textreal.opt ST plus controls.

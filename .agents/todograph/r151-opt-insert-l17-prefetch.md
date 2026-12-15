---
id: r151-opt-insert-l17-prefetch
description: The opt insert-side child prefetch cuts l17 fills 23 percent and cycles 3.6 percent at +4.2 percent instructions; l17 wall still needs a clean A/B
status: open
priority: 2
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-15T18:58:02.062338976Z
updated_at: 2026-12-15T18:58:02.062338976Z
---
# r151-opt-insert-l17-prefetch

AW measured the insert-side opt descent prefetch on the R151 tree. Prefetching both children at each `insert_bt1` step cuts `textreal.l17` L1D fills by 23.18 percent and cycles by 3.64 percent, but raises instructions 4.22 percent; `dll100.l17` MT8 also removes fills and cycles. The wall timer on l19 lands at 0.85 to 1.48 percent, under the 2 percent bar, so the code was reverted and recorded in `docs/src/dev/negative/matchers.md` at `a05de958`.

Reopen on the l17 target with a millisecond-resolution position-balanced A/B (12 pairs) and a cheaper origin-offset ring index that removes the hint address arithmetic. Accept only if l17 wall clears 2 percent with l19 and l13 controls inside 1 percent and byte-identical dumps.

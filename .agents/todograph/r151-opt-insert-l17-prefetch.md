---
id: r151-opt-insert-l17-prefetch
description: The opt insert-side child prefetch cuts l17 fills 16 to 30 percent, but the R152 l17 wall A/B reads at most 1.1 percent, below the 2 percent bar
status: open
priority: 2
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-15T18:58:02.062338976Z
updated_at: 2026-12-16T14:23:00Z
---
# r151-opt-insert-l17-prefetch

AW measured the insert-side opt descent prefetch on the R151 tree. Prefetching both children at each `insert_bt1` step cuts `textreal.l17` L1D fills by 23.18 percent and cycles by 3.64 percent, but raises instructions 4.22 percent; `dll100.l17` MT8 also removes fills and cycles. The wall timer on l19 lands at 0.85 to 1.48 percent, under the 2 percent bar, so the code was reverted and recorded in `docs/src/dev/negative/matchers.md` at `a05de958`.

Reopen on the l17 target with a millisecond-resolution position-balanced A/B (12 pairs) and a cheaper origin-offset ring index that removes the hint address arithmetic. Accept only if l17 wall clears 2 percent with l19 and l13 controls inside 1 percent and byte-identical dumps.

## R152 lane 4 refusal (2026-12-16)

The l17 reopen was measured on base `142b6709`. `ring_slot_of_entry` hoists `origin + POS_BIAS` once per call and computes each child's ring slot as `2 * ((entry - origin_bias) & bt_mask)` in 32-bit arithmetic; `insert_bt1` loads the pair before `compare_from`, hints both children and keeps both entries live into the ordering arms. The hint is minimal: one 32-bit mask per child and the ring index folded into the prefetch addressing's scale-8 operand. Against base, `textreal.l17` cuts L1D demand fills 29.62 percent and branch misses 3.97 percent at +3.08 percent instructions; `dll100.l17` ST cuts fills 21.64 percent at +4.66 percent instructions, and `dll100.l17` MT8 cuts fills 16.38 percent at +4.98 percent instructions. A dead-hint reload variant cut the `textreal.l17` instruction rise to +2.21 percent at the same fills, and its cycles and four-pair wall probe read no better, so it was dropped.

Position-balanced locked A/B, ratio candidate over base with base/candidate order alternating every pair: 12 pairs `textreal.l17` ST median 0.99146 (+0.85 percent, mean +1.03), 12 pairs `dll100.l17` ST 0.99762 (+0.24 percent, mean +0.23), 12 pairs `dll100.l17` MT8 0.99832 (+0.17 percent, mean +0.08). Controls inside 1 percent: `textreal.l19` 8 pairs +0.44 percent median, `dll100.l19` -0.19, `textreal.l13` -0.10 (-0.61 mean), `dll100.l13` -0.13. Both dump ladders are byte-identical to the lane baseline (98 bulk and 392 stream frames, diff empty).

Refused: every l17 target cell stays below the 2 percent wall bar, so no encoder code lands and the tree stays at `142b6709`. Record: `docs/src/dev/negative/matchers.md`, "R152 lane 4: the opt insert descent prefetch on l17 (R151 AW reopen)". Patch and binaries: `zstdx-targets/r152-opt/r152-opt-insert-l17-prefetch.patch`, `base-target/zstdx-bench`, `v1-target/zstdx-bench`; counters and logs under `out/` and `log/`. The reopen condition narrows to a byte-identical insert form that removes the ring link load from the per-step chain (R151 AW's node-layout condition) or cuts cycles without the +3 to +5 percent instruction price the two child hints add; more hint placement or address arithmetic has no headroom left.

---
id: balanced-row-head-volume
description: "The RowHead cold-start head is priced per phase and cut: the band parses its head span with the row twin"
status: done
priority: 2
type: task
tags: [encode, matchers, balanced]
created_at: 2026-12-07T18:10:00Z
updated_at: 2026-12-07T11:06:00.787016519Z
done_at: 2026-12-07T11:05:59.250048294Z
---
The R131 lane N split put the balanced cells' whole encode excess on the `BalancedStore::RowHead` cold-start head, 184.3M Ir on jsonreal (24.7%) and 417.5M on textreal (18.6%), and the R132 lane B price resolved its phases on the same 8 MiB level-9 slices: the DUBT search is 70.4% and 76.0% of the nine-block head pass, the S4 fill 6.6% and 4.0%, the block driver plus seq emit 8.4% and 11.3%, and the handoff another 26.0M (22.0 Ir per position) on both shapes. The fill is already lazy and the handoff removal moves the encode by only -15.8M and -46.2M including its knock-on, so the two history-sharing forms cannot pay and the residue is the tree's per-search volume at the ratio-pinned S4 depth.

The head's ratio value is the generated `text` shape (+2.53% size without it), against +0.058% jsonreal and +0.080% textreal, and no exact-twin scan separates the shapes, so the band now resolves `BALANCED_ROW_HEAD_COLD_START = false` and parses its head span with the row twin, with the head's code kept behind that const. Whole-encode Ir moves -16.31% on jsonreal and -7.75% on textreal, the locked A/B moves jsonreal.balanced x1.103 and textreal.balanced x1.069 with the controls flat, and the 120-cell geometric mean moves +9.51% to +9.45%. The tables, per-cell ratio deltas and gates are in docs/src/dev/perf/matchers.md; the bounded forms are in docs/src/dev/negative/matchers.md. The reopen condition is a head discriminator that separates the tiled `text` shape from textreal, or a band policy keyed on something other than the content class.
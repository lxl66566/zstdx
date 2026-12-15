---
id: r147-block-boundary-decision
description: "Operator decision: adopt a content-adaptive block boundary for the dll100 rows, or keep the fixed 128 KiB cut (R147 priced both rules)."
status: done
priority: 2
type: decision
tags: [encoding, ratio]
created_at: 2026-12-14T16:28:45.496347596Z
updated_at: 2026-12-14T19:08:02.110200347Z
done_at: 2026-12-14T19:08:02.110200347Z
---
R147 priced two content-adaptive boundary rules on the encode path: match-stream stationarity (adjacent 8 KiB chunk matched-byte density) and literal/code histogram divergence against the block prefix, both oracle-gated by the post-parse estimator. Frame bytes were measured against the fixed cut at 32/128/256 KiB on textreal, dll100, jsonreal and json, bulk-ST and stream-mt8, with json.fastest as the wall-sensitive control.

Only dll100 moves: -0.19% at L9 and -0.54% at best (bulk), -0.21% and -0.54% (stream-mt8), at the 128 KiB cap. No ladder level reaches those sizes: dll100 L10-L12 are 17% larger and L13 is 0.03% larger at about 2x the wall, so the gain survives the ladder test but is 10-100x below an adjacent-level size step. The price is 4-6% of encode instructions on every shape, 12-26% wall on dll100.l9 at the 32 KiB cap and 24-36% on json.fastest. At 256 KiB nothing is frameable: dll100 hits the ML ladder's unreachable 131,074-byte match and the surviving frames fail the decode cap, so that control is a density ceiling only. textreal moves 0.00-0.01%, jsonreal loses 0.02-0.04%, json is flat.

Decision wanted: keep the fixed cut (the recorded recommendation) or fund a cheaper locality detector scoped to the dll100 rows, with a wall budget of at most 1-2%.
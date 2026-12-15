---
id: r137-frame-entropy-plan-known-cost
description: "Frame-level entropy plan: measured-cost repeat pricing on a bounded tie band is the one open slice; the whole description budget is 0.12-1.16%"
status: open
priority: 3
type: task
tags: [ratio, encode, entropy]
created_at: 2026-12-11T04:50:18.574141282Z
updated_at: 2026-12-11T04:50:18.574141282Z
---
## Current state

The R137 census priced the frame-level table plan on 32 MiB json/text/jsonreal/textreal at levels 9, 13 and 19; the refusal is recorded in docs/src/dev/negative/entropy.md. Table descriptions total 0.12-0.18% of the frame on json, 0.33-0.43% on text and textreal and 1.07-1.16% on jsonreal, so the geo-mean of the impossible zero-description bound is 0.39% and no legal plan reaches the round's 0.3% bar. Measured alternatives all lose: forcing the previous sequence table +0.27..+1.28%, forcing a fresh one +0.01..+0.25%, forcing predefined +7..+16%, building literal tables over the frame's union alphabet +0.16..+0.25% on the real axes, and pricing the fresh sequence table by its measured cost instead of the entropy bound +0.004..+0.11%.

## Next slice

The census leaves one direction open: price the sequence repeat/fresh compare by the measured fresh candidate only on blocks where the estimate sits near the tie, so the extra table build is paid where the decision can flip. The whole-compare exact arm is what loses end to end, so the slice is a bounded band around the estimate's tie rather than the compare itself. The probe costs one table build per candidate block, which is what the wall side has to fund.

## Reopen condition

A frame shape or level whose table descriptions exceed 0.5% of the frame, or a measured-cost probe that flips decisions inside a band and reads denser on the textreal axis where the exact arm comes closest.
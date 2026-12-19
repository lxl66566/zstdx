---
id: r137-frame-entropy-plan-known-cost
description: "Frame-level entropy plan: measured-cost repeat pricing on a bounded tie band is refused on the R152 tree; the whole description budget is 0.12-1.16%"
status: done
priority: 3
type: task
tags: [ratio, encode, entropy]
created_at: 2026-12-11T04:50:18.574141282Z
updated_at: 2026-12-16T06:30:20.870667353Z
done_at: 2026-12-16T06:30:20.870667353Z
---
## Current state

The R137 census priced the frame-level table plan on 32 MiB json/text/jsonreal/textreal at levels 9, 13 and 19; the refusal is recorded in docs/src/dev/negative/entropy.md. Table descriptions total 0.12-0.18% of the frame on json, 0.33-0.43% on text and textreal and 1.07-1.16% on jsonreal, so the geo-mean of the impossible zero-description bound is 0.39% and no legal plan reaches the round's 0.3% bar. Measured alternatives all lose: forcing the previous sequence table +0.27..+1.28%, forcing a fresh one +0.01..+0.25%, forcing predefined +7..+16%, building literal tables over the frame's union alphabet +0.16..+0.25% on the real axes, and pricing the fresh sequence table by its measured cost instead of the entropy bound +0.004..+0.11%.

## Next slice

The census leaves one direction open: price the sequence repeat/fresh compare by the measured fresh candidate only on blocks where the estimate sits near the tie, so the extra table build is paid where the decision can flip. The whole-compare exact arm is what loses end to end, so the slice is a bounded band around the estimate's tie rather than the compare itself. The probe costs one table build per candidate block, which is what the wall side has to fund.

## Reopen condition

A frame shape or level whose table descriptions exceed 0.5% of the frame, or a measured-cost probe that flips decisions inside a band and reads denser on the textreal axis where the exact arm comes closest.

## R152 lane 7 closure (2026-12-16)

The 512-bit tie-band probe was rebuilt on base `8135cab5` from the landed heuristic path and refused. Across 20 cells at levels 3, 9, 13 and 19 the band census reads 11,974 decision points with 10,593 inside 512 bits (508/1,140/2,235/4,319/7,046/9,420 at 8/16/32/64/128/256), 1,329 flips (1,178 to repeat, 151 to fresh) and all 20 frames moved. The 16-cell geo-mean gain is 0.00450% and the 20-cell gain 0.00376%; textreal is denser at all four levels while jsonreal.l19 reads +85 B (+0.00323%) sparser, so the real-axis landing condition fails, and the worst cell remains json.l9 +241 B. Locked position-balanced bulk A/B medians read textreal l9/l13/l19 +0.32%/-2.56%/-1.44%, jsonreal l9/l13/l19 +0.19%/-0.20%/-1.40%, json l9 -0.31% and the text l9 control 0.00%, with no affected cell regressing 2%; 21 candidate frames at levels 9/13/19 pass the dump roundtrip gate. No code lands. Patch `r152-tie-band.patch`, binaries and logs stay under `/root/programs/fork/zstdx-targets/r152-entropy/`; record in `docs/src/dev/negative/entropy.md` `### Measured-cost repeat tie band`. Reopen only on a sequence-estimate or table-description change that cuts the per-block comparison error near 3 bits mean (about 20x) or a frame whose table descriptions exceed 0.5%, plus removal of the jsonreal.l19 loss for a real-axis landing.

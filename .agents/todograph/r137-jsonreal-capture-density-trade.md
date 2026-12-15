---
id: r137-jsonreal-capture-density-trade
description: jsonreal l1 keeps the far capture for 2.2 percent density at 212 percent stream-mt8 wall; the operator owns the class decision
status: open
priority: 2
type: decision
tags: [encode, mt, ldm, decision]
created_at: 2026-12-11T07:19:02.423752147Z
updated_at: 2026-12-11T07:19:10.209032566Z
---
The landed far-twin density bar keeps `jsonreal`'s capture armed at l1 because demoting it loses 2.202 percent of the frame (4,239,270 to 4,332,623 B) at `jsonreal.fastest.stream-mt8`, which the 0.3 percent size bar forbids. The same trade at l3 reads the other way, -0.420 percent, and the head statistic cannot see the level. The armed side costs 3.12x the disarm arm's wall on the stream-mt8 cell (1506 against 4696 MiB/s) and 1.07 percent on the bulk cells.

Against libzstd the recorded `jsonreal.fastest.stream-mt8` ratio is x1.58 and the disarm arm's wall is 3.12x faster, so the demoted cell would read about x0.51 as an upper bound (the disarm arm skipped the screen scan). The choice is therefore 2.2 percent of density for a 3.1x stream-mt8 wall on the l1 cells, with the l3 cells already worth demoting at -0.42 percent.

## Decision

Keep `jsonreal`'s l1 capture for 2.2 percent density at a 3.1x stream-mt8 wall, or release the far class there for parity-ish wall at 2.2 percent sparser l1 frames.

## Evidence

- `docs/src/dev/negative/mt-stream.md` (`### The capture's content key is the head's far-twin density (R137)`)
- `docs/src/dev/perf/matchers.md` (`### The accept bar's far-repeat density (R137)`)
- `docs/src/dev/bench/matrix.md` (`jsonreal.fastest` x1.22 st and 1.58 stream-mt8)

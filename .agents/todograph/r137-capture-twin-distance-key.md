---
id: r137-capture-twin-distance-key
description: "The capture's accept bar is distance-blind: jsonreal l3 would demote at +116 percent wall, and the paying classes pay the accept-side scan span"
status: open
priority: 2
type: task
tags: [perf, encode, mt, screen, ldm]
created_at: 2026-12-11T07:18:59.79101113Z
updated_at: 2026-12-11T07:19:21.268743576Z
---
R137 raised the far screen's accept bar to the far-repeat density class (`TWIN_ACCEPT = 4096`), which disarms the prose class (`textreal`) while keeping `jsonreal`, `dll100` and duplicated-block frames armed. The statistic is distance-blind: it counts every content-aligned 64-byte-window twin in the 4 MiB sample whatever its lag.

Two measured cells sit on that blindness. `jsonreal.fastest.stream-mt8` l3 reads 1309 armed against 2823 demoted, a +116 percent wall for -0.42 percent bytes, and the frame's own head cannot tell that the 2 MiB row window already reaches the twin mass that pays nothing here. The same statistic's accept path pays the span it walks: `dll32` l1 and l3 read 3 to 5 percent behind on all six bulk, stream-st and stream-mt8 cells because its accept moved from about 1.3 to 3.25 MiB, and the prose class pays the full 4 MiB to reject, 2 percent on `textreal`'s bulk cells.

## Reopen condition

A twin count that carries each twin's position, so the bar can require a lag beyond the row's window and reject the near-field prose mass before the sample's end. The gear scan already computes the position at every trigger, and the table stores one u64 per slot, so the position is a second array or a packed word in the existing slot, with no added per-byte pass. Bars: `jsonreal` l3 demotes, `textreal` keeps its disarm, and `dll32`'s accept returns to the old span or the tax is priced.

## Evidence

- `docs/src/dev/negative/mt-stream.md` (`### The capture's content key is the head's far-twin density (R137)`)
- `docs/src/dev/perf/matchers.md` (`### The accept bar's far-repeat density (R137)`)
- `docs/src/dev/perf/mt-stream.md` (`## The fast rows' capture is keyed on the head's far-twin density`)

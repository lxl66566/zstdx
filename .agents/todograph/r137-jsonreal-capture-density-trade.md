---
id: r137-jsonreal-capture-density-trade
description: "jsonreal's far capture is released at every screened level: +2.202 percent bytes at stream-mt8 l1 for 3.04x its wall and -0.420 at l3 for 2.41x"
status: done
priority: 2
type: decision
tags: [encode, mt, ldm, decision]
created_at: 2026-12-11T07:19:02.423752147Z
updated_at: 2026-12-11T12:21:50.349915579Z
done_at: 2026-12-11T12:21:50.349915579Z
---
The R138 frontier took the decision: jsonreal demotes at every level the screen runs. Level 1 pays 2.202 percent bytes at `stream-mt8` for 3.04x that cell's wall and 1.882 percent at `stream-st` for 5.5 percent, and moves no size at `bulk-st`. Level 3 reads 0.420 percent denser demoted at 2.41x the `stream-mt8` wall. Level 9 is byte-identical because the balanced row never screens.

## Evidence

- `docs/src/dev/perf/matchers.md` (`### The accept bar's fill lag (R138)`)
- `docs/src/dev/negative/mt-stream.md` (`### The capture's content key is the head's far-twin density (R137)`)
- `crates/zstdx/src/encoding/far_screen.rs` (`BarLag`)

## Residue

The level-1 wall prize concentrates in the mt cell: 5.5 percent at `stream-st`, 2.4 at `bulk-st`. The demoted level-1 `stream-mt` frame reads 1.3 percent under libzstd (4,332,623 against 4,276,812 B) where the armed frame read 1.0 percent over. The accept-side span tax belongs to `far-screen-twin-scan-cost`.
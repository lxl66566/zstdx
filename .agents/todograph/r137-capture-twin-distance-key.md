---
id: r137-capture-twin-distance-key
description: "The accept bar now carries its fill lag: jsonreal demotes at every screened level, dll32 and dll100 keep the capture at their 3.56 MiB fill"
status: done
priority: 2
type: task
tags: [perf, encode, mt, screen, ldm]
created_at: 2026-12-11T07:18:59.79101113Z
updated_at: 2026-12-11T12:21:53.350710963Z
done_at: 2026-12-11T12:21:53.350710963Z
---
The lag-keyed bar landed in R138. `twin_scan` takes a `BarLag`, and the screen requires the bar past `REJECT_SPAN`; the opt rows' strip-fill key keeps `BarLag::Any`. The aggregate count's fill position carries the lag, so the per-slot position array this item priced is not needed.

Bars met: jsonreal demotes at every screened level (level 3 reads 0.420 percent denser at 2.41x the stream-mt wall), textreal keeps its disarm, and dll32/dll100 keep the capture at every size. Measured fills: jsonreal 0.89 MiB, dll32 and dll100 3.56 MiB, textreal 879 twins over the sample.

## Residue

jsonreal now rejects at 0.89 MiB, the same walk its accept took, and the paying classes still walk to 3.56 MiB. The accept-side span tax stays with `far-screen-twin-scan-cost`.

## Evidence

- `docs/src/dev/perf/matchers.md` (`### The accept bar's fill lag (R138)`)
- `crates/zstdx/src/encoding/far_screen.rs` (`BarLag::Far`)
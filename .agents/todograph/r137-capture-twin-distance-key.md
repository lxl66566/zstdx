---
id: r137-capture-twin-distance-key
description: "The accept bar carries its fill lag: jsonreal demotes at every screened level, dll32 and dll100 keep the capture at their last-quarter-MiB fill"
status: done
priority: 2
type: task
tags: [perf, encode, mt, screen, ldm]
created_at: 2026-12-11T07:18:59.79101113Z
updated_at: 2026-12-11T14:10:00Z
done_at: 2026-12-11T14:10:00.000000000Z
---
The lag-keyed bar landed in R138. `twin_scan` takes a `BarLag`, and the screen requires the bar past `REJECT_SPAN`; the opt rows' strip-fill key keeps `BarLag::Any`. The aggregate count's fill position carries the lag, so the per-slot position array this item priced is not needed.

Bars met: jsonreal demotes at every screened level (level 3 reads 0.420 percent denser at 2.41x the stream-mt wall), textreal keeps its disarm, and dll32/dll100 keep the capture at every size. Measured on the landed 1-in-256 trigger grid: jsonreal fills the bar at 0.52 MiB, dll32 and dll100 in their last quarter MiB (3.86 MiB in walk order), and textreal carries 277 twins over the sample, 1.85x under the bar.

## Residue

jsonreal now rejects at 0.52 MiB, where its evidence sits, and the paying classes still walk to their 3.86 MiB fill. The accept-side span tax closed in the same landing, see `far-screen-twin-scan-cost`.

## Evidence

- `docs/src/dev/perf/matchers.md` (`### The accept bar's fill lag (R138)`)
- `crates/zstdx/src/encoding/far_screen.rs` (`BarLag::Far`)

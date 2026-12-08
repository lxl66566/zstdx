---
id: ratio-geomean-record
description: "The ratio sweep's own geo-mean reads +4.02% where the 2026-12-07 pass recorded +9.45%, at byte-identical cells"
status: open
priority: 2
type: task
tags: [bench, measurement]
created_at: 2026-12-08T00:00:00Z
updated_at: 2026-12-08T00:00:00Z
---
The R133 gate reproduced the base's 120 ratio cells byte for byte and found the sweep's summary block disagreeing with the recorded figure: the run prints a +4.02 percent geo-mean (per mode bulk-st +2.23, bulk-mt +5.84, stream-st +2.20, stream-mt +5.85) where the 2026-11-30 and 2026-12-07 passes recorded +9.45 to +9.51 percent, and the R132 gate read +9.45 percent on a tree the R133 gate also reproduces.

Per-cell identity against a base build rules out a byte move, so either the summary aggregation changed, or the recorded figures came from a different corpus or pairing. `geomean_pct` averages `ln(1 + Δ)` over the comparison set, and the entry point takes `--shape`/`--level`/`--mode` filters, so a narrower run's summary is a different statistic.

Reproduce: `zstdx-bench ratio` on two builds at the same commit should print the same geo-mean, and the 2026-12-07 pass's log under `bench/data` should carry its own summary block. Reconcile the record before any future round quotes a geo-mean as a gate.

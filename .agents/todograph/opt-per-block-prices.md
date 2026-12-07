---
id: opt-per-block-prices
description: "Per-block measured price seeding on the opt rows: falsified, the carry is coverage not staleness"
status: done
priority: 2
type: task
tags: [perf, encode, lever]
created_at: 2026-12-07T05:42:18.300709853Z
updated_at: 2026-12-07T05:42:19.147129943Z
done_at: 2026-12-07T05:42:19.147129943Z
---
Price seeding for the opt rows from the current block's own measured statistics, instead of the stale carried table.

## Result

Falsified at the ceiling stage on 2026-12-07, no source change. With each block's DP re-run over a restored index snapshot and priced from that block's own emission, the size ceiling is text −0.100% and dll100 −0.041% to −0.081%, and the same form costs +0.127% on json.opt, +0.436% on jsonreal.opt, +0.895% on json.ultra and +3.533% on skewed.opt. The carry's role is coverage of codes a block does not emit, not staleness. Record in `docs/src/dev/negative/matchers.md`.

## Reopening condition

A form that keeps the accumulated table as the prior for unemitted codes and applies only a bounded block weight to the emitted ones.

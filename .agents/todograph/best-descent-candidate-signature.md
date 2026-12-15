---
id: "best-descent-candidate-signature"
description: "The Best tier's compare pays 27 percent of the cell on a candidate load the descent could already hold"
status: open
priority: 1
type: task
tags: [perf, encode, matchers, tree-rows]
created_at: 2026-12-13T00:40:00.000000000Z
updated_at: 2026-12-13T00:40:00.000000000Z
---

The Best tier's compare primitives own 32.3 percent of `textreal.best`'s cycles, and the first-word `cmp` alone owns 27.0. Every count call loads the candidate's first word from the window, which is a demand fill on 1.43 of the 145.5M calls per 32 MiB. The descent already loads the node that names the candidate.

## Expected gain

Up to 27 percent of the cell's cycles, i.e. about 168 ms per 32 MiB on textreal, minus the node footprint the signature costs. The price is the node layout: a wider slot trades fills per step against fills per candidate.

## Blocker

The signature is only valid while the window bytes it copies are unchanged, so the ring's slot lifetime and the insert path's overwrite order decide where it can be stored. A stale signature yields a false match, never a miss, so the form needs the same insertion-time invariant the node's link already carries.

## Notes

R140 lane I measured the chain. The per-line cycle shares are in `docs/src/dev/negative/matchers.md`, "The Best tier's descent dependency chain (R140)", and the per-depth step table there gives the candidate density each depth class carries.

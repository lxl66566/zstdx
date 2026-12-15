---
id: best-descent-candidate-signature
description: "The Best tier's candidate signature: the wide word costs 20.3 percent of the cell and the narrow prefix resolves 1 percent of the counts"
status: done
priority: 1
type: task
tags: [perf, encode, matchers, tree-rows]
created_at: 2026-12-13T00:40:00Z
updated_at: 2026-12-13T11:53:25.357341837Z
done_at: 2026-12-13T11:52:59.032326518Z
---
The Best tier's compare primitives own 32.3 percent of `textreal.best`'s cycles, and the first-word `cmp` alone owns 27.0. Every count call loads the candidate's first word from the window, which the item reads as a demand fill on 1.43 of the 145.5M calls per 32 MiB. The descent already loads the node that names the candidate.

## Expected gain

Up to 27 percent of the cell's cycles, i.e. about 168 ms per 32 MiB on textreal, minus the node footprint the signature costs. The price is the node layout: a wider slot trades fills per step against fills per candidate.

## Blocker

The signature is only valid while the window bytes it copies are unchanged, so the ring's slot lifetime and the insert path's overwrite order decide where it can be stored. A stale signature yields a false match, never a miss, so the form needs the same insertion-time invariant the node's link already carries.

## Notes

R140 lane I measured the chain. The per-line cycle shares are in `docs/src/dev/negative/matchers.md`, "The Best tier's descent dependency chain (R140)", and the per-depth step table there gives the candidate density each depth class carries.

## Verdict

Closed on the measured frontier. The narrow forms (a `u32` slot in the ring, a `u8`/`u16` prefix, a parallel array, a reject-only side table) resolve 0.80 percent of `textreal.best`'s count calls and 1.02 percent of `jsonreal.best`'s, because both walks are keyed on the 5-byte tree hash and their compares resolve at 4 to 7 bytes or past 8. Four ring bytes per position cost 18.6 and 5.4 percent of the two cells' wall and the read path returns 0.2 and 0.9 percent of it; R140's 8-byte word, the only width that answers 63 percent of the steps, was +20.3 percent of the cell. The blocker's hazard is real and cheap to close (a per-step freshness guard, byte-identical over all 490 dump cells) and it does not change the price. The item's 1.43 fills per call is the cell's whole count-call traffic; R140's fills delta puts the candidate window line at about 3 percent of the calls, and the ordering byte needs that line at every width below 8 bytes.

Measurement and frontier: `docs/src/dev/perf/matchers.md`, "The Best tier's narrow candidate signature (R141)"; refusal and reopen condition: `docs/src/dev/negative/matchers.md`, same section name.

## Reopen condition

Only with a candidate set served from the existing 8 bytes per position: a node whose two child links fit 6 bytes or less (the R133 pair, refused at 98 MiB) or a stored position narrow enough that a `u32` slot lands inside the same line (the R133 masked ring index). A larger L3 reopens the price half and not the 0.2 percent benefit half.
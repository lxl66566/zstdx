---
id: r147-review-residue
description: "R147 review: the row search has no removable duplicate work (priced), and the scan census's sort histogram is one band low at every boundary"
status: open
priority: 2
type: task
tags: [perf, matcher, tooling]
created_at: 2026-12-14T16:36:57.676498293Z
updated_at: 2026-12-14T16:36:57.676498293Z
---
R147 reviewed the R146 hot-path landings (row search, repcode continuation prefetch, far-sort cap, uniform gate, decode wildcopy) for dead state, duplicate computation and narration drift.

Closed with evidence. The row search's `reach = (pos_abs - win_base).min(max_window)` re-derives `pos.idx()`, but LLVM already common-subexpressions it: replacing it with `(idx as u64).min(max_window)` reads 1,367,305,571 against 1,367,306,139 Ir on an 8 MiB `textreal` level-6 encode, a 568-instruction residue, so no subtraction is live. `row_search_cap`'s `t.head(hash) & row_mask` re-tests the mask `row_insert` applied at the write entry, and stays as the read side's only defense against a stale pooled head byte after a row-geometry change (a removed mask changes the rotation on exactly that path). `row_fill_grid`'s head read and slot mask in `row_fill_prefetch` are not the insert's: two block hashes can share a row, so the head advances between the prefetch and the insert. The post-emit `row_prefetch` hash of `start + ml` is recomputed by the next scan body iteration; carrying it across the macro's restart labels is the re-roll the scan body's register allocation cannot take. `prefetch_line`'s `((cand | 63) + 1).min(win.len() - 1)` clamp is load-bearing: `ptr.add` requires the index in bounds, so the prefetch tolerating any address does not license dropping it. The far-sort cap's five-point sweep prices 1 MiB as the density point against the shipped 2 MiB, and re-reads the two non-binding cells' readings as the descent prologue's extra `min`.

Open: `census::cmp`'s `SORT_BAND` predicate is `SORT_BOUNDS.partition_point(|&b| b < ml)` while the bands are documented half-open `[0, 4), [4, 8), ...`, so a compare resolving exactly at a boundary lands in the lower band. On a 1 MiB `textreal` level-1 pass `lt4=9741` and `bands[0]=9741` agree only because no compare resolved exactly 4 there; `CMP_LT4` counts `ml < 4`. The fix is `partition_point(|&b| b <= ml)` plus a boundary test over 3/4/7/8/15/16/31/32/63/64/65, and it is measurement-only (the feature is compiled out of every timing and release binary). Not landed in R147 because it sits outside that review's three hunts.

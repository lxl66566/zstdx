---
id: dubt-null-link-phantom-band
description: The DUBT null link passes the distance range check within max_window below a 4 GiB boundary
status: done
priority: 3
type: task
tags: [encode, matchers]
created_at: 2026-12-07T09:02:52.735838846Z
updated_at: 2026-12-07T10:40:11.361775527Z
done_at: 2026-12-07T10:40:11.361775527Z
---
Item: the DUBT null link is live by arithmetic in a thin band.

`PackedPos::dist` resolves the null link (stored form 0) to `pos mod 2^32`, so within `max_window` below a 4 GiB boundary the null link's distance lands inside the span and passes the descent/chain range checks that every other stale value dies on. The absolute form this round replaced (`pos - (pos mod 2^32)`) has the identical band: the u32 port's `unpack` doc already states "a stale entry from an earlier 4 GiB period rebuilds as a phantom inside that band".

What holds today is the slot check, not the arithmetic: the unsorted-chain walk breaks on `*node.add(1) != UNSORTED`, and the nullify block only clears a node whose ring slot carries the mark, so ring slot 0's residue decides between wasted work, a lost chain (ratio) and nothing. No foreign read or write is reachable: `bt` access is masked, and `insert_dubt1`/the descent range-check before any window index is derived.

So the sentinel is dead by arithmetic everywhere except one band per 4 GiB cycle, which is the recorded "re-derive the sentinel when the coordinate domain gains a shift" lesson. A fix either stores the null link's slot with enough bias to resolve past the span (a store-side change, which moves bytes) or tests the slot value before the range check (a compare per step in the walk). Neither is free, and the R131 distance resolve neither widened nor narrowed the band; it is recorded so the next descent form does not rediscover it as a new hole.
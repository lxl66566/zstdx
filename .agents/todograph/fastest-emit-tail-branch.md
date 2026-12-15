---
id: fastest-emit-tail-branch
description: "The Fastest row's emit tail: every branchless spelling loses to the 50/50 test, -0.3 to -2.0 percent measured"
status: done
priority: 3
type: task
tags: [perf, encode, matcher, fastest]
created_at: 2026-12-10T09:32:35.510270301Z
updated_at: 2026-12-11T08:46:15.814867474Z
done_at: 2026-12-11T08:46:15.814867474Z
---
Item: the Fastest row's emit tail, `ll == 0`.

State: closed, refused by measurement. Three byte-identical spellings of `push_seq_packed`'s tail all lose on the two real Fastest cells, so the branch the R135 attribution priced at 2.3 and 1.2 percent is the cheap side of its own trade. Record: `docs/src/dev/negative/matchers.md`, "The Fastest row's emit tail and forward extend (R137)".

Numbers: locked position-alternating A/B, 32 MiB level 1, 6 rounds a side, medians of `textreal.fastest` and `jsonreal.fastest`. Merging `ll == 0` into the store arm reads -0.3 and -1.5 percent. The unconditional anchor store with `publish(end + min(ll, 8))` and a rare `ll > 8` append reads -1.2 and -2.0. Keeping the empty run's early return with a branchless `<= 8` arm reads 0.0 and -1.6.

Mechanism: the branch class does shrink, callgrind reads textreal mispredicts 8.90M -> 7.82M, but hardware reads the same change as 7.19M -> 6.92M misses, 0.7 percent of the cell. An empty run pays the anchor word's load and store, and the shared tail loses the constant fold that `pack_seq(0, ml, of)` and `do_offset_history(of, 0, rep)` give it, about three instructions each over half the sequences. The third form separates the two terms and still loses, so the scan loop's allocation moves with any edit here.

Reopen: a tail form that keeps the empty run's constant-folded history update and packed word while the store side stays branchless.
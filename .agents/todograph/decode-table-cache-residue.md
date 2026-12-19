---
id: decode-table-cache-residue
description: "Decode table cache residue: cold key hash cost and oversized-frame admission"
status: open
priority: 3
type: task
tags: [perf, decode]
created_at: 2026-12-17T08:42:13.626198626Z
updated_at: 2026-12-17T08:42:13.626198626Z
---
State: open. The R154 lane O two-stage decode-table cache cuts 5.22 percent of a repeated textreal.zst3 bulk decode's instructions, with a 0.107 percent cold decode and 0.25 percent fresh-decoder streaming cost from the byte-wise FNV seen-key hash, and marks frames above 384 distinct descriptions per kind oversized so dll100's streams stay uncached. Reopen needs a word-wise key hash priced against the streaming cold cells, and a bounded eviction or larger per-kind cap whose memory, poison and promotion cost is priced so dll100 repeated-frame bulk gains without the partial-set snapshot tax. Record: `docs/src/dev/bench/dec-gap.md` "The R154 description-keyed table cache and table-build diet".

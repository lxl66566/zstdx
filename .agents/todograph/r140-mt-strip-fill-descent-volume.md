---
id: r140-mt-strip-fill-descent-volume
description: The opt rows' MT strip fill holds 62 percent of the frame's instructions; cut its descent volume
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-12T18:23:39.751226944Z
updated_at: 2026-12-12T18:23:39.751226944Z
---
Current state: R140 measured the dense MT strip fill at 14.2e9 to 37.5e9 instructions on textreal.ultra w8, 23.3e9 over the 32 MiB of strip the four jobs fill, about 728 per strip position against a 16-compare insert budget, while get_all_matches moves 20.0e9 to 20.7e9. The fill is a byte-determining computation, so the span dial cannot trade it: the wall curve is recorded in docs/src/dev/negative/mt-stream.md "The opt rows MT strip density span (R140)". The premium lands on the wall directly because one wave of jobs fills at the frame start, and the bulk-mt path hides it behind the parse at two waves.

Next slice: a cheaper equivalent insert descent. The candidates are the compare per-call cap arithmetic, the two common-prefix bounds that spill across the count, and the ordering byte compares, the same ledger tree-row-descent-codegen keeps for the Best tier read on this finder. Any candidate must stay byte-identical on the strip dump and report the per-site Ir at pinned events.
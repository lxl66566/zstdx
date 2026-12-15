---
id: r140-mt-strip-fill-descent-volume
description: The opt rows' MT strip fill holds 62 percent of the frame's instructions; cut its descent volume
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-12T18:23:39.751226944Z
updated_at: 2026-12-13T07:35:49.590568796Z
---
Current state: R140 measured the dense MT strip fill at 14.2e9 to 37.5e9 instructions on textreal.ultra w8, 23.3e9 over the 32 MiB of strip the four jobs fill, about 728 per strip position against a 16-compare insert budget, while get_all_matches moves 20.0e9 to 20.7e9. The fill is a byte-determining computation, so the span dial cannot trade it: the wall curve is recorded in docs/src/dev/negative/mt-stream.md "The opt rows MT strip density span (R140)". The premium lands on the wall directly because one wave of jobs fills at the frame start, and the bulk-mt path hides it behind the parse at two waves.

Next slice: a cheaper equivalent insert descent. The candidates are the compare per-call cap arithmetic, the two common-prefix bounds that spill across the count, and the ordering byte compares, the same ledger tree-row-descent-codegen keeps for the Best tier read on this finder. Any candidate must stay byte-identical on the strip dump and report the per-site Ir at pinned events.

R141 lane E re-derived the ledger at the two cells' own scale and refused the descent forms; nothing landed. The cells: `prof enc-stream-read 19 1 bench/corpus/textreal.raw 8 owned` (116.19G instructions in 179.6 to 193.0G cycles) and `17 1 bench/corpus/jsonreal.raw 8 owned` (40.64G in 23.3 to 25.6G), with the strip crossing at 41.95 and 52.73 percent of the first cell's instructions and cycles. Events: textreal.ultra 54,638,200 inserts, 633,888,973 steps (11.60 per insert) and 7.02 B mean compare; jsonreal.opt 42,503,260 inserts, 307,577,899 steps (7.24) and 29.97 B. Per-site cycles put 36.33 and 13.24 percent of the two fills in the candidate's ring link load plus resolve and 34.98 and 34.26 in the compare body, i.e. two serialized L2 or L3 lines per step, 68 percent of the first cell's fill. The four instruction sites carry 5.39 to 11.06 percent of the fill each and issue behind those loads (the acceptance test is byte-determining through the sweep's stride, the ordering compares are the insertion path); the link-pair-read form is byte-identical, +0.28 percent instructions, +1.1 percent demand fills and 0.9983/0.9944 wall against a same-binary control of 1.0022/0.9855. Ledger in docs/src/dev/perf/mt-stream.md, 'The opt rows' MT strip fill ledger (R141)', refusal in docs/src/dev/negative/mt-stream.md, 'The opt rows' MT strip fill descent forms (R141)'.

Next slice: the reopen condition is a node form whose link pair and leading word share one line at 8 bytes per position (R140's node-carried signature condition, with its per-node freshness tag), or a host whose ring and strip loads reach DRAM instead of L2 and L3. Instruction forms in this loop are priced out: the fill's 68 percent sits on two serialized loads and the named sites issue under them.
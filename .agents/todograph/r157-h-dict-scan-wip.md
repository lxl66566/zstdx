---
id: r157-h-dict-scan-wip
description: "R157 lane H stopped WIP: shared entropy restore skips and dfast attached dictionary probe preloads"
status: open
priority: 3
type: task
tags: [perf, encode, dict]
created_at: 2026-12-19T07:02:54.516931509Z
updated_at: 2026-12-19T07:02:54.516931509Z
---
## Current state

R157 lane H was stopped when concurrency dropped to two; no code is merged. The WIP patch is saved at `/root/programs/fork/zstdx-targets/r157-h/wip-h.patch` against base `522ef736`. It contains two unmeasured groups.

The seed restore skips redundant `Arc::clone` calls when the live entropy slot or dictionary attach already shares the same pointer, skips clearing empty tree buffers on non-tree family restores, and skips copying empty row heads. The dfast attached probe preloads the dictionary long and small table entries (`dict_l0`, `dict_s0`, `dict_l1`) so their read latency overlaps the repcode and hash probes.

Target cells are the 110 KiB formatted dictionary 1K and 4K fast/dfast cells. The merged R157 lane D state reads json 1K L1 2.49 us, json 4K L3 7.20 us and text 4K L3 7.82 us against libzstd CDict 1.38 to 5.44 us.

## Next slice

Apply the patch to current main and resolve any conflict with R157 lane D's dictionary and entropy changes. Build dictprobe and the bench binary, measure the pinned-core five-round dictprobe A/B plus tourbillon lanes controls on the 1K and 4K cells, check the 1,976-cell bulk sweep and 216-cell stream sweep byte identity, and either land with docs and todograph updates or record a refusal with numbers.

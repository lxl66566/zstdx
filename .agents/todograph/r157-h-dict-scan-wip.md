---
id: r157-h-dict-scan-wip
description: R157 lane H WIP refused; R158 lane A landed dfast const-log attach and Huffman description bound
status: done
priority: 3
type: task
tags: [perf, encode, dict]
created_at: 2026-12-19T07:02:54.516931509Z
updated_at: 2026-12-19T07:54:53.156938694Z
done_at: 2026-12-19T07:54:53.156938694Z
---
## Current state

R157 lane H was stopped when concurrency dropped to two; no code is merged. The WIP patch is saved at `/root/programs/fork/zstdx-targets/r157-h/wip-h.patch` against base `522ef736`. It contains two unmeasured groups.

The seed restore skips redundant `Arc::clone` calls when the live entropy slot or dictionary attach already shares the same pointer, skips clearing empty tree buffers on non-tree family restores, and skips copying empty row heads. The dfast attached probe preloads the dictionary long and small table entries (`dict_l0`, `dict_s0`, `dict_l1`) so their read latency overlaps the repcode and hash probes.

Target cells are the 110 KiB formatted dictionary 1K and 4K fast/dfast cells. The merged R157 lane D state reads json 1K L1 2.49 us, json 4K L3 7.20 us and text 4K L3 7.82 us against libzstd CDict 1.38 to 5.44 us.

## Next slice

Apply the patch to current main and resolve any conflict with R157 lane D's dictionary and entropy changes. Build dictprobe and the bench binary, measure the pinned-core five-round dictprobe A/B plus tourbillon lanes controls on the 1K and 4K cells, check the 1,976-cell bulk sweep and 216-cell stream sweep byte identity, and either land with docs and todograph updates or record a refusal with numbers.

### R158 lane A

Applied `/root/programs/fork/zstdx-targets/r157-h/wip-h.patch` to current main `fdf63134` with no conflicts and measured both groups on the 110 KiB formatted dictionary fixture with pinned-core position-balanced 8-round A/B. Shared entropy restore skips read -1.0% to +0.2% (median ratios 0.993 to 1.003, inside layout spread) and were refused. Dfast attached probe preloads regressed every level 3 cell by +4.6% to +7.5% and json 1K L1 by +2.6% and were refused. Records: docs/src/dev/perf/encoding.md "Dictionary small-call dfast logs and Huffman description bound (R158 lane A)", docs/src/dev/negative/entropy.md. Residual small-call work moves to r154-p-dict-table-restore-floor.

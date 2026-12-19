---
id: r158-v-entropy-build-fold
description: "Shared entropy build fold: Huffman plan live-leaf weights, no-low FSE table build and BMI2 weight stream writer"
status: done
priority: 2
type: task
tags: [perf, encode, entropy]
created_at: 2026-12-19T13:27:09.998900758Z
updated_at: 2026-12-19T14:03:50.882655291Z
done_at: 2026-12-19T13:27:10.009485552Z
---
## Current state

Landed on base e0a509fe: build_lengths_plan writes weights, cost and coverage in the live-leaf pass using set_max_height's returned maximum and drops the scratch lengths array; huf_sort scatters from a packed live-symbol rank list; build_table_body has a no-low-probability const generic with merged row-start/spread pass, unchecked masked spread read and direct state increments; transform loop uses (p-1).ilog2()+1; encode_interleaved has a const log-5 BMI2 weight-stream copy with bzhi and unchecked data loads. Callgrind small cells -3.82% to -6.94% instructions; pinned-core 8-pair wall-2.15% median across the eight 1K/4K json/text l1/l3 cells, l9 controls -0.54% to -1.08%. Bulk dump 98/98 frames identical, stream levels 1/3/9 84 frames identical. Record: docs/src/dev/perf/encoding.md, 'Shared entropy table-build fold (R158 lane V)'.

## Next slice

build_tree (about 3.2K Ir per 4K text block) and build_from_weights_slice (2.0-3.5K) remain; 32 MiB l3 and jsonreal l3 are dump-gated but not wall-timed.

## R158 audit

Audited clean in docs/src/dev/review/r158-v-entropy-audit.md with full bulk 98/98 and stream 392/392 dumps matching base e0a509fe. The comment fix and three tests landed with the audit; residuals are tracked in r158-v-entropy-build-residue.
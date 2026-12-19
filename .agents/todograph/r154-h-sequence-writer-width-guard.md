---
id: r154-h-sequence-writer-width-guard
description: "R157 lane J: guarded sequence-writer arena landed, closing the R154 width-guard reopen"
status: done
priority: 3
type: task
tags: [perf, encode, entropy, wall]
created_at: 2026-12-17T06:27:57.363181656Z
updated_at: 2026-12-19T06:15:24.000000Z
done_at: 2026-12-19T06:15:24.000000Z
---
State: done. R157 lane J landed the guarded combined sequence writer on base 3523a0fc. Blocks of at least 512 sequences take the arena writer when the widest add payload plus the three table accuracy logs fits the 56-bit accumulator, and shorter blocks keep the stock loop and skip the max-add scan. The AVX-512 masked max-add scan costs 0.16 percent of the textreal.l3 cell Ir and 0.19 percent of the json.l3 cell Ir. The output is byte-identical on the 28-frame levels 1, 3, 6 and 9 dump, debug and no-default-features gates pass, and pinned-core tourbillon lanes pairs read textreal.l3 -3.98 percent confirmed and -2.57 percent confirmed. The 16 s control session puts every l1, l6 and l9 settled draw inside 0.9 percent.

Record: `docs/src/dev/perf/encoding.md` "Combined arena writer (R157 lane J)" and `docs/src/dev/negative/entropy.md` "Sequence-writer arena and branchless forms (R154 lane H)". Artifacts: `/root/programs/fork/zstdx-targets/r157-g/` holds the binaries, run documents, logs and scripts.

Reopen: none for this item. The R154 alternate, a Huffman writer packer whose instruction cut clears 2 percent wall after its pair-table or gather cost, remains a separate direction without a measured form.

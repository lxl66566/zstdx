---
id: r154-h-sequence-writer-width-guard
description: "R154 lane H: sequence-writer arena/branchless forms at the width-guard wall"
status: open
priority: 3
type: task
tags: [perf, encode, entropy, wall]
created_at: 2026-12-17T06:27:57.363181656Z
updated_at: 2026-12-17T06:27:57.363181656Z
---
State: refused below the 2 percent wall bar. `encode_sequences_bmi2` reads 21.9 percent of textreal.l3 and 23.9 percent of json.l3 instructions (82.0 Ir per sequence), and the branchless arena form (c12, unguarded upper bound) moves 32 MiB textreal.l3 cycles -2.3 percent and json.l3 -1.6 percent while wall reads +1.87 median textreal and +1.48 json over six pairs. The safe cold-path form (c7) reads textreal median +2.10, text +1.14, json 0.00 and jsonreal +0.44 with cycles -1.5 percent textreal and flat json. The arena's 9 KiB per-block copy regresses the 1k cells -2 to -3 percent, so any form must gate short blocks; the branchless form needs a block-level max-add-width guard that costs at most 0.2 percent cell Ir.

Record: `docs/src/dev/negative/entropy.md` "Sequence-writer arena and branchless forms (R154 lane H)". Artifacts: `/root/programs/fork/zstdx-targets/r154-h/c7.patch`, `c12.patch`, `p-c7/`, `p-c12/`, `s-c7/`, `cg-*`, `ps-*`, `seqstat-*`.

Reopen: a byte-identical sequence form whose width guard is at most 0.2 percent of the cell and whose copy is gated below short blocks, reaching 2 percent wall on textreal.l3 or text.l3 over at least eight position-balanced pairs with l1/l6/l9 and json/jsonreal controls inside noise; or a Huffman writer packer whose instruction cut clears the same bar after its pair-table or gather cost.

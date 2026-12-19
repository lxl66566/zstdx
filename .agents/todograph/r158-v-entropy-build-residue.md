---
id: r158-v-entropy-build-residue
description: "Shared entropy build residue after R158 lane V: build_tree and build_from_weights_slice stay the largest literal-table terms"
status: open
priority: 2
type: task
tags: [perf, encode, entropy]
created_at: 2026-12-19T14:03:50.874681871Z
updated_at: 2026-12-19T14:03:50.874681871Z
---
## Current state

R158 lane V landed the shared entropy table-build fold on base `e0a509fe` as `56447d1d` (audit: `docs/src/dev/review/r158-v-entropy-audit.md`). Callgrind leaves `build_tree` at about 3.2K Ir per 4 KiB text block and `build_from_weights_slice` at 2.0-3.5K, the largest remaining literal-table terms. Four-weight weight descriptions land at accuracy log 6 and take the runtime-log scalar body.

## Next slice

Price a shorter `build_tree` walk or a leaner `build_from_weights_slice` scatter on the 4 KiB cells with the two dumps as byte gates. Wall-time the 32 MiB l3 cells and jsonreal l3 for the landed fold.

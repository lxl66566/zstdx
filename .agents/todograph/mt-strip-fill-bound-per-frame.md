---
id: mt-strip-fill-bound-per-frame
description: The opt rows' MT tree-fill bound is static, so json pays 14 percent wall for a ring it cannot use; key it on a per-frame head statistic
status: open
priority: 2
type: task
tags: [perf, encode, mt, matchers]
created_at: 2026-12-10T18:40:00.000000000Z
updated_at: 2026-12-10T18:40:00.000000000Z
---
R135 landed the opt rows' MT tree-fill bound at one ring of the job strip (`opt_tree_strip = reach.min(1 << bt_log)`), which closes the tiled `text` row-16 gap of 2.94x. The bound is static, so the cost is the same on a frame with no far twin: row 16 mt4 reads json 1,238 to 1,407 ms (x1.14) for +454 B and text 524 to 427 ms (x0.82) for -66.0 percent bytes, and dll100 x1.02.

The measurement is in `docs/src/dev/perf/mt-stream.md` under `## Row 16's MT strip coverage`, and the item that carries the landing is `r135-text-l16-mt-ratio`.

## Reopen condition

A per-frame verdict that separates a head with a far twin from a json-class head, cheap enough to run before the job grid posts. The R134 head statistic (`bt_domain_class`'s 8-byte-key newest-wins scan over the first 128 KiB, two common-length bars, 2.6 to 16.6 us) is the existing candidate; its recorded blind spot is exactly this class (`best-tree-domain-head-blind-spot`: it cannot separate `text` from `textreal`), so a landing needs the head statistic extended to the multi-megabyte repeat band or a different bounded probe. A json-class verdict then keeps the stock half-reach fill while a tiled head takes the whole ring. The bar is the json row-16 cell's 14 percent wall cost measured above.

---
id: r139-bulk-mt-grid-coverage
description: "R139: no full-tier bulk-MT A/B exists, so nine cells are the harness's whole bulk-MT coverage"
status: done
priority: 3
type: task
tags: [bench, harness]
assignee: r140-e
created_at: 2026-12-11T16:44:10.765667948Z
updated_at: 2026-12-12T08:20:07.84153321Z
done_at: 2026-12-12T08:20:07.84153321Z
---
State: measurement gap. `matrix --mode enc-mt` walks `json`, `text` and `skewed` at fastest/fast/balanced only for its fixed `--mt-workers` section, plus a fast-row worker sweep on `json` and `text`. The R139 grid therefore carries nine `bulk-mt4` and nine `bulk-mt8` cells while every other mode carries 54.

The parameter is the section's hardcoded shape and ladder lists: a `--shapes` by ladder A/B at one worker count would let the next target list rank bulk-MT wall against libzstd on all nine payloads and six tiers, which is the axis the stream-MT byte deficits need as a control.

Evidence: docs/src/dev/bench/r139-targets.md, crates/zstdx-bench/src/cmd/matrix.rs `t4_enc_mt`.

## 2026-12-12 landing (r140-e)

Landed `matrix --mode enc-mt --mt-grid`: the fixed part becomes every selected shape plus raw `--file` payloads over the enc-st level axis, and `--full-ladder` makes it numeric 1-22. The nine default cells, their names and their wall stay unchanged. The nine-payload grid is 54 cells at one worker count and costs 523 s at w4 and 773 s at w8, against 14 and 13 s for the default. Byte geo-mean is -10.29 percent at w4 and -10.27 at w8. The grid surfaces the classes the default never walked: dll32.best x5.49/5.43, dll100.best x2.37/2.39, dll32.balanced x1.53/1.45, dll100.balanced x1.79/1.69 and jsonreal.best x1.68/1.64. Recorded in docs/src/dev/bench/matrix.md, R140 harness coverage.

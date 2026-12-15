---
id: r147-entropy-oracle-closed
description: "R147: the entropy stage's table choice and literal section are within 0.02 percent of their block oracles; search refused"
status: done
priority: 3
type: task
tags: [encoding, entropy, r147]
created_at: 2026-12-14T18:03:18.623733325Z
updated_at: 2026-12-14T18:04:14.344951935Z
done_at: 2026-12-14T18:04:14.344951935Z
---
The two heuristics were priced against the block's best legal option on the 20 cells (textreal, text, json, jsonreal, dll100 at levels 6/9/13/19): the per-channel FSE table-choice gap reads 24 to 13,224 bits per frame against the four legal modes, and the literal-section gap is only the 256..1023-literal band's stream count, 62-65 bits per section. Worst cell `dll100.l19` at 0.0204 percent of frame bytes, median under 0.005, so no search lands and no wall budget is spent. The table axis is closed by the measured tie size against the frame-level plan's landed overrides (forcing fresh/repeat/predefined all larger); the literal axis by format legality (>=1,024 literals cannot take the one-stream 10-bit form) and exact mode decisions. Record: docs/src/dev/perf/matchers.md, "The entropy stage's two heuristics against their block oracles". Census: `scan_census` `census tab:` / `census litband:`.
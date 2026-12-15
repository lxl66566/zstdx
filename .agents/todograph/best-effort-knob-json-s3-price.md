---
id: best-effort-knob-json-s3-price
description: json.best's search-log S3 point buys 5.5 percent of wall for 0.198 percent of size; an operator ratio trade
status: open
priority: 3
type: task
tags: [encode, matchers, tree-rows]
created_at: 2026-12-14T07:15:51.85956655Z
updated_at: 2026-12-14T07:16:04.918937148Z
---
R145 measured the Best rows' effort knob on the `json.best` cell (level 13, Near class, 4,635,395 B at 78 to 79 MiB/s, x0.46 against libzstd-13) through a throwaway `ZSTDX_BT_SEARCH_LOG` latch, three interleaved rounds per level: S2 4,707,999 B at 106 to 109 MiB/s, S3 4,644,593 at 83 to 87, S4 (stock) 4,635,395 at 78 to 79, S5 4,635,541 at 76 to 77, S6 4,635,258 at 73 to 74. The curve is a knee at the stock row on both axes; S3 is +0.198 percent of size for +5.5 percent of wall and S2 +1.566 for +35. The cell's budget is not the wall (98.2 percent of the walks end at the admission, 1.84 at the 16-compare budget), so the point is a pure ratio trade the operator owns, and the same latch on the Dense and Far classes has to price textreal and dll100 before any such decision. Record: docs/src/dev/perf/matchers.md ('The json Best cell's search budget (R145)').Correction to the S3 point in the records above: the three-round medians read S4 0.406 s against S3 0.377 s, i.e. +7.7 percent of wall for +0.198 percent of size (S5 3 percent and S6 8 percent slower than stock).
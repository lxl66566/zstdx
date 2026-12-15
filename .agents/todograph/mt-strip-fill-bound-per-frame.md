---
id: mt-strip-fill-bound-per-frame
description: The opt rows' MT tree-fill bound is static, so json pays 14 percent wall for a ring it cannot use; key it on a per-frame head statistic
status: done
priority: 2
type: task
tags: [perf, encode, mt, matchers]
created_at: 2026-12-10T18:40:00Z
updated_at: 2026-12-11T08:21:36.1008388Z
done_at: 2026-12-11T08:21:36.1008388Z
---
R135 landed the opt rows' MT tree-fill bound at one ring of the job strip (`opt_tree_strip = reach.min(1 << bt_log)`), which closes the tiled `text` row-16 gap of 2.94x. The bound was static, so a frame with no far twin paid the same ring fill: row 16 mt4 read json 1,238 to 1,407 ms (x1.14) for +454 B.

The measurement is in `docs/src/dev/perf/mt-stream.md` under `## Row 16's MT strip coverage`, and the item that carries the static landing is `r135-text-l16-mt-ratio`.

## Census

The same-binary env-switched A/B (three alternating rounds of `emitframe`, stock half against one ring) prices the static bound at row 16 for w4/w8/w16. Ratios are the ring's wall over the half's, bytes are half -> ring:

| row 16 | w4 | w8 | w16 | bytes |
|---|---:|---:|---:|---:|
| text | x0.96 | x0.96 | x1.04 | -1,119,011 |
| json | x1.15 | x1.16 | x1.34 | +454 / -1,298 / -1,298 |
| jsonreal | x1.22 | x1.18 | x1.18 | -34,698 |
| textreal | x1.19 | x1.22 | x1.20 | -33,427 |
| dll100 | x1.04 | x1.10 | x1.15 | -25,556 / -36,083 / -428,769 |

Only `text` pays for the ring with a wall win. Rows 17-22 read byte-identical on both arms at every level (row 17 holds one ring inside the half reach, the ultra rows keep the full reach), their walls inside the process wall's spread.

## Lands

The fill bound is keyed per frame on the frame head's content-aligned twin density, the far screen's sampling pass without its alphabet bar (`far_screen::far_twin_density`). Over the 4 MiB head samples the twin counts are text 23,728, jsonreal 21,045, dll100 13,865, textreal 879 and json, skewed, random and zeros 0, so the landed `TWIN_ACCEPT = 4096` bar splits the tiled head from the twinless ones. The screen itself reads text as 0 because its alphabet bar rejects 102 sampled symbols before the sampling pass.

`MatchGeneratorDriver::opt_strip_fill` resolves the verdict once per frame before any job posts (the bulk planner holds the whole source; the stream core's first job preparation holds the frame head, the keyed row's first job being one ring wide on both grids), and the verdict rides the job into `opt_tree_strip`. Only row 16 runs the scan; rows 17+ and the ultra rows have coinciding bounds and read the ring without one.

Moved set at row 16 against the R135 ring build: json 4,585,833 -> 4,585,379 at w4 and 4,587,011 -> 4,588,309 at w8/w16, textreal 9,640,647 -> 9,674,074 (+0.35 percent). Text keeps 576,716 and jsonreal, dll100, skewed, random and zeros are byte-identical. The paired `emitframe` A/B reads json w4 1,449 to 1,249 ms, w8 985 to 869 and w16 969 to 878, textreal x0.83/x0.81/x0.83 for its +33,427 B, and text x0.97/x1.02/x0.99. The gates: the single-threaded bulk dump and the 120-cell tier sweep are byte-identical at every row (the strip fill is an MT job read, and row 16 sits outside the tier row set), and the stream dump moves on json's and textreal's row-16 mt cells alone.

## Reopen condition

The 4096 bar keeps the ring on the other two far-twin heads: jsonreal pays x1.18 to 1.22 wall for 1.15 percent of bytes and dll100 x1.04 to 1.15 for 0.15 to 2.4. Separating them needs a twin statistic that carries the twin's distance against the row window, the same residue the fast rows' capture has (`r137-capture-twin-distance-key`). The probe also inherits the screen's twinless-opening reject: a head whose first MiB carries fewer than 8 twins keeps the half reach, so a pure tiling with its period past the first MiB misses the ring.

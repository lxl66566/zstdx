---
id: mt-stream-job-strip-width
description: "Unpledged stream-MT jobs keep the frame strip at every worker count; the body-capped band form is byte-priced but its wall needs an idle box"
status: open
priority: 1
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-12T02:35:00.000000000Z
updated_at: 2026-12-12T02:35:00.000000000Z
---
State: priced, unlanded. The Growing grid cuts one job per worker, so the job count follows the pool width while each job keeps the frame's `strip_span()`: 16 MiB at row 9, 8 MiB at rows 17 and 19, worker-count independent. Summed strip work doubles from w4 to w8 (random.balanced 48 to 112 MiB, textreal.opt 24 to 56 MiB), and the same doubling costs the four extra job boundaries (jsonreal.opt 2,803,166 to 2,841,222 B, textreal.opt 9,500,247 to 9,601,091, textreal.ultra 9,226,091 to 9,319,545).

The fills are band-bounded (`chain_strip_floor` is one chain reach, `opt_tree_strip` is one ring at row 17 and the whole reach at row 19), so the span above the band is dead view for the seed scan, the gate probe and the job's window floor. The form is `span = min(frame strip, max(job body, job_strip_band))` with `MatchGeneratorDriver::job_strip_band` as the floor. Its byte cost is measured on a same-binary env latch: with no band floor the moved set is json.best +27 B and json.opt +40 at mt4, json.ultra -4,311 and text.ultra +15 at mt8, all other cells identical; the band floor removes the ultra arm. `random.balanced` w8 reads 69.4/54.2 to 43.5/35.8 ms and w4 stays flat.

Not landed: the box stayed at a load average near 10 through the window, so the deep-row cells read with a spread wider than the effect (textreal.opt w8 four arms across 4.44 to 8.54 s) and the dump gate did not run.

Reopen condition: an idle-box pass with the latch, `dump --stream --all-levels --parallel 1` at `--workers 4` and `--mt-workers 8`, the 32 MiB deep-row cells at w8 against a 20 percent bar, and the 120-cell ratio geo-mean as the byte gate.

Evidence: docs/src/dev/negative/mt-stream.md `### The unpledged Growing grid's per-job strip (R139)`.

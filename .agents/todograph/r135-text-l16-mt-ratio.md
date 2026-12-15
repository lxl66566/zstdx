---
id: r135-text-l16-mt-ratio
description: text level 16 bulk-MT emits 1,695,727 B against 576,621 B single-threaded; the full ladder's MT column is unmeasured
status: open
priority: 2
type: task
tags: [perf, encode, mt, ratio]
created_at: 2026-12-10T08:57:19.336440244Z
updated_at: 2026-12-10T08:58:43.051086718Z
---
## Current state

`emitframe` on `bench/corpus/text.raw` at level 16 reads 1,695,727 B at the default four workers against 576,621 B at one worker, a 2.94x output gap on the same input and level; levels 15, 17 and 18 read 612,351 / 575,769 / 567,433 B single-threaded, and the four-worker frames at 15, 17, 18 and 19 read 612,463 / 575,811 / 567,459 / 566,507 B. The four-worker level-16 job size is 4,194,304 B against 8,388,608 B at levels 17-19, so the cell is the opt row's 4 MiB MT strip against the 8 MiB single-threaded reach. The pass's `enc-mt` section covers rows 1, 3 and 9 only, `docs/src/dev/bench/matrix.md` `## Encode multi-thread bulk`, and the full ladder is single-threaded, so no timed cell and no pass record exists for this class.

## Next slice

Extend the `emitframe` size table to workers 4, 8 and 16 at rows 13-22 over text, textreal, jsonreal and dll100, then add the rows that move to the `enc-mt` pass section. Price the strip floor against the reach each row's single-threaded frame uses.

## Reopen condition

The cell is a job-geometry record if the size gap reproduces at w8 and w16 and the row's single-threaded reach explains it. A strip floor or capture form that recovers the reach without re-keying the frame bytes is the lever; the job-size ramp falsification, `docs/src/dev/negative/mt-stream.md`, closes the grid side.

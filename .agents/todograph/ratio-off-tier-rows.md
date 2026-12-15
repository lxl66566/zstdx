---
id: ratio-off-tier-rows
description: ratio walks the six tier rows, so a landing on 16, 18 or 20-22 moves no size cell
status: done
priority: 2
type: task
tags: [bench, gate]
assignee: r140-e
created_at: 2026-12-11T08:03:40.609492104Z
updated_at: 2026-12-12T08:20:07.841340954Z
done_at: 2026-12-12T08:20:07.841340954Z
---
## Current state

`ratio` walks levels 1, 3, 9, 13, 17 and 19 on the record of the tier pairing, so a landing on the opt rows 16 and 18 or the ultra rows 20 to 22 moves no size cell. `dump` now covers those rows (`corpus::DUMP_ROWS`), which leaves the size sweep as the one gate with a tier-only row set.

## Next slice

Price a `--levels` selector on `ratio` against the 120-cell sweep, or extend its row set with 16, 18 and 20 to 22 and record the added cell count and wall.

## Reopen condition

A landing whose only price is a size change on an off-tier row, or a release pass whose ratio budget allows five more rows.

## 2026-12-12 landing (r140-e)

Landed the flag form: `ratio --ladder` appends rows 16, 18 and 20-22 on an unfiltered level set, 220 cells, and reports the off-tier geo-means in a separate summary block after the unchanged 120-cell tier line. Default output is byte-identical modulo the wall line, verified against a same-corpus binary built from a5510741: both read +4.04 percent at fingerprint 45f1234366c3844d. The flag costs 162 s on top of the 61 s tier sweep. Measured rows: l16 +3.17, l18 +0.22, l20 +0.23, l21 +0.23, l22 +0.22, off-tier +0.81, extended 220 cells +2.56. Row 16 carries the movement, from text's +27.28 bulk-mt cells. Recorded in docs/src/dev/bench/matrix.md, R140 harness coverage.

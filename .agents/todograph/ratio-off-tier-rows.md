---
id: ratio-off-tier-rows
description: ratio walks the six tier rows, so a landing on 16, 18 or 20-22 moves no size cell
status: open
priority: 2
type: task
tags: [bench, gate]
created_at: 2026-12-11T08:03:40.609492104Z
updated_at: 2026-12-11T08:03:40.609492104Z
---
## Current state

`ratio` walks levels 1, 3, 9, 13, 17 and 19 on the record of the tier pairing, so a landing on the opt rows 16 and 18 or the ultra rows 20 to 22 moves no size cell. `dump` now covers those rows (`corpus::DUMP_ROWS`), which leaves the size sweep as the one gate with a tier-only row set.

## Next slice

Price a `--levels` selector on `ratio` against the 120-cell sweep, or extend its row set with 16, 18 and 20 to 22 and record the added cell count and wall.

## Reopen condition

A landing whose only price is a size change on an off-tier row, or a release pass whose ratio budget allows five more rows.

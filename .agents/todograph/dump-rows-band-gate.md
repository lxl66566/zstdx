---
id: dump-rows-band-gate
description: Rows 10-12 sit outside every byte-identity gate and every ratio cell
status: done
priority: 2
type: task
tags: [bench, gate]
created_at: 2026-12-11T08:55:14.968260283Z
updated_at: 2026-12-11T09:05:18.675886365Z
done_at: 2026-12-11T09:05:18.675886365Z
---
`corpus::DUMP_ROWS` carries the six tier rows plus 16, 18 and 20-22, and `ratio` walks the tier rows alone, so the lazy band's rows 10-12 have no byte-identity gate and no size cell. R137 landed a head-log move on exactly those rows (`params.rs`), whose size deltas run -0.018 to +0.140 percent, and measured them with `emitframe` by hand.

Next slice: add 10, 11 and 12 to `DUMP_ROWS` (35 more bulk frames and 140 more stream frames at the recorded `--levels` cost) and price the added wall, or record the band as emitframe-gated in the bench Readme.

Reopen condition: a landing that changes bytes on one of rows 10-12, or a dump run whose cost budget allows the band.

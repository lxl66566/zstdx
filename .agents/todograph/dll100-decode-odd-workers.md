---
id: dll100-decode-odd-workers
description: dll100 decode fails at 3 and 6 worker threads; reproduces on the pre-R135 base build
status: open
priority: 1
type: task
tags: [bug, decode, mt]
created_at: 2026-12-10T14:55:10.417890709Z
updated_at: 2026-12-10T14:55:10.417890709Z
---
An R135 lane found that decoding a dll100 frame with 3 or 6 worker threads fails while 2, 4, 8 and 16 are clean; the failure reproduces on the base build from `febcec0f`, so it predates the round. `mtcheck`'s grid is 2/4/8/16 and therefore never covers the odd counts.

## Next slice

Minimize it (`files --threads 3` and `--threads 6` on `bench/big/dll100.zst3`), check whether the job count per worker is the trigger or the staging partition's remainder, and add the odd counts to a decode MT regression test once the cause is named.
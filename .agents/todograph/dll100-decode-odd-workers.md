---
id: dll100-decode-odd-workers
description: dll100 decode at 3 and 6 workers does not reproduce on this tree; the odd counts now reach the MT decode grids
status: done
priority: 1
type: task
tags: [bug, decode, mt]
created_at: 2026-12-10T14:55:10.417890709Z
updated_at: 2026-12-10T16:30:54.243290837Z
done_at: 2026-12-10T16:30:50.943259211Z
---
The report does not reproduce on the R136 tree (base `4a8292a4`), and no decode defect was found.

## Verdict

`files --threads 1,2,3,4,5,6,7,8,16` over `bench/big/*.zst*` and `bench/corpus/*.zst*` and `mtcheck` over both directories at the same counts are byte-identical to the sequential decode in the release build, and both entries (fixed buffer and growing vector) are covered. dll100 is clean at those counts in the debug and paranoid builds too, and in the paranoid build at 2 through 17, 24 and 32, with the checksum compare off, and as a self-encoded frame at levels 3, 13, 17 and 19. `parity --cases 2000 --mt 2,3,4,5,6,7,8` reports 0 hard divergences.

## Why the count is free

`scan` resolves one content-driven target from the count, `plan_frame_cuts` places every cut around it, workers claim segment ids off one counter, and `threads = min(workers, n_segments)` bounds the staging window alone. The frame is never partitioned over the workers, so no remainder is carried. The mechanism is written up in `docs/src/dev/pitfalls/decoding/mt.md`.

## Landed coverage

The odd counts reached no gate: `mtcheck` and the decode-MT matrix swept 2/4/8/16, the fuzz decoder 2/4/8/12, and the repo's MT decode tests 2/4/8. `mt_frames_decode_identically` now crosses the encoder grids 2/3/5/6 with the decode counts 1 through 8, `mid_epoch_segments_decode_identically` sweeps 2 through 8, `mtcheck`'s default grid is 1,2,3,4,5,6,7,8,16, and the fuzz decoder draws from `MT_WORKERS` 2,3,4,5,6,7,8,12.

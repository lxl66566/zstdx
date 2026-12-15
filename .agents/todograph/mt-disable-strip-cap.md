---
id: mt-disable-strip-cap
description: The explicit Disable stream entry keeps the chain strip cap on row-storage heads
status: done
priority: 2
type: task
tags: [encode, mt, stream, ldm]
created_at: 2026-12-12T00:00:00Z
updated_at: 2026-12-11T16:37:34.06092711Z
done_at: 2026-12-11T16:37:34.06092711Z
---
R138-E made the far-dead strip cap follow the frame storage's search domain (`BALANCED_ROW_REACH`, 16 MiB, when the level-9 storage verdict took the row twin) for the screen-resolved dead class, which took textreal's open w4 cell from 10,452,232 to 10,403,985 B against its bulk twin's 10,442,324. `LdmMode::Disable` starts the frame dead without running the screens (`FarClass::Disabled`) and still caps at `strip_for_choice`, the stock 4 MiB chain domain, while its jobs parse the same row twin: a Disable frame on a text-class head drops emittable candidates behind 4 MiB exactly as the screened class did.

## Expected gain

The same class of bytes the screened fix took, on the explicit Disable entry alone. No recorded cell measures it: the bench harness has no LDM-mode flag.

## Blocker

The differential pin `far_alive_strip_floor_pool_sequence_roundtrips` rests on the 4 MiB cap: its fixture's beyond-reach twins sit at a 5 MiB lag, inside the row twin's 16 MiB reach, and the pin requires the far-dead frame to lose them. Moving the cap needs that fixture's twins placed past the row reach first, or a second differential that does not key on the cap.

## Evidence

- `docs/src/dev/perf/mt-stream.md`, "The far-dead strip cap follows the frame storage"

---
id: mt-build-panic-park
description: The calling thread's shared prefix and row-strip builds park no poison, so a panic there deadlocks the pool join
status: open
priority: 3
type: task
tags: [encode, mt, panic]
created_at: 2026-12-07T13:38:19.901831593Z
updated_at: 2026-12-07T13:38:19.901831593Z
---
Item: a calling-thread build panic hangs the MT pool instead of resuming the panic.

`compress_slice_mt` runs the shared prefix build (`build_prefix_snapshot`) and the reach-band row-strip build (`fill_row_strip_shared_build`) on the calling thread inside `std::thread::scope`. The workers wait on those publishes and re-check the pool's poison between waits. A panic in either build (a debug wall on a subtle geometry bug, an allocation failure) unwinds the scope body without publishing and without setting the poison, so the scope's join waits forever on the parked adopters: the pool deadlocks where the failure should surface.

The fix is the panic protocol the feed thread already runs: catch the build's payload, park it in the poison slot, `broadcast_poison` so every adopter class wakes, and resume the unwind after the scope joins. The R132 pre-wait split made this wider (adopters now wait after their LDM ingest/gate replay), not more likely; the gap is R125's.

Found in the R132 invariants review (docs/src/dev/review/r132-invariants.md, finding 2's residual).
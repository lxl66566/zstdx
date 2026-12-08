---
id: mt-build-panic-park
description: The calling thread's shared prefix and row-strip builds park no poison, so a panic there deadlocks the pool join
status: done
priority: 3
type: task
tags: [encode, mt, panic]
created_at: 2026-12-07T13:38:19.901831593Z
updated_at: 2026-12-08T08:26:07.084Z
done_at: 2026-12-08T08:26:07.084Z
---
Item: a calling-thread build panic hangs the MT pool instead of resuming the panic.

`compress_slice_mt` runs the shared prefix build (`build_prefix_snapshot`) and the reach-band row-strip build (`fill_row_strip_shared_build`) on the calling thread inside `std::thread::scope`. The workers wait on those publishes and re-check the pool's poison between waits. A panic in either build (a debug wall on a subtle geometry bug, an allocation failure) unwinds the scope body without publishing and without setting the poison, so the scope's join waits forever on the parked adopters: the pool deadlocks where the failure should surface.

The fix is the panic protocol the feed thread already runs: catch the build's payload, park it in the poison slot, `broadcast_poison` so every adopter class wakes, and resume the unwind after the scope joins. The R132 pre-wait split made this wider (adopters now wait after their LDM ingest/gate replay), not more likely; the gap is R125's.

Found in the R132 invariants review (docs/src/dev/review/r132-invariants.md, finding 2's residual).
Resolution (R133 lane J): `run_caller_builds` wraps every calling-thread build in `catch_unwind`, parks the payload in the pool poison slot, wakes every adopter class through the pool's single `broadcast_poison` (the slots, the feed gate, the shared strip gate and both prefix shares), and resumes the payload after the scope joins. The entry sits in `crates/zstdx/src/encoding/mt.rs` and the scope body routes the shared row-strip build and both prefix plans through it, so a third build site goes inside the same closure. Pin: `caller_build_panic_surfaces_and_pool_recovers` arms a `#[cfg(test)]` input-address latch at the row-strip build's and the whole-prefix build's publish step, asserts the payload surfaces, counts the adopters that wake off the poison, and round-trips the next frame on the same thread; a 30 s watchdog on the join stays as the hard bound. The same injection under an outer `timeout 20` on the pre-fix tree exits 124, which is the recorded hang. Byte identity: the dump ladders at w4 and w8 diff empty against `4cc10fb8`; the suites are green in debug, release, no-default-features and paranoid; the locked `matrix --mode enc-mt --workers 8` A/B reads flat within cell noise. Mechanism recorded in docs/src/dev/pitfalls/encoding/streaming.md and the residual of docs/src/dev/review/r132-invariants.md.

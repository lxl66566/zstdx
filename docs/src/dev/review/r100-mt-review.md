# R100 review: MT decode lanes and the stream encode/decode machinery

Scope: MT and streaming machinery since R98: frame-granular stage-B lanes (`mt_frames.rs`, `9bb59e95`), plan-time gated head ramp (`ceed6a4c`), mid-epoch and frame-lane fuzz coverage (`341efa29`, `efc0c5fd`, `d618e7c5`), plus the dispatcher and executor core, piece executor, leased pools, read pump and shared schedule helpers.

## Findings

1. Medium, fixed: the frame-lane driver resumed a worker panic behind success-path invariants. An aborted lane with no recorded failure fell through to the every-lane-completed assert and pledge verification; debug and paranoid masked the payload with an unrelated assert. The fix returns the `NotYetInitialized` sentinel when an aborted lane has no failure, keeping all-Done invariants on the completed path; `pool_lane_panic_surfaces_the_payload` pins the pool-lane panic.
2. Low, fixed: `decode_all_mt`'s multi-frame fixed arm documented a nonexistent `place` call; the comment now states the fixed path's direct `decode_frames_fixed` contract.
3. Low, fixed: `FEED_TEST_OVERRIDE` defaulted to true and gates production-armed opt feed; renamed `OPT_FEED_ARMED` with the production default. `UNPLEDGED_DEEP_BAND` got the same doc correction.

## Verified without action

- Lane output-base computation, per-lane wildcopy caps, min-failing-segment error precedence, and checksum frame ordering all match the serial decoder.
- Mid-epoch fold, cut planner ramp and snap geometry, stage-A poison fill ordering, and monotone `next_job` claim counter hold.
- Lease pools: no mutex pair held together, idle-withdraw race closed by `unpark_self` ownership, bounded sleep wakes, retire-on-drain pinned.
- Staged executor bounds saturate on 32-bit targets; staged literals' zero tail keeps over-reads initialized; offset selector matches `do_offset_history`.
- Piece executor's validation bounds, `max_top` watermark, pledge divergence fallback, and `run_serial` tail checks hold.
- Stepped finish drain returns only on output, closing slice or error; handoff re-arms the output wall; `close_empty` emits the ST path's empty raw last block.
- Owned feed determinism, growing-grid tile/reserve bounds, poison publish order, serial LDM feed publication lattice, and fuzz drive oracles all hold.

## Test gaps

- A read-path stream abandoned mid-drain has no direct pin; Drop join covers it structurally.
- Piece execute-phase worker panic has no dedicated injection; it rides the staging/validation abort machinery.

# MT decoding
## One condvar pairs with one mutex

`StageAJob`'s single `ready` condvar was waited with each slot's own mutex by the consumer and lanes, and with the poison mutex by backpressure and lane-poll sleepers. POSIX requires one condvar to pair with exactly one mutex; glibc does not track identity, so Linux ran green while macOS pthread aborted inside `Condvar::wait`. Every waited mutex now carries its own condvar through `common::monitor::Monitor`: each slot is a monitor and the poison mutex has its own condvar. A fill notifies the filled slot's monitor plus poison; the consumer's advance notifies poison alone; a poison publish or abort broadcasts to every monitor. Lane results pair the same way inside `LaneJob`.

## The write limit binds every block arm

Frame lanes hand the caller's bound to `OutRegion::write_limit`, but only sequence arms consulted it; Raw and Rle arms copied unconditionally, so a short target on multi-frame MT decode wrote past the slice and returned `Ok`. The bound now sits at executor entry, checked once against the whole block range before the first store, so every arm and executor rejects with the sequential `TargetTooSmall`.

## Piece grids must be fully cut

The incremental piece-cutting loop had no `n_pieces` bound, so after the last piece `end` stayed clamped at the FCS and the loop spun pushing empty pieces while holding the driver mutex. `try_settle` also treated "validated equals currently-cut pieces" as complete, so a grid settled mid-staging with its uncut tail's `max_top` zero and bytes came out wrong. The loop is bounded and a grid must be fully cut before winning. Verdict states other than `winner` never notified the caller condvar, deadlocking a plain frame; the fix notifies for every state satisfying the caller's predicate. A `MutexGuard` in a let-else scrutinee lives through the else branch, so re-locking there self-deadlocks; bind the value to a local first.

## Track the doubled value

`decode_to_vec_mt`'s parallel path grows segment by segment while the serial fallback reports `TargetTooSmall` on an empty Vec. The doubling retry must track the doubled value, because `reserve(cap)` is a no-op when spare capacity is at least `cap` and the loop otherwise runs forever. This was once misdiagnosed as the flat decoder looping.

## MT literals count the delta

MT stage A accumulates per segment, and validation used the buffer's total length instead of the delta, falsely reporting every second Huffman literals block in a segment. Seven of 11 corpus files failed MT decode while repo tests stayed green because the textish corpus passed by luck with Raw and RLE literals. The fix uses the delta; a semi-structured regression test now covers it. A symbol with power-of-two probability can yield `nb_d = acc+1` while having no double state, so the assert reads `num_double == 0 || nb_d <= acc`; the first version was reverted over this.

## The worker count carries no partition

An R135 lane reported dll100 decode failing at 3 and 6 workers; the claim does not reproduce on the R136 tree. `files --threads 1..8,16`, `mtcheck` over corpus and big at those counts, debug/paranoid checks at 2 through 17, 24 and 32, `parity --cases 2000 --mt 2..8` (0 hard divergences), and self-encoded dll32/json at levels 3, 13, 17, 19 all agree with single-thread byte for byte. `scan` turns worker count into one target `input/(workers*2)` floored at `MIN_SEGMENT_INPUT`; cuts land on block boundaries or restart points, stage A claims ids off one counter, stage B waits slot `id` in order, and `threads = min(workers, n_segments)` bounds only the staging window. The multi-frame dispatcher groups with `li * n_frames / lanes`, covering every frame at every count. The grids were the hazard: `mtcheck` and the matrix swept 2/4/8/16, fuzz swept 2/4/8/12 and repo tests 2/4/8, so odd counts reached no gate; the odd-count coverage is now in `mid_epoch_segments_decode_identically`, `mt_frames_decode_identically`, the fuzz `MT_WORKERS` and `mtcheck`'s grid.

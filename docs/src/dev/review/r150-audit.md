# R150 audit: decode-side poison coverage

Scope: decode-side self-owned buffers whose logical length can sit below capacity across calls, checked against the encoder's debug poison discipline. One gap, the staging pool's spare capacity, was wired; no reachable corruption was found and release codegen does not move.

## Surfaces

- Staging pool (`StagingBuf`): pooled literal and sequence vectors keep capacity and reset length per use. **Wired**: `staging_put` arms `vec_poison` over spare capacity past the staged length and `staging_take` asserts before clearing; both key the span off the staged length bounded to the wall width. `decoding::mt::tests::repeated_decodes_stay_identical` alternates 6 MiB and 4 MiB frames through one pool so every take asserts a differently sized wall. Limit: a producer over-write past the final staged length is not caught; literal producers are already walled inside `decode_literals` and sequence staging publishes exact counts through `set_len`.
- Flat window (`FlatOut`): refused. `buf[end..]` is the next block's destination, so the read side is the bound; room/generation asserts pin it.
- Decode ring: refused. Free zone is every append's destination; cursors get bounds checks before and after each write point.
- Pooled scratch (`DecoderScratch`): refused. Literals are walled per block, sequences publish exact count, block content is resized before `read_exact`; a length-keyed wall has no quiescent per-frame checkpoint.
- Reset path: no hazard. `DecoderScratch::reset`, `FrameDecoderState::reset`, `FlatOut::reset` and `SegmentScratch::reset_tables` cover every surviving state.

## Gates and commit

Debug and paranoid 642 + 2 + 14 + 25 tests pass (1 ignored); `dump --levels 3` and `--stream` byte-identical against `e1c98795`; `mtcheck bench/corpus` ALL OK; release binary carries no wall strings or `vec_poison` symbols. Commit: dec poison wall over the pooled staging slack.

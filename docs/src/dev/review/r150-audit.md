# R150 audit: decode-side poison coverage

Scope: the decode-side self-owned buffers whose logical length can sit below capacity across calls, checked against the encoder's debug poison discipline (`encoding::poison` and `stream::encoder_core::vec_poison`): the flat window (`decoding/flat_buffer.rs`), the decode ring (`decoding/ringbuffer.rs`), the decode staging pool (`decoding/mt.rs`) and the pooled decoder scratch (`decoding/scratch.rs`, `decoding/block.rs`). One gap: the staging pool's spare capacity had no wall, wired here. No reachable corruption was found, and release codegen does not move.

## Surfaces

| surface | slack across calls | wall |
|---|---|---|
| staging pool (`StagingBuf`) | the pooled literal and sequence vectors keep their capacity, length reset per use | missing, wired |
| flat window (`FlatOut`) | `buf[end..]` is the next block's write destination, the `Vec` spare capacity is never addressed | none needed, room and generation asserts |
| decode ring (`RingBuffer`) | the free zone is every append's destination | none needed, cursor bounds |
| pooled decoder scratch | literals, sequences and block content keep capacity across frames | literals walled per block, the rest published exactly |

## The wired wall

The staging pool parks `StagingBuf { literals, sequences }` between decodes and hands the vectors out with their capacity. `staging_put` now arms `vec_poison` over the spare capacity past the staged length before parking, and `staging_take` asserts it before the clear erases the key the span is derived from. Both sides key the span off the staged length, bounded to the wall width, so the pair stays consistent across any number of reuses.

The wall pins the parked interval. A consumer or handoff step that writes past a staged literal or sequence range panics at the next take instead of handing the next decode the previous call's bytes.

`decoding::mt::tests::repeated_decodes_stay_identical` is the pin: six alternating 6 MiB and 4 MiB frames decode through one pool, so every take asserts a wall armed at a differently sized previous call. That is the pooled-residue dimension a fresh-process replay cannot see.

The limit: a producer that over-writes past a staged length during staging is not caught, because the arm keys off the final length after the producer ran. Literal producers are already walled inside `decode_literals`, whose published region carries a margin assert, and `decode_sequences_into` publishes its exact count through `set_len` after exact stores. Catching a producer over-write would need the armed capacity threaded through the segment, which buys a check those two sites already imply.

## Refused

- Flat window (`FlatOut`): `buf[end..]` is the next block's write destination by design, so the logical bound is the read side. `ensure_block_space`'s `block_max + WILDCOPY_SLACK` assert and the generation-chain checks pin it. The `Vec` spare capacity past its length is never addressed, since the buffer grows through `resize`.
- Decode ring: the free zone is every append's destination. Its cursors get bounds checks before and after each write point (`advance_head`, `advance_tail`, `install_allocation`).
- `DecoderScratch`: the literals staging wall and `zero_wildcopy_tail` cover the literal region per block, `decode_sequences_into` publishes its exact count, and `block_content_buffer` is resized to the block size before `read_exact`. The three vectors keep capacity across frames on a reused `FrameDecoder`, and a wall on them would key off a length that changes per block, with no quiescent checkpoint per frame.
- Reset path (the round's second item): no hazard demonstrated. `DecoderScratch::reset` reinitializes every entropy flag and table, `offset_hist` and the three vectors. `FrameDecoderState::reset` resets the frame header, block counter, flat path state, ring baseline, byte counter and checksum cell. `FlatOut::reset` rewrites the generation chain, cursors and dictionary prefill. `SegmentScratch::reset_tables` runs at every staged segment. No state was found that survives a call without a reset.

## Gates

| gate | result |
|---|---|
| `cargo test -p zstdx` | 642 + 2 + 14 + 25 pass, 1 ignored |
| `cargo test --profile paranoid -p zstdx` | 642 + 2 + 14 + 25 pass, 1 ignored |
| `zstdx-bench dump --levels 3` against `e1c98795` | byte-identical |
| `zstdx-bench dump --levels 3 --stream` against `e1c98795` | byte-identical |
| `zstdx-bench mtcheck bench/corpus` | ALL OK |
| release binary wall strings and `vec_poison` symbols | absent |

## Commits

- dec: poison wall over the pooled staging slack

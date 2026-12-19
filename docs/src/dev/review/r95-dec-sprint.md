# R95 decode sprint review

Scope: R93-R95 decode-side and FFI landings since 2026-10-31, read against HEAD. Four hygiene fixes landed; encode-side commits are in [the encode sprint review](r95-sprint.md).

## Findings

1. Low, fixed: the fused loop's literal over-read comment named only the zeroed tail. The in-dst placement reads initialized output bytes instead; the comment now names both sources.
2. Low, fixed: the in-dst dispatch guard (`placement == InDst && num_sequences != 0`) rests on a nonlocal coupling: the in-dst gate implies the direct-at-cursor fit, so zero-sequence blocks take that branch first. The coupling is now stated at the dispatch.
3. Low, fixed: `ffiparity` cited branch hash `5047a631`; main history carries `dd4df0ac` for the same stage-machine port.
4. Low, fixed: the streaming `Stage::BlockBody` arm bound and discarded `wire`; the binding is now `_`.

## Verified without action

- In-dst placement arithmetic closes: checked pad and tail stay in the caller's target, the refusal set is complete (only non-HEADROOM caller is `decode_frame_flat`), and the staged bytes are overwritten or unread.
- The X2 asm stretch is instruction-equivalent to its Rust body; its 2-byte store overshoot matches libzstd's own asm loop.
- SIMD tier override panics instead of executing an illegal instruction; pool panic-injection serialization and NonZero offset narrowing hold.
- FFI stage-machine cursor discipline and transcript grid (41 cells including corrupt and error-replay cells) cover the machine's error paths.
- `dec-gap`, `perf/decoding`, `decloop` rounds 2-3, `decpool` and `ffi.md` matched the code; finding 2's loose zero-sequence sentence and finding 3's hash were fixed.

## Test gaps

- Forced SIMD tiers had no in-repo differential gate; closed by the `tierdiff` bench subcommand.
- The in-dst placement's gates had no targeted fixture (only aggregate corpus coverage).
- FFI transcript had no dictionary or `windowLogMax` cells; closed by three added cells.

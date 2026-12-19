# R98 review: NT feed, owned source, stepped drain, mid-epoch staging

Scope: R95-uncovered encode/decode landings: `NtSource` NT-store kernel (`1076e9d2`), zero-copy `OwnedEncoder`/`OwnedSource` (`f039a107`), read-path stepped finish drain (`2a8597b0`), decode mid-epoch staging with restart fold and table priming (`285e4dac`), plus the pledged feed view re-base (`98f7bc43`).

## Findings

1. Medium, fixed: `encode_stream` fuzz target never reached `NtSource`, `OwnedEncoder`, the mt read pump or the stepped drain. The drive now derives workers from spare level bits and picks feed entries from input bytes; `decode_mt` gained a committed libzstd -9 restart-poor seed class (`3fbc57e6`).
2. Low, fixed: NT kernels ran untested outside the host's top tier. The test now sweeps every compiled kernel directly over misaligned head and tail shapes (`58957794`).
3. Low, fixed: the ST pull size was spelled twice; both sites share `encoder_core::ST_PULL`.
4. Low, fixed: `smoke.sh` took the exclusive lock; it now takes `flock -s`.

## Verified without action

- NT fences cover every exit; the span gate arms only at or above `NT_MIN`; kernel detection resolves once per process.
- No new un-walled slack under the owned feed: `pump_owned` re-arms the output wall between post and `finish_begin`, and every append site re-arms.
- Owned view pin (`pump_owned` asserts pointer and length in debug), drop order (`core` before `source`), single-pass feed determinism, and re-base underflow safety all hold.
- Stepped drain wait discipline: quiescent-with-pending is unreachable without poison, and an aborted job drains like a completion so a frame never ships missing bytes.
- Mid-epoch fold semantics and prime error ordering hold; a prime error implies an earlier-segment error.

## Campaign and follow-ups

`smoke.sh <target> 1200 8` on merged main plus fixes: `encode_stream` 112,219 units, `encode` 206,131 units, `decode_mt` 16,752 units, zero findings. The committed -9 seed was amended to an 8 MiB records frame parked once per process so it crosses the 512 KiB parallel floor and reaches primed mid-epoch segments; `libzstd_nine_records_route_through_primed_segments` pins it.

R99 added a committed multiframe seed class to `decode_mt`, randomized and targeted in-process regressions in `decoding/mt_frames.rs` (grouped min-failing-id precedence, middle-frame checksum, dictID frame, skippable-only, empty tails, frames outnumbering workers), and an engagement-counter pin. Documented asymmetry: stage A's sequence pre-parse can report a different error variant than the sequential fused loop; both reject and accept/reject symmetry holds, while variant equality was never the contract.

## Test gaps

- A read-path stream abandoned mid-drain has no direct pin (Drop join covers it).
- `NtSource` engagement has no gate (bytes are pinned; engagement would be flaky).

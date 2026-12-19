# R132 review: the round's engine landings against the invariants

Scope: five landings since `3467e134` read against `zstdx-encoder-invariants` and the poison-wall protocol: Balanced cold-start head cut (`fdfa959d`), shared row strip adopter phases ahead of the build wait (`2a824c43`), dictionary ST staged checksum (`23e7a589`), entry-domain tree descent (`ffcf583a`), and page-sized release plus DUBT null-link admission (`5add13e9`). Fixes: restored debug assert, two subtraction proofs, poison broadcast completion, page-size reuse and record corrections.

## Findings

1. Low, fixed: the entry-domain descent deleted `debug_assert!(curr > unsort_limit)`, the only statement of the chain floor. The assert is restored and the two naked differences carry one-line proofs (`unsort_limit >= floor >= win_base`; admission window ends at `pos - 1`).
2. Low, fixed: `broadcast_poison` did not notify the shared row strip gate, so a worker panic while another job parked in `SharedRowStripGate::wait` slept through the change. The broadcast now notifies the gate.
3. Low, fixed: `advise_hugepages` still rounded with a 4 KiB mask, so 16/64 KiB page kernels rejected the advice. It now uses the resolved page size and inward rounding (`hugepage-advice-page-size` closed).
4. Low, fixed: three records still described the cold-start head as running and the null-link pitfall named the deleted `PackedPos::admit`; corrected.

## Verified without action

- Pre-wait split is table-independent; both adopter halves derive `ldm_base` from the same span and payload.
- `Admit` accepts the same modular distances as the old test; breaks require nonzero `POS_BIAS`, `idx == 0` or a 4 GiB window, none reachable.
- Release cannot cross a reader: inward page rounding, both-end clamp, asserted `madvise` return.
- Shared strip gate has one writer (the caller's build); adopters clone the `Arc` under the guard.
- The checksum fix covers exactly the staged class (`compress_dict_span_blocks`); plain slice paths keep immutable spans.
- The RowHead landing's byte deltas are on record (three of 42 bulk, six of 168 stream frames); no new movement in this pass.

## Gates and residuals

Byte gates against pre-edit `ffcf583a` binary: `dump --all-levels` 42/42, `--workers 4` 42/42, `--stream --all-levels` 168/168 diff-empty; debug 603 lib plus auxiliary tests pass; paranoid not rerun (only advisory `madvise` and one condvar notify changed).

`mt-build-panic-park` is closed by `run_caller_builds`: one `catch_unwind` entry runs all calling-thread builds, parks the payload in the pool poison slot, broadcasts to every waiter class and lets ordered assembly drain; pinned by `caller_build_panic_surfaces_and_pool_recovers`. `mt-shared-strip-cost` stays open: the build's own serialization is the residue no byte-identical form removes.

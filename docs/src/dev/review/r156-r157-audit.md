# R156-R157 audit: the landed changes and the integration gates

Scope: the 35 code commits in `41e1531b..a6e16223` on `r158-i`, covering the R155 post-audit tail, the R156 landings, the R157 landings and the R158 dictionary follow-up `d7cccdb4`. The range spans encoder matchers, dictionary entropy, MT and streaming cores, FFI, the bench harness, the tourbillon lane target and the fuzz dictionary target. Every commit was checked against the encoder invariants, memory-safety invariants, cross-platform cfg, poison coverage, pooled-state regression coverage, error paths and code smells. Two defects were fixed with focused regression tests in the commit carrying this record; the remaining notes are residual.

## Verdicts

- `803b8ef2` (btlazy long-match fill skip): clean. Both emission paths advance `next_update` through `max` with a saturating `-8`; the threshold-edge tests pin 1024 versus 1025 bytes and the immediate offset-2 chain.
- `f58e66fd` (open opt grid pin and dense-binary feed), `9941f7ff` (feed growing jobs and opt grid shape staging), `90f9e665` (open btlazy grid pin gate): clean. The grid pin arms only when the first growing epoch reaches the 4 MiB head sample; the shape-keyed verdict is independent of pooled buffer capacity and write cadence; the dense-binary feed keeps job zero windowed.
- `7cbd7d26` (shared-row wait abort under guard and attach warnings): clean. `wait_shared_row_demand` sets `aborted` under the held guard and notifies after dropping it; `shared_row_demand_wait_aborts_on_poison` pins the path with a 10 s watchdog.
- `53b2fc76` (R155 pooled surfaces, dictionary stream core and fuzz target): clean. The new pooled dictionary stream sequence covers pledged attach, open detach, repeated open and re-attach; `dict_pooled` branch (d) runs the same surface and checks the attach-band frame against bulk. The fuzz target's default mask now runs branch (d).
- `b1ecea12` (open dense-binary deep feed), `b923de90` (job-zero growing gate exemption): clean. The Growing exemption is limited to deep-feed job zero; the Fixed deep grid's job zero ends on a block-lattice boundary so its feed gate adds no wait.
- `f5348944` (opt long-match emit skip): clean. The cursor advance is the same `max(match_end - 8)` form as the btlazy landing and stays below the block end.
- `72dd898b` (shared fast open capture gate probe and `fill_walk`), `562a6816` (sliding gate filter and fused shifted copy): **holed, fixed**. `SharedGateGap::scan` scanned below `GATE_MIN_BLOCK`, while `seed_gate_probe` skips every sub-minimum segment and leaves the probe cleared; the scan now returns an empty gap, pinned by `shared_gate_gap_below_gate_block_stays_empty`. The sliding filter also requires the window base to be block-aligned, falling back to the stock window replay when it is not. The fused AVX-512/AVX2 shift copy handles zero low words, alignment and `sfence` correctly, and both kernels are covered over the non-temporal span.
- `60c363e3` (opt reach head fill at stride 8): clean. The ring-wide band gate and the head-only writes stay inside `insert_max`; the feed-armed jobs set `strip_lo == strip_base`, and the row-16 stand-down tests pin the geometry.
- `2ed7cbf9` (small dictionary setup and entropy): clean. `PrevEntropy::Shared` tables are read-only and dropped rather than recycled when replaced; the dictionary prefix screen cache is cleared on reset and dictionary load; the shared restore fixtures stay byte-identical.
- `ae9eb86a` (compare-volume Dense class 2 MiB domain): clean. The new `BtDomain::DenseCompare` arm appears in every exhaustive match and geometry test; the compile-time ladder grid proves 3,744 collisions; the dense compare job size and LDM retain agree.
- `9d57f02f` (row-tail shared strip build cost): clean. `HeadTables::reuse_from` keeps the equal-length check and guards the raw copy with a clone fallback; the shared fill stride matches the builder and adopter grid.
- `0b2bb64c` (opt feed near-band publish from the tree ring): clean. Bulk and posted-stream empty-span jobs both fall back to the per-job model with the plain strip overlap; the published span filter uses the same ring bar in every path.
- `6ba2ca51` (dictionary literal sort and emit loads): clean. `insert_pair_at` reads one 8-byte word for both positions below the insert bound; the emit hash calls agree with the scan hashes; the Huffman rank sort clears the full rank table and tracks its live high-water rank.
- `7e221500` (open fast capture lattice): clean. `capture_boundary` is a pure function of offset and worker count; the block-aligned 14 MiB + 3 blocks cut and the 60 MiB worker split are pinned by `open_capture_lattice_bounds`.
- `219382f8` (Growing-grid finish drain overlap): clean. The stepped write close and FFI end loop deliver assembled slices and keep the resume state when the output fills; `mt_hinted_stream_small_slices_keep_the_frame` pins byte identity across output sizes.
- `d95b5201` (dfast single-branch admission and known-8 extend): clean. `candidate_in_window` matches the strict bounds over the tested indices and windows; `extend_match_after8` and the gap form match the full compare over planted runs and window tails.
- `b49cb408` (ROW_LOG 4 AVX-512 collect), `cbe2ff38` (hosted level-6 collect): clean. The collect masks tag, distance and zero sentinel, stores at most sixteen lanes into the seventeen-slot buffer, and preserves age order; the scalar profiles remain unchanged.
- `f3797edb` (hinted Growing row twin): clean. Only a fixed grid can engage the chain capture; the hinted open frame now matches the hint-less row-twin frame.
- `e885f1d1` (non-temporal LDM adoption copy): clean. The copy paths have equal-length asserts, disjoint spans, aligned bodies and scalar head/tail; dirty destination tests prove full overwrite.
- `d602619b` (opt tree distance-space walk and budget 20): clean. The ring key moves by the constant `origin + POS_BIAS` shift, the equivalence test compares the shifted rings, and the prefetch helpers only issue hints. Pointer compares keep the `first_diff_byte` endianness handling.
- `d006242b`, `1b2dbfa5`, `30f50eae` (tourbillon lane target and bench workflow): clean. Locks wrap whole sections, timeouts sit inside the lock window, `lanes` uses deterministic static payloads with setup roundtrip gates, and the pass section is bounded to the controls smoke.
- `3523a0fc` (dictionary small entropy and emit folds): clean. The u16 lane path is gated to blocks of at most `u16::MAX` sequences, the repeat-cost sentinel rejects uncovered symbols, the interleaved FSE writer matches the scalar reference over 200 random cases, and the slot-table histogram matches the scalar histogram. The new test-only qualification warning was fixed before the gate run.
- `005559a7` (row phase-2 pair verify): clean. The padded seventeenth slot and pair advance preserve candidate age order and the first-improvement break; the scalar and AVX paths share the carried-probe bounds.
- `18c8fc7f` (combined sequence writer width guard): clean. `block_max_add_nb` stays inside the vector chunks for every tested length; `combined_eligible` keeps the merged payload within 56 bits; the combined writer matches the stock writer bit for bit at the boundary.
- `d7cccdb4` (dfast constant logs and Huffman description skip): **holed, fixed**. The literal reuse shortcut used `desc_min = 1 + n.div_ceil(2)` for `n < 4`, but the wire description carries `n - 1` weights, so `n = 3` had a bound of 3 against an actual length of 2. That could prove reuse when the stock decision built a fresh table. `literal_desc_min` now bounds `n - 1` weights and is pinned against the real serialized length for every alphabet size 2 through 129 by `literal_desc_min_bounds_serialized_description`. The dfast constant-log dispatch matches the seeded table lengths and keeps the runtime fallback.

## Integration and gates

The two fixes are in the commit carrying this record: `literal_desc_min` in `encoding/block_enc/compressed.rs`, the empty sub-minimum shared gap in `encoding/match_generator/gates.rs`, and the block-aligned base guard in `stream/encoder_mt.rs`.

Gates on this tree against base `a6e16223`:

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | exit 0 |
| `cargo nextest run -j 4 -p zstdx` (debug) | 735 run, 735 passed, 1 skipped, 112.271 s |
| focused new tests | 2 passed (`literal_desc_min_bounds_serialized_description`, `shared_gate_gap_below_gate_block_stays_empty`) |
| `cargo build --release -j 4 -p zstdx-bench` | exit 0 (base at `a6e16223` fresh build also exit 0) |
| `dump --all-levels --parallel 2` | 98/98 frames byte-identical, `diff -r` empty |
| `dump --stream --all-levels --workers 4 --parallel 2` | 392/392 frames byte-identical, `diff -r` empty |
| `todograph doctor` | exit 0 |

Artifacts and logs are under `/root/programs/fork/zstdx-targets/r158-i/`. The release build shows the pre-existing `unused_mut` warning in `decoding/mt.rs`. Cross-target cargo checks, clippy, no-default/release/paranoid suites and the fuzz smoke were not rerun in this convergence pass; the touched code is std-gated or portable, the full debug suite covers the new paths, and both dump ladders stay byte-identical.

## Residual notes

- `SharedGatePrefix::filtered` clones the unfiltered `last_pos` and is only consumed terminally through `copy_into`. Chaining `filtered` with a decreasing base does not describe a valid window; a table-only view type would make the one-shot contract explicit.
- `run_inline_job` does not repeat the opt feed's empty-span per-job fallback. The inline path is unreachable while the opt feed is engaged: the open Growing tail exceeds the staging span and slices into at least two jobs, the Fixed grid turns the feed off below one job size, and posted jobs keep the pool non-empty.
- `opt_ldm_feed_reach` call sites pass `BtDomain::Far` for opt rows. The domain substitution only touches btlazy levels 13-15, so the value is inert there; passing the frame's resolved domain would read more naturally.
- `stream/encoder_mt.rs` keeps a duplicate `assert_eq!(feed.frame_end(), None)` in `serial_ldm_feed_open_frame_end_and_wrapped_slicing` and a redundant `let out` in `span_for`. Both are non-blocking smells outside the correctness changes.
- `block_max_add_nb` and `encode_sequences_guarded` consult `is_x86_feature_detected` directly without the `simd::allows` tier clamp. The kernels are guarded by their required features and the scalar fallbacks are tested; aligning them with the simd clamp is a consistency cleanup.
- The pre-existing `unused_mut` warning in `decoding/mt.rs` is outside this diff.

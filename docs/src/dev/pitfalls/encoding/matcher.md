# Matcher
## Re-declare frame-scoped matcher modes


`ldm_arming` survives `reset` by contract, like the reach choice, until changed. The bulk path re-declares it per frame through `reset_slice_state`, but the ST stream core's `configure` never did, and nothing falsified that while the only reachable value was `Frame`, because the probe's `ProbeKeep` mutation runs on a separate pooled probe driver. The first mid-frame mutation through `resolve_far_screen` to `FrameScreened` let the next frame on the pooled state arm at configure time with no screen, and a random 32 MiB pledged stream silently wrote a W26 single-segment header. Sizes would not show it because random gains nothing from arming and only the header byte moves. The synthetic test's window-descriptor assertion caught it.

Every `set_*` mode on the pooled matcher needs a per-frame re-declaration audit at each pool return path, and byte-contract tests must pin header observables such as the descriptor byte, not only sizes. The reach choice was the same lesson twice removed. R63 stopped a leftover Shrink from collapsing rows sharing `KEEP_REACH` through a value check in `apply_level`, and the bulk entry re-declares Keep per frame, but the ST stream core's `configure` still carried a probe verdict across frames, and an open stream never re-decides it because the probe's size gate needs a declared length. A pledged json or zeros donor at level 9 left its Shrink on the pooled core and the next open stream collapsed to the 4 KiB reach: the R87 dump gate caught `text.raw.stream.l9` at 4,662,041 B against the stable 87,238 B, one scheduling decision of the parallel pool away, deterministic on one thread. `configure` now re-declares both modes together, and the pool round-trip test in `encoder_core` pins it.
## Cursor and anchor invariants


`commit_space` must not set the pos cursor to block end: it left the matcher idle, degraded all blocks to pure literals, and rebuild-style unit tests kept passing. Pair it with index-validity assertions for skip-matching and repcode emission assertions. After backward extension, the offset must use the final position difference `start - cand`.

`anchor_idx = ip_idx` is mandatory after `rep1_chain` returns in all three emission paths, or the next sequence counts the chain-covered region's literals again and decode fails with `TargetTooSmall`. This line was lost once while porting from the old fast code. Repcode backward extension in the chain loop must keep at least one literal, `floor = anchor + 1`. At ll=0, `of_value` 1 means rep-swap semantics through the ll==0 branch of `do_offset_history`, and periodic data blows up without the floor. The chain loop must also probe repcodes when `pos == anchor`, mirroring fast's `probe = pos + 1`; not probing loses to our own Fastest by 8x.
## Keep the index domain consistent


The chain-table insert used window indices while the walk used absolute positions; they agree only when `win_base == 0`. Once streaming compaction, bulk per-block adopt or MT job bases advance `win_base`, the walk runs on truncated, tangled chains at effective depth about 2 to 5. The apparent speed lead came from burning fewer probes, ratio was off too, and the 4x streaming collapse shares the root cause. A streaming-versus-bulk output divergence is the smoke alarm for search-state divergence; the byte-identity assertion had covered only Fast and Fastest. The index domain needs the same invariant comment on insert and lookup sides.
## u32 table entry arithmetic


For cross-frame stale entries above `pos` with no 4 GiB period to fall back through, `cand - 2^32` must use `checked_sub`, or release wraps to a huge index and reads out of bounds. The first bench run carried that bug for a round before re-verification caught it. The other trap is `!u32::MAX as u64`, where unary `!` binds before `as`, yielding 0 and leaving `hi` silently zero. Bit-manipulation helpers need round-trip tests across the 2^32 boundary.
## Clear tables for determinism


Pooled state residue plus a stride-3 grid writing one third of slots made sizes jump between consecutive same-input runs in one process, json.Balanced alternating 5514733 and 5515064. The hazard was latent since the u32 entry change and had been masked by dense filling. Clearing the head table per job like C fixes it. Chain lists may stay uncleared, provable by induction: chain slots are read only at candidate positions, and candidates come only from cleared heads or this job's linked values. Frame-epoch clearing was rejected as schedule-dependent; statically binding jobs lost load balancing; tagging entries paid on the hot path.
## Roll back cross-block state on raw fallback


A raw-block fallback must reconcile cross-block state with what the decoder received. Reused encoder state, repcodes and reused entropy tables included, must roll back on raw fallback; otherwise the next block's Treeless or Repeat reference names a table the decoder never received. The rollback set is the full repcode state, not just the three offsets. An MT job after the first gates repcode references until three literal-offset sequences have shipped (`gate_repcodes` counts them down). The compressed attempt of a raw-fallback block emits those sequences, draining the counter; restoring only the offset array left the gate open against a decoder that received nothing. The next repcode emission then resolved against the decoder's history and the frame decoded wrong, four bytes deep in a clean 457 MB stream (level 1 and 3, 16 workers, fast rows' far-window capture). The snapshot is `RepcodeState`: offsets plus counter, restored together in `compress_fastest`'s raw arm.
## Matcher scratch geometry


Avoid the `ip1_idx - anchor_idx` subtraction. The anchor returned by emit can move past `ip1`, silent in release while the debug panic interrupts an MT worker and the join waits forever. Use an exact predicate with no subtraction. When reproducing MT job scenarios, keep blocks at 128K or below and adopt only up to `block_end`. A match length above 131074 hits an unreachable path, and an `adopt_window` past `block_end` lets `extend_match` cross the block and yield a huge match length.
## Count mask bytes in hex literals


`0x0000_00ff_ffff_ffff` is three zero bytes plus five `ff` bytes, 40 bits and one `ffff` group more than the intended 4-byte mask `0xffff_ffff`. The r13 dictionary-width cut carried that typo, so the 4-byte hash silently stayed 5-byte. Every per-knob A/B measured flat, a depth-only residue looked like the whole story, and a comment block of real numbers pointed at a configuration the binary never ran. It was diagnosed by tracing fill and scan hashes on a known 4-byte twin `0a 23 20 74` and recomputing the hash by hand. Width and bitmask constants need a byte-count comment next to the literal, and any "knob does nothing" result needs a does-the-knob-engage probe.
## Slice prefix probes at the gate


The reach probe checked `head.len() < PROBE_SPAN` as its engagement gate then parsed the whole `head`. The probe meant to cost a fixed 36 ms cost 580 ms on a 33 MiB frame, and json solo dropped from 76 to 41 MiB/s. Output stayed byte-correct, so it read as a feature cost; the probe was a bug. A prefix-probe pattern must slice `&head[..SPAN]` at the gate, and its cost claim must be re-measured on a large input.
## Keep replay cursors outside loops


Staging probe bytes inside `FrameCompressor::compress`'s block loop reset `staged_read` every iteration, so the first block replayed until the frame hung: 32 MiB json was stuck over 10 minutes at 375 MB RSS. Replay cursors live outside the loop they gate.
## Audit domain conversions at boundaries


Rebasing `win_base` into a local while still reading `self.anchor` and `self.pos` as true-coordinate fields put a whole `shift` of error into the scan cursors, and `ip1_idx - anchor_idx` underflowed on the miss path. A debug panic inside an MT worker makes the join wait forever, while release wraps silently and output stays green. One `debug_assert!(pos >= shift && anchor >= shift && block_end >= shift)` at entry pins what the compiler cannot check. The fast and dfast loops are coordinate-pure: every absolute derives in-function from `pos` and `win_base`, which let the above-4-GiB entry-truncation defect be fixed by rebasing at the parse interface with zero loop changes. The in-loop u32 wrap-domain alternative is falsified on register grounds, so coordinate purity is load-bearing.
## Defeat repcode carry in test payloads


A 6 GiB probe for the above-4-GiB table collapse passed on fixed and broken trees through three payload iterations. The 64 KiB periodic tiles and per-segment repeats with varying distances all ride `rep[0]` at a constant per-segment distance, and repcodes survive exactly the collapse the test means to expose. The payload that bites is a shuffled replay of a 16-byte token vocabulary, where match distance changes every token so no repcode carries it, and matches of 16 bytes or less keep every position indexed. Any payload whose matches are rep-carried cannot test a hash-table path at any scale.
## LDM gear arithmetic wraps


The rolling gear hash is `(hash << 1) + GEAR_TAB[b]` over full 64-bit values. C wraps silently while Rust's debug overflow panic fires once LDM runs on large debug inputs; release is unaffected. The same class applies to the `fed` cursor. A shutoff gap must leave `fed` at the arm floor through `gear_rearm` semantics, or the next revival block's `debug_assert_eq!(fed, base)` fires and the canary split lands mid-match, a release-mode correctness bug.
## LDM empty-slot bound


`checksum_mask` selects an unwritten slot whenever the query checksum is 0, because the empty encoding also carries checksum 0, and its biased distance resolves to `split + 1`. That is inside the window reach for every split below window size, so a plain `split - dist` underflows: debug panics, release wraps, and `extend_match`'s unchecked reads go out of bounds. All-zero windows never become splits because the gear over zeros settles at `-GEAR_TAB[0]` and does not trigger, so checksum-0 windows are structured needles the fuzzer must craft. The encode_stream artifact `crash-899d2f24` fingerprints one, and its 64 bytes head a split in any buffer they start because the checkpoint after a window is prior-state independent, which is the regression test's hook. The fix uses `checked_sub`.
## asm lateouts and templates


`gear4_asm`'s template reads `h` after writing `c1` and `c2`, but `lateout` promises only that the output is written after inputs are consumed. The compiler assigned a lateout to `h`'s register, so `c3` and `c4` computed from the clobbered value. Dev-profile split sets diverged from the serial gear while release fuzz allocated differently from the same source. Any split set yields valid frames, so output gates saw nothing. The fix uses early `out` for `c1` to `c4`, and `gear_feed_records_serial_splits` locks the inlined instance to the serial split set.
## Empty holdouts skip scoring


The dictionary sweep called `evaluate` even when train/test split produced no test samples, which happens with one small source, and the debug assert `!test_samples.is_empty()` fired under `--all-features`. When a sweep can collapse to one candidate, evaluation is optional.
## SIMD mask bit domains


The row matcher's packed entry puts the tag in each u32's top byte, and the tag compare was ported as `srli_epi32` plus `cmpeq_epi8` plus `movemask_epi8`. `_mm_movemask_epi8` yields one bit per byte; with the shift placing the tag at byte 4e of each lane, the entry's bit landed at mask bit 4e. Reading that bit index as a slot index searched only slots 0, 4, 8 and 12 and tag-verified only slot 0, so three quarters of every row were invisible while every surviving candidate was still byte-verified. Correctness gates, roundtrips and MT checks stayed green; it surfaced only as a ratio and speed puzzle, text.l5 42% larger and non-monotonic from l6 to l7, and survived several calibration iterations before the mask arithmetic was re-read.

The correct lane-wide form is `cmpeq_epi32` after the shift, where upper bytes are zero on both sides, plus `_mm_movemask_ps`, one bit per entry and no BMI2. Derive the mask's bit domain from first principles when porting a compare idiom to another element width, and treat capacity-shaped ratio anomalies such as non-monotone levels as a data-structure bug before a parameters bug.
## Slot-choosing state is determinism state


Chain tables' pooled residue is sound because stale entries are only read, range-checked and byte-verified, while live entry placement is a pure function of position. A row matcher's cycling insertion head breaks that shape because the head chooses where the next insert lands. A residual head makes live-entry placement depend on pooled job history, so two worker-claim orders place candidates in different slots and frame bytes diverge run to run. This is the chain-link landmine class reached through new state. Row heads clear per job with the head table in `fill_window_grid`, which is why the head lives in its own small array and stays out of libzstd's in-row byte 0. A 32 to 64 KiB array clears in microseconds, while in-band state would need re-deriving.
## Hashes are defined over the byte sequence


The matcher hash primitives loaded words with the target's byte order. Hashes stayed self-consistent within one process, so frames decoded correctly, but values differed from libzstd's `MEM_readLE*` definitions: on s390x the row matcher lost most matches and level 3 output ran 78% over the reference size, `c_fixture_parity` failed, and pre-split's fingerprint diverged from recorded fixtures. The same native read broke the min-match-3 rep gate, whose `<< 8` intends to drop the fourth byte of a little-endian read; on big-endian it dropped byte 0, admitted rep candidates whose first three bytes were never verified, and emitted matches decoding to single wrong bytes at template repeat boundaries. Every hash input load, rep gate and fingerprint hash now uses little-endian words on every target, matching libzstd. Match decisions then match the reference and other architectures, turning the byte-identical cross-target dump into a free parity gate: dump the same corpus on two endiannesses and `diff`. A hash that only needs self-consistency may use any byte order; one calibrated against the reference or fixtures must match its definition.
## Byte-index scans pair with their load's byte order


`back_extend_len` read its two 8-byte windows through `read8`, whose words are little-endian on every target, and counted the equal run with `equal_tail_bytes`, a helper defined over native loads with one endianness arm per target. On little-endian the conventions coincide, so local gates stayed green while the helper was broken. On s390x the big-endian arm counted equal bytes at the low-address end of the word, so the scan answered the run starting eight bytes behind the match start instead of the run immediately behind it. The fast emit sites took that count at face value and moved match starts back into pending literals without byte verification. Frames decoded to wrong bytes, one per bad extension at template repeat boundaries ("quicx" for "quick"), every decode path reported a checksum mismatch, and compressed sizes drifted 9% off x86_64. The reference CLI read the same frame wrong, and checksum tests failed on paths whose own code was correct.

A byte-index scan must state which load it pairs with, and the call site must load that way. `equal_tail_bytes` now pairs with the little-endian loads the matcher reads, needing a single `leading_zeros` and no endianness arm; `first_diff_byte` keeps its native-load pairing and per-target scan direction. The full s390x suite sees this family; the byte-identical cross-target dump is a cheap stand-in: a frame that stops matching the other endianness means a match decision stopped being a function of the byte sequence.

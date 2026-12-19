# Measurement and tooling
## ST output depends on process history


The thread-local matcher state pool persists across frames, leaving u32 tables uncleared, so the same input can produce different but each valid frames under different in-process histories. Level::Fast on a 24-byte input measured 37 B as a streaming raw block against 35 B through bulk. The symptom is a test that passes and fails inside one process. Cross-build byte comparisons must use a fresh process, which is the dump tool's purpose; the cross-check oracle uses two-sided decode validity rather than byte equality, as the encode_stream fuzz target does. MT job table clearing fixed the same problem for jobs; the ST variant stays open. Same-input same-output determinism would need a reset with table clearing at a speed cost or the frame-epoch scheme recorded with the u32-table pitfall above.
## Measure the rebuilt binary by name


An earlier era's `target/release/zstdx-cli` survived in `target/`. The binary has been `zstdx` since, but the old path kept answering shell habits, so a full fixture sweep ran on a three-day-old binary and reproduced a baseline that no longer existed, including a fixed pre-swap `-3` equal to `-4` signature. The symptom worth memorizing is an unchanged number where a landed change must have moved something. Verify the artifact with a discriminator level whose output a landed change provably alters before believing a before/after on a rebuilt binary. Also, `cmd &` in a per-call session shell backgrounds the whole `a && b &` chain unprotected, so a build and sweep pair can die between the two and leave a stale binary answering.
## Trainer cross-check artifacts


`zstd --train -v`'s small-corpus warning prints "the source size" as `nbDmers`, the training split's byte count minus 7, the `MAX(d,8)-1` term, not the split's size. Reconstructing train and test sets from it mismatches by a few bytes and sends you hunting a shuffle divergence that does not exist. The shuffle ports exactly: same seed 0xFD2FB528, LCG and byte-sorted input give the same 64/22 split and byte totals, verifiable against the level-2 "Training on N samples of total size X" line. `ZDICT_finalizeDictionary` computes dictID over untruncated content before shrinking to capacity, so re-finalizing an extracted content section yields a different valid ID; bytes 4 to 7 of a cross-fed header are an artifact, not a table difference. Compare tables only past the ID.

The trainer's internal `evaluate` scores checksum-less library frames while a CLI referee loop adds a 4-byte checksum per file, so absolute values differ by a per-file constant and only rankings compare. Two trainer A/B harnesses writing the same output paths in parallel corrupt dictionaries and logs and read as a nonsensical k pick. Serialize experiments or namespace outputs.
## Newest-wins tables insert once


`emit_chain`'s covered fill re-inserted the greedy match start and linked the slot to the head it had just become, a self-reference. The walk burned its depth budget on the loop while the bucket's dictionary twins sat behind the severed link. `seqstats --ref-frame` showed we emitted `ml=5 of=15` where the CLI found `ml=15 of=3552` 8 hops down the same chain, confirmed by a Python replay.

Skipping the fill below the scan's frontier through `max(start, filled_from)` removed the self-link but regressed every dictionary row on the 3-seed fixture, by 14 to 81 B for chain and 144 to 452 B for opt. The scan's rep-probe advance skips positions the re-inserting fill covered, and opt walks probe far past the emission start, so the skip also dropped earlier interior fills. The corruption silently re-tuned knobs: depth sweeps showed saturation from 128 up because severed walks made every depth look saturated. The exact-once shape, filling rep-advance holes and never re-inserting a head, landed on the dictionary-armed greedy row on 2026-11-05, see [encoding](../../perf/encoding.md) and [negative](../../negative/matchers.md). A fixture pinning the severed walk must make its later duplicate share only the searched position's window, because a backward-extension twin reconstitutes exact-once emission through the advanced position's bucket: `greedy_dict_rep_advance_inserts_the_searched_position`'s first fixture passed on the corrupted build for that reason.
## Pooled-state replay guards


`seed_gate_probe` guarded `data.len() < GATE_MIN_BLOCK` only inside the `probe.is_empty()` arm. A pooled matcher whose probe table was warm from a previous job met a zero-length strip at a staging or freeze boundary, such as stream-mt finish with `strip_is_uniform(&[]) == true`, and the uniform branch's `read8(data, 0)` faulted on the empty slice's dangling pointer at address 1.

That was a flaky SIGSEGV; the parallel ratio sweep hit it about one run in three while the serial sweep never did, because pooled-probe warmth depends on worker scheduling while frame bytes stay deterministic. `coredumpctl gdb` on the preserved core pinned the frame to `seed_gate_probe` plus `MtEncoderCore::encode_jobs`, and the faulting `imul (%rbx)` with the gate's multiply constant identified the branch. Any guard licensing an unchecked read must hold on every path, warm-state replays included; the regression test warms the probe through `prefill_job_strip` and pre-fills an empty strip.
## Walk loop shape


`strided_distinct`'s flat-head diet landed as a two-stage scan: stage 1 counted 512 strided samples per byte for a `top`-share RLE verdict, and stage 2 resumed through `head.iter().step_by(8).skip(samples)`. Two codegen taxes were invisible to semantic gates. `Skip<StepBy>` compiles to a per-iteration `spec_nth` call with iterator state spilled to the stack, 3.4 times the screen's cycles with `far_screen::screen` going from 2.45% to 8.25% of the profile and text.fastest and text.fast losing 13% wall. Slicing from the byte offset through `head[samples*8..].iter().step_by(8)` restores the plain stride induction.

An early `return` inside the walk's body for the 128-distinct cap keeps the loop un-rotated where the cap-free body unrolls 2-wide, so a head that never reaches the bar pays the scalar shape. The final form is a SIMD `is_uniform` probe on the first 4 KiB for the exact-RLE zeros reject, a bounded cap hunt over the first 4096 samples where wide-alphabet heads leave for the twin scan early on random's leg, and a cap-free remainder walk for text and json with the old-shape unroll.

It is verdict-exact against the pre-diet walk for every non-exact-RLE head, with a full-ladder dump byte-identical against the base build, stronger than the counting stage whose 99% top-share reject also miss-armed near-RLE openings. text.fastest and text.fast recovered to 13399 and 13317 against 13470 and 13427 in the same locked window, and zeros and random keep the diet's wins. Disassemble iterator-adapter stacks on hot loops before landing, and put a per-element branch only some payload classes take in a bounded prefix loop.
## Residue gates key on role


The reach-probe shrink's apply gate matched `chain_reach == Some(KEEP_REACH)`, a value btlazy tree rows carry as their stock search domain. A pooled stream core's leaked row-9 Shrink verdict collapsed row 13's 4 MiB tree domain to 4 KiB and made frame bytes depend on previous compression. json l13 stream was 13.5% off bulk, both decode-valid, and the new `dump --stream` grid was the only gate that caught it; size-keyed and fresh-process gates stayed green and matrix order never triggers it.

Residue-class gates belong to the predicate that declares the state's owner, here `reach_probe_eligible`'s Chain-only rule, never to an incidental value equality. Diagnosis used a pooled-versus-fresh process replay of the exact in-process level sequence; the poison needed the full l1, l3 and l9 warmup while an l9-only prefix was clean. Instrumentation that makes a bug disappear is a layout or UB signal to switch tools: a probe-print build un-poisoned this one before valgrind memcheck became moot through the replay.
## Inline job views start at the strip head


`run_inline_job` sliced `buf[..hi - buf_base]` while its `first` index counts from `strip_lo`, the same convention as every posted job's frozen view whose pointer `post_job` builds from `strip_lo`. The two align only while `strip_lo == buf_base`, which holds until a flush re-grids `job_start` past the buffer's head under a window shorter than it. Forced window_log 9 or 10 with a flush at 2051 of 4095 gives `strip_lo` 1027 and `buf_base` 0.

The inline path handed the runner a view offset by 1027 bytes and the job re-encoded stale earlier input as the post-flush span. The frame decodes fine, so only checksum compare or byte compare catches it, as `ChecksumMismatch` with checksum on and a silently wrong roundtrip without. It reproduced identically on the pre-wiring base, so it predates the inline path's introduction. A view's index convention is a contract shared by every builder; the inline twin must construct the same view the worker gets, not call the same runner with a differently anchored slice.
## Flush-regridded epoch ends


`post_ready` computed `end = job_start + epoch_size` but gated the post on `pos >= growing_epoch_end(job_start)`. On the untouched lattice these agree because a job never straddles an epoch. A mid-stream flush parks `job_start` at an arbitrary mid-epoch offset, where the lattice-relative `end` can lie past the epoch boundary. The gate opens exactly at epoch end while `end` still exceeds `pos`: on a 3 MiB stream with a flush at 2622464, the job `[2622464, 3671040)` was due at pos 3145728.

`post_job`'s `debug_assert!(pos >= end)` caught it in debug, while release's frozen view read `end - strip_lo` bytes that were never staged and emitted a corrupted frame. The fix clamps the post step to the epoch end, the same clamp `build_bounds`' walk applies; it is a no-op on the untouched grid so existing frames keep their bytes. A posting gate keyed on a coarser boundary licenses every finer step under it; the gate and boundary function must share the clamp.
## Arm poison walls at construction


The walls' contract is exit-fill and entry-assert: the producer poisons slack past the logical length on its way out, and the consumer asserts it intact on its way in before the legitimate overwrite. A freshly constructed Vec's spare capacity is uninitialized, so the first entry-assert reads indeterminate bytes and trips on noise. The MT core's first test run was a false positive until the constructor learned to arm.

Any buffer joining an entry-assert protocol gets `fill_margin` at allocation or reset, not just after the first write. The protocol covers only slack nobody legitimately touches, so a span the read pump drains into, a bitwriter's deliberate past-end flush inside its reservation, or a caller-live carry zone such as the owned window's committed-length to staged-end span under the pre-split convention cannot be walled without changing the contract, and must be recorded as uncovered.
## Byte-granularity cadences dominate debug sweeps


The 2026-11-17 audit found `write_encoder_matches_oneshot_bytes` at 111 s and `raw_encoder_matches_write_encoder_bytes` at 22 s with encodes nearly free: the cost was the 1-byte arms — `chunks(1)` writes and 1-byte `split_output` takes over multi-hundred-KiB shapes, at roughly 40 µs per call in debug builds. Both dropped under 0.25 s once the byte cadence ran only on small shapes, whose sub-block accumulation path it shares with any sub-block-sized cadence (7 KiB writes, 977-byte takes). A sweep dimension that multiplies per-call work (single-byte writes, one-byte deliveries) belongs on the smallest shape that exercises the accumulation state, never on large ones; large shapes keep coarse cadences that reach the same code.

# zstdx-fuzz

cargo-fuzz targets over the zstdx codecs. They use cargo-fuzz 0.13 on nightly, and every command below runs from the repository root.

This page answers which fuzz targets exist, how to run a bounded smoke test, how to keep the seed corpus small, and how to run a long campaign over large payloads.

## Build gate

```sh
cargo check --manifest-path crates/zstdx-fuzz/Cargo.toml --bins
```

The crate is its own workspace, so `cargo build`, `cargo test`, clippy and the tag-push CI jobs never compile it. This check parses and type-checks all ten targets, and `bench/pass.sh` runs it before its release build, because that is the local driver a contributor runs; `smoke.sh` stays a campaign tool, instrumented and minutes per target. It needs no nightly: the targets compile on stable without `--cfg fuzzing`, `-Zsanitizer` or coverage flags, and one `cargo fuzz build <target>` remains the check for the instrumented form, which does need nightly. Cost is 0.6 s on a warm compiler cache and 26 s cold, and a folded string literal fails it in 0.2 s.

## Targets

| target | surface |
|---|---|
| `encode` | bulk core, multi-payload level ladder plus option bits for checksum, pledged size, window and LDM, and pooled carryover. Checks against our decoder and the reference. `ramp_seed` compresses a ramp-armed MT frame plus workers-0/1 controls on half the inputs (see the ramp dimension). `small_payload_seed` runs on a quarter of the inputs over the R158 surfaces: sampled-alphabet screen thresholds, BtLazy swap-row clamp sizes and a two-block description-floor payload. |
| `encode_stream` | streaming cores on the same `[level, opts, k, chunks]` layout, with `ramp_seed` driving the mt stream grid (pledged fixed grid or open growing grid) under the ramp on half the inputs, and the mirrored `small_payload_seed` through the stream cores on a quarter of the inputs |
| `decode`, `decode_dict`, `fse`, `huff0`, `interop`, `ldm_mt_parity` | decode paths, entropy cores, cross-implementation interop |
| `decode_mt` | MT decode: parallel entry points (segment executor; piece executor via the router override, forced on in the dedicated process) against sequential decode parity, with committed seeds for the job-grid, piece, fallback and restart-poor libzstd-9 epoch classes (the -9 frame parks once per process; the repeated decode probes the staging pool's residue reuse) and, on 1/4 of inputs, a concatenated-frame class (count, sizes, content, checksum, level and encoder workers from the input bytes; a noise frame anchors sub-floor streams above the parallel floor; the decode worker count rides spare bits at 2/4/8/12, so the frame-lane executor runs grouped and per-frame). The piece-regime frames ride the ramp D lattice (512 KiB, 1 MiB, the 2 MiB row window) with a piece-engagement pin per qualifying frame, decoding at 2/4/8/12 workers |
| `dict_pooled` | pooled dictionary encode identity across the raw, parsed, compat re-set and reused-`FrameCompressor` attach surfaces, plus the stream write core's pledged attach restores and unpledged open frames (bit 3 of the option mask). `dict_small_call_seed` covers the attached fast H15 and dfast (17,16)/(18,18) log geometries, attach-gate payload edges and two-block raw-dictionary description-floor cells. |

The encode family shares the layout `[level:u8, opts:u8, k:u8, rest...]`. Chunk *i* compresses at level `(level+i) % 23` through one thread, which is the pooled thread-local carryover dimension. `k` with bit 7 clear counts length-prefixed chunks ahead of a final remainder chunk; bit 7 set switches `rest` to a structure-mode program (next section). `encode_stream` derives its stream-only drive fields from the same bytes: the worker count from the level byte's spare high bits (`1 + level / 23`, the single-threaded core through mt 12) the read core's feed entry from `rest`'s first byte and `ph` bits 5..6 — the plain slice, the NT-store `NtSource` or the zero-copy `OwnedEncoder` — and, on unpledged chunks, the length-hint mode from `rest[0]`'s top bits (none, the chunk's own length, 3x over, 1/3 under: the hinted geometry and the buffer growth past the reserved hint extent), so the campaign reaches the mt stream core, its stepped finish drain and both feed entries. The exact walk is duplicated in `crates/zstdx/src/tests/fuzz_regressions.rs`, the artifact walker, which replays the shared layout through the bulk core only, so the stream drive fields stay fuzz-target-specific; keep the two in lockstep when editing either.

## Structure mode

The documented limit of raw mutation is that coverage-guided edits never build multi-KiB-period structure: a 7-byte program event can demand a copy at any distance up to 16 MiB, so inputs stay small while the encoder sees repeats past 128 KiB block boundaries, past a declared window, and into dictionary content. `max_len` bounds the program, not the payload.

With `k` bit 7 set, `rest` is `[ph:u8, events...]`. `ph` bit 0 attaches a synthetic raw dictionary of `1 << (4 + bits 1..4)` bytes, and `encode_stream` reads `ph` bit 6 to pick its core. Every event tag is `op << 6`:

| op | event | operands |
|---|---|---|
| 0 | LIT — verbatim run | `n = (tag & 0x3f) + 1` bytes follow |
| 1 | REP — copy from history | `dist = u24 + 1`, `len = u16 + 1`, `flips = u8 & 0x0f` |
| 2 | NOISE | `n = u24 + 1` pseudo-random bytes |
| 3 | PAD — constant run | `n = u24 + 1` copies of the next byte |

REP copies from the virtual history `dict ++ output`, so a distance past the output echoes dictionary content (the prefill match class) and a distance shorter than the length overlaps like a repcode; `flips` replaces that many pseudo-random bytes inside the copied span, the mutated-copy class. Truncated operands read as zero, every length clamps to the program end and the 256 KiB expansion cap, and an unreachable distance clamps to the virtual history, so garbage programs degrade to fewer events and never panic. Expansion is pure (one xorshift stream seeded over the program bytes), so the walker mirrors it byte for byte: `test_structured_programs` pins the grammar, the far-match property and the dictionary echo, and the artifact pass replays program-mode artifacts.

Both encode targets additionally run committed seed constructors on every input (`cross_window_seed` at small scale, `structured_seed` at block-crossing scale through the program grammar), so the classes run regardless of corpus state.

## Ramp dimension

The MT deep-offset ramp is env-gated in production (`ZSTDX_MT_RAMP_BYTES`), so no campaign runs it from the environment. The encode family carries it in-process instead: `ramp_seed` runs on half the inputs (an armed MT frame is a multi-MiB encode on top of the existing constructors, and the gate byte is itself fuzzed), picks one D of 512 KiB, 1 MiB and 2 MiB over one row of the gate-honoring scan families (Fast, Fastest, level 5, Balanced) and compresses on a forced window log 21, so 2 MiB is both the row window and the D that leaves no crossing read legal. The payload clears the row's strip by the smallest margin that still cuts a second job, where the gate arms: 2.5 MiB against the 2 MiB window strip, 4.5 MiB against Balanced's 4 MiB chain reach. The armed frame runs at workers 4 with the override stored around it and restored before any other encode, because `arm_ramp` refuses the tree rows and the plain stream walk compresses deep-level chunks at worker counts up to 12. Two plain controls at workers 0 and 1 run through the same thread right after the armed frame, one pledged and one open; the armed jobs return to the shared state pool with the gate live, so the next take must reset it — the pooled-state residual every campaign process cycles in-process. On the streaming target the pledge bit forks the two job schedules for real: pledged runs the fixed pipelined grid, open the growing grid.

`decode_mt`'s piece-regime frames ride the same D lattice. They keep the Fastest row: the piece validator's lag bar reads 3/8 of the true job size, and a deeper row's strip floors its jobs past the bar — a level-3 frame at the 2 MiB window runs one 2 MiB job per strip, and D must reach 768 KiB before its crossings clear the bar at all. Every D of the lattice clears the bar at the Fastest row's 1 MiB job floor (512 KiB sits on the depth-semantics boundary with 128 KiB of margin). The engagement counter pins each qualifying frame — a ramp frame whose validation fails is an encoder guarantee violation, and the pin turns the silent serial fallback into a crash artifact. The decode worker count rides spare bits at 2/4/8/12.

## Smoke runs

```bash
crates/zstdx-fuzz/smoke.sh encode 60            # full corpus replay + 60 s fuzz
QUICK=1 crates/zstdx-fuzz/smoke.sh encode 60    # artifacts + 1/16 slice, seconds to INITED
```

The script encodes three properties that a bare `cargo fuzz run` gets wrong:

- **Parallelism**: libFuzzer is single-process by default. `-jobs=W -workers=W` runs W sessions for the same `-max_total_time`, which gives W times the mutations per wall second. Workers cap at 16, because ASAN uses about 200 to 300 MB RSS each on a 13 GB box.
- **Seed-replay time is invisible to `-max_total_time`**: the corpus load runs before the clock starts, and every `-jobs` child replays the whole corpus itself. A fat corpus turns a two-minute smoke into five minutes. Keep corpora merged, as described below, and let `QUICK=1` rotate a 1/16 slice per run during the iteration loop.
- **No cargo-fuzz corpus auto-append**: `cargo fuzz run` silently appends `corpus/<target>` to the libFuzzer arguments. That suits campaigns and breaks merges, because every `-merge=1` then re-processes the full corpus and chunked parallel merges collapse to N full merges. It also breaks targeted smokes. The script builds with cargo-fuzz, then drives the binary directly.

Run smokes only while no `matrix`, `ratio` or wall A/B bench is active, because the workers take every core.

## Corpus hygiene

Corpora live in `corpus/<target>/` and are gitignored. A long campaign leaves thousands of coverage-redundant seeds, and every later smoke pays to replay them. After a long campaign, merge the corpus. Hardlink-split it on the same device, because a tmpfs `/tmp` cannot hardlink to the SSD corpus. Merge the chunks in parallel with the built binary, then merge the minimized sets:

```bash
BIN=crates/zstdx-fuzz/target/x86_64-unknown-linux-gnu/release/encode
C=crates/zstdx-fuzz/corpus/encode; T=crates/zstdx-fuzz/corpus/.merge-tmp
mkdir -p $T && ls $C | split -n l/16 - $T/list.
i=0; for f in $T/list.*; do mkdir -p $T/c$i $T/o$i
  while IFS= read -r n; do ln "$C/$n" $T/c$i/; done < "$f"; i=$((i+1)); done
for i in $(seq 0 15); do ("$BIN" -merge=1 -rss_limit_mb=4096 $T/o$i $T/c$i \
  > $T/m$i.log 2>&1) & done; wait
mkdir -p $T/final
"$BIN" -merge=1 -rss_limit_mb=8192 $T/final $T/o*
rm -r $C && cp -r $T/final $C && rm -r $T
```

The result is coverage-equivalent by construction, because a merge only drops seeds that add no features. Reference shrinks from 2026-10-24: encode 11653 to 4807 seeds, encode_stream 2518 to 1667 seeds.

## Artifacts

Crash inputs land under `artifacts/<target>/`, which is gitignored, and `smoke.sh` moves anything it finds there. Track real reproducers with `git add -f`, as the decode and encode artifacts committed with their fixes did, and pin them with the walker test in `crates/zstdx/src/tests/fuzz_regressions.rs`. Pooled-state crashes need an in-process sequence, because a fresh-process artifact replay cannot poison the pool again.

## Campaigns

`smoke.sh` bounds wall time and keeps the libFuzzer default `max_len` of 4096. The todo-23b shape needs an explicit campaign. It covers payloads past one 128 KiB block and the window-adoption edges:

```bash
# per target: 8 workers x <secs>, seeds from the real corpus (auto-append
# grows it), -len_control low so inputs reach max_len early. Takes the
# bench flock itself (workers eat every core).
<bin> -jobs=8 -workers=8 -max_total_time=1500 -max_len=300000 \
  -len_control=20 -rss_limit_mb=2560 -artifact_prefix=<artifacts>/ <corpus>
```

The first pass ran on 2026-10-24 as two 25-minute runs over encode and encode_stream. It found zero crashes over more than 50k units. One limit remained: evolved inputs carried no beyond-window redundancy, so the R73 pass added committed seed constructors, and R74 added structure mode. In program mode the payload does not grow with the input, so a structure campaign takes a modest `-max_len` (65536 is plenty: a useful program is a few dozen bytes, and `-len_control=20` still pushes inputs toward the cap where multi-event programs live) while every expansion still reaches the 256 KiB cap.

Re-merge the corpus after a campaign. Reference growth from the 2026-10-24 first pass: encode 4807 to 7103 seeds, encode_stream 1667 to 5250.

The R99 pass (2026-11-05) drove the frame-lane decode machinery for the first time: `decode_mt`'s committed concatenated-frame class runs 2..=16 frames with sizes from empty to 2 MiB, per-frame checksum, level and encoder-worker mixes, skippable interleave and a noise anchor above the 512-KiB parallel floor, decoding through 2/4/8/12 workers (grouped and per-frame lanes) with an engagement-counter pin per qualifying input. The campaign ran `smoke.sh` at 1200 s x 8 ASAN workers over `decode_mt`, `decode` and `decode_dict` and found zero crashes: 17,189 units on `decode_mt` (constructor-bound, ~1.8 exec/s per worker), about 5.85M on `decode` (~608 exec/s per worker) and the `decode_dict` corpus replayed and fuzzed clean. A smoke seeds a scratch slice and discards new units, so the shared corpora stayed at their pre-campaign counts.

The R112 pass (2026-11-18) was the fresh campaign over the constructor-heavy family, validating the codec surfaces that landed since R99: the staged-to-win window feed (`feed_blocks` writing through `Matcher::block_tail_open`), the MT stream delivery out-queue and its per-delivered-byte pending-output deduction, the read-core EOF and FrameCompressor block-cap semantics, the lane write limit on every MT block arm, and the pledged stream grid's bulk-strip floor. Unlike R98/R99 it drove the binaries directly at the todo-23b shape (`-max_len=300000 -len_control=20 -rss_limit_mb=2560`) so the corpora grew and were re-merged: encode and `encode_stream` at 1500 s x 8, `decode_mt` at 1200 s x 8, `decode` and `decode_dict` at 600 s x 8, plus QUICK smokes over `dict_pooled`, `ldm_mt_parity`, `fse`, `huff0` and `interop`. Zero crashes over about 5.65M leg units: 116,384 on encode (9 exec/s per worker, replay-heavy corpus), 76,286 on `encode_stream` (6), 17,432 on `decode_mt` (1, the constructor-bound rate), 3.39M on `decode` (~700) and 2.06M on `decode_dict` (~430). The merge folded the r102 worktree's fresher corpora back into the shared sets (their growth had been stranded in that checkout since 2026-11-06): encode 5138 to 5993 seeds, `encode_stream` 3093 to 4445, `decode_mt` 750 to 1252, `decode` 1038 to 1063 and `decode_dict` 878 to 870. The one defect found was in the harness itself: `smoke.sh` aborted on a corpus with fewer files than workers, fixed the same round.

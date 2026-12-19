# Profiling and attribution
## Rebuilds replace the profiled binary

Recording `prof dec` on a release build and then running a `--features seq_dump` tool rebuilds `target/release/zstdx-bench` in place, so recorded addresses go stale and `perf annotate` attributes the fused loop to a neighboring symbol without warning. Record and annotate without an intervening cargo invocation, or re-record after any build.

## Cycle counts drift across sessions

The same binary and input measured 713M against 679M cycles per 40 runs of 32 MiB text.zst3 across sessions, about ±5%. For cycle-level A/B on text-class cells, only back-to-back runs inside one script or the interleaved xslow ratio are valid.

## Machine-code placement in the fused symbol

A strict cut of 8.7 Ir per sequence from the real-offset rotation fold cost text.zst3, text.zst9 and text.zst19 2.8%, 4.2% and 5.0% while winning json and skewed. On text the per-sequence budget is about 1% of the decode, so the source is displaced non-loop code such as xxh64-absorb and copy-tail layout. Gate every fused-loop change on a text-stream cell, not only on the shape it targets, and expect the tax to dwarf cuts below 10 Ir per sequence. A placement draw can reject a piece, never a structure.

## Piece verdicts inside a saturated loop

On the batched-read loop, swapping the packed FSE entry for libzstd's per-field layout removed 15 Ir per sequence and bought 0.1% cycles on json with IPC falling 3.61 to 3.35. The unconditional literal copy and register-resident repcodes lost the same way: each change re-rolled register allocation across one saturated loop, so the A/B measured the re-roll. The same three pieces were part of the libzstd-shaped loop that won 14% to 51% on 2026-11-02. When a reference loop is far ahead, first build the reference with our compiler backend to confirm the gap is structure, then port the structure whole and measure that (see [dec-gap](../../bench/dec-gap.md)).

## AMD annotate percentages

A single instruction, `add $0x10,%r8` as the copy loop's cursor bump, showed 25.4% of the whole profile inside a symbol holding 23.2%, and the reference's xxh64 region showed line shares summing above its own symbol total. Annotate locates hot regions and does not measure them. Quantify with callgrind Ir plus `perf stat` totals and per-symbol `perf report` shares only.

## Checksum-less pair differential

`zstd -3` and `zstd -3 --no-check` produce the same parse on the same raw, since only the trailer differs. The cycle difference between checked and unchecked runs on one side is that side's pure xxh64 absorb. On text.zst3 this measured ours at 346.0 M against zstd's 345.5 M per 40 runs of 32 MiB, exact parity, while the profile annotation had suggested a 25% difference. Without the split, the checked-wall ratio of x1.071 hides the real residual of x1.15 unchecked.

## Replay harness biases

Overshoot kernels cannot be value-verified on a bare trace, because the executor's correctness invariant is that an overshoot read stays behind the write cursor only when the next sequence's literals or match rewrite the region in address order. A bare match list has no such writes, so a correct kernel mismatches and a mismatching kernel can look fine; verify exact-tail kernels only. Interleaving several kernels in one process carries order bias: an NT-store kernel evicts the working set and the next round's first kernel reads 31.7 ps/B where isolated runs read 23.0. Run one kernel per process and interleave at process level. AMD `ex_ret_brn_misp` samples land mid-basic-block within about 10 instructions and cannot be attributed; `ibs_op` has no miss filtering. Attribution relies on stub bisection plus `perf stat` totals; annotate or script miss attribution is untrustworthy.

## Stub bisection checks

After stubbing, verify exit code and output length: a run once took half-run leftover values of an out-of-bounds-read segfault as numbers and cycles falsely dropped 13x. Stubs must preserve real offsets, because a `%4096` small offset changes the memory-access pattern and makes wrapped cases vanish. Empty-copy execution owns most misses: stubbing copy loops one by one puts decode-side share at 10% while the executor with copy loops and gating accounts for 88%, overturning the old assumption that decode-side branches are the bulk. Wall clock is untrustworthy for 10 GB/s-class loads: text.zst3 and text.zst9 vary 0.82x to 1.25x within a run. Look at cycles, or trust only interleaved medians of loads below 9 GB/s.

## The WRAP instantiation

Streaming wraps after 2 MB and carries the full set of view values, about 12 stack round-trips per sequence; even after cold outlining there can be residual spills, about 20 live values against 15 general-purpose registers. Before annotating, confirm which instantiation is hot.

## Known hotspots can be limits

Perf showed xxh64 absorb at 8.15%, but the 8-lane version at about 20 GB/s is already faster than zstd's scalar 4-lane and is not the gap source. Compare against known limits before taking a hotspot as work to do.

## Splitting inlined copy kernels, and the identical-code band

Per-symbol `perf` shares fold inlined helpers into their caller. Two rules made the R134 copy split usable. First, a measurement-only build with `#[inline(never)]` on exactly the helpers (`wildcopy_match`, `wildcopy16`) separates them at a call boundary per match; read totals back and state the inflation (jsonreal.zst1 +10.2M instructions and 0.3M cycles; textreal.zst3 +7.6M and 4.9M). `perf annotate` per-instruction percentages are not a substitute; at 9K samples over an 1800-line disassembly they round to zero. Second, the same measurement run twice with identical source prices the build-to-build placement band: a const-generic variant whose bulk instantiation source was untouched left instructions equal within 0.10 percent while cycles read +0.38 to +2.77 percent on four cells. Any candidate claim below that band is unresolvable on wall clock; the instruction count per instantiation separates roll from mechanism.

## Cross-implementation driver traps

Two traps cost a round its first two measurement passes. A driver verifying output inside the timed loop must never compare whole frames with `assert_eq!`: a 33.55 MB stream-arm mismatch printed both slices, 925 MB per harness line, and OOM-killed three runners. Compare `a == b` on slices behind a length check, or print the first differing offset. Second, collecting each pull's bytes into a `Vec` inside the reference's timed region put a full 33.55 MB copy in the timing and read textreal.zst1 stream at 1013 against 1680 MiB/s after the collection left, a 40 percent reference handicap that looks like a decode lead. Count and drop bytes inside the timed loop; compare bytes once outside.

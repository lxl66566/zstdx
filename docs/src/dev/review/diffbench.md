# Decode parity differential

The `zstdx-bench parity` subcommand turns the craft-and-mutate differential from the [decode error paths](parity.md) review into a permanent tool. It compares zstdx against the zstd CLI and the libzstd one-shot API.

## Corpus and mutation classes

The corpus holds 24 real frames from our encoder over 4 payload families at levels 1, 3 and 19, with checksum on and off; `--seed` reseeds the payload RNG. It also holds the 36 crafted shapes from `zstdx::parity`, the same builders the lib tests pin, including the header and sequence frames from [parity](parity.md) and the literals-tail frames.

Each base frame passes an exhaustive truncation ladder, single-byte XOR flips with masks 0xFF, 0x01, 0x80, 0xC0 and 0x60 rotating by position, an OR scan applying `|= 0x03` at every position, a second OR scan on the 18 header bytes with masks 0x01, 0x03, 0x80 and 0xFF, and strided deletes and inserts. The full-position OR scan found the modes-byte reserved-bits hole because it keeps mode bits intact where XOR rewrites them. Every case decodes through the serial arm and `--mt` arms, and through `zstd -dcq` with one CLI spawn per case. Panic counts as a hard divergence.

## Adjudication and sweep control

An accept or reject mismatch is re-checked against libzstd's one-shot `ZSTD_decompress` through the zstd crate. Where zstdx matches the one-shot API and only the CLI differs, the case is the documented API-pair asymmetry and reports as `oneshot-asymmetry`: empty input, and window-violating offsets. Since the binding move to zstd-sys 2.2.0 (libzstd 1.6.0), the adjudicator keeps classifying window-violating offsets as `oneshot-asymmetry`, and 1.6.0's one-shot newly rejects Raw and RLE blocks over `min(window, 128 KiB)`. A mutant that inflates such a block flips from asymmetry to a hard divergence; a verified stride sample of 2877 cases reached it with a crafted `multi-frame-cross-offset` frame flipping the second frame's RLE block claim from 1000 to 5096 bytes against a 1 KiB window. A walker proving the over-cap claim classifies these as `block-cap permissiveness`, printed in the summary and not failing the gate; the sample reported 0 hard, 76 `oneshot-asymmetry`, 1 `block-cap`.

The full sweep is about 41k cases, each with one CLI spawn and N+1 zstdx decodes, and runs in parallel under `flock -x /tmp/myflock.lock`. `--cases N` stride-samples deterministically. `--dict` attaches a dictionary to both decoders and encodes seeds with it, recorded in [dictparity](dictparity.md). `--dump <dir>` writes divergent bytes for replay, and `--decode <file>` decodes one file with all verdicts printed.

## Bugs fixed

The first full sweep ran 41,320 cases and found 42 hard divergences in the Huffman literals tail, from two real bugs.

The 4-stream tail produced 37 rejects-what-accepts cases. On x86_64 libzstd never runs the old-body 4X decoder for regular frames: `HUF_DecompressFastArgs_init` engages the fast loop when tables are rescaled to `HUF_DECODER_FAST_TABLELOG = 11`, all streams are at least 8 bytes and output is at least 6 bytes. The fast loop's tail validates only output length and the `ip >= stream_start - 8` window bound, with no `BIT_endOfDStream`. An under-running stream is filled from zero-padded or rotated window lookups and accepted. zstdx's `finish_streams` enforced the fallback body's exact-consumption check and treated stream crossing as corruption. `finish_streams` is now an exact mirror of `HUF_decodeStreamX1` on a `BIT_DStream` floored at the region start, matching the reference's garbage bytes byte for byte. Streams shorter than 8 bytes still take the strict slow path.

The single-stream path produced 5 accepts-what-rejects cases. `HUF_decompress1X1_usingDTable_internal_body` decodes count-driven to `dstEnd` and requires `BIT_endOfDStream`. zstdx's loop was bits-driven with only a decoded-count check. The decode is now count-driven with the exact-consumption check.

The X2 interleave had a same-shape residue reachable through a malformed jump table (review-a, `f2`): flipping the table's first byte slides stream boundaries while every stream stays at 8 bytes or more, so both decoders accept with full-length garbage but bytes differed from position 245. The X2 loop handed its window state to `finish_streams`, the X1 mirror, while the reference finishes through `HUF_decodeStreamX2` with the pair table, so frozen-window rotation lookups pick different symbols. The BMI2 asm stretch also ran a fixed precomputed round count while the reference ends each stretch at its op[3] `olimit` compare. The X2 loop now has `finish_streams_x2`, an exact mirror of `HUF_decodeStreamX2`'s three phases plus `HUF_decodeLastSymbolX2`'s consumption clamp. The asm stretch carries the same `olimit` bottom compare, and a stream crossing below its predecessor exits to the tail like `goto _out`. `tests/parity.rs::four_stream_jump_table_corruption_matches_libzstd_bytes` pins byte equality on the mutant and legal-frame decode.

## Post-fix sweep

The post-fix sweep ran 41,867 cases from 24 real seeds and 36 crafted shapes. It found 0 hard divergences and 60 `oneshot-asymmetry` cases, all `truncate->0` empty-input cases where `ZSTD_decompress` succeeds with 0 bytes and the streaming CLI rejects. Both serial and mt4 arms were clean. Pins in `tests/parity.rs`: `four_stream_literals_underflow_is_accepted_with_reference_garbage`, `single_stream_tight_literals_are_accepted` and `single_stream_leftover_bits_are_rejected`. Builders are shared through `zstdx::parity`, gated behind `fuzz_exports`.

## Residuals and platform notes

The X2 interleaved path shares the mirrored tail, but the reference's `HUF_decodeStreamX2` tail has a different guarded-phase cadence with 5-symbol batches and a `pEnd-9` bound. If a sweep reports an X2 byte-level asymmetry on an accepted corrupt frame, the tail needs an X2-specific mirror. No case appeared in the 41k sweep. The vendored zstd crate's libzstd may differ from the system CLI; it is used only to classify asymmetries, and every hard divergence this round was confirmed against a locally built libzstd 1.5.7 with and without asm.

The reference's verdict on accepted-garbage classes is a build property. `HUF_DecompressFastArgs_init` falls back when `MEM_32bits() || !MEM_isLittleEndian()`, so the 4-stream fast loop and length-only tail exist only on 64-bit little-endian builds. The cross CI surfaced this through the jump-table mutant: libzstd 1.5.7 accepts it on x86_64 and rejects it on i686 and s390x. zstdx ports the fast loop as portable Rust and accepts on every platform with byte-identical output, verified on x86_64, i686 and qemu-s390x. Keeping this avoids build-dependent verdicts and the slow strict tail. `four_stream_jump_table_corruption_matches_libzstd_bytes` pins libzstd's verdict per pointer width and endianness, keeps byte equality on 64-bit LE, and pins the accepted garbage by FNV-1a everywhere.

## How to run

```bash
flock -x /tmp/myflock.lock \
  cargo run --release -p zstdx-bench -- parity            # full sweep (~41k cases)
cargo run --release -p zstdx-bench -- parity --cases 2000 # stride-sampled
cargo run --release -p zstdx-bench -- parity --dict bench/dict-json
cargo run --release -p zstdx-bench -- parity --decode <case.bin>  # replay one case
```

Exit status 0 means clean. A nonzero exit with per-case bytes from `--dump <dir>` means a divergence.

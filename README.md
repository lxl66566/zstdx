# Zstdx

Zstdx is a pure Rust implementation of the Zstandard compression format, built for performance. It started as a fork of [KillingSpark/zstd-rs](https://github.com/KillingSpark/zstd-rs) and rewrote the encoder from scratch. The decoder and the encoder cover the full format and interoperate with the reference C implementation in both directions.

- Decoder: complete. It handles dictionaries, multi-frame and skippable-frame streams, and verifies the checksum on every path.
- Encoder: the full numeric level ladder from 0 to 22, with fast, dfast, chain, btlazy2, btopt and btultra strategy families modeled on libzstd. It supports checksums, raw-content and `zstd --train` formatted dictionaries, long-distance matching, and multithreaded compression.
- Multithreaded decompression.
- `no_std` with `alloc`. The `zstdx::compat` layer mirrors the [`zstd` crate](https://docs.rs/zstd) API shape with numeric levels and `io::Result`, which makes porting straightforward.

Performance is tracked against libzstd in `docs/src/dev/` ([snapshot](https://github.com/lxl66566/zstdx/blob/main/docs/src/dev/bench/snapshot.md)).

## Usage

One-shot:

```rust
let data = b"the quick brown fox jumps over the lazy dog";
let compressed = zstdx::bulk::compress(data, zstdx::Level::Fastest);
let restored = zstdx::bulk::decompress(&compressed, 0).unwrap();
assert_eq!(&restored[..], data);
```

Streaming over `io::Read` and `io::Write`:

```rust
use zstdx::io::{Read, Write};

let mut compressed = Vec::new();
let mut enc = zstdx::stream::write::Encoder::new(&mut compressed, zstdx::Level::Fast).unwrap();
enc.write_all(b"some payload").unwrap();
enc.finish().unwrap();

let mut restored = Vec::new();
zstdx::stream::read::Decoder::new(&compressed[..])
    .unwrap()
    .read_to_end(&mut restored)
    .unwrap();
assert_eq!(restored, b"some payload");
```

Checksum, pledged size, worker threads, dictionaries and a forced window are set on the builder-style `zstdx::EncoderOptions` and `zstdx::DecoderOptions`. The [user guide](https://github.com/lxl66566/zstdx/blob/main/docs/src/user.md) walks through the full API. The reference documentation lives at `docs.rs/zstdx`.

## Feature flags

<!-- prettier-ignore -->
| Feature | Default | Effect |
|---|---|---|
| `std` | yes | `std::io` traits, threads, `compat` |
| `hash` | yes | XXH64 frame checksums, written and verified |
| `dict_builder` | no | dictionary training through `zstdx::dict` |

Without `std` the crate builds as `no_std` with `alloc`. Bulk, streaming and the low-level APIs still work, and thread options report `Error::Unsupported`.

## Performance

Benchmarks compare against the `zstd` crate (libzstd 1.6.0) on real-world payloads: an hour of GitHub Archive event JSON (`jsonreal`), 32 MiB of the Wikipedia XML dump (`textreal`), and a 100 MiB pinned dll-style replay (`dll100`, [gen_big.sh](https://github.com/lxl66566/zstdx/blob/main/bench/gen_big.sh)). Each cell runs single-threaded with checksums off unless noted, and passes a roundtrip check. Run-to-run noise is ±10%. A speedup of 3.1x means zstdx finishes in about a third of the reference time. The figures cover the streaming paths, and the full tables including bulk and the synthetic regression corpus are in [snapshot.md](https://github.com/lxl66566/zstdx/blob/main/docs/src/dev/bench/snapshot.md) and [matrix.md](https://github.com/lxl66566/zstdx/blob/main/docs/src/dev/bench/matrix.md).

![Streaming encode: throughput vs compression ratio, zstdx vs libzstd](https://raw.githubusercontent.com/lxl66566/zstdx/main/assets/encode-pareto.svg)

Each marker is one compression level from 1 to 22. The line under a side is the throughput of its fastest level at that density, the shading is colored by the side that leads there, and a band label gives the throughput gap at equal density.

On the real payloads zstdx emits the smaller frame at the majority of matched levels: 13 of 22 on jsonreal, 13 of 22 on the dll mix and 9 of 22 on Wikipedia XML. The deep tiers lead in density on jsonreal (level 9 runs 11% denser at 1.3x the speed, level 13 7.6% denser at 1.4x) and on the dll payload (levels 16 to 19 run 8% to 16% denser at 0.9x to 1.5x the speed), while the dll payload's fast levels emit 24% to 34% fewer bytes than libzstd's at 1.25x to 1.5x the speed. The rows that emit a larger frame stay within 2% of the libzstd size, except level 2 on jsonreal and Wikipedia XML at about 3.5% larger, jsonreal level 20 at 2.7%, and dll100 rows 6-8, 10, 11 and 21 at 3.0% to 3.6%. Across the synthetic regression sweep of 5 shapes, 6 levels, both APIs and both threading modes, the geometric mean ratio stays 4.0% denser than libzstd at matched levels.

![Streaming encode, 8 workers vs libzstd at 8 workers](https://raw.githubusercontent.com/lxl66566/zstdx/main/assets/encode-stream-mt.svg)

With 8 workers on real payloads, streaming encode is 1.9x to 4.9x faster at every tier on jsonreal and 1.3x to 6.1x faster at every tier on Wikipedia XML. On the dll mix it is 1.2x to 3.3x faster at fast through opt, while the fastest and ultra tiers trail at 0.88x and 0.86x on frames 34% and 9% smaller than libzstd's.

![Streaming decode speedup over libzstd](https://raw.githubusercontent.com/lxl66566/zstdx/main/assets/decode-speedup.svg)

Streaming decode runs at 1.01x to 1.30x libzstd's speed on the real payloads, ahead at every level and pull size on all three. The 16-worker decoder is 1.5x to 2.0x faster than libzstd's single-threaded decoder, and multi-frame inputs scale to up to 2.7x the single-threaded decoder.

## CLI

The companion `zstdx-cli` crate is a flag-compatible `zstd` command line. `zstdx file` writes `file.zst`, `-d` decodes, `-1` to `-19` and `--fast` select the level, `-T0` uses all cores, and `-D DICT` attaches a dictionary.

## Testing

Tests take two forms:

1. Tests on well-formed files must decode correctly and match their originals. Interop roundtrips against the reference implementation run through the dev-dependency on the `zstd` crate.
2. Tests on malformed input generated by the fuzzer. These inputs are garbage, so they may fail to decode. They must never panic the decoder.

## Fuzzing

The fuzz targets live in `crates/zstdx-fuzz`: `decode`, `decode_dict`, `decode_mt`, `encode`, `encode_stream`, `interop`, `huff0`, `fse`, `dict_pooled` and `ldm_mt_parity`. From that directory, run `cargo +nightly fuzz run decode` or the same command with another target.

On a crash:

- The offending input is saved to the artifacts directory. `cargo test -p zstdx artifacts` reproduces it and shows where the decoder panics.
- Pull requests are welcome. An offending input is useful on its own when you cannot fix the crash.

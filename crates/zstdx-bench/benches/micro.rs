//! Tourbillon-harness bench suite: zstdx-only micros plus interleaved
//! cross-implementation A/B pairs against libzstd.
//!
//! Two families:
//! - Solo micros: the matcher's `prefill_window` (the `prefill` subcommand's cells), registered
//!   through `bench_fn` because the driver is stateful across calls.
//! - A/B pairs: bulk decode (the `dec-st` bulk cells), per-call bulk encode over 4 MiB strips
//!   (`enc-st`) and small payloads (`small`), each pairing zstdx as candidate against libzstd as
//!   baseline on one shared input, interleaved in-process so machine drift cancels. The pair ratio
//!   is the primary verdict, mirroring `src/common.rs`'s `Ab` loops; the wide sweeps and the
//!   streaming/MT cells stay in the `matrix` subcommand.
//!
//! All pair arms are read-only bodies, so they use the by-ref forms:
//! routines take `&I`, the shared input is built once and borrowed per
//! execution, and no clone ever enters the timing loop. Decode arms
//! reuse their decoder and exact-size output buffer through `RefCell`
//! (dec-st bulk semantics); encode arms allocate the frame per call on
//! both sides (enc-st/small semantics). Bodies must stay deterministic:
//! pair verdicts assume identical work. Every registration carries its
//! byte volume, so the report derives a per-side throughput.

use std::{cell::RefCell, fs, path::PathBuf, sync::LazyLock};

use tourbillon::{
    AbPairSpec, BenchSpec, RegistryBuilder, Throughput, ab_pair, bench_fn, main_with,
};
use zstdx::{
    EncoderOptions, Level, bulk,
    decoding::FrameDecoder,
    encoding::{MatchGeneratorDriver, Matcher},
};

fn corpus_dir() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.push("../../bench/corpus");
    dir
}

fn read_corpus(name: &str) -> Vec<u8> {
    fs::read(corpus_dir().join(name)).unwrap_or_else(|e| panic!("corpus {name}: {e}"))
}

/// Byte length of a corpus file, read from metadata so registration never
/// loads the payload.
fn corpus_len(name: &str) -> u64 {
    fs::metadata(corpus_dir().join(name))
        .unwrap_or_else(|e| panic!("corpus {name}: {e}"))
        .len()
}

macro_rules! corpus {
    ($ident:ident, $file:literal) => {
        static $ident: LazyLock<Vec<u8>> = LazyLock::new(|| read_corpus($file));
    };
}

corpus!(JSON_RAW, "json.raw");
corpus!(TEXT_RAW, "text.raw");
corpus!(SKEWED_RAW, "skewed.raw");
corpus!(RANDOM_RAW, "random.raw");
corpus!(JSON_ZST3, "json.zst3");
corpus!(TEXT_ZST3, "text.zst3");
corpus!(SKEWED_ZST3, "skewed.zst3");
corpus!(RANDOM_ZST3, "random.zst3");

fn raw_of(shape: &str) -> &'static LazyLock<Vec<u8>> {
    match shape {
        "json" => &JSON_RAW,
        "text" => &TEXT_RAW,
        "skewed" => &SKEWED_RAW,
        _ => &RANDOM_RAW,
    }
}

fn frame_of(shape: &str) -> &'static LazyLock<Vec<u8>> {
    match shape {
        "json" => &JSON_ZST3,
        "text" => &TEXT_ZST3,
        "skewed" => &SKEWED_ZST3,
        _ => &RANDOM_ZST3,
    }
}

fn bench_in(group: &str, id: &str, bytes: u64, body: impl FnMut() + 'static) -> BenchSpec {
    let mut spec = bench_fn(id, body).throughput(Throughput::Bytes(bytes));
    spec.group = vec![group.to_owned()];
    spec
}

fn pair_in<I: 'static>(
    group: &str,
    id: &str,
    bytes: u64,
    setup: impl FnOnce() -> I + 'static,
    candidate: impl Fn(&I) + 'static,
    baseline: impl Fn(&I) + 'static,
) -> AbPairSpec {
    let mut spec = ab_pair(id, setup, candidate, baseline).throughput(Throughput::Bytes(bytes));
    spec.group = vec![group.to_owned()];
    spec
}

/// `prefill_window` on the 1 MiB corpus tail, mirroring the `prefill`
/// subcommand: the driver is built once per bench, then each call fills
/// the same window from position 0, so every iteration does identical
/// work.
fn prefill_spec(shape: &'static str, level: Level) -> BenchSpec {
    let driver = RefCell::new(None);
    let tag = level.as_i32();
    bench_in(
        "prefill",
        &format!("prefill/{shape}/l{tag}"),
        1 << 20,
        move || {
            let raw = raw_of(shape);
            let strip = &raw[raw.len() - (1 << 20) - 8..raw.len() - 8];
            let mut cell = driver.borrow_mut();
            let m = cell.get_or_insert_with(|| {
                let mut m = MatchGeneratorDriver::new_direct();
                m.reset(level);
                m
            });
            m.prefill_window(strip, 0);
        },
    )
}

/// Shared decode input: the level-3 corpus frame plus the raw output.
/// By-ref arms borrow it; nothing is cloned inside the timing loop.
struct DecInput {
    frame: Vec<u8>,
    raw: Vec<u8>,
}

/// zstdx vs libzstd bulk decode on one corpus frame, both arms reusing
/// their decoder and exact-size output buffer (dec-st bulk semantics).
/// The setup gates both decoders against the raw input once, untimed.
fn dec_pair(shape: &'static str) -> AbPairSpec {
    let ruz = RefCell::new(None::<(FrameDecoder, Vec<u8>)>);
    let zst = RefCell::new(None::<(zstd::bulk::Decompressor, Vec<u8>)>);
    pair_in(
        "dec",
        &format!("dec/{shape}"),
        corpus_len(&format!("{shape}.raw")),
        move || {
            let frame = frame_of(shape).to_vec();
            let raw = raw_of(shape).to_vec();
            let mut gate = Vec::with_capacity(raw.len() + 16);
            FrameDecoder::new()
                .decode_all_to_vec(&frame, &mut gate)
                .unwrap();
            assert_eq!(&gate[..], &raw[..], "zstdx decode gate failed for {shape}");
            let mut zgate = zstd::bulk::Decompressor::new().unwrap();
            let mut zout = vec![0u8; raw.len()];
            zgate.decompress_to_buffer(&frame, &mut zout).unwrap();
            assert_eq!(&zout[..], &raw[..], "zstd decode gate failed for {shape}");
            DecInput { frame, raw }
        },
        move |input: &DecInput| {
            let mut cell = ruz.borrow_mut();
            let (dec, out) =
                cell.get_or_insert_with(|| (FrameDecoder::new(), vec![0u8; input.raw.len()]));
            dec.decode_all(&input.frame, out).unwrap();
            std::hint::black_box(&out[..]);
        },
        move |input: &DecInput| {
            let mut cell = zst.borrow_mut();
            let (dec, out) = cell.get_or_insert_with(|| {
                (zstd::bulk::Decompressor::new().unwrap(), vec![
                    0u8;
                    input
                        .raw
                        .len()
                ])
            });
            let n = dec.decompress_to_buffer(&input.frame, out).unwrap();
            std::hint::black_box(n);
        },
    )
}

fn size_tag(size: usize) -> String {
    if size.is_multiple_of(1 << 20) {
        format!("{}m", size >> 20)
    } else if size.is_multiple_of(1024) {
        format!("{}k", size >> 10)
    } else {
        size.to_string()
    }
}

/// Shared encode input: a fixed prefix of one corpus shape. The setup
/// roundtrip-gates the zstdx frame once, untimed.
struct EncInput {
    data: Vec<u8>,
}

/// zstdx vs libzstd per-call bulk encode at the same numeric level, both
/// arms allocating the frame inside the call (enc-st/small semantics).
fn enc_pair(group: &str, shape: &'static str, size: usize, level: Level) -> AbPairSpec {
    let z = level.as_i32();
    let id = format!("{group}/{shape}/{}/l{z}", size_tag(size));
    pair_in(
        group,
        &id,
        size as u64,
        move || {
            let raw = raw_of(shape);
            let data = raw[..size].to_vec();
            let opts = EncoderOptions::new(level).checksum(false);
            let comp = bulk::compress_with(&data, &opts).unwrap();
            let mut back = Vec::with_capacity(data.len() + 16);
            FrameDecoder::new()
                .decode_all_to_vec(&comp, &mut back)
                .unwrap();
            assert_eq!(
                &back[..],
                &data[..],
                "zstdx encode gate failed for {shape} l{z}"
            );
            EncInput { data }
        },
        move |input: &EncInput| {
            let opts = EncoderOptions::new(level).checksum(false);
            std::hint::black_box(bulk::compress_with(&input.data, &opts).unwrap());
        },
        move |input: &EncInput| {
            std::hint::black_box(zstd::bulk::compress(&input.data, z).unwrap());
        },
    )
}

fn main() {
    let mut registry = RegistryBuilder::new();
    for shape in ["random", "text", "json"] {
        for level in [1, 3, 9] {
            registry = registry.bench(prefill_spec(shape, Level::from_zstd(level)));
        }
    }
    for shape in ["json", "text", "skewed", "random"] {
        registry = registry.ab_pair(dec_pair(shape));
    }
    for (shape, level) in [
        ("json", 1),
        ("json", 3),
        ("json", 9),
        ("text", 1),
        ("text", 3),
    ] {
        registry = registry.ab_pair(enc_pair("enc", shape, 4 << 20, Level::from_zstd(level)));
    }
    for shape in ["json", "text"] {
        for size in [4096, 64 * 1024, 1 << 20] {
            for level in [1, 9] {
                registry =
                    registry.ab_pair(enc_pair("small", shape, size, Level::from_zstd(level)));
            }
        }
    }
    main_with(registry);
}

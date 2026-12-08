//! Tourbillon-harness bench suite: zstdx-only micros plus interleaved
//! cross-implementation A/B pairs against libzstd.
//!
//! Two families:
//! - Solo micros: the matcher's `prefill_window` (the `prefill` subcommand's cells), registered
//!   through `bench_fn` because the driver is stateful across calls.
//! - A/B pairs: bulk decode (the `dec-st` bulk cells, one pair per shipped `zst<level>` frame),
//!   per-call bulk encode over 4 MiB strips (`enc-st`) and small payloads (`small`), each pairing
//!   zstdx as candidate against libzstd as baseline on one shared input, interleaved in-process so
//!   machine drift cancels. The pair ratio is the primary verdict, mirroring `src/common.rs`'s `Ab`
//!   loops; the wide sweeps and the streaming/MT cells stay in the `matrix` subcommand.
//!
//! All pair arms are read-only bodies, so they use the by-ref forms:
//! routines take `&I`, the shared input is built once and borrowed per
//! execution, and no clone ever enters the timing loop. Decode arms
//! reuse their decoder and exact-size output buffer through `RefCell`
//! (dec-st bulk semantics); encode arms allocate the frame per call on
//! both sides (enc-st/small semantics). Bodies must stay deterministic:
//! pair verdicts assume identical work. Every registration carries its
//! byte volume, so the report derives a per-side throughput.
//!
//! The real-corpus shapes (`jsonreal`, `textreal`) are opt-in through
//! `bench/gen_real.sh`; their cells register only when the payload is
//! present, and the absent shapes are named on stderr, so a run's
//! coverage is never left implicit. The harness re-pairs benches by id
//! across builds, so cell ids are part of the bench contract: renaming
//! one re-pairs it against nothing and re-measures it once.

use std::{cell::RefCell, fs, path::PathBuf, sync::LazyLock};

use tourbillon::{
    AbPairSpec, BenchSpec, RegistryBuilder, Throughput, ab_pair, bench_fn, main_with,
};
use zstdx::{
    EncoderOptions, Level, bulk,
    decoding::FrameDecoder,
    encoding::{MatchGeneratorDriver, Matcher},
};

/// Pair floor of the copy-sensitive families (the `small` band and the
/// `enc-st` strips): two pairs per layout copy, the count at which a
/// change verdict must hold at the configured confidence instead of on
/// the first sweep's single pair. The harness's default copy count is 8
/// (`--layout-copies`); at the harness default of one pair per copy,
/// `small/json/4k/l9` and `enc/text/4m/l3` flipped verdicts between
/// `inconclusive` and a change across consecutive runs, and at this floor
/// they settled (-9.2 and -9.4 percent improved, +3.2 and +3.1 percent
/// regressed, 2026-12-08).
const COPY_SENSITIVE_FLOOR: usize = 2 * 8;

/// Pair floor of the deep `enc-st` strips: one pair per layout copy. A
/// 4 MiB strip at the opt tier costs 0.27 s per pass, where two pairs per
/// copy overrun the pair loop's 10 s sampling cap.
const DEEP_STRIP_FLOOR: usize = 8;

/// Size of the `enc-st` strip each `enc` pair compresses per call.
const STRIP_SIZE: usize = 4 << 20;

fn corpus_dir() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.push("../../bench/corpus");
    dir
}

fn corpus_path(name: &str) -> PathBuf {
    corpus_dir().join(name)
}

fn read_corpus(name: &str) -> Vec<u8> {
    fs::read(corpus_path(name)).unwrap_or_else(|e| panic!("corpus {name}: {e}"))
}

/// Byte length of a corpus file, read from metadata so registration never
/// loads the payload.
fn corpus_len(name: &str) -> u64 {
    fs::metadata(corpus_path(name))
        .unwrap_or_else(|e| panic!("corpus {name}: {e}"))
        .len()
}

macro_rules! corpus {
    ($($ident:ident = $file:literal;)*) => {
        $(
            static $ident: LazyLock<Vec<u8>> =
                LazyLock::new(|| read_corpus($file));
        )*
    };
}

corpus! {
    JSON_RAW = "json.raw";
    JSON_ZST1 = "json.zst1";
    JSON_ZST3 = "json.zst3";
    JSON_ZST9 = "json.zst9";
    JSON_ZST19 = "json.zst19";
    TEXT_RAW = "text.raw";
    TEXT_ZST1 = "text.zst1";
    TEXT_ZST3 = "text.zst3";
    TEXT_ZST9 = "text.zst9";
    TEXT_ZST19 = "text.zst19";
    SKEWED_RAW = "skewed.raw";
    SKEWED_ZST1 = "skewed.zst1";
    SKEWED_ZST3 = "skewed.zst3";
    SKEWED_ZST9 = "skewed.zst9";
    SKEWED_ZST19 = "skewed.zst19";
    RANDOM_RAW = "random.raw";
    RANDOM_ZST1 = "random.zst1";
    RANDOM_ZST3 = "random.zst3";
    RANDOM_ZST9 = "random.zst9";
    ZEROS_RAW = "zeros.raw";
    ZEROS_ZST1 = "zeros.zst1";
    ZEROS_ZST3 = "zeros.zst3";
    ZEROS_ZST9 = "zeros.zst9";
    JSONREAL_RAW = "jsonreal.raw";
    JSONREAL_ZST1 = "jsonreal.zst1";
    JSONREAL_ZST3 = "jsonreal.zst3";
    JSONREAL_ZST9 = "jsonreal.zst9";
    TEXTREAL_RAW = "textreal.raw";
    TEXTREAL_ZST1 = "textreal.zst1";
    TEXTREAL_ZST3 = "textreal.zst3";
    TEXTREAL_ZST9 = "textreal.zst9";
}

/// One bench shape: its raw payload, the `zst<level>` frames the corpus
/// generators ship for it, and the `enc-st` strip levels it is measured
/// at.
struct Shape {
    name: &'static str,
    raw: &'static LazyLock<Vec<u8>>,
    /// `(frame file suffix, bytes)`, in ladder order.
    frames: &'static [(&'static str, &'static LazyLock<Vec<u8>>)],
    /// `(level, pair floor)` of this shape's 4 MiB `enc-st` strips; empty
    /// for the shapes whose encode cells live in `matrix` only.
    strips: &'static [(i32, usize)],
    /// Real-corpus shapes are fetched by `bench/gen_real.sh`: their cells
    /// register only when the payload is present.
    opt_in: bool,
}

/// The corpus grid. `json` stops its strip ladder at the best tier: its
/// opt and ultra rows run at 7 and 3 MiB/s, so a 4 MiB strip costs 1.1 s
/// and 2.7 s per pair and overruns the pair's 10 s sampling cap. `text`
/// stops at the opt tier for the same reason on the measured rows: ultra
/// costs 0.43 s per pass, where the one-pair-per-copy floor alone samples
/// 6.9 s and the cell cannot settle.
static SHAPES: &[Shape] = &[
    Shape {
        name: "json",
        raw: &JSON_RAW,
        frames: &[
            ("1", &JSON_ZST1),
            ("3", &JSON_ZST3),
            ("9", &JSON_ZST9),
            ("19", &JSON_ZST19),
        ],
        strips: &[
            (1, COPY_SENSITIVE_FLOOR),
            (3, COPY_SENSITIVE_FLOOR),
            (9, COPY_SENSITIVE_FLOOR),
            (13, COPY_SENSITIVE_FLOOR),
        ],
        opt_in: false,
    },
    Shape {
        name: "text",
        raw: &TEXT_RAW,
        frames: &[
            ("1", &TEXT_ZST1),
            ("3", &TEXT_ZST3),
            ("9", &TEXT_ZST9),
            ("19", &TEXT_ZST19),
        ],
        strips: &[
            (1, COPY_SENSITIVE_FLOOR),
            (3, COPY_SENSITIVE_FLOOR),
            (9, COPY_SENSITIVE_FLOOR),
            (13, COPY_SENSITIVE_FLOOR),
            (17, DEEP_STRIP_FLOOR),
        ],
        opt_in: false,
    },
    Shape {
        name: "skewed",
        raw: &SKEWED_RAW,
        frames: &[
            ("1", &SKEWED_ZST1),
            ("3", &SKEWED_ZST3),
            ("9", &SKEWED_ZST9),
            ("19", &SKEWED_ZST19),
        ],
        strips: &[],
        opt_in: false,
    },
    Shape {
        name: "random",
        raw: &RANDOM_RAW,
        frames: &[
            ("1", &RANDOM_ZST1),
            ("3", &RANDOM_ZST3),
            ("9", &RANDOM_ZST9),
        ],
        strips: &[],
        opt_in: false,
    },
    Shape {
        name: "zeros",
        raw: &ZEROS_RAW,
        frames: &[("1", &ZEROS_ZST1), ("3", &ZEROS_ZST3), ("9", &ZEROS_ZST9)],
        strips: &[],
        opt_in: false,
    },
    Shape {
        name: "jsonreal",
        raw: &JSONREAL_RAW,
        frames: &[
            ("1", &JSONREAL_ZST1),
            ("3", &JSONREAL_ZST3),
            ("9", &JSONREAL_ZST9),
        ],
        strips: &[
            (1, COPY_SENSITIVE_FLOOR),
            (3, COPY_SENSITIVE_FLOOR),
            (9, COPY_SENSITIVE_FLOOR),
        ],
        opt_in: true,
    },
    Shape {
        name: "textreal",
        raw: &TEXTREAL_RAW,
        frames: &[
            ("1", &TEXTREAL_ZST1),
            ("3", &TEXTREAL_ZST3),
            ("9", &TEXTREAL_ZST9),
        ],
        strips: &[
            (1, COPY_SENSITIVE_FLOOR),
            (3, COPY_SENSITIVE_FLOOR),
            (9, COPY_SENSITIVE_FLOOR),
        ],
        opt_in: true,
    },
];

/// The shape's payloads as `&'static` statics, looked up by name for the
/// `small` grid, whose cells are not part of the ladder tables.
fn shape_of(name: &str) -> &'static Shape {
    SHAPES
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("unknown bench shape {name}"))
}

fn shape_present(shape: &Shape) -> bool {
    !shape.opt_in || fs::metadata(corpus_path(&format!("{}.raw", shape.name))).is_ok()
}

fn bench_in(group: &str, id: &str, bytes: u64, body: impl FnMut() + 'static) -> BenchSpec {
    bench_fn(id, body)
        .throughput(Throughput::Bytes(bytes))
        .group([group])
}

/// One A/B pair. `floor` is the cell's pair floor (`0` leaves the
/// harness's own stopping rules in charge; see [`COPY_SENSITIVE_FLOOR`]).
fn pair_in<I: 'static>(
    group: &str,
    id: &str,
    bytes: u64,
    floor: usize,
    setup: impl FnOnce() -> I + 'static,
    candidate: impl Fn(&I) + 'static,
    baseline: impl Fn(&I) + 'static,
) -> AbPairSpec {
    let spec = ab_pair(id, setup, candidate, baseline)
        .throughput(Throughput::Bytes(bytes))
        .group([group])
        .with_arm_names("zstdx", "zstd");
    if floor > 0 {
        spec.min_pairs(floor)
    } else {
        spec
    }
}

/// `prefill_window` on the 1 MiB corpus tail, mirroring the `prefill`
/// subcommand: the driver is built once per bench, then each call fills
/// the same window from position 0, so every iteration does identical
/// work.
fn prefill_spec(shape: &'static Shape, level: Level) -> BenchSpec {
    let driver = RefCell::new(None);
    let tag = level.as_i32();
    bench_in(
        "prefill",
        &format!("prefill/{}/l{tag}", shape.name),
        1 << 20,
        move || {
            let raw = &**shape.raw;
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

/// Shared decode input: one shape's frame plus the raw output, both
/// borrowed from the corpus statics, so neither the setup nor a redraw
/// worker copies a payload.
struct DecInput {
    frame: &'static [u8],
    raw: &'static [u8],
}

/// zstdx vs libzstd bulk decode of one corpus frame, both arms reusing
/// their decoder and exact-size output buffer (dec-st bulk semantics).
/// The setup gates both decoders against the raw input once, untimed.
fn dec_pair(
    shape: &'static Shape,
    suffix: &'static str,
    frame: &'static LazyLock<Vec<u8>>,
) -> AbPairSpec {
    let ruz = RefCell::new(None::<(FrameDecoder, Vec<u8>)>);
    let zst = RefCell::new(None::<(zstd::bulk::Decompressor, Vec<u8>)>);
    let id = format!("dec/{}/zst{suffix}", shape.name);
    let name = shape.name;
    pair_in(
        "dec",
        &id,
        corpus_len(&format!("{name}.raw")),
        0,
        move || {
            let frame = &**frame;
            let raw = &**shape.raw;
            let mut gate = Vec::with_capacity(raw.len() + 16);
            FrameDecoder::new()
                .decode_all_to_vec(frame, &mut gate)
                .unwrap();
            assert_eq!(&gate[..], raw, "zstdx decode gate failed for {name}");
            let mut zgate = zstd::bulk::Decompressor::new().unwrap();
            let mut zout = vec![0u8; raw.len()];
            zgate.decompress_to_buffer(frame, &mut zout).unwrap();
            assert_eq!(&zout[..], raw, "zstd decode gate failed for {name}");
            DecInput { frame, raw }
        },
        move |input: &DecInput| {
            let mut cell = ruz.borrow_mut();
            let (dec, out) =
                cell.get_or_insert_with(|| (FrameDecoder::new(), vec![0u8; input.raw.len()]));
            dec.decode_all(input.frame, out).unwrap();
            std::hint::black_box(&out[..]);
        },
        move |input: &DecInput| {
            let mut cell = zst.borrow_mut();
            let (dec, out) = cell.get_or_insert_with(|| {
                let out = vec![0u8; input.raw.len()];
                (zstd::bulk::Decompressor::new().unwrap(), out)
            });
            let n = dec.decompress_to_buffer(input.frame, out).unwrap();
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

/// Shared encode input: a fixed prefix of one shape, borrowed from the
/// corpus statics. The setup roundtrip-gates the zstdx frame once,
/// untimed.
struct EncInput {
    data: &'static [u8],
}

/// zstdx vs libzstd per-call bulk encode at the same numeric level, both
/// arms allocating the frame inside the call (enc-st/small semantics).
fn enc_pair(
    group: &str,
    shape: &'static Shape,
    size: usize,
    level: Level,
    floor: usize,
) -> AbPairSpec {
    let z = level.as_i32();
    let id = format!("{group}/{}/{}/l{z}", shape.name, size_tag(size));
    let name = shape.name;
    pair_in(
        group,
        &id,
        size as u64,
        floor,
        move || {
            let data = &shape.raw[..size];
            let opts = EncoderOptions::new(level).checksum(false);
            let comp = bulk::compress_with(data, &opts).unwrap();
            let mut back = Vec::with_capacity(data.len() + 16);
            FrameDecoder::new()
                .decode_all_to_vec(&comp, &mut back)
                .unwrap();
            assert_eq!(&back[..], data, "zstdx encode gate failed for {name} l{z}");
            EncInput { data }
        },
        move |input: &EncInput| {
            let opts = EncoderOptions::new(level).checksum(false);
            std::hint::black_box(bulk::compress_with(input.data, &opts).unwrap());
        },
        move |input: &EncInput| {
            std::hint::black_box(zstd::bulk::compress(input.data, z).unwrap());
        },
    )
}

fn main() {
    let mut registry = RegistryBuilder::new();
    for shape in ["random", "text", "json"] {
        for level in [1, 3, 9] {
            registry = registry.bench(prefill_spec(shape_of(shape), Level::from_zstd(level)));
        }
    }
    let mut absent: Vec<&str> = Vec::new();
    for shape in SHAPES {
        if !shape_present(shape) {
            absent.push(shape.name);
            continue;
        }
        for (suffix, frame) in shape.frames {
            registry = registry.ab_pair(dec_pair(shape, suffix, frame));
        }
        for (level, floor) in shape.strips {
            registry = registry.ab_pair(enc_pair(
                "enc",
                shape,
                STRIP_SIZE,
                Level::from_zstd(*level),
                *floor,
            ));
        }
    }
    if !absent.is_empty() {
        eprintln!(
            "warning: skipping the cells of {}: bench/corpus/<shape>.raw absent (opt-in through \
             `bash bench/gen_real.sh`), so this run covers the remaining shapes only",
            absent.join(", ")
        );
    }
    for shape in ["json", "text"] {
        for size in [4096, 64 * 1024, 1 << 20] {
            for level in [1, 9] {
                registry = registry.ab_pair(enc_pair(
                    "small",
                    shape_of(shape),
                    size,
                    Level::from_zstd(level),
                    COPY_SENSITIVE_FLOOR,
                ));
            }
        }
    }
    main_with(registry);
}

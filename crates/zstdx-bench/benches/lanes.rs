//! Tourbillon lane timing cells: zstdx-only solo benches for base-vs-candidate
//! lane A/B through `--compare` / `--compare-bin`.
//!
//! Four families, selected by id substring or tags (`--list` prints both):
//! - `bulk`: full-shape single-threaded bulk encode over the 32 MiB corpus and real shapes at the
//!   lane targets and controls.
//! - `stream`: read-pump (`read::Encoder`) and zero-copy owned (`read::OwnedEncoder`) streaming
//!   encode at ST and MT worker counts, open and pledged; also the 64 KiB write-pump cells
//!   (`stream::write::Encoder`, the `prof enc-stream` shape) on the dll payloads.
//! - `field`: the 7-Zip/FFI field write-feed cell: 128 KiB writes, length hint, no pledge,
//!   checksums off, workers 8/16 on dll100/dll400.
//!
//! Every cell is deterministic and borrows its payload from a `LazyLock`
//! static. Setup roundtrip-gates the cell's frame through the decoder once
//! before timing, and carries the byte volume so the report prints throughput.
//! Heavy cells carry the `deep` tag; see `docs/src/dev/bench/tourbillon.md`
//! for their explicit `--max-time` commands.

use std::{
    cell::RefCell,
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use tourbillon::{BenchSpec, RegistryBuilder, Throughput, bench_with_setup, main_with};
use zstdx::{
    EncoderOptions, InputShape, Level,
    decoding::FrameDecoder,
    stream::{
        read::{Encoder as ReadEncoder, OwnedEncoder, OwnedSource},
        write::Encoder as WriteEncoder,
    },
};

/// Pull size of the read-pump and write-pump cells, the `prof` cell shape.
const PULL_SIZE: usize = 64 * 1024;

/// Feeds the field write-feed cell: the 7-Zip/FFI `ZSTD_e_continue` cadence.
const FEED_CHUNK: usize = 128 * 1024;

fn corpus_path(name: &str) -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.push("../../bench/corpus");
    dir.join(name)
}

fn big_path(name: &str) -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.push("../../bench/big");
    dir.join(name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PayloadKind {
    Corpus,
    Big,
}

struct Payload {
    name: &'static str,
    raw: &'static LazyLock<Vec<u8>>,
    kind: PayloadKind,
    opt_in: bool,
}

fn read_payload(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("payload {}: {e}", path.display()))
}

macro_rules! payloads {
    ($($ident:ident = ($dir:ident, $file:literal);)*) => {
        $(
            static $ident: LazyLock<Vec<u8>> =
                LazyLock::new(|| read_payload(&$dir($file)));
        )*
    };
}

payloads! {
    JSON_RAW = (corpus_path, "json.raw");
    TEXT_RAW = (corpus_path, "text.raw");
    JSONREAL_RAW = (corpus_path, "jsonreal.raw");
    TEXTREAL_RAW = (corpus_path, "textreal.raw");
    DLL100_RAW = (big_path, "dll100.raw");
    DLL400_RAW = (big_path, "dll400.raw");
}

static PAYLOADS: &[Payload] = &[
    Payload {
        name: "json",
        raw: &JSON_RAW,
        kind: PayloadKind::Corpus,
        opt_in: false,
    },
    Payload {
        name: "text",
        raw: &TEXT_RAW,
        kind: PayloadKind::Corpus,
        opt_in: false,
    },
    Payload {
        name: "jsonreal",
        raw: &JSONREAL_RAW,
        kind: PayloadKind::Corpus,
        opt_in: true,
    },
    Payload {
        name: "textreal",
        raw: &TEXTREAL_RAW,
        kind: PayloadKind::Corpus,
        opt_in: true,
    },
    Payload {
        name: "dll100",
        raw: &DLL100_RAW,
        kind: PayloadKind::Big,
        opt_in: true,
    },
    Payload {
        name: "dll400",
        raw: &DLL400_RAW,
        kind: PayloadKind::Big,
        opt_in: true,
    },
];

fn payload(name: &str) -> &'static Payload {
    PAYLOADS
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("unknown payload {name}"))
}

fn payload_path(payload: &Payload) -> PathBuf {
    let dir = match payload.kind {
        PayloadKind::Corpus => corpus_path(""),
        PayloadKind::Big => big_path(""),
    };
    dir.join(format!("{}.raw", payload.name))
}

fn payload_present(payload: &Payload) -> bool {
    !payload.opt_in || payload_path(payload).is_file()
}

/// Byte length of a payload file, read from metadata so registration never
/// loads the bytes.
fn payload_len(payload: &Payload) -> u64 {
    fs::metadata(payload_path(payload))
        .unwrap_or_else(|e| panic!("payload {}: {e}", payload.name))
        .len()
}

/// The static raw slice, initialized on first use.
fn raw_slice(payload: &'static Payload) -> &'static [u8] {
    &payload.raw[..]
}

#[derive(Clone, Copy)]
enum Workers {
    St,
    Mt8,
    Mt16,
}

impl Workers {
    const fn count(self) -> u32 {
        match self {
            Self::St => 1,
            Self::Mt8 => 8,
            Self::Mt16 => 16,
        }
    }

    const fn tag(self) -> &'static str {
        match self {
            Self::St => "st",
            Self::Mt8 => "mt8",
            Self::Mt16 => "mt16",
        }
    }
}

#[derive(Clone, Copy)]
enum Pledge {
    Open,
    Pledged,
}

impl Pledge {
    const fn tag(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Pledged => "pledged",
        }
    }

    const fn is_pledged(self) -> bool {
        matches!(self, Self::Pledged)
    }
}

fn push_level_tags(tags: &mut Vec<String>, level: i32) {
    tags.push(format!("l{level}"));
    if level <= 3 {
        tags.push("controls".to_owned());
    }
    if level >= 17 {
        tags.push("opt".to_owned());
        tags.push("deep".to_owned());
    } else if level == 13 {
        tags.push("best".to_owned());
        tags.push("deep".to_owned());
    } else if (6..=9).contains(&level) {
        tags.push("row".to_owned());
    }
}

fn push_shape_tags(tags: &mut Vec<String>, payload: &Payload) {
    tags.push(payload.name.to_owned());
    if matches!(payload.kind, PayloadKind::Big) {
        tags.push("dll".to_owned());
    } else if payload.opt_in {
        tags.push("real".to_owned());
    }
}

fn push_worker_tags(tags: &mut Vec<String>, workers: Workers) {
    match workers {
        Workers::St => tags.push("st".to_owned()),
        Workers::Mt8 => {
            tags.push("mt".to_owned());
            tags.push("w8".to_owned());
        },
        Workers::Mt16 => {
            tags.push("mt".to_owned());
            tags.push("w16".to_owned());
        },
    }
}

fn register<I: 'static>(
    id: &str,
    group: &str,
    tags: Vec<String>,
    bytes: u64,
    setup: impl FnOnce() -> I + 'static,
    routine: impl FnMut(&I) + 'static,
) -> BenchSpec {
    bench_with_setup(id, setup, routine)
        .throughput(Throughput::Bytes(bytes))
        .group([group])
        .tags(tags)
}

fn gate_frame(frame: &[u8], raw: &[u8], label: &str) {
    let mut out = vec![0u8; raw.len()];
    let mut decoder = FrameDecoder::new();
    let n = decoder
        .decode_all(frame, &mut out)
        .unwrap_or_else(|e| panic!("{label}: roundtrip gate failed: {e:?}"));
    assert_eq!(n, raw.len(), "{label}: roundtrip gate length");
    assert_eq!(out, raw, "{label}: roundtrip gate bytes");
}

fn bulk_frame(raw: &[u8], level: Level) -> Vec<u8> {
    zstdx::encoding::compress_slice_opts(raw, level, false)
}

fn bulk_spec(payload: &'static Payload, level: i32) -> BenchSpec {
    let id = format!("bulk/{}/l{level}", payload.name);
    let label = id.clone();
    let level_enum = Level::from_zstd(level);
    let mut tags = vec!["bulk".to_owned(), "st".to_owned(), "full".to_owned()];
    push_shape_tags(&mut tags, payload);
    push_level_tags(&mut tags, level);
    register(
        &id,
        "bulk",
        tags,
        payload_len(payload),
        move || {
            let raw = raw_slice(payload);
            let frame = bulk_frame(raw, level_enum);
            gate_frame(&frame, raw, &label);
            raw
        },
        move |raw: &&'static [u8]| {
            let data = *raw;
            let frame = bulk_frame(data, level_enum);
            std::hint::black_box(&frame);
        },
    )
}

fn stream_options(
    level: Level,
    workers: u32,
    pledge: Pledge,
    len: usize,
    checksum: bool,
) -> EncoderOptions {
    let options = EncoderOptions::new(level)
        .checksum(checksum)
        .workers(workers);
    if pledge.is_pledged() {
        options.pledged_size(Some(len as u64))
    } else {
        options
    }
}

fn read_frame(raw: &'static [u8], level: Level, workers: u32, pledge: Pledge) -> Vec<u8> {
    let options = stream_options(level, workers, pledge, raw.len(), false);
    let mut encoder = ReadEncoder::with_options(raw, options).expect("read stream encoder");
    let mut sink = vec![0u8; PULL_SIZE];
    let mut frame = Vec::new();
    loop {
        let n = encoder.read(&mut sink).expect("read stream");
        if n == 0 {
            break;
        }
        frame.extend_from_slice(&sink[..n]);
    }
    encoder.finish().expect("read stream finish");
    frame
}

fn owned_frame(raw: &'static [u8], level: Level, workers: u32, pledge: Pledge) -> Vec<u8> {
    let options = stream_options(level, workers, pledge, raw.len(), false);
    let mut encoder = OwnedEncoder::with_options(OwnedSource::Static(raw), options)
        .expect("owned stream encoder");
    let mut sink = vec![0u8; PULL_SIZE];
    let mut frame = Vec::new();
    loop {
        let n = encoder.read(&mut sink).expect("owned stream read");
        if n == 0 {
            break;
        }
        frame.extend_from_slice(&sink[..n]);
    }
    encoder.finish().expect("owned stream finish");
    frame
}

fn write_frame(raw: &'static [u8], level: Level, workers: u32, pledge: Pledge) -> Vec<u8> {
    // `prof enc-stream` leaves the checksum at the crate default.
    let options = stream_options(level, workers, pledge, raw.len(), true);
    let mut encoder =
        WriteEncoder::with_options(Vec::new(), options).expect("write stream encoder");
    for chunk in raw.chunks(PULL_SIZE) {
        encoder.write_all(chunk).expect("write stream");
    }
    encoder.finish().expect("write stream finish")
}

fn field_options(level: Level, workers: u32, len: usize) -> EncoderOptions {
    EncoderOptions::new(level)
        .checksum(false)
        .workers(workers)
        .with_input_shape(InputShape::default().with_len(len as u64))
}

fn field_frame(raw: &'static [u8], level: Level, workers: u32) -> Vec<u8> {
    let options = field_options(level, workers, raw.len());
    let mut encoder =
        WriteEncoder::with_options(Vec::new(), options).expect("field stream encoder");
    for chunk in raw.chunks(FEED_CHUNK) {
        encoder.write_all(chunk).expect("field stream");
    }
    encoder.finish().expect("field stream finish")
}

struct ReadPump {
    raw: &'static [u8],
    sink: RefCell<Vec<u8>>,
}

struct OwnedPump {
    raw: &'static [u8],
    source: RefCell<OwnedSource>,
    sink: RefCell<Vec<u8>>,
}

struct WritePump {
    raw: &'static [u8],
    chunk: RefCell<Vec<u8>>,
}

fn stream_tags(
    payload: &Payload,
    level: i32,
    workers: Workers,
    feed: &str,
    pledge: Pledge,
) -> Vec<String> {
    let mut tags = vec!["stream".to_owned(), feed.to_owned()];
    push_shape_tags(&mut tags, payload);
    push_worker_tags(&mut tags, workers);
    tags.push(pledge.tag().to_owned());
    push_level_tags(&mut tags, level);
    tags
}

fn read_spec(payload: &'static Payload, level: i32, workers: Workers, pledge: Pledge) -> BenchSpec {
    let id = format!(
        "stream/read/{}/{}/{}/l{level}",
        workers.tag(),
        pledge.tag(),
        payload.name
    );
    let label = id.clone();
    let level_enum = Level::from_zstd(level);
    let count = workers.count();
    let tags = stream_tags(payload, level, workers, "read", pledge);
    register(
        &id,
        "stream",
        tags,
        payload_len(payload),
        move || {
            let raw = raw_slice(payload);
            let frame = read_frame(raw, level_enum, count, pledge);
            gate_frame(&frame, raw, &label);
            ReadPump {
                raw,
                sink: RefCell::new(vec![0u8; PULL_SIZE]),
            }
        },
        move |pump: &ReadPump| {
            let options = stream_options(level_enum, count, pledge, pump.raw.len(), false);
            let mut encoder =
                ReadEncoder::with_options(pump.raw, options).expect("read stream encoder");
            let mut sink_guard = pump.sink.borrow_mut();
            let sink: &mut [u8] = &mut sink_guard;
            let mut total = 0u64;
            loop {
                let n = encoder.read(sink).expect("read stream");
                if n == 0 {
                    break;
                }
                total += n as u64;
            }
            encoder.finish().expect("read stream finish");
            std::hint::black_box(total);
        },
    )
}

fn owned_spec(
    payload: &'static Payload,
    level: i32,
    workers: Workers,
    pledge: Pledge,
) -> BenchSpec {
    let id = format!(
        "stream/owned/{}/{}/{}/l{level}",
        workers.tag(),
        pledge.tag(),
        payload.name
    );
    let label = id.clone();
    let level_enum = Level::from_zstd(level);
    let count = workers.count();
    let tags = stream_tags(payload, level, workers, "owned", pledge);
    register(
        &id,
        "stream",
        tags,
        payload_len(payload),
        move || {
            let raw = raw_slice(payload);
            let frame = owned_frame(raw, level_enum, count, pledge);
            gate_frame(&frame, raw, &label);
            OwnedPump {
                raw,
                source: RefCell::new(OwnedSource::Static(raw)),
                sink: RefCell::new(vec![0u8; PULL_SIZE]),
            }
        },
        move |pump: &OwnedPump| {
            let options = stream_options(level_enum, count, pledge, pump.raw.len(), false);
            let source = {
                let mut guard = pump.source.borrow_mut();
                std::mem::replace(&mut *guard, OwnedSource::Static(&[]))
            };
            let mut encoder =
                OwnedEncoder::with_options(source, options).expect("owned stream encoder");
            let mut sink_guard = pump.sink.borrow_mut();
            let sink: &mut [u8] = &mut sink_guard;
            let mut total = 0u64;
            loop {
                let n = encoder.read(sink).expect("owned stream read");
                if n == 0 {
                    break;
                }
                total += n as u64;
            }
            let source = encoder.finish().expect("owned stream finish");
            *pump.source.borrow_mut() = source;
            std::hint::black_box(total);
        },
    )
}

fn write_spec(
    payload: &'static Payload,
    level: i32,
    workers: Workers,
    pledge: Pledge,
) -> BenchSpec {
    let id = format!(
        "stream/write/{}/{}/{}/l{level}",
        workers.tag(),
        pledge.tag(),
        payload.name
    );
    let label = id.clone();
    let level_enum = Level::from_zstd(level);
    let count = workers.count();
    let tags = stream_tags(payload, level, workers, "write", pledge);
    register(
        &id,
        "stream",
        tags,
        payload_len(payload),
        move || {
            let raw = raw_slice(payload);
            let frame = write_frame(raw, level_enum, count, pledge);
            gate_frame(&frame, raw, &label);
            WritePump {
                raw,
                chunk: RefCell::new(vec![0u8; PULL_SIZE]),
            }
        },
        move |pump: &WritePump| {
            let options = stream_options(level_enum, count, pledge, pump.raw.len(), true);
            let mut encoder =
                WriteEncoder::with_options(Vec::new(), options).expect("write stream encoder");
            let mut chunk_guard = pump.chunk.borrow_mut();
            let chunk: &mut [u8] = &mut chunk_guard;
            let mut offset = 0usize;
            loop {
                let n = chunk.len().min(pump.raw.len() - offset);
                chunk[..n].copy_from_slice(&pump.raw[offset..offset + n]);
                offset += n;
                encoder.write_all(&chunk[..n]).expect("write stream");
                if offset == pump.raw.len() {
                    break;
                }
            }
            let frame = encoder.finish().expect("write stream finish");
            std::hint::black_box(&frame);
        },
    )
}

fn field_spec(payload: &'static Payload, level: i32, workers: u32) -> BenchSpec {
    let id = format!("field/{}/l{level}/w{workers}", payload.name);
    let label = id.clone();
    let level_enum = Level::from_zstd(level);
    let mut tags = vec![
        "field".to_owned(),
        "stream".to_owned(),
        "write".to_owned(),
        "open".to_owned(),
        "mt".to_owned(),
        format!("w{workers}"),
    ];
    push_shape_tags(&mut tags, payload);
    push_level_tags(&mut tags, level);
    register(
        &id,
        "field",
        tags,
        payload_len(payload),
        move || {
            let raw = raw_slice(payload);
            let frame = field_frame(raw, level_enum, workers);
            gate_frame(&frame, raw, &label);
            raw
        },
        move |raw: &&'static [u8]| {
            let data = *raw;
            let options = field_options(level_enum, workers, data.len());
            let mut encoder =
                WriteEncoder::with_options(Vec::new(), options).expect("field stream encoder");
            for chunk in data.chunks(FEED_CHUNK) {
                encoder.write_all(chunk).expect("field stream");
            }
            let frame = encoder.finish().expect("field stream finish");
            std::hint::black_box(&frame);
        },
    )
}

const BULK_SHAPES: [&str; 4] = ["json", "text", "jsonreal", "textreal"];
const BULK_LEVELS: [i32; 8] = [1, 3, 6, 7, 8, 9, 13, 17];

const STREAM_SHAPES: [&str; 4] = ["json", "text", "jsonreal", "textreal"];
/// Open read-pump ladder: l6 is the row-band cell and the tiers cover the rest.
const STREAM_READ_OPEN_LEVELS: [i32; 7] = [1, 3, 6, 9, 13, 17, 19];
const STREAM_TIER_LEVELS: [i32; 6] = [1, 3, 9, 13, 17, 19];
const STREAM_OWNED_ST_LEVELS: [i32; 3] = [1, 3, 9];

const DLL_SHAPES: [&str; 2] = ["dll100", "dll400"];
const DLL_FIELD_LEVELS: [i32; 3] = [1, 3, 9];
const DLL_FIELD_WORKERS: [u32; 2] = [8, 16];

fn register_bulk(mut builder: RegistryBuilder) -> RegistryBuilder {
    for name in BULK_SHAPES {
        let payload = payload(name);
        if !payload_present(payload) {
            continue;
        }
        for level in BULK_LEVELS {
            builder = builder.bench(bulk_spec(payload, level));
        }
    }
    builder
}

fn register_stream_corpus(mut builder: RegistryBuilder) -> RegistryBuilder {
    for name in STREAM_SHAPES {
        let payload = payload(name);
        if !payload_present(payload) {
            continue;
        }
        for workers in [Workers::St, Workers::Mt8] {
            for level in STREAM_READ_OPEN_LEVELS {
                builder = builder.bench(read_spec(payload, level, workers, Pledge::Open));
            }
            for level in STREAM_TIER_LEVELS {
                builder = builder.bench(read_spec(payload, level, workers, Pledge::Pledged));
            }
            for level in STREAM_OWNED_ST_LEVELS {
                if matches!(workers, Workers::St) {
                    builder = builder.bench(owned_spec(payload, level, workers, Pledge::Open));
                    builder = builder.bench(owned_spec(payload, level, workers, Pledge::Pledged));
                }
            }
            if matches!(workers, Workers::Mt8) {
                for level in STREAM_TIER_LEVELS {
                    builder = builder.bench(owned_spec(payload, level, workers, Pledge::Open));
                    builder = builder.bench(owned_spec(payload, level, workers, Pledge::Pledged));
                }
            }
        }
    }
    builder
}

fn register_dll_stream(mut builder: RegistryBuilder) -> RegistryBuilder {
    for name in DLL_SHAPES {
        let payload = payload(name);
        if !payload_present(payload) {
            continue;
        }
        for workers in [Workers::Mt8, Workers::Mt16] {
            for level in DLL_FIELD_LEVELS {
                builder = builder.bench(read_spec(payload, level, workers, Pledge::Open));
                builder = builder.bench(owned_spec(payload, level, workers, Pledge::Open));
            }
            builder = builder.bench(read_spec(payload, 9, workers, Pledge::Pledged));
            builder = builder.bench(owned_spec(payload, 9, workers, Pledge::Pledged));
            builder = builder.bench(write_spec(payload, 9, workers, Pledge::Open));
            builder = builder.bench(write_spec(payload, 9, workers, Pledge::Pledged));
        }
    }
    builder
}

fn register_field(mut builder: RegistryBuilder) -> RegistryBuilder {
    for name in DLL_SHAPES {
        let payload = payload(name);
        if !payload_present(payload) {
            continue;
        }
        for workers in DLL_FIELD_WORKERS {
            for level in DLL_FIELD_LEVELS {
                builder = builder.bench(field_spec(payload, level, workers));
            }
        }
    }
    builder
}

fn main() {
    let mut absent: Vec<&str> = PAYLOADS
        .iter()
        .filter(|p| p.opt_in && !payload_present(p))
        .map(|p| p.name)
        .collect();
    absent.sort_unstable();
    let mut builder = RegistryBuilder::new();
    builder = register_bulk(builder);
    builder = register_stream_corpus(builder);
    builder = register_dll_stream(builder);
    builder = register_field(builder);
    if !absent.is_empty() {
        eprintln!(
            "warning: skipping cells of {}: bench/corpus/<shape>.raw or bench/big/<shape>.raw \
             absent (opt-in through `bash bench/gen_real.sh` or `bash bench/gen_big.sh`), so this \
             run covers the remaining shapes only",
            absent.join(", ")
        );
    }
    main_with(builder);
}

//! Cross-matrix benchmark: zstdx vs the zstd crate over decode/encode ×
//! bulk/streaming × single-/multi-thread at the corpus shapes.
//!
//! This is the heavyweight tool; narrow it with `--shape`, `--level`,
//! `--workers` and `--mode` instead of running `all` while iterating.
//! `--file` appends payload files outside the corpus to the dec-st
//! (`.zst*` inputs) and enc-st (raw inputs) sections. Every `--file` payload
//! prints an identity line in the header, because those files are generated
//! outside the tree.
//! `--budget-ms` sets the per-side budget (see `common`); every cell is
//! correctness-gated (roundtrip against the raw file) before anything is
//! timed.
//!
//! Sections and verdicts:
//! - `dec-st` interleaves both sides' bulk and streaming decoders over the zst1/zst3/zst9 corpus
//!   variants plus the optional .zst19 trio; the streaming cells loop over the selected pull sizes
//!   (`--pull`, default 64 KiB). The streaming rows carry the real comparison: the zstd crate's
//!   bulk API is a slow per-chunk wrapper.
//! - `dec-mt` scales our parallel decoder (`DecoderOptions::threads`) solo; libzstd exposes no
//!   multithreaded decode, so the zstd column is its single-threaded streaming speed as a reference
//!   line.
//! - `enc-st` pairs the ladder levels with libzstd at the same numeric levels (1/3/9/13/17/19),
//!   checksums off on both sides (our checksum overhead is measured in a dedicated row); sizes and
//!   ratios are printed per cell. `--full-ladder` swaps the axis to every numeric level 1-22 with
//!   both sides at the same number — extremely heavy, a release-gate pass, never daily iteration.
//! - `enc-mt` interleaves both sides at equal worker counts with fresh contexts per call (the zstd
//!   crate has no per-call pool API; a warm reused context is reported once as a reference line).
//!   The default cells are the curated json/text/skewed x fastest/fast/balanced grid; `--mt-grid`
//!   replaces them with the selected shapes (plus raw `--file` payloads) over the `enc-st` level
//!   axis, so every tier and the real axes get a bulk-MT A/B.
//! - `enc-stream` compares the streaming encoders: single-threaded zstdx vs zstd interleaved over
//!   the selected pull sizes (`--pull`, default 64 KiB; the six ladder tiers, or every numeric
//!   level under `--full-ladder`), then multithreaded (`--mt-workers`, default 8) zstdx vs zstd
//!   interleaved at 64 KiB over the ladder tiers, each followed by our bulk mt path over the same
//!   bytes as the ceiling reference. Raw `--file` payloads (e.g. `bench/big/dll100.raw`) join the
//!   ST section. `--no-mt` skips the MT half.
//! - `enc-feed` reproduces the 7-Zip/FFI caller shape on both sides: write-feed streaming with a
//!   srcSizeHint, no pledge, 128 KiB continue writes, workers 8/16 (see `t6_enc_feed`). The payload
//!   set is the mixed corpus cell (json+text+skewed concatenated) plus raw `--file` entries, each
//!   tiled `--repeat` times for field-scale streams.

use std::{
    fs,
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use zstdx::{
    DecoderOptions, EncoderOptions, Level,
    decoding::{FrameDecoder, StreamingDecoder},
};

use crate::{
    common::{Ab, apply_budget, black_box, measure_solo, want},
    corpus::{
        LADDER, LevelName, LevelSel, Shape, assert_roundtrip, corpus_dir, gate_ruz_dec,
        gate_ruz_enc, gate_ruz_mt_dec, gate_zstd_dec, gate_zstd_enc, load, load_raw,
        payload_identity, raw_counterpart, resolve_shapes, want_number, want_tier,
    },
    pool::{DEFAULT_TIMING_WIDTH, run_cells},
};

/// Curated decode set: the informative level/shape combinations (the
/// omitted variants are redundant with their neighbours). The `bool` marks
/// optional entries: absent files are skipped with a note instead of
/// failing (the `.zst19` trio entered `gen_corpus.sh` later, and the
/// real-world axes come from the opt-in `gen_real.sh`, which carries only
/// the .zst1/3/9 variants).
const DEC_FILES: [(&str, Shape, bool); 20] = [
    ("json.zst1", Shape::Json, false),
    ("json.zst3", Shape::Json, false),
    ("json.zst9", Shape::Json, false),
    ("json.zst19", Shape::Json, true),
    ("text.zst1", Shape::Text, false),
    ("text.zst3", Shape::Text, false),
    ("text.zst9", Shape::Text, false),
    ("text.zst19", Shape::Text, true),
    ("skewed.zst1", Shape::Skewed, false),
    ("skewed.zst3", Shape::Skewed, false),
    ("skewed.zst9", Shape::Skewed, false),
    ("skewed.zst19", Shape::Skewed, true),
    ("random.zst3", Shape::Random, false),
    ("zeros.zst3", Shape::Zeros, false),
    ("jsonreal.zst1", Shape::JsonReal, true),
    ("jsonreal.zst3", Shape::JsonReal, true),
    ("jsonreal.zst9", Shape::JsonReal, true),
    ("textreal.zst1", Shape::TextReal, true),
    ("textreal.zst3", Shape::TextReal, true),
    ("textreal.zst9", Shape::TextReal, true),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum MatrixMode {
    All,
    DecSt,
    DecMt,
    EncSt,
    EncMt,
    EncStream,
    /// The 7-Zip/FFI caller shape: write-feed streaming with a srcSizeHint
    /// and no pledge (see `t6_enc_feed`).
    EncFeed,
}

// clap flags arrive as independent bools
#[allow(clippy::struct_excessive_bools)]
#[derive(clap::Args)]
pub struct Args {
    /// Matrix section to run
    #[arg(long, value_enum, default_value_t = MatrixMode::All)]
    pub mode: MatrixMode,
    /// Corpus shapes to include (comma-separated)
    #[arg(long, value_enum, value_delimiter = ',')]
    pub shape: Vec<Shape>,
    /// Encoder levels to include: ladder tiers or numeric 1-22 (a number
    /// off the tier levels requires --full-ladder)
    #[arg(long, value_delimiter = ',', value_parser = clap::value_parser!(LevelSel))]
    pub level: Vec<LevelSel>,
    /// Worker counts for the scaling sweeps
    #[arg(long, value_delimiter = ',')]
    pub workers: Vec<u32>,
    /// Fixed worker count for the mt and streaming-mt sections
    #[arg(long, default_value_t = 8)]
    pub mt_workers: u32,
    /// enc-st and the enc-stream ST section over every numeric level 1-22,
    /// both sides at the same number; extremely heavy (release-gate only,
    /// never for daily iteration). Also sets the `--mt-grid` enc-mt grid to
    /// the numeric axis
    #[arg(long)]
    pub full_ladder: bool,
    /// Skip the enc-stream MT section: its cells and their bulk-mt ceiling
    /// lines. The daily enc-stream section already covers the MT tiers, so
    /// a full-ladder streaming pass measures the ST cells alone
    #[arg(long)]
    pub no_mt: bool,
    /// Tile each enc-feed payload N times (default 1): field-scale streams
    /// (hundreds of MB) are what the growing-grid ramp and the reserve
    /// behavior respond to, and a tiled payload carries no new match
    /// structure once a tile exceeds the 64 MiB full-band window.
    #[arg(long, default_value_t = 1)]
    pub repeat: usize,
    /// Extra payload files outside the corpus (repeatable): a `.zst*` file
    /// adds dec-st cells (verified against the raw counterpart found next
    /// to it), any other file adds raw-input cells to enc-st and enc-stream.
    /// See `bench/gen_big.sh` for the 100 MB+ recipe.
    #[arg(long)]
    pub file: Vec<PathBuf>,
    /// Pull sizes for the streaming sections, comma-separated (bytes, with
    /// optional k/m suffix): dec-st's streaming cells and enc-stream's ST
    /// cells loop over these; the default is the historical 64 KiB.
    #[arg(long, value_delimiter = ',', value_parser = parse_pull, default_value = "64k")]
    pub pull: Vec<usize>,
    /// Drive the enc-stream MT section's zstdx side through the owned
    /// in-memory source entry (`read::OwnedEncoder`, the zero-copy feed)
    /// instead of the Read pump. Frames must stay identical to the read
    /// cells (the section self-gates the parity), so the wall delta is
    /// the feed's own. The ST section keeps its pull-size loop.
    #[arg(long, conflicts_with = "nt_read")]
    pub owned: bool,
    /// Drive the enc-stream MT section's zstdx side through the NT-store
    /// source reader (`read::NtSource`) instead of the plain slice: the
    /// multithreaded pump's 1 MiB pulls copy through non-temporal stores
    /// (the feed-copy kernel), opt-in API surface the plain Read path
    /// cannot reach. Frames stay identical to the read cells (the section
    /// self-gates the parity), so the wall delta is the kernel's own.
    #[arg(long)]
    pub nt_read: bool,
    /// Skip frame checksum verification on the dec-mt cells
    /// (`DecoderOptions::verify_checksum(false)`), for measuring the
    /// verification's wall share
    #[arg(long)]
    pub no_verify: bool,
    /// Per-side measurement budget in milliseconds
    #[arg(long)]
    pub budget_ms: Option<f64>,
    /// Replace the enc-mt fixed part's curated json/text/skewed x
    /// fastest/fast/balanced cells with every selected shape (default: the
    /// five corpus shapes) plus raw `--file` payloads, over the enc-st
    /// level axis. The default nine-cell coverage stays unchanged
    #[arg(long)]
    pub mt_grid: bool,
    /// Maximum cells running at once in the enc-st and enc-stream ST
    /// sections, bounded by a built-in memory budget over the payload
    /// size; 0 = one per logical core, 1 = serial. The default 2 held
    /// enc-st json within 5 percent of serial x but moved enc-stream cells
    /// by up to 0.4 in x, so enc-stream verdicts pass 1. dec-st and the mt
    /// sections never parallelize.
    #[arg(long, default_value_t = DEFAULT_TIMING_WIDTH)]
    pub parallel: usize,
}

/// `--pull` entry: bytes with an optional k/m suffix (64k, 1m, 262144).
fn parse_pull(s: &str) -> Result<usize, String> {
    let (digits, mult) = match s.as_bytes().last() {
        Some(b'k' | b'K') => (&s[..s.len() - 1], 1024usize),
        Some(b'm' | b'M') => (&s[..s.len() - 1], 1024 * 1024),
        _ => (s, 1),
    };
    digits
        .parse::<usize>()
        .map(|n| n * mult)
        .map_err(|_| format!("invalid pull size `{s}`: expected bytes with optional k/m suffix"))
}

/// Report name padded past `AbReport::print`'s name column so the numeric
/// columns line up despite the longer mode-prefixed names.
fn pad(name: &str) -> String {
    format!("{name:<24}")
}

fn shapes_selected(args: &Args) -> Vec<Shape> {
    resolve_shapes(&args.shape)
}

/// One level cell of an encode section: row tag, our level, libzstd level.
type LevelCell = (String, Level, i32);

/// The tier axis (default): a section's ladder subset filtered by `--level`.
fn ladder_axis(args: &Args, of: &[LevelName]) -> Vec<LevelCell> {
    of.iter()
        .filter(|&&l| want_tier(&args.level, l))
        .map(|l| {
            let (ours, z) = l.pair();
            (l.tag().to_owned(), ours, z)
        })
        .collect()
}

/// The numeric axis (`--full-ladder`): every level 1-22, both sides at the
/// same number, filtered by `--level` (tier names select their own number).
fn numeric_axis(args: &Args) -> Vec<LevelCell> {
    (Level::Fastest.as_i32()..=Level::MAX.as_i32())
        .filter(|n| want_number(&args.level, *n))
        .map(|n| (format!("l{n}"), Level::from_zstd(n), n))
        .collect()
}

/// The enc-st and enc-stream ST level axes: numeric 1-22 with
/// `--full-ladder`, the tier ladder otherwise. The mt sections and the
/// enc-stream MT section keep the tier ladder.
fn enc_axis(args: &Args) -> Vec<LevelCell> {
    if args.full_ladder {
        numeric_axis(args)
    } else {
        ladder_axis(args, &LADDER)
    }
}

/// A numeric `--level` that misses every tier would silently select nothing
/// on the tier axis; point at `--full-ladder` instead.
fn validate_levels(args: &Args) {
    if args.full_ladder {
        return;
    }
    let tiers = LADDER
        .iter()
        .map(|t| t.pair().0.as_i32().to_string())
        .collect::<Vec<_>>()
        .join("/");
    for sel in &args.level {
        assert!(
            sel.tier().is_some(),
            "--level {}: no ladder tier sits at this number (tiers: {tiers}); pass --full-ladder \
             for the numeric 1-22 axis",
            sel.numeric().as_i32()
        );
    }
}

/// `--file` payloads only run in the dec-st (`.zst*`), enc-st, enc-stream
/// and enc-feed (raw) sections; enc-mt takes raw payloads under `--mt-grid`.
/// Catch mismatches before any measurement starts.
fn validate_files(args: &Args) {
    if args.file.is_empty() {
        return;
    }
    for p in &args.file {
        assert!(p.is_file(), "--file {}: not a file", p.display());
        let dec_section = matches!(args.mode, MatrixMode::All | MatrixMode::DecSt);
        if is_zst_payload(p) {
            assert!(
                dec_section,
                "--file {}: .zst payloads run in --mode dec-st",
                p.display()
            );
        } else {
            assert!(
                raw_file_section(args.mode, args.mt_grid),
                "--file {}: raw payloads run in --mode enc-st/enc-stream/enc-feed, or enc-mt with \
                 --mt-grid",
                p.display()
            );
        }
    }
}

/// Whether a raw `--file` payload has a section to join.
const fn raw_file_section(mode: MatrixMode, mt_grid: bool) -> bool {
    matches!(
        mode,
        MatrixMode::All | MatrixMode::EncSt | MatrixMode::EncStream | MatrixMode::EncFeed
    ) || (mt_grid && matches!(mode, MatrixMode::All | MatrixMode::EncMt))
}

// ---------- decode, single-thread, bulk vs streaming ----------

/// Report-name tag for a streaming pull size; the historical 64 KiB stays
/// unsuffixed so default runs keep their documented cell names.
fn pull_tag(pull: usize) -> String {
    if pull >= 1024 * 1024 && pull.is_multiple_of(1024 * 1024) {
        format!("{}m", pull / (1024 * 1024))
    } else if pull >= 1024 && pull.is_multiple_of(1024) {
        format!("{}k", pull / 1024)
    } else {
        pull.to_string()
    }
}

fn stream_cell_name(cell: &str, pull: usize) -> String {
    if pull == 64 * 1024 {
        cell.to_owned()
    } else {
        format!("{cell}.{}", pull_tag(pull))
    }
}

/// Bulk + streaming decode A/B cells for one frame, verified against `raw`.
/// The streaming cells loop over the selected pull sizes. Output is
/// buffered so the cell can run on the pool.
fn dec_st_cells(ab: &Ab, args: &Args, comp: &[u8], raw: &[u8], name: &str) -> Vec<String> {
    let bytes = raw.len() as u64;
    gate_ruz_dec(comp, raw, name);
    gate_zstd_dec(comp, raw, name);
    let mut lines = Vec::new();

    // Bulk / slice path. Both sides reuse their decoder and output buffer:
    // the reference's `zstd::bulk::decompress` allocates a fresh output per
    // call, and its page faults read as reference-side decode time (the
    // measurement is in bench/dec-gap).
    let mut fr = FrameDecoder::new();
    let mut out = vec![0u8; raw.len()];
    let mut zdec = zstd::bulk::Decompressor::new().unwrap();
    let mut zout = vec![0u8; raw.len()];
    lines.push(
        ab.measure(
            || {
                fr.decode_all(comp, &mut out).unwrap();
                black_box(&out);
            },
            || {
                let n = zdec.decompress_to_buffer(comp, &mut zout).unwrap();
                black_box(n);
            },
        )
        .line(&pad(&format!("{name}.bulk")), bytes),
    );

    // streaming path, one cell per pull size
    for &pull in &args.pull {
        lines.push(
            ab.measure(
                || {
                    let mut dec = StreamingDecoder::new(comp).unwrap();
                    let mut sink = vec![0u8; pull];
                    let mut total = 0usize;
                    loop {
                        let n = dec.read(&mut sink).unwrap();
                        if n == 0 {
                            break;
                        }
                        total += n;
                    }
                    assert_eq!(total, raw.len());
                },
                || {
                    let mut dec = zstd::stream::read::Decoder::new(comp).unwrap();
                    let mut sink = vec![0u8; pull];
                    let mut total = 0usize;
                    loop {
                        let n = dec.read(&mut sink).unwrap();
                        if n == 0 {
                            break;
                        }
                        total += n;
                    }
                    assert_eq!(total, raw.len());
                },
            )
            .line(
                &pad(&stream_cell_name(&format!("{name}.stream"), pull)),
                bytes,
            ),
        );
    }
    lines
}

/// A `--file` payload is a decode input when its extension starts with
/// `zst`, raw encode input otherwise.
fn is_zst_payload(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n.rsplit_once('.')
            .is_some_and(|(_, ext)| ext.starts_with("zst"))
    })
}

fn t1_dec_st(ab: &Ab, args: &Args) {
    println!("== T1 decode ST (interleaved A/B; MiB/s of raw; xslow = ruz_time/zstd_time) ==");
    // Decode cells are bandwidth-bound and the bulk pair is asymmetric
    // (our slice path streams memory, libzstd's wrapper is CPU-bound), so
    // sharing the machine inflates the bulk x - text.zst3.bulk read +7
    // percent at width 3 on 2026-11-01 - and the section is cheap. The
    // jobs flow through run_cells at width 1, plain serial execution.
    let mut jobs: Vec<(String, PathBuf)> = Vec::new();
    let selected = shapes_selected(args);
    for &(f, shape, optional) in &DEC_FILES {
        if !selected.contains(&shape) {
            continue;
        }
        if optional && !corpus_dir().join(f).exists() {
            println!(
                "-- {f}: absent (regenerate with bench/gen_corpus.sh or bench/gen_real.sh), \
                 skipped"
            );
            continue;
        }
        jobs.push((f.to_owned(), corpus_dir().join(f)));
    }
    for path in args.file.iter().filter(|p| is_zst_payload(p)) {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap()
            .to_owned();
        jobs.push((name, path.clone()));
    }
    let cells: Vec<(String, usize, _)> = jobs
        .into_iter()
        .map(|(name, path)| {
            let raw_path = raw_counterpart(&path).unwrap_or_else(|| {
                panic!(
                    "--file {}: no raw counterpart next to it (stem or <stem>.raw)",
                    path.display()
                )
            });
            let raw_len = fs::metadata(&raw_path).unwrap().len() as usize;
            let ab = *ab;
            (name.clone(), raw_len, move || {
                let comp = fs::read(&path).unwrap();
                let raw = fs::read(&raw_path).unwrap();
                dec_st_cells(&ab, args, &comp, &raw, &name)
            })
        })
        .collect();
    for lines in run_cells(cells, 1) {
        for line in lines {
            println!("{line}");
        }
    }
}

// ---------- decode, our MT scaling (zstd has no MT decode API) ----------

fn t2_dec_mt(args: &Args) {
    println!("== T2 decode MT scaling (solo; MiB/s; zstd has no MT decode counterpart) ==");
    let workers: Vec<u32> = [2u32, 4, 8, 16]
        .into_iter()
        .filter(|w| want(&args.workers, w))
        .collect();
    for (f, shape, optional) in [
        ("json.zst3", Shape::Json, false),
        ("text.zst3", Shape::Text, false),
        ("skewed.zst9", Shape::Skewed, false),
        ("random.zst3", Shape::Random, false),
        ("jsonreal.zst3", Shape::JsonReal, true),
        ("textreal.zst3", Shape::TextReal, true),
    ] {
        if !shapes_selected(args).contains(&shape) {
            continue;
        }
        if optional && !corpus_dir().join(f).exists() {
            println!("-- {f}: absent (regenerate with bench/gen_real.sh), skipped");
            continue;
        }
        let (comp, raw) = load(f);
        let bytes = raw.len() as u64;
        gate_ruz_dec(&comp, &raw, f);
        gate_ruz_mt_dec(&comp, &raw, 4, f);
        gate_zstd_dec(&comp, &raw, f);

        let mut fr = FrameDecoder::new();
        let mut out = vec![0u8; raw.len()];
        let st = measure_solo(|| {
            fr.decode_all(&comp, &mut out).unwrap();
            black_box(&out);
        });
        println!(
            "{:<24}{:>8.0}  (ours ST bulk)",
            format!("{f}.st1"),
            st.mibs(bytes)
        );

        let zref = measure_solo(|| {
            let mut dec = zstd::stream::read::Decoder::new(&comp[..]).unwrap();
            let mut sink = vec![0u8; 64 * 1024];
            loop {
                if dec.read(&mut sink).unwrap() == 0 {
                    break;
                }
            }
        });
        println!(
            "{:<24}{:>8.0}  (zstd ST stream reference)",
            format!("{f}.zstdref"),
            zref.mibs(bytes)
        );
        let zref_mibs = zref.mibs(bytes);

        for threads in &workers {
            let mut out = vec![0u8; raw.len()];
            let options = DecoderOptions::new()
                .threads(*threads)
                .verify_checksum(!args.no_verify);
            let stats = measure_solo(|| {
                zstdx::bulk::decompress_to_buffer_with(&comp, &mut out, &options).unwrap();
                black_box(&out);
            });
            let tag = if args.no_verify {
                format!("{f}.mt{threads}.noverify")
            } else {
                format!("{f}.mt{threads}")
            };
            println!(
                "{:<24}{:>8.0}  ({:4.2}x ours ST, {:4.2}x zstd stream ST)",
                tag,
                stats.mibs(bytes),
                st.median / stats.median,
                stats.mibs(bytes) / zref_mibs,
            );
        }
    }
}

// ---------- encode, single-thread bulk, ladder vs zstd levels ----------

/// One encode cell: sizes + interleaved A/B, tagged `<stem>.<tag>`.
///
/// The timed rounds produce deterministic frames, so the last round's frame
/// doubles as the gate frame: it is roundtripped through both decoders
/// after the measurement instead of spending a separate gate encoding per
/// side, which on the deep tiers cost a full round pair per cell. A broken
/// encoder now fails the cell after its timing instead of before.
fn enc_st_cell(ab: &Ab, raw: &[u8], stem: &str, tag: &str, level: Level, z: i32) -> Vec<String> {
    let bytes = raw.len() as u64;
    let label = format!("{stem}.{tag}");
    let mut ruz_frame = Vec::new();
    let mut z_frame = Vec::new();
    let report = ab.measure(
        || {
            ruz_frame = black_box(compress_with_ok(
                raw,
                &EncoderOptions::new(level).checksum(false),
            ));
        },
        || {
            z_frame = black_box(zstd::bulk::compress(raw, z).unwrap());
        },
    );
    assert_roundtrip(&ruz_frame, raw, &label);
    assert_roundtrip(&z_frame, raw, &label);
    vec![
        format!(
            "sizes {label}  ruz {:>9} (r {:7.2})   zstd {:>9} (r {:7.2})",
            ruz_frame.len(),
            raw.len() as f64 / ruz_frame.len() as f64,
            z_frame.len(),
            raw.len() as f64 / z_frame.len() as f64,
        ),
        report.line(&pad(&label), bytes),
    ]
}

fn t3_enc_st(ab: &Ab, args: &Args) {
    println!("== T3 encode ST bulk, checksums off (interleaved A/B; MiB/s of raw) ==");
    // payloads first, then the level cells of one payload share its bytes
    let mut payloads: Vec<(String, Arc<Vec<u8>>)> = shapes_selected(args)
        .into_iter()
        .map(|s| (s.raw_name().to_owned(), Arc::new(load_raw(s))))
        .collect();
    for path in args.file.iter().filter(|p| !is_zst_payload(p)) {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_owned();
        payloads.push((stem, Arc::new(fs::read(path).unwrap())));
    }
    for (stem, raw) in &payloads {
        let cells: Vec<(String, usize, _)> = enc_axis(args)
            .into_iter()
            .map(|(tag, level, z)| {
                let raw = Arc::clone(raw);
                let stem = stem.clone();
                let ab = *ab;
                (format!("{stem}.{tag}"), raw.len(), move || {
                    enc_st_cell(&ab, &raw, &stem, &tag, level, z)
                })
            })
            .collect();
        for lines in run_cells(cells, args.parallel) {
            for line in lines {
                println!("{line}");
            }
        }
    }

    if !want_tier(&args.level, LevelName::Fast) {
        return;
    }
    // checksum overhead on our side (A = off, B = on; ratio < 1 means on is slower)
    println!("-- checksum overhead (ours; A/B = off/on time ratio) --");
    for shape in shapes_selected(args) {
        if !matches!(shape, Shape::Json | Shape::Text) {
            continue;
        }
        let raw = load_raw(shape);
        let bytes = raw.len() as u64;
        ab.measure(
            || {
                black_box(compress_with_ok(
                    &raw,
                    &EncoderOptions::new(Level::Fast).checksum(false),
                ));
            },
            || {
                black_box(compress_with_ok(
                    &raw,
                    &EncoderOptions::new(Level::Fast).checksum(true),
                ));
            },
        )
        .print(
            &pad(&format!("{}.fast.cksum-on/off", shape.raw_name())),
            bytes,
        );
    }
}

// ---------- encode, MT bulk ----------

fn compress_with_ok(raw: &[u8], options: &EncoderOptions) -> Vec<u8> {
    zstdx::bulk::compress_with(raw, options).unwrap()
}

fn zstd_mt_comp(raw: &[u8], z: i32, workers: u32) -> Vec<u8> {
    // fresh context per call: symmetric with zstdx's per-call worker pool
    let mut c = zstd::bulk::Compressor::new(z).unwrap();
    c.set_parameter(zstd::zstd_safe::CParameter::NbWorkers(workers))
        .unwrap();
    c.compress(raw).unwrap()
}

/// One bulk-MT A/B cell at a fixed worker count, tagged `<stem>.<tag>.mt<n>`:
/// the deterministic size line, then the interleaved report.
fn enc_mt_cell(
    ab: &Ab,
    raw: &[u8],
    stem: &str,
    tag: &str,
    level: Level,
    z: i32,
    mt: u32,
) -> Vec<String> {
    let bytes = raw.len() as u64;
    let a = compress_with_ok(raw, &EncoderOptions::new(level).checksum(false).workers(mt));
    let b = zstd_mt_comp(raw, z, mt);
    assert_roundtrip(&a, raw, tag);
    assert_roundtrip(&b, raw, tag);
    vec![
        format!(
            "sizes {stem}.{tag}.mt{mt} ruz {:>9} (r {:7.2})   zstd-mt {:>9} (r {:7.2})",
            a.len(),
            raw.len() as f64 / a.len() as f64,
            b.len(),
            raw.len() as f64 / b.len() as f64,
        ),
        ab.measure(
            || {
                black_box(compress_with_ok(
                    raw,
                    &EncoderOptions::new(level).checksum(false).workers(mt),
                ));
            },
            || {
                black_box(zstd_mt_comp(raw, z, mt));
            },
        )
        .line(&pad(&format!("{stem}.{tag}.mt{mt}")), bytes),
    ]
}

/// The `--mt-grid` payload set: every selected shape plus raw `--file`
/// entries, the same payloads the enc-st section walks.
fn enc_mt_payloads(args: &Args) -> Vec<(String, Arc<Vec<u8>>)> {
    let mut payloads: Vec<(String, Arc<Vec<u8>>)> = shapes_selected(args)
        .into_iter()
        .map(|s| (s.raw_name().to_owned(), Arc::new(load_raw(s))))
        .collect();
    for path in args.file.iter().filter(|p| !is_zst_payload(p)) {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_owned();
        payloads.push((stem, Arc::new(fs::read(path).unwrap())));
    }
    payloads
}

fn t4_enc_mt(ab: &Ab, args: &Args) {
    println!("== T4 encode MT bulk, checksums off (interleaved A/B at equal worker counts) ==");
    if args.mt_grid {
        println!("-- full grid over the enc-st level axis (--mt-grid) --");
    }
    let sweep: Vec<u32> = [2u32, 4, 8, 16, 32]
        .into_iter()
        .filter(|w| want(&args.workers, w))
        .collect();
    let mt = args.mt_workers;

    // worker scaling on the two CPU-bound shapes
    for shape in [Shape::Json, Shape::Text] {
        if !want(&args.shape, &shape) {
            continue;
        }
        let raw = load_raw(shape);
        let bytes = raw.len() as u64;
        let rc = gate_ruz_enc(&raw, Level::Fast, "mt");
        let zc = gate_zstd_enc(&raw, 3, "mt");
        println!(
            "sizes {}.fast-mt   ruz {:>9} (r {:7.2})   zstd(st) {:>9} (r {:7.2})",
            shape.raw_name(),
            rc.len(),
            raw.len() as f64 / rc.len() as f64,
            zc.len(),
            raw.len() as f64 / zc.len() as f64,
        );
        for w in &sweep {
            let a = compress_with_ok(
                &raw,
                &EncoderOptions::new(Level::Fast).checksum(false).workers(*w),
            );
            let b = zstd_mt_comp(&raw, 3, *w);
            assert_roundtrip(&a, &raw, "ruz-mt");
            assert_roundtrip(&b, &raw, "zstd-mt");
            println!(
                "sizes {}.fast-mt{w:<2} ruz {:>9} (r {:7.2})   zstd-mt {:>9} (r {:7.2})",
                shape.raw_name(),
                a.len(),
                raw.len() as f64 / a.len() as f64,
                b.len(),
                raw.len() as f64 / b.len() as f64,
            );
            ab.measure(
                || {
                    black_box(compress_with_ok(
                        &raw,
                        &EncoderOptions::new(Level::Fast).checksum(false).workers(*w),
                    ));
                },
                || {
                    black_box(zstd_mt_comp(&raw, 3, *w));
                },
            )
            .print(&pad(&format!("{}.fast.mt{w}", shape.raw_name())), bytes);
        }
    }

    if args.mt_grid {
        // every selected payload over the enc-st level axis at one worker count
        let axis = enc_axis(args);
        assert!(!axis.is_empty(), "--level selected no grid row");
        for (stem, raw) in &enc_mt_payloads(args) {
            for (tag, level, z) in &axis {
                for line in enc_mt_cell(ab, raw, stem, tag, *level, *z, mt) {
                    println!("{line}");
                }
            }
        }
    } else {
        // fixed worker count across the curated shape and tier subset
        for shape in [Shape::Json, Shape::Text, Shape::Skewed] {
            if !want(&args.shape, &shape) {
                continue;
            }
            let raw = load_raw(shape);
            for (label, level, z) in ladder_axis(args, &LADDER[..3]) {
                for line in enc_mt_cell(ab, &raw, shape.raw_name(), &label, level, z, mt) {
                    println!("{line}");
                }
            }
        }
    }

    // reference: libzstd keeps its worker pool inside a reused context
    println!(
        "-- zstd warm-pool reference (context reused across rounds; zstdx has no such API) --"
    );
    let raw = load_raw(Shape::Json);
    let bytes = raw.len() as u64;
    let mut warm = zstd::bulk::Compressor::new(3).unwrap();
    warm.set_parameter(zstd::zstd_safe::CParameter::NbWorkers(16))
        .unwrap();
    let stats = measure_solo(|| {
        black_box(warm.compress(&raw).unwrap());
    });
    println!(
        "{:<24}{:>8.0}  (zstd json.fast mt16 warm)",
        "ref",
        stats.mibs(bytes)
    );
}

// ---------- encode, streaming ----------

/// Streaming payloads: the two corpus shapes plus any raw `--file` entries
/// (e.g. `bench/big/dll100.raw`). Raw files join the ST section only. The
/// bytes are shared between the ST cells and the serial MT section.
fn t5_payloads(args: &Args) -> Vec<(String, Arc<Vec<u8>>)> {
    // the curated json/text pair, plus any explicitly selected shape so
    // the real-world opt-ins can join the streaming section by name
    let mut wanted: Vec<Shape> = vec![Shape::Json, Shape::Text];
    for s in &args.shape {
        if !wanted.contains(s) {
            wanted.push(*s);
        }
    }
    let mut v: Vec<(String, Arc<Vec<u8>>)> = wanted
        .into_iter()
        .map(|s| (s.raw_name().to_owned(), Arc::new(load_raw(s))))
        .collect();
    for path in args.file.iter().filter(|p| !is_zst_payload(p)) {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap();
        v.push((stem.to_owned(), Arc::new(fs::read(path).unwrap())));
    }
    v
}

fn pull_list(args: &Args) -> String {
    if args.pull == [64 * 1024] {
        "64 KiB pulls".to_owned()
    } else {
        format!(
            "pulls {}",
            args.pull
                .iter()
                .map(|&p| pull_tag(p))
                .collect::<Vec<_>>()
                .join("/")
        )
    }
}

/// One streaming ST cell: the pull-size loop over one payload/level pair.
/// The frames are deterministic and pull-size independent, so the last
/// round's accumulated frame doubles as the gate frame: it is roundtripped
/// after the measurement instead of spending a separate gate encoding per
/// side.
fn enc_stream_st_cell(
    ab: &Ab,
    raw: &[u8],
    name: &str,
    label: &str,
    level: Level,
    z: i32,
    pulls: &[usize],
) -> Vec<String> {
    let bytes = raw.len() as u64;
    let mut comp = Vec::new();
    let mut zcomp = Vec::new();
    let mut lines = Vec::new();
    // one cell per pull size
    for (i, &pull) in pulls.iter().enumerate() {
        let report = ab.measure(
            || {
                comp.clear();
                let mut enc = zstdx::stream::read::Encoder::with_options(
                    raw,
                    EncoderOptions::new(level).checksum(false),
                )
                .unwrap();
                let mut sink = vec![0u8; pull];
                loop {
                    let n = enc.read(&mut sink).unwrap();
                    if n == 0 {
                        break;
                    }
                    comp.extend_from_slice(&sink[..n]);
                }
                enc.finish().unwrap();
            },
            || {
                zcomp.clear();
                let mut enc = zstd::stream::read::Encoder::new(raw, z).unwrap();
                let mut sink = vec![0u8; pull];
                loop {
                    let n = enc.read(&mut sink).unwrap();
                    if n == 0 {
                        break;
                    }
                    zcomp.extend_from_slice(&sink[..n]);
                }
                enc.finish();
            },
        );
        assert_roundtrip(&comp, raw, label);
        assert_roundtrip(&zcomp, raw, label);
        if i == 0 {
            lines.push(format!(
                "sizes {name}.{label}.stream  ruz {}   zstd {}",
                comp.len(),
                zcomp.len()
            ));
        }
        lines.push(report.line(
            &pad(&stream_cell_name(&format!("{name}.{label}.stream"), pull)),
            bytes,
        ));
    }
    lines
}

fn t5_enc_stream(ab: &Ab, args: &Args) {
    println!(
        "== T5 encode streaming ST, checksums off (interleaved A/B; {}) ==",
        pull_list(args)
    );
    let payloads = t5_payloads(args);
    let cells: Vec<(String, usize, _)> = payloads
        .iter()
        .flat_map(|(name, raw)| {
            enc_axis(args).into_iter().map(move |(label, level, z)| {
                let name = name.clone();
                let raw = Arc::clone(raw);
                let ab = *ab;
                let pulls = args.pull.clone();
                (format!("{name}.{label}.stream"), raw.len(), move || {
                    enc_stream_st_cell(&ab, &raw, &name, &label, level, z, &pulls)
                })
            })
        })
        .collect();
    for lines in run_cells(cells, args.parallel) {
        for line in lines {
            println!("{line}");
        }
    }

    // multithreaded streaming, both sides (always the default 64 KiB pull;
    // --pull applies to the ST section)
    if args.no_mt {
        return;
    }
    let mt = args.mt_workers;
    println!("== T5b encode streaming MT({mt}), checksums off (interleaved A/B; 64 KiB pulls) ==");
    for (name, raw) in &payloads {
        let bytes = raw.len() as u64;
        for (label, level, z) in ladder_axis(args, &[
            LevelName::Fastest,
            LevelName::Fast,
            LevelName::Balanced,
            LevelName::Best,
            // The deep tiers: per-job fixed costs (strip tree-fill, ultra's
            // seed parse) are exactly what these cells expose — very slow on
            // json (seconds per iteration), so narrow with --level/--shape.
            LevelName::Opt,
            LevelName::Ultra,
        ]) {
            // Same gate reuse as the ST cells: the last round's frames are
            // deterministic, so they are roundtripped after the measurement.
            let mut comp = Vec::new();
            let mut zcomp = Vec::new();
            // The owned entry's and the NT reader's frames must equal
            // the read pump's, so either switch self-gates: the reference
            // frame comes from one untimed read-path encode and the
            // measured frame is compared against it after the rounds.
            let read_frame = if args.owned || args.nt_read {
                let mut frame = Vec::new();
                let mut enc = zstdx::stream::read::Encoder::with_options(
                    &raw[..],
                    EncoderOptions::new(level).checksum(false).workers(mt),
                )
                .unwrap();
                let mut sink = vec![0u8; 64 * 1024];
                loop {
                    let n = enc.read(&mut sink).unwrap();
                    if n == 0 {
                        break;
                    }
                    frame.extend_from_slice(&sink[..n]);
                }
                enc.finish().unwrap();
                Some(frame)
            } else {
                None
            };
            // Moved in and out of the encoder every round (finish reclaims
            // it), so no copy rides the timed loop.
            let mut owned_src = zstdx::stream::read::OwnedSource::from(raw.to_vec());
            let report = ab.measure(
                || {
                    comp.clear();
                    if args.owned {
                        let mut enc = zstdx::stream::read::OwnedEncoder::with_options(
                            std::mem::replace(
                                &mut owned_src,
                                zstdx::stream::read::OwnedSource::Static(&[]),
                            ),
                            EncoderOptions::new(level).checksum(false).workers(mt),
                        )
                        .unwrap();
                        let mut sink = vec![0u8; 64 * 1024];
                        loop {
                            let n = enc.read(&mut sink).unwrap();
                            if n == 0 {
                                break;
                            }
                            comp.extend_from_slice(&sink[..n]);
                        }
                        owned_src = enc.finish().unwrap();
                    } else if args.nt_read {
                        let mut enc = zstdx::stream::read::Encoder::with_options(
                            zstdx::stream::read::NtSource::new(&raw[..]),
                            EncoderOptions::new(level).checksum(false).workers(mt),
                        )
                        .unwrap();
                        let mut sink = vec![0u8; 64 * 1024];
                        loop {
                            let n = enc.read(&mut sink).unwrap();
                            if n == 0 {
                                break;
                            }
                            comp.extend_from_slice(&sink[..n]);
                        }
                        enc.finish().unwrap();
                    } else {
                        let mut enc = zstdx::stream::read::Encoder::with_options(
                            &raw[..],
                            EncoderOptions::new(level).checksum(false).workers(mt),
                        )
                        .unwrap();
                        let mut sink = vec![0u8; 64 * 1024];
                        loop {
                            let n = enc.read(&mut sink).unwrap();
                            if n == 0 {
                                break;
                            }
                            comp.extend_from_slice(&sink[..n]);
                        }
                        enc.finish().unwrap();
                    }
                },
                || {
                    zcomp.clear();
                    let mut enc = zstd::stream::read::Encoder::new(&raw[..], z).unwrap();
                    enc.multithread(mt).unwrap();
                    let mut sink = vec![0u8; 64 * 1024];
                    loop {
                        let n = enc.read(&mut sink).unwrap();
                        if n == 0 {
                            break;
                        }
                        zcomp.extend_from_slice(&sink[..n]);
                    }
                    enc.finish();
                },
            );
            if let Some(frame) = &read_frame {
                let entry = if args.owned {
                    "owned-entry"
                } else {
                    "nt-source"
                };
                assert_eq!(&comp, frame, "{name}.{label} {entry} frame diverged");
            }
            assert_roundtrip(&comp, raw, &label);
            assert_roundtrip(&zcomp, raw, &label);
            println!(
                "sizes {}.{label}.stream-mt{mt}  ruz {}   zstd {}",
                name,
                comp.len(),
                zcomp.len()
            );
            report.print(&pad(&format!("{name}.{label}.stream-mt{mt}")), bytes);
        }

        // ceiling reference: our bulk mt path over the same bytes (the
        // streaming burst pipeline should approach it)
        for (label, level, _) in ladder_axis(args, &[
            LevelName::Fastest,
            LevelName::Fast,
            LevelName::Balanced,
            LevelName::Best,
            LevelName::Opt,
            LevelName::Ultra,
        ]) {
            // the solo rounds are deterministic too: gate the last frame
            let mut comp = Vec::new();
            let stats = measure_solo(|| {
                comp = black_box(compress_with_ok(
                    raw,
                    &EncoderOptions::new(level).checksum(false).workers(mt),
                ));
            });
            assert_roundtrip(&comp, raw, &label);
            println!(
                "{:<32}{:>8.0}  (zstdx {}.{label} bulk mt{mt} ceiling)",
                "ref",
                stats.mibs(bytes),
                name
            );
        }
    }
}

// ---------- encode, the FFI write-feed shape ----------

/// The enc-feed ladder: the field-report tiers (1/3/9/19). The deep-tier
/// cells are slow on field-scale payloads, so narrow with `--level`.
const FEED_LADDER: [LevelName; 4] = [
    LevelName::Fastest,
    LevelName::Fast,
    LevelName::Balanced,
    LevelName::Ultra,
];

/// Feed chunk of the 7-Zip/FFI caller (`FEED_CHUNK` in zstdx-ffi's cctx):
/// every input write lands in 128 KiB slices, the `ZSTD_CStreamInSize`
/// cadence `ZSTD_compressStream2` sees from `ZSTD_e_continue` callers.
const FEED_CHUNK: usize = 128 * 1024;

/// The mixed corpus payload: the selected shapes concatenated (the field
/// corpora's mixed solid-block shape). Empty `--shape` keeps the default
/// json+text+skewed mix; an explicit selection builds exactly that mix.
fn feed_mix(args: &Args) -> Option<Arc<Vec<u8>>> {
    let shapes = if args.shape.is_empty() {
        vec![Shape::Json, Shape::Text, Shape::Skewed]
    } else {
        shapes_selected(args)
    };
    if shapes.is_empty() {
        return None;
    }
    let mut mixed = Vec::new();
    for shape in shapes {
        mixed.extend_from_slice(&load_raw(shape));
    }
    Some(Arc::new(mixed))
}

/// enc-feed payloads: the mixed corpus cell plus every raw `--file` entry
/// (dll100 is the shape the field report ran on), each tiled `--repeat`
/// times. The tiles are materialized once and shared by every cell.
fn t6_payloads(args: &Args) -> Vec<(String, Arc<Vec<u8>>)> {
    let mut v = Vec::new();
    if let Some(mixed) = feed_mix(args) {
        v.push(("mixed".to_owned(), mixed));
    }
    for path in args.file.iter().filter(|p| !is_zst_payload(p)) {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap();
        let raw = fs::read(path).unwrap();
        v.push((stem.to_owned(), Arc::new(raw)));
    }
    if args.repeat <= 1 {
        return v;
    }
    v.into_iter()
        .map(|(name, raw)| {
            let mut tiled = Vec::with_capacity(raw.len() * args.repeat);
            for _ in 0..args.repeat {
                tiled.extend_from_slice(&raw);
            }
            (name, Arc::new(tiled))
        })
        .collect()
}

/// Feed one encoder 128 KiB writes over the whole payload: the caller shape
/// both sides see (the reference through libzstd's compressStream2 continue
/// path, ours through the write pump the FFI drives the same way).
fn feed_128k<W: std::io::Write>(enc: &mut W, raw: &[u8]) {
    for chunk in raw.chunks(FEED_CHUNK) {
        enc.write_all(chunk).unwrap();
    }
}

/// One enc-feed cell: both sides write-fed with a srcSizeHint and no pledge
/// (7-Zip-zstd's exact parameter shape), interleaved A/B, the last round's
/// deterministic frame gated after the measurement like the stream cells.
fn enc_feed_cell(
    ab: &Ab,
    raw: &[u8],
    name: &str,
    label: &str,
    level: Level,
    z: i32,
    workers: u32,
) -> Vec<String> {
    let bytes = raw.len() as u64;
    let cell = format!("{name}.{label}.feed-mt{workers}");
    let mut comp = Vec::new();
    let mut zcomp = Vec::new();
    let report = ab.measure(
        || {
            comp.clear();
            let opts = EncoderOptions::new(level)
                .checksum(false)
                .workers(workers)
                .with_input_shape(zstdx::InputShape::default().with_len(bytes));
            let mut enc = zstdx::stream::write::Encoder::with_options(Vec::new(), opts).unwrap();
            feed_128k(&mut enc, raw);
            comp = enc.finish().unwrap();
        },
        || {
            zcomp.clear();
            let mut cctx = zstd::stream::raw::Encoder::new(z).unwrap();
            cctx.set_parameter(zstd::zstd_safe::CParameter::NbWorkers(workers))
                .unwrap();
            // 7-Zip clamps the hint to INT_MAX; u32 carries that exactly.
            cctx.set_parameter(zstd::zstd_safe::CParameter::SrcSizeHint(
                bytes.min(u32::MAX as u64) as u32,
            ))
            .unwrap();
            let mut enc = zstd::stream::write::Encoder::with_encoder(Vec::new(), cctx);
            feed_128k(&mut enc, raw);
            zcomp = enc.finish().unwrap();
        },
    );
    assert_roundtrip(&comp, raw, &cell);
    assert_roundtrip(&zcomp, raw, &cell);
    vec![
        format!("sizes {cell}  ruz {}   zstd {}", comp.len(), zcomp.len()),
        report.line(&pad(&cell), bytes),
    ]
}

/// The write-feed section (see the module docs): stream encoders driven the
/// way 7-Zip-zstd drives `ZSTD_compressStream2` — a srcSizeHint, no pledge,
/// 128 KiB continue writes, one end marker — at the field worker counts.
/// Serial like the other mt sections.
fn t6_enc_feed(ab: &Ab, args: &Args) {
    let workers: Vec<u32> = if args.workers.is_empty() {
        vec![8, 16]
    } else {
        args.workers.clone()
    };
    println!(
        "== T6 encode write-feed hinted/unpledged, checksums off (interleaved A/B; 128 KiB \
         writes, workers {}, hint = payload length) ==",
        workers
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join("/")
    );
    let levels = ladder_axis(args, &FEED_LADDER);
    if levels.is_empty() {
        println!("-- no level of the feed ladder selected (tiers: fastest/fast/balanced/ultra)");
        return;
    }
    for (name, raw) in t6_payloads(args) {
        for w in &workers {
            for (label, level, z) in &levels {
                let lines = enc_feed_cell(ab, &raw, &name, label, *level, *z, *w);
                for line in lines {
                    println!("{line}");
                }
            }
        }
    }
}

pub fn run(args: &Args) {
    apply_budget(args.budget_ms);
    validate_levels(args);
    validate_files(args);
    println!(
        "# bench matrix: zstdx vs zstd crate (libzstd {}, binding {}), {} cores, st cells \
         parallel {}",
        zstd::zstd_safe::version_string(),
        zstd::zstd_safe::version_number(),
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
        args.parallel,
    );
    // a payload generated outside the tree heads the run with its identity
    for path in &args.file {
        println!("{}", payload_identity(path, &fs::read(path).unwrap()));
    }
    let ab = Ab::default();
    match args.mode {
        MatrixMode::DecSt => t1_dec_st(&ab, args),
        MatrixMode::DecMt => t2_dec_mt(args),
        MatrixMode::EncSt => t3_enc_st(&ab, args),
        MatrixMode::EncMt => t4_enc_mt(&ab, args),
        MatrixMode::EncStream => t5_enc_stream(&ab, args),
        MatrixMode::EncFeed => t6_enc_feed(&ab, args),
        MatrixMode::All => {
            t1_dec_st(&ab, args);
            println!();
            t2_dec_mt(args);
            println!();
            t3_enc_st(&ab, args);
            println!();
            t4_enc_mt(&ab, args);
            println!();
            t5_enc_stream(&ab, args);
            println!();
            t6_enc_feed(&ab, args);
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{MatrixMode, raw_file_section};

    /// A raw `--file` payload needs a section that reads it: the encode
    /// sections, plus enc-mt under `--mt-grid`. The default enc-mt cells
    /// carry no payload set, so a raw file there would silently not run.
    #[test]
    fn raw_files_need_a_section_that_reads_them() {
        assert!(raw_file_section(MatrixMode::All, false));
        assert!(raw_file_section(MatrixMode::EncSt, false));
        assert!(raw_file_section(MatrixMode::EncStream, false));
        assert!(raw_file_section(MatrixMode::EncFeed, false));
        assert!(raw_file_section(MatrixMode::EncMt, true));
        assert!(raw_file_section(MatrixMode::All, true));
        assert!(!raw_file_section(MatrixMode::EncMt, false));
        assert!(!raw_file_section(MatrixMode::DecSt, false));
        assert!(!raw_file_section(MatrixMode::DecMt, false));
    }
}

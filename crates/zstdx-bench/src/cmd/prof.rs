//! Solo profiling loops for `perf` attribution: no reference side, just a
//! tight loop over one file so samples land in one code path.
//!
//! Modes (the arguments after the mode mirror the old standalone tools):
//! - `prof dec <file.zst> [iters=5]`: streaming decode with 64 KiB reads.
//! - `prof dec-bulk <file.zst> [iters=5]`: the matrix bulk shape with a reused decoder and one
//!   exact-size output buffer.
//! - `prof enc <zstd-level> <iters> <file...>`: bulk encode; `RUZ_CKSUM` in the environment
//!   switches to the checksummed bulk path.
//! - `prof enc-stream <zstd-level> <iters> <file> [workers=1] [flags]`: streaming encode with 64
//!   KiB writes; a worker count above one selects the mt streaming core. The optional flags
//!   (comma-separated, fifth rest arg) carry `pledged`, declaring the source's length as the
//!   frame's pledge (the armed-class stream cells).
//! - `prof enc-stream-read <zstd-level> <iters> <file> [workers=1] [flags]`: the read-shaped
//!   streaming encoder over an in-memory source with 64 KiB output pulls — the exact shape the
//!   matrix `enc-stream` cells time (checksums off). The optional flags (comma-separated, fifth
//!   rest arg) are `owned` — the zero-copy in-memory feed (`read::OwnedEncoder`) — and `pledged`,
//!   which declares the source's length as the frame's pledge (the armed-class stream cells).

use std::{
    fs,
    io::{Read as _, Write as _},
    time::Instant,
};

use zstdx::decoding::StreamingDecoder;

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum ProfMode {
    /// Streaming decode of one file.
    Dec,
    /// Bulk decode of one file into a reused buffer.
    DecBulk,
    /// Bulk encode of one or more files.
    Enc,
    /// Streaming (write) encode of one file.
    EncStream,
    /// Streaming (read) encode of one file, the matrix enc-stream shape.
    EncStreamRead,
}

#[derive(clap::Args)]
pub struct Args {
    pub mode: ProfMode,
    /// Mode-specific arguments (see the module docs).
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub rest: Vec<String>,
}

fn arg<'a>(args: &'a [String], i: usize, what: &str) -> &'a str {
    args.get(i)
        .unwrap_or_else(|| panic!("missing argument {i} ({what})"))
        .as_str()
}

fn num<T: std::str::FromStr>(args: &[String], i: usize, what: &str) -> T {
    arg(args, i, what)
        .parse()
        .unwrap_or_else(|_| panic!("bad {what}: {}", arg(args, i, what)))
}

fn run_dec(rest: &[String]) {
    let path = arg(rest, 0, "file");
    let iters: u64 = rest.get(1).map_or(5, |s| s.parse().unwrap());
    let compressed = fs::read(path).unwrap();
    let raw_len = {
        let mut d = StreamingDecoder::new(&compressed[..]).unwrap();
        let mut sink = vec![0u8; 64 * 1024];
        let mut total = 0usize;
        loop {
            let n = d.read(&mut sink).unwrap();
            if n == 0 {
                break;
            }
            total += n;
        }
        total
    };
    let mut sink = vec![0u8; 64 * 1024];
    let t0 = Instant::now();
    for _ in 0..iters {
        let mut d = StreamingDecoder::new(&compressed[..]).unwrap();
        let mut acc = 0u64;
        loop {
            let n = d.read(&mut sink).unwrap();
            if n == 0 {
                break;
            }
            acc += n as u64;
        }
        assert_eq!(acc, raw_len as u64);
        std::hint::black_box(acc);
    }
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "{path}: {iters} iters, {:.0} MiB/s",
        iters as f64 * raw_len as f64 / dt / (1 << 20) as f64
    );
}

/// The matrix bulk cell's shape: one reused decoder and one exact-size
/// output buffer, no allocation inside the timed loop.
fn run_dec_bulk(rest: &[String]) {
    let path = arg(rest, 0, "file");
    let iters: u64 = rest.get(1).map_or(5, |s| s.parse().unwrap());
    let compressed = fs::read(path).unwrap();
    // The raw counterpart gives the exact output length, so the timed loop
    // carries no size-finding decode.
    let raw_len = crate::corpus::raw_counterpart(std::path::Path::new(path))
        .and_then(|raw| fs::metadata(raw).ok())
        .map(|m| m.len() as usize)
        .expect("bulk decode needs the raw counterpart for its output length");
    let mut dec = zstdx::decoding::FrameDecoder::new();
    let mut out = vec![0u8; raw_len];
    let t0 = Instant::now();
    for _ in 0..iters {
        let n = dec.decode_all(&compressed, &mut out).unwrap();
        assert_eq!(n, raw_len);
        std::hint::black_box(&out);
    }
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "{path}: {iters} iters, {:.0} MiB/s",
        iters as f64 * raw_len as f64 / dt / (1 << 20) as f64
    );
}

fn run_enc(rest: &[String]) {
    let level = zstdx::Level::from_zstd(num::<i32>(rest, 0, "zstd level"));
    let iters: usize = num(rest, 1, "iters");
    for path in &rest[2..] {
        let raw = fs::read(path).unwrap();
        let mut acc = 0usize;
        let t = Instant::now();
        for _ in 0..iters {
            let c = if std::env::var("RUZ_CKSUM").is_ok() {
                zstdx::bulk::compress(&raw, level)
            } else {
                zstdx::encoding::compress_slice_opts(&raw, level, false)
            };
            acc ^= c.len();
        }
        let el = t.elapsed().as_secs_f64();
        println!(
            "{path}: {} bytes, xor={acc}, {:.0} MiB/s ({el:.3}s)",
            raw.len(),
            raw.len() as f64 / 1024.0 / 1024.0 / (el / iters as f64)
        );
        #[cfg(feature = "scan_census")]
        {
            std::println!("census {path}:");
            zstdx::encoding::census_report();
        }
    }
}

fn run_enc_stream(rest: &[String]) {
    let level = zstdx::Level::from_zstd(num::<i32>(rest, 0, "zstd level"));
    let iters: usize = num(rest, 1, "iters");
    let path = arg(rest, 2, "file");
    let workers: u32 = rest
        .get(3)
        .map_or(1, |w| w.parse().expect("workers must be a number"));
    let raw = fs::read(path).unwrap();
    // The optional fifth rest arg is a comma-separated flag list;
    // `pledged` declares the source's length as the frame's pledge.
    let pledged = rest
        .get(4)
        .is_some_and(|f| f.split(',').any(|flag| flag == "pledged"));
    let mut sink = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let t0 = Instant::now();
    for _ in 0..iters {
        let opts = if pledged {
            zstdx::EncoderOptions::new(level)
                .workers(workers)
                .pledged_size(Some(raw.len() as u64))
        } else {
            zstdx::EncoderOptions::new(level).workers(workers)
        };
        let mut enc = zstdx::stream::write::Encoder::with_options(Vec::new(), opts).unwrap();
        let mut off = 0usize;
        loop {
            let n = chunk.len().min(raw.len() - off);
            chunk[..n].copy_from_slice(&raw[off..off + n]);
            off += n;
            enc.write_all(&chunk[..n]).unwrap();
            if off == raw.len() {
                break;
            }
        }
        sink = enc.finish().unwrap();
    }
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "{path} L{level:?} w{workers}{}: {iters} iters, out={} bytes, {:.0} MiB/s",
        if pledged {
            " pledged"
        } else {
            ""
        },
        sink.len(),
        iters as f64 * raw.len() as f64 / dt / (1 << 20) as f64
    );
}

fn run_enc_stream_read(rest: &[String]) {
    let level = zstdx::Level::from_zstd(num::<i32>(rest, 0, "zstd level"));
    let iters: usize = num(rest, 1, "iters");
    let path = arg(rest, 2, "file");
    let workers: u32 = rest
        .get(3)
        .map_or(1, |w| w.parse().expect("workers must be a number"));
    // The optional fifth rest arg is a comma-separated flag list: `owned`
    // swaps the Read pump for the zero-copy in-memory feed
    // (`read::OwnedEncoder`), `pledged` declares the source's length as
    // the frame's pledge; the loop shape is unchanged.
    let flags = rest.get(4).cloned().unwrap_or_default();
    let owned = flags.split(',').any(|f| f == "owned");
    let pledged = flags.split(',').any(|f| f == "pledged");
    let raw = fs::read(path).unwrap();
    let mut sink = vec![0u8; 64 * 1024];
    // Built fresh per round: the entries take the options by value.
    let options = || {
        let opts = zstdx::EncoderOptions::new(level)
            .checksum(false)
            .workers(workers);
        if pledged {
            opts.pledged_size(Some(raw.len() as u64))
        } else {
            opts
        }
    };
    // The owned feed's source moves in and out of the encoder each round
    // (finish reclaims it); its one materialization sits outside timing.
    let mut src = owned.then(|| zstdx::stream::read::OwnedSource::from(raw.clone()));
    let t0 = Instant::now();
    let mut total_out = 0usize;
    for _ in 0..iters {
        if let Some(src) = src.as_mut() {
            let mut enc = zstdx::stream::read::OwnedEncoder::with_options(
                std::mem::replace(src, zstdx::stream::read::OwnedSource::Static(&[])),
                options(),
            )
            .unwrap();
            let mut acc = 0u64;
            loop {
                let n = enc.read(&mut sink).unwrap();
                if n == 0 {
                    break;
                }
                acc += n as u64;
            }
            *src = enc.finish().unwrap();
            total_out = acc as usize;
            std::hint::black_box((acc, src));
        } else {
            let mut enc = zstdx::stream::read::Encoder::with_options(&raw[..], options()).unwrap();
            let mut acc = 0u64;
            loop {
                let n = enc.read(&mut sink).unwrap();
                if n == 0 {
                    break;
                }
                acc += n as u64;
            }
            enc.finish().unwrap();
            total_out = acc as usize;
            std::hint::black_box(acc);
        }
    }
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "{path} L{level:?} w{workers}{}{}: {iters} iters, out={total_out} bytes, {:.0} MiB/s",
        if owned {
            " owned"
        } else {
            ""
        },
        if pledged {
            " pledged"
        } else {
            ""
        },
        iters as f64 * raw.len() as f64 / dt / (1 << 20) as f64
    );
}

pub fn run(args: &Args) {
    match args.mode {
        ProfMode::Dec => run_dec(&args.rest),
        ProfMode::DecBulk => run_dec_bulk(&args.rest),
        ProfMode::Enc => run_enc(&args.rest),
        ProfMode::EncStream => run_enc_stream(&args.rest),
        ProfMode::EncStreamRead => run_enc_stream_read(&args.rest),
    }
}

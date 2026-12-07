//! Peak-memory cell for the field caller shape: the 7-Zip/FFI write feed
//! with a `srcSizeHint`, no pledge and 128 KiB continues, its output
//! discarded so the process peak holds the payload plus the encoder's own
//! footprint. The `matrix` `enc-feed` cells hold the whole frame in a `Vec`
//! and so charge the caller's sink as well.

use std::{io, path::PathBuf};

use clap::Args as ClapArgs;
use zstdx::{EncoderOptions, InputShape, Level};

#[derive(ClapArgs)]
pub struct MematArgs {
    /// Raw payload to feed.
    #[arg(long)]
    pub file: PathBuf,
    /// Compression level.
    #[arg(long, default_value_t = 1)]
    pub level: i32,
    /// Worker count.
    #[arg(long, default_value_t = 16)]
    pub workers: u32,
    /// Encode the payload this many times in one process: every iteration
    /// after the first reuses the thread-local buffer pool.
    #[arg(long, default_value_t = 1)]
    pub iters: usize,
}

/// Sink that counts bytes and drops them: a caller's output buffer is not
/// part of the encoder's footprint.
struct Discard(usize);

impl io::Write for Discard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The process's peak resident set in MiB (`VmHWM`), which is what a
/// subtraction against the post-read baseline prices the encoder at.
fn hwm_mib() -> f64 {
    if let Ok(text) = std::fs::read_to_string("/proc/self/status") {
        for line in text.lines() {
            if let Some(kb) = line
                .strip_prefix("VmHWM:")
                .and_then(|rest| rest.split_whitespace().next())
            {
                return kb.parse::<f64>().map_or(0.0, |kb| kb / 1024.0);
            }
        }
    }
    0.0
}

pub fn run(args: &MematArgs) {
    let raw = std::fs::read(&args.file).unwrap();
    let payload = hwm_mib();
    println!(
        "memat {} payload_mib {:.1} hwm_after_read {:.1}",
        args.file.display(),
        raw.len() as f64 / (1024.0 * 1024.0),
        payload
    );
    for iter in 0..args.iters {
        let opts = EncoderOptions::new(Level::from_zstd(args.level))
            .checksum(false)
            .workers(args.workers)
            .with_input_shape(InputShape::default().with_len(raw.len() as u64));
        let mut enc = zstdx::stream::write::Encoder::with_options(Discard(0), opts).unwrap();
        for chunk in raw.chunks(128 * 1024) {
            io::Write::write_all(&mut enc, chunk).unwrap();
        }
        let out = enc.finish().unwrap();
        println!(
            "memat iter {iter} l{} w{} out_bytes {} peak_mib {:.1} encoder_mib {:.1}",
            args.level,
            args.workers,
            out.0,
            hwm_mib(),
            hwm_mib() - payload
        );
    }
}

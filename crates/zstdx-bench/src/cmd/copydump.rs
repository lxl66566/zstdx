//! Copy census of the flat executor (seq_dump decode hook): decodes one frame
//! on the bulk and the streaming shape and buckets every match the executor
//! ran by match length and by copy kernel, with the trips, the bytes and the
//! literal runs each class pays. Answers where a frame's copy work sits
//! before any copy kernel is priced.
//!
//! Trips are the 16-byte (or 8-byte) chunk iterations the recorded class
//! runs: `ceil(ml / 16)` for the wide kernel, `1 + ceil((ml - 8) / 8)` for
//! the two sub-16 kernels (one chunk lifts the offset to 8), `1 +
//! ceil((ll - 16) / 16)` for a literal run's unconditional 16-byte head plus
//! its continuation loop, and one `memcpy` per pulled buffer for the
//! streaming drain. Literal runs are derived from consecutive match
//! positions, so a run straddling a block boundary counts as one; the
//! boundary moves at most one trip per block.

use std::path::PathBuf;
#[cfg(feature = "seq_dump")]
use std::{fs, io::Read as _};

#[cfg(feature = "seq_dump")]
use zstdx::decoding::seq_dump::{CopyForm, ExecMatch};

#[derive(clap::Args)]
pub struct Args {
    /// Frame to census (raw counterpart resolved as <stem>.raw)
    file: PathBuf,
    /// Also decode through the streaming entry with pulls of this many bytes
    #[arg(long, default_value_t = 64 * 1024)]
    pull: usize,
    /// Skip the bulk shape
    #[arg(long)]
    stream_only: bool,
}

#[cfg(feature = "seq_dump")]
fn form_name(form: CopyForm) -> &'static str {
    match form {
        CopyForm::Chunk16 => "chunk16",
        CopyForm::Chunk8 => "chunk8",
        CopyForm::Overlap8 => "overlap8",
        CopyForm::Wrapped => "wrapped",
        CopyForm::Exact => "exact",
    }
}

#[cfg(feature = "seq_dump")]
const ML_BUCKETS: [(u32, u32, &str); 5] = [
    (0, 7, "0-7"),
    (8, 15, "8-15"),
    (16, 63, "16-63"),
    (64, 255, "64-255"),
    (256, u32::MAX, "256+"),
];

/// Chunk iterations a match of `ml` bytes pays on its kernel.
#[cfg(feature = "seq_dump")]
fn match_trips(form: CopyForm, ml: u32) -> u64 {
    let ml = ml as u64;
    match form {
        CopyForm::Chunk8 | CopyForm::Overlap8 => {
            if ml > 8 {
                1 + (ml - 8).div_ceil(8)
            } else {
                1
            }
        },
        // The wrapped class runs the same 16-byte kernel, and the exact path
        // copies whole chunks out of the already written range: both read as
        // chunk counts.
        CopyForm::Chunk16 | CopyForm::Wrapped | CopyForm::Exact => ml.div_ceil(16),
    }
}

/// Chunk iterations a literal run of `ll` bytes pays in the executor.
#[cfg(feature = "seq_dump")]
fn literal_trips(ll: u32) -> u64 {
    let ll = ll as u64;
    if ll > 16 {
        1 + (ll - 16).div_ceil(16)
    } else {
        1
    }
}

#[cfg(feature = "seq_dump")]
#[derive(Default)]
struct Census {
    /// [class][ml bucket]: sequences, bytes, trips
    ml_seq: [[u64; ML_BUCKETS.len()]; 5],
    ml_bytes: [[u64; ML_BUCKETS.len()]; 5],
    ml_trips: [[u64; ML_BUCKETS.len()]; 5],
    /// Per class: sequences, bytes, trips
    form_seq: [u64; 5],
    form_bytes: [u64; 5],
    form_trips: [u64; 5],
    lit_runs: u64,
    lit_bytes: u64,
    lit_trips: u64,
    out_bytes: u64,
    /// Streaming drain: one copy per pull.
    drain_calls: u64,
    drain_bytes: u64,
}

#[cfg(feature = "seq_dump")]
fn form_idx(form: CopyForm) -> usize {
    match form {
        CopyForm::Chunk16 => 0,
        CopyForm::Chunk8 => 1,
        CopyForm::Overlap8 => 2,
        CopyForm::Wrapped => 3,
        CopyForm::Exact => 4,
    }
}

#[cfg(feature = "seq_dump")]
fn ml_idx(ml: u32) -> usize {
    ML_BUCKETS
        .iter()
        .position(|&(lo, hi, _)| ml >= lo && ml <= hi)
        .unwrap_or(ML_BUCKETS.len() - 1)
}

#[cfg(feature = "seq_dump")]
impl Census {
    fn absorb(&mut self, exec: &[ExecMatch], out_len: u64) {
        self.out_bytes = out_len;
        let mut prev_end = 0u64;
        for m in exec {
            let ll = u32::try_from(m.pos - prev_end).expect("literal run length");
            let b = ml_idx(m.ml);
            let f = form_idx(m.form);
            self.lit_runs += 1;
            self.lit_bytes += u64::from(ll);
            self.lit_trips += literal_trips(ll);
            self.ml_seq[f][b] += 1;
            self.ml_bytes[f][b] += u64::from(m.ml);
            self.ml_trips[f][b] += match_trips(m.form, m.ml);
            self.form_seq[f] += 1;
            self.form_bytes[f] += u64::from(m.ml);
            self.form_trips[f] += match_trips(m.form, m.ml);
            prev_end = m.pos + u64::from(m.ml);
        }
        // The frame's trailing literal run.
        let tail = u32::try_from(out_len - prev_end).expect("trailing literal run");
        if tail > 0 || exec.is_empty() {
            self.lit_runs += 1;
            self.lit_bytes += u64::from(tail);
            self.lit_trips += literal_trips(tail);
        }
    }

    fn print(&self, label: &str) {
        println!(
            "== {label}: {} B out, {} matches, {} literal runs ({} B)",
            self.out_bytes,
            self.form_seq.iter().sum::<u64>(),
            self.lit_runs,
            self.lit_bytes
        );
        println!(
            "{:<9} {:>7} {:>10} {:>9} {:>7} {:>10} {:>9}",
            "class", "seqs", "match B", "% B", "trips", "B/trip", "% trips"
        );
        let trips: u64 = self.form_trips.iter().sum::<u64>() + self.lit_trips;
        let mbytes: u64 = self.form_bytes.iter().sum::<u64>();
        for f in 0..5 {
            if self.form_seq[f] == 0 {
                continue;
            }
            let form = match f {
                0 => CopyForm::Chunk16,
                1 => CopyForm::Chunk8,
                2 => CopyForm::Overlap8,
                3 => CopyForm::Wrapped,
                _ => CopyForm::Exact,
            };
            println!(
                "{:<9} {:>7} {:>10} {:>8.2}% {:>7} {:>10.1} {:>8.2}%",
                form_name(form),
                self.form_seq[f],
                self.form_bytes[f],
                100.0 * self.form_bytes[f] as f64 / mbytes.max(1) as f64,
                self.form_trips[f],
                self.form_bytes[f] as f64 / self.form_trips[f].max(1) as f64,
                100.0 * self.form_trips[f] as f64 / trips.max(1) as f64
            );
        }
        println!(
            "{:<9} {:>7} {:>10} {:>8} {:>7} {:>10.1} {:>8.2}%",
            "literals",
            self.lit_runs,
            self.lit_bytes,
            "-",
            self.lit_trips,
            self.lit_bytes as f64 / self.lit_trips.max(1) as f64,
            100.0 * self.lit_trips as f64 / trips.max(1) as f64
        );
        println!(
            "{:<9} {:>7} {:>10} {:>8} {:>7} {:>10} {:>8}",
            "drain",
            self.drain_calls,
            self.drain_bytes,
            "-",
            self.drain_calls,
            self.drain_bytes as f64 / self.drain_calls.max(1) as f64,
            "-"
        );
        println!("match length buckets, share of the class and of all match bytes:");
        println!(
            "{:<9} {:>6} {:>10} {:>10} {:>8} {:>10} {:>8}",
            "class", "bucket", "seqs", "match B", "% B", "trips", "B/trip"
        );
        for f in 0..5 {
            let form = match f {
                0 => CopyForm::Chunk16,
                1 => CopyForm::Chunk8,
                2 => CopyForm::Overlap8,
                3 => CopyForm::Wrapped,
                _ => CopyForm::Exact,
            };
            for b in 0..ML_BUCKETS.len() {
                if self.ml_seq[f][b] == 0 {
                    continue;
                }
                println!(
                    "{:<9} {:>6} {:>10} {:>10} {:>7.2}% {:>10} {:>8.1}",
                    form_name(form),
                    ML_BUCKETS[b].2,
                    self.ml_seq[f][b],
                    self.ml_bytes[f][b],
                    100.0 * self.ml_bytes[f][b] as f64 / mbytes.max(1) as f64,
                    self.ml_trips[f][b],
                    self.ml_bytes[f][b] as f64 / self.ml_trips[f][b].max(1) as f64
                );
            }
        }
        // Bucket totals across classes: the executor's own copy mix.
        let mut bucket_bytes = [0u64; ML_BUCKETS.len()];
        let mut bucket_trips = [0u64; ML_BUCKETS.len()];
        let mut bucket_seq = [0u64; ML_BUCKETS.len()];
        for f in 0..5 {
            for b in 0..ML_BUCKETS.len() {
                bucket_bytes[b] += self.ml_bytes[f][b];
                bucket_trips[b] += self.ml_trips[f][b];
                bucket_seq[b] += self.ml_seq[f][b];
            }
        }
        let all: u64 = bucket_bytes.iter().sum();
        for b in 0..ML_BUCKETS.len() {
            println!(
                "{:<9} {:>6} {:>10} {:>10} {:>7.2}% {:>10} {:>8.1}",
                "total",
                ML_BUCKETS[b].2,
                bucket_seq[b],
                bucket_bytes[b],
                100.0 * bucket_bytes[b] as f64 / all.max(1) as f64,
                bucket_trips[b],
                bucket_bytes[b] as f64 / bucket_trips[b].max(1) as f64
            );
        }
    }
}

#[cfg(feature = "seq_dump")]
fn run_census(args: &Args) {
    let comp = fs::read(&args.file).expect("read frame");
    let stem = args
        .file
        .file_stem()
        .expect("file stem")
        .to_string_lossy()
        .into_owned();
    let raw_path = args.file.with_file_name(format!("{stem}.raw"));
    let raw = fs::read(&raw_path)
        .unwrap_or_else(|_| panic!("raw counterpart {} missing", raw_path.display()));

    if !args.stream_only {
        let mut out = vec![0u8; raw.len()];
        let mut dec = zstdx::decoding::FrameDecoder::new();
        let n = dec
            .decode_all(&comp, &mut out)
            .unwrap_or_else(|e| panic!("bulk decode: {e}")) as u64;
        assert_eq!(&out[..n as usize], &raw[..], "bulk frame must roundtrip");
        let exec = zstdx::decoding::seq_dump::take_exec();
        let mut census = Census::default();
        census.absorb(&exec, n);
        census.print("bulk");
    }

    let mut dec = zstdx::decoding::StreamingDecoder::new(&comp[..]).expect("streaming decoder");
    let mut buf = vec![0u8; args.pull];
    let mut total = 0u64;
    let mut drain_calls = 0u64;
    loop {
        let n = dec.read(&mut buf).expect("streaming decode");
        if n == 0 {
            break;
        }
        total += n as u64;
        drain_calls += 1;
    }
    let exec = zstdx::decoding::seq_dump::take_exec();
    let mut census = Census::default();
    census.absorb(&exec, total);
    census.drain_calls = drain_calls;
    census.drain_bytes = total;
    census.print("stream");
}

pub fn run(args: &Args) {
    #[cfg(not(feature = "seq_dump"))]
    {
        let _ = args;
        eprintln!(
            "error: copydump needs the decoder dump hook; rebuild with `--features seq_dump`"
        );
        std::process::exit(1);
    }
    #[cfg(feature = "seq_dump")]
    run_census(args);
}

#[cfg(all(test, feature = "seq_dump"))]
mod tests {
    use zstdx::decoding::seq_dump::CopyForm;

    use super::{literal_trips, match_trips};

    #[test]
    fn trips_are_the_chunk_counts_the_table_claims() {
        // One 16-byte store per started chunk, whatever the length.
        assert_eq!(match_trips(CopyForm::Chunk16, 3), 1);
        assert_eq!(match_trips(CopyForm::Chunk16, 16), 1);
        assert_eq!(match_trips(CopyForm::Chunk16, 17), 2);
        assert_eq!(match_trips(CopyForm::Wrapped, 40), 3);
        // The sub-16 kernels lift the offset with one 8-byte chunk first.
        assert_eq!(match_trips(CopyForm::Chunk8, 3), 1);
        assert_eq!(match_trips(CopyForm::Chunk8, 8), 1);
        assert_eq!(match_trips(CopyForm::Chunk8, 9), 2);
        assert_eq!(match_trips(CopyForm::Overlap8, 16), 2);
        // A literal run pays its unconditional head plus the continuation.
        assert_eq!(literal_trips(0), 1);
        assert_eq!(literal_trips(16), 1);
        assert_eq!(literal_trips(17), 2);
        assert_eq!(literal_trips(32), 2);
        assert_eq!(literal_trips(33), 3);
    }
}

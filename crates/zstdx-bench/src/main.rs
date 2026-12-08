//! Benchmark and dev-tool harness for the zstdx crate, kept out of the
//! library so dev-only dependencies never leak into it.
//!
//! Every timing subcommand shares the interleaved A/B harness in `common`
//! and is correctness-gated before anything is timed. The corpus lives in
//! `bench/corpus` at the repository root (`bench/gen_corpus.sh` regenerates
//! it). Time control: `--budget-ms` on the timing subcommands (default 500
//! ms per side; the `BENCH_BUDGET_MS` env var of the old examples still
//! works).

mod cmd;
mod common;
mod corpus;
mod pool;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "zstdx-bench", about = "zstdx benchmark and dev tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Cross-matrix vs the zstd crate: decode/encode x bulk/stream x st/mt.
    /// The heavyweight tool; run sections or single shapes/levels instead of
    /// `all` when iterating. `--full-ladder` adds the numeric 1-22 enc-st
    /// and enc-stream ST A/B (release-gate only).
    Matrix(cmd::matrix::Args),
    /// Compression-ratio sweep: every level x bulk/stream x st/mt, one
    /// deterministic pass per cell (parallel), geo-mean summary at the end.
    Ratio(cmd::ratio::Args),
    /// Small-payload encode (1 KiB - 1 MiB) vs the zstd crate, per-call
    /// throughput including allocator effects.
    Small(cmd::small::Args),
    /// Decode explicit .zst files with a time budget, verifying against the
    /// raw counterpart when one is found next to the file.
    Files(cmd::files::Args),
    /// Per-job fixed-cost decomposition for the opt/ultra tiers (needs
    /// `--features job_trace`): strip fill / seed parse / reset / refills
    /// against the summed job time.
    Jobdecomp(cmd::jobdecomp::JobDecompArgs),
    /// Solo profiling loops for `perf` attribution: decode, bulk encode, or
    /// streaming encode of one file, no reference side.
    Prof(cmd::prof::Args),
    /// Compress every corpus shape so two builds can be compared byte for
    /// byte (`cmp -r`); the regression gate for optimizations that must not
    /// change the encoder's output.
    Dump(cmd::dump::Args),
    /// Emit one corpus file as a zstdx frame (bulk/stream, st/mt) for the
    /// downstream analysis tools.
    Emitframe(cmd::emitframe::Args),
    /// Random-corruption smoke test: flipped bytes must error, never panic.
    Corrupt(cmd::corrupt::Args),
    /// Multithreaded decode validation: every file in a directory decoded
    /// with several worker counts, byte-compared against the zstd CLI.
    Mtcheck(cmd::mtcheck::Args),
    /// Sequence statistics and entropy lower bound of our matcher on one
    /// corpus file.
    Seqstats(cmd::seqstats::Args),
    /// Copy census of the flat executor on one frame (seq_dump decode
    /// hook): match copies by length bucket and by copy kernel, the trips
    /// and the literal and drain copies each pays.
    Copydump(cmd::copydump::Args),
    /// Piece-pipeline critical-path analysis for parallel stage-B
    /// execution on one frame (seq_dump decode hook).
    Piecepipe(cmd::piecepipe::Args),
    /// Match-offset spectrum and ramp-band damage predictor for one
    /// frame (seq_dump decode hook).
    Offhist(cmd::offhist::Args),
    /// Micro-benchmark of the matcher's `prefill_window` per strategy.
    Prefill(cmd::prefill::Args),
    /// Train a raw-content dictionary with the in-tree trainer, or extract
    /// the content section of a formatted dict.
    Train(cmd::train::Args),
    /// Dictionary multithreading wall A/B: dict st vs dict mt (job zero
    /// seeded from the dictionary) plus plain-frame sanity cells.
    Dictmt(cmd::dictmt::Args),
    /// Decode-parity differential vs the zstd CLI: deterministic
    /// craft+mutate corpus replayed through zstdx (serial/MT) and
    /// `zstd -dcq`, accept/reject and output compared per case; nonzero
    /// exit on divergence.
    Parity(cmd::parity::Args),
    /// Forced-tier decode differential: re-exec under
    /// `ZSTDX_DEC_SIMD_TIER=scalar` and `=bmi2` and compare every cell's
    /// output hash, so the asm stretch and the scalar body run on the same
    /// inputs; nonzero exit on divergence.
    Tierdiff(cmd::tierdiff::Args),
    /// Twin-distance spectrum probe over a raw input: prices the
    /// deep-offset ramp's damage class per MT job and per depth before
    /// any ramped encode exists (the arming-gate spec in
    /// docs/src/dev/bench/shapes.md).
    Twinspect(cmd::twinspect::Args),
    /// MT job-boundary parse-restart loss probes (seq_dump decode hook):
    /// prices the repcode carry and the match-reach loss at job heads.
    Jobrestart(cmd::jobrestart::Args),
    /// ST-vs-MT parse decomposition (seq_dump decode hook): per-job and
    /// per-offset-band diff of the single-threaded frame's sequences
    /// against the multithreaded frame's; with cfg_dump, the resolved
    /// matcher configuration of both entries side by side.
    Stmdiff(cmd::stmdiff::Args),
    /// Peak-memory cell for the field write-feed caller shape, output
    /// discarded (see `cmd::memat`).
    Memat(cmd::memat::MematArgs),
}

fn main() {
    match Cli::parse().command {
        Command::Matrix(args) => cmd::matrix::run(&args),
        Command::Ratio(args) => cmd::ratio::run(&args),
        Command::Small(args) => cmd::small::run(&args),
        Command::Files(args) => cmd::files::run(&args),
        Command::Jobdecomp(args) => cmd::jobdecomp::run(&args),
        Command::Prof(args) => cmd::prof::run(&args),
        Command::Dump(args) => cmd::dump::run(&args),
        Command::Emitframe(args) => cmd::emitframe::run(&args),
        Command::Corrupt(args) => cmd::corrupt::run(&args),
        Command::Mtcheck(args) => cmd::mtcheck::run(&args),
        Command::Seqstats(args) => cmd::seqstats::run(&args),
        Command::Copydump(args) => cmd::copydump::run(&args),
        Command::Piecepipe(args) => cmd::piecepipe::run(&args),
        Command::Offhist(args) => cmd::offhist::run(&args),
        Command::Prefill(args) => cmd::prefill::run(&args),
        Command::Train(args) => cmd::train::run(&args),
        Command::Dictmt(args) => cmd::dictmt::run(&args),
        Command::Parity(args) => cmd::parity::run(&args),
        Command::Tierdiff(args) => cmd::tierdiff::run(&args),
        Command::Twinspect(args) => cmd::twinspect::run(&args),
        Command::Jobrestart(args) => cmd::jobrestart::run(&args),
        Command::Stmdiff(args) => cmd::stmdiff::run(&args),
        Command::Memat(args) => cmd::memat::run(&args),
    }
}

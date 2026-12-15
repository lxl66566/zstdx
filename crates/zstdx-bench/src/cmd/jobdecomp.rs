//! Per-job fixed-cost decomposition for the opt/ultra tiers: runs one file
//! through the bulk-mt / streaming-mt / single-threaded encoders and reports
//! the `job_trace` spans (strip tree-fill, ultra seed parse, stats/table
//! reset, LDM prefill, block-boundary refills) against the summed job time.
//!
//! Needs the trace hooks compiled in:
//! `cargo run --release -p zstdx-bench --features job_trace -- jobdecomp
//! bench/corpus/text.raw --level opt,ultra --workers 8`
//!
//! The summed `job` time exceeds the wall clock on the mt paths (jobs run
//! in parallel); component shares are taken against it. Wall-clock verdicts
//! (before/after a change) need the interleaved harness, not this tool —
//! this decomposes, it does not judge.

use std::path::PathBuf;

use clap::{Args, ValueEnum};

use crate::corpus::LevelName;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DecompMode {
    /// Bulk multithreaded encode (the pledged stream's byte-equal twin).
    BulkMt,
    /// Streaming multithreaded encode, 64 KiB output pulls (the matrix
    /// enc-stream shape; unpledged growing-grid jobs).
    StreamMt,
    /// Bulk single-threaded encode (no job boundaries; only the frame-start
    /// costs fire — the reference floor).
    St,
}

#[derive(Args)]
pub struct JobDecompArgs {
    /// Raw input file.
    pub file: PathBuf,
    /// Ladder levels to decompose.
    #[arg(long, value_enum, value_delimiter = ',', default_values_t = vec![LevelName::Opt, LevelName::Ultra])]
    pub level: Vec<LevelName>,
    /// Worker count for the mt modes.
    #[arg(long, default_value_t = 8)]
    pub workers: u32,
    /// Timed iterations per cell (each iteration re-zeros the counters).
    #[arg(long, default_value_t = 3)]
    pub iters: u32,
    /// Encode paths to measure.
    #[arg(long, value_enum, value_delimiter = ',', default_values_t = vec![DecompMode::BulkMt, DecompMode::StreamMt])]
    pub modes: Vec<DecompMode>,
    /// Declare the input size on the stream-mt cells (the pledged stream
    /// shape; bulk-grid jobs, the reach probe staging at the head).
    #[arg(long)]
    pub pledge: bool,
    /// Drive the stream-mt cells through the FFI caller shape instead of the
    /// Read pump: write encoder, 128 KiB continue writes, the payload length
    /// as a srcSizeHint, no pledge (see the matrix enc-feed section).
    #[arg(long)]
    pub hint: bool,
}

pub fn run(args: &JobDecompArgs) {
    #[cfg(not(feature = "job_trace"))]
    {
        let _ = args;
        eprintln!(
            "error: jobdecomp needs the encoder trace hooks; rebuild with `--features job_trace`"
        );
    }
    #[cfg(feature = "job_trace")]
    trace::run_trace(args);
}

#[cfg(feature = "job_trace")]
mod trace {
    use std::{
        fs,
        io::{Read as _, Write as _},
        time::Instant,
    };

    use zstdx::{EncoderOptions, Level, encoding::job_trace};

    use super::{DecompMode, JobDecompArgs};
    use crate::corpus::assert_roundtrip;

    fn ms(ns: u64) -> f64 {
        ns as f64 / 1e6
    }

    fn mib(bytes: u64) -> f64 {
        bytes as f64 / (1024.0 * 1024.0)
    }

    fn encode_bulk(raw: &[u8], level: Level, workers: u32) -> Vec<u8> {
        zstdx::bulk::compress_with(
            raw,
            &EncoderOptions::new(level).checksum(false).workers(workers),
        )
        .unwrap()
    }

    fn encode_stream(raw: &[u8], level: Level, workers: u32, pledge: bool, hint: bool) -> Vec<u8> {
        let mut opts = EncoderOptions::new(level).checksum(false).workers(workers);
        if pledge {
            opts = opts.pledged_size(Some(raw.len() as u64));
        }
        if hint {
            // The FFI caller shape: unpledged, the length only as a hint,
            // 128 KiB continue writes (matrix t6_enc_feed's exact form).
            let opts =
                opts.with_input_shape(zstdx::InputShape::default().with_len(raw.len() as u64));
            let mut enc = zstdx::stream::write::Encoder::with_options(Vec::new(), opts).unwrap();
            for chunk in raw.chunks(128 * 1024) {
                enc.write_all(chunk).unwrap();
            }
            return enc.finish().unwrap();
        }
        let mut enc = zstdx::stream::read::Encoder::with_options(raw, opts).unwrap();
        let mut out = Vec::with_capacity(raw.len() / 4);
        let mut sink = vec![0u8; 64 * 1024];
        loop {
            let n = enc.read(&mut sink).unwrap();
            out.extend_from_slice(&sink[..n]);
            if n == 0 {
                break;
            }
        }
        enc.finish().unwrap();
        out
    }

    fn share(ns: u64, job_ns: u64) -> f64 {
        if job_ns == 0 {
            0.0
        } else {
            100.0 * ns as f64 / job_ns as f64
        }
    }

    fn report(s: &job_trace::Snapshot) {
        let jobs = s.jobs.max(1);
        let rest = s.job_ns.saturating_sub(
            s.prefill_ns + s.reset_ns + s.seed_ns + s.strip_fill_ns + s.lag_fill_ns + s.hash3_ns,
        );
        println!(
            "  strip_fill {:>8.2} ms ({:4.1}% of job, {:>6.1} MiB in {} fills, {:>6.0} MiB/s)  \
             lag_fill {:>7.2} ms ({:4.1}%, {:>6.1} MiB)  seed {:>7.2} ms ({:4.1}%)",
            ms(s.strip_fill_ns),
            share(s.strip_fill_ns, s.job_ns),
            mib(s.strip_fill_bytes),
            s.strip_fill_calls,
            s.strip_fill_bytes as f64 * 1e9 / s.strip_fill_ns.max(1) as f64 / (1024.0 * 1024.0),
            ms(s.lag_fill_ns),
            share(s.lag_fill_ns, s.job_ns),
            mib(s.lag_fill_bytes),
            ms(s.seed_ns),
            share(s.seed_ns, s.job_ns),
        );
        println!(
            "  hash3 {:>10.2} ms ({:4.1}%)  prefill {:>10.2} ms ({:4.1}%)  reset {:>7.2} ms \
             ({:4.1}%)  parse+emit {:>8.2} ms ({:4.1}%)",
            ms(s.hash3_ns),
            share(s.hash3_ns, s.job_ns),
            ms(s.prefill_ns),
            share(s.prefill_ns, s.job_ns),
            ms(s.reset_ns),
            share(s.reset_ns, s.job_ns),
            ms(rest),
            share(rest, s.job_ns),
        );
        println!(
            "  dubt cmp   {:>10} calls  {:>7.2} GiB matched  ({:>6.0} B/call)",
            s.cmp_calls,
            s.cmp_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            if s.cmp_calls == 0 {
                0.0
            } else {
                s.cmp_bytes as f64 / s.cmp_calls as f64
            },
        );
        println!(
            "  head clear {:>7.2} ms ({:4.1}% of job, {:>6.2} ms/job)",
            ms(s.clear_ns),
            share(s.clear_ns, s.job_ns),
            ms(s.clear_ns) / jobs as f64,
        );
        println!(
            "  prefill split: grid_fill {:>7.2} ms ({:4.1}% of job)  seed_scan {:>7.2} ms \
             ({:4.1}%)  gate {:>7.2} ms ({:4.1}%)  ldm {:>7.2} ms ({:4.1}%)  uniform {:>7.2} ms \
             ({:4.1}%)",
            ms(s.grid_fill_ns),
            share(s.grid_fill_ns, s.job_ns),
            ms(s.seed_scan_ns),
            share(s.seed_scan_ns, s.job_ns),
            ms(s.gate_ns),
            share(s.gate_ns, s.job_ns),
            ms(s.ldm_fill_ns),
            share(s.ldm_fill_ns, s.job_ns),
            ms(s.uniform_ns),
            share(s.uniform_ns, s.job_ns),
        );
        println!(
            "  ldm insert run {:>7.2} ms ({:4.1}% of job, {:>4.1}% of ldm)",
            ms(s.ldm_insert_ns),
            share(s.ldm_insert_ns, s.job_ns),
            share(s.ldm_insert_ns, s.ldm_fill_ns),
        );
        println!(
            "  spf build  {:>8.2} ms (caller-side; not in the job sums above — retired builds \
             included)",
            ms(s.spf_build_ns),
        );
        println!(
            "  caller builds: chain pub {:>7.2} ms  feed gen {:>7.2} ms  bal head {:>7.3} ms",
            ms(s.chain_pub_ns),
            ms(s.feed_gen_ns),
            ms(s.bal_head_ns),
        );
        println!(
            "  worker walk: fast prefix {:>7.2} ms (outside the job sums)",
            ms(s.fast_prefix_ns),
        );
        println!(
            "  row build  {:>8.2} ms (caller-side; the reach-band shared strip — not in the job \
             sums above)",
            ms(s.row_build_ns),
        );
        println!(
            "  row adopt: clone {:>7.2} ms  ldm {:>7.2} ms  gate {:>7.2} ms  replay {:>7.2} ms",
            ms(s.row_clone_ns),
            ms(s.row_ldm_ns),
            ms(s.row_gate_ns),
            ms(s.row_replay_ns),
        );
        println!(
            "  probe      {:>8.2} ms (caller-side, pre-jobs; the reach donation's keep/shrink \
             parses and verdict)",
            ms(s.probe_ns),
        );
        println!(
            "  spf split: build ldm {:>7.2} ms  build chain {:>7.2} ms  adopt ldm {:>7.2} ms  \
             adopt chain {:>7.2} ms",
            ms(s.spf_ldm_ns),
            ms(s.spf_chain_ns),
            ms(s.adopt_ldm_ns),
            ms(s.adopt_chain_ns),
        );
        println!(
            "  finish   {:>8.2} ms  settle {:>7.2} (donation wait {:>7.2})  post {:>7.2} ms  \
             drain {:>8.2} ms",
            ms(s.fin_ns),
            ms(s.fin_settle_ns),
            ms(s.don_wait_ns),
            ms(s.fin_post_ns),
            ms(s.fin_drain_ns),
        );
        println!(
            "  wloop: write {:>8.2} ms  chunk {:>7.2} ms ({:>6.1} MiB)  recycle {:>7.2} ms \
             ({:>6.1} MiB in {} calls)  grow {:>7.2} ms ({:>6.1} MiB in {})  quiesce {:>7.2} ms \
             ({} waits)",
            ms(s.wloop_write_ns),
            ms(s.wloop_chunk_ns),
            mib(s.wloop_chunk_bytes),
            ms(s.wloop_recycle_ns),
            mib(s.wloop_recycle_bytes),
            s.wloop_recycle_calls,
            ms(s.wloop_grow_ns),
            mib(s.wloop_grow_bytes),
            s.wloop_grow_calls,
            ms(s.wloop_quiesce_ns),
            s.wloop_quiesce_waits,
        );
        let fixed = s.strip_fill_ns + s.seed_ns + s.reset_ns + s.prefill_ns;
        println!(
            "  per job: fixed {:>7.3} ms of {:>7.3} ms job time ({:4.1}%)  [{} strips / {} jobs]",
            ms(fixed) / jobs as f64,
            ms(s.job_ns) / jobs as f64,
            share(fixed, s.job_ns),
            s.strip_fill_calls,
            jobs,
        );
        println!(
            "  stage split: match {:>8.2} ms ({:4.1}% of job)  entropy {:>8.2} ms ({:4.1}%, \
             {:>6.2} ms/job over {} blocks)  raw emit {:>7.2} ms ({:4.1}%)",
            ms(s.match_ns),
            share(s.match_ns, s.job_ns),
            ms(s.entropy_ns),
            share(s.entropy_ns, s.job_ns),
            ms(s.entropy_ns) / jobs as f64,
            s.entropy_blocks,
            ms(s.emit_raw_ns),
            share(s.emit_raw_ns, s.job_ns),
        );
    }

    fn run_cell(label: &str, raw: &[u8], encode: &mut dyn FnMut() -> Vec<u8>, iters: u32) {
        // Correctness gate before any timing.
        let comp = encode();
        assert_roundtrip(&comp, raw, label);
        println!("cell {label}  size {}", comp.len());

        let mut wall_sum = 0u128;
        let mut acc = job_trace::Snapshot::default();
        for _ in 0..iters {
            job_trace::reset();
            let t0 = Instant::now();
            let comp = encode();
            let wall = t0.elapsed();
            std::hint::black_box(&comp);
            wall_sum += wall.as_nanos();
            let s = job_trace::snapshot();
            println!(
                "  wall {:>8.2} ms   jobs {:>3}   job_sum {:>8.2} ms",
                ms(wall.as_nanos() as u64),
                s.jobs,
                ms(s.job_ns),
            );
            report(&s);
            accumulate(&mut acc, &s);
        }
        let mean_wall = wall_sum / iters as u128;
        println!(
            "  mean wall {:>8.2} ms  ({:>5.0} MiB/s)",
            ms(mean_wall as u64),
            raw.len() as f64 / (1024.0 * 1024.0) / (mean_wall as f64 / 1e9),
        );
        report(&acc);
        println!();
    }

    fn accumulate(acc: &mut job_trace::Snapshot, s: &job_trace::Snapshot) {
        let job_trace::Snapshot {
            jobs,
            pump_ns,
            pump_read_ns,
            pump_calls,
            job_ns,
            prefill_ns,
            reset_ns,
            seed_ns,
            strip_fill_ns,
            strip_fill_bytes,
            strip_fill_calls,
            lag_fill_ns,
            lag_fill_bytes,
            lag_fill_calls,
            hash3_ns,
            hash3_bytes,
            clear_ns,
            grid_fill_ns,
            seed_scan_ns,
            gate_ns,
            uniform_ns,
            ldm_fill_ns,
            ldm_insert_ns,
            spf_build_ns,
            chain_pub_ns,
            feed_gen_ns,
            fast_prefix_ns,
            bal_head_ns,
            row_build_ns,
            row_clone_ns,
            row_ldm_ns,
            row_gate_ns,
            row_replay_ns,
            probe_ns,
            spf_ldm_ns,
            spf_chain_ns,
            adopt_ldm_ns,
            adopt_chain_ns,
            fin_ns,
            fin_settle_ns,
            don_wait_ns,
            fin_post_ns,
            fin_drain_ns,
            cmp_calls,
            cmp_bytes,
            wloop_write_ns,
            wloop_chunk_ns,
            wloop_chunk_bytes,
            wloop_recycle_ns,
            wloop_recycle_bytes,
            wloop_recycle_calls,
            wloop_grow_ns,
            wloop_grow_bytes,
            wloop_grow_calls,
            wloop_quiesce_ns,
            wloop_quiesce_waits,
            match_ns,
            entropy_ns,
            entropy_blocks,
            emit_raw_ns,
        } = s;
        acc.jobs += jobs;
        acc.pump_ns += pump_ns;
        acc.pump_read_ns += pump_read_ns;
        acc.pump_calls += pump_calls;
        acc.job_ns += job_ns;
        acc.spf_build_ns += spf_build_ns;
        acc.chain_pub_ns += chain_pub_ns;
        acc.feed_gen_ns += feed_gen_ns;
        acc.fast_prefix_ns += fast_prefix_ns;
        acc.bal_head_ns += bal_head_ns;
        acc.row_build_ns += row_build_ns;
        acc.row_clone_ns += row_clone_ns;
        acc.row_ldm_ns += row_ldm_ns;
        acc.row_gate_ns += row_gate_ns;
        acc.row_replay_ns += row_replay_ns;
        acc.probe_ns += probe_ns;
        acc.prefill_ns += prefill_ns;
        acc.reset_ns += reset_ns;
        acc.seed_ns += seed_ns;
        acc.strip_fill_ns += strip_fill_ns;
        acc.strip_fill_bytes += strip_fill_bytes;
        acc.strip_fill_calls += strip_fill_calls;
        acc.lag_fill_ns += lag_fill_ns;
        acc.lag_fill_bytes += lag_fill_bytes;
        acc.lag_fill_calls += lag_fill_calls;
        acc.hash3_ns += hash3_ns;
        acc.hash3_bytes += hash3_bytes;
        acc.clear_ns += clear_ns;
        acc.grid_fill_ns += grid_fill_ns;
        acc.seed_scan_ns += seed_scan_ns;
        acc.gate_ns += gate_ns;
        acc.uniform_ns += uniform_ns;
        acc.ldm_fill_ns += ldm_fill_ns;
        acc.ldm_insert_ns += ldm_insert_ns;
        acc.spf_ldm_ns += spf_ldm_ns;
        acc.spf_chain_ns += spf_chain_ns;
        acc.adopt_ldm_ns += adopt_ldm_ns;
        acc.adopt_chain_ns += adopt_chain_ns;
        acc.fin_ns += fin_ns;
        acc.fin_settle_ns += fin_settle_ns;
        acc.don_wait_ns += don_wait_ns;
        acc.fin_post_ns += fin_post_ns;
        acc.fin_drain_ns += fin_drain_ns;
        acc.cmp_calls += cmp_calls;
        acc.cmp_bytes += cmp_bytes;
        acc.wloop_write_ns += wloop_write_ns;
        acc.wloop_chunk_ns += wloop_chunk_ns;
        acc.wloop_chunk_bytes += wloop_chunk_bytes;
        acc.wloop_recycle_ns += wloop_recycle_ns;
        acc.wloop_recycle_bytes += wloop_recycle_bytes;
        acc.wloop_recycle_calls += wloop_recycle_calls;
        acc.wloop_grow_ns += wloop_grow_ns;
        acc.wloop_grow_bytes += wloop_grow_bytes;
        acc.wloop_grow_calls += wloop_grow_calls;
        acc.wloop_quiesce_ns += wloop_quiesce_ns;
        acc.wloop_quiesce_waits += wloop_quiesce_waits;
        acc.match_ns += match_ns;
        acc.entropy_ns += entropy_ns;
        acc.entropy_blocks += entropy_blocks;
        acc.emit_raw_ns += emit_raw_ns;
    }

    fn mode_name(mode: DecompMode) -> &'static str {
        match mode {
            DecompMode::BulkMt => "bulk-mt",
            DecompMode::StreamMt => "stream-mt",
            DecompMode::St => "st",
        }
    }

    pub fn run_trace(args: &JobDecompArgs) {
        let raw = fs::read(&args.file).unwrap();
        let workers = args.workers;
        for mode in &args.modes {
            for name in &args.level {
                let level = name.pair().0;
                let label = format!("{} {}", mode_name(*mode), name.tag());
                match mode {
                    DecompMode::BulkMt => {
                        run_cell(
                            &label,
                            &raw,
                            &mut || encode_bulk(&raw, level, workers),
                            args.iters,
                        );
                    },
                    DecompMode::StreamMt => {
                        let (pledge, hint) = (args.pledge, args.hint);
                        run_cell(
                            &label,
                            &raw,
                            &mut || encode_stream(&raw, level, workers, pledge, hint),
                            args.iters,
                        );
                    },
                    DecompMode::St => {
                        run_cell(
                            &label,
                            &raw,
                            &mut || encode_bulk(&raw, level, 1),
                            args.iters,
                        );
                    },
                }
            }
        }
    }
}

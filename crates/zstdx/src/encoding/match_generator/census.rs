//! Event counters for the fast-family scan census (`scan_census` feature).
//!
//! Every counter is a relaxed atomic incremented once per event, so the
//! census build is meant for one single-threaded block scan, never for timing.
//! [`report`] prints the table; the class totals are paired with callgrind's
//! per-symbol instruction attribution in the documentation.

use core::sync::atomic::{AtomicU64, Ordering};

/// One scan event class. The counter set covers the fast scan's probe,
/// extension, insertion and emission paths; `Debug` supplies the report name.
#[derive(Clone, Copy, Debug)]
pub enum Ev {
    /// `scan_fast!` iterations (two positions each, one at the block tail).
    Pairs,
    /// Pair iterations that ran the single-position tail form.
    TailPairs,
    /// Pair iterations whose pair reached the repcode prefilter.
    RepGate,
    /// The OR-folded repcode prefilter fired.
    RepFold,
    /// The fold's first-position compare hit.
    RepHit0,
    /// The fold's second-position compare hit (arms the second rep probe).
    RepArm1,
    /// Second-position repcode probes that ran the extend.
    RepExt1,
    /// Second-position repcode probes that cleared `MIN_MATCH`.
    RepEmit1,
    /// Job-start seed-offset probes that compared.
    SeedProbe,
    /// Seed-offset probes that emitted.
    SeedEmit,
    /// First-position hash candidates that passed the four-byte prefilter.
    HashProbe0,
    /// First-position extends that cleared the `MIN_ML` bar.
    HashBar0,
    /// First-position emissions.
    HashEmit0,
    /// Second-position hash candidates that passed the four-byte prefilter.
    HashProbe1,
    /// Second-position extends that cleared the `MIN_ML` bar.
    HashBar1,
    /// Second-position emissions.
    HashEmit1,
    /// First-position extend calls.
    Extend0,
    /// Summed first-position forward match lengths.
    Extend0Bytes,
    /// Second-position extend calls (hash and rep probes).
    Extend1,
    /// Summed second-position forward match lengths.
    Extend1Bytes,
    /// Bytes added by backward extension loops.
    BackBytes,
    /// Head-table stores on the scan path (one per probed position).
    InsScan,
    /// Dense-mode miss runs that took the doubled step.
    MissStep2,
    /// Emitted sequences.
    Seqs,
    /// Summed sequence match lengths.
    MlSum,
    /// Summed sequence literal lengths.
    LitSum,
    /// Sequences emitted at `of_value` 1 (repcode emissions).
    RepSeqs,
    /// Sequences emitted at a literal offset.
    OffSeqs,
    /// Emitted matches that ran the fast covered fill.
    CoveredCalls,
    /// Summed covered match lengths.
    CoveredBytes,
    /// Covered-fill head inserts.
    CoveredIns,
    /// Covered matches over 16 bytes (the two-anchor fill form).
    CoveredLong,
    /// Block scans entered.
    Blocks,
    /// Summed forward match length of the repcode probes at the first
    /// position.
    RepHitBytes,
    /// Summed window-index distance from the scanning position back to the
    /// admitted first-position hash candidate.
    HashDist0,
    /// Same for the second position.
    HashDist1,
    /// Pair iterations that fell through both positions to the miss ramp.
    MissPairs,
    /// Summed pair advance in positions (the miss ramp's step included).
    StepSum,
    /// Marker past the last counted class: `COUNTS` sizes off its
    /// discriminant, so a new variant must land above it and the array
    /// follows at compile time instead of indexing out of bounds at
    /// runtime.
    Last,
}

const N: usize = Ev::Last as usize;

static COUNTS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

/// Repcode candidate-distance histogram bounds in window bytes. The buckets
/// separate the offset classes the prefilter's candidate load can hold: L1d
/// resident (32 KiB), L2 resident (1 MiB), and past both.
const REP_DIST_BOUNDS: [u64; 5] = [1 << 10, 1 << 15, 1 << 20, 1 << 23, u64::MAX];

/// Repcode candidate-distance counts, bucketed by [`REP_DIST_BOUNDS`], at the
/// prefilter (every gated pair) and at a first-position repcode hit.
static REP_GATE_DIST: [AtomicU64; REP_DIST_BOUNDS.len()] =
    [const { AtomicU64::new(0) }; REP_DIST_BOUNDS.len()];
static REP_HIT_DIST: [AtomicU64; REP_DIST_BOUNDS.len()] =
    [const { AtomicU64::new(0) }; REP_DIST_BOUNDS.len()];

/// Summed repcode candidate distances of the two classes above.
static REP_GATE_DIST_SUM: AtomicU64 = AtomicU64::new(0);
static REP_HIT_DIST_SUM: AtomicU64 = AtomicU64::new(0);

/// Record one repcode candidate distance of `dist` window bytes, sampled at
/// the prefilter or at a first-position repcode hit.
#[inline]
pub fn rep_dist(dist: u64, hit: bool) {
    let bucket = REP_DIST_BOUNDS.partition_point(|&b| b < dist);
    let (hist, sum) = if hit {
        (&REP_HIT_DIST, &REP_HIT_DIST_SUM)
    } else {
        (&REP_GATE_DIST, &REP_GATE_DIST_SUM)
    };
    hist[bucket].fetch_add(1, Ordering::Relaxed);
    sum.fetch_add(dist, Ordering::Relaxed);
}

/// Add `n` to counter `ev`.
#[inline]
pub fn add(ev: Ev, n: u64) {
    COUNTS[ev as usize].fetch_add(n, Ordering::Relaxed);
}

/// Print every counter with its per-pair and per-sequence mean, then reset.
pub fn report() {
    let get = |ev: Ev| COUNTS[ev as usize].load(Ordering::Relaxed);
    let pairs = get(Ev::Pairs).max(1);
    let seqs = get(Ev::Seqs).max(1);
    std::println!(
        "census blocks={} pairs={} seqs={} meanML={:.2} meanLL={:.2}",
        get(Ev::Blocks),
        get(Ev::Pairs),
        get(Ev::Seqs),
        get(Ev::MlSum) as f64 / seqs as f64,
        get(Ev::LitSum) as f64 / seqs as f64,
    );
    std::println!(
        "census per-pair: tail={:.3} repgate={:.3} repfold={:.3} rephit0={:.3} reparm1={:.3} \
         hashprobe0={:.3} hashbar0={:.3} hashemit0={:.3} hashprobe1={:.3} hashbar1={:.3} \
         hashemit1={:.3} extend0={:.3} extend1={:.3} back={:.3} ins={:.3} miss2={:.3}",
        get(Ev::TailPairs) as f64 / pairs as f64,
        get(Ev::RepGate) as f64 / pairs as f64,
        get(Ev::RepFold) as f64 / pairs as f64,
        get(Ev::RepHit0) as f64 / pairs as f64,
        get(Ev::RepArm1) as f64 / pairs as f64,
        get(Ev::HashProbe0) as f64 / pairs as f64,
        get(Ev::HashBar0) as f64 / pairs as f64,
        get(Ev::HashEmit0) as f64 / pairs as f64,
        get(Ev::HashProbe1) as f64 / pairs as f64,
        get(Ev::HashBar1) as f64 / pairs as f64,
        get(Ev::HashEmit1) as f64 / pairs as f64,
        get(Ev::Extend0) as f64 / pairs as f64,
        get(Ev::Extend1) as f64 / pairs as f64,
        get(Ev::BackBytes) as f64 / pairs as f64,
        get(Ev::InsScan) as f64 / pairs as f64,
        get(Ev::MissStep2) as f64 / pairs as f64,
    );
    std::println!(
        "census means: extend0={:.2} extend1={:.2} seqs/block={:.1} ins/seq={:.2} \
         covered/seq={:.2} coveredins/seq={:.2} coveredlong={:.3} repseq={:.3} offseq={:.3}",
        get(Ev::Extend0Bytes) as f64 / get(Ev::Extend0).max(1) as f64,
        get(Ev::Extend1Bytes) as f64 / get(Ev::Extend1).max(1) as f64,
        get(Ev::Seqs) as f64 / get(Ev::Blocks).max(1) as f64,
        get(Ev::InsScan) as f64 / seqs as f64,
        get(Ev::CoveredBytes) as f64 / seqs as f64,
        get(Ev::CoveredIns) as f64 / seqs as f64,
        get(Ev::CoveredLong) as f64 / get(Ev::CoveredCalls).max(1) as f64,
        get(Ev::RepSeqs) as f64 / seqs as f64,
        get(Ev::OffSeqs) as f64 / seqs as f64,
    );
    std::println!(
        "census probe: dist0={:.1} dist1={:.1} miss/pair={:.3} step/pair={:.2}",
        get(Ev::HashDist0) as f64 / get(Ev::HashProbe0).max(1) as f64,
        get(Ev::HashDist1) as f64 / get(Ev::HashProbe1).max(1) as f64,
        get(Ev::MissPairs) as f64 / pairs as f64,
        get(Ev::StepSum) as f64 / pairs as f64,
    );
    let dist_mean = |hist: &[AtomicU64; REP_DIST_BOUNDS.len()], sum: &AtomicU64| -> f64 {
        let n: u64 = hist.iter().map(|c| c.load(Ordering::Relaxed)).sum();
        sum.load(Ordering::Relaxed) as f64 / n.max(1) as f64
    };
    std::println!(
        "census rep: gate_dist={:.0} hit_dist={:.0} hit_ml={:.2} hit_le_1k={} hit_le_32k={} \
         hit_le_1m={} hit_le_8m={} hit_gt_8m={}",
        dist_mean(&REP_GATE_DIST, &REP_GATE_DIST_SUM),
        dist_mean(&REP_HIT_DIST, &REP_HIT_DIST_SUM),
        get(Ev::RepHitBytes) as f64 / get(Ev::RepHit0).max(1) as f64,
        REP_HIT_DIST[0].load(Ordering::Relaxed),
        REP_HIT_DIST[1].load(Ordering::Relaxed),
        REP_HIT_DIST[2].load(Ordering::Relaxed),
        REP_HIT_DIST[3].load(Ordering::Relaxed),
        REP_HIT_DIST[4].load(Ordering::Relaxed),
    );
    for c in &COUNTS {
        c.store(0, Ordering::Relaxed);
    }
    for c in REP_GATE_DIST.iter().chain(REP_HIT_DIST.iter()) {
        c.store(0, Ordering::Relaxed);
    }
    REP_GATE_DIST_SUM.store(0, Ordering::Relaxed);
    REP_HIT_DIST_SUM.store(0, Ordering::Relaxed);
}

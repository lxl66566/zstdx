//! Event counters for the encoder's scan, row, tree-compare and price
//! attribution (`scan_census` feature).
//!
//! Every counter is a relaxed atomic incremented once per event, so the
//! census build is meant for one single-threaded block scan, never for timing.
//! [`report`] prints the table; the class totals are paired with callgrind's
//! per-line instruction attribution in docs/src/dev/perf/matchers.md ("The
//! scan census harness"), which also records the recipe. A new attribution
//! question belongs in this module rather than in a throwaway patch.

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
    /// Literal bytes copied from the window into the block's staging buffer
    /// (every emitted run plus the block-closing literal tail).
    LitStageBytes,
    /// Literal bytes read by the literal histogram pass.
    LitHistBytes,
    /// Literal bytes read by the Huffman encoder.
    LitEncBytes,
    /// Literal sections emitted as raw bytes (verbatim, header included).
    LitSecRaw,
    /// Literal sections emitted as a fresh Huffman table plus coded streams.
    LitSecCompressed,
    /// Literal sections emitted treeless against the previous block's table.
    LitSecTreeless,
    /// Literal sections emitted as one byte of uniform content.
    LitSecRle,
    /// Literal section bytes on the wire (header, table description and body).
    LitSecBytes,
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
    /// Row-family scans entered (`row_search`, including the lazy steps).
    RowSearches,
    /// Row phase-1 candidates admitted into the collection buffer.
    RowCands,
    /// Collected candidates whose four-byte beat check passed (extend calls).
    RowGates,
    /// Collected candidates that extended the running best.
    RowImproves,
    /// Packed-entry stores through `row_insert` (scan and block-start paths).
    /// Scan-only = this minus [`Ev::RowFill`].
    RowIns,
    /// Packed-entry stores through `row_insert_fill` (covered fill, LDM
    /// catch-up and rep continuation).
    RowFill,
    /// Row-family scan loop iterations (one per `start_matching_row` body
    /// entry; the denominator of the speculation fractions).
    RowSteps,
    /// Loop iterations whose speculated `pos + 1` position the lazy walk
    /// below searched first.
    RowSpecLazy,
    /// Loop iterations that missed the store gate and stepped one position,
    /// so the speculated `pos + 1` position is the next scan position.
    RowSpecStep1,
    /// Loop iterations that missed the store gate and stepped further, so the
    /// shipped `pos + 1` fault does not name the next scan position; a fault
    /// aimed at the ramp step (`pos + step`) would.
    RowSpecStepN,
    /// Loop iterations whose store-gate ramp step is already past one at the
    /// loop top, i.e. the iterations a ramp-target fault would cover, that
    /// then passed the store gate: the ramp fault is wasted there.
    RowSpecRampEmit,
    /// Loop iterations whose segment has at most `SPEC_TAIL_BYTES` left.
    RowSpecTailSteps,
    /// Ramp-class loop iterations (`miss_count >= 3` at the loop top) in the
    /// tail (`RowSpecTailSteps`).
    RowSpecTailRamp,
    /// Ramp-class tail iterations that passed the store gate: the ramp fault
    /// wasted at the segment end.
    RowSpecTailRampEmit,
    /// Loop iterations that passed the store gate (every emission).
    RowEmitSteps,
    /// Emissions whose `rep1_row` continuation returned past the emitted match
    /// end, i.e. whose emit-selected next scan position differs from the
    /// pre-emit `start + ml` fault.
    RowEmitRep1Extend,
    /// DUBT searches entered.
    DubtSearches,
    /// DUBT batch-sort descents (one per unsorted-chain candidate).
    DubtSorts,
    /// `price_of` calls.
    PriceOf,
    /// `pays_for_offset_lit` calls.
    OffsetGate,
    /// `pays_for_offset_lit` calls that rejected the match.
    OffsetGateReject,
    /// Sequence sections whose per-channel table-choice oracle ran.
    TabBlocks,
    /// Bits the heuristic's table choice wrote in those sections (all three
    /// channels, descriptions and the mode byte included).
    TabBaseBits,
    /// Bits the per-channel best candidate writes in the same sections.
    TabBestBits,
    /// Literal sections in the 256..1024 band that took the four-stream form.
    LitBandSections,
    /// Bits the one-stream form saves on those sections (jumptable and
    /// stream tails).
    LitBandSavedBits,
    /// Marker past the last counted class: `COUNTS` sizes off its
    /// discriminant, so a new variant must land above it and the array
    /// follows at compile time instead of indexing out of bounds at
    /// runtime.
    Last,
}

const N: usize = Ev::Last as usize;

static COUNTS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

/// The three DUBT compare sites the Best tier prices.
#[derive(Clone, Copy, Debug)]
pub enum CmpSite {
    /// `insert_dubt1`'s budgeted batch-sort descent.
    Sort,
    /// `find_best_inner`'s sorted descent.
    Descent,
    /// The repcode probe's compare in `find_best_inner`.
    Rep,
}

const CMP_SITES: usize = CmpSite::Rep as usize + 1;

static CMP_CALLS: [AtomicU64; CMP_SITES] = [const { AtomicU64::new(0) }; CMP_SITES];
static CMP_ML: [AtomicU64; CMP_SITES] = [const { AtomicU64::new(0) }; CMP_SITES];
static CMP_START: [AtomicU64; CMP_SITES] = [const { AtomicU64::new(0) }; CMP_SITES];
static CMP_LT4: [AtomicU64; CMP_SITES] = [const { AtomicU64::new(0) }; CMP_SITES];

/// Batch-sort compare-length band upper edges: [0, 4), [4, 8), [8, 16),
/// [16, 32), [32, 64), [64, inf). The open last band has no edge.
const SORT_BOUNDS: [u64; 5] = [4, 8, 16, 32, 64];

const SORT_BANDS: usize = SORT_BOUNDS.len() + 1;

static SORT_BAND: [AtomicU64; SORT_BANDS] = [const { AtomicU64::new(0) }; SORT_BANDS];
static SORT_BYTES: [AtomicU64; SORT_BANDS] = [const { AtomicU64::new(0) }; SORT_BANDS];

/// A compare's position inside its descent: the entry compare against the
/// node the walk starts from, or one of the compares below it. The two
/// classes carry different volume: the entry compare resolves against the
/// fill-time chain predecessor, the deeper ones against the walk's path.
#[derive(Clone, Copy, Debug)]
pub enum StepClass {
    /// The descent's first compare.
    First,
    /// Every later compare of the same descent.
    Later,
}

const STEP_CLASSES: usize = StepClass::Later as usize + 1;
const STEP_N: usize = CMP_SITES * STEP_CLASSES;

/// Step-class counters, flat `[site * STEP_CLASSES + class]`: call count,
/// resolved length, calls past the long edge and their resolved length,
/// and at-limit compares (the compare stopped at the block end).
static STEP_CALLS: [AtomicU64; STEP_N] = [const { AtomicU64::new(0) }; STEP_N];
static STEP_ML: [AtomicU64; STEP_N] = [const { AtomicU64::new(0) }; STEP_N];
static STEP_LONG: [AtomicU64; STEP_N] = [const { AtomicU64::new(0) }; STEP_N];
static STEP_LONG_ML: [AtomicU64; STEP_N] = [const { AtomicU64::new(0) }; STEP_N];
static STEP_END: [AtomicU64; STEP_N] = [const { AtomicU64::new(0) }; STEP_N];

/// Long edge of [`STEP_LONG`]: 64 bytes, the batch-sort band edge.
const STEP_LONG_EDGE: u64 = 64;

/// Record one `site` compare of resolved length `ml` at `class`; `at_end`
/// marks a compare that stopped at its limit.
#[inline]
pub fn step(site: CmpSite, class: StepClass, ml: u64, at_end: bool) {
    let k = site as usize * STEP_CLASSES + class as usize;
    STEP_CALLS[k].fetch_add(1, Ordering::Relaxed);
    STEP_ML[k].fetch_add(ml, Ordering::Relaxed);
    if ml > STEP_LONG_EDGE {
        STEP_LONG[k].fetch_add(1, Ordering::Relaxed);
        STEP_LONG_ML[k].fetch_add(ml, Ordering::Relaxed);
    }
    if at_end {
        STEP_END[k].fetch_add(1, Ordering::Relaxed);
    }
}

/// Band of a batch-sort compare of resolved length `ml`. A compare resolving
/// exactly on an edge belongs to the upper band, which matches the half-open
/// documentation above.
fn sort_band(ml: u64) -> usize {
    SORT_BOUNDS.partition_point(|&b| b <= ml)
}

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

/// Record one `site` compare of resolved length `ml` starting from the
/// inherited prefix `start`.
#[inline]
pub fn cmp(site: CmpSite, ml: u64, start: u64) {
    let i = site as usize;
    CMP_CALLS[i].fetch_add(1, Ordering::Relaxed);
    CMP_ML[i].fetch_add(ml, Ordering::Relaxed);
    CMP_START[i].fetch_add(start, Ordering::Relaxed);
    if ml < 4 {
        CMP_LT4[i].fetch_add(1, Ordering::Relaxed);
    }
    if matches!(site, CmpSite::Sort) {
        let band = sort_band(ml);
        SORT_BAND[band].fetch_add(1, Ordering::Relaxed);
        SORT_BYTES[band].fetch_add(ml, Ordering::Relaxed);
    }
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
         repext1={:.3} repemit1={:.3} seedprobe={:.3} seedemit={:.3} hashprobe0={:.3} \
         hashbar0={:.3} hashemit0={:.3} hashprobe1={:.3} hashbar1={:.3} hashemit1={:.3} \
         extend0={:.3} extend1={:.3} back={:.3} ins={:.3} miss2={:.3}",
        get(Ev::TailPairs) as f64 / pairs as f64,
        get(Ev::RepGate) as f64 / pairs as f64,
        get(Ev::RepFold) as f64 / pairs as f64,
        get(Ev::RepHit0) as f64 / pairs as f64,
        get(Ev::RepArm1) as f64 / pairs as f64,
        get(Ev::RepExt1) as f64 / pairs as f64,
        get(Ev::RepEmit1) as f64 / pairs as f64,
        get(Ev::SeedProbe) as f64 / pairs as f64,
        get(Ev::SeedEmit) as f64 / pairs as f64,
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
    let staged = get(Ev::LitStageBytes);
    let sections = get(Ev::LitSecRaw)
        + get(Ev::LitSecCompressed)
        + get(Ev::LitSecTreeless)
        + get(Ev::LitSecRle);
    // Literal sections are the per-block denominator: the fast-row `Blocks`
    // counter does not run on the row and chain rows.
    let sections_f = sections.max(1) as f64;
    std::println!(
        "census lit: stage/section={:.0} stage/seq={:.2} hist/section={:.0} enc/section={:.0} \
         bytes/section={:.0} sections raw={} huff={} treeless={} rle={}",
        staged as f64 / sections_f,
        staged as f64 / seqs as f64,
        get(Ev::LitHistBytes) as f64 / sections_f,
        get(Ev::LitEncBytes) as f64 / sections_f,
        get(Ev::LitSecBytes) as f64 / sections_f,
        get(Ev::LitSecRaw),
        get(Ev::LitSecCompressed),
        get(Ev::LitSecTreeless),
        get(Ev::LitSecRle),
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
    let row_searches = get(Ev::RowSearches).max(1);
    let row_ins = get(Ev::RowIns);
    let row_fill = get(Ev::RowFill);
    std::println!(
        "census row: searches={} cands={} cands/search={:.2} gates/search={:.3} \
         improves/search={:.3} ins={} fill={} scan_ins/search={:.3} fill/scan={:.2}",
        get(Ev::RowSearches),
        get(Ev::RowCands),
        get(Ev::RowCands) as f64 / row_searches as f64,
        get(Ev::RowGates) as f64 / row_searches as f64,
        get(Ev::RowImproves) as f64 / row_searches as f64,
        row_ins,
        row_fill,
        row_ins.saturating_sub(row_fill) as f64 / row_searches as f64,
        row_fill as f64 / row_ins.saturating_sub(row_fill).max(1) as f64,
    );
    let row_steps = get(Ev::RowSteps).max(1);
    let spec_lazy = get(Ev::RowSpecLazy);
    let spec_step1 = get(Ev::RowSpecStep1);
    let spec_stepn = get(Ev::RowSpecStepN);
    let spec_ramp_emit = get(Ev::RowSpecRampEmit);
    let tail_steps = get(Ev::RowSpecTailSteps);
    let tail_ramp = get(Ev::RowSpecTailRamp);
    let tail_ramp_emit = get(Ev::RowSpecTailRampEmit);
    let emits = get(Ev::RowEmitSteps);
    std::println!(
        "census spec: steps={} used={:.3} lazy={:.3} step1={:.3} gone={:.3} ramp={:.3} \
         ramp_emit={:.3}",
        get(Ev::RowSteps),
        (spec_lazy + spec_step1) as f64 / row_steps as f64,
        spec_lazy as f64 / row_steps as f64,
        spec_step1 as f64 / row_steps as f64,
        spec_stepn as f64 / row_steps as f64,
        (spec_stepn + spec_ramp_emit) as f64 / row_steps as f64,
        spec_ramp_emit as f64 / (spec_stepn + spec_ramp_emit).max(1) as f64,
    );
    std::println!(
        "census tail: steps={} tail={:.3} tail_ramp={:.3} tail_ramp_emit={:.3} \
         body_ramp_emit={:.3} emits={} emit_ext={:.3}",
        tail_steps,
        tail_steps as f64 / row_steps as f64,
        tail_ramp as f64 / tail_steps.max(1) as f64,
        tail_ramp_emit as f64 / tail_ramp.max(1) as f64,
        (spec_ramp_emit - tail_ramp_emit) as f64
            / (spec_stepn + spec_ramp_emit)
                .saturating_sub(tail_ramp)
                .max(1) as f64,
        emits,
        get(Ev::RowEmitRep1Extend) as f64 / emits.max(1) as f64,
    );
    let dubt_searches = get(Ev::DubtSearches).max(1);
    let site_mean = |site: CmpSite| -> (f64, f64) {
        let i = site as usize;
        let calls = CMP_CALLS[i].load(Ordering::Relaxed).max(1);
        (
            CMP_ML[i].load(Ordering::Relaxed) as f64 / calls as f64,
            CMP_START[i].load(Ordering::Relaxed) as f64 / calls as f64,
        )
    };
    let (sort_ml, sort_start) = site_mean(CmpSite::Sort);
    let (desc_ml, desc_start) = site_mean(CmpSite::Descent);
    let (rep_ml, rep_start) = site_mean(CmpSite::Rep);
    std::println!(
        "census dubt: searches={} sorts/search={:.3} desc/search={:.3} rep/search={:.3}",
        get(Ev::DubtSearches),
        get(Ev::DubtSorts) as f64 / dubt_searches as f64,
        CMP_CALLS[CmpSite::Descent as usize].load(Ordering::Relaxed) as f64 / dubt_searches as f64,
        CMP_CALLS[CmpSite::Rep as usize].load(Ordering::Relaxed) as f64 / dubt_searches as f64,
    );
    std::println!(
        "census cmp: sortcmp/search={:.3} sort ml={sort_ml:.2} start={sort_start:.2} \
         verified={:.2} lt4={} desc ml={desc_ml:.2} start={desc_start:.2} lt4={} rep \
         ml={rep_ml:.2} start={rep_start:.2}",
        CMP_CALLS[CmpSite::Sort as usize].load(Ordering::Relaxed) as f64 / dubt_searches as f64,
        sort_ml - sort_start,
        CMP_LT4[CmpSite::Sort as usize].load(Ordering::Relaxed),
        CMP_LT4[CmpSite::Descent as usize].load(Ordering::Relaxed),
    );
    std::println!(
        "census sort: bands={}/{}/{}/{}/{}/{} bytes={}/{}/{}/{}/{}/{}",
        SORT_BAND[0].load(Ordering::Relaxed),
        SORT_BAND[1].load(Ordering::Relaxed),
        SORT_BAND[2].load(Ordering::Relaxed),
        SORT_BAND[3].load(Ordering::Relaxed),
        SORT_BAND[4].load(Ordering::Relaxed),
        SORT_BAND[5].load(Ordering::Relaxed),
        SORT_BYTES[0].load(Ordering::Relaxed),
        SORT_BYTES[1].load(Ordering::Relaxed),
        SORT_BYTES[2].load(Ordering::Relaxed),
        SORT_BYTES[3].load(Ordering::Relaxed),
        SORT_BYTES[4].load(Ordering::Relaxed),
        SORT_BYTES[5].load(Ordering::Relaxed),
    );
    for site in [CmpSite::Sort, CmpSite::Descent] {
        let base = site as usize * STEP_CLASSES;
        let first = base + StepClass::First as usize;
        let later = base + StepClass::Later as usize;
        std::println!(
            "census step {site:?}: first={}/{} long={}/{} later={}/{} long={}/{} end={}",
            STEP_CALLS[first].load(Ordering::Relaxed),
            STEP_ML[first].load(Ordering::Relaxed),
            STEP_LONG[first].load(Ordering::Relaxed),
            STEP_LONG_ML[first].load(Ordering::Relaxed),
            STEP_CALLS[later].load(Ordering::Relaxed),
            STEP_ML[later].load(Ordering::Relaxed),
            STEP_LONG[later].load(Ordering::Relaxed),
            STEP_LONG_ML[later].load(Ordering::Relaxed),
            STEP_END[first].load(Ordering::Relaxed) + STEP_END[later].load(Ordering::Relaxed),
        );
    }
    std::println!(
        "census price: price_of={} gate={} gate_reject={}",
        get(Ev::PriceOf),
        get(Ev::OffsetGate),
        get(Ev::OffsetGateReject),
    );
    let tab_blocks = get(Ev::TabBlocks).max(1);
    let (tab_base, tab_best) = (get(Ev::TabBaseBits), get(Ev::TabBestBits));
    std::println!(
        "census tab: blocks={} base={} best={} gap={} gap/block={:.2}",
        get(Ev::TabBlocks),
        tab_base,
        tab_best,
        tab_base.saturating_sub(tab_best),
        tab_base.saturating_sub(tab_best) as f64 / tab_blocks as f64,
    );
    std::println!(
        "census litband: sections={} saved_bits={}",
        get(Ev::LitBandSections),
        get(Ev::LitBandSavedBits),
    );
    for c in &COUNTS {
        c.store(0, Ordering::Relaxed);
    }
    for c in CMP_CALLS
        .iter()
        .chain(CMP_ML.iter())
        .chain(CMP_START.iter())
        .chain(CMP_LT4.iter())
        .chain(SORT_BAND.iter())
        .chain(SORT_BYTES.iter())
        .chain(STEP_CALLS.iter())
        .chain(STEP_ML.iter())
        .chain(STEP_LONG.iter())
        .chain(STEP_LONG_ML.iter())
        .chain(STEP_END.iter())
    {
        c.store(0, Ordering::Relaxed);
    }
    for c in REP_GATE_DIST.iter().chain(REP_HIT_DIST.iter()) {
        c.store(0, Ordering::Relaxed);
    }
    REP_GATE_DIST_SUM.store(0, Ordering::Relaxed);
    REP_HIT_DIST_SUM.store(0, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::sort_band;

    /// Each documented edge and its neighbours, including the open top band.
    #[test]
    fn sort_band_splits_on_its_upper_edges() {
        let cases = [
            (0, 0),
            (3, 0),
            (4, 1),
            (7, 1),
            (8, 2),
            (15, 2),
            (16, 3),
            (31, 3),
            (32, 4),
            (63, 4),
            (64, 5),
            (65, 5),
            (u64::MAX, 5),
        ];
        for (ml, want) in cases {
            assert_eq!(sort_band(ml), want, "ml={ml}");
        }
    }
}

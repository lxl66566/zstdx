//! Multithreaded slice compression: one frame assembled from independent
//! overlap jobs.
//!
//! The input is split into jobs; each job compresses its byte range with the
//! pooled slice machinery while borrowing a strip of the preceding job as
//! match history (`adopt_window` plus `prefill_window`, so
//! the strip's positions actually sit in the search tables), keeping the
//! assembled output a single regular zstd frame. Two invariants make the
//! jobs independent of each other (mirroring libzstd's zstdmt):
//! - every job starts from reset entropy tables, so its first block is fully self-describing (no
//!   Repeat modes across a job boundary);
//! - every job except the first gates repcode references until three literal-offset sequences have
//!   rewritten the repeated-offset history (see [`MatchGeneratorDriver::gate_repcodes`]): the
//!   decoder's history at a job boundary is unknown, but each literal offset shifts it down one
//!   slot, so after three of them the matcher and decoder agree again.
//!
//! The frame checksum is hashed over the whole input on the calling thread
//! while the jobs run, and the ordered assembly appends each job's blocks as
//! soon as they land, overlapping the final copy with the late jobs.

use alloc::vec::Vec;
use core::{
    ops::Range,
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
use std::sync::{Arc, Mutex};

use super::{
    Matcher,
    block_enc::{BlockSink, JobOut},
    checksum::SliceChecksum,
    compress_fastest, far_screen,
    frame_compressor::{
        CompressState, JobSpf, compress_job_blocks_with, new_owned_state, new_slice_state,
        reset_slice_state_mode, reset_slice_state_mode_bal, return_pooled_slice_state,
        return_slice_state, take_pooled_slice_state, take_pooled_slice_state_unreset,
        take_slice_state, take_slice_state_unreset,
    },
    frame_header::FrameHeader,
    ldm::{LdmSeq, LdmState},
    match_generator::{
        BALANCED_ROW_REACH, BALANCED_STORE_HEAD_SPAN, BT_DOMAIN_DENSE_SPAN, BalancedStore,
        BtDomain, LDM_FULL_WINDOW, LdmArming, LdmPrefixSnapshot, MatchGeneratorDriver,
        OptStripFill, RowStripTables, SHARED_PREFILL_STRIDE, SPF_MIN_PREFIX, SPF_SEG,
        SharedRowStripGate, SharedStripEntry, SharedStripPublish, StripSnapshot,
        await_shared_strip_demand, balanced_store, bt_domain_class_frame, ldm_head_parses,
        publish_row_strip_snapshot, publish_row_strip_snapshot_move,
    },
    reach_probe,
};
use crate::{
    Level,
    common::{MAX_BLOCK_SIZE, monitor::Monitor},
};

/// Below this size the thread spawn and the ordered assembly cost more than
/// the parallelism saves.
const MIN_MT_INPUT: usize = 2 * 1024 * 1024;

// The calling thread's resident row-strip snapshot spare (see
// `RowStripTables`): the last frame's unused spare pair, kept so the next
// armed frame's first boundary snapshot reuses its faulted mapping.
std::thread_local! {
    static SHARED_ROW_SPARE: core::cell::RefCell<Option<RowStripTables>> =
        const { core::cell::RefCell::new(None) };
}

/// Take the calling thread's resident snapshot spare, when a previous armed
/// frame left one.
pub(crate) fn take_shared_row_spare() -> Option<RowStripTables> {
    SHARED_ROW_SPARE.with(|s| s.borrow_mut().take())
}

/// Keep the calling thread's resident snapshot spare for the next armed
/// frame's first boundary.
pub(crate) fn put_shared_row_spare(spare: RowStripTables) {
    SHARED_ROW_SPARE.with(|s| *s.borrow_mut() = Some(spare));
}

/// Release the calling thread's resident snapshot spare (test pool gate).
#[cfg(test)]
pub(crate) fn clear_row_strip_spare_for_tests() {
    SHARED_ROW_SPARE.with(|s| s.borrow_mut().take());
}

/// Job size floor: smaller jobs multiply the strip duplication without
/// improving load balance.
pub(crate) const MIN_JOB_SIZE: usize = 1024 * 1024;
/// Job size ceiling: a huge known input would otherwise scale the job size
/// and with it the streaming burst buffer (which holds a whole burst) into
/// memory failure. libzstd's zstdmt caps its job size the same way.
pub(crate) const MAX_JOB_SIZE: usize = 1024 * 1024 * 1024;
/// The capture grid's job-size ceiling (see `capture_grid`): keeps huge
/// capture-class inputs finely gridded instead of growing one job per
/// eighth of the input forever. Shared by the open-length stream capture
/// lattice (see `encoder_mt`'s `JobGrid::Capture`), whose bands double up
/// to it.
pub(crate) const CAPTURE_JOB_CAP: u64 = 16 * 1024 * 1024;

/// Job size for an input of `len` bytes at `workers` threads: twice as many
/// jobs as workers keeps the tail balanced, the floor keeps the strip
/// duplication negligible and scales with the level's strip (the search
/// domain the jobs prefill — never a wider history span), and the ceiling
/// bounds the buffering. The bulk and streaming mt paths share this so a
/// pledged stream matches the bulk output byte for byte.
pub(crate) fn job_size_for(len: u64, workers: u32, strip: usize) -> usize {
    debug_assert!(workers >= 2);
    len.div_ceil(workers as u64 * 2)
        .max(MIN_JOB_SIZE.max(strip) as u64)
        .min(MAX_JOB_SIZE as u64) as usize
}

/// The btlazy rows' (the Best family, levels 13-15) MT job size, R85:
/// pinned at four of the row's search domains — 16 MiB at the sparse wide
/// 4 MiB chain reach and 8 MiB at the compare-volume class's 2 MiB reach
/// — worker-independent like the capture grids, so the frame bytes no
/// longer key on the worker count. The worker-scaled ladder ran
/// dll100 best bulk-mt8 as a two-wave 16x6.25 MiB grid; the pinned
/// 7x16 MiB one-wave grid reads 2516-2932 ms against its 4023 at 1.3%
/// smaller size, and dll32 best (with the job LDM bar fixed, see
/// `ldm_min_window`) collapsed from 3261 to 632-710 ms at -6.6% size,
/// the two 16 MiB jobs paying 8.6 GiB of DUBT compares against the
/// 8-job grid's 286 GiB. Ultra and opt keep the stock formula: R85's
/// grid found no cell dominating their baselines (dll100 ultra's wall
/// winners cost +2.9% size, its size winners +13-26% wall; dll32's
/// apparent overlap wins were the LDM-disarm defect showing through).
pub(crate) fn btlazy_job_size(strip: usize) -> usize {
    (strip * 4).clamp(MIN_JOB_SIZE, MAX_JOB_SIZE)
}

/// The open opt rows' pinned job size on the tiled sparse-wide class: two
/// of the row's tree-fill strips (`opt_tree_strip` — one ring on the
/// non-ultra rows, the full domain on the ultra rows). A job body of one
/// fill strip keeps the crossing amortized over at least one strip of new
/// input while the worker-independent lattice stays coarse enough for the
/// 32 MiB class to drop the sub-strip finish-tail jobs.
pub(crate) fn opt_pinned_job_size(tree_strip: usize) -> usize {
    (tree_strip * 2).clamp(MIN_JOB_SIZE, MAX_JOB_SIZE)
}

/// The btlazy rows' MT job size once the frame head is resolved, R147:
/// one equal segment per worker unless the frame's job strips carry the
/// tile class the pinned grid's amortization serves. Equal segments fill
/// the prose, json and real-JSON Best pool (mt8: textreal 19 to 34 MiB/s,
/// jsonreal 48 to 132, json 78 to 373), but a twin-dense `Dense` head's
/// 441 KiB tile period sits inside every segment, so each job pays the
/// DUBT tree's cold sort over its own strip: `text.l13` reads 196 to 127
/// MiB/s on its 620 KB frame, and the far screen reads 6,107 twins over
/// its 4 MiB head sample against textreal's 277. The pin therefore stands
/// on heads whose 4 MiB sample fills the far screen's twin bar, on the
/// deep-LDM class whose jobs cold-fill the 64 MiB row window, and below
/// the screen's sample span where no density verdict exists.
///
/// `head` is a frame prefix at least the far screen's sample span (the
/// screen clamps inside); `deep_ldm` is [`deep_ldm_band`]'s verdict for
/// the frame. The open stream's growing grid takes the same pin on the
/// twin-dense `Dense` class (see `encoder_mt`'s `resolve_bt_domain`), and
/// its deep band resolves onto this pin (see `resolve_deep_ldm`).
pub(crate) fn btlazy_job_size_for(
    len: u64,
    workers: u32,
    strip: usize,
    domain: BtDomain,
    head: &[u8],
    deep_ldm: bool,
) -> usize {
    debug_assert!(workers >= 2);
    let pin = btlazy_job_size(strip);
    let head = &head[..head.len().min(far_screen::SCREEN_SPAN)];
    if deep_ldm
        || len < far_screen::SCREEN_SPAN as u64
        || (matches!(domain, BtDomain::Dense | BtDomain::DenseCompare)
            && far_screen::far_twin_density(head))
    {
        return pin;
    }
    pin.min(len.div_ceil(workers as u64).max(MIN_JOB_SIZE as u64) as usize)
}

/// [`job_size_for`] with the btlazy rows' pinned grid (see
/// [`btlazy_job_size`]) before the frame head is resolved: the
/// constructor's grid, which [`btlazy_job_size_for`] re-cuts once the
/// head's density verdict is staged. The bulk and pledged-stream paths
/// agree on the resolved grid, so their frames stay byte-identical.
pub(crate) fn job_size_for_level_pin(level: Level, len: u64, workers: u32, strip: usize) -> usize {
    if MatchGeneratorDriver::btlazy_row(level) {
        btlazy_job_size(strip)
    } else {
        job_size_for(len, workers, strip)
    }
}

/// [`job_size_for_level_pin`] at the resolved head: the btlazy rows take
/// [`btlazy_job_size_for`], every other row keeps the worker-scaled grid.
pub(crate) fn job_size_for_level(
    level: Level,
    len: u64,
    workers: u32,
    strip: usize,
    domain: BtDomain,
    head: &[u8],
    deep_ldm: bool,
) -> usize {
    if MatchGeneratorDriver::btlazy_row(level) {
        btlazy_job_size_for(len, workers, strip, domain, head, deep_ldm)
    } else {
        job_size_for(len, workers, strip)
    }
}

/// The encoder's exact MT job size for an input, with the strip the level
/// implies — dev tooling (`emitframe`/`piecepipe`) cuts its analysis
/// pieces at these boundaries, so it must not re-derive the formula.
/// Hidden: not API-stable.
#[doc(hidden)]
pub fn mt_job_size_for(
    len: u64,
    workers: u32,
    level: Level,
    shape: crate::InputShape,
    head: &[u8],
) -> usize {
    // The frame's reach probe result (see reach_probe) decides the strip
    // with it, with the wide-head stand-down mirrored so the analysis
    // grid is the one the encoder actually runs (the prediction resolves
    // the same Keep the probe measures on every measured class).
    let choice = if head_predicts_keep(head) {
        reach_probe::ReachChoice::Keep
    } else {
        reach_probe::probe_reach_choice(head, level, shape)
    };
    let bt_domain = bt_domain_class_frame(
        &head[..head.len().min(BT_DOMAIN_DENSE_SPAN)],
        head,
        level,
        shape,
        crate::LdmMode::Auto,
        LdmArming::Job,
    );
    let strip = MatchGeneratorDriver::strip_for_choice(level, shape, choice, bt_domain) as usize;
    // Capture frames pin the grid at the reach floor (worker-independent
    // — see `capture_grid`); the analysis tools must cut at the grid the
    // encoder actually runs. `head` is the whole input (the screen clamps
    // its own span).
    let fast_window = far_screen::mt_capture_window(level, shape, head);
    // The analysis tools model the stock (Auto) frame.
    let deep_ldm = deep_ldm_band(level, shape, choice, head, crate::LdmMode::Auto).is_some();
    capture_grid(
        len,
        level,
        shape,
        choice,
        head,
        fast_window,
        crate::LdmMode::Auto,
    )
    .unwrap_or_else(|| {
        job_size_for_level(level, len, workers.max(2), strip, bt_domain, head, deep_ldm)
    })
}

/// The encoder's exact MT job overlap for an input (the history span below
/// its start a job's matcher may reference): the stock strip, or the
/// widened window of the capture/deep-LDM/opt-feed classes. Mirrors
/// `compress_slice_mt`'s `job_overlap` derivation for the no-dictionary,
/// `LdmMode::Auto` frame the analysis tools model — like
/// [`mt_job_size_for`], dev tooling must not re-derive the schedule.
/// `head` is the whole input (the screens clamp their own spans).
/// Hidden: not API-stable.
#[doc(hidden)]
pub fn mt_job_overlap_for(
    len: u64,
    workers: u32,
    level: Level,
    shape: crate::InputShape,
    head: &[u8],
) -> usize {
    let choice = if head_predicts_keep(head) {
        reach_probe::ReachChoice::Keep
    } else {
        reach_probe::probe_reach_choice(head, level, shape)
    };
    let bt_domain = bt_domain_class_frame(
        &head[..head.len().min(BT_DOMAIN_DENSE_SPAN)],
        head,
        level,
        shape,
        crate::LdmMode::Auto,
        LdmArming::Job,
    );
    let strip = MatchGeneratorDriver::strip_for_choice(level, shape, choice, bt_domain) as usize;
    let fast_window = far_screen::mt_capture_window(level, shape, head);
    let deep_ldm = deep_ldm_band(level, shape, choice, head, crate::LdmMode::Auto);
    let job_size = capture_grid(
        len,
        level,
        shape,
        choice,
        head,
        fast_window,
        crate::LdmMode::Auto,
    )
    .unwrap_or_else(|| {
        job_size_for_level(
            level,
            len,
            workers.max(2),
            strip,
            bt_domain,
            head,
            deep_ldm.is_some(),
        )
    });
    let n_jobs = len.div_ceil(job_size as u64) as usize;
    let spf = choice == reach_probe::ReachChoice::Keep
        && plan_prefix_ldm(
            head,
            level,
            shape,
            choice,
            job_size,
            n_jobs,
            fast_window,
            crate::LdmMode::Auto,
        )
        .is_some();
    let capture_window = spf
        .then(|| MatchGeneratorDriver::prefix_ldm_window(level, shape, choice).or(fast_window))
        .flatten();
    let opt_feed = if n_jobs > 1 {
        opt_ldm_feed_band(level, shape, choice, head, crate::LdmMode::Auto)
    } else {
        None
    };
    deep_ldm
        .or(capture_window)
        .or(opt_feed)
        .map_or(strip, |w| w as usize)
}

/// The frame-continuous match window for a frame (the row's clamped
/// window, `MatchGeneratorDriver`'s `window_size`): the reach a
/// single-threaded frame's matcher has below any position, as opposed to
/// an MT job's [`mt_job_overlap_for`] domain. Hidden: not API-stable.
#[doc(hidden)]
pub fn mt_frame_window_for(level: Level, shape: crate::InputShape) -> u64 {
    MatchGeneratorDriver::window_size_for(level, shape)
}

/// The frame's dense search strip (`MatchGeneratorDriver::strip_for_choice`
/// under the frame's own reach-probe verdict): the span a frame-continuous
/// encoder indexes densely below any position. Wider matches exist only
/// through the LDM's sparse twin screen, which a dense probe cannot price.
/// `head` is the whole input (the screens clamp their own spans).
/// Hidden: not API-stable.
#[doc(hidden)]
pub fn mt_frame_strip_for(level: Level, shape: crate::InputShape, head: &[u8]) -> u64 {
    let choice = if head_predicts_keep(head) {
        reach_probe::ReachChoice::Keep
    } else {
        reach_probe::probe_reach_choice(head, level, shape)
    };
    let bt_domain = bt_domain_class_frame(
        &head[..head.len().min(BT_DOMAIN_DENSE_SPAN)],
        head,
        level,
        shape,
        crate::LdmMode::Auto,
        LdmArming::Job,
    );
    MatchGeneratorDriver::strip_for_choice(level, shape, choice, bt_domain)
}

/// Compress `src` into one frame using up to `workers` threads.
///
/// Falls back to the single-threaded slice path (byte-identical to
/// [`super::compress_slice_to_vec` modulo the checksum flag`) when the input
/// is too small, only one worker is requested, the level stores raw blocks,
/// or the process has a single usable core.
///
/// `declared` is the caller's header content-size declaration: the fallback
/// slice frame carries it as given, while the job path defaults an absent
/// declaration to the input size (the whole input is known here, so the
/// decoders preallocate exactly and the parallel decode path can partition
/// up front — the fallback's smaller frames never profit from it).
///
/// `ldm_mode` is the frame's explicit LDM switch (see [`crate::LdmMode`]),
/// carried into every job and the fallback alike: `Auto` keeps the job
/// model's own arming exactly; `Disable` stands the whole capture lattice
/// down (no far screen, no pinned grid, no shared prefix fill, no header
/// window raise) and disarms LDM in every job including the dictionary
/// seed; `Enable` rides the window the caller raised and forces the far
/// source on in every job, the capture classes keeping their own bars.
// One dispatch entry over the full parameter matrix; the mode arms read
// clearer inline than split behind helpers.
#[allow(clippy::too_many_lines)]
pub fn compress_slice_mt(
    src: &[u8],
    level: Level,
    checksum: bool,
    workers: u32,
    window_log: Option<u32>,
    declared: Option<u64>,
    dict: Option<&Arc<super::dictionary::EncDictionary>>,
    ldm_mode: crate::LdmMode,
) -> Vec<u8> {
    let checksum = checksum && cfg!(feature = "hash");
    if workers < 2
        || src.len() < MIN_MT_INPUT
        || level == Level::Uncompressed
        || std::thread::available_parallelism().map_or(true, |n| n.get() < 2)
    {
        return st_fallback(src, level, checksum, window_log, declared, dict, ldm_mode);
    }

    // Twice as many jobs as workers keeps the tail balanced; the floor keeps
    // the strip duplication negligible, and scales with the level's strip
    // so deep-search levels don't pay it per job.
    let shape = crate::InputShape {
        len: Some(src.len() as u64),
        window_log,
    };
    // The dense matchers' domain as strip: the strip is fully indexed (see
    // `prefill_window`), so matches reach across job borders as far as the
    // dense search does. A shorter strip caps the ratio at repeats that
    // fit inside it — the text corpus's ~800K period against a 1 MiB window
    // collapsed the multithreaded ratio by an order of magnitude. LDM rows
    // decouple the two (a wide frame window for far reach, a narrow strip):
    // a full-window strip would scale the job floor with the LDM reach and
    // starve parallelism.
    let window = header_window(
        level,
        shape,
        src.len() as u64,
        window_log,
        dict.map(|v| &**v),
    );
    // The fast rows' far-class capture window (R21): resolved from the
    // same head sample the frame-continuous entries screen — None for
    // every chain row (strategy-checked before any screen work runs).
    // Dictionary frames screen the same sample (R54): the verdict is a
    // pure function of the source bytes the jobs>0 strips borrow, so the
    // capture stays byte-safe with the dict seed confined to job zero's
    // owned window (which the donation and shared-fill schedules never
    // touch — job zero runs the dictionary path below on the armed grid
    // like on the stock one). The screen runs under Auto only: Disable
    // stands the far class down outright, and Enable's per-job forcing
    // already carries the far source at the raised window — whose widened
    // fast-row strip (the mid-size band) is past the capture grid's
    // ceiling, a schedule the SelfFill lattice cannot grid anyway.
    let fast_window = if ldm_mode == crate::LdmMode::Auto {
        far_screen::mt_capture_window(level, shape, src)
    } else {
        None
    };
    let head = &src[..src.len().min(MAX_BLOCK_SIZE as usize)];
    let ReachGate {
        choice,
        donation,
        mut keep_plan,
        donation_prefix,
    } = resolve_reach_gate(
        src,
        level,
        shape,
        workers,
        head,
        fast_window,
        dict,
        ldm_mode,
    );

    let donated = donation.is_some();
    let donation = Mutex::new(donation);
    // The btlazy rows' domain class, resolved once from the frame's head
    // before any schedule reads the domain (the ST entry's own resolution
    // reads the same span at its first matching entry): every job carries
    // the frame's class, so a job never resolves the verdict from its
    // strip window — a strip tail samples content the frame head never
    // promised — and the strip-keyed grid below runs the resolved class's
    // own geometry. Dictionary frames keep the never-resolve default the
    // ST dictionary path holds.
    let bt_domain = if dict.is_some() || !(13..=15).contains(&level.as_i32()) {
        BtDomain::Far
    } else {
        bt_domain_class_frame(
            &head[..head.len().min(BT_DOMAIN_DENSE_SPAN)],
            src,
            level,
            shape,
            ldm_mode,
            LdmArming::Job,
        )
    };
    // The opt rows' MT strip tree-fill bound (see `OptStripFill`): the frame
    // head's far-twin density, resolved before any job posts so every job
    // and both entries take the same verdict. Only the rows whose two bounds
    // differ scan the head, so every other row reads `Ring` for free.
    let opt_fill = MatchGeneratorDriver::opt_strip_fill(level, src);
    // The stock strip: the search domain the plain jobs prefill, the plain
    // grid's floor and the fallback job history. The banded classes widen
    // the history below (`job_overlap`); the grid stays the strip's or the
    // capture lattice's own pin.
    let strip = MatchGeneratorDriver::strip_for_choice(level, shape, choice, bt_domain) as usize;
    let capture = capture_grid(
        src.len() as u64,
        level,
        shape,
        choice,
        head,
        fast_window,
        ldm_mode,
    );
    // The plain jobs' storage verdict (see `plain_job_balanced_store`):
    // a row frame passes the head sample so every job resolves the twin
    // on its own driver; stock frames pass an empty sample, which keeps
    // the chain the reset already restored.
    let bal_store = plain_job_balanced_store(
        level,
        shape,
        choice,
        capture.is_some(),
        dict.is_some(),
        head,
    );
    let bal_head: &[u8] = match bal_store {
        BalancedStore::Chain => &[],
        _ => &head[..head.len().min(BALANCED_STORE_HEAD_SPAN)],
    };
    // The deep tree rows' windowed LDM class (see `deep_ldm_band`): each
    // job's match window widens to the row's own clamped window so the far
    // candidates stay byte-verifiable, while the tree keeps its reach-tail
    // strip and every job cold-fills its own LDM window span — the
    // no-build schedule (nothing shared, nothing waited on; the tier's
    // parse dwarfs the fill), so the frame bytes stay a pure function of
    // the input at the pinned grid. Resolved here because the grid's
    // dense-class guard reads it as well.
    let deep_ldm = deep_ldm_band(level, shape, choice, head, ldm_mode);
    // The grid: the capture lattice's pin, or the btlazy rows' resolved
    // grid (`btlazy_job_size_for`), or the worker-scaled formula.
    let job_size = capture.unwrap_or_else(|| {
        job_size_for_level(
            level,
            src.len() as u64,
            workers,
            strip,
            bt_domain,
            src,
            deep_ldm.is_some(),
        )
    });
    let n_jobs = src.len().div_ceil(job_size);
    let threads = (workers as usize).min(n_jobs);

    // The mid-size prefix-LDM class (dll32-shaped frames): jobs borrow the
    // whole clamped window as their strip, so every job's history is a
    // frame prefix and the far class survives the job split exactly as on
    // the frame-continuous path. The grid keeps the reach-based job size —
    // the window would floor jobs at 32 MiB and starve parallelism — and
    // the shared prefix fill bounds the per-job prefix fill's redundancy:
    // one build to the median boundary, tail jobs above it adopt.
    // Dictionary frames join the class (R54): their choice is the forced
    // Keep below, and every schedule input the plan reads is a plain
    // source function — job zero keeps the dictionary path, the tail jobs
    // arm exactly as a plain frame's do.
    let spf: Option<PrefixPlan> = if choice == reach_probe::ReachChoice::Keep {
        // A kept frame's capture is exactly the plan the donation gate
        // computed (the same pure inputs at Keep); a non-donated frame
        // (and every dictionary frame — no probe runs) plans from its
        // final schedule.
        keep_plan.take().or_else(|| {
            plan_prefix_ldm(
                src,
                level,
                shape,
                choice,
                job_size,
                n_jobs,
                fast_window,
                ldm_mode,
            )
        })
    } else {
        None
    };
    // Pairing invariant: a chain-row capture the frame runs is one the
    // donated job zero armed for (the capture's window band keeps the
    // frame probe-eligible, so the gate passed and the plan was computed
    // there). The fast rows' capture (`fast_window`) never donates — the
    // rows are not probe subjects, and their grid is pinned the same way.
    // A dictionary frame never donates either (no probe runs): its job
    // zero is the dictionary seed, which the capture classes never touch.
    debug_assert!(spf.is_none() || donation_prefix || fast_window.is_some() || dict.is_some());
    // The capture's strip window: the plan's own band — the chain rows'
    // clamped row window or the fast rows' screened far window — never
    // the header fold (a dictionary fold can exceed the plain row window
    // across a pow2 boundary; the strips borrow source bytes either way,
    // and the streaming core's capture strips use the plain window, so
    // the two paths stay byte-identical). A captured fast row declares
    // the far window its screen or geometry armed, folded with the
    // dictionary window so dict-distance matches stay inside the declared
    // domain (plain frames: `far` already exceeds the row window, a
    // no-op).
    let capture_window = spf
        .is_some()
        .then(|| MatchGeneratorDriver::prefix_ldm_window(level, shape, choice).or(fast_window))
        .flatten();
    let window = match capture_window {
        Some(w) if fast_window.is_some() => w.max(window),
        _ => window,
    };
    // The opt family's serial LDM feed (R89 map): the far class moves off
    // every job's critical path — one frame-continuous pass publishes the
    // candidates ahead of any job, so the covered spans never enter a
    // strip fill and the windowed form's insert-side twin compares stay
    // out of the freshly filled trees.
    let opt_feed = if dict.is_none() && n_jobs > 1 {
        opt_ldm_feed_band(level, shape, choice, head, ldm_mode)
    } else {
        None
    };
    // The feed jobs adopt the row window as their match window (the R95
    // widened adoption): the far tree candidate class the stock strip
    // window holds out comes in through the window-span crossing sweep,
    // which the strip crossing's long-compare form carries at SIMD speed
    // (the scalar form's wall is the falsified windowed class, see
    // dev/negative/mt-stream.md). The tree keeps its reach-tail strip and
    // the feed keeps publishing the far candidates, exactly the deep
    // band's split: wide window, narrow tree prefill.
    let job_overlap = deep_ldm
        .or(capture_window)
        .or(opt_feed)
        .map_or(strip, |w| w as usize);
    let job_ldm = if spf.is_some() {
        LdmArming::JobPrefix
    } else {
        LdmArming::Job
    };
    // The reach-band shared strip (R125): on the plain-lattice class the
    // storage substitution armed, the jobs adopt one shared row-strip
    // build — the calling thread fills the union of their 16 MiB reach
    // strips once and publishes a prefix snapshot at each job boundary, so
    // each later job takes the snapshot ending at its own start (its
    // newest-per-row are that job's near history, so no stock-strip replay
    // follows) and runs its stock LDM ingest, gate replay and seed scan
    // over its own strip span — instead of the per-job clear-plus-fill.
    // The reach window widens to the twin's
    // 16 MiB chain reach (one step under the row entry's 24-bit wrap, so
    // the shared frame-absolute entries resolve for in-window candidates
    // and beyond-window residue aliases to byte-verify-rejected phantoms,
    // the same class the ST frame-continuous row parse itself runs under
    // past 16 MiB), while the grid, the job size and job zero's stock
    // empty-strip start stay put.
    let shared_row_strip = shared_row_strip_arms(
        bal_store,
        donated,
        spf.as_ref(),
        deep_ldm,
        opt_feed,
        dict.is_some(),
        n_jobs,
    );
    let (job_overlap, shared_gate) = if shared_row_strip {
        // The twin's chain reach (see `balanced_row_params`: the row's
        // search domain, one step under the 24-bit entry wrap). The gate
        // stays unpublished until an adopter demands a table touch. The
        // resident snapshot spare from the previous frame seeds the queue so
        // the first boundary reuses its faulted mapping.
        let mut published = Vec::new();
        if let Some(spare) = SHARED_ROW_SPARE.with(|s| s.borrow_mut().take()) {
            published.push(SharedStripEntry::Spare(spare));
        }
        (
            BALANCED_ROW_REACH,
            Some(Arc::new(Monitor::new(SharedStripPublish {
                published,
                demanded: false,
                aborted: false,
                finished: 0,
                adopters: n_jobs - 1,
            }))),
        )
    } else {
        (job_overlap, None)
    };
    #[cfg(feature = "cfg_dump")]
    super::cfg_dump::record(super::cfg_dump::Record::Frame(
        super::cfg_dump::FrameRecord {
            strip: strip as u64,
            job_size: job_size as u64,
            n_jobs: n_jobs as u64,
            job_overlap: job_overlap as u64,
            fast_window,
            capture_window,
            deep_ldm,
            opt_feed,
            job_prefix_ldm: job_ldm == LdmArming::JobPrefix,
            header_window: window,
            reach_keep: choice == reach_probe::ReachChoice::Keep,
            donated,
            spf: match spf.as_ref() {
                None => super::cfg_dump::SpfTag::None,
                Some(PrefixPlan::Whole { .. }) => super::cfg_dump::SpfTag::Whole,
                Some(PrefixPlan::Windowed(_)) => super::cfg_dump::SpfTag::Windowed,
                Some(PrefixPlan::SelfFill { .. }) => super::cfg_dump::SpfTag::SelfFill,
            },
            bal_store: match bal_store {
                BalancedStore::Chain => super::cfg_dump::StoreTag::Chain,
                BalancedStore::Row => super::cfg_dump::StoreTag::Row,
                BalancedStore::RowHead => super::cfg_dump::StoreTag::RowHead,
            },
            shared_row_strip,
        },
    ));

    #[cfg(feature = "hash")]
    let mut frame_hash = checksum.then(|| crate::xxh64::Xxh64::new(0));

    let block_overhead = 3 * (src.len() / MAX_BLOCK_SIZE as usize + 1);
    let mut output = Vec::with_capacity(src.len() + block_overhead + 32);
    FrameHeader {
        // An absent declaration defaults to the input size here (see the
        // function docs); a present one is the caller's exact contract.
        frame_content_size: declared.or(Some(src.len() as u64)),
        single_segment: false,
        content_checksum: checksum,
        dictionary_id: dict.and_then(|d| d.header_id()),
        window_size: Some(window),
    }
    .serialize(&mut output);

    // Each mutex carries its own condvar (see `common::monitor`): one
    // shared condvar over the slots, the feed gate and the prefix-build
    // shares pairs it with N+3 mutexes, which macOS pthread aborts.
    let slots: Vec<Monitor<Option<JobOut>>> = (0..n_jobs).map(|_| Monitor::new(None)).collect();
    let next_job = AtomicUsize::new(0);
    let poison: Mutex<Option<alloc::boxed::Box<dyn std::any::Any + Send>>> = Mutex::new(None);

    let feed_window = opt_feed.unwrap_or(0);
    let feed_reach = if opt_feed.is_some() {
        MatchGeneratorDriver::opt_ldm_feed_reach(level, shape, choice, bt_domain)
    } else {
        strip as u64
    };
    let feed_gate = opt_feed.map(|window| {
        Monitor::new(LdmFeedGate {
            window,
            seqs: Vec::new(),
            published: 0,
            panicked: false,
        })
    });

    // A poison publish must reach every waiter class: each monitor's
    // waiters re-check the poison between waits, and after the per-monitor
    // split no single notify covers them all.
    let broadcast_poison = || {
        for slot in &slots {
            slot.notify_all();
        }
        if let Some(gate) = &feed_gate {
            gate.notify_all();
        }
        if let Some(gate) = &shared_gate {
            // Park the abort under the monitor lock so a waiter between its
            // predicate check and its wait cannot sleep through the poison.
            let mut g = gate.lock();
            if !g
                .published
                .iter()
                .any(|e| matches!(e, SharedStripEntry::Snapshot(_)))
            {
                g.aborted = true;
            }
            drop(g);
            gate.notify_all();
        }
        match spf.as_ref() {
            Some(PrefixPlan::Whole { share, .. }) => share.notify_all(),
            Some(PrefixPlan::Windowed(w)) => w.share.notify_all(),
            _ => (),
        }
    };

    std::thread::scope(|scope| {
        // The feed thread runs at t=0 beside the workers: generation is
        // strictly sequential in input order, so a job's wait ends as soon
        // as the pass crosses its end.
        if let Some(gate) = &feed_gate {
            let poison = &poison;
            scope.spawn(|| run_ldm_feed(src, gate, poison, &broadcast_poison));
        }
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    if poison.lock().unwrap().is_some() {
                        break;
                    }
                    let id = next_job.fetch_add(1, Ordering::Relaxed);
                    if id >= n_jobs {
                        break;
                    }
                    let start = id * job_size;
                    let end = (start + job_size).min(src.len());
                    #[cfg(feature = "job_trace")]
                    super::job_trace::bulk_claim(id, start, end);
                    // The no-build capture never waits: an above-median
                    // job takes the snapshot-less windowed prefill and
                    // cold-fills its own span, a below-median job the
                    // stock strip fill. Adopters of the shared prefix
                    // fill (the build bands) wait for the calling
                    // thread's build (it runs while the workers encode
                    // the below-boundary jobs); a start the build's
                    // freeze overshot keeps the stock whole-prefix fill,
                    // and the windowed band takes the first LDM snapshot
                    // covering its window base (the adoption is
                    // byte-invariant in the snapshot's boundary there;
                    // a below-base snapshot's re-arm is phase-visible, so
                    // the pick is pinned to the publish lattice, never
                    // to which snapshot the claim race found).
                    let mut job_overlap = job_overlap;
                    let snapshot = if let Some(gate) = &feed_gate {
                        if let Some(span) =
                            take_feed_span(gate, start as u64, end as u64, feed_reach)
                        {
                            // A job whose published span carries no candidate
                            // runs the per-job model: its own LDM and the tree's
                            // reach band keep the near-history coverage a
                            // dense-local-only head would otherwise lose.
                            if span.is_empty() {
                                job_overlap = strip;
                                JobSpfOwned::None
                            } else {
                                JobSpfOwned::Feed {
                                    span,
                                    window: feed_window,
                                }
                            }
                        } else {
                            // The feed panicked (its poison is already
                            // parked): release the slot so the ordered
                            // assembly drains before the panic resumes
                            // below, and wake every waiter class off the
                            // poison.
                            *slots[id].lock() = Some(JobOut::from_inline(Vec::new()));
                            broadcast_poison();
                            break;
                        }
                    } else if deep_ldm.is_some() {
                        // The deep rows' no-build windowed schedule: every
                        // job owns its whole-window LDM fill (job zero's
                        // empty span folds to the stock job-start state).
                        JobSpfOwned::Windowed(None)
                    } else if let Some(gate) = shared_gate.as_ref() {
                        // The shared strip: job zero keeps the stock
                        // empty-strip start; every later job arms its
                        // table-independent prefill and defers the shared
                        // adoption to its first table-touching block (see
                        // `JobSpf::Shared`).
                        if id == 0 {
                            JobSpfOwned::None
                        } else {
                            JobSpfOwned::Shared(
                                SharedRowStripGate {
                                    share: gate.as_ref(),
                                    poison: &poison,
                                },
                                strip,
                            )
                        }
                    } else {
                        match spf.as_ref() {
                            Some(PrefixPlan::SelfFill { med }) if start as u64 > *med => {
                                JobSpfOwned::Windowed(None)
                            },
                            Some(PrefixPlan::SelfFill { .. }) => JobSpfOwned::None,
                            Some(plan) if start as u64 > plan_med(plan) => match plan {
                                PrefixPlan::Whole { med: _, share } => {
                                    if let Some((upto, snap)) = wait_prefix_build(share, &poison) {
                                        JobSpfOwned::Whole((start as u64 > upto).then_some(snap))
                                    } else {
                                        // Poisoned while waiting: release the
                                        // slot so the ordered assembly drains
                                        // before the panic resumes, and wake
                                        // every waiter class off the poison.
                                        *slots[id].lock() = Some(JobOut::from_inline(Vec::new()));
                                        broadcast_poison();
                                        break;
                                    }
                                },
                                PrefixPlan::Windowed(w) => {
                                    let win_base =
                                        (start as u64).saturating_sub(job_overlap as u64);
                                    match wait_ldm_snapshot(w, &poison, start as u64, win_base) {
                                        Some(snap) => JobSpfOwned::Windowed(Some(snap)),
                                        None if poison.lock().unwrap().is_some() => {
                                            *slots[id].lock() =
                                                Some(JobOut::from_inline(Vec::new()));
                                            broadcast_poison();
                                            break;
                                        },
                                        // The build ended without a usable
                                        // publish: the stock from-zero fill
                                        // (byte-equal to an adoption there).
                                        None => JobSpfOwned::Windowed(None),
                                    }
                                },
                                // Intercepted by the no-build arms above.
                                PrefixPlan::SelfFill { .. } => unreachable!(),
                            },
                            _ => JobSpfOwned::None,
                        }
                    };
                    // The first job starts where the decoder's repeated-offset
                    // history is still the format default [1, 4, 8]; the gate
                    // is job.start > 0 (applied inside the state preparation).
                    #[cfg(feature = "job_trace")]
                    let trace_job = std::time::Instant::now();
                    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if id == 0
                            && let Some(dict) = dict
                        {
                            // Job zero is the frame's only dictionary-seeded
                            // job (see `run_dict_job_zero`); the donation arm
                            // below never runs on a dictionary frame.
                            return JobOut::from_inline(run_dict_job_zero(
                                src,
                                start..end,
                                end == src.len(),
                                level,
                                shape,
                                dict,
                                job_ldm,
                                ldm_mode,
                            ));
                        }
                        if id == 0
                            && let Some((mut dstate, prefix)) = donation.lock().unwrap().take()
                        {
                            // The donated state already carries job zero's
                            // reset, strip prefill and parsed span — the
                            // continuation emits from where it stopped.
                            let floor =
                                dstate.matcher.block_size().min(super::pre_split::SPLIT_MIN);
                            let out = compress_job_blocks_with(
                                &mut dstate,
                                src,
                                start..end,
                                level,
                                job_overlap,
                                end == src.len(),
                                reach_probe::PROBE_SPAN,
                                JobOut::new_out(prefix, src, end - start, floor),
                                job_overlap,
                                JobSpf::None,
                                0,
                            );
                            return_pooled_slice_state(dstate);
                            return out;
                        }
                        run_job(
                            src,
                            start..end,
                            job_overlap,
                            end == src.len(),
                            level,
                            shape,
                            choice,
                            job_ldm,
                            snapshot.job_spf(),
                            ldm_mode,
                            bal_head,
                            bt_domain,
                            opt_fill,
                        )
                    }));
                    #[cfg(feature = "job_trace")]
                    super::job_trace::bulk_done(id, trace_job);
                    match attempt {
                        Ok(bytes) => {
                            *slots[id].lock() = Some(bytes);
                            slots[id].notify_all();
                        },
                        Err(payload) => {
                            *poison.lock().unwrap() = Some(payload);
                            // Release the slot so the ordered assembly below can
                            // run to completion before the panic is resumed,
                            // then wake every waiter class off the poison.
                            *slots[id].lock() = Some(JobOut::from_inline(Vec::new()));
                            broadcast_poison();
                        },
                    }
                }
            });
        }

        // The calling thread's builds run inside the single panic-parking
        // entry (see `run_caller_builds`): a build panic parks its payload
        // in the pool's poison slot and wakes every adopter class, so the
        // scope's join drains instead of waiting on a publish that will
        // never come. A new build site goes inside this closure.
        run_caller_builds(&poison, &broadcast_poison, || {
            // The reach-band shared row-strip build on the calling thread
            // while the workers encode: one grid fill over the union of the
            // substitution jobs' reach strips, filled in job-boundary
            // segments so each adopting job takes the prefix snapshot ending
            // at its own start. Job zero never reads it. The build waits
            // until an adopter reaches its first table-touching block, so an
            // all-gated frame runs no build and no adoption copy. The build's
            // span posts on its own caller-side counter for the same reason
            // the shared prefix fill's does: posting thread work the per-job
            // spans cannot see.
            if let Some(gate) = &shared_gate
                && await_shared_strip_demand(gate, &poison)
            {
                #[cfg(feature = "job_trace")]
                let trace_row = std::time::Instant::now();
                // A build panic marks the gate aborted so parked
                // adopters fall back to the stock strip fill; the
                // unwinding caller then resumes the payload.
                let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut bstate = take_slice_state_unreset();
                    prepare_job_state(
                        &mut bstate,
                        level,
                        shape,
                        choice,
                        LdmArming::Job,
                        0,
                        ldm_mode,
                        bal_head,
                        bt_domain,
                        opt_fill,
                    );
                    // The armed panic fires before any prefix is published
                    // (see `BUILD_PANIC_INPUT`): every adopter is parked and
                    // falls back to the stock strip fill.
                    #[cfg(test)]
                    assert!(!build_panic_armed(src), "injected shared build panic");
                    let mut filled = 0u64;
                    for k in 1..n_jobs {
                        let upto = (k * job_size) as u64;
                        if k == 1 {
                            bstate.matcher.fill_row_strip_shared_build(
                                &src[..upto as usize],
                                0,
                                SHARED_PREFILL_STRIDE,
                            );
                        } else {
                            bstate.matcher.fill_row_strip_shared_segment(
                                &src[..upto as usize],
                                0,
                                filled,
                                SHARED_PREFILL_STRIDE,
                            );
                        }
                        filled = upto;
                        if k + 1 == n_jobs {
                            publish_row_strip_snapshot_move(&mut bstate.matcher, gate, upto);
                        } else {
                            publish_row_strip_snapshot(&bstate.matcher, gate, upto);
                        }
                    }
                    return_slice_state(bstate);
                }));
                match built {
                    Ok(()) => {
                        #[cfg(feature = "job_trace")]
                        crate::encoding::job_trace::add_row_build(trace_row);
                    },
                    Err(payload) => {
                        let mut g = gate.lock();
                        g.aborted = true;
                        drop(g);
                        gate.notify_all();
                        std::panic::resume_unwind(payload);
                    },
                }
            }

            // Build the shared prefix fill on the calling thread while the
            // workers encode: one sequential fill to the median boundary in
            // place of the tail jobs' redundant whole-prefix fills. The
            // no-build capture skips this entirely — its jobs never wait for
            // a snapshot, so a serial fill here would only extend the wall.
            if let Some(plan) = &spf {
                #[cfg(feature = "job_trace")]
                let trace_spf = std::time::Instant::now();
                // Caller-side span, its own counter (see Snapshot::spf_build_ns):
                // the build is posting-thread work that the per-job prefill
                // spans cannot see.
                match plan {
                    PrefixPlan::Whole { med, share } => {
                        let build = build_prefix_snapshot(src, level, shape, *med, ldm_mode)
                            .map(|(upto, snapshot)| PrefixBuild { upto, snapshot });
                        #[cfg(test)]
                        assert!(!build_panic_armed(src), "injected shared build panic");
                        *share.lock() = build;
                        share.notify_all();
                    },
                    // The windowed band's LDM-only build: one sequential fill
                    // of the prefix, publishing a snapshot at every cadence
                    // step so each adopting job's own remainder fill stays
                    // bounded wherever the build has reached when the job's
                    // worker picks it up. The final done flag's wake goes out
                    // inside the build.
                    PrefixPlan::Windowed(w) => {
                        build_ldm_prefix_chain(src, level, shape, w, ldm_mode);
                    },
                    PrefixPlan::SelfFill { .. } => {},
                }
                #[cfg(feature = "job_trace")]
                super::job_trace::add_spf_build(trace_spf);
            }
        });

        // The frame checksum is independent of the job split; hash it while
        // the workers are still busy.
        #[cfg(feature = "hash")]
        if let Some(hash) = frame_hash.as_mut() {
            hash.write(src);
        }

        // Ordered assembly on the calling thread: each job's blocks append as
        // soon as they land.
        for slot in &slots {
            let mut guard = slot.lock();
            while guard.is_none() {
                // A poisoned pool retires its workers with jobs unclaimed —
                // those slots would never fill. Empty them so the assembly
                // completes and the panic resumes below instead of
                // deadlocking this wait. (Lock order slot→poison is
                // one-sided: workers take them sequentially, never nested.)
                if poison.lock().unwrap().is_some() {
                    *guard = Some(JobOut::from_inline(Vec::new()));
                    break;
                }
                guard = slot.wait(guard);
            }
            let bytes = guard.take().unwrap();
            bytes.append_to(src, &mut output);
        }
    });
    if let Some(gate) = &shared_gate {
        let spare = {
            let mut g = gate.lock();
            let i = g
                .published
                .iter()
                .position(|e| matches!(e, SharedStripEntry::Spare(_)));
            i.map(|i| match g.published.swap_remove(i) {
                SharedStripEntry::Spare(s) => s,
                SharedStripEntry::Snapshot(_) => unreachable!(),
            })
        };
        if let Some(spare) = spare {
            SHARED_ROW_SPARE.with(|s| *s.borrow_mut() = Some(spare));
        }
    }
    if let Some(payload) = poison.into_inner().unwrap() {
        std::panic::resume_unwind(payload);
    }
    #[cfg(feature = "hash")]
    if let Some(hash) = frame_hash.as_mut() {
        output.extend_from_slice(&(hash.finish() as u32).to_le_bytes());
    }
    output
}

/// The reach-probe gate's outcome: the verdict, the donated job-zero
/// state and its emitted prefix span (a Keep verdict only), the Keep
/// capture plan the donation armed for, and whether that arming paired.
struct ReachGate {
    choice: reach_probe::ReachChoice,
    donation: Option<(
        alloc::boxed::Box<CompressState<MatchGeneratorDriver>>,
        Vec<u8>,
    )>,
    keep_plan: Option<PrefixPlan>,
    donation_prefix: bool,
}

/// Whether a frame head predicts the reach probe's Keep verdict: the
/// storage verdict's wide-head classification (see `balanced_store`,
/// the same sample the ST entries substitute the row twin on). The
/// shrink class is near-local repeat data — json logs, tiled records —
/// and every measured shape of that class samples a narrow alphabet
/// (json 38-39 distinct, skewed 16), while the wide classes read Keep
/// with margins of 6.15x on text and 1.21x on dll32, so the sampled
/// alphabet carries the verdict. A wide head the class never measured
/// (wide alphabet, near-local repeats) would parse at the stock keep
/// reach instead of the shrunk one — the same bet the ST row
/// substitution already makes on this sample, with the chain parse kept.
pub(crate) fn head_predicts_keep(head: &[u8]) -> bool {
    let span = head.len().min(BALANCED_STORE_HEAD_SPAN);
    balanced_store(&head[..span]) != BalancedStore::Chain
}

/// The balanced row's storage substitution for the jobs of a plain
/// lattice: the ST entry flips a wide-head level-9 frame onto the row
/// twin wholesale (see `compress_slice_shaped_ldm`), and the plain jobs
/// resolve the same verdict so their parse does not stand behind the
/// frame-continuous one — on jsonreal l9 bulk-mt measured +10.8 percent
/// over bulk-st with the whole deficit attributed to the substitution
/// (the `stmdiff` `ZSTDX_CFG_DUMP_ST_CHAIN` latch, 2026-11-24), while the
/// per-job machinery (LDM restarts, entropy, rep gates) reads at parity.
/// The jobs keep the stock strip and grid: the twin's 16 MiB reach needs
/// a strip that wide to serve cross-job history, a fill volume the
/// per-job strip model pays 4x on a 32 MiB frame — the wall-safe sharing
/// schedule is the recorded R78-L port, so the substitution here buys
/// the in-strip and in-job selection gap alone. Capture-class frames
/// (dll-shaped heads) keep the stock chain jobs: their lattices own the
/// bytes through the shared prefix fill, whose snapshot machinery has no
/// row-store twins. Dictionary frames keep the chain like the ST
/// dictionary entry, which never resolves a verdict. The pledged and
/// open stream cores resolve the same verdict per frame (see
/// `MtEncoderCore::frame_bal_head`), so a stream job parses the storage
/// the bulk dispatch chose for its frame; the unpledged finish tail's
/// shared prefix fill builds in that same form, so its tail jobs adopt the
/// row tables on a row frame (see `JobSpfStream::Whole`).
/// The reach-band shared strip's arming class (see `compress_slice_mt`):
/// the storage substitution armed a plain-lattice frame — no shared
/// prefix fill, no deep rows, no opt feed, no dictionary, no donation (a
/// wide head predicts the Keep the donation's probe wants to measure) —
/// and the geometry leaves more than job zero plus a lone adopter (the
/// build's span rides the calling thread's critical path, so a two-job
/// frame pays it with no adopting majority to amortize the stagger).
fn shared_row_strip_arms(
    bal_store: BalancedStore,
    donated: bool,
    spf: Option<&PrefixPlan>,
    deep_ldm: Option<u64>,
    opt_feed: Option<u64>,
    dict: bool,
    n_jobs: usize,
) -> bool {
    !matches!(bal_store, BalancedStore::Chain)
        && !donated
        && spf.is_none()
        && deep_ldm.is_none()
        && opt_feed.is_none()
        && !dict
        && n_jobs > 2
}

pub(crate) fn plain_job_balanced_store(
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    capture: bool,
    dict: bool,
    head: &[u8],
) -> BalancedStore {
    if level.as_i32() == 9
        && choice == reach_probe::ReachChoice::Keep
        && !dict
        && !capture
        && shape.len.is_some_and(|n| n >= reach_probe::PROBE_MIN_FRAME)
    {
        let span = head.len().min(BALANCED_STORE_HEAD_SPAN);
        balanced_store(&head[..span])
    } else {
        BalancedStore::Chain
    }
}

/// Resolve the frame's reach verdict and the job-zero donation it arms:
/// The frame's head decides its chain reach (see reach_probe), and with
/// it the strip: a shrunk search domain shrinks the strip to match.
/// Eligible frames donate the probe's keep side into job zero (see
/// `donate_job_zero_prefix`): the first span blocks run as job zero's
/// own blocks on the calling thread through the job machinery, so only
/// a Shrink verdict pays a re-parse. The keep grid must leave job zero
/// work beyond the span for the continuation to take over. A wide head
/// (see [`head_predicts_keep`]) skips the donation outright: the keep
/// parse runs serial on the calling thread before any job starts, at
/// 60% of text.balanced bulk-mt8's wall, 40% of dll32's and 14% of
/// dll100's (jobdecomp 2026-10-30), so the predicted-Keep frame posts
/// its jobs at once and job zero parses its whole span from a pooled
/// state like an undonated frame.
fn resolve_reach_gate(
    src: &[u8],
    level: Level,
    shape: crate::InputShape,
    workers: u32,
    head: &[u8],
    fast_window: Option<u64>,
    dict: Option<&Arc<super::dictionary::EncDictionary>>,
    ldm_mode: crate::LdmMode,
) -> ReachGate {
    let mut donation = None;
    // Whether the donated state arms with the capture's arming
    // (see `donation_arming`): the pairing invariant in
    // `compress_slice_mt` checks the capture the frame finally runs
    // against it.
    let mut donation_prefix = false;
    // The capture plan a Keep verdict would run, computed before the
    // donation so the donated span can arm for it; reused as the frame's
    // plan when the verdict keeps.
    let mut keep_plan = None;
    let choice;
    if dict.is_none()
        && reach_probe::eligible(level, shape)
        && job_size_for(
            src.len() as u64,
            workers.max(2),
            MatchGeneratorDriver::strip_for_choice(
                level,
                shape,
                reach_probe::ReachChoice::Keep,
                BtDomain::Far,
            ) as usize,
        ) >= reach_probe::PROBE_SPAN
    {
        let keep_strip = MatchGeneratorDriver::strip_for_choice(
            level,
            shape,
            reach_probe::ReachChoice::Keep,
            BtDomain::Far,
        ) as usize;
        // Capture frames pin the job grid at the reach floor instead of
        // the worker-scaled formula: the grid (and with it the frame
        // bytes) stays identical at every worker count, and the floor
        // already dominates the formula wherever the mid-size band
        // engaged before (a 32 MiB capture source grids 4 MiB jobs at
        // any worker count).
        let keep_job_size = capture_grid(
            src.len() as u64,
            level,
            shape,
            reach_probe::ReachChoice::Keep,
            head,
            fast_window,
            ldm_mode,
        )
        .unwrap_or_else(|| job_size_for(src.len() as u64, workers.max(2), keep_strip));
        keep_plan = plan_prefix_ldm(
            src,
            level,
            shape,
            reach_probe::ReachChoice::Keep,
            keep_job_size,
            src.len().div_ceil(keep_job_size),
            fast_window,
            ldm_mode,
        );
        donation_prefix = keep_plan.is_some();
        if head_predicts_keep(head) {
            // The wide-head Keep prediction stands the donation down. The
            // plan above is exactly the one a Keep verdict runs, so the
            // schedule is the donated-Keep one; job zero's own parse
            // differs from the donated span only at the span-end pre-split
            // clamp (the dll class, see mt-stream.md).
            return ReachGate {
                choice: reach_probe::ReachChoice::Keep,
                donation: None,
                keep_plan,
                donation_prefix,
            };
        }
        #[cfg(feature = "job_trace")]
        let trace_probe = std::time::Instant::now();
        let (donated_choice, state, prefix) = donate_job_zero_prefix(
            src,
            level,
            shape,
            donation_arming(donation_prefix),
            ldm_mode,
        );
        #[cfg(feature = "job_trace")]
        super::job_trace::add_probe(trace_probe);
        choice = donated_choice;
        if choice == reach_probe::ReachChoice::Keep {
            donation = Some((state, prefix));
        } else {
            // The shrink verdict discards the donation (and the plan: the
            // shrunk strips are not the prefixes it filled); job zero
            // parses from its own pooled state like an undonated frame.
            return_pooled_slice_state(state);
            keep_plan = None;
        }
    } else if dict.is_some() {
        // Dictionary frames keep the stock reach, like every ST
        // dictionary entry (the probe samples a head the dictionary
        // would have to seed).
        choice = reach_probe::ReachChoice::Keep;
    } else {
        choice = reach_probe::probe_reach_choice(src, level, shape);
    }
    ReachGate {
        choice,
        donation,
        keep_plan,
        donation_prefix,
    }
}

/// The frame header's window: the plain row window, or — on a dictionary
/// frame — the src+dict fold the ST dictionary entries clamp by (libzstd's
/// `ZSTD_dictAndWindowLog`); jobs after the first keep the plain shape,
/// their history being the strip, not the dictionary.
fn header_window(
    level: Level,
    shape: crate::InputShape,
    src_len: u64,
    window_log: Option<u32>,
    dict: Option<&super::dictionary::EncDictionary>,
) -> u64 {
    match dict {
        Some(dict) => MatchGeneratorDriver::window_for_level(level, crate::InputShape {
            len: Some(src_len + dict.content.len() as u64),
            window_log,
        }),
        None => MatchGeneratorDriver::window_for_level(level, shape),
    }
}

/// The single-threaded fallback for `compress_slice_mt`'s engagement gate
/// (small inputs, one worker, raw-block level, single-core processes): the
/// plain shaped slice entry, or — with a dictionary — its owned-window
/// dictionary twin (the same entry `bulk::compress_with` routes
/// single-worker dictionary calls through). The frame's explicit LDM
/// switch rides along, so the fallback's bytes are the ST entry's for the
/// same mode whatever worker count engaged the gate.
fn st_fallback(
    src: &[u8],
    level: Level,
    checksum: bool,
    window_log: Option<u32>,
    declared: Option<u64>,
    dict: Option<&Arc<super::dictionary::EncDictionary>>,
    ldm_mode: crate::LdmMode,
) -> Vec<u8> {
    if ldm_mode == crate::LdmMode::Auto {
        // The stock entries verbatim: Auto's fallback bytes are exactly
        // the pre-switch fallback's, whatever engaged the gate.
        if let Some(dict) = dict {
            return super::compress_slice_with_dictionary(
                src,
                level,
                checksum,
                crate::InputShape {
                    len: Some(src.len() as u64),
                    window_log,
                },
                dict,
                declared,
            );
        }
        return super::compress_slice_shaped_declared(
            src,
            level,
            checksum,
            crate::InputShape {
                len: None,
                window_log,
            },
            declared,
        );
    }
    if let Some(dict) = dict {
        return super::compress_slice_with_dictionary_id(
            src,
            level,
            checksum,
            crate::InputShape {
                len: Some(src.len() as u64),
                window_log,
            },
            dict,
            declared,
            dict.header_id(),
            ldm_mode,
        );
    }
    super::compress_slice_shaped_ldm(
        src,
        level,
        checksum,
        crate::InputShape {
            len: None,
            window_log,
        },
        ldm_mode,
        declared,
    )
}

/// Deep-offset ramp depth for gated jobs (decode-parallelism experiment):
/// `ZSTDX_MT_RAMP_BYTES` env var, parsed once. Zero (unset) keeps the job
/// parse unconstrained; see `match_generator::RampGate` for the semantics.
static RAMP_TEST_OVERRIDE: AtomicU64 = AtomicU64::new(u64::MAX);

/// Whether the opt rows' serial-LDM feed is armed (the production
/// default); tests stand it down to hold the stock per-job bytes as their
/// reference (see `set_ldm_feed_for_tests`).
static OPT_FEED_ARMED: AtomicBool = AtomicBool::new(true);

/// Serializes the tests that flip the process-global feed switch: the
/// bulk feed test and the pledged-stream feed test both hold the stock
/// bytes as their reference through it.
#[cfg(test)]
pub(crate) static FEED_TEST_SWITCH: Mutex<()> = Mutex::new(());

/// Test-only ramp override (env parsing is process-global; tests must not
/// race other tests' encodes through `set_var`). Hidden: not API-stable.
#[doc(hidden)]
pub fn set_mt_ramp_depth_for_tests(depth: u64) {
    RAMP_TEST_OVERRIDE.store(depth, Ordering::Relaxed);
}

/// Test-only feed switch: stands the opt rows' serial feed down (and back
/// on) so a test can hold the stock per-job bytes as its reference.
/// Hidden: not API-stable.
#[doc(hidden)]
pub fn set_ldm_feed_for_tests(enabled: bool) {
    OPT_FEED_ARMED.store(enabled, Ordering::Relaxed);
}

fn ramp_depth_from_env() -> u64 {
    static DEPTH: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let over = RAMP_TEST_OVERRIDE.load(Ordering::Relaxed);
    if over != u64::MAX {
        return over;
    }
    *DEPTH.get_or_init(|| {
        std::env::var("ZSTDX_MT_RAMP_BYTES")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    })
}

/// The donated span's LDM arming for a capture engagement verdict (see
/// `compress_slice_mt`'s donation gate): the capture's own arming when it
/// engages — a kept frame's job zero is a `JobPrefix` job, so the donated
/// span must parse with the same bar — the stock job arming otherwise.
fn donation_arming(capture_engages: bool) -> LdmArming {
    if capture_engages {
        LdmArming::JobPrefix
    } else {
        LdmArming::Job
    }
}

/// Run the reach probe's keep side as job zero's own first span blocks
/// through `state`: the state is job-zero-shaped exactly (reset at the job
/// arming, empty-strip prefill with its table clear and head arming), the
/// emit mirrors `compress_job_blocks`, and the matcher accumulates the
/// probe cost while the blocks become the frame's own output. `ldm` is the
/// arming the kept frame's job zero would run with (see `donation_arming`
/// and the stream core's `post_donation`) — the probe measures the kept
/// parse's true cost only when the span parses as that job would. `head`
/// is the frame's first [`reach_probe::PROBE_SPAN`] bytes. Returns the
/// measured keep cost and the encoded span; the caller takes the verdict
/// (the shrink side measures separately — every donation entry runs it on
/// another thread under the keep parse, see `measure_shrink_concurrent`)
/// and disposes of the state (a Shrink verdict's returns to its pool, a
/// Keep's becomes job zero's continuation state).
pub(crate) fn donate_keep_span(
    state: &mut CompressState<MatchGeneratorDriver>,
    head: &[u8],
    level: Level,
    shape: crate::InputShape,
    ldm: LdmArming,
    ldm_mode: crate::LdmMode,
) -> (f64, Vec<u8>) {
    debug_assert_eq!(head.len(), reach_probe::PROBE_SPAN);
    reset_slice_state_mode(
        state,
        level,
        shape,
        reach_probe::ReachChoice::Keep,
        ldm,
        ldm_mode,
    );
    state.matcher.prefill_job_strip(&head[..0], 0);
    let block_size = state.matcher.block_size();
    let max_window = state.matcher.window_size() as usize;
    let span = reach_probe::PROBE_SPAN;
    let mut output = Vec::with_capacity(span + 3 * (span / block_size + 1) + 8);
    let mut hasher = SliceChecksum::new(0, false);
    state.matcher.begin_probe_stats();
    let mut cursor = 0usize;
    while cursor < span {
        // Pre-split decisions with the block cap and span-end clamp,
        // matching the continuation's grid (see `pre_split`).
        let window_end = (cursor + block_size).min(span);
        let decided = state
            .split
            .block_size(&head[cursor..window_end], state.matcher.pre_split_level());
        let block_end = cursor + decided;
        let hist = cursor.saturating_sub(max_window);
        state
            .matcher
            .adopt_window(&head[hist..block_end], hist as u64);
        state.matcher.set_block(cursor as u64, block_end as u64);
        let before = output.len();
        compress_fastest(state, false, &mut output, &mut hasher);
        state.split.note_block(decided, output.len() - before);
        cursor = block_end;
    }
    let keep = state
        .matcher
        .take_probe_cost()
        .expect("donation began the stats");
    (keep, output)
}

/// [`donate_keep_span`] wrapped for the bulk path: returns the verdict plus the
/// state and encoded prefix for job zero's continuation (a Shrink verdict
/// discards both — the caller returns the state to the pool and job zero
/// parses from its own pooled state).
fn donate_job_zero_prefix(
    src: &[u8],
    level: Level,
    shape: crate::InputShape,
    ldm: LdmArming,
    ldm_mode: crate::LdmMode,
) -> (
    reach_probe::ReachChoice,
    alloc::boxed::Box<CompressState<MatchGeneratorDriver>>,
    Vec<u8>,
) {
    let mut state = take_pooled_slice_state(level, shape, reach_probe::ReachChoice::Keep, ldm);
    let head = &src[..reach_probe::PROBE_SPAN];
    let mut output = Vec::new();
    let (keep, shrink) = reach_probe::measure_shrink_concurrent(head, level, shape, || {
        let (keep_cost, span) = donate_keep_span(&mut state, head, level, shape, ldm, ldm_mode);
        output = span;
        keep_cost
    });
    let choice = reach_probe::decide_donated(keep, shrink, src, level, shape);
    (choice, state, output)
}

/// Pooled donation kit for the streaming core: its pool workers are
/// ephemeral (spawned per encoder, joined at drop), so a donation running
/// there inherits no warm tables — a fresh state and probe driver measured
/// 4-5x the warm parse cost (first-touch faults on ~50 MiB of tables, per
/// stream). The kit outlives encoders and hands the donation the same
/// steady-thread warmth the bulk paths get from their thread-local pools;
/// depth one (a frame has one donation, and the retained tables are the
/// price).
#[cfg(feature = "std")]
type DonationKit = (
    Option<alloc::boxed::Box<CompressState<MatchGeneratorDriver>>>,
    Option<alloc::boxed::Box<MatchGeneratorDriver>>,
);

#[cfg(feature = "std")]
static DONATION_KIT: std::sync::OnceLock<Mutex<DonationKit>> = std::sync::OnceLock::new();

#[cfg(feature = "std")]
fn donation_kit() -> &'static Mutex<DonationKit> {
    DONATION_KIT.get_or_init(|| Mutex::new((None, None)))
}

/// Take the kit's state (a fresh one when the pool is cold).
#[cfg(feature = "std")]
pub(crate) fn take_donation_state() -> alloc::boxed::Box<CompressState<MatchGeneratorDriver>> {
    donation_kit()
        .lock()
        .unwrap()
        .0
        .take()
        .unwrap_or_else(|| alloc::boxed::Box::new(new_slice_state()))
}

/// Return a donation state to the kit.
#[cfg(feature = "std")]
pub(crate) fn return_donation_state(state: alloc::boxed::Box<CompressState<MatchGeneratorDriver>>) {
    donation_kit().lock().unwrap().0 = Some(state);
}

/// Take the kit's probe driver (a fresh one when the pool is cold).
#[cfg(feature = "std")]
pub(crate) fn take_donation_probe() -> alloc::boxed::Box<MatchGeneratorDriver> {
    donation_kit()
        .lock()
        .unwrap()
        .1
        .take()
        .unwrap_or_else(|| alloc::boxed::Box::new(MatchGeneratorDriver::new_direct()))
}

/// Return a donation probe driver to the kit.
#[cfg(feature = "std")]
pub(crate) fn return_donation_probe(probe: alloc::boxed::Box<MatchGeneratorDriver>) {
    donation_kit().lock().unwrap().1 = Some(probe);
}

/// Pooled owned-window states for dictionary job zero (see
/// `run_dict_job_zero`): the job pools are direct-driver states (borrowed
/// windows), which cannot stage blocks through `block_tail` — the
/// dictionary's owned window needs its own. The kit outlives encoders
/// like the donation kit (the streaming pool workers are ephemeral, and
/// the bulk path's scope threads die with the call, so neither can keep
/// a thread-local warm). Dictionary state cannot reach a plain frame's
/// bytes: only `run_dict_job_zero` takes from this pool, and every
/// taker passes through `reset_with_dictionary` (fresh entropy tables,
/// matcher reset), exactly the reset discipline the plain pools run
/// under.
#[cfg(feature = "std")]
static DICT_KIT: std::sync::OnceLock<
    Mutex<Vec<alloc::boxed::Box<CompressState<MatchGeneratorDriver>>>>,
> = std::sync::OnceLock::new();
#[cfg(feature = "std")]
const DICT_KIT_DEPTH: usize = 4;

/// Take an owned-window state from the kit (a fresh one when cold).
#[cfg(feature = "std")]
fn take_dict_state() -> alloc::boxed::Box<CompressState<MatchGeneratorDriver>> {
    match DICT_KIT
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .pop()
    {
        Some(state) => state,
        None => alloc::boxed::Box::new(new_owned_state()),
    }
}

/// Return a dictionary state to the kit; at depth the state drops.
#[cfg(feature = "std")]
fn return_dict_state(state: alloc::boxed::Box<CompressState<MatchGeneratorDriver>>) {
    let kit = DICT_KIT.get_or_init(|| Mutex::new(Vec::new()));
    let mut kit = kit.lock().unwrap();
    if kit.len() < DICT_KIT_DEPTH {
        kit.push(state);
    }
}

/// Run the frame's first job seeded from `dict`: the dictionary content is
/// the job's match history and its tables the entropy seed, loaded exactly
/// as the ST dictionary entries load them (`reset_with_dictionary` — same
/// window fold, dictionary fill grid, repcode history and table-seeding
/// flags), so job zero's blocks parse like a single-threaded dictionary
/// frame's opening blocks. The job's blocks stage through the matcher's
/// owned window — the one window model a borrowed-strip job cannot join
/// (the dictionary precedes the source in history, and a borrowed window
/// is a single contiguous caller slice). Jobs after the first keep the
/// stock strip model, mirroring libzstd's zstdmt (the CDict seeds only
/// job zero; later jobs run under forceMaxWindow with repcodes gated).
/// The dictionary job's LDM arming from the frame's job arming (see
/// `run_dict_job_zero`): the per-job model, except the frame-wide disarm
/// — a far-dead stream frame's `LdmArming::FarDead` disarms the
/// dictionary job's LDM like every other job's. The capture flips'
/// `JobPrefix` is about borrowed strips the owned-window dictionary job
/// never runs, so the per-job model stands there (the R54 contract: the
/// dictionary job zero keeps its parse on the armed bands, bulk and
/// stream alike).
fn dict_job_arming(job_ldm: LdmArming) -> LdmArming {
    match job_ldm {
        LdmArming::FarDead => LdmArming::FarDead,
        _ => LdmArming::Job,
    }
}

/// `shape` is the frame's plain declared shape — the dictionary fold
/// inside applies the same `len + dict_content` clamp the ST entries use.
/// `job_ldm` is the frame's job arming (the context its other jobs run
/// under), folded by `dict_job_arming`.
pub(crate) fn run_dict_job_zero(
    src: &[u8],
    job: Range<usize>,
    is_last_job: bool,
    level: Level,
    shape: crate::InputShape,
    dict: &super::dictionary::EncDictionary,
    job_ldm: LdmArming,
    ldm_mode: crate::LdmMode,
) -> Vec<u8> {
    let mut state = take_dict_state();
    // The stock job context pair (the plain jobs' `reset_slice_state`
    // order): dictionary frames keep the full reach, and the LDM runs the
    // per-job model — the table restarts at the job, the dictionary
    // content included in its ingest. The frame's explicit switch rides
    // the reset below (Disable disarms the dictionary job's LDM too).
    state
        .matcher
        .set_reach_choice(reach_probe::ReachChoice::Keep);
    state.matcher.set_ldm_arming(dict_job_arming(job_ldm));
    let dict_shape = crate::InputShape {
        // Caller hint: saturate the dict fold.
        len: shape
            .len
            .map(|len| len.saturating_add(dict.content.len() as u64)),
        window_log: shape.window_log,
    };
    super::dictionary::reset_with_dictionary_mode(&mut state, dict, level, dict_shape, ldm_mode);
    let floor = state.matcher.block_size().min(super::pre_split::SPLIT_MIN);
    let mut output = Vec::with_capacity(job.len() + 3 * (job.len() / floor + 1) + 8);
    let mut hasher = SliceChecksum::new(0, false);
    super::frame_compressor::compress_dict_span_blocks(
        &mut state,
        src,
        job,
        is_last_job,
        &mut output,
        &mut hasher,
    );
    return_dict_state(state);
    output
}

/// The shared prefix fill's published build: the boundary the snapshot
/// covers (an LDM batch-freeze point at or past the plan's median) and
/// the snapshot itself, shared by every adopting tail job.
struct PrefixBuild {
    upto: u64,
    snapshot: Arc<StripSnapshot>,
}

/// The bulk path's shared prefix fill plan (the LDM capture classes, see
/// `compress_slice_mt`): jobs starting above the median boundary `med`
/// draw their history from the calling thread's build instead of filling
/// their whole frame prefix from scratch. Two bands share the schedule:
/// the mid-size band builds one whole-strip snapshot to `med`, the
/// full-window band runs an LDM-only chain of snapshots through the last
/// adopter's start. The fast rows' capture takes neither: their encode is
/// too cheap to hide a serial build, so every job cold-fills its own
/// window span on its worker (the no-build schedule).
enum PrefixPlan {
    Whole {
        med: u64,
        share: Arc<Monitor<Option<PrefixBuild>>>,
    },
    Windowed(WindowPlan),
    /// The fast rows' no-build capture (R22): no shared fill, no waits.
    /// Jobs above `med` take the snapshot-less [`JobSpf::Windowed`] and
    /// `windowed_ldm_prefill` cold-fills their clamped window span
    /// (bit-identical to the adoption it replaces below the window bar —
    /// where the whole frame prefix is the span; above it the cold re-arm
    /// reshuffles equal-length tie-breaks, see `windowed_ldm_prefill`);
    /// jobs at or below `med` keep the stock [`JobSpf::None`] strip fill
    /// exactly as the build bands' below-boundary jobs — the same split
    /// the shared build made, so a source inside the window keeps its
    /// bytes untouched.
    SelfFill {
        med: u64,
    },
}

/// The windowed band's plan: an LDM-only build that starts at `med` and
/// publishes snapshots every `cadence` bytes up to `stop`, the last
/// adopting job's start.
struct WindowPlan {
    med: u64,
    stop: u64,
    cadence: u64,
    share: Arc<Monitor<WindowShare>>,
}

/// The windowed build's published state. The snapshot list is never
/// pruned: the cadence spans `med..stop` in at most ~13 steps, and every
/// adopter (start > med) waits for the first entry covering its window
/// base, `start - window`, which `stop` (the last adopter's start) always
/// bounds.
struct WindowShare {
    publishes: Vec<Arc<LdmPrefixSnapshot>>,
    done: bool,
}

/// The median boundary shared by the build bands' schedules.
fn plan_med(plan: &PrefixPlan) -> u64 {
    match plan {
        PrefixPlan::Whole { med, .. } => *med,
        PrefixPlan::Windowed(w) => w.med,
        PrefixPlan::SelfFill { .. } => 0,
    }
}

/// The job-side artifact of the shared prefix fill: what `run_job` hands
/// down as the job's [`JobSpf`].
enum JobSpfOwned<'a> {
    None,
    Whole(Option<Arc<StripSnapshot>>),
    Windowed(Option<Arc<LdmPrefixSnapshot>>),
    Feed {
        span: Vec<LdmSeq>,
        window: u64,
    },
    /// The reach-band shared row-strip adoption (see
    /// [`MatchGeneratorDriver::arm_job_strip_shared`]):
    /// the build's gate plus the stock strip span the job's own LDM ingest
    /// covers. The job waits for its own prefix snapshot inside its prefill,
    /// after the table-independent half (see [`JobSpf::Shared`]).
    Shared(SharedRowStripGate<'a>, usize),
}

impl JobSpfOwned<'_> {
    fn job_spf(&self) -> JobSpf<'_> {
        match self {
            JobSpfOwned::None => JobSpf::None,
            JobSpfOwned::Whole(snap) => match snap {
                Some(s) => JobSpf::Whole(s),
                // A build that overshot this job's start: the stock
                // whole-strip fill.
                None => JobSpf::None,
            },
            JobSpfOwned::Windowed(snap) => JobSpf::Windowed(snap.as_deref()),
            JobSpfOwned::Feed { span, window } => JobSpf::Feed(span, *window),
            JobSpfOwned::Shared(gate, ldm_span) => JobSpf::Shared(*gate, *ldm_span),
        }
    }
}

/// Run the calling thread's builds under the pool's panic protocol: a panic
/// in any build parks its payload in the pool's poison slot and wakes every
/// adopter class, so the scope's join drains instead of parking on a publish
/// that will never come; the parked payload resumes to the caller after the
/// join. This is the one entry for caller-side builds (the shared row strip
/// and both prefix plans) — a new build site belongs inside the closure,
/// never beside it.
fn run_caller_builds(
    poison: &Mutex<Option<alloc::boxed::Box<dyn std::any::Any + Send>>>,
    broadcast_poison: &dyn Fn(),
    builds: impl FnOnce(),
) {
    let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(builds)) else {
        return;
    };
    if let Ok(mut p) = poison.lock()
        && p.is_none()
    {
        *p = Some(payload);
    }
    broadcast_poison();
}

/// The serial LDM feed's publication state (the opt rows' far class): one
/// frame-continuous generation appends far sequences in split order while
/// `published` advances per block chunk, so a job's span is final once
/// `published` covers the job's end.
struct LdmFeedGate {
    /// The row window the generating `LdmState` is sized for.
    window: u64,
    seqs: Vec<LdmSeq>,
    published: u64,
    panicked: bool,
}

/// Test injection: the input base address whose serial LDM feed panics
/// instead of running (null disables). Keyed to one input's address so a
/// concurrently running test's encode never trips it in the shared-process
/// test harness. Compiled out of non-test builds.
#[cfg(test)]
static FEED_PANIC_INPUT: core::sync::atomic::AtomicPtr<u8> =
    core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Test injection: the input base address whose calling-thread builds panic
/// instead of running (null disables), keyed like `FEED_PANIC_INPUT`.
#[cfg(test)]
static BUILD_PANIC_INPUT: core::sync::atomic::AtomicPtr<u8> =
    core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Whether this input's calling-thread builds are armed to panic (see
/// `BUILD_PANIC_INPUT`).
#[cfg(test)]
pub(crate) fn build_panic_armed(src: &[u8]) -> bool {
    let armed = BUILD_PANIC_INPUT.load(Ordering::Relaxed);
    !armed.is_null() && armed.cast_const() == src.as_ptr()
}

/// Adopters that observed the pool poison inside a wait and returned instead
/// of parking again. The caller-build panic test reads the count, so the pin
/// does not depend on wall time for the wakeup itself.
#[cfg(test)]
pub(crate) static POISON_WAKE_COUNT: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn note_poison_wake() {
    POISON_WAKE_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// One frame-continuous LDM generation pass over the whole declared input
/// (the serial feed, R89 map): chunk-bounded forward counts like the
/// frame-continuous parse's own block-bounded generation, publishing after
/// every chunk so jobs start as soon as their span is final. A panic parks
/// its payload in the pool's poison slot and wakes every waiter, so the
/// ordered assembly drains before the panic resumes (the lost-wakeup
/// pitfall's class).
fn run_ldm_feed(
    src: &[u8],
    gate: &Monitor<LdmFeedGate>,
    poison: &Mutex<Option<alloc::boxed::Box<dyn std::any::Any + Send>>>,
    broadcast_poison: &dyn Fn(),
) {
    #[cfg(feature = "job_trace")]
    let trace_feed = std::time::Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Test injection (see `FEED_PANIC_INPUT`): fires before the first
        // publish, so parked waiters exercise the lost-wakeup arm of the
        // panic protocol.
        #[cfg(test)]
        if !FEED_PANIC_INPUT.load(Ordering::Relaxed).is_null()
            && FEED_PANIC_INPUT.load(Ordering::Relaxed).cast_const() == src.as_ptr()
        {
            panic!("injected ldm feed panic");
        }
        let window = gate.lock().window;
        let mut ldm = LdmState::new(window.ilog2(), window);
        let mut chunk = Vec::new();
        let mut pos = 0usize;
        while pos < src.len() {
            let end = (pos + MAX_BLOCK_SIZE as usize).min(src.len());
            chunk.clear();
            ldm.generate(&mut chunk, &src[..end], 0, pos as u64, end as u64);
            let mut g = gate.lock();
            g.seqs.extend_from_slice(&chunk);
            g.published = end as u64;
            drop(g);
            gate.notify_all();
            pos = end;
        }
    }));
    #[cfg(feature = "job_trace")]
    super::job_trace::add_spf_build(trace_feed);
    if result.is_err() {
        if let Ok(mut p) = poison.lock()
            && p.is_none()
        {
            *p = result.err();
        }
        gate.lock().panicked = true;
        broadcast_poison();
    }
}

/// A job's published feed span: waits for the generation to cross the
/// job's end, then copies the sequences whose split lands inside the job
/// with the consumer's beyond-reach filter applied (the same retain
/// `ldm_generate` runs on its own generation). `None` when the feed
/// panicked.
fn take_feed_span(
    gate: &Monitor<LdmFeedGate>,
    start: u64,
    end: u64,
    reach: u64,
) -> Option<Vec<LdmSeq>> {
    let mut g = gate.lock();
    while g.published < end {
        if g.panicked {
            return None;
        }
        g = gate.wait(g);
    }
    let lo = g.seqs.partition_point(|s| s.split < start);
    let hi = g.seqs.partition_point(|s| s.split < end);
    Some(
        g.seqs[lo..hi]
            .iter()
            .filter(|s| s.offset.get() as u64 > reach)
            .copied()
            .collect(),
    )
}

/// The streaming core's serial LDM feed (the pledged arm of the opt
/// rows' feed, see `opt_ldm_feed_band`): the frame-continuous
/// `LdmState` lives on the posting thread — the pump, the one thread
/// that already sees every byte before any job can — and advances as
/// the pump buffers bytes, walking the same absolute block-chunk lattice
/// the bulk feed thread walks, so the publication is bit-identical to
/// the bulk gate's over the same input. Spans are taken at post time (a
/// job posts only once its bytes are buffered and the advance covers
/// them first), so no consumer ever waits.
pub(crate) struct SerialLdmFeed {
    state: LdmState,
    /// Published candidates, split-ascending (generation appends them in
    /// input order).
    seqs: Vec<LdmSeq>,
    /// Input extent whose candidates are published.
    published: u64,
    /// The row window: the jobs' adopted match window (the R95 widened
    /// adoption) and the gate replay's span.
    window: u64,
    /// The beyond-reach retain's bar: the opt consumer's dense tree domain
    /// (see `MatchGeneratorDriver::opt_ldm_feed_reach`), the same filter
    /// `take_feed_span` applies on the bulk side.
    reach: u64,
    /// The declared frame end, or `None` for an open stream until its
    /// finish fixes the final chunk boundary.
    frame_end: Option<u64>,
}

impl SerialLdmFeed {
    pub(crate) fn new(window: u64, reach: u64, frame_end: u64) -> Self {
        Self {
            state: LdmState::new(window.ilog2(), window),
            seqs: Vec::new(),
            published: 0,
            window,
            reach,
            frame_end: Some(frame_end),
        }
    }

    pub(crate) fn new_open(window: u64, reach: u64) -> Self {
        Self {
            frame_end: None,
            ..Self::new(window, reach, 0)
        }
    }

    pub(crate) fn frame_end(&self) -> Option<u64> {
        self.frame_end
    }

    /// Lowest absolute offset the feed's rolling generation may still read:
    /// the full window behind the published extent.
    pub(crate) fn retain_lo(&self) -> u64 {
        self.published.saturating_sub(self.window)
    }

    pub(crate) fn set_frame_end(&mut self, end: u64) {
        if self.frame_end.is_none() {
            self.frame_end = Some(end);
        }
    }

    /// The jobs' adopted match window (see [`JobSpf::Feed`]).
    pub(crate) const fn window(&self) -> u64 {
        self.window
    }

    /// Advance the generation over the resident stream up to `upto`,
    /// publishing whole lattice chunks only: `run_ldm_feed`'s boundaries
    /// are the multiples of `MAX_BLOCK_SIZE` from offset zero plus the
    /// frame end, and `generate` is boundary-sensitive (a forward match
    /// stops at the passed window's end, and the anchor it sets gates the
    /// later splits of its chunk), so a truncation at any other point
    /// would publish a different sequence set than the bulk gate. An
    /// `upto` short of the next boundary parks the walk there; the posts
    /// hold their jobs until the covering chunk is complete (see
    /// `post_due`), so a span taken at post time is always final. `buf`
    /// starts at absolute `buf_base`; the generation window is sliced from
    /// it, and a wrapped open stream keeps the feed's full `window` behind
    /// `published` resident (see `movable_lo`). A pledged frame sets
    /// `frame_end` at construction; an open frame's finish fixes it.
    pub(crate) fn advance(&mut self, buf: &[u8], buf_base: u64, upto: u64) {
        let mut chunk = Vec::new();
        while self.published < upto {
            let next = (self.published / MAX_BLOCK_SIZE as u64 + 1) * MAX_BLOCK_SIZE as u64;
            let end = next.min(self.frame_end.unwrap_or(u64::MAX));
            if end > upto {
                break;
            }
            chunk.clear();
            let win_base = self.published.saturating_sub(self.window).max(buf_base);
            debug_assert!(win_base <= end && end >= buf_base);
            let win = &buf[(win_base - buf_base) as usize..(end - buf_base) as usize];
            self.state
                .generate(&mut chunk, win, win_base, self.published, end);
            self.seqs.extend_from_slice(&chunk);
            self.published = end;
        }
    }

    /// One job's published span: the candidates whose split lands inside
    /// the job, with the beyond-reach retain applied, re-based into the
    /// job view's coordinates. `view_base` is the frozen view's first
    /// absolute offset: the consumer runs in view coordinates (the
    /// matcher's block positions index the view, and `ldm_generate`
    /// partitions the span by them), while the publication's splits are
    /// frame-absolute. A job starting past the window borrows a view
    /// whose base sits past zero — handing it absolute splits would
    /// offset every candidate by the base, so the posted job would parse
    /// its own region against the candidates of a region one base
    /// earlier. The bulk side's view is the whole input, so its base is
    /// zero and the re-base is the identity there.
    pub(crate) fn span_for(&self, start: u64, end: u64, view_base: u64) -> Vec<LdmSeq> {
        let lo = self.seqs.partition_point(|s| s.split < start);
        let hi = self.seqs.partition_point(|s| s.split < end);
        let out: Vec<LdmSeq> = self.seqs[lo..hi]
            .iter()
            .filter(|s| s.offset.get() as u64 > self.reach)
            .map(|s| LdmSeq {
                split: s.split - view_base,
                offset: s.offset,
                len: s.len,
            })
            .collect();
        out
    }
}

/// The capture grid's job size for a source of `len` bytes at a chain
/// reach of `reach` (see `capture_grid`): shared by the bulk planner and
/// the pledged stream's re-grid so the two run the same lattice.
pub(crate) fn capture_job_size(len: u64, reach: usize) -> usize {
    // The reach floor stays under the ceiling: a forced (or LDM-raised)
    // window on a fast row widens the strip past the cap, and the clamp
    // would panic on floor > cap — such sources grid at the cap with
    // strips deeper than one job's span (legal, just less balanced).
    let floor = MIN_JOB_SIZE.max(reach).min(CAPTURE_JOB_CAP as usize);
    len.div_ceil(8).clamp(floor as u64, CAPTURE_JOB_CAP) as usize
}

/// The capture classes' head engagement screen (see `capture_band`): the
/// chain rows and the fast rows' full band keep the near-repeat collision
/// screen (`ldm_head_parses`) — what keeps a max-entropy head (random) or
/// a low-alphabet one (json-class) out of the capture's per-job LDM
/// machinery — while the fast rows' mid band carries the far screen's own
/// verdict (the content-aligned twin count that armed the window in
/// `far_screen::mt_capture_window`, strictly stronger evidence than the
/// collision this checks for). `head_block` is the frame's first block.
fn capture_head_parses(
    shape: crate::InputShape,
    fast_window: Option<u64>,
    head_block: &[u8],
) -> bool {
    if fast_window.is_some() && shape.len.is_some_and(|n| n < LDM_FULL_WINDOW as u64) {
        return true;
    }
    ldm_head_parses(head_block)
}

/// The capture lattice's engagement band for one frame (see
/// `capture_band`): the window's class, which picks the schedule.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CaptureBand {
    /// The chain rows' clamped row window inside
    /// `[LDM_MIDSIZE_WINDOW, LDM_FULL_WINDOW)`: every job's window strip
    /// is a frame prefix — one whole-strip snapshot to the median
    /// boundary (`PrefixPlan::Whole`).
    MidSize { window: u64 },
    /// The chain rows' window at `LDM_FULL_WINDOW` and beyond: jobs keep
    /// their chain strip at the reach, LDM history rides the shared
    /// build's snapshot chain (`PrefixPlan::Windowed`).
    Windowed { window: u64 },
    /// The fast rows' pre-screened far window: the no-build schedule
    /// (`PrefixPlan::SelfFill`) — above-median jobs cold-fill their own
    /// window span, nothing is ever shared.
    Fast { window: u64 },
}

impl CaptureBand {
    /// The capture window the band runs at.
    pub(crate) fn window(&self) -> u64 {
        match self {
            Self::MidSize { window } | Self::Windowed { window } | Self::Fast { window } => *window,
        }
    }
}

/// The capture lattice's engagement over a frame's schedule inputs — the
/// one canonical predicate every capture decision reads: the bulk
/// planner's grid and plan (`capture_grid`, `plan_prefix_ldm`) and the
/// stream core's capture flips (the pledged mid-size engagement and the
/// fast rows' schedule, see `encoder_mt`), so the two paths' classes
/// cannot drift. An explicit `Disable` stands the lattice down; the
/// class's window resolves (the chain rows' clamped row window under
/// `prefix_ldm_window`, else the fast rows' pre-screened `fast_window` —
/// the rows are strategy-disjoint, the `or` never papers over a class
/// conflict); the head screen (`capture_head_parses` over the frame's
/// first block) accepts. `fast_window` is the fast rows' pre-screened
/// capture window (`far_screen::mt_capture_window`; `None` for every
/// other class).
pub(crate) fn capture_band(
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    head: &[u8],
    fast_window: Option<u64>,
    ldm_mode: crate::LdmMode,
) -> Option<CaptureBand> {
    if ldm_mode == crate::LdmMode::Disable {
        return None;
    }
    let window = MatchGeneratorDriver::prefix_ldm_window(level, shape, choice).or(fast_window)?;
    let head = &head[..head.len().min(MAX_BLOCK_SIZE as usize)];
    if !capture_head_parses(shape, fast_window, head) {
        return None;
    }
    Some(match (fast_window.is_some(), window) {
        // The band is a function of the window alone (the rows are
        // strategy-disjoint, so a `fast_window` implies the far window).
        (true, window) => CaptureBand::Fast { window },
        (false, window) if MatchGeneratorDriver::windowed_ldm_capture(window) => {
            CaptureBand::Windowed { window }
        },
        (false, window) => CaptureBand::MidSize { window },
    })
}

/// The deep tree rows' (btlazy2, levels 13-15) windowed-LDM engagement
/// over a frame's schedule inputs: the row's own clamped window (see
/// `MatchGeneratorDriver::deep_ldm_window`) when the head parses — the
/// same collision screen class the capture lattice uses
/// (`ldm_head_parses`, keeping max-entropy and low-alphabet heads on the
/// per-job strip model) — under every mode but an explicit `Disable`.
/// Shared by the bulk dispatch and the pledged stream core so the two run
/// the same schedule and stay byte-identical. `head` is the frame's first
/// block.
pub(crate) fn deep_ldm_band(
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    head: &[u8],
    ldm_mode: crate::LdmMode,
) -> Option<u64> {
    if ldm_mode == crate::LdmMode::Disable {
        return None;
    }
    let window = MatchGeneratorDriver::deep_ldm_window(level, shape, choice)?;
    let head = &head[..head.len().min(MAX_BLOCK_SIZE as usize)];
    if !ldm_head_parses(head) {
        return None;
    }
    Some(window)
}

/// The last job index in `1..n_jobs` whose start `(i * job_size)` sits
/// inside `window` — the tail of the prefix jobs (whole-frame-prefix
/// strips). The predicate is monotone in `i`, so the closed form replaces
/// a literal scan over `1..n_jobs`: a scan's cost is pledge-scaled when
/// `n_jobs` derives from a declared length (a fast row carrying a
/// u64::MAX-class pledge walked ~2^60 candidates before the first staged
/// band resolved, stalling `write` for minutes), while the answer never
/// depends on entries past `window / job_size`.
/// The opt family's serial-LDM feed engagement over a frame's schedule
/// inputs: the row's own clamped window (see
/// `MatchGeneratorDriver::opt_ldm_feed_window`) when the head parses —
/// the same collision screen class the deep band uses — under every mode
/// but an explicit `Disable`. Dictionary frames stay out (their job zero
/// is the dictionary seed job) and so do single-job frames (job zero
/// already runs the frame-continuous LDM of a frame start, so the feed
/// would only move bytes without buying reach).
pub(crate) fn opt_ldm_feed_band(
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    head: &[u8],
    ldm_mode: crate::LdmMode,
) -> Option<u64> {
    if ldm_mode == crate::LdmMode::Disable || !OPT_FEED_ARMED.load(Ordering::Relaxed) {
        return None;
    }
    let window = MatchGeneratorDriver::opt_ldm_feed_window(level, shape, choice)?;
    let head = &head[..head.len().min(MAX_BLOCK_SIZE as usize)];
    if !ldm_head_parses(head) {
        return None;
    }
    Some(window)
}

fn prefix_last_job(n_jobs: u64, job_size: u64, window: u64) -> Option<u64> {
    let last = window / job_size;
    // The empty scan (n_jobs <= 1) has no candidate; the clamp below can
    // otherwise floor a single-job frame onto the out-of-range index 0.
    (n_jobs > 1 && last >= 1).then(|| last.min(n_jobs - 1))
}

/// The windowed band's plan constants (see `plan_prefix_ldm`): the median
/// boundary (the first publish target, balancing the sequential build
/// against the adopters' parallel remainder fills), the last adopter's
/// start (the build's fill target) and the publish cadence. Shared by the
/// bulk plan and the pledged stream's publisher (see `encoder_mt`) so the
/// two run the same publish lattice and their frames agree byte for byte.
pub(crate) fn windowed_plan_constants(
    n_jobs: u64,
    job_size: u64,
    window: u64,
) -> Option<(u64, u64, u64)> {
    let last = prefix_last_job(n_jobs, job_size, window)?;
    let med = (last / 2 + 1) * job_size;
    let stop = (n_jobs - 1) * job_size;
    let cadence = ((stop - med) / 12).max(SPF_SEG);
    Some((med, stop, cadence))
}

/// The capture grid's job size when the frame's class engages the shared
/// prefix fill (see `plan_prefix_ldm`): pinned at the reach floor — the
/// same gates as the plan, so the grid the plan was laid out on is the
/// one the encoder runs, and it is independent of the worker count (the
/// frame bytes cannot depend on how many workers pick the jobs up).
/// The engagement itself is the canonical `capture_band`; an explicit
/// `Disable` stands the lattice down there: no pinned grid, so the
/// worker-scaled job formula takes over.
fn capture_grid(
    len: u64,
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    head: &[u8],
    fast_window: Option<u64>,
    ldm_mode: crate::LdmMode,
) -> Option<usize> {
    let window = capture_band(level, shape, choice, head, fast_window, ldm_mode)?.window();
    let job_size = capture_job_size(
        len,
        MatchGeneratorDriver::strip_for_choice(level, shape, choice, BtDomain::Far) as usize,
    );
    // Eight jobs' worth of input, clamped to the [reach floor, 16 MiB]
    // band (see `capture_job_size`): the floor is where the mid-size
    // capture always gridded (a 32 MiB source keeps its exact 4 MiB
    // lattice), and the 16 MiB side keeps huge inputs finely gridded.
    // Below ~3x the reach the per-job LDM refills measurably erode the
    // far class: each small job's exhaustive fill of its recent history
    // floods the 16-deep LDM buckets and evicts older unique twins that a
    // long job's parse-indexed history (matched interiors skipped) would
    // keep (dll100 at 4 MiB jobs: +0.97 MB over st; at 13.1 MiB: +12 KB).
    let prefix_last = prefix_last_job(len.div_ceil(job_size as u64), job_size as u64, window)?;
    // The SPF bar is implied on every lattice that reaches here: the
    // window is at least LDM_MIDSIZE_WINDOW (2^25) — the fast rows pin
    // LDM_FULL_WINDOW — the job size sits in [len/8, 2^24], and the src
    // clamp keeps len >= window/2, so a window-bound tail clears
    // 2^25 - 2^24 bytes and a job-count-clamped one clears
    // len - 2^24 > 8 MiB either way.
    debug_assert!(prefix_last * job_size as u64 >= SPF_MIN_PREFIX);
    Some(job_size)
}

/// The fast rows' capture schedule for a window the frame's own evidence
/// armed (`far_screen::mt_capture_window`): the pinned capture grid plus
/// the [`PrefixPlan::SelfFill`] median boundary, shared by the bulk
/// planner and the pledged stream port (see `encoder_mt`) so the two run
/// the same lattice and the same above/below-median split. `head` is the
/// frame's first block (the collision screen's span, clamped inside);
/// `ldm_mode` is the frame's own switch — the engagement predicates
/// (`capture_band` under the hood) stand down under `Disable`, so the
/// schedule never leans on the stream constructor's staging gate for it.
pub(crate) fn fast_capture_schedule(
    len: u64,
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    head: &[u8],
    window: u64,
    ldm_mode: crate::LdmMode,
) -> Option<(usize, u64)> {
    let job_size = capture_grid(len, level, shape, choice, head, Some(window), ldm_mode)?;
    // Non-empty by `capture_grid`'s own prefix_last gate (the grid just
    // resolved on the same window); the prefix jobs are the contiguous
    // 1..=last range, so the median boundary — the same balance point
    // `plan_prefix_ldm` splits its schedule at — is job `last / 2 + 1`.
    let last = prefix_last_job(len.div_ceil(job_size as u64), job_size as u64, window)
        .expect("non-empty by the capture grid's own gate");
    Some((job_size, (last / 2 + 1) * job_size as u64))
}

/// Whether the bulk path runs a frame on prefix-strip LDM jobs (the LDM
/// capture classes, see `compress_slice_mt`): the row/window/verdict
/// class plus a head that both parses and carries a wide alphabet, and a
/// job grid whose prefix strips are large enough to pay for the shared
/// fill. Deterministic in the input and level alone (the grid is pinned,
/// see `capture_grid`). `fast_window` is the fast rows' pre-screened
/// capture window (`far_screen::mt_capture_window`; `None` for every
/// other class); an explicit `Disable` returns `None`.
fn plan_prefix_ldm(
    src: &[u8],
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    job_size: usize,
    n_jobs: usize,
    fast_window: Option<u64>,
    ldm_mode: crate::LdmMode,
) -> Option<PrefixPlan> {
    // The canonical engagement (see `capture_band`; the band picks the
    // schedule below, the window the grid gates read).
    let band = capture_band(level, shape, choice, src, fast_window, ldm_mode)?;
    debug_assert_eq!(
        shape.len.and_then(|len| capture_grid(
            len,
            level,
            shape,
            choice,
            src,
            fast_window,
            ldm_mode
        )),
        Some(job_size),
        "the caller pinned the capture grid"
    );
    let window = band.window();
    // Tail jobs whose window strip is a whole frame prefix: the source
    // sits inside the clamped window in the mid-size band, but the bound
    // stays explicit — a mid-stream strip keeps the stock fill either way.
    // The contiguous 1..=last range's median boundary balances the
    // sequential build against the adopters' parallel remainder fills
    // (the same balance point the streaming core's finish tail picks);
    // the SPF bar above the last prefix is implied by the lattice bounds
    // (see `capture_grid`).
    let last = prefix_last_job(n_jobs as u64, job_size as u64, window)?;
    debug_assert!(last * job_size as u64 >= SPF_MIN_PREFIX);
    let med = (last / 2 + 1) * job_size as u64;
    // The fast rows' capture runs the no-build schedule (see
    // `PrefixPlan::SelfFill`): their encode cannot hide a serial build, so
    // the engagement conditions above stay the only gates and every
    // above-boundary job owns its fill.
    if let CaptureBand::Fast { .. } = band {
        return Some(PrefixPlan::SelfFill { med });
    }
    if let CaptureBand::Windowed { .. } = band {
        let (med, stop, cadence) = windowed_plan_constants(n_jobs as u64, job_size as u64, window)?;
        Some(PrefixPlan::Windowed(WindowPlan {
            med,
            stop,
            cadence,
            share: Arc::new(Monitor::new(WindowShare {
                publishes: Vec::new(),
                done: false,
            })),
        }))
    } else {
        Some(PrefixPlan::Whole {
            med,
            share: Arc::new(Monitor::new(None)),
        })
    }
}

/// Fill `[0, med)` once on the calling thread through a pooled state,
/// segmented at LDM batch-freeze points (the only exactly-resumable
/// boundaries — see `LdmState::fill_to_freeze`) and snapshotted at the
/// first freeze at or past `med`. `None` when no freeze lands before the
/// boundary: the tail jobs keep their stock whole-prefix fills.
fn build_prefix_snapshot(
    src: &[u8],
    level: Level,
    shape: crate::InputShape,
    med: u64,
    ldm_mode: crate::LdmMode,
) -> Option<(u64, Arc<StripSnapshot>)> {
    let mut state = take_slice_state(
        level,
        shape,
        reach_probe::ReachChoice::Keep,
        LdmArming::JobPrefix,
    );
    // The take reset clears the switch to Auto; re-reset with the frame's
    // so the build parses exactly as the adopting jobs do (identical under
    // Auto, and Enable's capture rows arm LDM either way — Disable never
    // reaches a build).
    reset_slice_state_mode(
        &mut state,
        level,
        shape,
        reach_probe::ReachChoice::Keep,
        LdmArming::JobPrefix,
        ldm_mode,
    );
    // The stock prefill's clears and LDM restart, then the fill itself in
    // segments whose slack past `med` stays bounded — the loop cannot run
    // the whole prefix hunting a freeze.
    state.matcher.prefill_window(&[], 0);
    let cap = ((med + SPF_SEG) as usize).min(src.len());
    let mut upto = 0u64;
    loop {
        let soft = (upto + SPF_SEG).min(med);
        let Some(freeze) = state.matcher.strip_fill_segment(&src[..cap], 0, upto, soft) else {
            return_slice_state(state);
            return None;
        };
        upto = freeze;
        if upto >= med {
            break;
        }
    }
    let snapshot = Arc::new(state.matcher.snapshot_strip_fill(upto));
    return_slice_state(state);
    Some((upto, snapshot))
}

/// Block until the calling thread publishes the shared prefix fill's
/// build (or a poisoned pool aborts the wait). Re-checks on every wake:
/// the build publishes through the share's own monitor, the poison through
/// the pool's broadcast. Lock order share→poison is one-sided, like
/// the assembly's slot→poison.
fn wait_prefix_build(
    share: &Arc<Monitor<Option<PrefixBuild>>>,
    poison: &Mutex<Option<alloc::boxed::Box<dyn std::any::Any + Send>>>,
) -> Option<(u64, Arc<StripSnapshot>)> {
    let mut guard = share.lock();
    loop {
        if let Some(build) = guard.as_ref() {
            return Some((build.upto, Arc::clone(&build.snapshot)));
        }
        if poison.lock().unwrap().is_some() {
            #[cfg(test)]
            note_poison_wake();
            return None;
        }
        guard = share.wait(guard);
    }
}

/// The windowed band's adopter wait: the first published LDM snapshot at
/// or above `win_base`, the job's LDM window base. A snapshot below the
/// base re-arms the fill there, and the re-armed table's bucket phase
/// (which slots the window-span inserts land in) depends on how far the
/// snapshot reached — so a mid-stream job's pick among below-base
/// snapshots reaches the bytes. At or above the base the adoption is a
/// plain continuation and byte-invariant in the boundary (see
/// `LdmPrefixSnapshot`), so pinning every adopter to the first covering
/// publish — a fixed element of the deterministic publish list — keeps
/// the frame bytes free of claim timing while the remainder fill stays
/// bounded by the window. `None` once the build is done without a usable
/// publish (a build whose freezes never reached `win_base` falls back to
/// the newest publish at or below `start`, or the from-zero fill when it
/// published nothing — both final in the done list, so still
/// timing-free) or the pool is poisoned.
fn wait_ldm_snapshot(
    plan: &WindowPlan,
    poison: &Mutex<Option<alloc::boxed::Box<dyn std::any::Any + Send>>>,
    start: u64,
    win_base: u64,
) -> Option<Arc<LdmPrefixSnapshot>> {
    let mut guard = plan.share.lock();
    loop {
        if let Some(snap) = guard.publishes.iter().find(|s| s.upto >= win_base) {
            return Some(Arc::clone(snap));
        }
        if guard.done {
            return guard
                .publishes
                .iter()
                .rev()
                .find(|s| s.upto <= start)
                .cloned();
        }
        if poison.lock().unwrap().is_some() {
            #[cfg(test)]
            note_poison_wake();
            return None;
        }
        guard = plan.share.wait(guard);
    }
}

/// The windowed band's caller-side build: one sequential LDM fill of the
/// prefix through `stop`, segmented at batch-freeze points, publishing a
/// snapshot whenever the fill crosses the next cadence target (and at
/// `med`, the first target, which every adopter can use). Every publish
/// and the final done flag wake the waiting adopters through the share's
/// own monitor.
fn build_ldm_prefix_chain(
    src: &[u8],
    level: Level,
    shape: crate::InputShape,
    plan: &WindowPlan,
    ldm_mode: crate::LdmMode,
) {
    let mut state = take_slice_state(
        level,
        shape,
        reach_probe::ReachChoice::Keep,
        LdmArming::JobPrefix,
    );
    // The take reset clears the switch to Auto; re-reset with the frame's
    // so the build parses exactly as the adopting jobs do (identical under
    // Auto, and Enable's capture rows arm LDM either way — Disable never
    // reaches a build).
    reset_slice_state_mode(
        &mut state,
        level,
        shape,
        reach_probe::ReachChoice::Keep,
        LdmArming::JobPrefix,
        ldm_mode,
    );
    // The stock prefill's LDM restart (fresh at 0, entry floor 0) — the
    // chain tables stay untouched: this build only feeds the LDM state.
    state.matcher.prefill_window(&[], 0);
    let cap = ((plan.stop + SPF_SEG) as usize).min(src.len());
    let mut upto = 0u64;
    let mut next_pub = plan.med;
    while upto < plan.stop {
        let soft = (upto + SPF_SEG).min(plan.stop);
        let Some(freeze) = state.matcher.ldm_fill_segment(&src[..cap], 0, upto, soft) else {
            break;
        };
        upto = freeze;
        if upto >= next_pub && upto <= plan.stop {
            let snap = Arc::new(state.matcher.ldm_snapshot(upto));
            plan.share.lock().publishes.push(snap);
            next_pub = upto + plan.cadence;
            plan.share.notify_all();
        }
    }
    plan.share.lock().done = true;
    plan.share.notify_all();
    return_slice_state(state);
}

/// Reset a state for a job and apply the job-start gates: fresh entropy
/// tables, the repcode gate and ramp arm unless the job starts the frame
/// (the decoder's repeated-offset history is the format default only
/// there). The prefix of [`run_job_with`] shared with the streaming
/// core's pre-built prefix-fill state (see `encoder_mt::build_spf`),
/// whose state is prepared before it is handed to a worker.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_job_state(
    state: &mut CompressState<MatchGeneratorDriver>,
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    ldm: LdmArming,
    job_start: u64,
    ldm_mode: crate::LdmMode,
    bal_head: &[u8],
    bt_domain: BtDomain,
    opt_fill: OptStripFill,
) {
    reset_slice_state_mode_bal(state, level, shape, choice, ldm, ldm_mode, bal_head);
    // The btlazy rows' domain class: the frame's own head resolved it (see
    // `compress_slice_mt`'s resolution and the stream core's own), so the
    // job never re-resolves from its strip window — a strip tail samples
    // content the frame head never promised.
    state.matcher.set_bt_domain(bt_domain, level);
    // The opt rows' strip tree-fill bound: the frame's own head resolved it
    // (see `opt_strip_fill`), so the job never re-resolves from its strip.
    state.matcher.set_opt_strip_fill(opt_fill);
    if job_start > 0 {
        state.matcher.gate_repcodes();
        let depth = ramp_depth_from_env();
        if depth > 0 {
            state.matcher.arm_ramp(job_start, depth);
        }
    }
    #[cfg(feature = "cfg_dump")]
    super::cfg_dump::record(super::cfg_dump::Record::Job(super::cfg_dump::JobRecord {
        start: job_start,
        rep_gated: job_start > 0,
        ramp_depth: ramp_depth_from_env(),
        cfg: state.matcher.cfg_snapshot(),
    }));
}

/// Compress one job through `state`, resetting it for the job: fresh
/// entropy tables, and the repcode gate unless the job starts the frame
/// (the decoder's repeated-offset history is the format default only there).
/// `shape` is the whole frame's declared shape (length known for bulk,
/// pledge or none for streaming; jobs share it so tables and the header
/// window agree). `ldm` is the job's LDM arming context; `spf` the shared
/// prefix fill's engagement (see [`JobSpf`]) — the windowed band prefill
/// indexes only the chain's reach tail while the job's window (`overlap`)
/// spans the whole LDM history. `origin` is the absolute position of
/// `src`'s index 0 (0 for the bulk frames' absolutely-indexed views, the
/// strip base for the stream's strip views; see
/// `windowed_ldm_prefill`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_job_with<S: BlockSink>(
    state: &mut CompressState<MatchGeneratorDriver>,
    src: &[u8],
    job: Range<usize>,
    overlap: usize,
    is_last_job: bool,
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    ldm: LdmArming,
    spf: JobSpf<'_>,
    ldm_mode: crate::LdmMode,
    bal_head: &[u8],
    bt_domain: BtDomain,
    opt_fill: OptStripFill,
    origin: u64,
) -> S {
    run_job_sink(
        state,
        src,
        job,
        overlap,
        is_last_job,
        level,
        shape,
        choice,
        ldm,
        spf,
        ldm_mode,
        bal_head,
        bt_domain,
        opt_fill,
        origin,
        core::marker::PhantomData,
    )
}

/// [`run_job_with`] into an arbitrary [`BlockSink`].
#[allow(clippy::too_many_arguments)]
fn run_job_sink<S: BlockSink>(
    state: &mut CompressState<MatchGeneratorDriver>,
    src: &[u8],
    job: Range<usize>,
    overlap: usize,
    is_last_job: bool,
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    ldm: LdmArming,
    spf: JobSpf<'_>,
    ldm_mode: crate::LdmMode,
    bal_head: &[u8],
    bt_domain: BtDomain,
    opt_fill: OptStripFill,
    origin: u64,
    _sink: core::marker::PhantomData<S>,
) -> S {
    #[cfg(feature = "job_trace")]
    let trace_reset = std::time::Instant::now();
    prepare_job_state(
        state,
        level,
        shape,
        choice,
        ldm,
        job.start as u64,
        ldm_mode,
        bal_head,
        bt_domain,
        opt_fill,
    );
    #[cfg(feature = "job_trace")]
    super::job_trace::add_reset(trace_reset);
    // The windowed band's chain tables cover the reach tail; every other
    // engagement indexes the whole strip `overlap` names.
    let chain_overlap = if matches!(spf, JobSpf::Windowed(_) | JobSpf::Feed(..)) {
        MatchGeneratorDriver::strip_for_choice(level, shape, choice, bt_domain) as usize
    } else {
        overlap
    };
    let start = job.start;
    let floor = state.matcher.block_size().min(super::pre_split::SPLIT_MIN);
    let output = S::new_out(Vec::new(), src, job.len(), floor);
    compress_job_blocks_with(
        state,
        src,
        job,
        level,
        overlap,
        is_last_job,
        start,
        output,
        chain_overlap,
        spf,
        origin,
    )
}

/// Compress one job on the calling (worker) thread through the per-thread
/// pooled state, so steady-state jobs reuse their hash table allocation.
/// Shared by the streaming burst driver.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_job(
    src: &[u8],
    job: Range<usize>,
    overlap: usize,
    is_last_job: bool,
    level: Level,
    shape: crate::InputShape,
    choice: reach_probe::ReachChoice,
    ldm: LdmArming,
    spf: JobSpf<'_>,
    ldm_mode: crate::LdmMode,
    bal_head: &[u8],
    bt_domain: BtDomain,
    opt_fill: OptStripFill,
) -> JobOut {
    let mut state = take_pooled_slice_state_unreset();
    let output = run_job_sink(
        &mut state,
        src,
        job,
        overlap,
        is_last_job,
        level,
        shape,
        choice,
        ldm,
        spf,
        ldm_mode,
        bal_head,
        bt_domain,
        opt_fill,
        0,
        core::marker::PhantomData,
    );
    return_pooled_slice_state(state);
    output
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec, vec::Vec};
    use std::sync::Mutex;

    use super::{
        CAPTURE_JOB_CAP, MIN_JOB_SIZE, btlazy_job_size, btlazy_job_size_for, capture_grid,
        capture_job_size, compress_slice_mt, dict_job_arming, donation_arming,
        fast_capture_schedule, head_predicts_keep, job_size_for, plain_job_balanced_store,
        plan_prefix_ldm, prefix_last_job, shared_row_strip_arms, take_slice_state,
    };
    use crate::{
        Level,
        common::MAX_BLOCK_SIZE,
        decoding::FrameDecoder,
        encoding::{
            match_generator::{
                BalancedStore, BtDomain, LDM_FULL_WINDOW, LdmArming, MatchGeneratorDriver,
                balanced_store,
            },
            reach_probe::ReachChoice,
        },
        tests::mem_gate::{HeavyMem, heavy_mem},
    };

    /// Wide-alphabet head built from a 96-pattern pool: 8-byte windows
    /// repeat (the capture head screen's parse evidence) and the alphabet
    /// is wide enough to clear it, unlike random or uniform bytes.
    fn pattern_head(len: usize) -> Vec<u8> {
        let mut patterns = Vec::new();
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..96 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut head = Vec::with_capacity(len);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        head
    }

    /// An alphabet head of `syms` distinct bytes, mixed by an LCG so the
    /// sample reads the full width at the verdict's 8 KiB span.
    fn alphabet_head(len: usize, syms: u8) -> Vec<u8> {
        let mut head = Vec::with_capacity(len);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        while head.len() < len {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.push((state >> 33) as u8 % syms);
        }
        head
    }

    /// The Keep prediction splits on the storage verdict's own bars: the
    /// narrow class (json 38-39, skewed 16) keeps the probe's donation,
    /// the wide classes (text 66-79, dll 108-213) stand it down.
    #[test]
    fn head_predicts_keep_splits_on_the_sampled_alphabet() {
        assert!(!head_predicts_keep(&alphabet_head(8 * 1024, 16)));
        assert!(!head_predicts_keep(&alphabet_head(8 * 1024, 40)));
        assert!(head_predicts_keep(&alphabet_head(8 * 1024, 64)));
        assert!(head_predicts_keep(&alphabet_head(8 * 1024, 200)));
        assert!(head_predicts_keep(&pattern_head(8 * 1024)));
        // A short head samples what is there, like the verdict itself.
        assert!(!head_predicts_keep(&alphabet_head(64, 16)));
    }

    /// The prediction is the probe's own verdict on the wide fixture
    /// class: the pattern head (dll-class twins, wide alphabet) measures
    /// Keep through the real dual parse, so standing the donation down
    /// leaves the frame on the reach it would have chosen.
    #[test]
    fn wide_head_prediction_matches_the_probe_verdict() {
        let src = pattern_head(9 << 20);
        let shape = crate::InputShape {
            len: Some(src.len() as u64),
            window_log: None,
        };
        assert!(head_predicts_keep(&src));
        assert_eq!(
            crate::encoding::reach_probe::probe_reach_choice(&src, Level::Balanced, shape),
            ReachChoice::Keep
        );
    }

    /// A wide-head frame over the probe's size bar encodes through the
    /// stand-down path: worker-count invariant, and roundtrips.
    #[test]
    fn wide_head_bulk_mt_is_worker_invariant() {
        let src = pattern_head((8 << 20) + (511 << 10));
        let one = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            2,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let four = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert_eq!(one, four);
        let mut back = vec![0u8; src.len()];
        let n = FrameDecoder::new().decode_all(&four, &mut back).unwrap();
        assert_eq!((n, &back[..n]), (src.len(), &src[..]));
    }

    /// Pooled-state provenance cannot reach the bytes (R25): the bulk
    /// jobs' states come from the cross-thread pool now, so repeated
    /// in-process calls, mixed worker counts and pool-level mixing must
    /// all produce the exact fresh-call bytes.
    #[test]
    fn pooled_bulk_mt_matches_fresh() {
        let mut src = pattern_head(3 << 20);
        // A mid-span phase change: far repeats early, near-local later,
        // so both reach verdicts and the fills see real content.
        let tail = pattern_head(1 << 20);
        for (i, b) in tail.iter().enumerate() {
            src[(2 << 20) + i] = *b;
        }
        let one = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        // Second call rides pooled states from the first.
        let two = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert_eq!(one, two);
        // Mixed worker counts share one pool.
        let w4 = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let again8 = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert_eq!(one, w4);
        assert_eq!(one, again8);
        // A different level between two balanced calls: the pool must
        // reconfigure without residue.
        let _other = compress_slice_mt(
            &src,
            Level::Fast,
            false,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mixed = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert_eq!(one, mixed);
        // And the frame still roundtrips.
        let mut back = vec![0u8; src.len()];
        let n = FrameDecoder::new().decode_all(&one, &mut back).unwrap();
        assert_eq!((n, &back[..n]), (src.len(), &src[..]));
    }

    /// The capture plan (and with it the donation's arming) at the band
    /// edges: only the source-clamped window in [W25, W26) engages — a
    /// `Job`-armed donation would parse the span without LDM there, so the
    /// pairing with `donation_arming` is load-bearing exactly in this band.
    /// The plain jobs' storage verdict resolves exactly the ST entry's
    /// substitution population: level 9 past the probe's size bar with a
    /// wide head on a plain lattice. The size bar, the capture, the
    /// dictionary, a Shrink verdict and every other row keep the stock
    /// chain jobs.
    #[test]
    fn plain_job_balanced_store_gates_the_substitution() {
        let shape = |len: u64| crate::InputShape {
            len: Some(len),
            window_log: None,
        };
        let over_bar = shape(8 * 1024 * 1024);
        let under_bar = shape(8 * 1024 * 1024 - 1);
        let wide = pattern_head(8 * 1024);
        let narrow = alphabet_head(8 * 1024, 16);
        assert_eq!(
            plain_job_balanced_store(
                Level::Balanced,
                over_bar,
                ReachChoice::Keep,
                false,
                false,
                &wide,
            ),
            balanced_store(&wide),
        );
        assert_eq!(
            plain_job_balanced_store(
                Level::Balanced,
                under_bar,
                ReachChoice::Keep,
                false,
                false,
                &wide,
            ),
            BalancedStore::Chain,
        );
        for (level, capture, dict, choice, head) in [
            (Level::Fastest, false, false, ReachChoice::Keep, &wide[..]),
            (Level::Balanced, true, false, ReachChoice::Keep, &wide[..]),
            (Level::Balanced, false, true, ReachChoice::Keep, &wide[..]),
            (
                Level::Balanced,
                false,
                false,
                ReachChoice::Shrink,
                &wide[..],
            ),
            (
                Level::Balanced,
                false,
                false,
                ReachChoice::Keep,
                &narrow[..],
            ),
        ] {
            assert_eq!(
                plain_job_balanced_store(level, over_bar, choice, capture, dict, head),
                BalancedStore::Chain,
                "level {level:?} capture {capture} dict {dict} choice {choice:?}",
            );
        }
    }

    /// The shared strip's arming class: the substitution's row twin is
    /// necessary, and every build band above, a dictionary, a donation and
    /// a two-job geometry keep the stock per-job strips.
    #[test]
    fn shared_row_strip_arms_only_the_plain_lattice_class() {
        let row = BalancedStore::Row;
        let chain = BalancedStore::Chain;
        assert!(shared_row_strip_arms(
            row, false, None, None, None, false, 8
        ));
        // Every disjunct alone keeps the stock strips.
        assert!(!shared_row_strip_arms(
            chain, false, None, None, None, false, 8
        ));
        assert!(!shared_row_strip_arms(
            row, true, None, None, None, false, 8
        ));
        assert!(!shared_row_strip_arms(
            row,
            false,
            None,
            Some(4),
            None,
            false,
            8
        ));
        assert!(!shared_row_strip_arms(
            row,
            false,
            None,
            None,
            Some(4),
            false,
            8
        ));
        assert!(!shared_row_strip_arms(
            row, false, None, None, None, true, 8
        ));
        assert!(!shared_row_strip_arms(
            row, false, None, None, None, false, 2
        ));
        // The lone adopter in a two-job frame reads the same geometry as
        // the substitution itself: the class keeps its stock strip there.
        assert!(shared_row_strip_arms(
            row, false, None, None, None, false, 3
        ));
    }

    /// The shared strip rides the pooled job states like any schedule:
    /// repeated in-process calls over a real multi-strip build (wide head
    /// past the probe's size bar, eight jobs so seven adopt the shared
    /// snapshot) reproduce the armed bytes bit for bit, and the frame
    /// roundtrips. The pool warm path is where a stale builder state
    /// would surface, so the second and third calls pin it.
    #[test]
    fn shared_row_strip_bulk_mt_is_pooled_deterministic() {
        let armed = pattern_head(16 << 20);
        let enc = |src: &[u8]| {
            compress_slice_mt(
                src,
                Level::Balanced,
                false,
                8,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let one = enc(&armed);
        let two = enc(&armed);
        assert_eq!(one, two);
        let three = enc(&armed);
        assert_eq!(one, three);
        let mut back = vec![0u8; armed.len()];
        let n = FrameDecoder::new().decode_all(&one, &mut back).unwrap();
        assert_eq!((n, &back[..n]), (armed.len(), &armed[..]));
    }

    /// An all-gated frame never reaches a table: every adopter leaves its
    /// deferred shared arm pending until job end, so the caller skips the
    /// build and no adopter clones the shared strip. The incompressible
    /// fixture still arms the row twin's reach band and repeats through the
    /// pool; both decoders verify the frame.
    #[test]
    fn shared_row_strip_all_gated_frame_is_pooled_deterministic() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let src = lcg(16 << 20);
        let enc = || {
            compress_slice_mt(
                &src,
                Level::Balanced,
                false,
                8,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let one = enc();
        let two = enc();
        assert_eq!(one, two);
        let mut back = vec![0u8; src.len()];
        let n = FrameDecoder::new().decode_all(&one, &mut back).unwrap();
        assert_eq!((n, &back[..n]), (src.len(), &src[..]));
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(one.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, src);
    }

    /// The substitution rides the pooled job states like any schedule:
    /// repeated in-process calls, a stock chain frame interleaved between
    /// two armed ones, and the roundtrip all hold. The armed fixture is a
    /// wide head past the probe's size bar (the population
    /// `plain_job_balanced_store` gates — with the shared strip armed
    /// too, four jobs so three adopt), the interleaved one a narrow
    /// head over the same bar, so the pool round-trips the row store and
    /// the chain flip-back in one process.
    #[test]
    fn row_substitution_bulk_mt_is_pooled_deterministic() {
        let armed = pattern_head((8 << 20) + (511 << 10));
        let stock = alphabet_head((8 << 20) + (17 << 10), 16);
        let enc = |src: &[u8]| {
            compress_slice_mt(
                src,
                Level::Balanced,
                false,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let one = enc(&armed);
        let stock_one = enc(&stock);
        // Second calls ride pooled states the previous frames left in
        // both storage forms.
        let two = enc(&armed);
        let stock_two = enc(&stock);
        assert_eq!(one, two);
        assert_eq!(stock_one, stock_two);
        // Re-armed after the chain frames: the flip back onto the row
        // twin reproduces the fresh armed bytes.
        let three = enc(&armed);
        assert_eq!(one, three);
        for (label, frame, src) in [
            ("armed", &one, &armed[..]),
            ("stock", &stock_one, &stock[..]),
        ] {
            let mut back = vec![0u8; src.len()];
            let n = FrameDecoder::new().decode_all(frame, &mut back).unwrap();
            assert_eq!((n, &back[..n]), (src.len(), src), "{label}");
        }
    }

    #[test]
    fn donation_arming_pairs_with_the_capture_plan() {
        let src = pattern_head(MAX_BLOCK_SIZE as usize);
        let mib: u64 = 1024 * 1024;
        let cases: &[(u64, u32, Option<u32>, bool)] = &[
            // The mid-size band: row 9's source-clamped window is W25.
            (24 * mib, 2, None, true),
            (17 * mib, 4, None, true),
            // A forced window inside the band engages on a large source.
            (128 * mib, 4, Some(25), true),
            // The full-window band (window W26) engages too — on the
            // windowed job model (chain tables over the reach tail, LDM
            // through the snapshot ring).
            (64 * mib, 4, None, true),
            // Below the band there are no prefix strips worth sharing.
            (8 * mib, 4, None, false),
        ];
        for &(len, workers, window_log, engages) in cases {
            let shape = crate::InputShape {
                len: Some(len),
                window_log,
            };
            let strip = MatchGeneratorDriver::strip_for_choice(
                Level::Balanced,
                shape,
                ReachChoice::Keep,
                BtDomain::Far,
            ) as usize;
            // The planner pins the capture grid (see `compress_slice_mt`).
            let job_size = capture_grid(
                len,
                Level::Balanced,
                shape,
                ReachChoice::Keep,
                &src,
                None,
                crate::LdmMode::Auto,
            )
            .unwrap_or_else(|| job_size_for(len, workers.max(2), strip));
            let n_jobs = len.div_ceil(job_size as u64) as usize;
            let plan = plan_prefix_ldm(
                &src,
                Level::Balanced,
                shape,
                ReachChoice::Keep,
                job_size,
                n_jobs,
                None,
                crate::LdmMode::Auto,
            );
            assert_eq!(
                plan.is_some(),
                engages,
                "len {len} workers {workers} window_log {window_log:?}"
            );
            assert_eq!(
                donation_arming(plan.is_some()),
                if engages {
                    LdmArming::JobPrefix
                } else {
                    LdmArming::Job
                }
            );
        }
        // The head screen: same band, uniform bytes — no capture, and the
        // donation keeps the stock arming.
        let shape = crate::InputShape {
            len: Some(24 * mib),
            window_log: None,
        };
        let strip = MatchGeneratorDriver::strip_for_choice(
            Level::Balanced,
            shape,
            ReachChoice::Keep,
            BtDomain::Far,
        ) as usize;
        let job_size = job_size_for(shape.len.unwrap(), 2, strip);
        let plan = plan_prefix_ldm(
            &vec![0u8; MAX_BLOCK_SIZE as usize],
            Level::Balanced,
            shape,
            ReachChoice::Keep,
            job_size,
            shape.len.unwrap().div_ceil(job_size as u64) as usize,
            None,
            crate::LdmMode::Auto,
        );
        assert!(plan.is_none());
        assert_eq!(donation_arming(plan.is_some()), LdmArming::Job);
    }

    /// Far periodicity whose twins resolve only through LDM inside job
    /// zero's own span: a 4.5 MiB unit (past the row's W22 chain reach)
    /// tiled exactly, so every copy after the first matches 4.5 MiB back.
    /// The unit carries an 8-byte motif every 2 KiB so the incompressibility
    /// gate's repeat probe keeps every block matchable — copy one is then
    /// scanned and LDM-indexed, and copy two's far twins resolve through
    /// the table. The donated job zero must parse with the capture's
    /// arming: a `Job`-armed donation (the arming mismatch this pins)
    /// parses the span without LDM — the capture's clamped window sits
    /// below the `Job` bar — and loses the far twins it holds, diverging
    /// from the single-threaded path by their whole cost.
    #[test]
    fn donated_job_zero_resolves_intra_job_far_twin() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let unit_len = 9 * MIB / 2; // 4.5 MiB
        let mut unit: Vec<u8> = (0..unit_len).map(|_| (rand() & 0xff) as u8).collect();
        let word: [u8; 8] = core::array::from_fn(|_| (rand() & 0xff) as u8);
        let mut i = 0;
        while i + 64 <= unit_len {
            for k in 0..8 {
                unit[i + k * 8..i + k * 8 + 8].copy_from_slice(&word);
            }
            i += 2048;
        }
        let mut data = pattern_head(256 * 1024);
        while data.len() < 32 * MIB {
            let take = unit.len().min(32 * MIB - data.len());
            data.extend_from_slice(&unit[..take]);
        }
        // 32 MiB at two workers grids 8 MiB jobs, so job zero holds the
        // head copy plus ~3.25 MiB of copy two; the capture engages (the
        // head above).
        let st = compress_slice_mt(
            &data,
            Level::from_zstd(9),
            true,
            1,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mt = compress_slice_mt(
            &data,
            Level::from_zstd(9),
            true,
            2,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        for (name, frame) in [("st", &st), ("mt", &mt)] {
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder
                .decode_all(frame, &mut out)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((n, &out[..n]), (data.len(), &data[..]), "{name}");
            let mut libzstd = Vec::new();
            zstd::stream::copy_decode(frame.as_slice(), &mut libzstd).unwrap();
            assert_eq!(libzstd, data, "{name} libzstd");
        }
        assert!(
            mt.len() <= st.len() + st.len() / 50,
            "the intra-job far twin must survive the donated job zero: mt {} vs st {}",
            mt.len(),
            st.len()
        );
    }

    fn lcg(len: usize) -> Vec<u8> {
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        (0..len).map(|_| (rand() & 0xff) as u8).collect()
    }

    /// The fast rows' far-class capture (R21): a mid-band far-class frame —
    /// the R20 fixture class, near-field head twins clearing the screen's
    /// cheap-reject bar and 3 MiB unit copies carrying the paying 2-4 MiB
    /// class — grids onto the capture lattice with the far window declared
    /// and the far class riding cross-job LDM, while a same-size random
    /// source stays stock. The capture is deterministic in the input alone
    /// (mt4 == mt8), and the armed multithreaded frame tracks the armed
    /// single-threaded one (the workers-1 fallback runs the same screen).
    #[test]
    fn fast_row_midband_capture_arms_and_random_stays_stock() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024;
        // One 4 KiB pair in the head keeps the screen's cheap-reject bar
        // open and stays far under its twin bar; the unit copies carry the
        // far class past the screen's near span (the dll class's 3.56 MiB
        // fill).
        let head = lcg(4 * 256 * 1024);
        let unit = lcg(3 * mib);
        let mut data = Vec::with_capacity(head.len() + 11 * unit.len());
        data.extend_from_slice(&head);
        for copy in 0..11u32 {
            for (i, &b) in unit.iter().enumerate() {
                data.push(if i % 4096 == (copy as usize * 1024) % 4096 {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        data.copy_within(..4096, 128 << 10);
        let random = lcg(data.len());
        for level in [Level::Fastest, Level::Fast] {
            let st = compress_slice_mt(
                &data,
                level,
                true,
                1,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let mt4 = compress_slice_mt(
                &data,
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let mt8 = compress_slice_mt(
                &data,
                level,
                true,
                8,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            for (name, frame) in [("st", &st), ("mt4", &mt4)] {
                let mut out = vec![0u8; data.len()];
                let mut decoder = FrameDecoder::new();
                let n = decoder
                    .decode_all(frame, &mut out)
                    .unwrap_or_else(|e| panic!("{level:?} {name}: {e}"));
                assert_eq!((n, &out[..n]), (data.len(), &data[..]), "{level:?} {name}");
                let mut libzstd = Vec::new();
                zstd::stream::copy_decode(frame.as_slice(), &mut libzstd).unwrap();
                assert_eq!(libzstd, data, "{level:?} {name} libzstd");
            }
            assert_eq!(mt4, mt8, "{level:?}: mt4 != mt8");
            // The armed frame carries the far window (W26) in its window
            // descriptor byte, at the same offset the single-threaded
            // entry's does.
            assert_eq!(mt4[5], 0x80, "{level:?}: armed window descriptor");
            // The far class rides the cross-job LDM: within the job-split
            // noise of the frame-continuous armed parse, and far under the
            // stock parse a same-size random source takes.
            assert!(
                mt4.len() <= st.len() + st.len() / 20,
                "{level:?}: mt {} vs armed st {}",
                mt4.len(),
                st.len()
            );
            let stock_random = compress_slice_mt(
                &random,
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            assert!(
                mt4.len() * 2 < stock_random.len(),
                "{level:?}: armed {} vs random {}",
                mt4.len(),
                stock_random.len()
            );
            // The random head fails the screen: its frame keeps the stock
            // window — the same header bytes a below-band random source
            // carries (the FCS tail differs; the prefix compared here does
            // not).
            let below_band = compress_slice_mt(
                &random[..15 * mib],
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            assert_eq!(
                &stock_random[..6],
                &below_band[..6],
                "{level:?}: stock header moved"
            );
        }
    }

    /// The fast rows' full-band capture engages on geometry (no screen may
    /// run there), gated by the same head engagement screen the chain rows
    /// use — a max-entropy head keeps the per-job stock parse.
    /// The prefix-job tail's closed form (`prefix_last_job`) must equal
    /// the literal scans it replaced — `capture_grid`'s reverse walk and
    /// the contiguous filter's median — over a sweep of bounded
    /// len/job_size/window triples covering the empty, window-clamped and
    /// job-count-clamped arms.
    #[test]
    fn prefix_last_job_closed_form_matches_the_scan() {
        let mib = 1024 * 1024u64;
        for len in [
            512 * 1024,
            mib,
            5 * mib,
            17 * mib,
            33 * mib,
            100 * mib,
            1024 * mib,
        ] {
            for job_size in [512 * 1024, mib, 3 * mib, 8 * mib, 16 * mib] {
                for window in [
                    512 * 1024,
                    2 * mib,
                    8 * mib,
                    17 * mib,
                    32 * mib,
                    33 * mib,
                    64 * mib,
                ] {
                    let n_jobs = len.div_ceil(job_size);
                    let naive_last = (1..n_jobs).rfind(|&i| i * job_size <= window);
                    assert_eq!(
                        prefix_last_job(n_jobs, job_size, window),
                        naive_last,
                        "len {len} job_size {job_size} window {window}"
                    );
                    let Some(last) = naive_last else { continue };
                    // The old schedule's median: the contiguous prefix
                    // list's 0-based last/2 entry.
                    let naive_med = (1..n_jobs)
                        .filter(|&i| i * job_size <= window)
                        .nth((last / 2) as usize)
                        .map(|i| i * job_size);
                    assert_eq!(Some((last / 2 + 1) * job_size), naive_med);
                }
            }
        }
    }

    /// The dictionary job's arming fold: only the frame-wide disarm
    /// reaches the owned-window dictionary job — every other context
    /// (stock `Job`, the capture bands' `JobPrefix`) keeps the per-job
    /// LDM model, the R54 band contract.
    #[test]
    fn dict_job_arming_honors_only_the_frame_disarm() {
        assert_eq!(dict_job_arming(LdmArming::Job), LdmArming::Job);
        assert_eq!(dict_job_arming(LdmArming::JobPrefix), LdmArming::Job);
        assert_eq!(dict_job_arming(LdmArming::FarDead), LdmArming::FarDead);
    }

    /// `capture_job_size`'s forced-window arm: a reach (the widened strip
    /// a raised window leaves on a fast row — R57's clamp-panic class)
    /// past the 16 MiB cap floors the grid at the cap instead of
    /// panicking on floor > cap — strips deeper than one job's span are
    /// legal, just less balanced — and the in-band arms stay pinned.
    #[test]
    fn capture_job_size_clamps_a_reach_past_the_cap() {
        let mib = 1024 * 1024u64;
        let cap = CAPTURE_JOB_CAP;
        // Above the cap the floor IS the cap, whatever the length: one
        // 16 MiB grid, never a panic.
        for reach in [cap as usize + 1, 2 * cap as usize, 1 << 30] {
            for len in [1, 1024, 8 * mib, 128 * mib, 1 << 40] {
                assert_eq!(capture_job_size(len, reach), cap as usize);
            }
        }
        // At the cap exactly the same: the min() is inclusive.
        assert_eq!(capture_job_size(1 << 40, cap as usize), cap as usize);
        // In-band: below the reach the floor rules, above it len/8, and
        // the small-job floor stands when the reach is small.
        assert_eq!(
            capture_job_size(64 * mib, 4 * mib as usize),
            8 * mib as usize
        );
        assert_eq!(capture_job_size(128 * mib, mib as usize), 16 * mib as usize);
        assert_eq!(capture_job_size(mib, MIN_JOB_SIZE), MIN_JOB_SIZE);
        assert_eq!(capture_job_size(1, 1), MIN_JOB_SIZE);
    }

    /// The btlazy rows' resolved grid (R147): the pinned four-strip grid or
    /// one equal segment per worker. The equal segment stands on a sparse
    /// `Dense` head and on every non-`Dense` class (the far and near rows'
    /// twins sit in their own reach bands, where the equal grid is the
    /// measured win), and the pin stands on a `Dense` head whose 4 MiB
    /// sample fills the far screen's twin bar, on the deep-LDM class and
    /// below the sample span.
    #[test]
    fn btlazy_resolved_grid_reads_the_head_density() {
        const MIB: usize = 1024 * 1024;
        let strip = 4 * MIB;
        let len = 33 * MIB as u64;
        let equal = 33 * MIB / 8;
        let pin = btlazy_job_size(strip);
        let sparse = lcg(super::far_screen::SCREEN_SPAN);
        // The tiled class: a 441 KiB unit repeated across the whole sample.
        let tile = lcg(441 * 1024);
        let tiled = (0..super::far_screen::SCREEN_SPAN)
            .map(|i| tile[i % tile.len()])
            .collect::<Vec<u8>>();
        assert_eq!(
            btlazy_job_size_for(len, 8, strip, BtDomain::Dense, &sparse, false),
            equal
        );
        assert_eq!(
            btlazy_job_size_for(len, 8, strip, BtDomain::Dense, &tiled, false),
            pin
        );
        // The compare-volume class holds the same density guard.
        assert_eq!(
            btlazy_job_size_for(len, 8, strip, BtDomain::DenseCompare, &tiled, false),
            pin
        );
        // The far and near classes take the equal grid even on a tiled
        // head: their job strips are not the Dense row's 4 MiB domain.
        for domain in [BtDomain::Far, BtDomain::Near] {
            assert_eq!(
                btlazy_job_size_for(len, 8, strip, domain, &tiled, false),
                equal
            );
        }
        // The deep-LDM class cold-fills the 64 MiB row window per job.
        assert_eq!(
            btlazy_job_size_for(len, 8, strip, BtDomain::Dense, &sparse, true),
            pin
        );
        // Below the density sample's span the verdict does not exist.
        assert_eq!(
            btlazy_job_size_for(2 * MIB as u64, 2, strip, BtDomain::Dense, &sparse, false),
            pin
        );
        // The job floor keeps a many-worker frame above one megabyte.
        assert_eq!(
            btlazy_job_size_for(8 * MIB as u64, 32, strip, BtDomain::Dense, &sparse, false),
            MIN_JOB_SIZE
        );
    }

    /// A declared length of u64 scale (a genuine absurd pledge, or compat's
    /// ContentSizeFlag=false twin of one) must resolve the capture schedule
    /// instantly: the walks the closed form replaced iterated
    /// n_jobs = len / 16 MiB candidates — minutes at u64::MAX — so this
    /// test hanging is the regression signal.
    #[test]
    fn capture_schedule_survives_absurd_declared_lens() {
        let head = pattern_head(MAX_BLOCK_SIZE as usize);
        let shape = crate::InputShape {
            len: Some(u64::MAX),
            window_log: None,
        };
        for level in [Level::Fastest, Level::Fast] {
            let window = super::far_screen::mt_capture_window(level, shape, &head);
            assert_eq!(window, Some(LDM_FULL_WINDOW as u64), "{level:?}");
            // The pinned lattice: 16 MiB jobs, the prefix tail at the
            // window bound (job 4), the median at job 3.
            assert_eq!(
                capture_grid(
                    u64::MAX,
                    level,
                    shape,
                    ReachChoice::Keep,
                    &head,
                    window,
                    crate::LdmMode::Auto
                ),
                Some(16 * 1024 * 1024),
                "{level:?}"
            );
            assert_eq!(
                fast_capture_schedule(
                    u64::MAX,
                    level,
                    shape,
                    ReachChoice::Keep,
                    &head,
                    window.unwrap(),
                    crate::LdmMode::Auto
                ),
                Some((16 * 1024 * 1024, 48 * 1024 * 1024)),
                "{level:?}"
            );
            // The frame's own switch stands the schedule down: the
            // predicate must not lean on the caller's staging gates.
            assert_eq!(
                fast_capture_schedule(
                    u64::MAX,
                    level,
                    shape,
                    ReachChoice::Keep,
                    &head,
                    window.unwrap(),
                    crate::LdmMode::Disable
                ),
                None,
                "{level:?}"
            );
        }
    }

    #[test]
    fn fast_row_fullband_capture_engages_on_geometry() {
        let parses = pattern_head(MAX_BLOCK_SIZE as usize);
        let rejects = lcg(MAX_BLOCK_SIZE as usize);
        let shape = crate::InputShape {
            len: Some(100 * 1024 * 1024),
            window_log: None,
        };
        for level in [Level::Fastest, Level::Fast] {
            for (name, head) in [("parses", &parses), ("random", &rejects)] {
                let fast_window = super::far_screen::mt_capture_window(level, shape, head);
                assert_eq!(
                    fast_window,
                    Some(LDM_FULL_WINDOW as u64),
                    "{level:?} {name}"
                );
                let grid = capture_grid(
                    shape.len.unwrap(),
                    level,
                    shape,
                    ReachChoice::Keep,
                    head,
                    fast_window,
                    crate::LdmMode::Auto,
                );
                assert_eq!(grid.is_some(), name == "parses", "{level:?} {name}");
            }
        }
    }

    /// The fast rows' no-build capture (R22): a full-band frame runs every
    /// job on the snapshot-less windowed prefill — the last jobs start
    /// past the W26 window, so their spans cold re-arm at a non-zero
    /// `ldm_base` (the distance-filter equivalence, see
    /// `windowed_ldm_prefill`). The frame stays worker-independent and
    /// deterministic (no scheduling input exists without a shared build)
    /// and the far class rides the per-job LDM within the job-split noise
    /// of the frame-continuous armed parse.
    #[test]
    fn fast_row_fullband_capture_self_fills_midstream_jobs() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let total = 76 * MIB;
        let unit_len = 5 * MIB;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        unit[..head_len].copy_from_slice(&pattern_head(head_len));
        let head_copy = unit[..head_len].to_vec();
        unit[MIB..MIB + head_len].copy_from_slice(&head_copy);
        let mut data = Vec::with_capacity(total);
        for copy in 0..u32::MAX {
            if data.len() >= total {
                break;
            }
            let take = unit.len().min(total - data.len());
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..take].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        for level in [Level::Fastest, Level::Fast] {
            let st = compress_slice_mt(
                &data,
                level,
                true,
                1,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let mt4 = compress_slice_mt(
                &data,
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let mt8 = compress_slice_mt(
                &data,
                level,
                true,
                8,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder
                .decode_all(&mt8, &mut out)
                .unwrap_or_else(|e| panic!("{level:?}: {e}"));
            assert_eq!((n, &out[..n]), (data.len(), &data[..]), "{level:?}");
            let mut decoded = Vec::new();
            zstd::stream::copy_decode(mt8.as_slice(), &mut decoded).unwrap();
            assert_eq!(decoded, data, "{level:?} libzstd");
            assert_eq!(mt4, mt8, "{level:?}: mt4 != mt8");
            assert_eq!(
                mt8,
                compress_slice_mt(
                    &data,
                    level,
                    true,
                    8,
                    None,
                    None,
                    None,
                    crate::LdmMode::Auto
                ),
                "{level:?}: run-to-run determinism"
            );
            assert!(
                mt8.len() <= st.len() + st.len() / 20,
                "{level:?}: the far class must survive the self-fill: mt {} vs armed st {}",
                mt8.len(),
                st.len()
            );
        }
    }

    /// The deep rows' windowed LDM (R88): a dll-class Best-tier frame — a
    /// wide-alphabet head that parses plus whole-unit copies at a 5 MiB
    /// period, beyond the tree domain and inside the clamped window —
    /// runs every job on the snapshot-less windowed prefill. The frame
    /// stays worker-independent and deterministic (no shared build, no
    /// scheduling input), roundtrips through both decoders, and the far
    /// class beyond the tree domain survives the job split within the
    /// job-split noise of the frame-continuous parse.
    #[test]
    fn deep_rows_windowed_ldm_carries_far_repeats() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        let total = 17 * MIB + 123 * 1024;
        let unit_len = 5 * MIB;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        unit[..head_len].copy_from_slice(&pattern_head(head_len));
        let mut data = Vec::with_capacity(total);
        for copy in 0..u32::MAX {
            if data.len() >= total {
                break;
            }
            let take = unit.len().min(total - data.len());
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..take].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        let encode = |workers: u32| {
            compress_slice_mt(
                &data,
                Level::Best,
                true,
                workers,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let st = encode(1);
        let mt4 = encode(4);
        let mt8 = encode(8);
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder
            .decode_all(&mt8, &mut out)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(mt8.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data, "libzstd");
        assert_eq!(mt4, mt8, "mt4 != mt8");
        assert_eq!(mt8, encode(8), "run-to-run determinism");
        assert!(
            mt8.len() <= st.len() + st.len() / 20,
            "the far class must survive the windowed prefill: mt {} vs armed st {}",
            mt8.len(),
            st.len()
        );
        // The engagement itself: this fixture arms the btlazy row, and the
        // opt family stays out until its finder carries the long-compare
        // form (the measured wall falsification, see dev/negative).
        let shape = crate::InputShape {
            len: Some(data.len() as u64),
            window_log: None,
        };
        let head = &data[..data.len().min(MAX_BLOCK_SIZE as usize)];
        assert!(
            super::deep_ldm_band(
                Level::Best,
                shape,
                ReachChoice::Keep,
                head,
                crate::LdmMode::Auto
            )
            .is_some()
        );
        for level in [Level::Opt, Level::Ultra] {
            assert!(
                super::deep_ldm_band(level, shape, ReachChoice::Keep, head, crate::LdmMode::Auto)
                    .is_none(),
                "{level:?}: the windowed schedule stands down on the opt family"
            );
        }
    }

    /// The opt family's serial LDM feed (R92): one frame-continuous pass
    /// publishes each job's far-candidate span ahead of the jobs, so the
    /// far class survives the job split on the opt rows. The fixture sits
    /// in the [32, 64) MiB mid-size band with a parsing head, the band the
    /// feed arms on; a head that does not parse keeps the per-job model.
    #[test]
    fn opt_serial_ldm_feed_carries_far_repeats() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let _switch = super::FEED_TEST_SWITCH.lock().unwrap();
        let total = 33 * MIB + 123 * 1024;
        // The unit period sits past the row's 8 MiB strip reach: the reach
        // head fill covers the 4-8 MiB near band, so the repeats the feed
        // must carry live beyond the per-job strip.
        let unit_len = 9 * MIB;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        unit[..head_len].copy_from_slice(&pattern_head(head_len));
        let mut data = Vec::with_capacity(total);
        while data.len() < total {
            let take = unit.len().min(total - data.len());
            data.extend_from_slice(&unit[..take]);
        }
        let shape = crate::InputShape {
            len: Some(data.len() as u64),
            window_log: None,
        };
        let head = &data[..data.len().min(MAX_BLOCK_SIZE as usize)];
        for level in [Level::Opt, Level::Ultra] {
            assert!(
                super::opt_ldm_feed_band(
                    level,
                    shape,
                    ReachChoice::Keep,
                    head,
                    crate::LdmMode::Auto
                )
                .is_some(),
                "{level:?}: the fixture must arm the feed"
            );
            assert!(
                super::opt_ldm_feed_band(
                    level,
                    shape,
                    ReachChoice::Keep,
                    head,
                    crate::LdmMode::Disable
                )
                .is_none(),
                "{level:?}: an explicit Disable stands the feed down"
            );
        }
        assert!(
            super::opt_ldm_feed_band(
                Level::Opt,
                shape,
                ReachChoice::Keep,
                &lcg(MAX_BLOCK_SIZE as usize),
                crate::LdmMode::Auto
            )
            .is_none(),
            "a head that does not parse keeps the per-job model"
        );
        let encode = |workers: u32| {
            compress_slice_mt(
                &data,
                Level::Opt,
                true,
                workers,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let _st = encode(1);
        let mt8 = encode(8);
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder
            .decode_all(&mt8, &mut out)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(mt8.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data, "libzstd");
        // A far-less frame between two identical calls keeps the bytes
        // fixed: the pooled states must not carry another frame's
        // published candidates.
        let noise = textish(2 * MIB);
        let interleaved = compress_slice_mt(
            &noise,
            Level::Ultra,
            true,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert!(interleaved.len() < noise.len());
        assert_eq!(mt8, encode(8), "pooled-state determinism across frames");
        // The stock per-job bytes are the reference the feed must beat on
        // this fixture (its exact-copy units keep a paying far class
        // while the row's job-boundary resets cost the stock row).
        let feed_guard = INJECT_LOCK.lock().unwrap();
        super::set_ldm_feed_for_tests(false);
        let stock = encode(8);
        super::set_ldm_feed_for_tests(true);
        drop(feed_guard);
        assert_ne!(stock, mt8, "the feed must move the armed cells' bytes");
        // A period past the row's 8 MiB reach keeps the feed's far class
        // out of the per-job strip, so the feed must not lose the stock arm.
        assert!(
            mt8.len() <= stock.len(),
            "the feed must not lose the stock jobs: feed {} vs stock {}",
            mt8.len(),
            stock.len()
        );
    }

    /// Serializes every process-global feed switch (the injection key and
    /// `set_ldm_feed_for_tests`): a store re-keying another test's encode
    /// is the stage-A injection race (`3010952c`), and a feed stood down
    /// under this test's encode would park the panic unparked.
    static INJECT_LOCK: Mutex<()> = Mutex::new(());

    /// A panic inside the feed thread must surface to the encode caller:
    /// the payload parks in the poison slot, the waiters that see
    /// `panicked` release their slots as empty, the assembly drains, and
    /// the scope end resumes the unwind — a lost notify on the panic arm
    /// would park the caller instead. The retired workers' pooled states
    /// must not stall the next encode: a fresh frame on the same thread
    /// round-trips byte-exact.
    #[test]
    fn ldm_feed_panic_surfaces_and_pool_recovers() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        // The feed stand-down below rekeys the process-global arm flag, so
        // the whole window rides under the feed switch like every other
        // flipper; `INJECT_LOCK` alone leaves the switch-holding tests free
        // to read the flag stood down mid-encode.
        let _feed = super::FEED_TEST_SWITCH.lock().unwrap();
        let total = 33 * MIB + 123 * 1024;
        let unit_len = 5 * MIB;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        unit[..head_len].copy_from_slice(&pattern_head(head_len));
        let mut data = Vec::with_capacity(total);
        while data.len() < total {
            let take = unit.len().min(total - data.len());
            data.extend_from_slice(&unit[..take]);
        }
        let encode = || {
            compress_slice_mt(
                &data,
                Level::Ultra,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let inject_guard = INJECT_LOCK.lock().unwrap();
        super::FEED_PANIC_INPUT.store(
            data.as_ptr().cast_mut(),
            core::sync::atomic::Ordering::Relaxed,
        );
        let blew = std::panic::catch_unwind(std::panic::AssertUnwindSafe(encode));
        super::FEED_PANIC_INPUT.store(core::ptr::null_mut(), core::sync::atomic::Ordering::Relaxed);
        drop(inject_guard);
        let payload = blew.expect_err("the feed panic must surface to the caller");
        let msg = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
        assert_eq!(msg, Some("injected ldm feed panic"));

        let frame = encode();
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder
            .decode_all(&frame, &mut out)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// A panic in the calling thread's shared builds must surface to the
    /// encode caller: the payload parks in the pool's poison slot, the parked
    /// adopters see it and drain their slots, the assembly completes, and the
    /// scope end resumes the unwind. Without the parking entry the scope's
    /// join waits forever on a publish that will never come, so the encode
    /// rides a watchdog that fails the test instead of stalling the suite.
    #[test]
    fn caller_build_panic_surfaces_and_pool_recovers() {
        use core::sync::atomic::Ordering;

        let _mem = heavy_mem(HeavyMem::Mid);
        // One case per calling-thread build: the shared row strip (adopters
        // park in `SharedRowStripGate::wait`) and the whole-prefix build
        // (`wait_prefix_build`). The fixtures are the arming classes
        // `shared_row_strip_bulk_mt_is_pooled_deterministic` and
        // `mt_midsize_prefix_ldm_keeps_far_repeats` run. The build panic
        // fires on the first demand, so later jobs may observe the poison at
        // their loop head without ever parking; the wake pin covers the
        // demanding adopter, and the watchdog covers the join.
        for (label, len, workers) in [
            ("row strip", 16 << 20, 8),
            ("whole prefix", (16 << 20) + (512 << 10), 8),
        ] {
            let (tx, rx) = std::sync::mpsc::channel();
            let handle = std::thread::spawn(move || {
                let src = pattern_head(len);
                let woke = super::POISON_WAKE_COUNT.load(Ordering::Relaxed);
                super::BUILD_PANIC_INPUT.store(src.as_ptr().cast_mut(), Ordering::Relaxed);
                let blown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    compress_slice_mt(
                        &src,
                        Level::Balanced,
                        false,
                        workers,
                        None,
                        None,
                        None,
                        crate::LdmMode::Auto,
                    )
                }));
                super::BUILD_PANIC_INPUT.store(core::ptr::null_mut(), Ordering::Relaxed);
                let payload = blown.expect_err("the build panic must surface to the caller");
                let msg = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
                assert_eq!(msg, Some("injected shared build panic"), "{label}");
                let woke = super::POISON_WAKE_COUNT.load(Ordering::Relaxed) - woke;
                assert!(
                    woke >= 1,
                    "{label}: {woke} adopters woke off the poison, expected at least 1"
                );
                // Pool recovery: the poisoned frame's builder states leaked
                // on the unwind, and the next frame must not stall on them.
                let frame = compress_slice_mt(
                    &src,
                    Level::Balanced,
                    false,
                    workers,
                    None,
                    None,
                    None,
                    crate::LdmMode::Auto,
                );
                let mut back = vec![0u8; src.len()];
                let n = FrameDecoder::new().decode_all(&frame, &mut back).unwrap();
                assert_eq!((n, &back[..n]), (src.len(), &src[..]), "{label}");
                let _ = tx.send(());
            });
            assert!(
                rx.recv_timeout(std::time::Duration::from_secs(30)).is_ok(),
                "{label}: the build panic deadlocked the pool join"
            );
            handle.join().unwrap();
        }
    }

    /// Text-like data: repeating vocabulary with variation, so matches,
    /// repcodes and entropy coding all engage across job boundaries.
    fn textish(len: usize) -> Vec<u8> {
        let words: Vec<&[u8]> = vec![
            b"the ", b"quick ", b"brown ", b"fox ", b"jumps ", b"over ", b"lazy ", b"dog ",
            b"lorem ", b"ipsum ", b"dolor ", b"sit ", b"amet ",
        ];
        let mut state = 7u64;
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let w = words[((state >> 33) as usize) % words.len()];
            let take = w.len().min(len - out.len());
            out.extend_from_slice(&w[..take]);
        }
        out
    }

    fn shapes() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("text", textish(5 * 1024 * 1024 + 123)),
            ("zeros", vec![0u8; 4 * 1024 * 1024]),
            ("random", lcg(2 * 1024 * 1024 + 7)),
            ("exact-jobs", textish(4 * 1024 * 1024)),
        ]
    }

    #[test]
    fn mt_frames_decode_identically() {
        for (name, data) in shapes() {
            for workers in [2u32, 4] {
                for checksum in [true, false] {
                    let compressed = compress_slice_mt(
                        &data,
                        Level::Fastest,
                        checksum,
                        workers,
                        None,
                        None,
                        None,
                        crate::LdmMode::Auto,
                    );
                    // our decoder, exact-size output slice
                    let mut out = vec![0u8; data.len()];
                    let mut decoder = FrameDecoder::new();
                    let n = decoder
                        .decode_all(&compressed, &mut out)
                        .unwrap_or_else(|e| panic!("{name}/{workers}/{checksum}: {e}"));
                    assert_eq!(
                        (n, &out[..n]),
                        (data.len(), &data[..]),
                        "{name}/{workers}/{checksum}"
                    );
                    // libzstd decodes the assembled frame too
                    let mut decoded = Vec::new();
                    zstd::stream::copy_decode(compressed.as_slice(), &mut decoded).unwrap();
                    assert_eq!(decoded, data, "{name}/{workers}/{checksum}");
                }
            }
        }
    }

    #[test]
    fn mt_output_is_deterministic() {
        let data = textish(3 * 1024 * 1024);
        let a = compress_slice_mt(
            &data,
            Level::Fastest,
            true,
            3,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let b = compress_slice_mt(
            &data,
            Level::Fastest,
            true,
            3,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert_eq!(a, b);
    }

    /// The overlap strip must keep the multithreaded ratio close to the
    /// single-threaded one on data whose repeats fit inside a window.
    #[test]
    fn mt_ratio_stays_close_to_single_thread() {
        let data = textish(6 * 1024 * 1024);
        let st = compress_slice_mt(
            &data,
            Level::Fastest,
            true,
            1,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mt = compress_slice_mt(
            &data,
            Level::Fastest,
            true,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert!(
            mt.len() <= st.len() + st.len() / 50,
            "single {} vs multi {}",
            st.len(),
            mt.len()
        );
    }

    /// The chain levels must ride the job path too: the repcode gate plus a
    /// fresh-table job start interact with the deeper search.
    #[test]
    fn mt_chain_levels_roundtrip() {
        let data = textish(5 * 1024 * 1024);
        for level in [Level::Fast, Level::Balanced] {
            let compressed = compress_slice_mt(
                &data,
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder.decode_all(&compressed, &mut out).unwrap();
            assert_eq!((n, &out[..n]), (data.len(), &data[..]));
            let st = crate::encoding::compress_slice_to_vec(&data, level);
            assert!(
                compressed.len() <= st.len() + st.len() / 50,
                "mt ratio must stay near single-thread: {} vs {}",
                compressed.len(),
                st.len()
            );
        }
    }

    /// A repeat period that fits the level's window must keep matching
    /// across job borders: the strip is indexed, so the only ratio loss left
    /// is the job-start entropy restarts. Data whose period exceeds the old
    /// un-indexed strip collapsed the ratio by an order of magnitude.
    #[test]
    fn mt_periodic_repeat_matches_across_jobs() {
        let unit = textish(300 * 1024);
        let data: Vec<u8> = (0..24).flat_map(|_| unit.iter().copied()).collect();
        for level in [Level::Fastest, Level::Fast, Level::Balanced] {
            let st = compress_slice_mt(
                &data,
                level,
                true,
                1,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let mt = compress_slice_mt(
                &data,
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            assert!(
                mt.len() <= st.len() + st.len() / 50,
                "{level:?}: periodic data must match across jobs, mt {} vs st {}",
                mt.len(),
                st.len()
            );
        }
    }

    /// The mid-size prefix-LDM class (dll32-shaped frames): jobs borrow the
    /// whole clamped window as their strip, so repeats beyond the chain
    /// reach survive the job split — the multithreaded ratio stays near the
    /// frame-continuous one instead of dropping the far class. The corpus
    /// tiles four mutated copies of one 5 MiB unit, so its redundancy sits
    /// at 5 MiB periods: beyond the row's W22 reach, exactly LDM's class.
    #[test]
    fn mt_midsize_prefix_ldm_keeps_far_repeats() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let unit_len = 5 * 1024 * 1024;
        let mut unit = lcg(unit_len);
        // A code-like 256 KiB head — instructions drawn from a 96-pattern
        // pool: wide alphabet (the engagement screen's bar) and repeated
        // 8-byte windows (its parse evidence), aperiodic so the probe's
        // keep parse pays no periodic-bucket walks. The head re-copies 1
        // MiB into the unit (a repeat only the stock reach finds), and
        // the unit-to-unit copies below sit at 5 MiB periods — beyond the
        // chain reach, exactly LDM's class.
        let head_len = 256 * 1024;
        let mut patterns = Vec::with_capacity(96);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..96 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut head = Vec::with_capacity(head_len);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < head_len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        unit[..head_len].copy_from_slice(&head);
        unit[1024 * 1024..1024 * 1024 + head_len].copy_from_slice(&head);
        let mut data = Vec::with_capacity(4 * unit_len);
        for copy in 0..4u32 {
            for (i, &b) in unit.iter().enumerate() {
                // One flipped byte per 4 KiB keeps the copies' 64-byte
                // windows intact while no copy is exact.
                data.push(if i % 4096 == (copy as usize * 1024) % 4096 {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        let st = compress_slice_mt(
            &data,
            Level::Balanced,
            true,
            1,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mt4 = compress_slice_mt(
            &data,
            Level::Balanced,
            true,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mt8 = compress_slice_mt(
            &data,
            Level::Balanced,
            true,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder
            .decode_all(&mt4, &mut out)
            .unwrap_or_else(|e| panic!("midsize decode: {e}"));
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(mt4.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data);
        // Same job grid at this size, so the worker count cannot show in
        // the bytes; and repeated runs are identical by construction.
        if mt4 != mt8 {
            let at = mt4.iter().zip(mt8.iter()).position(|(a, b)| a != b);
            panic!(
                "mt4 {} mt8 {} st {} first-diff {at:?}",
                mt4.len(),
                mt8.len(),
                st.len()
            );
        }
        assert_eq!(
            mt4,
            compress_slice_mt(
                &data,
                Level::Balanced,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto
            )
        );
        assert!(
            mt4.len() <= st.len() + st.len() / 50,
            "the far class must survive the job split: mt {} vs st {}",
            mt4.len(),
            st.len()
        );
    }

    /// The windowed band's far-class fixture: a 5 MiB unit tiled with
    /// per-copy mutations. The unit-to-unit copies sit at 5 MiB periods —
    /// beyond the row's W22 chain reach, exactly LDM's class — and the
    /// flipped byte per 4 KiB keeps every 64-byte window intact while no
    /// copy is exact. A 1 MiB re-copy of the wide-alphabet head inside
    /// the unit is a near repeat the stock W22 reach finds, so the
    /// probe's keep parse wins and the frame keeps its LDM (a shrink
    /// verdict abandons the far class).
    fn windowed_far_tiles(total: usize) -> Vec<u8> {
        const MIB: usize = 1024 * 1024;
        let unit_len = 5 * MIB;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        unit[..head_len].copy_from_slice(&pattern_head(head_len));
        let head_copy = unit[..head_len].to_vec();
        unit[MIB..MIB + head_len].copy_from_slice(&head_copy);
        let mut data = Vec::with_capacity(total);
        for copy in 0..u32::MAX {
            if data.len() >= total {
                break;
            }
            let take = unit.len().min(total - data.len());
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..take].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        data
    }

    /// The windowed capture band (window at the full W26 bar): a wide-
    /// alphabet keep-class frame larger than the window grids pinned
    /// capture jobs whose LDM history spans the whole window — the far
    /// class beyond the chain reach survives the job split at every
    /// worker count, including the mid-stream jobs whose window strips
    /// reach back past the frame prefix (start > window). 76 MiB grids
    /// eight 9.5 MiB jobs, the last starting at 66.5 MiB.
    #[test]
    fn mt_windowed_ldm_capture_is_worker_independent() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let data = windowed_far_tiles(76 * MIB);
        let st = compress_slice_mt(
            &data,
            Level::Balanced,
            true,
            1,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mt4 = compress_slice_mt(
            &data,
            Level::Balanced,
            true,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let mt8 = compress_slice_mt(
            &data,
            Level::Balanced,
            true,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        // Roundtrip through both decoders.
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder
            .decode_all(&mt8, &mut out)
            .unwrap_or_else(|e| panic!("windowed decode: {e}"));
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(mt8.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data);
        // The pinned grid keeps the bytes worker-independent, and repeated
        // runs are identical by construction.
        if mt4 != mt8 {
            let at = mt4.iter().zip(mt8.iter()).position(|(a, b)| a != b);
            panic!(
                "mt4 {} mt8 {} st {} first-diff {at:?}",
                mt4.len(),
                mt8.len(),
                st.len()
            );
        }
        assert_eq!(
            mt4,
            compress_slice_mt(
                &data,
                Level::Balanced,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto
            )
        );
        assert!(
            mt4.len() <= st.len() + st.len() / 50,
            "the far class must survive the job split: mt {} vs st {}",
            mt4.len(),
            st.len()
        );
    }

    /// The mid-stream windowed adopters — jobs starting past the window,
    /// so their LDM window base sits above the build's first publish —
    /// must read their snapshot off the publish lattice, never off which
    /// publish the claim race found: worker counts and repeat runs read
    /// one size (R120 closed a ±1 KB run-to-run wobble here). 148 MiB
    /// grids ten 16 MiB jobs over the W26 window: med sits at 48 MiB and
    /// jobs 8-9 start at 128/144 MiB with window bases 64/80 MiB, past
    /// the first publish — the racy shape.
    #[test]
    fn mt_windowed_midstream_adoption_is_timing_free() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let data = windowed_far_tiles(148 * MIB);
        let enc = |threads| {
            compress_slice_mt(
                &data,
                Level::Balanced,
                true,
                threads,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        // Sixteen workers claim every job up front (the all-first-publish
        // wave); eight and four spread the mid-stream adopters across the
        // build's progress (the claim-race waves). The lattice pin reads
        // one size over all of them and over repeat runs.
        let mt16 = enc(16);
        assert_eq!(mt16, enc(16), "repeat w16 run diverged");
        assert_eq!(mt16, enc(8), "w16 vs w8 diverged");
        assert_eq!(mt16, enc(4), "w16 vs w4 diverged");
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder
            .decode_all(&mt16, &mut out)
            .unwrap_or_else(|e| panic!("midstream decode: {e}"));
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// Inputs below the engagement threshold must fall back to the
    /// single-thread path byte-for-byte.
    #[test]
    fn small_inputs_fall_back_identically() {
        let data = textish(64 * 1024);
        let mt = compress_slice_mt(
            &data,
            Level::Fastest,
            true,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let st = crate::encoding::compress_slice_to_vec(&data, Level::Fastest);
        assert_eq!(mt, st);
    }

    /// The tree rows (`BtLazy`, `Opt`) never read the ramp gate: arming one
    /// of their jobs would silently run the experiment unconstrained, so
    /// `arm_ramp` refuses. Arming the gate directly needs no env override —
    /// the strategy check is unconditional and the test stays race-free
    /// against the process-global ramp override other lib tests use.
    #[test]
    fn ramp_arm_refuses_tree_rows() {
        for level in [Level::Best, Level::Opt] {
            let mut state = take_slice_state(
                level,
                crate::InputShape::default(),
                ReachChoice::Keep,
                LdmArming::Frame,
            );
            let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                state.matcher.arm_ramp(1 << 20, 1 << 20);
            }));
            let payload = match attempt {
                Ok(()) => panic!("{level:?}: arming must refuse, not arm"),
                Err(payload) => payload,
            };
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or_default();
            assert!(
                message.contains("deep-offset ramp"),
                "{level:?}: unexpected panic message: {message}"
            );
        }
    }

    /// The scan rows (here: the Balanced chain row) still arm, so the guard
    /// cannot widen past the tree rows.
    #[test]
    fn ramp_arm_still_arms_chain_rows() {
        let mut state = take_slice_state(
            Level::Balanced,
            crate::InputShape::default(),
            ReachChoice::Keep,
            LdmArming::Frame,
        );
        state.matcher.arm_ramp(1 << 20, 1 << 20);
    }

    /// The dictionary fixture for the multithreaded tests: the checked-in
    /// formatted dictionary, with a source whose opening span (job zero's
    /// own range at the worker counts under test) repeats the dictionary
    /// content so the dictionary actually carries matches there.
    fn dict_mt_fixture() -> Option<(Vec<u8>, Vec<u8>)> {
        let raw = std::fs::read("./dict_tests/dictionary").ok()?;
        let content = crate::encoding::dictionary::EncDictionary::parse(&raw)
            .ok()?
            .content;
        let mut data = content.clone();
        data.extend_from_slice(&content);
        // The rest stays text-shaped (real entropy work in the jobs after
        // the first, which never see the dictionary).
        data.extend(textish((2 << 20) + 100 * 1024 - data.len()));
        Some((raw, data))
    }

    /// Dictionary frames on the mt path: job zero seeds from the
    /// dictionary (match history, entropy tables, repcodes — the same
    /// `reset_with_dictionary` machinery the ST entries run), later jobs
    /// keep the stock strip model, and the assembled frame roundtrips
    /// through our decoder and libzstd with the same dictionary.
    #[test]
    fn dict_bulk_mt_roundtrips_and_interops() {
        let Some((raw, data)) = dict_mt_fixture() else {
            return;
        };
        let dict =
            alloc::sync::Arc::new(crate::encoding::dictionary::EncDictionary::parse(&raw).unwrap());
        let dec_opts = || crate::DecoderOptions::new().dictionary(&raw);
        for level in [Level::Fastest, Level::Fast, Level::Balanced, Level::Best] {
            for workers in [2u32, 4, 8] {
                let frame = compress_slice_mt(
                    &data,
                    level,
                    true,
                    workers,
                    None,
                    Some(data.len() as u64),
                    Some(&dict),
                    crate::LdmMode::Auto,
                );
                // ours, both decode entries
                let back = crate::bulk::decompress_with(&frame, 0, &dec_opts()).unwrap();
                assert_eq!(back, data, "{level:?} w{workers}");
                // libzstd with the same dictionary
                let mut zd = zstd::bulk::Decompressor::with_dictionary(&raw).unwrap();
                let out = zd.decompress(&frame, data.len()).unwrap();
                assert_eq!(out, data, "{level:?} w{workers} libzstd");
                // the header declares the dictionary's id: a decoder
                // without it refuses the frame (the dictID check)
                assert!(
                    crate::bulk::decompress_with(&frame, 0, &crate::DecoderOptions::new()).is_err()
                );
            }
        }
    }

    /// libzstd's own mt dictionary frames must decode through our decoder
    /// (the interop direction the CLI's `-D -T` route rides).
    #[test]
    fn libzstd_mt_dict_frames_decode() {
        use std::io::Write as _;

        let Some((raw, data)) = dict_mt_fixture() else {
            return;
        };
        let mut enc = zstd::stream::write::Encoder::with_dictionary(Vec::new(), 3, &raw).unwrap();
        enc.multithread(4).unwrap();
        for piece in data.chunks(300 * 1024) {
            enc.write_all(piece).unwrap();
        }
        let zframe = enc.finish().unwrap();
        let back = crate::bulk::decompress_with(
            &zframe,
            0,
            &crate::DecoderOptions::new().dictionary(&raw),
        )
        .unwrap();
        assert_eq!(back, data);
    }

    /// Dictionary state cannot reach a later plain frame's bytes: the
    /// dictionary job's owned-window state lives in its own kit pool
    /// (only `run_dict_job_zero` takes from it, through the full
    /// `reset_with_dictionary`), and the plain jobs' direct-driver pool
    /// is a different population — a dict frame between two plain mt
    /// frames must not move the second one's bytes.
    #[test]
    fn dict_mt_leaves_plain_mt_bytes_untouched() {
        let mut src = pattern_head(3 << 20);
        let tail = pattern_head(1 << 20);
        for (i, b) in tail.iter().enumerate() {
            src[(2 << 20) + i] = *b;
        }
        let plain = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let Some((raw, data)) = dict_mt_fixture() else {
            return;
        };
        let dict =
            alloc::sync::Arc::new(crate::encoding::dictionary::EncDictionary::parse(&raw).unwrap());
        let _between = compress_slice_mt(
            &data,
            Level::Balanced,
            false,
            8,
            None,
            None,
            Some(&dict),
            crate::LdmMode::Auto,
        );
        let after = compress_slice_mt(
            &src,
            Level::Balanced,
            false,
            8,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert_eq!(plain, after);
    }

    /// Job zero's dictionary seeding must pay: on a source whose whole
    /// dictionary-relevant span sits inside job zero, the dict frame is
    /// strictly denser than the plain mt frame over the same bytes (the
    /// jobs after the first are identical by construction).
    #[test]
    fn dict_mt_beats_plain_mt_on_dict_relevant_source() {
        let Some((raw, data)) = dict_mt_fixture() else {
            return;
        };
        let plain = compress_slice_mt(
            &data,
            Level::Balanced,
            false,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let dict =
            alloc::sync::Arc::new(crate::encoding::dictionary::EncDictionary::parse(&raw).unwrap());
        let with = compress_slice_mt(
            &data,
            Level::Balanced,
            false,
            4,
            None,
            None,
            Some(&dict),
            crate::LdmMode::Auto,
        );
        assert!(
            with.len() < plain.len(),
            "dict mt {} must beat plain mt {}",
            with.len(),
            plain.len()
        );
    }

    /// The open serial LDM feed publishes only whole 128 KiB lattice chunks
    /// until the finish fixes `frame_end`, and its wrapped-buffer slicing
    /// (a nonzero `buf_base`, keeping the feed window resident behind
    /// `published`) generates the exact sequence set of the frame-continuous
    /// reference over the same bytes.
    #[test]
    fn serial_ldm_feed_open_frame_end_and_wrapped_slicing() {
        let window: u64 = 1 << 20;
        let reach: u64 = 64 << 10;
        let unit = lcg(256 * 1024);
        let total = 3 * 1024 * 1024 + 40_000;
        let mut data = Vec::with_capacity(total);
        while data.len() < total {
            let take = unit.len().min(total - data.len());
            data.extend_from_slice(&unit[..take]);
        }
        // Frame-continuous reference: the whole prefix per chunk, no wrap.
        let mut state = crate::encoding::ldm::LdmState::new(window.ilog2(), window);
        let mut reference = Vec::new();
        let mut pos = 0usize;
        while pos < data.len() {
            let end = (pos + MAX_BLOCK_SIZE as usize).min(data.len());
            let mut chunk = Vec::new();
            state.generate(&mut chunk, &data[..end], 0, pos as u64, end as u64);
            reference.extend_from_slice(&chunk);
            pos = end;
        }
        assert!(
            !reference.is_empty(),
            "the repeated-unit fixture must generate far candidates"
        );

        // Off-lattice writes (100 KiB) with the core's wrap compaction:
        // retain the window behind the published extent and advance
        // `buf_base`, so every chunk's `win` is a subslice at `buf_base`.
        let mut feed = super::SerialLdmFeed::new_open(window, reach);
        let mut buf_base = 0u64;
        let step = 100 * 1024usize;
        let mut fed = 0usize;
        while fed < data.len() {
            let upto = (fed + step).min(data.len());
            feed.advance(&data[buf_base as usize..upto], buf_base, upto as u64);
            fed = upto;
            let retain = feed.retain_lo();
            if retain > buf_base {
                buf_base = retain;
            }
            assert!(
                buf_base <= feed.published,
                "the retained prefix can never sit past the published extent"
            );
        }
        let aligned = (data.len() as u64 / MAX_BLOCK_SIZE as u64) * MAX_BLOCK_SIZE as u64;
        assert_eq!(
            feed.published, aligned,
            "an open feed parks at the last whole lattice chunk, not a partial one"
        );
        assert_eq!(feed.frame_end(), None);
        assert_eq!(feed.frame_end, None);

        feed.set_frame_end(data.len() as u64);
        feed.set_frame_end(data.len() as u64 + 1);
        assert_eq!(feed.frame_end(), Some(data.len() as u64));
        feed.advance(&data[buf_base as usize..], buf_base, data.len() as u64);
        assert_eq!(feed.published, data.len() as u64);
        assert_eq!(
            feed.seqs, reference,
            "wrapped open feed diverges from frame-continuous generation"
        );

        // The adopted job span slices by split position, filters the
        // beyond-reach class and rebases into the frozen view coordinates.
        let start = 1_500_000u64;
        let end = 1_700_000u64;
        let view_base = start - 128 * 1024;
        let span = feed.span_for(start, end, view_base);
        let expected: Vec<_> = reference
            .iter()
            .filter(|s| s.split >= start && s.split < end && s.offset.get() as u64 > reach)
            .map(|s| crate::encoding::ldm::LdmSeq {
                split: s.split - view_base,
                offset: s.offset,
                len: s.len,
            })
            .collect();
        assert_eq!(span, expected, "open feed job span slicing");
    }
}

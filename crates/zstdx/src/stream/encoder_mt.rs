//! Multithreaded streaming frame core: the job-queue sibling of the
//! single-threaded [`super::encoder_core`] core.
//!
//! Input accumulates in one contiguous buffer — a strip of already-encoded
//! history followed by the bytes not yet encoded — and every job posts to a
//! persistent worker pool the moment its bytes are complete (a pledged
//! stream holds its final bulk-grid job for `finish` to mark last). Jobs are
//! cut on absolute job-size boundaries, so the frame bytes depend only on
//! the input and not on how it was written; a flush is the one exception,
//! re-gridding early because making data visible early is its purpose. With
//! a pledged size the job size follows the bulk formula, so a stream written
//! exactly to its pledge is byte-identical to the bulk mt output; without a
//! pledge the job size grows along the stream in equal-size epochs (see
//! [`JobGrid::Growing`]).
//!
//! Buffer recycling is the pipelining hinge: the dead prefix retires as a
//! buffer generation — the live tail copies into a spare generation and the
//! old one frees once the jobs that froze views into it have published their
//! bytes (see `MtEncoderCore::wrap_generation`) — so the pump never waits
//! out the in-flight batch, while growth, which relocates the allocation,
//! still runs only at quiescence. A pledged frame names its extent, so its
//! decided schedule reserves the whole stream ([`PLEDGED_BUF_MAX`]) and laps
//! nothing: a stream inside the ceiling runs one pass with zero recycle
//! points. An open frame keeps the [`BUF_CAP_MAX`] cap and laps, at one live
//! tail copy per lap instead of the batch's straggler lag (the open dll400
//! l9 w16 write cell moved 250 to 288 MiB/s).
//!
//! The zero-copy feed (see `stream::read::OwnedEncoder`) deletes the buffer
//! for fully-resident sources: the encoder owns the input in memory, jobs
//! borrow absolute ranges of it directly (the window strip below each
//! job's start is the source's own bytes), and `pos` jumps to the source's
//! length at the first pump. Every input read goes to the owned view
//! instead of `buf` (see `MtEncoderCore::input`), and the schedule — a
//! pure function of absolute offsets — reaches the exact job set the Read
//! pump produces at its EOF, so the frame bytes stay identical to the Read
//! encoder's over the same source and options.
//!
//! A reach-probe-eligible frame (see [`reach_probe`]: the Balanced row with
//! its stock reach) donates the probe's keep side to a pool worker at the
//! staging gate (see `post_donation`): the worker runs job zero's first
//! [`reach_probe::PROBE_SPAN`] bytes through the job machinery itself —
//! entropy feedback, LDM and the incompressibility gate included — while
//! the pump keeps filling the buffer, and only the shrink side parses
//! separately. The verdict is consumed lazily, wherever the schedule first
//! needs it (a post coming due, or a flush/finish); a shrunk frame re-grids
//! from offset zero with the shrunk strip the bulk path uses, and a kept
//! frame's job zero continues the donated state past the span (the
//! continuation skips the strip prefill — it would clear the tables the
//! donation built) while keeping the frame's own history span: the bulk
//! strip on a pledged frame, the whole-window stream strip on an open one
//! (see [`MatchGeneratorDriver::stream_overlap_for`] — the chain rows'
//! cross-job LDM carrier, deliberately wider than the bulk strip). A
//! pledge clears the probe's size gate at construction, so the head stages
//! at [`reach_probe::PROBE_SPAN`]; an open-ended stream cannot know its
//! length, so the decision waits for [`reach_probe::PROBE_MIN_FRAME`]
//! streamed bytes (a size hint of that bar or more stages early, the ST
//! entry's own eligibility — see `probe_gate`). A stream that ends or
//! flushes before the gate keeps the stock reach. A wide head stands the
//! donation down (see `stage_probe`): the storage verdict's own sample
//! resolves the frame as Keep outright, job zero parses undonated, and the
//! pre-split clamp divergence the donated span end buys is the bulk
//! stand-down's own recorded class (dll's active block splitter).
//!
//! The chain rows' whole-window strip carries beyond the frame storage's
//! search domain exactly one reader the storage itself does not: LDM's
//! far class (both the chain walk and the row twin reject beyond-reach
//! candidates on their own). A frame both far-class screens reject (see
//! [`FarClass`]) caps every job's strip at that search domain and disarms
//! job LDM — the capped bytes had no reader left. The domain is the chain
//! row's reach, or the row twin's 16 MiB when the level-9 storage verdict
//! took it (see `plain_job_balanced_store`), so a dead frame keeps the
//! reach of the storage its jobs parse.
//!
//! A pledged fast-row stream (Fast/Dfast with LDM, the R23 port of the
//! R21/R22 bulk capture) rides the same capture the bulk path runs (see
//! [`FastCapture`]): the mid-size band stages the far screen's head
//! sample like the probe stages its span, the full band stages one block
//! for the capture's collision screen, and an engaged frame re-grids
//! onto the pinned capture lattice with the whole far window as its
//! strip — byte-identical to the bulk mt frame at every worker count,
//! the no-build [`FastCapture::Engaged`] schedule splitting jobs at the
//! median boundary exactly as the bulk planner's `PrefixPlan::SelfFill`
//! does. An open-ended stream arms the same way (R24): no length exists
//! to band-check, so the far screen's verdict over the staged sample is
//! the evidence — the ST core's own rule — and the engaged frame re-grids
//! onto a pinned capture lattice (see [`JobGrid::Capture`]) keyed on
//! absolute offsets and the worker-count split threshold, so the armed
//! bytes stay deterministic across write chunkings and run-to-run at a
//! fixed worker count. A stream that ends or flushes inside the staging
//! span keeps the stock fast-row schedule.
//!
//! The frame's explicit LDM switch (see [`crate::LdmMode`], the R58
//! stream-side port of the R57 bulk dispatch) rides every state the core
//! runs — each posted job, the probe's donated span, the dictionary seed
//! job and the finish tail's shared-prefix build. `Auto` reads as the
//! pre-switch hardcoded Auto, so the stock stream bytes pin exactly.
//! `Disable` stands the stream captures down — the fast-row capture
//! staging, the dictionary mid-size engagement, the finish tail's shared
//! prefix fill and the far-class screens (the frame starts far-dead: the
//! strip's only beyond-reach reader is LDM, off in every job, so the
//! reach cap follows the frame storage's search domain and the screens
//! never run) — with every job parsing `params.ldm = false`. `Enable`
//! keeps the window half (the 27 raise rides the shape from the options)
//! and forces the far source on per job; the fast-row screen capture
//! stands down under it exactly as the bulk dispatch's does, while the
//! chain rows' mid-size capture keeps its own stock bars and the
//! far-class screens keep running (their verdicts are content-pure). Sanctioned divergences from
//! the bulk modes: an open-ended stream has no length to band-check, so `Enable`
//! declares the unclamped raised window before any content exists (the
//! ST unpledged entry's own shape), and the unpledged stream keeps its
//! pre-existing divergence on the full-window band (the pledged frames
//! below port it; the open-ended ones keep the stock grid).

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::{
    slice,
    sync::atomic::{AtomicU64, Ordering},
};
use std::{
    any::Any,
    collections::VecDeque,
    sync::{Condvar, Mutex},
    time::Duration,
};

#[cfg(debug_assertions)]
use super::encoder_core::vec_poison;
use super::{
    encoder_core::{StreamChecksum, write_pending_output},
    mt_pool::{
        WorkerSlot, WorkerSlotState, assign_lease, leave_lease, pool_thread, return_pooled_state,
        take_parked_slot, take_pooled_state, wait_leave,
    },
};
use crate::{
    EncoderOptions, Level,
    blocks::block::BlockType,
    common::{MAX_BLOCK_SIZE, monitor::Monitor},
    encoding::{
        block_enc::JobOut,
        block_header::BlockHeader,
        checksum::{BlockChecksum as _, FrameHasher},
        far_screen,
        frame_compressor::{
            CompressState, JobSpf, compress_job_blocks_inner, reset_slice_state_mode,
        },
        frame_header::FrameHeader,
        ldm::{LdmSeq, LdmSplitCache},
        match_generator::{
            BALANCED_ROW_REACH, BALANCED_STORE_HEAD_SPAN, BT_DOMAIN_DENSE_SPAN, BalancedStore,
            BtDomain, LDM_FULL_WINDOW, LDM_MIDSIZE_WINDOW, LdmArming, LdmPrefixSnapshot,
            MatchGeneratorDriver, OptStripFill, PoisonSlot, SHARED_PREFILL_STRIDE, SPF_MIN_PREFIX,
            SPF_SEG, SharedGatePrefix, SharedRowStripGate, SharedStripEntry, SharedStripPublish,
            bt_domain_class, bt_domain_class_frame, bt_domain_needs_body, bt_domain_sparse_wide,
            far_repeat_dominant, fast_row_screen_pending, ldm_head_parses,
            publish_row_strip_snapshot, publish_row_strip_snapshot_move,
        },
        mt::{
            CAPTURE_JOB_CAP, CaptureBand, MIN_JOB_SIZE, SerialLdmFeed, btlazy_job_size,
            capture_band, capture_job_size, deep_ldm_band, donate_keep_span, fast_capture_schedule,
            head_predicts_keep, job_size_for, job_size_for_level, job_size_for_level_pin,
            opt_ldm_feed_band, opt_pinned_job_size, plain_job_balanced_store, prepare_job_state,
            put_shared_row_spare, run_job_with, take_shared_row_spare, windowed_plan_constants,
        },
        reach_probe::{self, ProbeFeedback, ReachChoice},
    },
};

/// Job boundary schedule. Every variant cuts jobs on absolute stream
/// offsets alone, so without a flush the frame bytes never depend on how
/// the input was written.
impl JobGrid {
    fn is_fixed(&self) -> bool {
        matches!(self, JobGrid::Fixed(_))
    }
}

enum JobGrid {
    /// Pledged stream: one fixed job size from the shared bulk formula over
    /// the pledge, so an exactly-pledged stream is byte-identical to the
    /// bulk mt output.
    Fixed(usize),
    /// Unpledged stream: jobs quantize into epochs of `burst_jobs` equal
    /// jobs, each epoch doubling the job size (floored at the bulk formula's
    /// floor, capped at the buffer-scale ceiling — see
    /// `MtEncoderCore::growing_job_cap`). Equal sizes keep a burst's barrier
    /// utilization at ~1 (a growing-per-job schedule puts a burst's largest
    /// and smallest job a growth-factor^burst_jobs apart, so the barrier
    /// idled half the workers), the epoch grid still converges toward the
    /// bulk job density on long streams, and the schedule stays a pure
    /// function of absolute offset — jobs post exactly on grid boundaries,
    /// so the queue never straddles an epoch.
    Growing,
    /// An engaged open-length fast-row capture (see [`FastCapture`]): the
    /// growing grid's length-free replacement, a pinned lattice of
    /// absolute-offset boundaries (see [`Self::capture_boundary`]). The
    /// early boundaries split the hot dll-class spans inside the 8 MiB
    /// band and the `[52, 68)` MiB job when the worker count reaches
    /// [`OPEN_CAPTURE_SPLIT_WORKERS`]; past [`CAPTURE_GRID_BASE`] the
    /// lattice runs the bulk capture cap ([`CAPTURE_JOB_CAP`]) grid. Set
    /// mid-stream at the engagement, with `job_start == 0` still (the
    /// staging gate held every post), so the lattice tiles the whole
    /// frame from offset zero. Every schedule input is an absolute offset
    /// or the worker-count split threshold — never the buffered extent
    /// or the write cadence — so the armed bytes are deterministic at a
    /// fixed worker count. The bulk capture lattice it mirrors
    /// (`capture_job_size`) is `len/8` clamped to the same cap: a stream
    /// of length L runs its tail grid at the density a pledged twin
    /// within 2x of L would pin.
    Capture,
}

/// The open capture lattice's boundaries below the 16 MiB grid: the
/// staging span, the next band boundary, the refined boundary splitting
/// the hot `[12, 20)` MiB span, the rest of the 8 MiB band and the grid
/// base. The refined boundary sits three blocks past 14 MiB, block
/// aligned for the shared gate probe's block-grid gap scan. The early
/// offsets are measured schedule trades pinned by the open capture
/// cells: the armed dll frames gain from splitting the two hot spans
/// while the byte deltas stay at or under the stock lattice's.
const CAPTURE_OPEN_BOUNDS: [u64; 6] = [
    4 * 1024 * 1024,
    8 * 1024 * 1024,
    14 * 1024 * 1024 + 3 * MAX_BLOCK_SIZE as u64,
    20 * 1024 * 1024,
    28 * 1024 * 1024,
    36 * 1024 * 1024,
];

/// First boundary of the open capture lattice's 16 MiB grid.
const CAPTURE_GRID_BASE: u64 = 36 * 1024 * 1024;

/// The open capture lattice's worker-keyed split offset: the first
/// 16 MiB grid job `[52, 68)` is cut here when `workers` reaches
/// [`OPEN_CAPTURE_SPLIT_WORKERS`]. The worker threshold keeps the
/// 4-worker schedule without this split, where the extra job lengthens
/// the prefix walk chain without shortening the makespan.
const CAPTURE_SPLIT_OFFSET: u64 = 60 * 1024 * 1024;

/// Minimum worker count for the `[52, 68)` capture split (see
/// [`CAPTURE_SPLIT_OFFSET`]).
const OPEN_CAPTURE_SPLIT_WORKERS: u32 = 8;

/// The frame's far-class screen verdict (see `MtEncoderCore::far_class`):
/// whether the chain rows' whole-window cross-job strip carries a paying
/// LDM far class at all. The storage's walk rejects beyond-reach
/// candidates, so the strip past the frame storage's search domain has
/// exactly one reader — LDM; a frame both screens reject (the head
/// engagement screen and the far-repeat veto, see `resolve_far_class`)
/// never pays that reader, and it caps every job's strip at the search
/// domain with job LDM disarmed.
/// Byte-exact against the uncapped strip except for the storage's own
/// reach: the candidates the cap drops were beyond that reach (never
/// emittable), LDM candidates never won (a far twin always trailed a
/// within-reach twin the storage's walk found first), and the strip's
/// seed scan resolves nearest-first (a far-dead span's repeats sit far
/// closer than the reach).
enum FarClass {
    /// No strip-defining site has run yet.
    Pending,
    /// The frame shows a paying far class (or the row screens no cap at
    /// all): strips keep the whole window.
    Alive,
    /// The frame runs no strip-riding far class: both screens rejected
    /// it, or an explicit `Disable` started the frame far-dead without
    /// running them. Strips cap at `strip_reach`, the frame storage's
    /// search domain, and job LDM disarms for the frame.
    Dead { strip_reach: usize },
}

impl FarClass {
    /// Whether the frame runs no strip-riding far class.
    fn dead(&self) -> bool {
        matches!(self, Self::Dead { .. })
    }
}

/// The deep tree rows' (btlazy2, levels 13-15) windowed-LDM schedule state
/// (see `mt::deep_ldm_band` and [`MtEncoderCore::resolve_deep_ldm`]).
enum DeepLdm {
    /// The resolution has not run yet: a pledged frame waits for its
    /// first post, an open frame for the staging span (see
    /// [`DEEP_LDM_STAGE_SPAN`]).
    Pending,
    /// The frame engaged: every job takes the snapshot-less windowed
    /// prefill over the row's clamped window.
    Engaged,
    /// A non-class frame, a cancelled staging, or a resolution site that
    /// could not read the head: the stock per-job strip model stands.
    Off,
}

/// The opt family's serial-LDM feed schedule state (see
/// `mt::opt_ldm_feed_band` and [`MtEncoderCore::resolve_opt_feed`]): the
/// pledged fixed-grid arm resolves at the first post, and the open growing
/// arm stages the frame head to the grid's strip plus one byte so the
/// multi-job bar is known and the verdict lands before any post.
enum OptFeed {
    /// The resolution has not run yet: the first post resolves it.
    Pending,
    /// The frame engaged: this thread runs the frame-continuous feed and
    /// every job consumes its published far-candidate span.
    Engaged,
    /// A non-class frame, a single-job pledge, a dictionary frame or a
    /// pledge past the buffer cap: the per-job strip model stands.
    Off,
}

/// The frame's plain-lattice balanced store verdict (see
/// `mt::plain_job_balanced_store` and
/// [`MtEncoderCore::frame_bal_head`]): resolved once from the frame head
/// and final for every job of the frame.
enum FrameBalStore {
    /// No job has prepared yet: the verdict resolves at the first one.
    Pending,
    /// The stock hash chain: the reset default, and the verdict of every
    /// frame outside the substitution's class.
    Chain,
    /// The row twin: the head sample every job resolves it from (the
    /// attempts band derives from the same sample, see
    /// `MatchGeneratorDriver::consider_balanced_store`).
    Row(Arc<[u8]>),
}

impl FrameBalStore {
    /// The head sample a job resolves the verdict from: `None` keeps the
    /// chain the job reset restored.
    fn head(&self) -> Option<Arc<[u8]>> {
        match self {
            Self::Row(head) => Some(head.clone()),
            Self::Pending | Self::Chain => None,
        }
    }
}

/// The unpledged deep band's staging span: the smallest byte count whose
/// source clamp reaches the mid-size bar — `adjust_params` clamps the row
/// window at ceil(log2(n)), so 2^24+1 is the first length that clamps to
/// 2^25 — making the staged evidence exactly "a stream that would arm if
/// pledged at its own length". Every shorter stream keeps the growing
/// grid's stock bytes.
const DEEP_LDM_STAGE_SPAN: u64 = LDM_MIDSIZE_WINDOW as u64 / 2 + 1;

/// Whether the open stream's deep-band staging is armed (the production
/// default); tests stand it down to hold the stock growing-grid bytes as
/// their reference (see `set_stream_deep_band_for_tests`).
static UNPLEDGED_DEEP_BAND: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(true);

/// Test-only unpledged deep-band switch: stands the open stream's staging
/// down (and back on) so a test can hold the stock growing-grid bytes as
/// its reference. The pledged arm and the bulk path never read it.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn set_stream_deep_band_for_tests(enabled: bool) {
    UNPLEDGED_DEEP_BAND.store(enabled, Ordering::Relaxed);
}

/// The fast rows' far-class capture engagement (see the module docs and
/// `encoding::mt`'s `PrefixPlan::SelfFill` — the bulk model this ports):
/// a pledged Fast/Dfast row with LDM and a stock window below the far
/// domain, staging the evidence the arming keys on before anything
/// posts, then re-gridded onto the pinned capture lattice. Mutually
/// exclusive with the reach probe by row (the probe is the Balanced
/// chain row's machinery) and with the chain rows' capture (their window
/// derives from the row's own parameters, see
/// [`MtEncoderCore::engage_midsize_capture`]).
enum FastCapture {
    /// Not a fast-row capture class: chain rows, rows without LDM or
    /// with a stock window already at the far domain.
    Stock,
    /// Mid-size band staging: the first [`far_screen::SCREEN_SPAN`] bytes
    /// stage before any post, and the far screen's verdict over that
    /// sample arms the capture (the R20 staging, the ST core's twin). A
    /// pledged frame (`open == false`) keys the verdict to the declared
    /// length's band; an open-ended stream (`open == true`) has no length
    /// to band-check — the verdict alone is the evidence, the ST
    /// unpledged entry's own rule — and the full band's geometry arming
    /// never exists without a length.
    Screen { open: bool },
    /// Pledged at or beyond [`LDM_FULL_WINDOW`]: geometry arms the
    /// window with no screen, but the capture grid's own collision
    /// screen (`ldm_head_parses` over the first block) still gates —
    /// the first [`MAX_BLOCK_SIZE`] bytes stage before any post.
    Head,
    /// Engaged: the SelfFill schedule's median boundary. Jobs starting
    /// above it take their prefix fill from the open capture's shared
    /// prefix walk (see [`LdmPrefixWalk`]); jobs at or below it keep the
    /// stock strip fill — the same split the bulk planner makes, so a
    /// source inside the window keeps its bulk bytes. The open-length
    /// engagement carries `med == 0`: below the window bar the arms are
    /// byte-identical (the windowed cold fill's own contract; a fast
    /// row's dense coverage beyond the scan domain is unreachable), so
    /// the shared walk serves every nonzero job.
    Engaged { med: u64 },
}

impl FastCapture {
    /// The staging span the verdict still needs, if any: bytes stage
    /// (and posts hold) until the frame holds it whole.
    fn stage_span(&self) -> Option<usize> {
        match self {
            Self::Stock | Self::Engaged { .. } => None,
            Self::Screen { .. } => Some(far_screen::SCREEN_SPAN),
            Self::Head => Some(MAX_BLOCK_SIZE as usize),
        }
    }
}

/// The reach probe's donated keep side (see `post_donation`): job zero's
/// parsed span as a continuation-ready state plus its encoded blocks. The
/// verdict is taken at `resolve_probe`; a Shrink discards both — job zero
/// parses undonated, from a pooled state like any other job.
struct Donation {
    state: alloc::boxed::Box<CompressState<MatchGeneratorDriver>>,
    prefix: Vec<u8>,
}

/// The keep-side task's parked result (the verdict needs the shrink side's
/// cost too — see `JobKind::DonateShrink`).
struct KeepOutcome {
    keep_bits: f64,
    /// The arming the donated state carries (see `post_donation`): the
    /// pairing assert in `resolve_probe` checks the capture flip against it.
    arming: LdmArming,
    donation: Donation,
}

/// Whether the finish tail's shared prefix fill engages (see
/// `MtEncoderCore::build_spf`). Its serial LDM fill plus the publish's
/// table mappings price above the nested per-job fills it deletes, so it
/// stands down; the wall A/B, the per-term decomposition and the reopening
/// condition are in `docs/src/dev/negative/mt-stream.md`.
const SPF_BUILD_ENGAGED: bool = false;

/// Dev override of [`SPF_BUILD_ENGAGED`] (`ZSTDX_SPF_BUILD=0|1`), parsed
/// once: the stand-down's wall A/B runs both arms from one binary.
fn spf_build_engaged() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("ZSTDX_SPF_BUILD").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => SPF_BUILD_ENGAGED,
    })
}

/// The finish tail's shared prefix fill (see `MtEncoderCore::build_spf`):
/// the serial build's LDM snapshots, published at LDM batch-freeze
/// boundaries as the fill crosses each prefix job's start. One state fills
/// the whole prefix chain `[0, s_max)`'s LDM half once — every tail job
/// then runs its own stock table half over its strip, adopts the newest
/// published snapshot at or below its own start and fills only the short
/// LDM remainder, instead of each stock-filling its own nested
/// whole-prefix strip. The chain and row storage twins fill their tables
/// position-purely over the strip, which the jobs do themselves: only the
/// LDM ingest is shared. Which freeze point a job adopts is pure
/// scheduling: an adoption plus remainder at any freeze point is
/// bit-identical to the stock fill of the same span (the r8 exactness
/// contract), so the published set never reaches the bytes.
struct SpfPlan {
    /// Snapshots in publication (= fill) order: `(freeze point, LDM
    /// state)`. Strictly ascending in the freeze point.
    snapshots: Vec<(u64, Arc<LdmPrefixSnapshot>)>,
    /// Largest job start whose strip is the whole prefix `[0, start)`: the
    /// overlap at plan build. A job starting beyond it carries a
    /// mid-stream strip `[start - overlap, start)` whose stock fill starts
    /// above zero — adoption there diverges (see negative/mt-stream) — it
    /// keeps the stock path.
    prefix_end: u64,
}

impl SpfPlan {
    /// The snapshot the tail job starting at `start` (strip `[0, start)`
    /// when a prefix) adopts instead of filling its whole strip: the
    /// newest published at or below `start`, if one exists.
    fn pick(&self, start: u64) -> Option<Arc<LdmPrefixSnapshot>> {
        if start > self.prefix_end {
            return None;
        }
        let n = self.snapshots.partition_point(|(upto, _)| *upto <= start);
        (n > 0).then(|| self.snapshots[n - 1].1.clone())
    }
}

/// The job's share of a frame-level prefix-fill schedule, as the posting
/// core hands it to the worker: the finish tail's whole-strip snapshot in
/// the frame's storage form (see [`SpfPlan`]), the fast rows' engaged
/// capture (see [`FastCapture::Engaged`]) whose above-median jobs adopt
/// the shared prefix walk — the bulk planner's `PrefixPlan::SelfFill`
/// split, ported verbatim — or the opt rows' published feed span.
enum JobSpfStream {
    None,
    Whole(Arc<LdmPrefixSnapshot>),
    /// [`JobSpf::Windowed`] with no snapshot: `windowed_ldm_prefill`
    /// fills `[start - window, start)` from zero.
    Windowed,
    /// The open fast capture's shared prefix walk (see [`LdmPrefixWalk`]):
    /// the worker advances the walk to its start and adopts the LDM fill
    /// in place before running its own chain prefill. `ticket` is the
    /// job's post-order index, so walk steps run in absolute stream order
    /// whatever the worker claim timing.
    FastPrefix(Arc<SharedPrefixWalk>, u64),
    /// [`JobSpf::Windowed`] with the windowed capture band's pinned
    /// publish (see [`LdmChain`]): the first snapshot covering the job's
    /// window base, adopted at post time so the worker never waits.
    WindowedSnap(Arc<LdmPrefixSnapshot>),
    /// The serial LDM feed's published span for this job (the opt rows'
    /// far class, see [`MtEncoderCore::resolve_opt_feed`]): computed on
    /// the posting thread at post time, so the worker consumes it
    /// without waiting. `window` is the feed's row window (the gate
    /// replay's span and the job's adopted match window).
    Feed(Arc<Vec<LdmSeq>>, u64),
    /// The open row-twin finish tail's shared row-strip adoption (see
    /// [`StreamRowBuild`]): the worker waits for the prefix snapshot ending
    /// at its own start, runs the stock gate replay and seed scan over its
    /// reach strip, and adopts the snapshot's row tables in place.
    RowShared(Arc<StreamRowGate>),
}

/// One frame's shared row-strip gate: the publication monitor the caller
/// builds snapshots into and the poison slot an adopting worker polls while
/// it waits for its prefix.
struct StreamRowGate {
    share: Monitor<SharedStripPublish>,
    poison: PoisonSlot,
}

impl StreamRowGate {
    /// Wake every adopter to the stock-fill fallback.
    fn abort(&self) {
        let mut g = self.share.lock();
        if !g.aborted {
            g.aborted = true;
            drop(g);
            self.share.notify_all();
        }
    }
}

/// The open growing finish tail's shared row-strip build: one builder state
/// fills the frame prefix in job-boundary segments on the calling thread
/// between finish drain slices, publishing a prefix snapshot at each adopter
/// job's start while the workers parse. The drain advances segments only
/// after an adopter demands a table touch (an all-gated frame builds
/// nothing).
struct StreamRowBuild {
    gate: Arc<StreamRowGate>,
    starts: Vec<u64>,
    next: usize,
    filled: u64,
    builder: Option<alloc::boxed::Box<CompressState<MatchGeneratorDriver>>>,
}

impl Clone for JobSpfStream {
    fn clone(&self) -> Self {
        match self {
            Self::None => Self::None,
            Self::Whole(snap) => Self::Whole(snap.clone()),
            Self::Windowed => Self::Windowed,
            Self::FastPrefix(walk, ticket) => Self::FastPrefix(walk.clone(), *ticket),
            Self::WindowedSnap(snap) => Self::WindowedSnap(snap.clone()),
            Self::Feed(seqs, window) => Self::Feed(seqs.clone(), *window),
            Self::RowShared(gate) => Self::RowShared(gate.clone()),
        }
    }
}

/// The pledged chain-row capture's engagement (see
/// [`MtEncoderCore::engage_midsize_capture`]): the canonical capture
/// predicate (`mt::capture_band` — the same classes the bulk dispatch
/// runs, so the paths cannot drift) filtered to the two chain-row bands
/// the stream core ports, plus the declared length the engagement needs
/// (the pledge keys the fixed grid the capture re-grids). Shared verbatim
/// by the capture flip and the donation's arming (see `post_donation`) —
/// the capture's jobs and a donated job zero must arm alike, and both
/// sites read the same decision off the same head bytes (nothing posts
/// or wraps before the verdict resolves, so the buffer's head is still
/// the frame's). Both bands re-grid the same way (pinned
/// `capture_job_size`, window-wide overlap, [`LdmArming::JobPrefix`]);
/// the mid-size band runs whole-prefix strips with no build (every job's
/// window strip is a frame prefix), while the full-window band runs the
/// bulk windowed model — chain tables over the reach tail, LDM through
/// the stream-side publisher's snapshot chain (see [`LdmChain``]). The
/// fast rows never reach here (`capture_band` resolves their window only
/// via `fast_window`, which this call never carries): their both-bands
/// capture is [`FastCapture`], which ports the R22 no-build schedule.
/// The engagement deliberately stops at the window decision: the bulk
/// grid's prefix-tail gate (`prefix_last_job` inside `capture_grid`)
/// stays a grid concern — the pledged re-grid below pins
/// `capture_job_size` directly, and the one-job W25 edge where the two
/// disagree keeps the pre-existing pledged-vs-bulk divergence (recorded
/// above), not a new one.
fn chain_capture_band(
    level: Level,
    shape: crate::InputShape,
    head: &[u8],
    ldm_mode: crate::LdmMode,
) -> Option<CaptureBand> {
    shape.len?;
    match capture_band(level, shape, ReachChoice::Keep, head, None, ldm_mode)? {
        band @ (CaptureBand::MidSize { .. } | CaptureBand::Windowed { .. }) => Some(band),
        _ => None,
    }
}

/// The windowed capture band's stream-side publisher (the bulk
/// `build_ldm_prefix_chain` restructured onto the pump): the posting
/// thread — the one thread that already sees every byte before any job
/// can — advances one LDM fill over the frame prefix and publishes an
/// [`LdmPrefixSnapshot`] at every cadence crossing, walking the bulk
/// build's own segment lattice (`ldm_fill_segment` from each freeze,
/// `soft = upto + SPF_SEG`, the scan extent `stop + SPF_SEG` clamped at
/// the source), so the publish list is the bulk build's own and the
/// frame bytes match the bulk path's at every worker count. A segment
/// whose buffered data runs short of the next freeze parks without
/// consuming anything: one staged scan finds the freeze and stages the
/// segment's split positions (`ldm_seek_freeze`), and only a scan that
/// finds one commits them (`ldm_insert_splits`), so the fill state
/// always sits at a freeze point across parks, the park's re-attempt
/// cost is bounded by waiting for the buffer to grow past the scanned
/// span, and a segment costs one pass over its bytes rather than the
/// probe-plus-fill pair's two. Jobs adopt at post time (see
/// [`MtEncoderCore::chain_snapshot`]) behind a post gate that holds them
/// until their covering publish exists, so no worker ever waits on the
/// pump and every pick is a fixed element of the deterministic publish
/// list.
struct LdmChain {
    /// The publisher's fill state, pooled like the spf build's and held
    /// for the frame's lifetime (the bulk build's own
    /// `take_slice_state` + reset + `prefill_window(&[], 0)` start).
    state: alloc::boxed::Box<CompressState<MatchGeneratorDriver>>,
    /// The plan constants (the bulk `WindowPlan`): the first publish
    /// target, the fill's end (the last adopter's start) and the publish
    /// cadence.
    med: u64,
    stop: u64,
    cadence: u64,
    /// Published snapshots, ascending in `upto` — the deterministic list
    /// every adopter's pick reads (bulk's `wait_ldm_snapshot`).
    publishes: Vec<Arc<LdmPrefixSnapshot>>,
    /// The fill's resume point: the last freeze the walk banked.
    upto: u64,
    /// The next publish target (the first is `med`, the bulk build's own).
    next_pub: u64,
    /// The walk finished: `upto` reached `stop`, or no freeze lies before
    /// the bulk build's own scan extent — the terminal `None` both walks
    /// read, whose adopters take the done fallback below.
    done: bool,
    /// The parked probe's `(input extent, scanned span)`: a parked walk
    /// re-attempts only once the buffer grew by the span it already
    /// scanned, bounding the parked class's probe rescan work.
    parked: Option<(u64, u64)>,
    /// The segment's split positions, staged by `ldm_seek_freeze` for the
    /// insert run: reused across segments, so the walk's scan and its
    /// inserts cost one pass over the bytes instead of two.
    staged: Vec<u64>,
}

/// The fast rows' open capture prefix walk (see [`FastCapture`] and
/// [`JobSpfStream::FastPrefix`]): one pooled LDM fill advanced in posted
/// job order, whose state each job copies in place across the gap from
/// the previous ticket's start. The fill stays continuous from frame
/// zero, so every adoption sees the same state whatever the worker count
/// or claim timing. A flush's inline tail skips the walk; a later posted
/// job adopts when the walk's resume point lies inside its window, and
/// cold-fills when a skipped tail left the resume point below that base.
struct LdmPrefixWalk {
    /// The fill state, pooled for the frame's lifetime (the bulk build's
    /// `take_slice_state` + reset + `prefill_window(&[], 0)` start).
    state: alloc::boxed::Box<CompressState<MatchGeneratorDriver>>,
    /// The fill's resume point: the last adopted ticket's start.
    upto: u64,
    /// The next posted walk job's ticket.
    next_ticket: u64,
    /// The accumulated gate-probe state over the frame prefix the walk's
    /// tickets have covered so far (see [`SharedGatePrefix`]).
    gate: SharedGatePrefix,
    /// Prefix end `gate` covers, or `u64::MAX` once a ticket fell back to
    /// the stock window replay (a partial prefix cannot serve a later job).
    gate_upto: u64,
}

/// [`LdmPrefixWalk`] published to the frame's workers: the mutex guards
/// the fill and ticket order, and `ready` wakes the ticket now at the
/// head.
struct SharedPrefixWalk {
    inner: Mutex<LdmPrefixWalk>,
    ready: Condvar,
    /// Scan lanes for each fill: the walk runs beside the parsing workers,
    /// so it sizes its split from their idle cores.
    fill_lanes: usize,
    /// Posted ticket starts in ticket order: the gate scan needs each
    /// ticket's gap start before taking the walk lock, so it runs beside
    /// the earlier tickets' work instead of on the ticket chain.
    ticket_starts: Mutex<Vec<u64>>,
    /// Serializes the gate gap scans: the scans sit inside the tickets'
    /// walk waits, so one at a time keeps their memory traffic off the
    /// pump's read path without delaying a ticket's walk turn.
    scan_gate: Mutex<()>,
}

impl SharedPrefixWalk {
    fn record_ticket_start(&self, start: u64) {
        self.ticket_starts.lock().unwrap().push(start);
    }

    /// The previous ticket's start for this ticket's gate gap, when the
    /// ticket list still matches the job's start (a flush's inline tail
    /// never takes a ticket, so its bytes fold into the next gap).
    fn previous_ticket_start(&self, ticket: u64, start: u64) -> Option<u64> {
        let starts = self.ticket_starts.lock().unwrap();
        let cur = *starts.get(ticket as usize)?;
        if cur != start {
            return None;
        }
        Some(if ticket == 0 {
            0
        } else {
            *starts.get(ticket as usize - 1)?
        })
    }
}

/// One posted job: the frozen source view (see the recycling rules in
/// [`MtEncoderCore`]'s docs — the backing bytes cannot move before this job
/// completes) plus its payload.
struct Job {
    level: Level,
    /// The frame's reach probe decision (see [`reach_probe`]), shared by
    /// every job so the frame's jobs and its header agree.
    choice: ReachChoice,
    /// The frame's resolved btlazy domain class (see
    /// [`MtEncoderCore::bt_domain`]), shared by every job so no job
    /// resolves it from its strip window; the donation tasks carry the
    /// default.
    bt_domain: BtDomain,
    /// The opt rows' strip tree-fill bound (see [`OptStripFill`]), shared
    /// by every job for the same reason; the donation tests carry the
    /// default.
    opt_fill: OptStripFill,
    shape: crate::InputShape,
    /// The frame's explicit LDM switch (see [`crate::LdmMode`]), shared by
    /// every job so the frame's parse states agree: `Auto` keeps the job
    /// model's own arming exactly, `Disable` parses with the LDM split
    /// pass off (the captures stood down before any post), `Enable`
    /// forces the far source on at the window the options raised.
    ldm_mode: crate::LdmMode,
    /// The frame's dictionary, carried by the frame's first job alone:
    /// that job seeds from it (see `encoding::mt::run_dict_job_zero`),
    /// every later job keeps the stock strip model. `None` on every
    /// non-dictionary frame and every job after the first.
    dict: Option<Arc<crate::encoding::dictionary::EncDictionary>>,
    /// The frame's plain-lattice balanced store verdict (see
    /// [`MtEncoderCore::frame_bal_head`]): the head sample every job
    /// resolves the row twin from, `None` while the frame keeps the chain.
    /// The donation tasks carry `None` (they parse the head span on the
    /// frame's own storage, see `stage_probe`).
    bal_head: Option<Arc<[u8]>>,
    /// The donation tasks' owned copy of the frame's first
    /// [`reach_probe::PROBE_SPAN`] bytes, shared between the two: owned,
    /// not borrowed, so neither holds a buffer view — donations do not
    /// count in `n_incomplete` and never gate buffer recycling.
    head: Option<Arc<[u8]>>,
    kind: JobKind,
}

enum JobKind {
    /// Encode `[first, src.end)` of the frozen source view as the job's
    /// own blocks.
    Encode {
        /// The frozen source view (see the recycling rules in
        /// [`MtEncoderCore`]'s docs — the backing bytes cannot move before
        /// this job completes).
        src: FrozenSrc,
        /// Index of the job's strip start inside `src` (the view head
        /// carries the strip prefill).
        first: usize,
        last_frame_block: bool,
        overlap: usize,
        /// The job's LDM arming context: `JobPrefix` on the pledged
        /// mid-size capture (see `MtEncoderCore::resolve_probe`),
        /// `FarDead` when the frame's far-class screen rejected the far
        /// class (see `FarClass`), `Job` everywhere else.
        ldm: LdmArming,
        /// The frame's shared LDM split cache for an armed stock strip
        /// prefill (see [`LdmSplitCache`]): carried by jobs whose window the
        /// frame-level cache serves, `None` on every other arm.
        #[cfg(feature = "std")]
        ldm_splits: Option<Arc<LdmSplitCache>>,
        /// The job's share of a frame-level prefix-fill schedule (see
        /// [`JobSpfStream`]): the finish tail's snapshot, or the fast
        /// rows' engaged capture cold-fill flag.
        spf: Mutex<JobSpfStream>,
        /// The probe's donated keep side when this job is the frame's
        /// first: the continuation resumes the donated state at the span
        /// (skipping the strip prefill — it would clear the very tables
        /// the donation built) and emits the encoded prefix verbatim.
        donation: Mutex<Option<Donation>>,
        /// The absolute position of `src`'s index 0 (the strip base):
        /// `first` and every range the worker derives from it are
        /// view-relative, while the windowed band's adopted snapshots
        /// are absolute — the windowed adoption shifts by this (see
        /// `windowed_ldm_prefill`).
        view_base: u64,
        out: Mutex<EncodedSeg>,
        /// Set (Release) once `out` holds the job's bytes: the assembling
        /// side polls this instead of taking the mutex per tick.
        done: core::sync::atomic::AtomicBool,
    },
    /// The probe's keep side over the frame's first
    /// [`reach_probe::PROBE_SPAN`] bytes (see `donate_keep_span`) — job
    /// zero's own blocks, parsed and encoded on a pool worker while the
    /// pump keeps filling the buffer. `arming` is the arming the kept
    /// frame's job zero would run with (the mid-size capture's when the
    /// capture engages, see `post_donation`).
    DonateKeep {
        arming: LdmArming,
        outcome: Mutex<Option<KeepOutcome>>,
        done: core::sync::atomic::AtomicBool,
    },
    /// The probe's shrink side: the throwaway W12 measurement parse on a
    /// second worker (see `parse_cost_with`) — the verdict's other input,
    /// run concurrently with the keep side so neither serializes behind
    /// the other (together they are a full keep-side parse plus a
    /// shrink-side parse, more serial time than the frame's tail can hide
    /// on one worker).
    DonateShrink {
        outcome: Mutex<Option<f64>>,
        done: core::sync::atomic::AtomicBool,
    },
}

impl Job {
    /// Mark this job completed without running it (the poison abort path):
    /// encode slots fill empty so the ordered assembly runs to completion
    /// before the panic resumes; a donation simply never lands an outcome.
    fn abort(&self) {
        match &self.kind {
            JobKind::Encode { out, done, .. } => {
                let mut slot = out.lock().unwrap();
                slot.seg = Some(OutSeg::Owned(Vec::new()));
                done.store(true, Ordering::Release);
            },
            JobKind::DonateKeep { done, .. } | JobKind::DonateShrink { done, .. } => {
                done.store(true, Ordering::Release);
            },
        }
    }

    /// Whether the job has published its result (bytes or measurement).
    fn is_done(&self) -> bool {
        match &self.kind {
            JobKind::Encode { done, .. }
            | JobKind::DonateKeep { done, .. }
            | JobKind::DonateShrink { done, .. } => done.load(Ordering::Acquire),
        }
    }
}

// SAFETY: the pointer is dereferenced only while the posting thread keeps the
// backing allocation alive and the reader's bytes frozen: a wrap retires the
// generation behind its readers instead of moving it (see
// `MtEncoderCore::wrap_generation`), a realloc waits quiescence, and the
// wrap-time release drops only the pages outside every unfinished view's span
// (`frozen_coverage`), so the bytes below `end` stay as posted until the job
// completes.
unsafe impl Send for FrozenSrc {}
// SAFETY: same contract as `Send` — the view's bytes are frozen for the
// job's lifetime and never mutated through a shared reference.
unsafe impl Sync for FrozenSrc {}

/// One in-order delivery segment: bytes already in place, or a job output
/// whose raw payloads stay in the input buffer until delivery (or until a
/// buffer recycle materializes them).
enum OutSeg {
    Owned(Vec<u8>),
    Deferred(JobOut),
}

impl OutSeg {
    fn len(&self) -> usize {
        match self {
            Self::Owned(v) => v.len(),
            Self::Deferred(j) => j.emitted(),
        }
    }

    /// Whether any byte still lives in the input buffer.
    fn is_deferred(&self) -> bool {
        matches!(self, Self::Deferred(j) if j.deferred() > 0)
    }

    #[cfg(debug_assertions)]
    fn inline_wall(&self) -> &Vec<u8> {
        match self {
            Self::Owned(v) => v,
            Self::Deferred(j) => j.inline(),
        }
    }

    #[cfg(debug_assertions)]
    fn arm_wall(&mut self) {
        match self {
            Self::Owned(v) => vec_poison::fill(v),
            Self::Deferred(j) => vec_poison::fill(j.inline_mut()),
        }
    }

    /// Copy virtual bytes `[from, to)` into `dst`.
    fn copy_range(&self, from: usize, to: usize, dst: &mut [u8], src: &[u8], src_base: u64) {
        match self {
            Self::Owned(v) => dst.copy_from_slice(&v[from..to]),
            Self::Deferred(j) => j.copy_range(from, to, dst, src, src_base),
        }
    }

    /// Materialize the whole segment, resolving raw runs from `src`.
    fn into_owned(self, src: &[u8], src_base: u64) -> Vec<u8> {
        match self {
            Self::Owned(v) => v,
            Self::Deferred(j) => j.into_owned(src, src_base),
        }
    }

    /// Write the segment's bytes from `*cur` to `end`, advancing `*cur` by
    /// the bytes actually accepted.
    fn write_range(
        &self,
        cur: &mut usize,
        end: usize,
        src: &[u8],
        src_base: u64,
        w: &mut impl crate::io::Write,
    ) -> Result<(), crate::io::Error> {
        match self {
            Self::Owned(v) => write_pending_output(v, cur, w),
            Self::Deferred(j) => {
                let mut res = Ok(());
                j.for_each_piece(*cur, end, src, src_base, &mut |start, piece| {
                    if res.is_err() {
                        return;
                    }
                    let mut off = *cur - start;
                    res = write_pending_output(piece, &mut off, &mut *w);
                    *cur = start + off;
                });
                res
            },
        }
    }
}

/// One encode job's published segment plus the wrap's materialization
/// request. A wrap that drops part of the job's source view either
/// materializes an already published segment itself (while the old buffer is
/// still in place) or sets `materialize`, which makes the worker copy its
/// deferred payloads out of its own view before publishing.
#[derive(Default)]
struct EncodedSeg {
    seg: Option<OutSeg>,
    materialize: bool,
}

/// Frozen job source handed to the worker pool: one span of the accumulate
/// buffer's initialized extent.
struct FrozenSrc {
    ptr: *const u8,
    /// The view's end in bytes from `ptr`; the worker slices exactly
    /// `[ptr, ptr + end)`.
    end: usize,
}

impl FrozenSrc {
    /// Freezes the buffer's `[off, off + end)` span as a job source.
    ///
    /// Debug mode pins the span inside the buffer's live extent: a view
    /// reaching past it (or a wrapped offset underflowing into a huge
    /// `off`) is the recorded view-bug class (see `hardening.md`) — stale
    /// or uninitialized bytes reaching an encoder.
    fn freeze(buf: &[u8], off: usize, end: usize) -> Self {
        debug_assert!(off + end <= buf.len());
        Self {
            // SAFETY: the live-extent assert bounds `off` inside the buffer.
            ptr: unsafe { buf.as_ptr().add(off) },
            end,
        }
    }
}

/// One retired accumulate-buffer generation: the allocation a wrap's
/// generation swap superseded (see [`MtEncoderCore::wrap_generation`]).
/// Jobs that froze views into it before the swap still read those bytes, so
/// it frees once every reader has published its bytes; `readers` is the
/// pending queue at the swap, which holds every job that can reach the old
/// generation and no job that cannot.
struct RetiredBuf {
    buf: Vec<u8>,
    /// The generation's ever-initialized extent at retirement (the buffer
    /// pool's length convention).
    init_len: usize,
    readers: Vec<Weak<Job>>,
}

/// The zero-copy feed's resident source: the whole in-memory input an
/// owned-source encoder hands the core (see `stream::read::OwnedEncoder`).
/// The bytes live in the enclosing encoder's `OwnedSource`, whose field
/// drops after the core — the core's `Drop` joins every worker lease — so
/// the view stays valid for the core's lifetime and for every job view
/// frozen out of it, the same stability contract `FrozenSrc` runs under.
/// Unlike the accumulate buffer, these bytes can never move or relocate:
/// no wrap and no growth ever touch them.
#[derive(Clone, Copy)]
pub(super) struct OwnedView {
    ptr: *const u8,
    len: usize,
}

impl OwnedView {
    /// The view over the resident source slice the enclosing encoder owns.
    pub(super) fn new(src: &[u8]) -> Self {
        Self {
            ptr: src.as_ptr(),
            len: src.len(),
        }
    }
}

/// The core's live input bytes ([buf_base, pos) in absolute stream offsets)
/// with that base: the heap accumulate buffer under the Read/write feeds, the
/// stable owned source (base 0) under the zero-copy feed.
fn input_parts<'a>(buf: &'a [u8], owned: Option<&OwnedView>, buf_base: u64) -> (&'a [u8], u64) {
    match owned {
        // SAFETY: the enclosing encoder owns the source for the core's
        // lifetime (see `OwnedView`).
        Some(view) => (unsafe { slice::from_raw_parts(view.ptr, view.len) }, 0),
        None => (buf, buf_base),
    }
}

// SAFETY: the pointed bytes are owned by the enclosing encoder and stable
// for the core's lifetime (see the type docs); job views frozen out of
// them ride `FrozenSrc`'s own contract.
unsafe impl Send for OwnedView {}
// SAFETY: same contract; no mutation ever goes through the view.
unsafe impl Sync for OwnedView {}

// Reusable accumulate buffers: a fresh encoder mapping its multi-megabyte
// buffer pays the whole first-touch fault+zero cost again, which on a
// THP=madvise machine with fragmented physical memory falls back to 4 KiB
// pages (~1.5-2 us each — thousands of faults per stream, measured as the
// interleaved-bench bimodality's mechanism). Retaining one buffer per
// thread caps that cost at the first stream. Size-capped so a one-off huge
// stream does not pin memory forever.
std::thread_local! {
    static BUF_POOL: core::cell::RefCell<Vec<Vec<u8>>> =
        const { core::cell::RefCell::new(Vec::new()) };
}
// Largest buffer retained per thread: the single-pass reserve's own ceiling,
// because a pledged stream reserves its declared extent (see
// `reserve_decided`) and dropping the returned buffer would re-fault the
// whole first-touch cost every following stream — exactly the bimodality
// this pool exists to remove. Buffers only reach the ceiling on threads that
// ran a stream of that extent, so the parked set stays bounded by what was
// live anyway (depth 2).
const BUF_POOL_KEEP_MAX: usize = PLEDGED_BUF_MAX;
// Buffers retained per thread (a second one covers size-mismatched pairs).
const BUF_POOL_DEPTH: usize = 2;

// Upper bound on one pump step's fresh bytes: a direct read's pull
// (`pump_direct`), or the growth a full-buffer `write` step asks
// `make_space` for. Bounds how long a single step can defer job posting
// past a completed epoch (a grown buffer's whole spare — or a huge write
// slice reserved in one go — would defer it by the step's own memcpy span,
// the write one with no memory cap at all).
#[cfg(feature = "std")]
const PUMP_STEP_MAX: usize = 1024 * 1024;

// Upper bound on an open accumulate buffer's growth; past it the dead-prefix
// wrap alone recycles space. The old burst model reserved epoch-scale
// windows of the same magnitude.
const BUF_CAP_MAX: usize = 256 * 1024 * 1024;

/// The physical accumulate-buffer ceiling for an open stream that fits one
/// pass here. The Growing grid's job cap stays [`BUF_CAP_MAX`]-derived, so
/// only buffer placement moves.
const HINTED_BUF_MAX: usize = 512 * 1024 * 1024;

/// An open stream whose overlap is at least 32 MiB and whose hint names a
/// 256-512 MiB solid block: one physical buffer covers the stream instead
/// of wrapping at [`BUF_CAP_MAX`].
fn hinted_single_pass_cap(overlap: usize, hint: Option<u64>) -> Option<usize> {
    let hint = hint?;
    (overlap >= 32 * 1024 * 1024 && hint > BUF_CAP_MAX as u64 && hint <= HINTED_BUF_MAX as u64)
        .then_some(HINTED_BUF_MAX)
}

// The pledged schedule's single-pass reserve ceiling. A wrap's compaction may
// only move the live tail once every posted job has completed (incomplete
// jobs hold resolved pointers into the buffer), so a stream that laps the cap
// before its last post parks the pump behind the in-flight batch's slowest
// job — dll400 l9 w16 pays 603 ms of one wait inside a 1654 ms wall, the
// batch's whole straggler lag, because the plan's 385 MiB lattice cannot fit
// the open cap. A pledge names the extent, so the decided schedule reserves
// the whole stream instead and recycles zero times; past this ceiling the
// stock wrap stands.
const PLEDGED_BUF_MAX: usize = 1024 * 1024 * 1024;

/// Lookahead for the spf build's snapshot publication (see `build_spf`):
/// a freeze publishes when a tail job's start lies this close ahead, so
/// the segment that may jump past the start has already banked a snapshot
/// at or below it. Bounded by the freeze overshoot a sparse batch can add
/// past the segment's soft bound; a missed publication only lengthens
/// that job's remainder fill, never the bytes.
const SPF_PUBLISH_LOOK: u64 = 2 * 1024 * 1024;

/// The finish tail's re-slice depth: each worker's slice is cut into this
/// many jobs while the finer slice stays [`TAIL_SPLIT_COVER`] strips wide.
const TAIL_SPLIT: u64 = 4;

/// The finer tail slice's floor in per-job fixed cost units. The job's
/// prefill is O(strip), so a slice several strips wide amortizes the split,
/// while at the strip's own scale the split multiplies the fill work
/// instead (the l9 field cell reads 47 percent slower split four ways).
const TAIL_SPLIT_COVER: u64 = 2;

/// The accumulate buffer's initial reserve for a schedule: a full round of
/// in-flight jobs plus the `extra` strip/slack, capped at [`BUF_CAP_MAX`].
/// The reserve is a scheduling scale, not a need — a huge pledge's grid
/// (job size at the `MAX_JOB_SIZE` ceiling, a full round scaling with the
/// worker count) would otherwise reserve workers x job_size up front and
/// hold the first that-much input resident for the whole stream. The pump
/// grows into the live need through `make_space` instead, whose wrap
/// recycles at the same grid lines the unpledged path already runs at.
fn initial_reserve(workers: u32, initial_job: usize, extra: usize) -> usize {
    // u64 arithmetic: on 32-bit the usize sum could wrap before the cap.
    let reserve = (workers as u64).max(2) * initial_job as u64 + extra as u64 + 64 * 1024;
    reserve.min(BUF_CAP_MAX as u64) as usize
}

/// The first growing epoch's end for an overlap/burst schedule, a pure
/// function of the shape (see `growing_job_cap`/`growing_epoch`). The open
/// grid pins stage their head sample before any post fires only when this
/// reaches `far_screen::SCREEN_SPAN`.
fn growing_first_epoch_end(overlap: usize, burst_jobs: usize) -> u64 {
    let burst = burst_jobs.max(2);
    let cap = (BUF_CAP_MAX.saturating_sub(overlap) / burst).max(MIN_JOB_SIZE);
    let size = MIN_JOB_SIZE.max(overlap).min(cap) as u64;
    burst as u64 * size
}

// Take the pooled accumulate buffer, or a fresh one, with room for `want`
// bytes (a larger pooled buffer is kept as-is — its spare capacity only
// helps the growth reserve). Among the buffers with room, the warmest wins
// (the longest ever-initialized extent): the pages are the cost the pool
// exists to amortize, and a parked generation that never carried a stream
// must not displace one that did. The returned length is that
// ever-initialized extent: a returned buffer carries it as its Vec length,
// so the direct pump can hand out spare bytes without re-zeroing them.
fn take_pooled_buf(want: usize) -> (Vec<u8>, usize) {
    BUF_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        let best = pool
            .iter()
            .enumerate()
            .filter(|(_, b)| b.capacity() >= want)
            .max_by_key(|(_, b)| b.len())
            .map(|(i, _)| i)
            .or_else(|| pool.iter().rposition(|_| true));
        match best {
            Some(i) => {
                let mut buf = pool.swap_remove(i);
                let init_len = buf.len().min(buf.capacity());
                buf.clear();
                (buf, init_len)
            },
            None => (Vec::new(), 0),
        }
    })
}

fn return_pooled_buf(buf: Vec<u8>) {
    if buf.capacity() == 0 || buf.capacity() > BUF_POOL_KEEP_MAX {
        return;
    }
    BUF_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if pool.len() < BUF_POOL_DEPTH {
            pool.push(buf);
        }
    });
}

/// Test-support half of the buffer pool: drop this thread's retained
/// accumulate buffers so a finished heavy test pins nothing past its lease
/// (see `tests::mem_gate`).
#[cfg(test)]
pub(crate) fn release_retained_buf_for_tests() {
    BUF_POOL.with(|pool| pool.borrow_mut().clear());
}

struct QueueInner {
    shutdown: bool,
    /// Unclaimed posted jobs, in post order (workers claim from the front,
    /// so the oldest job always starts first).
    queue: VecDeque<Arc<Job>>,
    poison: Option<alloc::boxed::Box<dyn Any + Send>>,
}

/// State shared between the encoder and its pool threads.
pub(super) struct QueueShared {
    inner: Mutex<QueueInner>,
    /// Workers wait for posted jobs; the encoder waits for completions.
    wake: Condvar,
    progressed: Condvar,
    /// Fast-path mirror of `inner.poison` (the hot write path polls it
    /// without taking the queue lock). Publish order (see
    /// [`QueueShared::publish_poison`]): a set flag always has the payload
    /// already stored behind it.
    poisoned: core::sync::atomic::AtomicBool,
    /// Posted jobs not yet completed — the wrap/grow guard and the drain
    /// waits key on it reaching zero.
    n_incomplete: AtomicU64,
    /// Monotonic count of completed jobs — the drain waits' progress tick.
    completed: AtomicU64,
}

impl QueueShared {
    /// Publish a worker panic. The order is load-bearing:
    ///
    /// 1. the payload lands under the queue lock,
    /// 2. then the `poisoned` flag flips,
    /// 3. then the panicking worker's own job is aborted (filled empty, so the ordered assembly can
    ///    run to completion before the panic is resumed).
    ///
    /// A reader of the flag must therefore always find the payload behind
    /// it, and an aborted (assemblable) job is never observable ahead of
    /// the flag: with the flag stored first (the original order), the
    /// posting thread could read flag set with `inner.poison` still empty,
    /// surface nothing, drain the aborted job like any completion and ship
    /// a frame missing its bytes — the payload stranded in the worker.
    fn publish_poison(&self, job: &Job, payload: alloc::boxed::Box<dyn Any + Send>) {
        self.inner.lock().unwrap().poison = Some(payload);
        self.poisoned.store(true, Ordering::Release);
        job.abort();
    }
}

/// Serve one leased queue: claim the oldest posted job, encode it through
/// a worker-local state (reused across jobs — the pooled matcher tables
/// are the expensive part), publish the bytes, and count the completion.
/// Returns whether this thread must retire (its own job panicked); the
/// worker-local state stays with the thread for its next lease (every job
/// clears what it reads, so provenance cannot reach the bytes).
pub(super) fn serve_queue(
    shared: &QueueShared,
    state: &mut Option<alloc::boxed::Box<CompressState<MatchGeneratorDriver>>>,
) -> bool {
    loop {
        let job = {
            let mut inner = shared.inner.lock().unwrap();
            loop {
                if inner.poison.is_some() {
                    // The encoder is unwinding; in-flight jobs run out, but
                    // no new claims (the caller clears the queue itself).
                    // This thread is healthy — it may lease again.
                    return false;
                }
                if let Some(job) = inner.queue.pop_front() {
                    break job;
                }
                if inner.shutdown {
                    // The lease ends here: this worker's jobs all completed
                    // (the encoder drops only after every lease left), so
                    // the state is quiescent and stays for the next lease.
                    return false;
                }
                inner = shared.wake.wait(inner).unwrap();
            }
        };
        let mut poisoned = false;
        #[cfg(feature = "job_trace")]
        let tl_first = if timeline::probe_on() {
            match &job.kind {
                JobKind::Encode { src, first, .. } => {
                    timeline::tl!("TL CLAIM {}..{} at {}", first, src.end, timeline::rel_us());
                    Some((*first, src.end))
                },
                _ => None,
            }
        } else {
            None
        };
        // SAFETY: the posting thread keeps the backing bytes stable for
        // this job's whole lifetime (see FrozenSrc).
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_claimed_job(&job, state);
        }));
        #[cfg(feature = "job_trace")]
        if let Some((first, len)) = tl_first {
            timeline::tl!("TL DONE {}..{} at {}", first, len, timeline::rel_us());
        }
        match attempt {
            Ok(()) => {
                mark_done(&job);
            },
            Err(payload) => {
                // The state may be mid-compress garbage: drop it rather
                // than reuse. The panic publishes (payload, flag, abort —
                // see `publish_poison`) and the slot is filled with an
                // empty block so the ordered assembly can run to
                // completion before the panic is resumed.
                *state = None;
                poisoned = true;
                shared.publish_poison(&job, payload);
            },
        }
        if matches!(job.kind, JobKind::Encode { .. }) {
            // Only encode jobs hold buffer views; a donation's completion
            // is a progress tick alone (see `wait_donation`).
            shared.n_incomplete.fetch_sub(1, Ordering::Release);
        }
        shared.completed.fetch_add(1, Ordering::AcqRel);
        shared.progressed.notify_all();
        if poisoned {
            return true;
        }
    }
}

/// Encode or donate one claimed job through a worker-local (or donated)
/// state, publishing the bytes (encode) or the parked verdict (donation).
#[allow(clippy::too_many_lines)]
fn run_claimed_job(
    job: &Job,
    state: &mut Option<alloc::boxed::Box<CompressState<MatchGeneratorDriver>>>,
) {
    match &job.kind {
        JobKind::Encode {
            src: frozen,
            first,
            last_frame_block,
            overlap,
            ldm,
            ldm_splits,
            donation,
            spf,
            out,
            view_base,
            ..
        } => {
            // SAFETY: the posting thread keeps the backing bytes stable for
            // this job's whole lifetime (see FrozenSrc); the span is the
            // one `freeze` pinned inside the initialized extent.
            let src = unsafe { slice::from_raw_parts(frozen.ptr, frozen.end) };
            let spf = spf.lock().unwrap().clone();
            // The frame's storage verdict: carried only by the stock chain
            // job (see the `JobSpfStream::None` arm).
            let bal_head: &[u8] = job.bal_head.as_deref().unwrap_or(&[]);
            let view_origin = *view_base;
            // A deferred job output resolves its raw runs against the input
            // buffer's absolute offsets once it reaches the delivery queue.
            let deferred = |mut out: JobOut| -> OutSeg {
                if out.deferred() == 0 {
                    return OutSeg::Owned(out.into_owned(&[], 0));
                }
                out.set_run_origin(view_origin);
                OutSeg::Deferred(out)
            };
            #[cfg_attr(not(debug_assertions), allow(unused_mut))]
            let mut bytes: OutSeg = if let Some(dict) = &job.dict {
                // The frame's dictionary job: job zero (the only carrier —
                // see `post_job`), seeded and staged through the
                // owned-window runner; the pooled lease state stays cold.
                debug_assert_eq!(*first, 0, "a dictionary job starts the frame");
                OutSeg::Owned(crate::encoding::mt::run_dict_job_zero(
                    src,
                    *first..frozen.end,
                    *last_frame_block,
                    job.level,
                    job.shape,
                    dict,
                    *ldm,
                    job.ldm_mode,
                ))
            } else if let Some(don) = donation.lock().unwrap().take() {
                // The donated continuation: job zero's state already carries
                // its reset, strip prefill and parsed span — the
                // continuation emits from where the donation stopped. The
                // state returns to the kit pool afterwards (the worker
                // builds its own like any undonated job's would).
                #[cfg(debug_assertions)]
                vec_poison::assert(&don.prefix, "mt donation prefix");
                let mut dstate = don.state;
                let out = compress_job_blocks_inner(
                    &mut dstate,
                    src,
                    *first..frozen.end,
                    job.level,
                    *overlap,
                    *last_frame_block,
                    reach_probe::PROBE_SPAN,
                    don.prefix,
                    *overlap,
                    JobSpf::None,
                    0,
                );
                crate::encoding::mt::return_donation_state(dstate);
                OutSeg::Owned(out)
            } else {
                let state = state.get_or_insert_with(take_pooled_state);
                match spf {
                    // Adopt the shared prefix fill's LDM state: reset and
                    // gates as any job's, the stock table half over this
                    // job's own strip, then the LDM continuation from the
                    // snapshot's freeze point instead of re-running the
                    // whole prefix's ingest. The tables are the job's own,
                    // so the reset takes the frame's head sample as a
                    // stock job's does.
                    JobSpfStream::Whole(snap) => {
                        prepare_job_state(
                            state,
                            job.level,
                            job.shape,
                            job.choice,
                            *ldm,
                            *first as u64,
                            job.ldm_mode,
                            bal_head,
                            job.bt_domain,
                            job.opt_fill,
                        );
                        OutSeg::Owned(compress_job_blocks_inner(
                            state,
                            src,
                            *first..frozen.end,
                            job.level,
                            *overlap,
                            *last_frame_block,
                            *first,
                            Vec::new(),
                            *overlap,
                            JobSpf::StripLdm(snap.as_ref()),
                            0,
                        ))
                    },
                    // The windowed capture band's adopter: the pinned
                    // publish (the post gate's covering pick) continues its
                    // LDM fill from the snapshot's freeze point — the bulk
                    // `wait_ldm_snapshot` adopter's exact arm.
                    JobSpfStream::WindowedSnap(snap) => {
                        state
                            .matcher
                            .set_ldm_split_cache(ldm_splits.as_ref(), *view_base);
                        let out = run_job_with::<JobOut>(
                            state,
                            src,
                            *first..frozen.end,
                            *overlap,
                            *last_frame_block,
                            job.level,
                            job.shape,
                            job.choice,
                            *ldm,
                            JobSpf::Windowed(Some(snap.as_ref())),
                            job.ldm_mode,
                            // The capture lattices keep the stock chain jobs
                            // (see `plain_job_balanced_store`).
                            &[],
                            job.bt_domain,
                            job.opt_fill,
                            *view_base,
                        );
                        state.matcher.set_ldm_split_cache(None, 0);
                        deferred(out)
                    },
                    // The fast rows' engaged capture prefix walk: advance
                    // the shared LDM fill to this job's start and adopt it
                    // in place, or cold-fill when the walk's resume point
                    // lies below this job's window base.
                    JobSpfStream::FastPrefix(shared, ticket) => {
                        prepare_job_state(
                            state,
                            job.level,
                            job.shape,
                            job.choice,
                            *ldm,
                            *first as u64,
                            job.ldm_mode,
                            &[],
                            job.bt_domain,
                            job.opt_fill,
                        );
                        let base = *view_base;
                        let start = *first as u64 + base;
                        // The shared gate table covers whole blocks from the
                        // frame prefix: scan this ticket's gap before taking
                        // the walk lock when both ends sit on a block
                        // boundary. A sliding window's base is a block
                        // boundary too, so its gap scan keeps the prefix
                        // provenance current and the window table comes from
                        // filtering the prefix by the window base.
                        let block = state.matcher.block_size() as u64;
                        let prev_start = if start > 0 && block > 0 {
                            shared.previous_ticket_start(ticket, start).filter(|&prev| {
                                prev >= base
                                    && base.is_multiple_of(block)
                                    && prev.is_multiple_of(block)
                                    && start.is_multiple_of(block)
                            })
                        } else {
                            None
                        };
                        let shared_gap = prev_start.map(|prev| {
                            let _scan = shared.scan_gate.lock().unwrap();
                            let data = &src[(prev - base) as usize..*first];
                            state.matcher.shared_gate_scan(data)
                        });
                        let mut adopted = false;
                        let mut shared_gate = false;
                        {
                            let mut walk = shared.inner.lock().unwrap();
                            while walk.next_ticket != ticket {
                                walk = shared.ready.wait(walk).unwrap();
                            }
                            if start >= walk.upto && walk.upto >= base {
                                if start > walk.upto {
                                    let from = walk.upto;
                                    let data = &src[(from - base) as usize..*first];
                                    #[cfg(feature = "job_trace")]
                                    let trace_walk = std::time::Instant::now();
                                    if shared.fill_lanes > 1 {
                                        crate::encoding::ldm::with_prefix_fill_lanes(
                                            shared.fill_lanes,
                                            || {
                                                walk.state
                                                    .matcher
                                                    .ldm_fill_prefix(data, from, from, start);
                                            },
                                        );
                                    } else {
                                        walk.state.matcher.ldm_fill_prefix(data, from, from, start);
                                    }
                                    #[cfg(feature = "job_trace")]
                                    crate::encoding::job_trace::add_fast_prefix(trace_walk);
                                }
                                state.matcher.adopt_ldm_from(&walk.state.matcher, base);
                                adopted = true;
                                if let (Some(prev), Some(gap)) = (prev_start, shared_gap.as_ref())
                                    && walk.gate_upto == prev
                                {
                                    walk.gate.merge_at(gap, prev);
                                    walk.gate_upto = start;
                                    if base == 0 {
                                        state.matcher.windowed_ldm_adopted_shared(&walk.gate);
                                    } else {
                                        let window_gate = walk.gate.filtered(base);
                                        state.matcher.windowed_ldm_adopted_shared(&window_gate);
                                    }
                                    shared_gate = true;
                                } else {
                                    walk.gate_upto = u64::MAX;
                                }
                                walk.upto = start;
                            } else {
                                walk.gate_upto = u64::MAX;
                            }
                            walk.next_ticket += 1;
                            shared.ready.notify_all();
                        }
                        let chain_overlap = MatchGeneratorDriver::strip_for_choice(
                            job.level,
                            job.shape,
                            job.choice,
                            job.bt_domain,
                        ) as usize;
                        OutSeg::Owned(compress_job_blocks_inner(
                            state,
                            src,
                            *first..frozen.end,
                            job.level,
                            *overlap,
                            *last_frame_block,
                            *first,
                            Vec::new(),
                            chain_overlap,
                            if adopted {
                                JobSpf::WindowedAdopted(shared_gate)
                            } else {
                                JobSpf::Windowed(None)
                            },
                            0,
                        ))
                    },
                    // The open row-twin finish tail's adopter: wait for
                    // the shared prefix snapshot at this job's start, run
                    // the stock gate replay over its reach strip and adopt
                    // the row tables in place (see `JobSpf::Shared`).
                    JobSpfStream::RowShared(gate) => deferred(run_job_with::<JobOut>(
                        state,
                        src,
                        *first..frozen.end,
                        *overlap,
                        *last_frame_block,
                        job.level,
                        job.shape,
                        job.choice,
                        *ldm,
                        JobSpf::Shared(
                            SharedRowStripGate {
                                share: &gate.share,
                                poison: &gate.poison,
                            },
                            *overlap,
                        ),
                        job.ldm_mode,
                        bal_head,
                        job.bt_domain,
                        job.opt_fill,
                        0,
                    )),
                    // The fast rows' engaged capture: the SelfFill split's
                    // above-median arm, `run_job_with`'s `JobSpf::Windowed`
                    // path (chain tables over the reach tail, LDM
                    // cold-filled over the clamped window span).
                    cold @ (JobSpfStream::Windowed | JobSpfStream::None) => {
                        state
                            .matcher
                            .set_ldm_split_cache(ldm_splits.as_ref(), *view_base);
                        let out = run_job_with::<JobOut>(
                            state,
                            src,
                            *first..frozen.end,
                            *overlap,
                            *last_frame_block,
                            job.level,
                            job.shape,
                            job.choice,
                            *ldm,
                            match cold {
                                JobSpfStream::Windowed => JobSpf::Windowed(None),
                                _ => JobSpf::None,
                            },
                            job.ldm_mode,
                            // The SelfFill arm keeps the stock chain (the
                            // R120 flip's own branch); the stock job resolves
                            // the frame's storage verdict.
                            match cold {
                                JobSpfStream::Windowed => &[],
                                _ => bal_head,
                            },
                            job.bt_domain,
                            job.opt_fill,
                            0,
                        );
                        state.matcher.set_ldm_split_cache(None, 0);
                        deferred(out)
                    },
                    // The serial feed's job (the opt rows' far class): the
                    // posted span replaces the driver's own LDM, the
                    // window arg is the adopted row window.
                    JobSpfStream::Feed(seqs, window) => deferred(run_job_with::<JobOut>(
                        state,
                        src,
                        *first..frozen.end,
                        *overlap,
                        *last_frame_block,
                        job.level,
                        job.shape,
                        job.choice,
                        *ldm,
                        JobSpf::Feed(seqs.as_slice(), window),
                        job.ldm_mode,
                        &[],
                        job.bt_domain,
                        job.opt_fill,
                        0,
                    )),
                }
            };
            let mut slot = out.lock().unwrap();
            if slot.materialize
                && let OutSeg::Deferred(deferred) = bytes
            {
                bytes = OutSeg::Owned(deferred.into_owned(src, view_origin));
            }
            // Arm the job-bytes wall: the assembly checkpoint (the next
            // post's `assemble_ready`, possibly on another thread) asserts
            // it, catching any touch of the encoded span's slack across the
            // post/complete handoff.
            #[cfg(debug_assertions)]
            bytes.arm_wall();
            slot.seg = Some(bytes);
        },
        JobKind::DonateKeep {
            arming, outcome, ..
        } => {
            let head = job.head.as_deref().expect("a donation carries the head");
            // The kit pool (see `mt`'s DONATION_KIT docs): ephemeral pool
            // workers carry no warm tables, so the donation's state
            // round-trips a process-global pool instead.
            let mut st = crate::encoding::mt::take_donation_state();
            #[cfg_attr(not(debug_assertions), allow(unused_mut))]
            let (keep_bits, mut prefix) =
                donate_keep_span(&mut st, head, job.level, job.shape, *arming, job.ldm_mode);
            // Same wall as the job bytes: the continuation job that adopts
            // this donation asserts the prefix's slack at its consumption.
            #[cfg(debug_assertions)]
            vec_poison::fill(&mut prefix);
            *outcome.lock().unwrap() = Some(KeepOutcome {
                keep_bits,
                arming: *arming,
                donation: Donation { state: st, prefix },
            });
        },
        JobKind::DonateShrink { outcome, .. } => {
            let head = job.head.as_deref().expect("a donation carries the head");
            let mut probe = crate::encoding::mt::take_donation_probe();
            let shrink = reach_probe::parse_cost_with(
                &mut probe,
                head,
                job.level,
                job.shape,
                ReachChoice::Shrink,
                ProbeFeedback::Approx,
                // Runs concurrently with the keep donation, so the cap is
                // unknown here; waiting for it would serialize the pair.
                None,
            );
            crate::encoding::mt::return_donation_probe(probe);
            *outcome.lock().unwrap() = Some(shrink);
        },
    }
}

/// A per-process job schedule timeline, `job_trace` builds only: set
/// `ZSTDX_TRACE_TIMELINE` to print one stderr line per post, claim,
/// completion and finish boundary with microseconds since the first
/// encoder's construction. The claim lines print the job's view-relative
/// `(first, len)` pair, not absolute offsets.
#[cfg(feature = "job_trace")]
mod timeline {
    use std::{sync::OnceLock, time::Instant};
    pub static ORIGIN: OnceLock<Instant> = OnceLock::new();
    pub static ON: OnceLock<bool> = OnceLock::new();
    pub fn probe_on() -> bool {
        *ON.get_or_init(|| std::env::var("ZSTDX_TRACE_TIMELINE").is_ok())
    }
    pub fn mark() {
        probe_on();
        ORIGIN.get_or_init(Instant::now);
    }
    pub fn rel_us() -> u128 {
        ORIGIN.get().map_or(0, |t| t.elapsed().as_micros())
    }
    macro_rules! tl {
        ($($arg:tt)*) => {
            if timeline::ON.get().is_some_and(|&b| b) {
                std::eprintln!($($arg)*);
            }
        };
    }
    pub(crate) use tl;
}

/// Publish a successfully run job's result (Release-paired with
/// [`Job::is_done`]).
fn mark_done(job: &Job) {
    match &job.kind {
        JobKind::Encode { done, .. }
        | JobKind::DonateKeep { done, .. }
        | JobKind::DonateShrink { done, .. } => {
            done.store(true, Ordering::Release);
        },
    }
}

/// Why a drain-side wait returned. The `Poisoned` arm is the load-bearing
/// distinction: under a published poison the workers stop claiming, so a
/// queued unclaimed job holds `n_incomplete` above zero forever and the
/// quiescence-gated drain branches never fire — the caller must route it
/// through `surface_poison` (the only site that aborts the queue) or its
/// loop spins on the instant poison return.
enum WaitOutcome {
    /// A completion tick, quiescence or shutdown: the caller's own
    /// predicate is due a re-evaluation.
    Ticked,
    /// A worker published a panic payload behind `inner.poison`.
    Poisoned,
}

// Independent per-stream flags (checksum, pending probe, emitted header,
// finished) that clear at different points, not one state machine.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct MtEncoderCore {
    level: Level,
    checksum: bool,
    workers: u32,
    /// The frame's explicit LDM switch (see [`crate::LdmMode`]), threaded
    /// into every job, donation and shared-prefix build the frame runs.
    /// `Auto` reads as the pre-switch hardcoded Auto (the stream bytes
    /// pin); `Disable` stands the stream captures down — the far screens
    /// (the frame starts far-dead: the strip's only beyond-reach reader is
    /// LDM, off in every job), the fast-row capture staging, the
    /// dictionary mid-size engagement and the finish tail's shared prefix
    /// fill — while every job parses with `params.ldm = false`;
    /// `Enable` keeps the window half (the 27 raise already rides the
    /// shape) and forces the far source on per job, the fast-row screen
    /// capture standing down under it exactly as the bulk dispatch's does
    /// (its grid cannot honor the strip the raised window widens), the
    /// chain rows' mid-size capture keeping its own stock bars.
    ldm_mode: crate::LdmMode,
    /// Absolute job schedule: job boundaries derive from absolute stream
    /// offsets alone (see [`JobGrid`]), so the frame bytes never depend on
    /// how the input is written. A flush re-grids by advancing job_start
    /// to the current end.
    job_start: u64,
    grid: JobGrid,
    /// History strip each job borrows (and fully indexes) as match window:
    /// the bulk strip on a pledged frame (the constructor's derivation,
    /// widened back to the row window by the capture-class engagements),
    /// the level's whole window on an open-ended one (see
    /// `MatchGeneratorDriver::stream_overlap_for`).
    overlap: usize,
    /// The open Growing grid's job-geometry strip: the constructor overlap
    /// (or the resolved domain strip), kept apart from `overlap`'s history
    /// window so a mid-stream window widening cannot re-cut the epochs.
    grid_overlap: usize,
    /// The jobs' LDM arming context: flipped to [`LdmArming::JobPrefix`]
    /// when a pledged keep-class frame's verdict re-grids it onto the bulk
    /// mid-size capture (see [`Self::resolve_probe`]), or to
    /// [`LdmArming::FarDead`] when the far-class screen (see
    /// [`Self::far_class`]) rejects the far class.
    job_ldm: LdmArming,
    /// The frame's far-class screen (see [`FarClass`]): resolved once, at
    /// the first strip-defining site after the probe machinery settles,
    /// over fixed input spans (see [`Self::resolve_far_class`]) — a pure
    /// function of the input, never of the write cadence.
    far_class: FarClass,
    /// The deep tree rows' windowed-LDM engagement (see `mt::deep_ldm_band`):
    /// resolved once at the first post (see [`Self::resolve_deep_ldm`]) on
    /// a pledged fixed-grid frame, widening `overlap` to the row's clamped
    /// window and flipping every job onto the snapshot-less windowed
    /// prefill — the bulk schedule for the same frame, keeping the
    /// pledged-equals-bulk contract on the class.
    deep_ldm: DeepLdm,
    /// The opt family's serial-LDM feed engagement (see
    /// `mt::opt_ldm_feed_band`): resolved once at the first post (see
    /// [`Self::resolve_opt_feed`]) on a pledged fixed-grid frame,
    /// widening `overlap` to the row window — the bulk schedule's own
    /// widened adoption — and handing each job its published
    /// far-candidate span, keeping the pledged-equals-bulk contract on
    /// the class.
    opt_feed: OptFeed,
    /// The engaged frame's feed state, advanced on this thread (the
    /// posting thread is the pump, the bulk feed's scope thread
    /// restructured as an incremental pass over the buffered bytes).
    feed: Option<SerialLdmFeed>,
    /// The windowed capture band's publisher (see [`LdmChain`]): the
    /// chain rows' full-window band's shared LDM build, advanced on this
    /// thread ahead of the posts it gates.
    ldm_chain: Option<LdmChain>,
    /// The fast rows' open capture prefix walk (see [`LdmPrefixWalk`]):
    /// shared by this frame's above-median jobs, each advancing and
    /// adopting it on its worker under its post-order ticket.
    fast_prefix: Option<Arc<SharedPrefixWalk>>,
    /// Next ticket handed to a posted fast-prefix job.
    fast_prefix_ticket: u64,
    /// The fast rows' far-class capture (see [`FastCapture`]): the
    /// pledged fast row's staging state, then its engaged schedule.
    fast_capture: FastCapture,
    /// The open row-twin finish tail's shared row-strip build (see
    /// [`StreamRowBuild`]): present from the tail's posts until the frame
    /// closes, advanced by the finish drain.
    shared_row: Option<StreamRowBuild>,
    /// Jobs buffered before a burst fires: at least one full round of
    /// workers, amortizing the thread spawn.
    burst_jobs: usize,
    /// Whether the reach probe's decision (see [`reach_probe`]) is still
    /// pending: no job posts until the head is staged and decided.
    probe_pending: bool,
    /// Whether a pledged dictionary frame's mid-size capture engagement
    /// (see [`Self::settle_dict_capture`]) is still pending: the
    /// engagement's head-block evidence has not staged yet, so the frame
    /// holds the stock grid until it does (or cancels at a short
    /// flush/finish, the never-taken-verdict rule the probe's staging
    /// shares).
    dict_capture_pending: bool,
    /// The posted donation tasks whose verdict has not been consumed yet
    /// (see `post_donation`/`resolve_probe`): the keep and shrink sides.
    probe_wait: Option<(Arc<Job>, Arc<Job>)>,
    /// The consumed Keep verdict's continuation for job zero (donated
    /// state plus encoded span), parked until job zero posts.
    donation: Option<Donation>,
    /// The frame's reach decision, handed to every job (see
    /// [`reach_probe`]).
    choice: ReachChoice,
    /// The btlazy rows' domain class (see `match_generator::BtDomain`):
    /// resolved once at the first job preparation from the frame's head
    /// bytes the buffer holds then (see [`Self::frame_bt_domain`]) and
    /// handed to every job, so no job resolves the verdict from its strip
    /// window — a strip tail samples content the frame head never
    /// promised. `None` until the first job prepares.
    bt_domain: Option<BtDomain>,
    /// Whether the planning resolve is parked on the body probe span (see
    /// [`Self::body_probe_pending`]); the head decision runs once when the
    /// screen span arrives.
    bt_body_wait: bool,
    /// The opt rows' strip tree-fill bound (see [`OptStripFill`]): resolved
    /// with [`Self::bt_domain`] and handed to every job alike.
    opt_fill: Option<OptStripFill>,
    /// Whether the open opt rows' pinned-grid resolve is still pending.
    opt_grid_pending: bool,
    /// The frame's balanced-row storage verdict (see [`FrameBalStore`]),
    /// resolved by the first job preparation from the frame's head bytes
    /// the buffer holds then and handed to every job, so no job resolves
    /// the verdict from its strip window.
    bal_store: FrameBalStore,
    /// Frame-level LDM split cache for the armed deep-row stock jobs (see
    /// [`LdmSplitCache`]): built lazily at the first eligible post and
    /// carried by every such job of the frame.
    #[cfg(feature = "std")]
    ldm_splits: Option<Arc<LdmSplitCache>>,
    /// The frame's dictionary (see [`Job`]'s `dict`): seeds the frame's
    /// first job and its header's dictID/window; `None` on plain frames.
    dict: Option<Arc<crate::encoding::dictionary::EncDictionary>>,
    /// The header's Dictionary_ID, resolved once at construction
    /// (`include_dictid(false)` suppresses it): every header
    /// (re-)serialization — the capture engagement's included — stamps
    /// this value, never a fresh read off the dictionary.
    header_dict_id: Option<u32>,
    /// The frame's declared shape (length = the pledge or the non-binding
    /// hint, plus the forced window log); shared by every job so tables
    /// and the header agree.
    shape: crate::InputShape,
    /// The pledged content size, verbatim from the options (the ST core's
    /// own split): `InputShape::len` is a sizing hint only — every hard
    /// contract (the write/read/finish mismatch gates, the header FCS,
    /// the probe's size gate, the fixed grid's final-job hold) reads this
    /// field, never the shape length.
    pledged: Option<u64>,
    hasher: StreamChecksum,
    header: Vec<u8>,
    /// [strip of already-encoded history for the next job's matches] followed
    /// by the bytes not yet encoded. `buf_base` is buf[0]'s absolute stream
    /// offset.
    buf: Vec<u8>,
    buf_base: u64,
    /// The spare generation a wrap's copy-on-swap moves the live tail into
    /// (see [`Self::prepare_spare`]). Its length carries its ever-initialized
    /// extent (the buffer pool's convention), so a retained buffer hands its
    /// faulted pages to the next stream.
    spare: Option<Vec<u8>>,
    /// Generations a swap retired whose in-flight readers have not finished
    /// (see [`RetiredBuf`] and [`Self::reap_generations`]).
    retired: Vec<RetiredBuf>,
    /// The zero-copy feed's resident source (see [`OwnedView`]): when set,
    /// the whole input is in memory and every input read — head screens,
    /// the feed advance, job views, the checksum — comes from this view
    /// instead of `buf`. The accumulate buffer stays empty, `buf_base`
    /// stays zero and recycling is gone: no wrap, no growth, no quiesce
    /// wait. `pos` jumps to the source's length at the first pump, and
    /// the schedule — a pure function of absolute offsets — reaches the
    /// exact job set the Read pump's many pulls produce at its EOF.
    owned: Option<OwnedView>,
    /// Ever-initialized extent of `buf` ([0, init_len) all initialized):
    /// the direct pump hands out only previously-written bytes (the Read
    /// contract forbids uninitialized buffers). Monotone under wraps;
    /// clamped to the live length by growth (a realloc copies only the
    /// live bytes); carried across encoders by the buffer pool (the
    /// returned Vec's length).
    init_len: usize,
    /// Total bytes fed.
    pos: u64,
    /// Checksum absorbed up to this absolute offset.
    hashed_end: u64,
    /// In-order delivery segments: the jobs' own output buffers in post
    /// order, framed by the header segment ahead and the closing tail
    /// segment behind. Concatenated, the segments are exactly the frame
    /// bytes; every frame-shaping decision runs before a segment exists,
    /// so partial deliveries across calls cannot move the bytes (the MT
    /// schedule is a pure function of absolute offsets) — the jobs'
    /// buffers reach the consumer without a staging copy.
    out_queue: VecDeque<OutSeg>,
    /// Consumed prefix of the queue's head segment.
    queue_read: usize,
    /// Total undelivered bytes across the queue (O(1) `pending_output`).
    out_bytes: usize,
    header_emitted: bool,
    finished: bool,
    /// EOF seen and the tail posted: the finish drain is under way. The
    /// read path steps it (see `finish_step`); the write path runs it out
    /// inside `finish`.
    finishing: bool,
    /// The finish closes with an empty raw last block when everything fed
    /// was already posted before EOF (see `finish_begin`).
    close_empty: bool,
    /// The finish's span start, for the job_trace decomposition (the
    /// stepped drain spans caller deliveries, so the begin and end sites
    /// live in different calls).
    #[cfg(feature = "job_trace")]
    fin_t0: std::time::Instant,
    /// Pool coordination state, shared with the leased worker threads.
    /// Workers are leased lazily at the first post; until then this is
    /// only the state pool.
    shared: Arc<QueueShared>,
    /// Leased worker slots, taken at the first post (parked threads from
    /// the cross-encoder pool first, fresh spawns making up the rest) and
    /// waited out at drop (`wait_leave` — the join equivalent).
    pool_threads: Vec<Arc<WorkerSlot>>,
    /// Posted jobs not yet assembled, in post order.
    pending: VecDeque<Arc<Job>>,
}

impl MtEncoderCore {
    /// The frame header's window: the plain row window, or — on a
    /// dictionary frame — the src+dict fold the ST dictionary entries
    /// clamp by (libzstd's `ZSTD_dictAndWindowLog`; the jobs' own shape
    /// stays plain — their history is the strip, not the dictionary).
    fn header_window(
        level: Level,
        shape: crate::InputShape,
        dict: Option<&crate::encoding::dictionary::EncDictionary>,
    ) -> u64 {
        match dict {
            Some(dict) => MatchGeneratorDriver::window_for_level(level, crate::InputShape {
                // Caller hint: saturate the dict fold.
                len: shape
                    .len
                    .map(|len| len.saturating_add(dict.content.len() as u64)),
                window_log: shape.window_log,
            }),
            None => MatchGeneratorDriver::window_for_level(level, shape),
        }
    }

    /// The owned view's bytes as a slice — the one unsafe read on the view.
    fn view_bytes(view: &OwnedView) -> &[u8] {
        // SAFETY: the enclosing encoder owns the source for this core's
        // lifetime (see `OwnedView`), and the bytes never move or free
        // before the core's `Drop` joins the workers.
        unsafe { slice::from_raw_parts(view.ptr, view.len) }
    }

    /// The live input bytes the core reads: the accumulate buffer under the
    /// Read/write feeds, the owned source under the zero-copy feed. Both
    /// carry the absolute span `[buf_base, pos)`. Callers must not hold the
    /// borrow across a `&mut self` call.
    fn input(&self) -> &[u8] {
        input_parts(&self.buf, self.owned.as_ref(), self.buf_base).0
    }

    /// Whether the planning resolve must wait for the body probe span:
    /// the buffered head takes the sparse wide branch and the frame's LDM
    /// arm does not serve the far band. An open unpledged stream keeps the
    /// head-only fallback (see [`Self::frame_bt_domain`]).
    fn body_probe_pending(&self) -> bool {
        if self.dict.is_some()
            || !(13..=15).contains(&self.level.as_i32())
            || (self.owned.is_none() && self.pledged.is_none())
            || self.body_probe_ready()
        {
            return false;
        }
        let span = self.input_len().min(BT_DOMAIN_DENSE_SPAN);
        span == BT_DOMAIN_DENSE_SPAN
            && bt_domain_needs_body(
                &self.input()[..span],
                self.level,
                self.shape,
                self.ldm_mode,
                self.job_ldm,
            )
    }

    /// Whether the frame's continuous prefix covers the body probe: an
    /// owned source holds the whole frame, a pledged stream holds the
    /// probe span or its whole pledge.
    fn body_probe_ready(&self) -> bool {
        if self.owned.is_some() {
            return self.input_len() > 0;
        }
        self.pledged
            .is_some_and(|n| self.pos >= n.min(far_screen::BODY_PROBE_SPAN as u64))
    }

    /// The frame's btlazy domain class, resolved once at the first job
    /// preparation (see [`Self::bt_domain`]). The buffer holds the
    /// stream's head bytes at that point on every schedule — a job
    /// preparation is the first thing that can move `job_start`, and the
    /// recycle below `movable_lo` cannot move `buf_base` before a job
    /// posts and completes — so the sample is the frame's true head,
    /// the same span the bulk dispatch and the single-threaded entries
    /// resolve over. An owned source and a pledged stream whose probe
    /// span is buffered resolve the body evidence; an open unpledged
    /// stream keeps the head verdict. Dictionary frames keep the
    /// never-resolve default (the ST dictionary path's own contract),
    /// and rows outside the btlazy band skip the scan outright.
    fn frame_bt_domain(&mut self) -> BtDomain {
        if let Some(domain) = self.bt_domain {
            return domain;
        }
        let domain = if self.dict.is_some() || !(13..=15).contains(&self.level.as_i32()) {
            BtDomain::Far
        } else {
            debug_assert_eq!(self.buf_base, 0);
            let span = self.input_len().min(BT_DOMAIN_DENSE_SPAN);
            let input = self.input();
            if self.body_probe_ready() {
                bt_domain_class_frame(
                    &input[..span],
                    input,
                    self.level,
                    self.shape,
                    self.ldm_mode,
                    self.job_ldm,
                )
            } else {
                bt_domain_class(&input[..span])
            }
        };
        *self.bt_domain.insert(domain)
    }

    /// The opt rows' MT strip tree-fill bound for this frame (see
    /// [`OptStripFill`]): resolved once from the same head bytes
    /// [`Self::frame_bt_domain`] samples. The keyed row's first job is one
    /// ring wide (the strip floor of `job_size_for`, and the growing grid's
    /// `MIN_JOB_SIZE.max(overlap)`), so the buffer holds the sample at the
    /// first job preparation; every other row reads the ring without a
    /// scan.
    fn frame_opt_fill(&mut self) -> OptStripFill {
        if let Some(fill) = self.opt_fill {
            return fill;
        }
        debug_assert_eq!(self.buf_base, 0);
        // The sample is the frame head the bulk planner screens: a row-16
        // job's staging clears the scan span, and a shorter stream has its
        // whole frame buffered here.
        debug_assert!(
            self.input_len() >= far_screen::SCREEN_SPAN || self.pos <= self.input_len() as u64
        );
        let fill = MatchGeneratorDriver::opt_strip_fill(self.level, self.input());
        *self.opt_fill.insert(fill)
    }

    /// The frame's balanced-row storage verdict, resolved once from the
    /// frame head exactly as the bulk dispatch resolves it (see
    /// `mt::plain_job_balanced_store`): level 9, a Keep reach, no
    /// dictionary, no capture lattice, past the probe's size bar, and a
    /// head whose sampled alphabet takes the row twin. The verdict is
    /// final for the frame, so no job depends on which write, flush or
    /// worker prepared it first.
    ///
    /// The size bar is the declared length, or — on an open-ended stream —
    /// the span it has streamed before its head gate cleared. A stream
    /// that flushes short of the bar keeps the stock chain bytes, exactly
    /// like the ST core's open gate.
    fn frame_bal_head(&mut self) -> Option<Arc<[u8]>> {
        if !matches!(self.bal_store, FrameBalStore::Pending) {
            return self.bal_store.head();
        }
        #[cfg(feature = "job_trace")]
        let trace_head = std::time::Instant::now();
        // The head sample sits at the buffer's start until the first wrap;
        // the first job preparation always precedes it (it precedes the
        // first post, which needs a job's worth of staged bytes).
        debug_assert_eq!(self.buf_base, 0);
        // The sample is the frame head the bulk dispatch and the ST entry
        // read: a job's worth of staging clears the sample span, and a
        // shorter stream has its whole frame buffered here.
        debug_assert!(
            self.input_len() >= BALANCED_STORE_HEAD_SPAN || self.pos <= self.input_len() as u64
        );
        let head = &self.input()[..self.input_len().min(BALANCED_STORE_HEAD_SPAN)];
        let len = match self.shape.len {
            Some(n) => Some(n),
            None if self.pos >= reach_probe::PROBE_MIN_FRAME => Some(self.pos),
            None => None,
        };
        let shape = crate::InputShape {
            len,
            window_log: self.shape.window_log,
        };
        // The capture lattices own their frames' jobs (see
        // `plain_job_balanced_store`), so the canonical engagement
        // predicate reads the same head the bulk planner screens. Only a
        // fixed grid can engage the chain capture (`engage_midsize_capture`
        // returns on every other grid): an unpledged Growing stream keeps
        // its plain-lattice storage verdict, so a length hint cannot flip
        // it to the capture class's chain jobs.
        let capture = matches!(self.grid, JobGrid::Fixed(_))
            && chain_capture_band(self.level, self.shape, self.input(), self.ldm_mode).is_some();
        let store = plain_job_balanced_store(
            self.level,
            shape,
            self.choice,
            capture,
            self.dict.is_some(),
            head,
        );
        self.bal_store = match store {
            BalancedStore::Chain => FrameBalStore::Chain,
            _ => FrameBalStore::Row(Arc::from(head.to_vec().into_boxed_slice())),
        };
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_bal_head(trace_head);
        self.bal_store.head()
    }

    /// Whether the frame's job fills share the frame-level LDM split cache
    /// (see [`LdmSplitCache`]): an unpledged, dictionary-free, far-alive
    /// balanced-row frame whose strip spans at least 32 MiB with no shared
    /// prefix fill or feed owning its prefill, or a pledged chain capture
    /// whose jobs fill frame-continuous windows from their own `JobPrefix`
    /// view base.
    fn ldm_splits_subject(&self) -> bool {
        if self.dict.is_some()
            || self.ldm_mode == crate::LdmMode::Disable
            || self.strip_span() < 32 * 1024 * 1024
            || self.feed.is_some()
        {
            return false;
        }
        let unpledged_row = self.pledged.is_none()
            && self.job_ldm == LdmArming::Job
            && matches!(self.bal_store, FrameBalStore::Row(_))
            && self.ldm_chain.is_none();
        let pledged_capture = self.pledged.is_some()
            && self.job_ldm == LdmArming::JobPrefix
            && matches!(self.bal_store, FrameBalStore::Chain)
            && matches!(self.fast_capture, FastCapture::Stock)
            && !matches!(self.deep_ldm, DeepLdm::Engaged);
        unpledged_row || pledged_capture
    }

    /// The frame's shared LDM split cache, created at the first eligible
    /// post (its chunk extent follows the length hint when one is present).
    fn job_ldm_splits(&mut self) -> Arc<LdmSplitCache> {
        let hint = self.shape.len;
        self.ldm_splits
            .get_or_insert_with(|| Arc::new(LdmSplitCache::new(hint)))
            .clone()
    }

    /// Pin the open opt rows' Growing grid at two tree-fill strips per job
    /// on the sparse-wide, content-twin-dense head class (the tiled-prose
    /// population): that class's parse is crossing-dominated, so the
    /// worker-keyed finish-tail re-slice (sub-strip bodies, one full strip
    /// tree crossing each) costs far more wall than it buys parallelism,
    /// and the pinned lattice matches the bulk grid's strip floor. The key
    /// reuses the btlazy pin's sparse-wide/twin verdict pair (see
    /// `bt_domain_sparse_wide` and `far_screen::far_twin_density`); the
    /// dense-long head class and every other shape keep the stock grid.
    /// Resolved once before any post over the frame head, so the grid stays
    /// a pure function of the input.
    fn resolve_opt_grid(&mut self) {
        if !self.opt_grid_pending {
            return;
        }
        if self.pos < far_screen::SCREEN_SPAN as u64 {
            return;
        }
        self.opt_grid_pending = false;
        if self.grid.is_fixed() {
            return;
        }
        if self.job_start != 0
            || self.buf_base != 0
            || self.dict.is_some()
            || self.ldm_mode != crate::LdmMode::Auto
            || !MatchGeneratorDriver::opt_row(self.level, self.shape)
        {
            return;
        }
        let input = self.input();
        let span = input.len().min(far_screen::SCREEN_SPAN);
        let dense_span = input.len().min(BT_DOMAIN_DENSE_SPAN);
        if !bt_domain_sparse_wide(&input[..dense_span])
            || !far_screen::far_twin_density(&input[..span])
        {
            return;
        }
        let tree_strip =
            MatchGeneratorDriver::opt_tree_strip_for(self.level, self.shape, self.frame_opt_fill())
                as usize;
        self.grid = JobGrid::Fixed(opt_pinned_job_size(tree_strip));
    }

    /// Re-derive the domain-keyed schedule at the class's resolution
    /// (see [`Self::bt_domain`]): the strip each job borrows and the
    /// pledged grid's job size both scale with the class's search domain
    /// (a sparse wide Dense frame runs the stock 4 MiB domain and the
    /// compare-volume class 2 MiB where the default row carries 8 MiB,
    /// and the grid with it). The btlazy rows' grid also
    /// reads the far screen's 4 MiB head-density verdict (see
    /// `mt::btlazy_job_size_for`), so this frame waits for that sample.
    /// Runs before any post even so — the btlazy rows' first posting gate
    /// is their strip's far-overlap job, twice the sample span, and every
    /// other row resolves on the 128 KiB head class alone — so the re-grid
    /// cuts from offset zero and the schedule stays a pure function of the
    /// input. The open growing grid takes the same pin on a twin-dense
    /// Dense head: its strip-sized epochs would otherwise replay the cold
    /// sort on every job where the bulk and pledged grids pin at four
    /// strips.
    fn resolve_bt_domain(&mut self) {
        // Every other row's constructor derivation is final: the domain
        // verdict is `Far` there, whose grid the constructor already cut
        // at the bulk strip.
        if !MatchGeneratorDriver::btlazy_row(self.level) {
            return;
        }
        let domain = self.frame_bt_domain();
        let strip = MatchGeneratorDriver::stream_overlap_domain_for(self.level, self.shape, domain)
            as usize;
        let first_epoch_end = growing_first_epoch_end(self.grid_overlap, self.burst_jobs);
        self.overlap = strip;
        self.grid_overlap = strip;
        let head = &self.input()[..self.input_len().min(far_screen::SCREEN_SPAN)];
        match self.grid {
            JobGrid::Fixed(_) => {
                let Some(n) = self.pledged else {
                    return;
                };
                let deep_ldm =
                    deep_ldm_band(self.level, self.shape, self.choice, head, self.ldm_mode)
                        .is_some();
                self.grid = JobGrid::Fixed(job_size_for_level(
                    self.level,
                    n,
                    self.workers,
                    strip,
                    domain,
                    head,
                    deep_ldm,
                ));
            },
            // The open stream's growing grid cuts epochs from the domain
            // strip, so a twin-dense Dense head pays the same per-job cold
            // sort on every strip-sized job that the bulk and pledged
            // grids pin away with `btlazy_job_size_for`'s twin bar. Re-grid
            // to that pin before the first post; the deep band's later
            // resolve overrides it on its own class.
            JobGrid::Growing
                if matches!(domain, BtDomain::Dense | BtDomain::DenseCompare)
                    && far_screen::far_twin_density(head)
                    && deep_ldm_band(self.level, self.shape, self.choice, head, self.ldm_mode)
                        .is_none()
                    && first_epoch_end >= far_screen::SCREEN_SPAN as u64 =>
            {
                self.grid = JobGrid::Fixed(btlazy_job_size(strip));
            },
            _ => {},
        }
    }

    /// The live input extent: [`Self::input`]'s length, in `buf_base`-
    /// relative coordinates (absolute under the owned feed, whose
    /// `buf_base` stays zero).
    fn input_len(&self) -> usize {
        match &self.owned {
            Some(view) => view.len,
            None => self.buf.len(),
        }
    }

    /// The plain-frame constructor (tests and the streaming router's
    /// no-dictionary arm).
    pub(crate) fn new(options: &EncoderOptions) -> Self {
        Self::new_with_dictionary(options, None)
    }

    /// Build the core; a `dict` seeds the frame's first job and its
    /// header (dictID, the src+dict window fold) from the dictionary —
    /// `None` builds a plain frame.
    pub(crate) fn new_with_dictionary(
        options: &EncoderOptions,
        dict: Option<Arc<crate::encoding::dictionary::EncDictionary>>,
    ) -> Self {
        Self::build(options, dict, None)
    }

    /// The zero-copy feed's constructor (see [`OwnedView`]): the whole
    /// source is resident, so the accumulate buffer stays empty and the
    /// pooled-buffer machinery never runs.
    pub(super) fn new_owned_source(
        options: &EncoderOptions,
        dict: Option<Arc<crate::encoding::dictionary::EncDictionary>>,
        owned: OwnedView,
    ) -> Self {
        Self::build(options, dict, Some(owned))
    }

    /// The constructor body shared by both feeds: everything below is
    /// feed-independent schedule and header state; only the accumulate
    /// buffer's reserve is owned-gated.
    fn build(
        options: &EncoderOptions,
        dict: Option<Arc<crate::encoding::dictionary::EncDictionary>>,
        owned: Option<OwnedView>,
    ) -> Self {
        #[cfg(feature = "job_trace")]
        timeline::mark();
        let checksum = options.checksum && cfg!(feature = "hash");
        let ldm_mode = options.long_distance_matching;
        // The pledge is the frame's authoritative length; the forced window
        // log rides along so the jobs' tables and the header window agree.
        // `InputShape::len` acts as a non-binding hint when unpledged (the
        // ST core does the same): it sizes the window/overlap, while the
        // job grid, the probe's size gate and the mismatch gates below
        // stay pledge-keyed — a hinted stream must keep growing its jobs
        // like any open-ended one and may stream past the hint freely.
        let shape = crate::InputShape {
            len: options.pledged_size.or(options.input_shape.len),
            // The LDM switch's window interplay: an explicit enable with
            // no forced window raises it to 27 (libzstd's
            // ZSTD_LDM_DEFAULT_WINDOW_LOG); the per-job LDM arming below
            // stays on the job model (see the compat deviations).
            window_log: options.ldm_window_log(),
        };
        let window = Self::header_window(options.level, shape, dict.as_deref());
        // A pledge runs the bulk schedule: the job grid's floor and the
        // jobs' history span both take the search-domain strip the bulk
        // jobs run (`strip_for_choice` at the stock Keep verdict — the
        // probe re-grids a Shrink verdict, the capture classes re-pin the
        // grid and widen the span on both paths alike), never the level's
        // stream overlap rule. At the Balanced row the clamped window is
        // up to twice the chain reach, and a window-floored grid would cut
        // job boundaries the bulk frame does not have.
        // An open-ended stream keeps the stream overlap rule (see
        // `stream_overlap_for`): the whole window where cross-job history
        // carries a far class, the search domain where the LDM restarts
        // per job like the bulk path, and a growing grid keyed on it.
        // The default-domain derivations: a btlazy frame whose head
        // resolves a narrower domain class re-derives both spans at its
        // resolution (see [`Self::resolve_bt_domain`]), before any post.
        let (overlap, grid) = match options.pledged_size {
            Some(n) => {
                let strip = MatchGeneratorDriver::strip_for_choice(
                    options.level,
                    shape,
                    ReachChoice::Keep,
                    BtDomain::Far,
                ) as usize;
                (
                    strip,
                    JobGrid::Fixed(job_size_for_level_pin(
                        options.level,
                        n,
                        options.workers,
                        strip,
                    )),
                )
            },
            None => (
                MatchGeneratorDriver::stream_overlap_for(options.level, shape) as usize,
                JobGrid::Growing,
            ),
        };
        // The reach probe (see reach_probe): a probe-eligible frame defers
        // its schedule until the probe's head is staged. A pledge clears
        // the probe's size gate here; an open-ended stream gates at
        // PROBE_MIN_FRAME streamed bytes (see the module docs).
        // Dictionary frames keep the stock reach, exactly like the ST
        // dictionary core: the probe's shrink arm (W12) cannot host the
        // dictionary's history — the seed sits at distances up to the
        // dict content length, which a shrunk window makes illegal
        // frame-wide (see negative/dict.md).
        let probe_pending = dict.is_none()
            && match options.pledged_size {
                Some(_) => reach_probe::eligible(options.level, shape),
                None => MatchGeneratorDriver::reach_probe_eligible(options.level, shape),
            };
        // The fast rows' capture staging (see [`FastCapture`]): pledged
        // only — the arming keys on the declared length, which is the
        // pledge. The full band's window arms on geometry alone, but the
        // capture grid's collision screen still reads the first block, so
        // both bands stage before anything posts; the probe never runs on
        // these rows (strategy-exclusive), so the two stagings never hold
        // the same frame. Dictionary frames stage the same way (R54): the
        // verdict is a pure function of the source sample the jobs>0
        // strips borrow, so the capture stays byte-safe with the seed
        // confined to job zero's owned window.
        // An explicit switch stands the fast-row capture down: `Disable`
        // arms nothing anywhere, and `Enable`'s per-job forcing already
        // carries the far reach at the raised window — the bulk dispatch's
        // own stance (its `fast_window` screens under Auto only; the
        // raised window widens the fast rows' strip past the capture
        // grid's 16 MiB ceiling in the [32, 64) MiB band, a schedule the
        // SelfFill lattice cannot grid).
        let fast_capture = if probe_pending || ldm_mode != crate::LdmMode::Auto {
            FastCapture::Stock
        } else {
            match options.pledged_size {
                Some(_) => {
                    if far_screen::mt_capture_window(options.level, shape, &[]).is_some() {
                        FastCapture::Head
                    } else if fast_row_screen_pending(options.level, shape) {
                        FastCapture::Screen { open: false }
                    } else {
                        FastCapture::Stock
                    }
                },
                // An open-ended fast row stages the far screen the same
                // way (`fast_row_screen_pending` accepts the open length):
                // no band exists to check, so the verdict is the arming
                // evidence — and no full-band geometry arming exists
                // without a declared length, so `Head` is pledged-only.
                None if fast_row_screen_pending(options.level, shape) => {
                    FastCapture::Screen { open: true }
                },
                None => FastCapture::Stock,
            }
        };
        let initial_job = match grid {
            JobGrid::Fixed(size) => size,
            JobGrid::Growing => MIN_JOB_SIZE.max(overlap),
            // Engaged mid-stream only; the band base is its floor.
            JobGrid::Capture => far_screen::SCREEN_SPAN,
        };
        // libzstd's dictIDFlag: the dictionary still seeds job zero,
        // only the header field is suppressed. Resolved once here — the
        // engagement path's re-serialization reuses it (a fresh read off
        // the dictionary would re-stamp a suppressed id).
        let header_dict_id = options
            .include_dictid
            .then(|| dict.as_ref().and_then(|d| d.header_id()))
            .flatten();
        let header = FrameHeader {
            frame_content_size: options.pledged_size,
            single_segment: false,
            content_checksum: checksum,
            dictionary_id: header_dict_id,
            window_size: Some(window),
        };
        let mut serialized = Vec::with_capacity(18);
        header.serialize(&mut serialized);
        // One epoch-scale window, like the burst model's reserve: enough for
        // a full round of in-flight jobs plus the strip and write-chunk
        // slack, capped at BUF_CAP_MAX (see `initial_reserve`). The size
        // also stays inside the buffer pool's keep cap, so consecutive
        // streams reuse the already-faulted allocation. A pending probe
        // reserves only its staging scale (the probe head plus a first
        // shrunk epoch); the decision re-reserves the decided schedule's
        // scale.
        let want = if probe_pending {
            initial_reserve(options.workers, MIN_JOB_SIZE, reach_probe::PROBE_SPAN)
        } else {
            initial_reserve(options.workers, initial_job, overlap)
        };
        // Computed before the struct literal moves `grid`. An explicit
        // Disable stands the dictionary mid-size engagement down with every
        // other capture (the R54 classes under an explicit off).
        let dict_capture_pending = dict.is_some()
            && matches!(grid, JobGrid::Fixed(_))
            && ldm_mode != crate::LdmMode::Disable;
        // The open opt grid pin needs the 4 MiB head sample before any post
        // can fire. A shape whose growing grid's first epoch ends below that
        // span posts jobs before the sample exists, so the pin must never
        // arm there: whether a job lands first is a buffer-capacity
        // function, and resolving on the larger pooled buffer would pin a
        // grid the small buffer never sees.
        let opt_grid_pending = options.pledged_size.is_none()
            && matches!(options.level.as_i32(), 16..=19)
            && dict.is_none()
            && matches!(&grid, JobGrid::Growing)
            && growing_first_epoch_end(overlap, options.workers as usize)
                >= far_screen::SCREEN_SPAN as u64;
        // No appends ever land in the accumulate buffer under the owned
        // feed, so no pooled reserve is taken: the source is the buffer.
        let (buf, init_len) = if owned.is_none() {
            let (mut buf, mut init_len) = take_pooled_buf(want);
            if buf.capacity() < want {
                buf.reserve_exact(want - buf.len());
                advise_hugepages(&buf);
                // A realloc copies only the live bytes: the new tail
                // starts uninitialized.
                init_len = buf.len();
            }
            (buf, init_len)
        } else {
            (Vec::new(), 0)
        };
        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let core = Self {
            level: options.level,
            checksum,
            workers: options.workers,
            job_start: 0,
            grid,
            overlap,
            grid_overlap: overlap,
            job_ldm: LdmArming::Job,
            ldm_mode,
            // Dictionary frames screen too (R54): the verdict is a pure
            // buffer function, and the strips it caps borrow source bytes
            // only — the seed never enters the screens' inputs. On the
            // verdict class the cap is byte-exact by the FarClass
            // argument (the LDM candidates never won there), so the dict
            // stream keeps matching the bulk dict frame's reach strips.
            far_class: FarClass::Pending,
            deep_ldm: DeepLdm::Pending,
            opt_feed: OptFeed::Pending,
            feed: None,
            ldm_chain: None,
            fast_prefix: None,
            fast_prefix_ticket: 0,
            burst_jobs: (options.workers as usize).max(2),
            probe_pending,
            // Pledged dictionary frames alone: the open-ended twin keeps
            // the growing grid (the plain frames' stance — no mid-size
            // capture without a declared length).
            dict_capture_pending,
            probe_wait: None,
            donation: None,
            fast_capture,
            shared_row: None,
            choice: ReachChoice::Keep,
            bt_domain: None,
            bt_body_wait: false,
            opt_fill: None,
            opt_grid_pending,
            bal_store: FrameBalStore::Pending,
            #[cfg(feature = "std")]
            ldm_splits: None,
            dict,
            header_dict_id,

            shape,
            pledged: options.pledged_size,
            hasher: if checksum {
                StreamChecksum::On(FrameHasher::new())
            } else {
                StreamChecksum::Off
            },
            header: serialized,
            buf,
            buf_base: 0,
            spare: None,
            retired: Vec::new(),
            owned,
            init_len,
            pos: 0,
            hashed_end: 0,
            out_queue: VecDeque::new(),
            queue_read: 0,
            out_bytes: 0,
            header_emitted: false,
            finished: false,
            finishing: false,
            close_empty: false,
            #[cfg(feature = "job_trace")]
            fin_t0: std::time::Instant::now(),
            shared: Arc::new(QueueShared {
                inner: Mutex::new(QueueInner {
                    shutdown: false,
                    queue: VecDeque::new(),
                    poison: None,
                }),
                wake: Condvar::new(),
                progressed: Condvar::new(),
                poisoned: core::sync::atomic::AtomicBool::new(false),
                n_incomplete: AtomicU64::new(0),
                completed: AtomicU64::new(0),
            }),
            pool_threads: Vec::new(),
            pending: VecDeque::new(),
        };
        core
    }

    /// Stage input for the frame. Fails with
    /// [`crate::Error::PledgedSizeMismatch`] at the first write whose bytes
    /// push the fed total past the pledge (libzstd's srcSize_wrong at the
    /// first overrun), before anything is buffered or any job posted — the
    /// error surfaces from the offending write itself, not only at finish.
    pub(crate) fn write(&mut self, data: &[u8]) -> crate::Result<()> {
        #[cfg(feature = "job_trace")]
        let w_t0 = std::time::Instant::now();
        let out = self.write_inner(data);
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_wloop_write(w_t0);
        out
    }

    fn write_inner(&mut self, data: &[u8]) -> crate::Result<()> {
        debug_assert!(!self.finished);
        // The owned feed's source is the whole input; no caller may append
        // to it (the zero-copy entry is the only owned-fed core, and it
        // pumps instead).
        debug_assert!(self.owned.is_none(), "the owned feed never appends");
        #[cfg(debug_assertions)]
        self.out_gate("mt core output (write entry)");
        if let Some(pledged) = self.pledged
            && self.pos + data.len() as u64 > pledged
        {
            return Err(crate::Error::PledgedSizeMismatch {
                pledged,
                actual: self.pos + data.len() as u64,
            });
        }
        let mut data = data;
        while !data.is_empty() {
            let space = self.buf.capacity() - self.buf.len();
            if space == 0 {
                // One bounded growth/recycle step per full buffer: the whole
                // remaining slice as the growth target would reserve it in
                // full (a single write_all of a multi-GiB slice had no
                // memory cap at all). The loop refills and re-recycles; the
                // posts each step leaves behind keep completed jobs widening
                // the wrappable dead prefix, so the capped steps progress.
                self.make_space(data.len().min(PUMP_STEP_MAX));
                continue;
            }
            let n = space.min(data.len());
            #[cfg(feature = "job_trace")]
            let c_t0 = std::time::Instant::now();
            self.buf.extend_from_slice(&data[..n]);
            #[cfg(feature = "job_trace")]
            crate::encoding::job_trace::add_wloop_chunk(c_t0, n);
            data = &data[n..];
            self.pos += n as u64;
            self.post_ready();
        }
        Ok(())
    }

    /// Pull once from `source` straight into the buffer's spare capacity:
    /// the Read-side pump's single-copy form. The region handed to `read`
    /// is always previously-initialized bytes (`init_len` tracks the
    /// ever-initialized extent — handing out uninitialized memory violates
    /// the Read contract), extended one bounded zero-fill at a time, so a
    /// source's bytes land in the job buffer without the staging-chunk
    /// round-trip of `write` — the read path's serial memcpy halves.
    /// Recycling, posting and EOF semantics mirror `write` plus
    /// `pump_from`. One bounded read per call, so job posting stays close
    /// behind the buffered bytes (a whole grown spare in one read would
    /// defer an epoch's post by the read's own span).
    #[cfg(feature = "std")]
    pub(crate) fn pump_direct(&mut self, source: &mut impl crate::io::Read) -> crate::Result<()> {
        #[cfg(feature = "job_trace")]
        let pump_t0 = std::time::Instant::now();
        let out = self.pump_direct_inner(source);
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_pump(pump_t0);
        out
    }

    #[cfg(feature = "std")]
    fn pump_direct_inner(&mut self, source: &mut impl crate::io::Read) -> crate::Result<()> {
        debug_assert!(!self.finished);
        #[cfg(debug_assertions)]
        self.out_gate("mt core output (pump entry)");
        if self.finishing {
            // Past EOF every pull advances the finish drain instead: the
            // read loop re-enters the pump exactly when its last delivery
            // drained the output, so the finish's remaining jobs wait out
            // one completion per pull.
            return self.finish_step(true);
        }
        if self.buf.len() == self.buf.capacity() {
            // A positive want keeps the growth arm engaged for the nothing-
            // to-wrap case (an all-live buffer at the cap).
            self.make_space(1);
        }
        let len = self.buf.len();
        let want = PUMP_STEP_MAX.min(self.buf.capacity() - len);
        debug_assert!(want > 0);
        if self.init_len < len + want {
            // Zero-fill the next region once per buffer region: the pool
            // carries the extent across encoders, so steady-state streams
            // pay this only for freshly grown capacity.
            let target = (len + want).min(self.buf.capacity());
            let spare = &mut self.buf.spare_capacity_mut()[..target - len];
            spare.fill(core::mem::MaybeUninit::new(0));
            self.init_len = target;
        }
        // SAFETY: [len, init_len) is initialized (zero-fill above or the
        // pool's carried extent) and this pump is the sole accessor past
        // the live prefix (workers read only frozen views below `len`).
        let spare = unsafe {
            slice::from_raw_parts_mut(self.buf.as_mut_ptr().add(len), self.init_len - len)
        };
        // Bound before the match: the spare borrow of the buffer must not
        // outlive the scrutinee into the arms below.
        #[cfg(feature = "job_trace")]
        let rd_t0 = std::time::Instant::now();
        let read = source.read(&mut spare[..want]).map_err(crate::Error::from);
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_pump_read(rd_t0);
        match read {
            Ok(0) => {
                if !self.finishing {
                    self.finish_begin()?;
                }
                return self.finish_step(true);
            },
            Ok(n) => {
                // SAFETY: `read` wrote n initialized bytes into spare[..n].
                unsafe { self.buf.set_len(len + n) };
                self.pos += n as u64;
                // Same contract as write: a fed total past the pledge fails
                // the read that carried it, not only the EOF finish.
                if let Some(pledged) = self.pledged
                    && self.pos > pledged
                {
                    return Err(crate::Error::PledgedSizeMismatch {
                        pledged,
                        actual: self.pos,
                    });
                }
                self.post_ready();
            },
            Err(e) => return Err(e),
        }
        Ok(())
    }

    /// The zero-copy feed's pump: the whole source is resident, so the
    /// first call declares it fed in one step — every staging gate's span is
    /// either already resident or the source is short of it, and the
    /// schedule is a pure function of absolute offsets, so this single
    /// pass posts exactly the job set the Read pump's many pulls reach at
    /// its EOF — then closes the frame at the source's end. Later calls
    /// step the finish drain exactly like the Read pump past EOF: one
    /// completion slice per pull, so the caller's deliveries flow during
    /// the straggler wait instead of stacking behind it.
    pub(crate) fn pump_owned(&mut self, src: &[u8]) -> crate::Result<()> {
        debug_assert!(!self.finished);
        #[cfg(debug_assertions)]
        self.out_gate("mt core output (owned pump entry)");
        let owned = self
            .owned
            .expect("the owned pump runs on an owned-fed core only");
        // The core holds the view it was constructed with; the caller hands
        // the same source back every pull, so a mismatch means the
        // enclosing encoder moved or replaced its source out from under
        // the workers' views.
        debug_assert_eq!(owned.ptr, src.as_ptr(), "the owned feed's source moved");
        debug_assert_eq!(
            owned.len,
            src.len(),
            "the owned feed's source changed length"
        );
        if !self.finishing {
            // One whole-source feed step: posting, staging gates and
            // donations all resolve here in the same fixed order the Read
            // pump walks them, over the same input prefixes, so every
            // verdict lands identically.
            self.pos = owned.len as u64;
            self.post_ready();
            self.finish_begin()?;
        }
        self.finish_step(true)
    }

    /// Close the frame: the pending jobs (or an empty block) become the last
    /// block and the checksum, if enabled, is appended. A stream pledged a
    /// content size it did not meet fails here, before the closing block is
    /// emitted — the frame is never completed over wrong content. Earlier
    /// frame bytes (and jobs) may already have left for the sink: writes
    /// post and drain eagerly, so the mismatch surfaces as a truncated,
    /// unclosed frame there (the over-run direction is caught earlier, at
    /// the offending write or read).
    pub(crate) fn finish(&mut self) -> crate::Result<()> {
        if self.finished {
            return Ok(());
        }
        if !self.finishing {
            self.finish_begin()?;
        }
        // Blocking close for callers without a delivery loop: the raw
        // encoder's finish and the non-stepped paths drain the whole tail
        // before returning.
        while !self.finished {
            self.finish_step(false)?;
        }
        Ok(())
    }

    /// One finish slice, handing assembled output back for delivery
    /// between slices when `handoff` is set: the write encoder's finish
    /// loop and the FFI end-directive delivery loop step on it so the
    /// tail's assembled output is copied while the remaining tail jobs
    /// still run. Only the Growing grid stages its finish tail at EOF
    /// (`build_bounds`' re-slice); the fixed and capture grids post as
    /// their bytes complete and keep the blocking close.
    pub(crate) fn finish_slice(&mut self, handoff: bool) -> crate::Result<()> {
        if self.finished {
            return Ok(());
        }
        if !self.finishing {
            self.finish_begin()?;
        }
        self.finish_step(handoff && matches!(self.grid, JobGrid::Growing))
    }

    /// The finish's entry slice, run once at EOF or at an explicit finish:
    /// the pledge gate, the tail posts and the closing-shape bookkeeping.
    /// The drain itself belongs to [`Self::finish_step`].
    fn finish_begin(&mut self) -> crate::Result<()> {
        debug_assert!(!self.finishing && !self.finished);
        #[cfg(debug_assertions)]
        self.out_gate("mt core output (finish entry)");
        // `pos` is live from the writes themselves, so the check fires
        // before the drain below could discover it.
        if let Some(pledged) = self.pledged
            && pledged != self.pos
        {
            return Err(crate::Error::PledgedSizeMismatch {
                pledged,
                actual: self.pos,
            });
        }
        #[cfg(feature = "job_trace")]
        {
            self.fin_t0 = std::time::Instant::now();
            timeline::tl!("TL FINISH begin at {}", timeline::rel_us());
        }
        self.surface_poison();
        self.cancel_deep_staging();
        if matches!(self.opt_feed, OptFeed::Pending) {
            self.resolve_opt_feed();
        }
        if self.feed.is_some() {
            if let Some(feed) = &mut self.feed {
                feed.set_frame_end(self.pos);
            }
            self.advance_feed(self.pos);
        }
        if self.pos > self.job_start {
            // Post the tail before waiting: posting first lets workers
            // claim tail jobs the moment earlier ones free them, instead
            // of idling behind the last straggler of a pre-drain. The
            // drain runs stepped (`finish_step`), not here.
            self.encode_jobs(self.pos, true, false);
            self.close_empty = false;
        } else {
            // Everything fed is already encoded (or nothing was fed): the
            // pending drain closes with an empty raw last block (the
            // shape the single-threaded path emits) once the jobs land.
            self.emit_header();
            self.close_empty = true;
        }
        self.finishing = true;
        Ok(())
    }

    /// One drain slice of the finish. Assembles whatever completed, then
    /// either closes the frame (last pending job assembled) or returns
    /// with the assembled output undelivered — the read path's caller
    /// delivers between slices, so bytes flow during the straggler wait
    /// instead of stacking behind it. A stacked wait is what used to make
    /// the tail pay twice: the blocked jobs' assemblies plus their
    /// delivery all landed after the makespan job, with the whole
    /// undelivered span resident until then.
    fn finish_step(&mut self, handoff: bool) -> crate::Result<()> {
        debug_assert!(self.finishing && !self.finished);
        // No entry gate: the calling pump's own entry check already ran,
        // and the drain below only pushes armed segments at the queue's
        // back — the head the gate would check cannot change in between.
        loop {
            self.assemble_ready();
            if self.pending.is_empty() {
                // The drain's completion path mirrors `drain_all`: an
                // aborted job assembles empty and drains like a
                // completion, surfacing the poison here.
                self.surface_poison();
                self.finish_end();
                return Ok(());
            }
            if handoff && self.pending_output() > 0 {
                return Ok(());
            }
            if self.quiescent() {
                // Everything completed yet the pending prefix has an
                // un-ready slot: only reachable through the poison abort
                // path.
                self.surface_poison();
                continue;
            }
            if self.advance_shared_row() {
                continue;
            }
            if self
                .shared_row
                .as_ref()
                .is_some_and(|b| b.builder.is_some() && b.next < b.starts.len())
            {
                self.wait_shared_row_demand();
                continue;
            }
            if matches!(self.wait_progress(), WaitOutcome::Poisoned) {
                // Same hole `drain_all` closes: a queued unclaimed job
                // holds the incomplete count under the poison flag, so the
                // quiescence branch above never fires.
                self.surface_poison();
            }
        }
    }

    /// The finish's closing slice: the empty raw last block on a
    /// nothing-left-to-post frame, the checksum and the finished mark.
    fn finish_end(&mut self) {
        debug_assert_eq!(self.hashed_end, self.pos);
        // The closing tail as one segment: the empty last block's header
        // then the checksum, the frame's final bytes in stream order.
        let mut tail = Vec::with_capacity(7);
        if self.close_empty {
            BlockHeader {
                last_block: true,
                block_type: BlockType::Raw,
                block_size: 0,
            }
            .serialize(&mut tail);
        }
        if self.checksum {
            tail.extend_from_slice(&self.hasher.finish32().to_le_bytes());
        }
        self.push_out_segment(OutSeg::Owned(tail));
        self.retire_ldm_chain();
        self.retire_fast_prefix();
        self.finish_shared_row();
        self.finished = true;
        #[cfg(feature = "job_trace")]
        {
            timeline::tl!("TL FINISH end at {}", timeline::rel_us());
            crate::encoding::job_trace::add_fin(self.fin_t0);
            let s = crate::encoding::job_trace::snapshot();
            timeline::tl!(
                "TL PUMP total {:.2} ms  read {:.2} ms  calls {}",
                s.pump_ns as f64 / 1e6,
                s.pump_read_ns as f64 / 1e6,
                s.pump_calls
            );
        }
    }

    /// Return the windowed chain's publisher state to the pool when the
    /// core is done with it: the frame's last job long since adopted its
    /// publish, so only the pooled state is left (the bulk build's own
    /// return). A panicking thread's state is discarded instead — the
    /// pool must not carry a poisoned fill back.
    fn retire_ldm_chain(&mut self) {
        if let Some(chain) = self.ldm_chain.take()
            && !std::thread::panicking()
        {
            return_pooled_state(chain.state);
        }
    }

    /// Return the fast open capture's prefix walk state to the pool (see
    /// [`LdmPrefixWalk`]); every job holding the walk is assembled by now.
    fn retire_fast_prefix(&mut self) {
        if let Some(shared) = self.fast_prefix.take()
            && !std::thread::panicking()
            && let Ok(shared) = Arc::try_unwrap(shared)
            && let Ok(walk) = shared.inner.into_inner()
        {
            return_pooled_state(walk.state);
        }
    }

    /// Emit the pending bytes early as non-last jobs. A no-op when nothing
    /// is pending. The short trailing job re-grids the job boundaries, so
    /// the output of a flushed stream depends on the flush points (making
    /// data visible early is what a flush is for).
    pub(crate) fn flush_block(&mut self) {
        debug_assert!(!self.finished);
        #[cfg(debug_assertions)]
        self.out_gate("mt core output (flush entry)");
        // A flush promises visibility: every posted job's blocks belong to
        // the output before it returns (encode_jobs drains everything it
        // posts; with nothing new pending, the drain below covers them).
        self.surface_poison();
        self.cancel_deep_staging();
        if self.pos > self.job_start {
            self.encode_jobs(self.pos, false, true);
        } else {
            self.drain_all();
        }
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.finished
    }

    /// Whether partial deliveries may span calls with bytes left pending
    /// in the core: the queue holds them natively and no frame-shaping
    /// decision reads the delivery state (the schedule keys on absolute
    /// offsets alone).
    pub(crate) fn keeps_pending_output() -> bool {
        true
    }

    /// Append one delivered span to the queue. Empty spans never queue:
    /// an aborted job's empty slot must not occupy an assembly order it
    /// did not encode for.
    // The debug-only poison fill below is the only writer.
    fn push_out_segment(
        &mut self,
        #[cfg_attr(not(debug_assertions), allow(unused_mut))] mut seg: OutSeg,
    ) {
        if seg.len() == 0 {
            return;
        }
        // Arm the segment's wall here (the poison protocol's lifecycle
        // rule): a fresh Vec's spare is uninitialized, and the worker arms
        // only its own publications — this covers the inline and tail
        // segments and re-arms a worker segment idempotently. Segment
        // lengths never move again, so no later re-arm is needed.
        #[cfg(debug_assertions)]
        seg.arm_wall();
        self.out_bytes += seg.len();
        self.out_queue.push_back(seg);
    }

    /// Entry-side wall check over the queue's head (the bytes the caller
    /// is about to read). Producers arm at push; segment lengths never
    /// move again, so no exit-side re-arm exists.
    #[cfg(debug_assertions)]
    fn out_gate(&self, ctx: &str) {
        if let Some(head) = self.out_queue.front() {
            vec_poison::assert(head.inline_wall(), ctx);
        }
    }

    /// Encoded bytes not yet consumed by the enclosing encoder.
    pub(crate) fn pending_output(&self) -> usize {
        self.out_bytes
    }

    /// Hand the encoded bytes to `w`, one queue segment per write batch. A
    /// failed write keeps the undelivered tail for the caller's retry (see
    /// [`write_pending_output`]).
    pub(crate) fn write_output_to(
        &mut self,
        w: &mut impl crate::io::Write,
    ) -> Result<(), crate::io::Error> {
        while let Some(head) = self.out_queue.front() {
            #[cfg(debug_assertions)]
            vec_poison::assert(head.inline_wall(), "mt out head (drain entry)");
            let before = self.queue_read;
            let end = head.len();
            let res = {
                let Self {
                    out_queue,
                    queue_read,
                    buf,
                    owned,
                    buf_base,
                    ..
                } = self;
                let (src, src_base) = input_parts(buf, owned.as_ref(), *buf_base);
                out_queue
                    .front()
                    .unwrap()
                    .write_range(queue_read, end, src, src_base, w)
            };
            // Deduct the delivered prefix on both arms, like `split_output`
            // does per take: the accounting must track real delivery (the
            // `queue_read` cursor), so a mid-drain failure leaves
            // `pending_output` counting exactly the undelivered bytes.
            self.out_bytes -= self.queue_read - before;
            res?;
            self.out_queue.pop_front();
            self.queue_read = 0;
        }
        Ok(())
    }

    /// Serve encoded bytes, filling `buf` across as many head segments as
    /// it covers — a short caller slice takes part of the head and the
    /// remainder waits in the queue (no staging copy anywhere).
    pub(crate) fn split_output(&mut self, buf: &mut [u8]) -> usize {
        let mut taken = 0;
        while taken < buf.len() {
            let Self {
                out_queue,
                queue_read,
                out_bytes,
                buf: in_buf,
                owned,
                buf_base,
                ..
            } = self;
            let Some(head) = out_queue.front() else {
                break;
            };
            #[cfg(debug_assertions)]
            vec_poison::assert(head.inline_wall(), "mt out head (split entry)");
            let n = (head.len() - *queue_read).min(buf.len() - taken);
            let (src, src_base) = input_parts(in_buf, owned.as_ref(), *buf_base);
            head.copy_range(
                *queue_read,
                *queue_read + n,
                &mut buf[taken..taken + n],
                src,
                src_base,
            );
            taken += n;
            *queue_read += n;
            *out_bytes -= n;
            if *queue_read == head.len() {
                out_queue.pop_front();
                *queue_read = 0;
            }
        }
        taken
    }

    /// The probe decision's staging gate (see [`reach_probe`]): a pledged
    /// frame stages its head at [`reach_probe::PROBE_SPAN`] (the pledge
    /// already cleared the probe's size gate), a hinted stream clears the
    /// size gate the ST entry's way (`reach_probe::eligible`: only a hint
    /// of [`reach_probe::PROBE_MIN_FRAME`] or more — smaller hints never
    /// arm the probe), and a hint-less open stream must stream
    /// [`reach_probe::PROBE_MIN_FRAME`] bytes before the probe's fixed
    /// cost amortizes.
    fn probe_gate(&self) -> u64 {
        if self.pledged.is_some()
            || self
                .shape
                .len
                .is_some_and(|n| n >= reach_probe::PROBE_MIN_FRAME)
        {
            reach_probe::PROBE_SPAN as u64
        } else {
            reach_probe::PROBE_MIN_FRAME
        }
    }

    /// The staging gate fired (the probe's head sits staged whole at the
    /// buffer's start): decide how the verdict is reached. A wide head
    /// (see [`head_predicts_keep`], the bulk dispatch's own stand-down)
    /// resolves the frame as Keep outright — the prediction is the probe's
    /// measured verdict on every measured class — so no donation ever
    /// posts: `choice` stays `Keep`, job zero parses undonated from a
    /// pooled state like any other job, and the capture engagement plus
    /// decided reserve the Keep verdict itself would run (`resolve_probe`)
    /// happen right here, before any post. The finish tail then never
    /// waits the two serial probe parses (dll32 stream-mt8's finish settle
    /// wait measured 35 ms, jobdecomp 2026-10-30). A narrow head keeps the
    /// donation (see [`Self::post_donation`]): the shrink classes are the
    /// probe's own, and their bytes ride the measured verdict.
    fn stage_probe(&mut self) {
        self.probe_pending = false;
        debug_assert_eq!(self.job_start, 0);
        debug_assert_eq!(self.buf_base, 0);
        debug_assert!(self.pos >= reach_probe::PROBE_SPAN as u64);
        if head_predicts_keep(&self.input()[..reach_probe::PROBE_SPAN]) {
            self.engage_midsize_capture();
            self.reserve_decided();
            return;
        }
        self.post_donation();
    }

    /// Post the probe's keep-side donation (see [`reach_probe`],
    /// `donate_span`): a pool worker runs job zero's first span blocks
    /// through the job machinery and parks the verdict, while the pump
    /// keeps filling the buffer — only a keep-side parse's worth of work
    /// runs at all, and it overlaps the pump instead of stalling it. The
    /// verdict is consumed lazily wherever the schedule needs it (see
    /// `resolve_probe`). Nothing else may post while the probe is pending,
    /// so the donated head still sits at the buffer's start; the donation
    /// counts in `n_incomplete`, so buffer recycling waits it out.
    fn post_donation(&mut self) {
        debug_assert_eq!(self.job_start, 0);
        debug_assert_eq!(self.buf_base, 0);
        debug_assert!(self.pos >= reach_probe::PROBE_SPAN as u64);
        self.ensure_workers();
        // The donation owns its head: no buffer view is held, so the pump's
        // wrap/growth never waits on it (a shrink-class verdict trails the
        // pump by a whole keep-side parse — gating buffer growth on it
        // would stall the pump behind the very work the donation was meant
        // to hide).
        let head: Arc<[u8]> = Arc::from(
            self.input()[..reach_probe::PROBE_SPAN]
                .to_vec()
                .into_boxed_slice(),
        );
        let done = || core::sync::atomic::AtomicBool::new(false);
        // The donated span must parse exactly as the kept frame's job zero
        // would: the mid-size capture's arming when the capture engages
        // (the same gates and predicate `engage_midsize_capture` flips the
        // jobs with — the fixed-grid gate included, so an open-ended
        // frame (hint or not) donates a Job-armed span — evaluated on the
        // same head bytes), the stock job arming otherwise. A Job-armed
        // span in the capture's window band would parse without LDM (the
        // clamped window sits below the `Job` bar) and job zero's bytes
        // would diverge from the undonated schedule.
        let arming = if matches!(self.grid, JobGrid::Fixed(_))
            && chain_capture_band(self.level, self.shape, &head, self.ldm_mode).is_some()
        {
            LdmArming::JobPrefix
        } else {
            LdmArming::Job
        };
        let keep = Arc::new(Job {
            level: self.level,
            choice: ReachChoice::Keep,
            bt_domain: BtDomain::Far,
            opt_fill: OptStripFill::Ring,
            bal_head: None,
            dict: None,
            shape: self.shape,
            ldm_mode: self.ldm_mode,
            head: Some(head.clone()),
            kind: JobKind::DonateKeep {
                arming,
                outcome: Mutex::new(None),
                done: done(),
            },
        });
        let shrink = Arc::new(Job {
            level: self.level,
            choice: ReachChoice::Keep,
            bt_domain: BtDomain::Far,
            opt_fill: OptStripFill::Ring,
            bal_head: None,
            dict: None,
            shape: self.shape,
            ldm_mode: self.ldm_mode,
            head: Some(head),
            kind: JobKind::DonateShrink {
                outcome: Mutex::new(None),
                done: done(),
            },
        });
        {
            let mut inner = self.shared.inner.lock().unwrap();
            inner.queue.push_back(keep.clone());
            inner.queue.push_back(shrink.clone());
        }
        self.probe_wait = Some((keep, shrink));
        self.shared.wake.notify_all();
    }

    /// Settle the reach decision at a flush/finish boundary: a frame that
    /// never cleared the staging gate keeps the stock reach (the schedule's
    /// pure-function property — the verdict was never taken), and a posted
    /// donation is waited out and applied. `finishing` marks the frame's
    /// last tail: no append can follow it, so the decided schedule's
    /// buffer re-reserve is skipped there (a pure realloc+copy of the
    /// whole live buffer with nothing left to feed it).
    fn settle_probe(&mut self, finishing: bool) {
        if self.probe_pending {
            self.probe_pending = false;
            if !finishing {
                self.reserve_decided();
            }
        }
        if self.probe_wait.is_some() {
            self.resolve_probe(finishing);
        }
        // A flush or finish inside the fast-row capture's staging span
        // cancels it back to stock (the R20 semantics: the verdict was
        // never taken, so the schedule keeps its pure-function property).
        if self.fast_capture.stage_span().is_some() {
            self.fast_capture = FastCapture::Stock;
        }
    }

    /// Cancel the unpledged deep band's staging at a flush/finish boundary
    /// below the span (the never-taken verdict: the stock growing grid and
    /// bytes stand), then catch the posting loop up: the staging gate held
    /// every post, so posts the stock cadence had already made were
    /// deferred, and re-running them here — same absolute bounds, non-last
    /// — leaves the tail exactly the stock flush/finish shape (without the
    /// catch-up, a stream ending on a due epoch boundary would close
    /// through its last job instead of the empty closing block).
    fn cancel_deep_staging(&mut self) {
        if matches!(self.deep_ldm, DeepLdm::Pending) && self.deep_open_subject() {
            self.deep_ldm = DeepLdm::Off;
            self.post_ready();
        }
        if matches!(self.opt_feed, OptFeed::Pending)
            && self.pledged.is_none()
            && self.opt_open_feed_subject()
            && self.pos < self.opt_open_feed_stage()
        {
            self.opt_feed = OptFeed::Off;
            self.post_ready();
        }
    }

    /// Settle a pledged dictionary frame's mid-size capture engagement
    /// (R54): the plain frames engage inside the probe's Keep resolution,
    /// which dictionary frames never run — their choice is the forced
    /// Keep, so the engagement needs only its own evidence (the head
    /// block the bulk planner's screen reads), staged before any job can
    /// post (the fixed grid's first job end is a whole job size away).
    /// The engagement itself is the plain [`Self::engage_midsize_capture`]:
    /// the pinned bulk capture lattice plus [`LdmArming::JobPrefix`] for
    /// the jobs>0 strips — pure source functions, the seed confined to
    /// job zero's owned window — so a pledged dict stream stays
    /// byte-identical to the bulk dict frame on the armed band. A
    /// flush/finish below the staging span cancels to the stock grid (the
    /// never-taken-verdict rule, `settle_probe`'s own).
    fn settle_dict_capture(&mut self) {
        if !self.dict_capture_pending {
            return;
        }
        self.dict_capture_pending = false;
        if self.pos < MAX_BLOCK_SIZE as u64 || self.buf_base != 0 {
            return;
        }
        self.engage_midsize_capture();
    }

    /// Consume the donation's verdict: a shrunk frame re-grids from offset
    /// zero with the shrunk history strip and the job floor it implies
    /// (job zero parses undonated, from a pooled state), a kept frame parks
    /// the donated state and prefix for job zero's continuation. Every
    /// outcome re-reserves the decided schedule's working scale (the
    /// pending reserve covers only the head).
    fn resolve_probe(&mut self, finishing: bool) {
        let Some((keep_job, shrink_job)) = self.probe_wait.take() else {
            return;
        };
        // Wait both sides out (they hold no buffer views and do not count
        // in n_incomplete, so the quiesce-based waits cannot see them). An
        // aborted task lands done without an outcome, and the unwind
        // resumes below.
        while !keep_job.is_done() {
            if matches!(self.wait_donation(&keep_job), WaitOutcome::Poisoned) {
                // The queued donation is the same hostage a drain's queued
                // job is: workers stop claiming under the poison flag, so
                // the verdict never lands and this wait would spin on the
                // instant poison return.
                self.surface_poison();
            }
        }
        while !shrink_job.is_done() {
            if matches!(self.wait_donation(&shrink_job), WaitOutcome::Poisoned) {
                self.surface_poison();
            }
        }
        let keep = match &keep_job.kind {
            JobKind::DonateKeep { outcome, .. } => outcome.lock().unwrap().take(),
            _ => unreachable!("probe_wait holds the donation tasks"),
        };
        let shrink = match &shrink_job.kind {
            JobKind::DonateShrink { outcome, .. } => outcome.lock().unwrap().take(),
            _ => unreachable!("probe_wait holds the donation tasks"),
        };
        let (Some(keep), Some(shrink)) = (keep, shrink) else {
            self.surface_poison();
            return;
        };
        // The verdict runs here on the pump: its feedback escalation (the
        // contested band only) reuses this thread's pooled probe driver,
        // warm across encoders.
        let choice = reach_probe::decide_donated(
            keep.keep_bits,
            shrink,
            &self.input()[..reach_probe::PROBE_SPAN],
            self.level,
            self.shape,
        );
        self.choice = choice;
        if choice == ReachChoice::Shrink {
            crate::encoding::mt::return_donation_state(keep.donation.state);
            self.overlap = reach_probe::SHRINK_REACH;
            self.grid_overlap = self.grid_overlap.min(reach_probe::SHRINK_REACH);
            if let JobGrid::Fixed(_) = self.grid {
                let n = self.pledged.expect("the gate saw a pledge");
                self.grid = JobGrid::Fixed(job_size_for(n, self.workers, self.overlap));
            }
        } else {
            let arming = keep.arming;
            self.donation = Some(keep.donation);
            self.engage_midsize_capture();
            // Pairing invariant: the capture's jobs and the donated job
            // zero arm alike (see `post_donation`, the same predicate on
            // the same head bytes).
            debug_assert_eq!(
                self.job_ldm == LdmArming::JobPrefix,
                arming == LdmArming::JobPrefix,
                "the capture's jobs and the donated job zero must arm alike"
            );
        }
        // Nothing else is in flight at this point (nothing posts while the
        // verdict is unconsumed and the donation tasks just completed), so
        // the growth below needs no quiesce wait. The finish tail skips
        // it: no append can follow a finish (see `settle_probe`).
        if !finishing {
            self.reserve_decided();
        }
    }

    /// A pledged keep-class frame whose source-clamped window lands in the
    /// bulk chain-row capture's class (`prefix_ldm_window`) re-grids onto
    /// that capture: reach-based job size (the whole-window strip would
    /// floor the frame at one job and idle the workers), whole-window
    /// strips (the overlap is the clamped window) and
    /// [`LdmArming::JobPrefix`] — the clamped window sits below the `Job`
    /// bar, so without the flip the far class disarms and the pledged
    /// stream pays a chain-only parse where bulk-mt captures it (dll32:
    /// 5,460,884 vs 4,390,255, a 24% gap against the pledged-equals-bulk
    /// contract). Both bands run the bulk schedule for the same frame:
    /// the mid-size band's whole-prefix strips need no build, while the
    /// full-window band arms the stream-side publisher ([`LdmChain`]) —
    /// the bulk `build_ldm_prefix_chain` restructured onto the pump — so
    /// the above-boundary jobs adopt its snapshots exactly as the bulk
    /// adopters do. The donated job zero arms with the same predicate
    /// (see `post_donation`), so the continuation parses as the
    /// capture's own job zero would.
    fn engage_midsize_capture(&mut self) {
        if !matches!(self.grid, JobGrid::Fixed(_)) {
            return;
        }
        // An explicit Disable stands the capture lattice down inside the
        // canonical predicate (the bulk dispatch's own stance): the stock
        // grid and `Job` arming stay.
        let head = &self.input()[..self.input_len().min(MAX_BLOCK_SIZE as usize)];
        let Some(band) = chain_capture_band(self.level, self.shape, head, self.ldm_mode) else {
            return;
        };
        let window = band.window();
        let reach = MatchGeneratorDriver::strip_for_choice(
            self.level,
            self.shape,
            self.choice,
            BtDomain::Far,
        );
        // The bulk capture's grid is pinned (see `mt::capture_grid`):
        // worker-independent, so the pledged stream re-grids onto the
        // same lattice the bulk path runs and the two stay byte-identical
        // at every worker count.
        let n = self.pledged.expect("the capture gate checked the pledge");
        let job_size = capture_job_size(n, reach as usize);
        // The windowed band mirrors the bulk plan whole (the grid gate
        // included — `windowed_plan_constants` is `capture_grid`'s own
        // `prefix_last_job` bar): a frame the plan cannot grid keeps the
        // stock schedule on both paths.
        let chain = if let CaptureBand::Windowed { .. } = band {
            match windowed_plan_constants(n.div_ceil(job_size as u64), job_size as u64, window) {
                Some((med, stop, cadence)) => {
                    let mut state = take_pooled_state();
                    // The take reset clears the switch to Auto; re-reset
                    // with the frame's so the walk fills exactly as the
                    // bulk build does (its own `take_slice_state` +
                    // reset pair), then the build's fresh LDM start.
                    reset_slice_state_mode(
                        &mut state,
                        self.level,
                        self.shape,
                        ReachChoice::Keep,
                        LdmArming::JobPrefix,
                        self.ldm_mode,
                    );
                    state.matcher.prefill_window(&[], 0);
                    Some(LdmChain {
                        state,
                        med,
                        stop,
                        cadence,
                        publishes: Vec::new(),
                        upto: 0,
                        next_pub: med,
                        done: false,
                        parked: None,
                        staged: Vec::new(),
                    })
                },
                None => return,
            }
        } else {
            None
        };
        // The capture's jobs borrow the window as their strips: the span
        // widens from the stock strip to the clamped window, the bulk
        // dispatch's own `capture_window` fold of `job_overlap`.
        self.overlap = window as usize;
        self.grid = JobGrid::Fixed(job_size);
        self.job_ldm = LdmArming::JobPrefix;
        self.ldm_chain = chain;
    }

    /// Resolve the fast-row capture's staging verdict (see
    /// [`FastCapture`]) and engage the capture when the frame's own
    /// evidence arms it: the far window becomes the job strip and the
    /// declared window, the grid re-pins onto the bulk capture lattice
    /// (worker-independent) and the jobs flip to [`LdmArming::JobPrefix`]
    /// — the schedule the bulk planner runs the same frame on, so the
    /// pledged stream is byte-identical to the bulk mt output at every
    /// worker count. Runs with nothing posted (the staging gate held
    /// every post, so `job_start` and `buf_base` sit at zero and no
    /// frozen view exists) and the header unemitted.
    fn resolve_fast_capture(&mut self) {
        let span = self
            .fast_capture
            .stage_span()
            .expect("the staging gate resolves a pending capture only");
        debug_assert_eq!(self.job_start, 0);
        debug_assert_eq!(self.buf_base, 0);
        // The mid band's verdict is the far screen over the staged sample
        // (the same sample the ST core and the bulk planner screen, so
        // every entry reaches the same decision); the full band arms on
        // geometry — the span-independent call — leaving the collision
        // screen to the schedule helper below. The open form takes the
        // verdict directly: no declared length exists to band-check (the
        // ST unpledged entry's own rule), and the accept subsumes the
        // capture grid's collision screen (the pledged mid band's own
        // exemption — the twin evidence is strictly stronger).
        let window = match self.fast_capture {
            FastCapture::Screen { open: true } => (far_screen::frame_arming(&self.input()[..span])
                == LdmArming::FrameScreened)
                .then_some(LDM_FULL_WINDOW as u64),
            FastCapture::Screen { open: false } => {
                far_screen::mt_capture_window(self.level, self.shape, &self.input()[..span])
            },
            _ => far_screen::mt_capture_window(self.level, self.shape, &[]),
        };
        self.fast_capture = FastCapture::Stock;
        let Some(window) = window else {
            return;
        };
        let (grid, med) = match self.pledged {
            Some(n) => {
                let head = &self.input()[..self.input_len().min(MAX_BLOCK_SIZE as usize)];
                let Some((job_size, med)) = fast_capture_schedule(
                    n,
                    self.level,
                    self.shape,
                    self.choice,
                    head,
                    window,
                    self.ldm_mode,
                ) else {
                    return;
                };
                (JobGrid::Fixed(job_size), med)
            },
            // The open-length lattice (see [`JobGrid::Capture`]): pinned
            // absolute-offset boundaries, keyed on the worker count for
            // the `[52, 68)` split and free of the write cadence. The
            // median boundary is zero — below the window bar the SelfFill
            // split's two arms are byte-identical, so the cheap one (the
            // scan-domain dense fill) serves every nonzero job.
            None => (JobGrid::Capture, 0),
        };
        self.overlap = window as usize;
        self.grid = grid;
        self.job_ldm = LdmArming::JobPrefix;
        self.fast_capture = FastCapture::Engaged { med };
        // The open band's jobs start at absolute offsets inside the window,
        // so each fills the whole frame prefix and the nested fills share
        // one continuous walk (see [`LdmPrefixWalk`]). The pledged lattice
        // keeps its plan's own publishes.
        if self.pledged.is_none() {
            self.fast_prefix = Some(Arc::new(SharedPrefixWalk {
                inner: Mutex::new(self.build_fast_prefix()),
                ready: Condvar::new(),
                fill_lanes: crate::encoding::ldm::prefix_walk_lanes(self.workers as usize),
                ticket_starts: Mutex::new(Vec::new()),
                scan_gate: Mutex::new(()),
            }));
        }
        // The header re-serializes with the far window before any byte of
        // it left (the staging gate held every emit): the bulk mt form —
        // windowed, W26 — with the FCS exactly when a pledge declared it,
        // so an armed pledged stream and the bulk frame agree byte for
        // byte, and an armed open stream carries the ST armed form. A
        // dictionary frame keeps its header dictID — the construction-time
        // resolution (a suppressed id stays suppressed) — and folds the
        // declared window with the construction-time src+dict clamp (the
        // far window exceeds every plain fast-row window, so plain bytes
        // never move).
        let header = FrameHeader {
            frame_content_size: self.pledged,
            single_segment: false,
            content_checksum: self.checksum,
            dictionary_id: self.header_dict_id,
            window_size: Some(window.max(Self::header_window(
                self.level,
                self.shape,
                self.dict.as_deref(),
            ))),
        };
        self.header.clear();
        header.serialize(&mut self.header);
        self.reserve_decided();
    }

    /// Resolve the far-class screen once per frame (see [`FarClass`]).
    /// Runs only after the probe machinery settles (`post_job` and
    /// `run_inline_job` entry — never inside `build_spf`, which overlaps
    /// the donation wait), so the mid-size capture's `JobPrefix` flip has
    /// already happened and cannot be overwritten. Two gates must both
    /// reject the far class: the head screen (`ldm_head_parses`, the
    /// bulk planner's own — a wide alphabet with a repeat at the head
    /// keeps the stock strip outright), then the far-repeat veto over
    /// exactly the span the first post's strips index, clamped at the
    /// first post's grid line so a write overshoot cannot widen it — a
    /// head whose repeats live beyond the reach (shadowed near-periodic
    /// classes like tiled text) passes the first gate but must not pay
    /// for strips until the span shows the class dominating it. A wrapped
    /// buffer (frame head gone) or a short-of-span resolve keeps the
    /// stock strip.
    ///
    /// An explicit `Disable` starts the frame far-dead without running
    /// either screen: no job parses LDM under the mode, so the strip's
    /// beyond-reach history has no reader by decree. Its cap follows the
    /// frame storage exactly as the screened class's does.
    fn resolve_far_class(&mut self) {
        if !matches!(self.far_class, FarClass::Pending) {
            return;
        }
        self.far_class = FarClass::Alive;
        let disabled = self.ldm_mode == crate::LdmMode::Disable;
        if !disabled
            && (self.job_ldm != LdmArming::Job
                || self.choice == ReachChoice::Shrink
                || !MatchGeneratorDriver::spf_strip_fill(self.level, self.shape)
                || self.buf_base != 0)
        {
            return;
        }
        // The frame storage's verdict resolves with the class: the dead
        // class caps the strips at that verdict's search domain (see
        // `strip_span`), and no strip may be borrowed before it.
        let strip_reach = if self.buf_base == 0 {
            self.dead_strip_reach()
        } else {
            self.chain_strip_reach()
        };
        if disabled || self.far_screens_dead(self.choice) {
            self.far_class = FarClass::Dead { strip_reach };
            self.job_ldm = LdmArming::FarDead;
        }
    }

    /// The search domain of the frame storage a job parses, read from the
    /// same verdict [`Self::frame_bal_head`] hands it.
    fn dead_strip_reach(&mut self) -> usize {
        self.frame_bal_head();
        match self.bal_store {
            FrameBalStore::Row(_) => BALANCED_ROW_REACH,
            FrameBalStore::Pending | FrameBalStore::Chain => self.chain_strip_reach(),
        }
    }

    /// The chain row's search domain at the frame's own class: the reach
    /// a frame whose storage verdict is unreadable keeps.
    fn chain_strip_reach(&self) -> usize {
        MatchGeneratorDriver::strip_for_choice(
            self.level,
            self.shape,
            self.choice,
            self.bt_domain.unwrap_or(BtDomain::Far),
        ) as usize
    }

    /// Whether the frame is an unpledged deep-band subject (see
    /// [`DEEP_LDM_STAGE_SPAN`]): an open growing-grid frame whose shape
    /// already resolves the class window — the strategy, LDM capability
    /// and mid-size bar of `deep_ldm_window`, so a small length hint or a
    /// forced window keeps the stock schedule — under every mode but an
    /// explicit `Disable`. Dictionary frames stage nothing (their job zero
    /// is the dictionary seed, which the capture classes never touch) and
    /// neither do pledged frames, whose fixed grid resolves at the first
    /// post directly.
    fn deep_open_subject(&self) -> bool {
        UNPLEDGED_DEEP_BAND.load(Ordering::Relaxed)
            && self.pledged.is_none()
            && matches!(self.grid, JobGrid::Growing)
            && self.dict.is_none()
            && self.ldm_mode != crate::LdmMode::Disable
            && MatchGeneratorDriver::deep_ldm_window(self.level, self.shape, self.choice).is_some()
    }

    /// Resolve the deep tree rows' windowed-LDM engagement once per frame
    /// (see `mt::deep_ldm_band`): the resolving site already carries the
    /// whole first job plus its strip staged — the pledged fixed grid at
    /// its first post, the open frame once the staging span buffered (a
    /// flush or finish below the span cancels first, see
    /// `cancel_deep_staging`) —
    /// so the head block the predicate screens is long since buffered and
    /// the verdict is a pure function of the input whatever the write
    /// cadence. The engagement widens `overlap` (the buffer retention and
    /// the job views follow it) and flips the jobs' prefill. The open
    /// frame re-grids from offset zero (nothing had posted) onto the
    /// pinned bulk job size, so the armed open bytes are worker- and
    /// length-independent. The dense-long binary head class
    /// (`bt_domain_class`'s `BtDomain::DenseCompare` class) arms the open
    /// serial LDM feed instead of per-job windowed fills; the other deep
    /// classes and the pledged arm keep the per-job windowed schedule and
    /// the bulk frame.
    fn resolve_deep_ldm(&mut self) {
        if !matches!(self.deep_ldm, DeepLdm::Pending) {
            return;
        }
        self.deep_ldm = DeepLdm::Off;
        // The frame head must still be the buffer's own: resolving at the
        // first post (or a never-posted inline job zero) keeps buf_base at
        // zero, and any later site would read a wrapped buffer.
        if self.job_start != 0 || self.buf_base != 0 {
            return;
        }
        let head = &self.input()[..self.input_len().min(MAX_BLOCK_SIZE as usize)];
        let Some(window) = deep_ldm_band(self.level, self.shape, self.choice, head, self.ldm_mode)
        else {
            return;
        };
        let dense_binary = bt_domain_class(head) == BtDomain::DenseCompare;
        if self.pledged.is_some() {
            if !matches!(self.grid, JobGrid::Fixed(_)) {
                return;
            }
        } else if self.deep_open_subject() && self.pos >= DEEP_LDM_STAGE_SPAN {
            // The open frame arms only on its staged length evidence (the
            // span of [`DEEP_LDM_STAGE_SPAN`], checked here as well as at
            // the staging gate so no other call site can arm a below-span
            // frame), then re-grids onto the pinned bulk job size
            // (`btlazy_job_size` at the stock strip, the search domain the
            // constructor set before the widening below), tiling absolute
            // offsets from zero, worker- and length-independent like every
            // capture lattice.
            self.grid = JobGrid::Fixed(btlazy_job_size(self.overlap));
        } else {
            return;
        }
        self.overlap = window as usize;
        self.deep_ldm = DeepLdm::Engaged;
        if self.pledged.is_none() && dense_binary {
            let reach = MatchGeneratorDriver::strip_for_choice(
                self.level,
                self.shape,
                self.choice,
                BtDomain::DenseCompare,
            );
            self.feed = Some(SerialLdmFeed::new_open(window, reach));
        }
        self.reserve_decided();
    }

    /// Whether this job keeps the cold windowed start on the open
    /// dense-binary deep feed: job zero has no history to fill, so the
    /// feed's first publish only delays it; every later job takes the
    /// published span.
    fn deep_feed_windowed_job0(&self, start: u64) -> bool {
        start == 0 && self.feed.is_some() && matches!(self.deep_ldm, DeepLdm::Engaged)
    }

    fn opt_open_feed_stage(&self) -> u64 {
        (self.grid_overlap as u64).max(MAX_BLOCK_SIZE as u64) + 1
    }

    fn opt_open_feed_subject(&self) -> bool {
        self.pledged.is_none()
            && self.dict.is_none()
            && self.ldm_mode == crate::LdmMode::Auto
            && matches!(self.level.as_i32(), 16..=19)
            && MatchGeneratorDriver::opt_row(self.level, self.shape)
            && matches!(self.fast_capture, FastCapture::Stock)
            && matches!(self.grid, JobGrid::Growing | JobGrid::Fixed(_))
            && !matches!(self.deep_ldm, DeepLdm::Engaged)
    }

    /// Resolve the opt family's serial-LDM feed once per frame (see
    /// `mt::opt_ldm_feed_band`): the pledged twin of the bulk dispatch's
    /// arming resolves at the first post, and the open growing-grid arm
    /// stages the frame head to one grid strip plus one byte (every
    /// stream reaching that span has at least two jobs) before resolving
    /// over the staged head, so both verdicts are pure functions of the
    /// input. The bars mirror the bulk side's — more than one job (a
    /// single job already runs the frame-continuous LDM of a frame start)
    /// and no dictionary (its job zero is the seed job) — plus the
    /// stream's own: for buffered pledged feeds the pledge plus slack must
    /// fit the accumulate buffer's cap (the walk's span is the buffer, and
    /// the decided reserve then holds the whole stream); the open arm's
    /// content key admits only the dense-long binary head class (the
    /// `BtDomain::DenseCompare` class, not the sparse-wide tiled
    /// prose class and not the Far repeat class, which keeps its per-job
    /// LDM for the within-ring mass the feed's retain bar drops), and its
    /// wrapped buffer carries the feed's full window
    /// behind the published extent (`movable_lo`). The retain bar is the
    /// consumer's dense tree ring (see `opt_ldm_feed_reach`), so row 17's
    /// 4 to 8 MiB near band publishes from the frame-continuous pass, and
    /// a job whose published span carries no candidate keeps the per-job
    /// model (see `post_job`), holding the near-band coverage a
    /// dense-local-only head would otherwise lose. An owned source is
    /// resident for the frame's lifetime by construction — no buffer, no
    /// recycle — so the cap keys on the feed shape and not the pledge: a
    /// resident-source frame past the cap arms the feed and walks the
    /// owned view. The engagement widens `overlap` to the row window (the
    /// R95 widened adoption) and the jobs' published spans replace the
    /// per-job LDM restart, so the pledged stream keeps matching the bulk
    /// frame byte for byte on the class and the open dense binary stream
    /// closes the same far-class byte and parse gap. The grid geometry
    /// keeps its own `grid_overlap`, so the window widening never re-cuts
    /// the Growing epochs.
    fn resolve_opt_feed(&mut self) {
        if !matches!(self.opt_feed, OptFeed::Pending) {
            return;
        }
        if self.pledged.is_none() && !self.opt_open_feed_subject() {
            self.opt_feed = OptFeed::Off;
            return;
        }
        if self.pledged.is_none() && self.pos < self.opt_open_feed_stage() {
            return;
        }
        let Some(n) = self.pledged else {
            if self.job_start != 0 || self.buf_base != 0 {
                self.opt_feed = OptFeed::Off;
                return;
            }
            if self.input_len() < MAX_BLOCK_SIZE as usize {
                return;
            }
            if let JobGrid::Fixed(size) = self.grid
                && self.pos <= size as u64
            {
                self.opt_feed = OptFeed::Off;
                return;
            }
            // Length-free content key for the open arm: only the dense-long
            // binary head class arms (the `BtDomain::DenseCompare` class —
            // dll-class heads).
            // The sparse-wide tiled prose class takes the grid pin instead,
            // and the Far repeat class keeps its per-job LDM, which serves
            // the within-ring match mass the feed's retain bar drops.
            let head = &self.input()[..self.input_len().min(BT_DOMAIN_DENSE_SPAN)];
            if bt_domain_class(head) != BtDomain::DenseCompare {
                self.opt_feed = OptFeed::Off;
                return;
            }
            let head = &self.input()[..self.input_len().min(MAX_BLOCK_SIZE as usize)];
            let Some(window) =
                opt_ldm_feed_band(self.level, self.shape, self.choice, head, self.ldm_mode)
            else {
                self.opt_feed = OptFeed::Off;
                return;
            };
            let reach = MatchGeneratorDriver::opt_ldm_feed_reach(
                self.level,
                self.shape,
                self.choice,
                BtDomain::Far,
            );
            self.feed = Some(SerialLdmFeed::new_open(window, reach));
            self.overlap = window as usize;
            self.opt_feed = OptFeed::Engaged;
            self.reserve_decided();
            return;
        };
        // The whole stream must stay resident under the buffer feeds: the
        // decided reserve covers a pledge at or below the cap with no
        // recycle point left.
        if self.owned.is_none() && n.saturating_add(64 * 1024) > BUF_CAP_MAX as u64 {
            self.opt_feed = OptFeed::Off;
            return;
        }
        let JobGrid::Fixed(size) = self.grid else {
            self.opt_feed = OptFeed::Off;
            return;
        };
        if self.dict.is_some()
            || self.job_start != 0
            || self.buf_base != 0
            || n.div_ceil(size as u64) <= 1
        {
            self.opt_feed = OptFeed::Off;
            return;
        }
        // The head screen must read the frame's whole first block exactly
        // as the bulk planner's does: resolving off a short buffer would
        // screen a different sample. An armed frame is multi-job, so the
        // block is long since smaller than the pledge; staying `Pending`
        // off a short buffer is fine, the resolving sites run again.
        if self.input_len() < MAX_BLOCK_SIZE as usize {
            return;
        }
        self.opt_feed = OptFeed::Off;
        let head = &self.input()[..self.input_len().min(MAX_BLOCK_SIZE as usize)];
        let Some(window) =
            opt_ldm_feed_band(self.level, self.shape, self.choice, head, self.ldm_mode)
        else {
            return;
        };
        // The retain's bar is the consumer's dense tree domain (one ring),
        // the same bar the bulk gate filters with, captured before the
        // widening below.
        let reach = MatchGeneratorDriver::opt_ldm_feed_reach(
            self.level,
            self.shape,
            self.choice,
            BtDomain::Far,
        );
        self.feed = Some(SerialLdmFeed::new(window, reach, n));
        self.overlap = window as usize;
        self.opt_feed = OptFeed::Engaged;
        self.reserve_decided();
    }

    /// Advance the engaged feed over the buffered bytes before any post
    /// reads a span: jobs post only once their bytes are complete, so
    /// the publication always covers the job being posted and a worker
    /// never waits on the feed. `upto` is the input extent the caller
    /// needs published — the covering chunk of the job being posted
    /// (`feed_cover`), or the whole buffered extent at a tail — so a
    /// resident-source frame generates one job's worth at a time instead
    /// of the whole input at the first post.
    fn advance_feed(&mut self, upto: u64) {
        if self.feed.is_none() {
            return;
        }
        #[cfg(feature = "job_trace")]
        let trace_feed = std::time::Instant::now();
        // Disjoint field borrows: the state mutates while the input
        // only reads.
        let Self {
            feed,
            owned,
            buf,
            buf_base: buf_base_ref,
            pos,
            ..
        } = self;
        let feed = feed.as_mut().expect("checked above");
        let (input, buf_base) = match owned {
            Some(view) => (Self::view_bytes(view), 0u64),
            None => (buf.as_slice(), *buf_base_ref),
        };
        feed.advance(input, buf_base, upto.min(*pos));
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_feed_gen(trace_feed);
    }

    /// Advance the windowed chain's publisher over the buffered bytes
    /// (see [`LdmChain`]): segments walk the bulk build's freeze lattice,
    /// probing for each freeze before running the inserted fill, and the
    /// walk parks when the buffered data runs short of the next freeze.
    /// `done` lands exactly where the bulk build's own terminal `None`
    /// does, at its scan extent (`stop + SPF_SEG` clamped at the pledge).
    fn advance_ldm_chain(&mut self) {
        if self.ldm_chain.is_none() {
            return;
        }
        #[cfg(feature = "job_trace")]
        let trace_chain = std::time::Instant::now();
        // Disjoint field borrows: the chain mutates while the input only
        // reads.
        let Self {
            ldm_chain,
            owned,
            buf,
            buf_base,
            pos,
            pledged,
            ..
        } = self;
        let Some(chain) = ldm_chain.as_mut() else {
            return;
        };
        if chain.done {
            return;
        }
        if let Some((at, span)) = chain.parked
            && *pos < at + span.max(SPF_SEG)
        {
            return;
        }
        let input = match owned {
            Some(view) => Self::view_bytes(view),
            None => buf.as_slice(),
        };
        // The bulk build's scan extent (`build_ldm_prefix_chain`'s own
        // `cap`): the walk never reads past it, and the terminal `None`
        // verdict needs the whole extent buffered.
        let cap = (chain.stop + SPF_SEG).min(pledged.expect("the chain engages a pledged frame"));
        while chain.upto < chain.stop {
            let soft = (chain.upto + SPF_SEG).min(chain.stop);
            let end = (*pos).min(cap);
            if end < soft {
                // The next freeze lies at or beyond `soft`, so a probe
                // of a shorter span cannot find it: wait for the buffer
                // to reach it (this also parks the walk between the
                // pump's fine-cadence steps without a probe).
                break;
            }
            debug_assert!(chain.upto >= *buf_base);
            let data = &input[..(end - *buf_base) as usize];
            let from = chain.upto - *buf_base;
            let sought =
                chain
                    .state
                    .matcher
                    .ldm_seek_freeze(&mut chain.staged, data, *buf_base, from, soft);
            if let Some(freeze) = sought {
                chain.parked = None;
                chain
                    .state
                    .matcher
                    .ldm_insert_splits(data, *buf_base, &chain.staged);
                chain.upto = freeze;
                if chain.upto >= chain.next_pub && chain.upto <= chain.stop {
                    chain
                        .publishes
                        .push(Arc::new(chain.state.matcher.ldm_snapshot(chain.upto)));
                    chain.next_pub = chain.upto + chain.cadence;
                }
            } else if *pos >= cap {
                // The bulk build's terminal `None`: the walk is
                // done, and uncovered adopters take its fallback.
                chain.done = true;
                break;
            } else {
                // The data runs short of the next freeze: the probe
                // consumed nothing, so wait for the buffer to grow
                // past the scanned span before re-probing (see
                // [`LdmChain`]).
                chain.parked = Some((*pos, end - chain.upto));
                break;
            }
        }
        if chain.upto >= chain.stop {
            chain.done = true;
            chain.parked = None;
        }
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_chain_pub(trace_chain);
    }

    /// The windowed chain's share for the job starting at `start` (the
    /// caller checked `start > med`): the first publish covering its
    /// window base — the adoption's byte-invariant class, and a fixed
    /// element of the deterministic publish list, so the pick cannot
    /// read posting cadence. When no publish covers the base the done
    /// fallback serves (the bulk `wait_ldm_snapshot`'s own: the newest
    /// publish at or below the start, or the cold fill when none
    /// exists); the post gate guarantees the covered-or-done shape on
    /// the steady path, while a flush's inline tail job — which the
    /// caller runs immediately — takes the fallback at whatever the
    /// walk reached, a cadence-keyed pick on the flush-keyed bytes a
    /// flush already re-grids.
    /// The engaged fast capture's job share (see [`FastCapture`]): a job
    /// above the median takes the prefix walk (see [`LdmPrefixWalk`]) and
    /// cold-fills otherwise; the deep rows' engaged schedule keeps its own
    /// arm. `assign_ticket` is true for a posted job (the walk's ordered
    /// consumer) and false for a flush's inline tail, which cold-fills.
    fn fast_share(&mut self, start: u64, assign_ticket: bool) -> JobSpfStream {
        if matches!(self.deep_ldm, DeepLdm::Engaged) {
            return JobSpfStream::Windowed;
        }
        match &self.fast_capture {
            FastCapture::Engaged { med } if start > *med => match &self.fast_prefix {
                Some(walk) if assign_ticket => {
                    let ticket = self.fast_prefix_ticket;
                    self.fast_prefix_ticket += 1;
                    walk.record_ticket_start(start);
                    JobSpfStream::FastPrefix(walk.clone(), ticket)
                },
                _ => JobSpfStream::Windowed,
            },
            _ => JobSpfStream::None,
        }
    }

    fn chain_snapshot(&self, start: u64) -> JobSpfStream {
        let Some(chain) = &self.ldm_chain else {
            unreachable!("the caller checked the engagement");
        };
        let win_base = start.saturating_sub(self.overlap as u64);
        if let Some(snap) = chain.publishes.iter().find(|s| s.upto >= win_base) {
            return JobSpfStream::WindowedSnap(snap.clone());
        }
        match chain.publishes.iter().rev().find(|s| s.upto <= start) {
            Some(snap) => JobSpfStream::WindowedSnap(snap.clone()),
            None => JobSpfStream::Windowed,
        }
    }

    /// Start the fast open capture's prefix walk (see [`LdmPrefixWalk`]):
    /// the jobs' own reset and stock LDM start, so the walk indexes exactly
    /// the prefix a cold job fill would.
    fn build_fast_prefix(&mut self) -> LdmPrefixWalk {
        let mut state = take_pooled_state();
        // The take reset clears the LDM switch to Auto; re-reset with the
        // frame's so the walk fills as every job of the frame does.
        reset_slice_state_mode(
            &mut state,
            self.level,
            self.shape,
            self.choice,
            LdmArming::JobPrefix,
            self.ldm_mode,
        );
        state.matcher.prefill_window(&[], 0);
        LdmPrefixWalk {
            state,
            upto: 0,
            next_ticket: 0,
            gate: SharedGatePrefix::new(),
            gate_upto: 0,
        }
    }

    /// The far-class screens over the live buffer: the head engagement
    /// pass, then far-repeat dominance over the first job's span. Pure
    /// buffer functions of `(buf, overlap, reach)` — the verdict
    /// ([`Self::resolve_far_class`]) and the spf build's publication
    /// gate both run them, the latter under the Keep assumption (a
    /// Shrink verdict drops the plan, so the prediction never diverges
    /// from a verdict that could keep it: same buffer, same reach).
    fn far_screens_dead(&self, choice: ReachChoice) -> bool {
        let reach = MatchGeneratorDriver::strip_for_choice(
            self.level,
            self.shape,
            choice,
            self.bt_domain.unwrap_or(BtDomain::Far),
        ) as usize;
        if self.overlap <= reach
            || self.input_len() < reach_probe::PROBE_SPAN
            || ldm_head_parses(&self.input()[..reach_probe::PROBE_SPAN])
        {
            return false;
        }
        let span = self.input_len().min(self.job_end(0) as usize);
        !far_repeat_dominant(&self.input()[..span], reach)
    }

    /// The strip each job borrows and indexes: the level's overlap, capped
    /// when the far class is dead (see [`FarClass`]). The cap never feeds
    /// the schedule — job sizes and epochs stay derived from `overlap` —
    /// only the jobs' own history span and the buffer retention floor.
    fn strip_span(&self) -> usize {
        match self.far_class {
            FarClass::Dead { strip_reach } => self.overlap.min(strip_reach),
            FarClass::Pending | FarClass::Alive => self.overlap,
        }
    }

    /// The accumulate buffer's ceiling for this frame's schedule: a decided
    /// pledged fixed grid may reserve its whole extent (see
    /// [`PLEDGED_BUF_MAX`]), a hinted deep-row open stream inside one
    /// physical buffer takes [`HINTED_BUF_MAX`], every other schedule keeps
    /// [`BUF_CAP_MAX`].
    fn buf_max(&self) -> usize {
        match (&self.grid, self.pledged) {
            (JobGrid::Fixed(_), Some(_)) => PLEDGED_BUF_MAX,
            (_, None) => {
                hinted_single_pass_cap(self.overlap, self.shape.len).unwrap_or(BUF_CAP_MAX)
            },
            _ => BUF_CAP_MAX,
        }
    }

    /// Re-reserve the accumulate buffer for the decided schedule. Growth
    /// mid-stream is not free capacity: `make_space` may only grow at full
    /// quiescence (a realloc relocates the allocation under the resolved
    /// views incomplete jobs hold), so an undersized reserve turns the
    /// stream into buffer-sized waves — the pump parks behind the
    /// in-flight jobs' slowest straggler at every growth point and the
    /// not-yet-postable tail idles the workers after it (dll100
    /// stream-mt8 fastest: the engaged 96 MiB reserve stalled the pump
    /// 100 of 176 ms and left the last 16 MiB job running alone; the deep
    /// rows' Growing reserve serialized whole epochs the same way). A
    /// pledged stream reserves its exact extent (the whole stream fits,
    /// zero recycle points) up to [`PLEDGED_BUF_MAX`]. A hinted deep-row
    /// open stream that fits one physical buffer reserves [`HINTED_BUF_MAX`]
    /// and skips the first wrap copy and the retirement wait it gates;
    /// every other open stream reserves the cap, with the untouched tail
    /// costing address space only and the wrap recycle past it.
    fn reserve_decided(&mut self) {
        // The owned feed holds its whole source: nothing to reserve.
        if self.owned.is_some() {
            return;
        }
        // `saturating_add`: a u64::MAX-class pledge (compat's absurd
        // declarations) must not wrap the reserve to a near-zero want.
        let want = match (&self.grid, self.pledged) {
            (JobGrid::Fixed(_), Some(n)) => n.saturating_add(64 * 1024) as usize,
            (_, None) => self.buf_max(),
            _ => BUF_CAP_MAX,
        }
        .min(self.buf_max());
        if self.buf.capacity() < want {
            // The decided extent is exact: unlike `make_space`'s growth this
            // reserve needs no doubling, because the schedule is already final.
            let target = want;
            #[cfg(feature = "job_trace")]
            let live = self.buf.len();
            #[cfg(feature = "job_trace")]
            let g_t0 = std::time::Instant::now();
            self.buf.reserve_exact(target - self.buf.len());
            advise_hugepages(&self.buf);
            #[cfg(feature = "job_trace")]
            crate::encoding::job_trace::add_wloop_grow(g_t0, live);
            // A realloc copies only the live bytes: the new tail starts
            // uninitialized.
            self.init_len = self.buf.len();
        }
        self.prepare_spare();
    }

    /// Whether this frame can lap its buffer ceiling: an open stream names no
    /// extent, while a pledge inside the single-pass ceiling holds its whole
    /// stream and never wraps (see [`Self::reserve_decided`]).
    fn may_lap(&self) -> bool {
        self.pledged.is_none()
    }

    /// Park the spare generation a wrap's copy-on-swap moves the live tail
    /// into (see [`Self::wrap_generation`]) once, at the decided reserve, so
    /// the swap never allocates mid-stream. The pooled buffer arrives with
    /// the pages of the stream that owned it already faulted; a fresh one
    /// starts cold and the pool amortizes it from the next stream on. A
    /// hinted single-pass stream parks none: an overrun allocates one at the
    /// swap.
    fn prepare_spare(&mut self) {
        if self.spare.is_some()
            || self.owned.is_some()
            || !self.may_lap()
            || hinted_single_pass_cap(self.overlap, self.shape.len).is_some()
        {
            return;
        }
        let cap = self.buf_max();
        let (mut buf, init) = take_pooled_buf(cap);
        if buf.capacity() < cap {
            buf.reserve_exact(cap - buf.len());
            advise_hugepages(&buf);
        }
        // The length carries the pooled extent the stream that owned this
        // buffer already faulted in, so the swap's copy finds warm pages (a
        // fresh buffer starts cold; the pool amortizes it from the next
        // stream on).
        // SAFETY: [0, init) was initialized by the stream that owned the
        // buffer before it returned to the pool.
        unsafe { buf.set_len(init.min(buf.capacity())) };
        self.spare = Some(buf);
    }

    /// The wrap's copy-on-swap: the pump has lapped the buffer and must drop
    /// the dead prefix `[buf_base, keep)`, but the in-flight jobs hold frozen
    /// views into the bytes an in-place move would overwrite. The live tail
    /// `[keep, pos)` copies into the spare generation instead, the pump
    /// appends there, and the old generation retires behind its readers (see
    /// [`RetiredBuf`]). The pump pays a live-tail copy — 4.8 ms per 64 MiB —
    /// instead of the in-flight batch's straggler lag (1250 ms of the open
    /// dll400 l9 w16 write cell's 1636 ms wall). The readers reach below the
    /// copy source, so the retired allocation keeps the spans they cover and
    /// releases the rest to the kernel for the whole retirement
    /// ([`release_uncovered`]).
    fn wrap_generation(&mut self, keep: u64, drop_n: usize) {
        #[cfg(feature = "job_trace")]
        let r_t0 = std::time::Instant::now();
        let old_base = self.buf_base;
        let old_len = self.buf.len();
        let covered = self.frozen_coverage(old_base, old_len as u64);
        // A pending job whose view starts below `keep` loses the absolute
        // span its deferred payloads point at once the generation retires:
        // materialize what it already published (the old buffer is still in
        // place) and ask the rest to materialize before publishing.
        for job in &self.pending {
            if let JobKind::Encode { view_base, out, .. } = &job.kind
                && *view_base < keep
            {
                let mut slot = out.lock().unwrap();
                match slot.seg.take() {
                    Some(seg) => {
                        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
                        let mut owned = seg.into_owned(&self.buf, old_base);
                        #[cfg(debug_assertions)]
                        vec_poison::fill(&mut owned);
                        slot.seg = Some(OutSeg::Owned(owned));
                    },
                    None => slot.materialize = true,
                }
            }
        }
        let mut next = self.spare.take().unwrap_or_default();
        // The spare's length is its ever-initialized extent (see
        // `prepare_spare`); the copy below leaves every one of those bytes
        // initialized.
        let warm = next.len();
        next.clear();
        if next.capacity() < self.buf_max() {
            next.reserve_exact(self.buf_max() - next.len());
            advise_hugepages(&next);
        }
        next.extend_from_slice(&self.buf[drop_n..]);
        let live = next.len();
        let init_len = self.init_len.min(self.buf.capacity());
        let old = core::mem::replace(&mut self.buf, next);
        self.buf_base = keep;
        self.init_len = live.max(warm.min(self.buf.capacity()));
        let readers = self.pending.iter().map(Arc::downgrade).collect();
        if let Some(covered) = covered {
            let (head, tail) = uncovered_spans(old_base, old_len as u64, covered);
            release_uncovered(&old, head, tail);
        }
        self.retired.push(RetiredBuf {
            buf: old,
            init_len,
            readers,
        });
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_wloop_recycle(r_t0, live);
    }

    /// The absolute span the unfinished jobs' frozen views cover inside the
    /// generation `[base, base + len)`: a job reads exactly its
    /// `[view_base, view_base + src.end)` and nothing else, so this is the
    /// retired allocation's live part at a wrap and the spans outside it are
    /// dead (see [`Self::wrap_generation`]). A done job has read its view
    /// last, and a view below `base` belongs to an older generation, so
    /// neither holds this one's pages. `None` when no view reaches it, and
    /// when the census falls outside the generation entirely: the release
    /// derives its byte offsets from this pair, and a range the allocation
    /// does not own is never handed to `madvise`. Both ends clamp into the
    /// generation for the same reason.
    fn frozen_coverage(&self, base: u64, len: u64) -> Option<(u64, u64)> {
        let mut lo = u64::MAX;
        let mut hi = 0u64;
        for job in &self.pending {
            if job.is_done() {
                continue;
            }
            if let JobKind::Encode { src, view_base, .. } = &job.kind {
                if *view_base < base {
                    continue;
                }
                lo = lo.min(*view_base);
                hi = hi.max(*view_base + src.end as u64);
            }
        }
        let end = base + len;
        // A pair outside the generation cannot name a range the allocation
        // owns, so a bogus census retains rather than releasing everything.
        (lo <= hi && lo < end && hi > base).then(|| (lo.max(base), hi.min(end)))
    }

    /// Free every retired generation whose readers have finished: a job sets
    /// its `done` flag after its last read of the frozen view and nothing
    /// touches the view after that, so the reader set is the exact census. A
    /// freed generation becomes the spare (its pages are already faulted)
    /// unless one is parked, otherwise it returns to the buffer pool.
    fn reap_generations(&mut self) {
        let mut i = 0;
        while i < self.retired.len() {
            if !self.retired[i]
                .readers
                .iter()
                .all(|w| w.upgrade().is_none_or(|job| job.is_done()))
            {
                i += 1;
                continue;
            }
            let freed = self.retired.swap_remove(i);
            let mut buf = freed.buf;
            // SAFETY: [0, init_len) is initialized (the pump's zero-fill,
            // reads and the swap's copy) and the extent never exceeds the
            // capacity.
            unsafe { buf.set_len(freed.init_len.min(buf.capacity())) };
            if self.spare.is_none() {
                self.spare = Some(buf);
            } else {
                return_pooled_buf(buf);
            }
        }
    }

    /// End offset of the job starting at absolute offset `start`.
    fn job_end(&self, start: u64) -> u64 {
        match self.grid {
            JobGrid::Fixed(size) => start + size as u64,
            JobGrid::Growing => start + self.growing_epoch(start).1,
            // An off-lattice start (a flush-regridded job) ends on the
            // next boundary, so the lattice re-aligns at the flush point.
            JobGrid::Capture => Self::capture_boundary(start, self.workers),
        }
    }

    /// The next boundary above `start` on the [`JobGrid::Capture`]
    /// lattice: [`CAPTURE_OPEN_BOUNDS`] below the 16 MiB grid, then the
    /// fixed [`CAPTURE_JOB_CAP`] grid from [`CAPTURE_GRID_BASE`], with
    /// the worker-keyed cut at [`CAPTURE_SPLIT_OFFSET`] when the worker
    /// count reaches [`OPEN_CAPTURE_SPLIT_WORKERS`]. A pure function of
    /// the offset and the worker count: no buffered extent or write
    /// cadence reaches it, so the armed frame is deterministic at a fixed
    /// worker count.
    fn capture_boundary(start: u64, workers: u32) -> u64 {
        let mut next = if start < CAPTURE_GRID_BASE {
            *CAPTURE_OPEN_BOUNDS
                .iter()
                .find(|&&boundary| boundary > start)
                .expect("CAPTURE_OPEN_BOUNDS ends at CAPTURE_GRID_BASE")
        } else {
            CAPTURE_GRID_BASE
                + ((start - CAPTURE_GRID_BASE) / CAPTURE_JOB_CAP + 1) * CAPTURE_JOB_CAP
        };
        if workers >= OPEN_CAPTURE_SPLIT_WORKERS
            && start < CAPTURE_SPLIT_OFFSET
            && next > CAPTURE_SPLIT_OFFSET
        {
            next = CAPTURE_SPLIT_OFFSET;
        }
        next
    }

    /// The Growing grid's job-size ceiling: `post_due` stages a whole epoch
    /// (`burst_jobs` jobs) plus the next job's strip before any of it posts,
    /// so the buffer's live span is `strip + burst_jobs x job_size`. The
    /// `MAX_JOB_SIZE` ceiling let that scale with the worker count up to
    /// workers x 1 GiB on long unpledged streams (measured VmHWM: 1.4 GiB at
    /// w8/3 GiB, 1.5 GiB at w2/3 GiB — OOM scale on small machines). Tie the
    /// ceiling to the accumulate buffer's own cap instead, so the staged
    /// epoch stays at its scale for any stream length. The strip estimate is
    /// `overlap`, not `strip_span`: the far-class screen resolves only at the
    /// first post, and the grid must stay a pure function of offset.
    fn growing_job_cap(&self) -> usize {
        (BUF_CAP_MAX.saturating_sub(self.grid_overlap) / self.burst_jobs).max(MIN_JOB_SIZE)
    }

    /// Growing grid: start offset and job size of the epoch containing `o`.
    /// Epochs tile from offset 0, each holding `burst_jobs` equal jobs and
    /// doubling the job size per epoch up to [`Self::growing_job_cap`] (the
    /// first epoch starts at the cap too when the overlap alone exceeds it).
    fn growing_epoch(&self, o: u64) -> (u64, u64) {
        let cap = self.growing_job_cap();
        let mut size = MIN_JOB_SIZE.max(self.grid_overlap).min(cap) as u64;
        let mut lo = 0u64;
        loop {
            let hi = lo + self.burst_jobs as u64 * size;
            if o < hi {
                return (lo, size);
            }
            lo = hi;
            size = (size * 2).min(cap as u64);
        }
    }

    /// Growing grid: start offset of the epoch containing `o` (an epoch
    /// boundary when `o` is one).
    fn growing_epoch_floor(&self, o: u64) -> u64 {
        let cap = self.growing_job_cap();
        let mut size = MIN_JOB_SIZE.max(self.grid_overlap).min(cap) as u64;
        let mut lo = 0u64;
        loop {
            let hi = lo + self.burst_jobs as u64 * size;
            if o < hi {
                return lo;
            }
            lo = hi;
            size = (size * 2).min(cap as u64);
        }
    }

    /// Growing grid: end of the epoch containing `o`.
    fn growing_epoch_end(&self, o: u64) -> u64 {
        let (lo, size) = self.growing_epoch(o);
        lo + self.burst_jobs as u64 * size
    }

    /// Post every job whose bytes are complete, gated so the schedule stays
    /// a pure function of the input: the growing grid posts an epoch only
    /// once fully buffered (a stream end then re-slices the whole pending
    /// span into worker-filling tail jobs — posting the final epoch's big
    /// jobs early would both strand their encode on one worker at EOF and
    /// change the re-slice), while the fixed grid's boundaries never depend
    /// on the posting cadence, so each job posts the moment it completes. A
    /// pledged grid holds its final job back for `finish` to mark last
    /// (unlocked on overshoot, where the bulk path also stops holding).
    fn post_ready(&mut self) {
        // The btlazy rows' domain class resolves from the buffered head
        // before any post can fire — the posting gates below need whole
        // jobs buffered, the head sample a fraction of that — so the
        // domain-keyed schedule re-derives over a frame nothing has
        // encoded yet (see [`Self::resolve_bt_domain`]). Their grid also
        // reads the far screen's twin verdict, which samples its own 4 MiB
        // span; every other row's class verdict reads the 128 KiB head.
        let span = if MatchGeneratorDriver::btlazy_row(self.level) {
            far_screen::SCREEN_SPAN
        } else {
            BT_DOMAIN_DENSE_SPAN
        };
        if self.bt_domain.is_none() && self.pos >= span as u64 {
            if span == far_screen::SCREEN_SPAN {
                if self.bt_body_wait {
                    if !self.body_probe_ready() {
                        return;
                    }
                    self.bt_body_wait = false;
                } else if self.body_probe_pending() {
                    self.bt_body_wait = true;
                    return;
                }
            }
            self.resolve_bt_domain();
        }
        if self.opt_grid_pending && self.pos >= far_screen::SCREEN_SPAN as u64 {
            self.resolve_opt_grid();
        }
        if self.probe_pending {
            // Nothing posts until the probe's head is staged and decided
            // (see the module docs) — the schedule below must never see a
            // pending frame. The staging itself decides how the verdict is
            // reached (see `stage_probe`).
            if self.pos < self.probe_gate() {
                return;
            }
            self.stage_probe();
        }
        if let Some(span) = self.fast_capture.stage_span() {
            // The fast rows' capture stages its evidence the same way (see
            // [`FastCapture`]): nothing posts until the verdict's span is
            // buffered whole, so the engagement re-grids a frame whose
            // head is still the buffer's and whose header never left.
            if self.pos < span as u64 {
                return;
            }
            self.resolve_fast_capture();
        }
        if matches!(self.deep_ldm, DeepLdm::Pending) && self.deep_open_subject() {
            // The deep band's open arm stages its length evidence the same
            // way: nothing posts until the staging span buffers whole, so
            // the engagement re-grids a frame whose head is still the
            // buffer's own and whose schedule stays a pure function of the
            // input whatever the write cadence.
            if self.pos < DEEP_LDM_STAGE_SPAN {
                return;
            }
            self.resolve_deep_ldm();
        }
        self.settle_dict_capture();
        // The feed's engagement resolves ahead of the posting gate below:
        // `post_due` must know the frame runs the feed to hold a job whose
        // covering lattice chunk is still short (the publication parks at
        // chunk boundaries). The resolve itself waits for the head block,
        // so an early call off a short buffer is a no-op.
        self.resolve_opt_feed();
        if matches!(self.opt_feed, OptFeed::Pending)
            && self.pledged.is_none()
            && self.opt_open_feed_subject()
            && self.pos < self.opt_open_feed_stage()
        {
            return;
        }
        loop {
            // A verdict that already landed is consumed for free here (the
            // finish path then never waits on it); a pending one is only
            // waited out where the schedule needs it — the post below.
            if self
                .probe_wait
                .as_ref()
                .is_some_and(|(k, s)| k.is_done() && s.is_done())
            {
                self.resolve_probe(false);
            }
            let mut end = self.job_end(self.job_start);
            // A flush-regridded job_start sits mid-epoch, so its lattice-
            // relative end can cross the epoch boundary past the buffered
            // pos (posting it would encode bytes never staged). The walk
            // in `build_bounds` clamps the same step to the epoch floor;
            // on an untouched grid (job_start on the epoch lattice) the
            // clamp is a no-op — a job never straddles an epoch.
            if matches!(self.grid, JobGrid::Growing) {
                end = end.min(self.growing_epoch_end(self.job_start));
            }
            // The windowed chain's publish walk runs ahead of the post
            // gate below (see `LdmChain`): a probe Keep verdict can
            // engage it up here, and the gate then holds posts until
            // their covering publishes exist — publishes only this walk
            // produces, so it runs before the gate reads them.
            self.advance_ldm_chain();
            if !self.post_due(end) {
                return;
            }
            if self.probe_wait.is_some() {
                // The verdict re-derives the grid (a Shrink re-grids from
                // offset zero) — recompute the schedule before posting.
                self.resolve_probe(false);
                continue;
            }
            self.post_job(self.job_start, end, false, None, None);
            self.job_start = end;
        }
    }

    /// The input extent the feed must have published before the job
    /// ending at `end` may post: the whole lattice chunk covering `end`
    /// (the final chunk truncates at the pledge, so the capped `min`
    /// covers a `finish`-tail job too).
    fn feed_cover(&self, end: u64) -> u64 {
        let mbs = MAX_BLOCK_SIZE as u64;
        let cap = self
            .feed
            .as_ref()
            .and_then(SerialLdmFeed::frame_end)
            .or(self.pledged)
            .unwrap_or(u64::MAX);
        (end.div_ceil(mbs) * mbs).min(cap)
    }

    /// Whether the job starting at `job_start` (ending at `end`) may post
    /// now. The fixed grid's boundaries never depend on the posting cadence
    /// (its build_bounds never re-slices), so each job posts the moment it
    /// completes — except a pledged grid's final job, held back for
    /// `finish` to mark last (unlocked on overshoot, where the bulk path
    /// also stops holding). The growing grid posts an epoch's jobs only
    /// once the whole epoch is buffered — rechecked per job, because a
    /// large write (or an oversized pooled buffer) can carry `pos` past
    /// several epoch ends in one append: greedily posting an incomplete
    /// epoch's jobs would change both the stream-end tail re-slice and the
    /// bytes.
    fn post_due(&self, end: u64) -> bool {
        match self.grid {
            JobGrid::Fixed(_) => {
                if self.pos < end {
                    return false;
                }
                if let Some(n) = self.pledged
                    && end >= n
                    && self.pos <= n
                {
                    return false;
                }
                // The feed publishes whole block-lattice chunks: a job may
                // post only once the chunk covering its end is buffered,
                // or its span would miss the splits near the boundary. The
                // wait stays under one block of stream, so it never holds
                // the pump behind the pledge.
                if self.feed.is_some() && self.pos < self.feed_cover(end) {
                    return false;
                }
                // The windowed chain's publish gate: an above-boundary job
                // posts only once its covering snapshot is published (or
                // the walk finished, the bulk adopter's own fallback).
                // Holding the post instead of parking the worker keeps
                // every wait on the pump, the thread that produces the
                // publishes.
                if let Some(chain) = &self.ldm_chain
                    && self.job_start > chain.med
                {
                    let win_base = self.job_start.saturating_sub(self.overlap as u64);
                    if !chain.publishes.iter().any(|s| s.upto >= win_base) && !chain.done {
                        return false;
                    }
                }
                true
            },
            // The open feed publishes whole block-lattice chunks like the
            // fixed grid's, and a growing epoch's last job end can sit off
            // that lattice (the worker-count-keyed cap is not a block
            // multiple): hold the job until the covering chunk is buffered
            // or its span loses the splits near the boundary. The dense
            // deep feed's job zero keeps the windowed start and is exempt.
            JobGrid::Growing => {
                self.pos >= self.growing_epoch_end(self.job_start)
                    && (self.feed.is_none()
                        || self.deep_feed_windowed_job0(self.job_start)
                        || self.pos >= self.feed_cover(end))
            },
            // The capture lattice's boundaries are absolute like the fixed
            // grid's (and no pledge exists to hold a final job back), so
            // each job posts the moment its bytes complete.
            JobGrid::Capture => self.pos >= end,
        }
    }

    /// Job boundaries between job_start and hi, on the absolute schedule.
    // The growing grid re-slices everything past the last epoch boundary
    // into at most `burst_jobs` equal jobs: that range only appears when
    // hi is the stream end or a flush point — a pure function of the
    // input, so chunking-independence holds — and the re-slice lets the
    // tail burst fill the workers instead of idling them behind one
    // schedule-sized job.
    fn build_bounds(&self, hi: u64) -> Vec<u64> {
        let mut bounds = Vec::with_capacity(self.burst_jobs * 3 + 2);
        bounds.push(self.job_start);
        match self.grid {
            // The capture lattice walks like the fixed grid — no tail
            // re-slice: the growing grid's tail rule slices into
            // `burst_jobs` jobs (a worker-count key that would break the
            // armed stream's w4 == w8 == w16 contract), while a short
            // final job is exactly the pledged capture's own finish tail.
            JobGrid::Fixed(_) | JobGrid::Capture => {
                while *bounds.last().unwrap() < hi {
                    let next = self.job_end(*bounds.last().unwrap()).min(hi);
                    bounds.push(next);
                }
            },
            JobGrid::Growing => {
                let aligned = self.growing_epoch_floor(hi);
                while *bounds.last().unwrap() < aligned {
                    // The clamp fires only on a flush-regridded grid:
                    // job_start then sits mid-epoch, so the job holding it
                    // crosses the epoch floor — the short job ends exactly
                    // on the boundary and the walk re-aligns (a burst must
                    // never straddle an epoch). On an untouched grid the
                    // clamp is a no-op.
                    let next = self.job_end(*bounds.last().unwrap()).min(aligned);
                    bounds.push(next);
                }
                // Whenever the epoch floor lies ahead of job_start the walk
                // lands on it exactly (positive steps, each capped there).
                debug_assert!(aligned <= self.job_start || *bounds.last().unwrap() == aligned);
                let tail = hi - *bounds.last().unwrap();
                if tail > 0 {
                    let lo = *bounds.last().unwrap();
                    let size = self.job_end(lo) - lo;
                    let target = size.min(
                        tail.div_ceil(self.burst_jobs as u64)
                            .max(MIN_JOB_SIZE as u64),
                    );
                    // One slice per worker makes the tail the makespan's last
                    // wave, so its own duration spread is the last term a
                    // schedule can remove. Split it while the finer slice
                    // still covers several strips (see [`TAIL_SPLIT_COVER`]).
                    let n0 = tail.div_ceil(target);
                    let strip = (self.grid_overlap as u64).max(MIN_JOB_SIZE as u64);
                    let n = if tail / n0 >= TAIL_SPLIT * TAIL_SPLIT_COVER * strip {
                        n0 * TAIL_SPLIT
                    } else {
                        n0
                    } as usize;
                    for i in 1..n {
                        bounds.push(lo + tail * i as u64 / n as u64);
                    }
                    bounds.push(hi);
                }
            },
        }
        bounds
    }

    /// Arm the open growing finish tail's shared row-strip build when the
    /// job grid makes the stock per-job strip fills redundant: the row
    /// storage twin's search domain is the `BALANCED_ROW_REACH` reach tail
    /// (16 MiB) while every tail job's strip is capped there, so jobs of a
    /// smaller tail slice each refill overlapping 16 MiB prefixes. The gate
    /// is handed to each adopter's post; the build itself advances in
    /// [`Self::advance_shared_row`] only once an adopter demands a table
    /// touch, so an all-gated frame builds nothing. Returns `None` and
    /// leaves the stock schedule on every other class.
    fn start_shared_row_strip(
        &mut self,
        last_frame_block: bool,
        bounds: &[u64],
    ) -> Option<Arc<StreamRowGate>> {
        if !last_frame_block
            || !matches!(self.grid, JobGrid::Growing)
            || self.job_start != 0
            || self.buf_base != 0
            || self.choice != ReachChoice::Keep
            || !self.far_class.dead()
            || self.job_ldm != LdmArming::FarDead
            || !matches!(self.bal_store, FrameBalStore::Row(_))
            || self.dict.is_some()
            || self.ldm_mode != crate::LdmMode::Auto
            || self.feed.is_some()
            || self.ldm_chain.is_some()
            || self.fast_prefix.is_some()
            || !matches!(self.fast_capture, FastCapture::Stock)
            || matches!(self.deep_ldm, DeepLdm::Engaged)
            || matches!(self.opt_feed, OptFeed::Engaged)
        {
            return None;
        }
        if bounds.len() < 4 {
            return None;
        }
        let strip = self.strip_span() as u64;
        if strip == 0 {
            return None;
        }
        // Every tail job after job zero is an adopter: its strip is either
        // the frame prefix `[0, start)` (start <= reach; the prefix fill is
        // exact there) or the sliding reach strip `[start - reach, start)`
        // (the whole-prefix snapshot carries the same in-reach candidates
        // plus older table residue the reach-capped walk rejects).
        let starts: Vec<u64> = bounds[1..bounds.len() - 1].to_vec();
        if starts.len() < 2 {
            return None;
        }
        let total: u64 = starts.iter().map(|&s| s.min(strip)).sum();
        let union = *starts.last().unwrap();
        // A snapshot copy costs about a grid-insert pass of 2 MiB; require
        // the shared fill plus its copies to undercut the stock prefix
        // fills before arming.
        let copies = (starts.len() as u64).saturating_sub(1);
        if union < SPF_MIN_PREFIX || total <= union.saturating_add(copies * (2 << 20)) {
            return None;
        }
        let mut published = Vec::new();
        if let Some(spare) = take_shared_row_spare() {
            published.push(SharedStripEntry::Spare(spare));
        }
        let gate = Arc::new(StreamRowGate {
            share: Monitor::new(SharedStripPublish {
                published,
                demanded: false,
                aborted: false,
                finished: 0,
                adopters: starts.len(),
            }),
            poison: Mutex::new(None),
        });
        let bal_head = self.frame_bal_head();
        let head = bal_head.as_deref().unwrap_or(&[]);
        let mut builder = take_pooled_state();
        prepare_job_state(
            &mut builder,
            self.level,
            self.shape,
            ReachChoice::Keep,
            self.job_ldm,
            0,
            self.ldm_mode,
            head,
            self.frame_bt_domain(),
            self.frame_opt_fill(),
        );
        self.shared_row = Some(StreamRowBuild {
            gate: gate.clone(),
            starts,
            next: 0,
            filled: 0,
            builder: Some(builder),
        });
        Some(gate)
    }

    /// Advance the shared row-strip build by one prefix boundary when an
    /// adopter has demanded it. Returns whether a segment ran; the finish
    /// drain calls this before every wait so the build overlaps the
    /// workers' parses. An aborted or fully gated build drops its builder
    /// state and leaves the adopters' stock-fill fallback.
    fn advance_shared_row(&mut self) -> bool {
        let Some(mut build) = self.shared_row.take() else {
            return false;
        };
        if build.builder.is_none() || build.next >= build.starts.len() {
            self.shared_row = Some(build);
            return false;
        }
        if self.shared.poisoned.load(Ordering::Acquire) {
            self.retire_shared_row_build(Some(build));
            return false;
        }
        let (demanded, all_finished, aborted) = {
            let g = build.gate.share.lock();
            (g.demanded, g.finished >= g.adopters, g.aborted)
        };
        if aborted || (!demanded && all_finished) {
            self.retire_shared_row_build(Some(build));
            return false;
        }
        if !demanded {
            self.shared_row = Some(build);
            return false;
        }
        let upto = build.starts[build.next];
        debug_assert!(upto <= self.pos);
        let data = self.input();
        #[cfg(feature = "job_trace")]
        let trace_row = std::time::Instant::now();
        let matcher = &mut build.builder.as_mut().unwrap().matcher;
        if build.next == 0 {
            matcher.fill_row_strip_shared_build(&data[..upto as usize], 0, SHARED_PREFILL_STRIDE);
        } else {
            matcher.fill_row_strip_shared_segment(
                &data[..upto as usize],
                0,
                build.filled,
                SHARED_PREFILL_STRIDE,
            );
        }
        build.filled = upto;
        let last = build.next + 1 == build.starts.len();
        if last {
            publish_row_strip_snapshot_move(
                &mut build.builder.as_mut().unwrap().matcher,
                &build.gate.share,
                upto,
            );
        } else {
            publish_row_strip_snapshot(
                &build.builder.as_ref().unwrap().matcher,
                &build.gate.share,
                upto,
            );
        }
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_row_build(trace_row);
        build.next += 1;
        if build.next >= build.starts.len()
            && let Some(state) = build.builder.take()
        {
            return_pooled_state(state);
        }
        self.shared_row = Some(build);
        true
    }

    /// Wait on the shared row-strip gate until an adopter demands the
    /// build, every adopter finishes gated, or the frame poisons. Only
    /// entered while a build is pending and undemanded; the gate's condvar
    /// carries the demand wake (the flush posts nothing that completes
    /// before this resolves).
    fn wait_shared_row_demand(&mut self) {
        loop {
            let Some(build) = self.shared_row.as_ref() else {
                return;
            };
            if build.builder.is_none() || build.next >= build.starts.len() {
                return;
            }
            let mut g = build.gate.share.lock();
            if g.aborted || g.demanded || g.finished >= g.adopters {
                return;
            }
            if self.shared.poisoned.load(Ordering::Acquire) {
                g.aborted = true;
                drop(g);
                build.gate.share.notify_all();
                return;
            }
            let (g, _) = build.gate.share.wait_timeout(g, Duration::from_millis(1));
            drop(g);
        }
    }

    /// Abort a pending shared row-strip build and return its pooled builder
    /// state; park the gate aborted so every waiting adopter falls back to
    /// the stock strip fill.
    fn retire_shared_row_build(&mut self, build: Option<StreamRowBuild>) {
        let build = match build {
            Some(b) => b,
            None => match self.shared_row.take() {
                Some(b) => b,
                None => return,
            },
        };
        build.gate.abort();
        if let Some(state) = build.builder {
            return_pooled_state(state);
        }
    }

    /// Close the frame's shared row-strip gate: keep one adopter-returned
    /// table pair as the calling thread's resident spare and drop the rest.
    fn finish_shared_row(&mut self) {
        let Some(build) = self.shared_row.take() else {
            return;
        };
        let spare = {
            let mut g = build.gate.share.lock();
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
            put_shared_row_spare(spare);
        }
        if let Some(state) = build.builder {
            return_pooled_state(state);
        }
    }

    /// Encode the jobs covering [job_start, hi) and wait them out: the
    /// flush/finish path, where the caller wants the bytes on return. A
    /// single short job on a pool-less core still runs inline (small inputs
    /// never spin up the pool).
    fn encode_jobs(&mut self, hi: u64, last_frame_block: bool, drain: bool) {
        debug_assert!(self.job_start < hi && hi <= self.pos);
        if self.opt_grid_pending {
            if self.pos >= far_screen::SCREEN_SPAN as u64 {
                self.resolve_opt_grid();
            } else {
                self.opt_grid_pending = false;
            }
        }
        // The finish tail's shared prefix fill builds before the probe
        // settles: the build (a full strip fill) runs on this thread while
        // the donation tasks finish on the workers — time the settle would
        // spend waiting anyway. A flush never engages it (see build_spf).
        let mut spf = if last_frame_block {
            self.build_spf(hi)
        } else {
            None
        };
        // A flush or finish ahead of the staging gate decides the probe
        // with the stock reach (see the module docs).
        #[cfg(feature = "job_trace")]
        let settle_t0 = std::time::Instant::now();
        self.settle_probe(last_frame_block);
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_fin_settle(settle_t0);
        // The dictionary capture's staging settles the same way (a belt:
        // post_ready settles at the write that crosses the span, so this
        // arm only serves a flush/finish arriving first).
        self.settle_dict_capture();
        if spf.is_some() && self.choice == ReachChoice::Shrink {
            // The shrunk re-grid's strips are not the prefixes the build
            // filled; drop the plan unused.
            spf = None;
        }
        // The far-class screen runs after the probe settles (a verdict can
        // re-grid and re-arm); the build's segment loop resolves it the
        // moment the probe machinery is settled (same inputs, same
        // verdict — see the loop), so a dead far class usually never
        // builds at all; this is the belt for the screen still pending
        // at a build-less flush/finish.
        self.resolve_far_class();
        if spf.is_some() && self.far_class.dead() {
            spf = None;
        }
        self.emit_header();
        let bounds = self.build_bounds(hi);
        let row_gate = if spf.is_none() {
            self.start_shared_row_strip(last_frame_block, &bounds)
        } else {
            None
        };
        if bounds.len() == 2 && self.pool_threads.is_empty() && spf.is_none() {
            self.run_inline_job(&bounds, hi, last_frame_block);
        } else {
            let last = bounds.len() - 2;
            #[cfg(feature = "job_trace")]
            let post_t0 = std::time::Instant::now();
            for (i, w) in bounds.windows(2).enumerate() {
                let spf = spf.as_ref().and_then(|p| p.pick(w[0]));
                let row = if i == 0 {
                    None
                } else {
                    row_gate.clone()
                };
                self.post_job(w[0], w[1], last_frame_block && i == last, spf, row);
            }
            #[cfg(feature = "job_trace")]
            crate::encoding::job_trace::add_fin_post(post_t0);
            self.job_start = hi;
            if drain {
                // A flush promises visibility, so it drains inside the
                // call; the finish posts undrained and steps the drain
                // (`finish_step`) so the read path can deliver between
                // completions.
                #[cfg(feature = "job_trace")]
                let drain_t0 = std::time::Instant::now();
                self.drain_all();
                #[cfg(feature = "job_trace")]
                crate::encoding::job_trace::add_fin_drain(drain_t0);
            }
        }
    }

    /// Build the finish tail's shared prefix fill (see the module docs):
    /// an unpledged whole-window stream (the row-9 keep class) posts
    /// nothing during write — the growing grid's first epoch spans
    /// `burst_jobs` whole windows — so at finish every tail job would
    /// prefill its own whole-prefix strip [0, start): nested prefixes,
    /// redundant fills jobdecomp put at ~84% of the tail's summed job
    /// time. Instead one state fills the LDM half of the whole prefix
    /// `[0, s_max)` once, and the prefix jobs adopt the newest snapshot at
    /// or below their start and fill only the short remainder. The table
    /// halves are the jobs' own stock fills: they are position-ordered over
    /// position-indexed or newest-wins state, so the incremental LDM fill
    /// is bit-identical to the stock per-job fills and the frame bytes
    /// cannot change.
    ///
    /// The build fills in bounded segments, polling the probe donation
    /// between them: a shrink verdict retires the build immediately (its
    /// strips are not these prefixes), and the wasted segments ran inside
    /// the donation wait the caller would spend either way. A far-dead
    /// screen retires it the same way the moment the probe machinery has
    /// settled — the strips a dead verdict leaves are reach-capped, none
    /// of them the prefixes this build fills, and on the shapes where the
    /// donation wait drained during the write phase the whole build would
    /// otherwise land on the finish tail built-to-be-dropped.
    fn build_spf(&mut self, hi: u64) -> Option<SpfPlan> {
        if !spf_build_engaged() {
            return None;
        }
        // Eligibility: the growing grid with nothing posted yet (every
        // tail strip is then the prefix [0, start)), buffers still at
        // stream offset zero, a grid-plus-LDM-split strip fill (the
        // snapshot's build/adopt machinery — the chain row and its row
        // storage twin; the opt/btlazy rows fill different tables), and a
        // prefix strip large enough to pay for the machinery. The strategy
        // gate plus the threshold admit exactly the whole-window chain
        // rows: every other row's stream strip is its search domain
        // (<= 8 MiB).
        // A far-dead frame skips the build (its strips cap at the row's
        // reach — no nesting, nothing to share); the segment loop below
        // resolves a still-pending screen as soon as the probe machinery
        // settles, retiring the build before any segment runs.
        // Dictionary frames build too (R54): the build fills source
        // prefixes through a pooled strip state, and the tail jobs' strips
        // borrow source bytes only — the dict seed never enters the build
        // or the adoption, so the shared schedule stays byte-invariant.
        if !matches!(self.grid, JobGrid::Growing)
            || self.job_start != 0
            || self.buf_base != 0
            || self.choice == ReachChoice::Shrink
            || self.far_class.dead()
            || !MatchGeneratorDriver::spf_strip_fill(self.level, self.shape)
            // An explicit Disable stands the shared fill down (the
            // far-dead start above already short-circuits it; the term
            // keeps the stance explicit against a future far-class
            // re-keying).
            || self.ldm_mode == crate::LdmMode::Disable
        {
            return None;
        }
        let bounds = self.build_bounds(hi);
        let n_jobs = bounds.len() - 1;
        if n_jobs < 2 {
            return None;
        }
        // Tail jobs (index >= 1) whose strip is the whole prefix; job zero
        // has no strip of its own (the donation's continuation, or empty).
        let prefix_jobs: Vec<usize> = (1..n_jobs)
            .filter(|&i| bounds[i] <= self.overlap as u64)
            .collect();
        let s_max = bounds[*prefix_jobs.last()?];
        if s_max < SPF_MIN_PREFIX {
            return None;
        }
        // The serial chain covers every prefix boundary: snapshots are
        // published as the fill approaches each tail job's start, so no
        // job stock-fills a nested whole prefix (the median-boundary
        // schedule — build to the median, jobs above adopt, jobs below
        // stock-fill the smaller half — duplicated the below-median half's
        // fills across workers and left the above-median remainders
        // nested: ~2x the fill traffic of the chain for the same critical
        // path, and the redundant streams contend with the parses).
        let starts: Vec<u64> = prefix_jobs.iter().map(|&i| bounds[i]).collect();
        // The minimum the build must reach for the plan to pay: the median
        // boundary (the old bar — below it the tail jobs' own parallel
        // fills are the cheaper schedule).
        let med = starts[starts.len() / 2];
        let s_max = *starts.last().unwrap();
        // The frame's storage verdict arms the builder's state exactly as
        // it arms every job's (see `mt::plain_job_balanced_store`), so the
        // LDM geometry and arming are the adopters' own.
        let bal_head = self.frame_bal_head();
        let head = bal_head.as_deref().unwrap_or(&[]);
        let mut state = take_pooled_state();
        // The pooled take clears the switch to Auto; re-reset with the
        // frame's so the build parses exactly as the adopting jobs do
        // (identical under Auto; Enable's strip fills arm the split pass
        // like the jobs they serve; Disable never reaches a build).
        prepare_job_state(
            &mut state,
            self.level,
            self.shape,
            ReachChoice::Keep,
            LdmArming::Job,
            0,
            self.ldm_mode,
            head,
            self.frame_bt_domain(),
            self.frame_opt_fill(),
        );
        // The clears of a stock prefill, then the fill itself segmented at
        // LDM batch-freeze points (the exact boundaries — see
        // `LdmState::fill_to_freeze`), each segment past `upto` bounded by
        // `med` plus slack so the loop cannot run the whole strip. The
        // caller-side span covers the whole build — fill loop included,
        // discards included (the r17 lesson: a snapshot-only span made the
        // built-then-dropped builds invisible to the decomposition).
        #[cfg(feature = "job_trace")]
        let trace_spf = std::time::Instant::now();
        state.matcher.prefill_window(&[], 0);
        let cap = (s_max + SPF_SEG).min(self.input_len() as u64);
        // Publication gate: a Dead verdict drops the whole plan, so
        // clones published before the verdict resolves are pure waste —
        // and their table copies ride the donation window's critical
        // path (the SpecFill lesson: the verdict's own parses contend
        // with table traffic). The screens are pure buffer functions and
        // the build already assumes the Keep verdict, so the prediction
        // is the verdict's own answer, precomputed: a surviving plan can
        // never have needed a skipped publication (a missed one only
        // lengthens that job's remainder fill).
        let publish =
            matches!(self.far_class, FarClass::Alive) || !self.far_screens_dead(ReachChoice::Keep);
        let mut upto = 0u64;
        let mut snapshots: Vec<(u64, Arc<LdmPrefixSnapshot>)> = Vec::new();
        loop {
            if self
                .probe_wait
                .as_ref()
                .is_some_and(|(k, s)| k.is_done() && s.is_done())
            {
                // The build only runs inside the finish tail.
                self.resolve_probe(true);
            }
            // With the probe machinery settled, the far-class screen
            // is safe to run here and cannot disagree with the
            // post-time resolve: this build's eligibility pins the
            // growing grid (the mid-size capture flips Fixed grids
            // only, so its JobPrefix arming cannot race), and the
            // screen's inputs — buffer extent, grid, choice — do
            // not move between here and `encode_jobs`'s own resolve.
            // Resolving early lets a dead far class retire the build
            // before it burns the finish tail: a far-dead frame caps
            // every strip at the row's reach, so the prefixes the
            // build fills are exactly the strips the cap removes
            // (measured: the whole 16-20 ms build was built and
            // dropped on the text class, the donation wait it was
            // meant to hide inside having already drained).
            if !self.probe_pending
                && self.probe_wait.is_none()
                && matches!(self.far_class, FarClass::Pending)
            {
                self.resolve_far_class();
            }
            if self.choice == ReachChoice::Shrink || self.far_class.dead() {
                #[cfg(feature = "job_trace")]
                crate::encoding::job_trace::add_spf_build(trace_spf);
                return_pooled_state(state);
                return None;
            }
            // Publication: a job start inside the next segment's reach
            // takes the current freeze as its snapshot — the next freeze
            // may already sit past the start, and this one is the last
            // guaranteed at or below it. The lookahead only bounds how
            // close to its start a job's snapshot lands (a missed
            // publication means a longer remainder, never different
            // bytes); one publication serves every start in reach, and
            // the starts are SPF_SEG-dense only on huge grids, where the
            // per-start clones stay table-sized either way.
            // At most one publication per lookahead window: the clones
            // are table-sized, so a denser cadence only multiplies memcpy.
            // Never at `upto == 0`: the builder's LDM state is still
            // `stale` there (the empty `prefill_window` above restarted
            // it and no segment has filled since), so a zero-point clone
            // would capture the pooled predecessor's table — and an
            // adopter's `restore` swaps that content in without a clear.
            // A snapshot covering no span shares nothing anyway: the job
            // that would adopt it takes the stock cold fill instead.
            let fresh = snapshots
                .last()
                .is_none_or(|(u, _)| upto - u >= SPF_PUBLISH_LOOK);
            if publish
                && upto > 0
                && fresh
                && starts
                    .iter()
                    .any(|&s| s > upto && s <= upto + SPF_PUBLISH_LOOK)
            {
                snapshots.push((upto, Arc::new(state.matcher.ldm_snapshot(upto))));
            }
            let soft = (upto + SPF_SEG).min(s_max);
            #[cfg(feature = "job_trace")]
            let trace_ldm = std::time::Instant::now();
            let freeze =
                state
                    .matcher
                    .ldm_fill_segment(&self.input()[..cap as usize], 0, upto, soft);
            #[cfg(feature = "job_trace")]
            crate::encoding::job_trace::add_spf_ldm(trace_ldm);
            let Some(freeze) = freeze else {
                // No freeze before the cap: not a shape the snapshot can
                // be cut at; the tail jobs keep their stock fills (any
                // snapshots already published would be exact, but a build
                // that cannot pass the median bar pays more than it
                // saves).
                #[cfg(feature = "job_trace")]
                crate::encoding::job_trace::add_spf_build(trace_spf);
                return_pooled_state(state);
                if upto >= med {
                    return Some(SpfPlan {
                        snapshots,
                        prefix_end: self.overlap as u64,
                    });
                }
                return None;
            };
            upto = freeze;
            if upto >= s_max {
                break;
            }
        }
        // The terminal snapshot serves the largest prefix job when the
        // final freeze lands at or below its start (a freeze past it
        // serves nobody — the lookahead already banked the last at-or-
        // below snapshot, or none exists and that job keeps a longer
        // remainder).
        if upto <= s_max {
            snapshots.push((upto, Arc::new(state.matcher.ldm_snapshot(upto))));
        }
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_spf_build(trace_spf);
        return_pooled_state(state);
        Some(SpfPlan {
            snapshots,
            prefix_end: self.overlap as u64,
        })
    }

    /// One short tail job (small inputs, a flush, or a finish without a
    /// burst behind it): inline on the calling thread, no pool involved.
    fn run_inline_job(&mut self, bounds: &[u64], hi: u64, last_frame_block: bool) {
        // The shared job view starts at the next job's strip (the previous
        // job's tail), which is exactly what the buffer retained.
        // A donation implies the pool was leased at its post, so this
        // pool-less path never carries one (job zero would parse undonated
        // — byte-identical, but the donation's work would be wasted).
        debug_assert!(self.donation.is_none() || !self.pool_threads.is_empty());
        self.resolve_far_class();
        self.resolve_deep_ldm();
        self.resolve_opt_feed();
        if !self.deep_feed_windowed_job0(self.job_start) {
            self.advance_feed(self.feed_cover(hi).min(self.pos));
        }
        self.advance_ldm_chain();
        let strip = self.strip_span();
        let strip_lo = self.job_start.saturating_sub(strip as u64);
        debug_assert!(self.buf_base <= strip_lo);
        let first = (self.job_start - strip_lo) as usize;
        // The job view starts at the strip head, exactly like a posted
        // job's frozen view (`post_job` builds its pointer from
        // `strip_lo`): `first` indexes from `strip_lo`, not `buf_base`, so
        // slicing the buffer from its base handed the job the wrong
        // absolute span whenever the strip head sat past the buffer's
        // head (a mid-stream job start under a window shorter than it —
        // the inline path's flush-split jobs re-encoded stale bytes).
        let src_lo = (strip_lo - self.buf_base) as usize;
        let src_hi = (hi - self.buf_base) as usize;
        self.hash_to(hi);
        let last_len = (bounds[1] - bounds[0]) as usize;
        if self.job_start == 0
            && let Some(dict) = &self.dict
        {
            // The dictionary frame's job zero on the pool-less inline path
            // (a single short job): the seeded runner needs no lease
            // state — it stages through its own owned-window kit state.
            let bytes = crate::encoding::mt::run_dict_job_zero(
                &self.input()[src_lo..src_hi],
                first..first + last_len,
                last_frame_block,
                self.level,
                self.shape,
                dict,
                self.job_ldm,
                self.ldm_mode,
            );
            self.push_out_segment(OutSeg::Owned(bytes));
            self.job_start = hi;
            return;
        }
        let mut state = take_pooled_state();
        // The engaged fast capture's SelfFill split applies to the inline
        // tail job exactly as to a posted one (belt: an engaged frame has
        // posted before, so the pool exists and this arm stays cold), and
        // the deep rows' engaged schedule takes every job windowed the
        // same way.
        // The engaged feed's span is final here like any post's (the
        // advance above covers the buffered bytes this inline job reads).
        // A belt arm: an engaged frame has posted before, so the pool
        // exists and the inline path stays cold on it.
        let feed_span = self
            .feed
            .as_ref()
            .filter(|_| !self.deep_feed_windowed_job0(self.job_start))
            .map(|f| (f.span_for(self.job_start, hi, strip_lo), f.window()));
        // The windowed chain's adopter (the posted arm's twin): a belt
        // arm on this pool-less path — an engaged frame has posted
        // before, so the inline tail job here is a flush's, and the
        // advance above walked what the buffer holds (see
        // `chain_snapshot`'s fallback). The Arc keeps the picked
        // publish alive through the run below.
        let chain_snap = if let Some(chain) = &self.ldm_chain
            && self.job_start > chain.med
        {
            Some(self.chain_snapshot(self.job_start))
        } else {
            None
        };
        // The engaged fast capture's share (see `fast_share`): a flush
        // tail job cold-fills outside the posted walk.
        let fast_snap = if feed_span.is_none() && chain_snap.is_none() {
            self.fast_share(self.job_start, false)
        } else {
            JobSpfStream::None
        };
        let spf = if let Some((span, window)) = &feed_span {
            JobSpf::Feed(span, *window)
        } else if matches!(self.deep_ldm, DeepLdm::Engaged) {
            JobSpf::Windowed(None)
        } else if let Some(stream) = &chain_snap {
            match stream {
                JobSpfStream::WindowedSnap(snap) => JobSpf::Windowed(Some(snap.as_ref())),
                _ => JobSpf::Windowed(None),
            }
        } else {
            match &fast_snap {
                JobSpfStream::FastPrefix(..) | JobSpfStream::Windowed => JobSpf::Windowed(None),
                _ => JobSpf::None,
            }
        };
        // The frame's domain class resolves before the input borrow
        // (the head scan reads the buffer immutably).
        let bt_domain = self.frame_bt_domain();
        let opt_fill = self.frame_opt_fill();
        // The stock job carries the frame's storage verdict; the SelfFill
        // and feed schedules keep the chain (the posted arm's split).
        let bal_head = if matches!(spf, JobSpf::None) {
            self.frame_bal_head()
        } else {
            None
        };
        let bytes = run_job_with(
            &mut state,
            &self.input()[src_lo..src_hi],
            first..first + last_len,
            strip,
            last_frame_block,
            self.level,
            self.shape,
            self.choice,
            self.job_ldm,
            spf,
            self.ldm_mode,
            bal_head.as_deref().unwrap_or(&[]),
            bt_domain,
            opt_fill,
            strip_lo,
        );
        return_pooled_state(state);
        self.push_out_segment(OutSeg::Owned(bytes));
        self.job_start = hi;
    }

    /// Post one job [start, end) to the pool. The source view is the
    /// buffer's [strip_lo, end) — the posting thread guarantees those bytes
    /// stable until the job completes (wrap and growth both require
    /// quiescence). `spf` is the job's share of the shared prefix fill,
    /// when the finish tail engaged one.
    fn post_job(
        &mut self,
        start: u64,
        end: u64,
        last_frame_block: bool,
        spf: Option<Arc<LdmPrefixSnapshot>>,
        row_gate: Option<Arc<StreamRowGate>>,
    ) {
        debug_assert!(self.pos >= end);
        // The far-class screen lands with the first post (the probe
        // machinery has settled by then), so every job of the frame —
        // including this one — sees the same strip and arming. The deep
        // rows' windowed-LDM engagement resolves at the same site, ahead
        // of the strip this very job's view borrows.
        self.resolve_far_class();
        self.resolve_deep_ldm();
        self.resolve_opt_feed();
        if !self.deep_feed_windowed_job0(start) {
            self.advance_feed(self.feed_cover(end).min(self.pos));
        }
        // The post cadence is also the assembly and panic-surfacing cadence:
        // per-write calls would burn millions of polls on the pump path.
        self.surface_poison();
        self.assemble_ready();
        self.emit_header();
        // The windowed chain's publish walk runs ahead of the pick below
        // (see [`LdmChain`]): the finish tail posts without the steady
        // gate, so its pick needs the walk advanced to what the input
        // holds — and the steady path re-runs it for free (the walk is
        // incremental).
        self.advance_ldm_chain();
        // A shared-row adopter parses in frame-absolute coordinates (the
        // snapshot's entries are frame-absolute), so its view starts at
        // the frame head; the build arms only with `buf_base == 0`.
        let mut job_overlap = self.strip_span();
        let mut strip_lo = if row_gate.is_some() {
            debug_assert_eq!(self.buf_base, 0);
            0
        } else {
            start.saturating_sub(job_overlap as u64)
        };
        // The opt feed's per-job model fallback geometry: a job whose
        // published span is empty uses the plain strip window instead.
        let per_job_strip = if row_gate.is_none()
            && self.ldm_chain.is_none()
            && matches!(self.opt_feed, OptFeed::Engaged)
        {
            MatchGeneratorDriver::strip_for_choice(
                self.level,
                self.shape,
                self.choice,
                self.frame_bt_domain(),
            ) as usize
        } else {
            job_overlap
        };
        let feed_span = if let Some(feed) = &self.feed
            && !self.deep_feed_windowed_job0(start)
        {
            let span = feed.span_for(start, end, strip_lo);
            if span.is_empty()
                && row_gate.is_none()
                && self.ldm_chain.is_none()
                && matches!(self.opt_feed, OptFeed::Engaged)
            {
                // A job whose published span carries no candidate keeps the
                // per-job model: its own LDM and the tree's reach band serve
                // the near history a dense-local-only head would otherwise
                // lose.
                job_overlap = per_job_strip;
                strip_lo = start.saturating_sub(job_overlap as u64);
                None
            } else {
                Some((span, feed.window()))
            }
        } else {
            None
        };
        debug_assert!(self.buf_base <= strip_lo);
        let first = (start - strip_lo) as usize;
        let len = (end - strip_lo) as usize;
        self.ensure_workers();
        // Job zero carries the probe's donated keep side when one was
        // parked (see `resolve_probe`). The donated prefix encodes the
        // whole span as non-last blocks, so only a job owning bytes past
        // the span can continue it: a job ending inside the span would
        // leave the donated band's tail to job one, which the prefix
        // already encoded, and a last job ending at the span cannot re-
        // emit the donated blocks' last flag. The growing tail re-slice
        // can cut job zero below the span (MIN_JOB_SIZE floors the slice
        // at half of it). Any job zero ending at or below the span
        // discards: job zero parses undonated, byte-identical to the
        // stock schedule.
        let mut donation = if start == 0 {
            self.donation.take()
        } else {
            debug_assert!(self.donation.is_none());
            None
        };
        if donation
            .as_ref()
            .is_some_and(|_| end <= reach_probe::PROBE_SPAN as u64)
        {
            let discarded = donation.take().unwrap();
            crate::encoding::mt::return_donation_state(discarded.state);
        }
        // The view is the buffer's [strip_lo, end), so `first` indexes from
        // its head; `freeze` pins the span inside the live extent.
        let frozen = FrozenSrc::freeze(self.input(), (strip_lo - self.buf_base) as usize, len);
        // The job's prefix-fill share: the windowed chain's publish (the
        // full-window capture band), the feed's span (the opt rows), the
        // finish tail's snapshot (the chain rows' growing grid) or the
        // engaged fast capture's SelfFill split — they never coexist (the
        // bands are row-disjoint and the tail build is growing-grid-only,
        // the captures fixed-grid-only), and all are pure functions of
        // the job start.
        let spf = if let Some(gate) = row_gate {
            JobSpfStream::RowShared(gate)
        } else if let Some(chain) = &self.ldm_chain {
            // The windowed capture band's schedule: below-boundary jobs
            // keep the stock whole-prefix fill (job zero's whole window
            // is a frame prefix); adopters take the covering publish the
            // post gate held them for.
            if start > chain.med {
                self.chain_snapshot(start)
            } else {
                JobSpfStream::None
            }
        } else if let Some((span, window)) = feed_span {
            JobSpfStream::Feed(Arc::new(span), window)
        } else {
            match spf {
                Some(snap) => JobSpfStream::Whole(snap),
                // The deep rows' engaged windowed schedule: every job owns
                // its whole-window LDM fill (job zero's empty span folds
                // to the stock job-start state).
                None if matches!(self.deep_ldm, DeepLdm::Engaged) => JobSpfStream::Windowed,
                None => self.fast_share(start, true),
            }
        };
        let bal_head = self.frame_bal_head();
        let ldm_splits = if matches!(
            &spf,
            JobSpfStream::None | JobSpfStream::Windowed | JobSpfStream::WindowedSnap(_)
        ) && self.ldm_splits_subject()
        {
            Some(self.job_ldm_splits())
        } else {
            None
        };
        let job = Arc::new(Job {
            level: self.level,
            choice: self.choice,
            bt_domain: self.frame_bt_domain(),
            opt_fill: self.frame_opt_fill(),
            bal_head,
            shape: self.shape,
            ldm_mode: self.ldm_mode,
            dict: (start == 0).then(|| self.dict.clone()).flatten(),
            head: None,
            kind: JobKind::Encode {
                src: frozen,
                first,
                overlap: job_overlap,
                ldm: self.job_ldm,
                ldm_splits,
                last_frame_block,
                spf: Mutex::new(spf),
                donation: Mutex::new(donation),
                view_base: strip_lo,
                out: Mutex::new(EncodedSeg::default()),
                done: core::sync::atomic::AtomicBool::new(false),
            },
        });
        // Register before publishing: a worker's completion decrement must
        // never race ahead of the registration (the queue push below is the
        // earliest a worker can see the job).
        #[cfg(feature = "job_trace")]
        timeline::tl!("TL POST {}..{} at {}", start, end, timeline::rel_us());
        self.shared.n_incomplete.fetch_add(1, Ordering::Release);
        {
            let mut inner = self.shared.inner.lock().unwrap();
            inner.queue.push_back(job.clone());
        }
        self.pending.push_back(job);
        self.shared.wake.notify_all();
        // Checksum absorb on the calling thread while the workers encode.
        self.hash_to(end);
    }

    /// Assemble every completed prefix job's blocks into the output, in post
    /// order. Never blocks; the read path calls it between pulls so output
    /// appears as soon as its jobs complete.
    fn assemble_ready(&mut self) {
        while self.pending.front().is_some_and(|j| j.is_done()) {
            let job = self.pending.pop_front().unwrap();
            let bytes = match &job.kind {
                JobKind::Encode { out, .. } => out.lock().unwrap().seg.take().unwrap(),
                JobKind::DonateKeep { .. } | JobKind::DonateShrink { .. } => {
                    unreachable!("donations never pend assembly")
                },
            };
            // The worker armed this span when it published the bytes (see
            // `run_claimed_job`); the mutex/atomic handoff orders the fill
            // before this read.
            #[cfg(debug_assertions)]
            vec_poison::assert(bytes.inline_wall(), "mt job out (assembly)");
            #[cfg(feature = "job_trace")]
            timeline::tl!(
                "TL ASM bytes {} pending {} segs {}",
                bytes.len(),
                self.pending_output(),
                self.out_queue.len()
            );
            self.push_out_segment(bytes);
        }
    }

    /// Wait for every posted job to complete and assemble it: the
    /// flush/finish visibility barrier.
    fn drain_all(&mut self) {
        loop {
            self.assemble_ready();
            if self.pending.is_empty() {
                // Aborted jobs (a poisoned worker) assemble as empty and
                // drain like any completion — surfacing only on the
                // quiescent-with-pending branch below would swallow the
                // panic and ship a frame missing the poisoned jobs' bytes.
                self.surface_poison();
                return;
            }
            if self.quiescent() {
                // Everything completed yet the pending prefix has an
                // un-ready slot: only reachable through the poison abort
                // path.
                self.surface_poison();
                continue;
            }
            if matches!(self.wait_progress(), WaitOutcome::Poisoned) {
                // Workers stop claiming under the poison flag, so a queued
                // job holds the incomplete count forever and neither branch
                // above can fire — surface here or this loop spins on the
                // instant poison return.
                self.surface_poison();
            }
        }
    }

    /// Wait until a job completes (or the pool dies). Exit conditions are
    /// re-checked on every wake: a completion burst that lands between the
    /// caller's own predicate check and the `completed` snapshot below
    /// would otherwise fire its notify before this wait parks, leaving the
    /// snapshot already final and the loop sleeping on a condition that
    /// will never change again.
    fn wait_progress(&self) -> WaitOutcome {
        let mut inner = self.shared.inner.lock().unwrap();
        loop {
            if inner.poison.is_some() {
                return WaitOutcome::Poisoned;
            }
            if inner.shutdown {
                return WaitOutcome::Ticked;
            }
            // Everything completed: the caller's predicate (drain or
            // recycle) is due a re-evaluation regardless of the snapshot.
            if self.shared.n_incomplete.load(Ordering::Acquire) == 0 {
                return WaitOutcome::Ticked;
            }
            let before = self.shared.completed.load(Ordering::Acquire);
            let (guard, _) = self
                .shared
                .progressed
                .wait_timeout(inner, Duration::from_millis(100))
                .unwrap();
            inner = guard;
            if self.shared.completed.load(Ordering::Acquire) != before {
                return WaitOutcome::Ticked;
            }
        }
    }

    /// Wait for the donation's completion tick: the donating worker ticks
    /// `progressed` (and `completed`) when it lands the verdict. Exit
    /// conditions are re-checked on every wake — a completion that lands
    /// between the caller's `is_done` check and the `completed` snapshot
    /// below fires its notify before this wait parks, so the snapshot is
    /// already final and the delta test would sleep on a condition that
    /// never changes again; the done re-check and the bounded timeout keep
    /// the wait correct either way.
    fn wait_donation(&self, job: &Job) -> WaitOutcome {
        #[cfg(feature = "job_trace")]
        let t0 = std::time::Instant::now();
        let outcome = self.wait_donation_inner(job);
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_don_wait(t0);
        outcome
    }

    fn wait_donation_inner(&self, job: &Job) -> WaitOutcome {
        let mut inner = self.shared.inner.lock().unwrap();
        loop {
            if inner.poison.is_some() {
                return WaitOutcome::Poisoned;
            }
            if inner.shutdown || job.is_done() {
                return WaitOutcome::Ticked;
            }
            let before = self.shared.completed.load(Ordering::Acquire);
            let (guard, _) = self
                .shared
                .progressed
                .wait_timeout(inner, Duration::from_millis(100))
                .unwrap();
            inner = guard;
            if job.is_done() || self.shared.completed.load(Ordering::Acquire) != before {
                return WaitOutcome::Ticked;
            }
        }
    }

    /// Lowest absolute offset the buffer must still serve: the next job to
    /// post borrows [job_start - strip, job_start) as its strip, and the
    /// bytes after it feed that job. While the windowed chain's publisher
    /// walks (see [`LdmChain`]) its resume point must stay resident too —
    /// a wrap past it would drop the bytes the next segment scans — so
    /// the floor follows the walk until it finishes at `stop`.
    fn movable_lo(&self) -> u64 {
        let mut lo = self.job_start.saturating_sub(self.strip_span() as u64);
        if let Some(chain) = &self.ldm_chain
            && !chain.done
        {
            lo = lo.min(chain.upto);
        }
        if let Some(feed) = &self.feed {
            lo = lo.min(feed.retain_lo());
        }
        lo
    }

    /// Whether every posted job has completed (no resolved pointers into
    /// the buffer remain — the wrap/grow precondition). Completions only
    /// ever lower `n_incomplete`, and only this thread posts, so a zero
    /// read is stable for the caller's next move.
    fn quiescent(&self) -> bool {
        self.shared.n_incomplete.load(Ordering::Acquire) == 0
    }

    /// Wait out the in-flight batch: the growth realloc's precondition. The
    /// windowed chain's publisher walks on every completion wake while the
    /// pump idles here — the buffered bytes it waits on are exactly the
    /// walk's input, and the walk only reads, so the in-flight views are
    /// untouched.
    fn wait_quiescence(&mut self) {
        #[cfg(feature = "job_trace")]
        let q_t0 = std::time::Instant::now();
        #[cfg(feature = "job_trace")]
        let mut waited = false;
        while !self.quiescent() {
            #[cfg(feature = "job_trace")]
            {
                waited = true;
            }
            if self.shared.poisoned.load(Ordering::Acquire) {
                // In-flight jobs still complete under poison; the unwind
                // resumes from there and never returns here.
                self.surface_poison();
            }
            self.advance_ldm_chain();
            self.wait_progress();
        }
        #[cfg(feature = "job_trace")]
        if waited {
            crate::encoding::job_trace::add_wloop_quiesce(q_t0);
        }
    }

    /// Wait until no generation is retired: a swap needs an empty generation
    /// as its destination, and the live set stays at two. The wait ends with
    /// the generation retired one lap ago, so its readers are a subset of the
    /// batch the stock wrap waits for (a lap of input earlier).
    fn await_retirements(&mut self) {
        #[cfg(feature = "job_trace")]
        let q_t0 = std::time::Instant::now();
        #[cfg(feature = "job_trace")]
        let mut waited = false;
        while !self.retired.is_empty() {
            #[cfg(feature = "job_trace")]
            {
                waited = true;
            }
            if self.shared.poisoned.load(Ordering::Acquire) {
                self.surface_poison();
            }
            self.advance_ldm_chain();
            self.wait_progress();
            self.reap_generations();
        }
        #[cfg(feature = "job_trace")]
        if waited {
            crate::encoding::job_trace::add_wloop_quiesce(q_t0);
        }
    }

    /// Make room for `want` more bytes of appends. Recycling the dead
    /// prefix and growth (which may relocate the allocation) would both
    /// invalidate the resolved pointers incomplete jobs hold into the buffer.
    /// The wrap therefore moves the live tail in place only once the pool has
    /// run out; while jobs are still reading it copies the tail into the
    /// spare generation and retires the old one behind those readers (see
    /// [`Self::wrap_generation`]). At most one generation stays retired, so
    /// the live set is two, and a wrap that finds it still populated waits
    /// that set out — a strict subset of the stock wait's in-flight batch.
    /// Growth still waits the whole batch out.
    fn make_space(&mut self, want: usize) {
        // Nothing ever appends under the owned feed, so nothing recycles;
        // a latent call must not grow an accumulator the input never uses.
        if self.owned.is_some() {
            debug_assert!(self.buf.is_empty());
            return;
        }
        self.reap_generations();
        // The windowed chain's publisher walk reads the buffered bytes the
        // pump is about to recycle below `movable_lo`, so its resume point
        // steps forward first (the steady post path advances it too).
        self.advance_ldm_chain();
        let keep = self.movable_lo();
        debug_assert!(self.buf_base <= keep);
        let drop_n = (keep - self.buf_base) as usize;
        if drop_n > 0 {
            // A compact or wrap rebases the buffer, so every byte a queued
            // segment still defers must move into place first.
            self.materialize_out_segments();
            if !self.quiescent() {
                self.await_retirements();
            }
            if self.quiescent() {
                // The wait can retire the last jobs without an assembly
                // pass, and the compact then drops the span below `keep`.
                self.assemble_ready();
                self.materialize_out_segments();
                #[cfg(feature = "job_trace")]
                let r_t0 = std::time::Instant::now();
                self.buf.copy_within(drop_n.., 0);
                let live = self.buf.len() - drop_n;
                self.buf.truncate(live);
                self.buf_base = keep;
                #[cfg(feature = "job_trace")]
                crate::encoding::job_trace::add_wloop_recycle(r_t0, live);
            } else {
                self.wrap_generation(keep, drop_n);
            }
        }
        let cap = self.buf_max();
        if self.buf.len() + want > self.buf.capacity() || self.buf.capacity() < cap {
            // A realloc relocates the allocation under the in-flight views:
            // growth waits the batch out (the wrap above no longer does).
            self.wait_quiescence();
            // Doubling below the ceiling at every recycle point: an
            // epoch-sized buffer wraps (and waits) once per epoch because
            // the growing grid's posting gate holds a whole epoch live —
            // growing past that lets a stream fit without recycling at all.
            // Past the ceiling the wrap alone recycles space, so growth
            // tracks the live need.
            let target =
                (self.buf.len() + want + 64 * 1024).max((self.buf.capacity() * 2).min(cap));
            #[cfg(feature = "job_trace")]
            let live = self.buf.len();
            #[cfg(feature = "job_trace")]
            let g_t0 = std::time::Instant::now();
            self.buf.reserve_exact(target - self.buf.len());
            advise_hugepages(&self.buf);
            #[cfg(feature = "job_trace")]
            crate::encoding::job_trace::add_wloop_grow(g_t0, live);
            // A realloc copies only the live bytes: the new tail starts
            // uninitialized.
            self.init_len = self.buf.len();
        }
    }

    /// Materialize every queued segment whose raw payloads still live in the
    /// input buffer (the recycle precondition: the bytes are about to move).
    fn materialize_out_segments(&mut self) {
        if !self.out_queue.iter().any(OutSeg::is_deferred) {
            return;
        }
        let Self {
            out_queue,
            buf,
            owned,
            buf_base,
            ..
        } = self;
        let (src, src_base) = input_parts(buf, owned.as_ref(), *buf_base);
        for seg in out_queue.iter_mut() {
            if !seg.is_deferred() {
                continue;
            }
            let taken = core::mem::replace(seg, OutSeg::Owned(Vec::new()));
            #[cfg_attr(not(debug_assertions), allow(unused_mut))]
            let mut owned = taken.into_owned(src, src_base);
            #[cfg(debug_assertions)]
            vec_poison::fill(&mut owned);
            *seg = OutSeg::Owned(owned);
        }
    }

    /// Absorb [hashed_end, end) into the frame checksum.
    fn hash_to(&mut self, end: u64) {
        debug_assert!(self.hashed_end <= end && end <= self.pos);
        let range = (self.hashed_end - self.buf_base) as usize..(end - self.buf_base) as usize;
        // Disjoint field borrows: the hasher mutates while the input
        // only reads.
        let Self {
            hasher, owned, buf, ..
        } = self;
        let input = match owned {
            Some(view) => Self::view_bytes(view),
            None => buf,
        };
        hasher.hash_tail(&input[range]);
        self.hashed_end = end;
    }

    /// Lease the pool workers at the first posted job: parked threads from
    /// the cross-encoder pool first (a handoff costs ~10 us against the
    /// ~130 us a fresh eight-thread spawn+join pays), fresh spawns making
    /// up the rest.
    fn ensure_workers(&mut self) {
        if self.pool_threads.is_empty() {
            for _ in 0..self.workers {
                let slot = if let Some(slot) = take_parked_slot() {
                    assign_lease(&slot, self.shared.clone());
                    slot
                } else {
                    let slot = Arc::new(WorkerSlot {
                        state: Mutex::new(WorkerSlotState::Serving(self.shared.clone())),
                        wake: Condvar::new(),
                    });
                    if let Err(e) = std::thread::Builder::new().spawn({
                        let slot = slot.clone();
                        move || pool_thread(slot)
                    }) {
                        // No thread ever serves this lease: retire the
                        // slot so Drop's leave-wait passes, then surface
                        // the failure like the raw spawn's unwrap did.
                        leave_lease(&slot, true);
                        panic!("worker spawn failed: {e}");
                    }
                    slot
                };
                self.pool_threads.push(slot);
            }
        }
    }

    /// Resume a worker panic at the write/finish that observes it. The
    /// unclaimed queue jobs are aborted (completed empty, so the counts and
    /// the in-order assembly run to completion), the in-flight ones run
    /// out, and the panic surfaces with the frame state settled.
    ///
    /// Observable (`poisoned`, `inner.poison`) combinations, by the publish
    /// order in [`QueueShared::publish_poison`]:
    /// - `(false, None)`: healthy — no-op.
    /// - `(false, Some)`: impossible (the payload is stored before the flag).
    /// - `(true, Some)`: a live poison — take it, abort the unclaimed queue, wait out the in-flight
    ///   jobs, resume the unwind.
    /// - `(true, None)`: unreachable — the flag never precedes the payload, and once taken this
    ///   thread resumes before any re-entry (the posting thread is the only caller). It panics
    ///   rather than returns: returning would assemble a frame missing the poisoned job's bytes as
    ///   Ok — the exact corruption the publish ordering exists to prevent — so an invariant breach
    ///   here must fail fast, not deliver silently.
    fn surface_poison(&mut self) {
        if !self.shared.poisoned.load(Ordering::Acquire) {
            return;
        }
        if self.shared_row.is_some() {
            self.retire_shared_row_build(None);
        }
        let payload = {
            let mut inner = self.shared.inner.lock().unwrap();
            match inner.poison.take() {
                None => panic!(
                    "poison flag set but the payload is gone: the flag must never be observed \
                     ahead of the payload (see QueueShared::publish_poison)"
                ),
                Some(payload) => {
                    while let Some(job) = inner.queue.pop_front() {
                        job.abort();
                        if matches!(job.kind, JobKind::Encode { .. }) {
                            self.shared.n_incomplete.fetch_sub(1, Ordering::Release);
                        }
                    }
                    payload
                },
            }
        };
        while !self.quiescent() {
            self.wait_progress();
        }
        self.assemble_ready();
        std::panic::resume_unwind(payload);
    }

    fn emit_header(&mut self) {
        if !self.header_emitted {
            // The header precedes every job segment by construction: the
            // first post runs this before anything can assemble, and the
            // flush/finish paths emit it ahead of their own posts.
            let header = self.header.clone();
            self.push_out_segment(OutSeg::Owned(header));
            self.header_emitted = true;
        }
    }
}

impl Drop for MtEncoderCore {
    fn drop(&mut self) {
        if let Some(build) = &self.shared_row {
            build.gate.abort();
        }
        if !self.pool_threads.is_empty() {
            // The leases run their queues out (workers claim until the
            // queue drains) and leave at the shutdown flag; the per-slot
            // wait is the join equivalent — the encoder's buffer must not
            // move while any lease can still touch it.
            self.shared.inner.lock().unwrap().shutdown = true;
            self.shared.wake.notify_all();
            for slot in self.pool_threads.drain(..) {
                wait_leave(&slot, &self.shared);
            }
        }
        // The accumulate buffer outlives the encoder in the thread-local
        // pool (see take_pooled_buf); every worker has exited by now, so
        // nothing reads it anymore. Its length carries the ever-initialized
        // extent to the buffer's next encoder.
        let mut buf = core::mem::take(&mut self.buf);
        self.retire_ldm_chain();
        self.retire_fast_prefix();
        // SAFETY: [0, init_len) is initialized (the pump's zero-fill and
        // reads); the extent never exceeds the capacity.
        unsafe { buf.set_len(self.init_len.min(buf.capacity())) };
        return_pooled_buf(buf);
        // Every retired generation's readers ran their last read before the
        // leases above were joined, and the spare is parked only for this
        // stream: all three hand their faulted pages to the pool.
        if let Some(spare) = self.spare.take() {
            return_pooled_buf(spare);
        }
        for retired in self.retired.drain(..) {
            let mut buf = retired.buf;
            // SAFETY: [0, init_len) is initialized (see `RetiredBuf`).
            unsafe { buf.set_len(retired.init_len.min(buf.capacity())) };
            return_pooled_buf(buf);
        }
    }
}

/// The page-aligned part of the whole capacity of a buffer at `base`: the range
/// the hugepage advice covers. Same inward rounding as the release's spans
/// ([`rounded_span`]), and the page size is injected so the grid can pin it.
#[cfg(target_os = "linux")]
fn hugepage_advice_span(base: usize, capacity: usize, page: usize) -> Option<(usize, usize)> {
    rounded_span(base, base + capacity, page)
}

/// Advise MADV_HUGEPAGE over the buffer's whole capacity: the accumulate
/// buffer is written densely at burst scale, and on THP=madvise machines its
/// first touch otherwise pays one fault per page — milliseconds at the spans
/// the growing grid reaches. `madvise` requires a page-aligned range, so the
/// advice rounds to the kernel's page size ([`page_size`]); 16 and 64 KiB page
/// kernels reject a 4 KiB-rounded range with `EINVAL`. Pure placement hint:
/// THP=always machines map it huge anyway, THP=never ignores it, and a kernel
/// built without THP rejects `MADV_HUGEPAGE` outright, so the return stays
/// unchecked (unlike the release, which drops resident pages).
#[cfg(target_os = "linux")]
fn advise_hugepages(buf: &Vec<u8>) {
    let base = buf.as_ptr() as usize;
    let Some((lo, hi)) = hugepage_advice_span(base, buf.capacity(), page_size()) else {
        return;
    };
    let addr = core::ptr::without_provenance_mut::<libc::c_void>(lo);
    // SAFETY: lo..hi spans the pages backing the buffer's capacity, and
    // madvise is advisory — a failing call leaves the mapping untouched.
    unsafe { libc::madvise(addr, hi - lo, libc::MADV_HUGEPAGE) };
}

#[cfg(not(target_os = "linux"))]
fn advise_hugepages(_buf: &Vec<u8>) {}

/// The retired generation's byte spans outside `covered`: the head below its
/// lowest reader and the tail above its newest one. `covered` is
/// [`MtEncoderCore::frozen_coverage`]'s pair, clamped into the generation, so
/// neither difference wraps and `head + tail <= len`.
fn uncovered_spans(base: u64, len: u64, covered: (u64, u64)) -> (usize, usize) {
    let (lo, hi) = covered;
    debug_assert!(base <= lo && lo <= hi && hi <= base + len);
    ((lo - base) as usize, (len - (hi - base)) as usize)
}

/// The kernel's page size, resolved once per process. `madvise` accepts only
/// page-aligned ranges, and the size is not the 4 KiB the x86-64 target runs:
/// 16 and 64 KiB page kernels reject every 4 KiB-rounded range with `EINVAL`.
#[cfg(target_os = "linux")]
fn page_size() -> usize {
    static PAGE_SIZE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *PAGE_SIZE.get_or_init(|| {
        // SAFETY: `_SC_PAGESIZE` is a constant query and `sysconf` is
        // thread-safe.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        // A failed query leaves 0, and `rounded_span` rounds every span away
        // on it: a release needs the granularity the kernel honors.
        usize::try_from(size).unwrap_or(0)
    })
}

/// The page-aligned part of `[lo, hi)`: both ends round inward, so a page that
/// is only partly inside the span stays resident. `None` when less than one
/// page is inside, and for a `page` that cannot be a page size (0 from a failed
/// query).
#[cfg(target_os = "linux")]
fn rounded_span(lo: usize, hi: usize, page: usize) -> Option<(usize, usize)> {
    if !page.is_power_of_two() {
        return None;
    }
    let mask = page - 1;
    let lo = lo.wrapping_add(mask) & !mask;
    let hi = hi & !mask;
    (lo < hi).then_some((lo, hi))
}

/// Drop the resident pages of the first `head` and the last `tail` bytes of
/// `buf`: the retired generation's spans outside its readers' coverage (see
/// `MtEncoderCore::frozen_coverage`). `MADV_DONTNEED` zeroes whole pages, so
/// both spans round inward to the kernel's page size ([`page_size`]) and a
/// partially covered boundary page stays mapped. A rejected advice releases
/// nothing, which is why the rounding has to match the size the kernel
/// honors; the debug check reports a rejection.
#[cfg(target_os = "linux")]
fn release_uncovered(buf: &[u8], head: usize, tail: usize) {
    debug_assert!(head + tail <= buf.len(), "release past the generation");
    let page = page_size();
    let base = buf.as_ptr() as usize;
    let end = base + buf.len();
    let spans = [
        rounded_span(base, base + head, page),
        rounded_span(end - tail, end, page),
    ];
    for (lo, hi) in spans.into_iter().flatten() {
        let addr = core::ptr::without_provenance_mut::<libc::c_void>(lo);
        // SAFETY: [lo, hi) lies inside the allocation (the caller clamps both
        // spans into it) and outside every frozen view, and the advice only
        // zeroes those pages.
        let rc = unsafe { libc::madvise(addr, hi - lo, libc::MADV_DONTNEED) };
        // A page-aligned span inside the mapping is accepted; a rejection
        // means the alignment differs from `page_size` and the release is a
        // silent no-op there.
        debug_assert_eq!(rc, 0, "madvise rejected the release {lo:#x}..{hi:#x}");
    }
}

#[cfg(not(target_os = "linux"))]
fn release_uncovered(_buf: &[u8], _head: usize, _tail: usize) {}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;
    use crate::{
        InputShape,
        decoding::FrameDecoder,
        tests::mem_gate::{HeavyMem, heavy_mem},
    };

    /// The frame-level balanced store verdict (see `frame_bal_head`)
    /// gates like the bulk planner's plain-lattice verdict (see
    /// `mt::plain_job_balanced_store`): level 9 past the probe's size bar
    /// takes the text-class alphabet's row twin, and the narrow alphabet,
    /// the short frame and every other row keep the chain.
    #[test]
    fn frame_bal_head_gates_the_plain_lattice_classes() {
        // A `syms`-wide LCG alphabet: the verdict's 8 KiB sample reads the
        // full width.
        fn alphabet(len: usize, syms: u8) -> Vec<u8> {
            let mut state = 0x9e37_79b9_7f4a_7c15u64;
            (0..len)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    ((state >> 33) as u8) % syms
                })
                .collect()
        }
        let mib = 1024 * 1024;
        let gated = |level: Level, syms: u8, len: usize| {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(level).workers(4));
            let data = alphabet(len, syms);
            core.write(&data).unwrap();
            core.frame_bal_head().is_some()
        };
        // The RowHead band (text) past the bar arms; the wide dll band and
        // the narrow json/skewed bands keep the chain.
        assert!(gated(Level::Balanced, 64, 8 * mib + 4096));
        assert!(gated(Level::Balanced, 200, 8 * mib + 4096));
        assert!(!gated(Level::Balanced, 16, 8 * mib + 4096));
        assert!(!gated(Level::Balanced, 40, 8 * mib + 4096));
        // The bar and the row.
        assert!(!gated(Level::Balanced, 64, 8 * mib - 1));
        assert!(!gated(Level::Fast, 64, 8 * mib + 4096));
    }

    /// An unpledged hinted Growing stream never runs the chain capture
    /// lattice, so its level-9 wide-head frame resolves the row twin like
    /// the hint-less open stream instead of the capture class's chain
    /// storage. The wide fixture's repeated head window makes the capture
    /// head screen accept the band and the 220-symbol alphabet clear the
    /// storage verdict's width bar.
    #[test]
    fn hinted_growing_stream_resolves_the_row_twin() {
        let mib = 1024 * 1024;
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut data: Vec<u8> = (0..9 * mib)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((state >> 33) as u8) % 220
            })
            .collect();
        // One repeated 8-byte head window at the common stride multiple of
        // the 128 KiB and 2 MiB capture screens; 220 symbols clear both
        // screens' alphabet bars.
        let head = data[..8].to_vec();
        data[13325..13333].copy_from_slice(&head);
        let hint = EncoderOptions::new(Level::Balanced)
            .workers(4)
            .with_input_shape(InputShape {
                len: Some(64 * mib as u64),
                window_log: None,
            });
        let mut hinted = MtEncoderCore::new(&hint);
        hinted.write(&data).unwrap();
        assert!(matches!(hinted.grid, JobGrid::Growing));
        assert!(
            hinted.frame_bal_head().is_some(),
            "the hinted Growing stream must resolve the row twin"
        );
        hinted.finish().unwrap();
        let hinted_frame = undelivered(&hinted);
        let mut open = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        open.write(&data).unwrap();
        assert!(open.frame_bal_head().is_some());
        open.finish().unwrap();
        let open_frame = undelivered(&open);
        assert_eq!(hinted_frame, open_frame);
        assert_eq!(
            crate::bulk::decompress(&hinted_frame, data.len()).unwrap(),
            data
        );
    }

    /// A flush below the probe's size bar resolves the chain for the frame
    /// and the verdict is final: the same wide head that arms past the bar
    /// stays on the chain once the stream has flushed short of it, so no
    /// later write can move the frame's storage.
    #[test]
    fn frame_bal_head_latches_a_short_flush_to_the_chain() {
        let mib = 1024 * 1024;
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let data: Vec<u8> = (0..9 * mib)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((state >> 33) as u8) % 64
            })
            .collect();
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        core.write(&data[..4 * mib]).unwrap();
        core.flush_block();
        assert!(matches!(core.bal_store, FrameBalStore::Chain));
        core.write(&data[4 * mib..]).unwrap();
        assert!(matches!(core.bal_store, FrameBalStore::Chain));
        // The control: the same bytes without the short flush clear the bar
        // and take the row twin.
        let mut reference = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        reference.write(&data).unwrap();
        assert!(reference.frame_bal_head().is_some());
    }

    /// The far-dead strip cap follows the frame storage's search domain,
    /// not the chain row's: the level-9 storage verdict's row twin reads
    /// 16 MiB, so a dead frame whose jobs parse that twin keeps its reach
    /// (the stock 4 MiB chain domain would drop emittable candidates),
    /// while a narrow-alphabet frame keeps the chain and its cap. The
    /// explicit `Disable` entry starts the frame far-dead without the
    /// screens and reads the same reach.
    #[test]
    fn far_dead_strip_caps_at_the_frame_storage_reach() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024;
        // A `syms`-wide LCG alphabet: random enough that no 8-gram repeat
        // dominates the far screen's stride, and the 8 KiB storage sample
        // reads the full width.
        let alphabet = |syms: u8| -> Vec<u8> {
            let mut state = 0x9e37_79b9_7f4a_7c15u64;
            (0..32 * mib)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    ((state >> 33) as u8) % syms
                })
                .collect()
        };
        let dead = |data: &[u8], mode: crate::LdmMode| {
            let mut core = MtEncoderCore::new(
                &EncoderOptions::new(Level::Balanced)
                    .workers(4)
                    .long_distance_matching(mode),
            );
            core.write(data).unwrap();
            let row = core.frame_bal_head().is_some();
            core.resolve_far_class();
            assert!(core.far_class.dead(), "the fixture must resolve dead");
            (row, core.strip_span())
        };
        // 64 symbols: the RowHead band, below the head screen's 128-symbol
        // bar (so the class dies).
        assert_eq!(
            dead(&alphabet(64), crate::LdmMode::Auto),
            (true, BALANCED_ROW_REACH)
        );
        // 40 symbols: the storage verdict keeps the chain, whose search
        // domain is the stock 4 MiB reach.
        assert_eq!(dead(&alphabet(40), crate::LdmMode::Auto), (false, 4 * mib));
        assert_eq!(
            dead(&alphabet(64), crate::LdmMode::Disable),
            (true, BALANCED_ROW_REACH)
        );
        assert_eq!(
            dead(&alphabet(40), crate::LdmMode::Disable),
            (false, 4 * mib)
        );
    }

    /// The explicit `Disable` entry's cap follows the frame storage in the
    /// bytes, not only in the reach: a text-class (RowHead) head's jobs
    /// parse the row twin, so the chain row's 4 MiB cap drops the 5 MiB
    /// twins the row's 16 MiB search domain serves. The storage-reach
    /// frame is the denser one and both decode.
    #[test]
    fn disabled_strip_cap_follows_the_frame_storage_reach() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024;
        // A 70-symbol alphabet reads the text band (48-96 distinct bytes)
        // in the 8 KiB storage sample.
        let mut state = 0x5d5d_9e37_79b9_7f4au64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut bytes = |len: usize| (0..len).map(|_| (rand() % 70) as u8).collect::<Vec<_>>();
        let head = bytes(256 * 1024);
        // Five mutated copies of a 5 MiB unit: past the 4 MiB chain reach
        // and inside the row twin's 16 MiB.
        let unit = bytes(5 * mib);
        let mut data = Vec::with_capacity(4 * head.len() + 5 * unit.len());
        for (src, copies) in [(&head, 4u32), (&unit, 5u32)] {
            for copy in 0..copies {
                for (i, &b) in src.iter().enumerate() {
                    let mutated = i % 4096 == (copy as usize * 1024) % 4096;
                    data.push(if mutated {
                        b ^ 0x5a
                    } else {
                        b
                    });
                }
            }
        }
        let hint = InputShape {
            len: Some(data.len() as u64),
            window_log: None,
        };
        let encode = |reach: Option<usize>| {
            let mut core = MtEncoderCore::new(
                &EncoderOptions::new(Level::from_zstd(9))
                    .workers(16)
                    .with_input_shape(hint)
                    .long_distance_matching(crate::LdmMode::Disable),
            );
            if let Some(reach) = reach {
                // The chain row's stock cap the dead entry used to keep.
                core.far_class = FarClass::Dead { strip_reach: reach };
                core.job_ldm = LdmArming::FarDead;
            }
            core.write(&data).unwrap();
            assert!(
                core.frame_bal_head().is_some(),
                "the fixture must take the row twin"
            );
            core.finish().unwrap();
            undelivered(&core)
        };
        let storage = encode(None);
        let chain = encode(Some(4 * mib));
        assert_eq!(crate::bulk::decompress(&storage, data.len()).unwrap(), data);
        assert_eq!(crate::bulk::decompress(&chain, data.len()).unwrap(), data);
        assert!(
            storage.len() + data.len() / 16 < chain.len(),
            "the storage reach keeps the twins the chain cap drops: {} vs {}",
            storage.len(),
            chain.len()
        );
    }

    /// The pledged chain-row capture's engagement predicate at its
    /// boundaries. The same decision arms the donation (see
    /// `post_donation`) and flips the jobs (see
    /// `engage_midsize_capture`), so the edges are load-bearing: inside
    /// the mid-size band the source-clamped window arms LDM only under
    /// the `JobPrefix` bar, a `Job`-armed donation would parse its span
    /// without LDM there, and at W26 and beyond the windowed band takes
    /// over — the publisher's plan (see [`LdmChain`]) and the adopters'
    /// schedule key on the same band. The test head is wide (dll-shaped):
    /// a narrow head's probe never resolves a capture frame.
    #[test]
    fn chain_capture_band_boundaries() {
        // Wide-alphabet head with 8-byte repeats: passes the head screen.
        let mut patterns = Vec::new();
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..96 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut head = Vec::new();
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < MAX_BLOCK_SIZE as usize {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        let mib = 1024 * 1024;
        let band = InputShape {
            len: Some(24 * mib),
            window_log: None,
        };
        // Row 9's source-clamped window is W25: the mid-size band's
        // window.
        assert_eq!(
            chain_capture_band(Level::Balanced, band, &head, crate::LdmMode::Auto),
            Some(CaptureBand::MidSize { window: 1 << 25 })
        );
        // The frame's explicit switch rides the canonical predicate: an
        // armed Disable stands the lattice down, the caller's own gate or
        // not.
        assert_eq!(
            chain_capture_band(Level::Balanced, band, &head, crate::LdmMode::Disable),
            None
        );
        // At W26 the full-window band takes over: the windowed capture's
        // publisher arms with the same engagement.
        let above = InputShape {
            len: Some(64 * mib),
            window_log: None,
        };
        assert_eq!(
            chain_capture_band(Level::Balanced, above, &head, crate::LdmMode::Auto),
            Some(CaptureBand::Windowed { window: 1 << 26 })
        );
        // Below the band there are no prefix strips worth sharing.
        let below = InputShape {
            len: Some(8 * mib),
            window_log: None,
        };
        assert_eq!(
            chain_capture_band(Level::Balanced, below, &head, crate::LdmMode::Auto),
            None
        );
        // An open-ended stream never flips (a Growing grid has no capture).
        let open = InputShape::default();
        assert_eq!(
            chain_capture_band(Level::Balanced, open, &head, crate::LdmMode::Auto),
            None
        );
        // A uniform head fails the capture's head screen.
        let zeros = vec![0u8; MAX_BLOCK_SIZE as usize];
        assert_eq!(
            chain_capture_band(Level::Balanced, band, &zeros, crate::LdmMode::Auto),
            None
        );
        // Not the LDM chain row: no capture at any size.
        assert_eq!(
            chain_capture_band(Level::from_zstd(10), band, &head, crate::LdmMode::Auto),
            None
        );
        assert_eq!(
            chain_capture_band(Level::from_zstd(13), band, &head, crate::LdmMode::Auto),
            None
        );
    }

    fn textish(len: usize) -> Vec<u8> {
        let words: [&[u8]; 13] = [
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

    /// Deterministic tiled content: a pseudo-random tile repeated, so the
    /// 128 KiB head is repeat-free across its scan but the 4 MiB sample
    /// carries the far-twin density (`bt_domain_sparse_wide` +
    /// `far_twin_density`) without the LDM head screen.
    fn tiled_wide(len: usize, period: usize) -> Vec<u8> {
        let mut tile = Vec::with_capacity(period);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        while tile.len() < period {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            tile.extend_from_slice(&state.to_le_bytes());
        }
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let take = period.min(len - out.len());
            out.extend_from_slice(&tile[..take]);
        }
        out
    }

    /// The opt grid pin stages the 4 MiB head sample before any post: a
    /// forced small-window shape whose first growing epoch posts below that
    /// span must keep the pin disarmed, independent of how much pooled
    /// buffer capacity the stream starts with.
    #[test]
    fn open_opt_grid_pin_requires_an_epoch_past_the_head_sample() {
        let small_window = InputShape {
            len: None,
            window_log: Some(10),
        };
        let core = MtEncoderCore::new(
            &EncoderOptions::new(Level::Opt)
                .workers(2)
                .with_input_shape(small_window),
        );
        assert!(
            matches!(core.grid, JobGrid::Growing),
            "the open opt stream starts on the growing grid"
        );
        assert!(
            !core.opt_grid_pending,
            "a first epoch below the 4 MiB sample must not arm the grid pin"
        );
        let stock = MtEncoderCore::new(&EncoderOptions::new(Level::Opt).workers(2));
        assert!(
            stock.opt_grid_pending,
            "the stock-window open opt frame still stages for the pin"
        );
    }

    #[test]
    fn open_opt_grid_pins_the_sparse_wide_tiled_head() {
        let mib = 1024 * 1024usize;
        let tiled = tiled_wide(far_screen::SCREEN_SPAN + 16, 300 * 1024);
        assert!(bt_domain_sparse_wide(
            &tiled[..tiled.len().min(BT_DOMAIN_DENSE_SPAN)]
        ));
        assert!(far_screen::far_twin_density(
            &tiled[..far_screen::SCREEN_SPAN]
        ));
        assert!(!ldm_head_parses(&tiled[..MAX_BLOCK_SIZE as usize]));
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Opt).workers(8));
        core.write(&tiled[..mib * 4]).unwrap();
        let tree_strip =
            MatchGeneratorDriver::opt_tree_strip_for(Level::Opt, core.shape, core.frame_opt_fill())
                as usize;
        assert!(matches!(
            core.grid,
            JobGrid::Fixed(size) if size == opt_pinned_job_size(tree_strip)
        ));
        drop(core);
        assert!(matches!(
            MtEncoderCore::new(&EncoderOptions::new(Level::Opt).workers(8)).grid,
            JobGrid::Growing
        ));
    }

    /// Dense-long binary head for the open feed arming test: 1 KiB
    /// pseudo-random blocks cycled so the head's sampled twins carry
    /// common lengths past the dense-class bar (the
    /// `BtDomain::DenseCompare` class the open feed key reads).
    fn feed_dense_head(len: usize) -> Vec<u8> {
        let mut blocks = Vec::new();
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..8 {
            let mut block = Vec::with_capacity(1024);
            while block.len() < 1024 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                block.extend_from_slice(&state.to_le_bytes());
            }
            blocks.push(block);
        }
        let mut head = Vec::with_capacity(len);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            let b = &blocks[(pick >> 33) as usize % blocks.len()];
            let take = b.len().min(len - head.len());
            head.extend_from_slice(&b[..take]);
        }
        head
    }

    /// The open opt feed on the growing grid gates a job on the feed's
    /// covering block chunk exactly like the fixed grid: a worker-count
    /// cap whose last job end sits off the 128 KiB lattice holds that job
    /// until the chunk covering its end is buffered.
    #[test]
    fn open_feed_growing_grid_gates_on_the_covering_block_chunk() {
        let mib = 1024 * 1024u64;
        let workers = 5u32;
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Opt).workers(workers));
        assert!(matches!(core.grid, JobGrid::Growing));
        core.feed = Some(SerialLdmFeed::new_open(1 << 26, 64 << 10));
        let mut o = 0u64;
        loop {
            let (lo, size) = core.growing_epoch(o);
            let end = lo + u64::from(workers) * size;
            if end % u64::from(MAX_BLOCK_SIZE) != 0 {
                core.job_start = end - size;
                let cover = core.feed_cover(end);
                assert!(
                    cover > end && cover - end < u64::from(MAX_BLOCK_SIZE),
                    "an off-lattice epoch end has a strictly later chunk boundary"
                );
                core.pos = end;
                assert!(
                    !core.post_due(end),
                    "the epoch's last job must wait for its covering feed chunk"
                );
                core.pos = cover;
                assert!(
                    core.post_due(end),
                    "the job posts once the covering chunk is buffered"
                );
                break;
            }
            o = end;
            assert!(
                o < 2 * 1024 * mib,
                "worker count {workers} must reach an off-lattice epoch cap"
            );
        }
    }

    #[test]
    fn open_opt_feed_arms_at_the_grid_strip_span() {
        let mib = 1024 * 1024usize;
        let head = feed_dense_head(mib);
        assert!(!bt_domain_sparse_wide(&head[..BT_DOMAIN_DENSE_SPAN]));
        let mut data = Vec::with_capacity(9 * mib);
        while data.len() < 9 * mib {
            data.extend_from_slice(&head);
        }
        // The staging span and the resulting feed geometry are worker-count
        // and write-cadence independent: explode the writes for one worker
        // count and hand the others the whole 9 MiB at once.
        for workers in [2u32, 4, 8] {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Opt).workers(workers));
            if workers == 4 {
                core.write(&data[..8 * mib]).unwrap();
                assert!(matches!(core.opt_feed, OptFeed::Pending));
                assert!(
                    core.feed.is_none(),
                    "a write below the staging span must keep the stock schedule"
                );
                core.write(&data[8 * mib..9 * mib]).unwrap();
            } else {
                core.write(&data[..9 * mib]).unwrap();
            }
            assert!(
                matches!(core.opt_feed, OptFeed::Engaged),
                "the open dense-long head must arm the feed at {workers} workers"
            );
            assert_eq!(core.feed.as_ref().map(SerialLdmFeed::window), Some(1 << 26));
            assert_eq!(core.overlap, 1 << 26);
            assert_eq!(
                core.grid_overlap,
                8 * mib,
                "the widening keeps the Growing grid's own strip at {workers} workers"
            );
            assert!(
                matches!(core.grid, JobGrid::Growing),
                "the dense-long class keeps the growing grid"
            );
        }
    }

    /// The feed's stream-side arming bars at the core level: a multi-job
    /// pledge inside the buffer cap engages (the head long since staged),
    /// while a pledge past the cap stays on the per-job model — a wrap
    /// would recycle the frame head the feed's window view needs, and
    /// which span a wrap keeps is a recycling-timing function.
    /// The queue's undelivered bytes, concatenated: the frame a staged,
    /// undelivered core holds (the tests read finished cores).
    fn undelivered(core: &MtEncoderCore) -> Vec<u8> {
        let mut out = Vec::with_capacity(core.pending_output());
        let (src, src_base) = input_parts(&core.buf, core.owned.as_ref(), core.buf_base);
        for (i, seg) in core.out_queue.iter().enumerate() {
            let from = if i == 0 {
                core.queue_read
            } else {
                0
            };
            let at = out.len();
            out.resize(at + seg.len() - from, 0);
            seg.copy_range(from, seg.len(), &mut out[at..], src, src_base);
        }
        out
    }

    #[test]
    fn opt_feed_arming_caps_at_the_buffer() {
        // The engagement reads the process-global feed switch; serialize
        // against the tests that stand it down under this lock.
        let _switch = crate::encoding::mt::FEED_TEST_SWITCH.lock().unwrap();
        let mib = 1024 * 1024u64;
        let mut head = Vec::new();
        let mut state = 0x243f_6a88_85a3_08d3u64;
        let patterns: Vec<_> = (0..96)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                state.to_le_bytes()
            })
            .collect();
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < mib as usize {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        let armed = &EncoderOptions::new(Level::Opt)
            .workers(4)
            .pledged_size(Some(33 * mib + 1));
        let mut core = MtEncoderCore::new(armed);
        core.write(&head).unwrap();
        assert!(matches!(core.opt_feed, OptFeed::Engaged));
        // The engagement widens the strip to the feed's own window (the
        // R95 widened adoption): 33 MiB clamps the row window at 2^26.
        let window = core.feed.as_ref().expect("engaged").window();
        assert_eq!(window, 1 << 26);
        assert_eq!(core.overlap, window as usize);

        let capped = &EncoderOptions::new(Level::Opt)
            .workers(4)
            .pledged_size(Some(BUF_CAP_MAX as u64));
        let mut core = MtEncoderCore::new(capped);
        core.write(&head).unwrap();
        assert!(matches!(core.opt_feed, OptFeed::Off));
        assert!(core.feed.is_none());
    }

    /// The cap keys on the feed shape, not the pledge (see
    /// `resolve_opt_feed`): a resident source is whole-stream-resident by
    /// construction — no buffer to recycle, no wrap to lose the frame head —
    /// so an owned-source frame past the cap arms the feed while the
    /// buffered twin stands it down. The source here ends far short of the
    /// pledge, so the frame fails its mismatch gate right after the
    /// engagement and the test reads the arming off the error path.
    #[test]
    fn opt_feed_owned_source_arms_past_the_cap() {
        // The engagement reads the process-global feed switch; serialize
        // against the tests that stand it down under this lock.
        let _switch = crate::encoding::mt::FEED_TEST_SWITCH.lock().unwrap();
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024u64;
        let mut head = Vec::new();
        let mut state = 0x243f_6a88_85a3_08d3u64;
        let patterns: Vec<_> = (0..96)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                state.to_le_bytes()
            })
            .collect();
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < mib as usize {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        let over_cap = &EncoderOptions::new(Level::Opt)
            .workers(4)
            .pledged_size(Some(BUF_CAP_MAX as u64 + mib));
        let mut core = MtEncoderCore::new_owned_source(over_cap, None, OwnedView::new(&head));
        assert!(matches!(
            core.pump_owned(&head),
            Err(crate::Error::PledgedSizeMismatch { .. })
        ));
        assert!(matches!(core.opt_feed, OptFeed::Engaged));
        assert!(core.feed.is_some());
    }

    /// A pledged fixed-grid frame reserves its whole declared extent up to
    /// the single-pass ceiling (see `reserve_decided`): a wrap's compaction
    /// may only run once every posted job completed, so a stream past the
    /// open cap pays the in-flight batch's whole straggler lag for one
    /// recycle. Past the ceiling the stock wrap stands, and an open stream
    /// keeps the open cap.
    #[test]
    fn pledged_reserve_covers_the_single_pass_extent() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024u64;
        let mut core = MtEncoderCore::new(
            &EncoderOptions::new(Level::Balanced)
                .workers(4)
                .pledged_size(Some(BUF_CAP_MAX as u64 + 8 * mib)),
        );
        core.reserve_decided();
        assert!(core.buf.capacity() >= BUF_CAP_MAX + 8 * mib as usize);
        drop(core);
        release_retained_buf_for_tests();
        // Past the ceiling the ceiling itself is the reserve, and the wrap
        // recycle stays available.
        let past = MtEncoderCore::new(
            &EncoderOptions::new(Level::Balanced)
                .workers(4)
                .pledged_size(Some(2 * PLEDGED_BUF_MAX as u64)),
        );
        assert_eq!(past.buf_max(), PLEDGED_BUF_MAX);
        drop(past);
        let mut open = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        assert_eq!(open.buf_max(), BUF_CAP_MAX);
        open.reserve_decided();
        assert_eq!(open.buf.capacity(), BUF_CAP_MAX);
    }

    /// The hinted single-pass cap keys on a deep row's 32+ MiB overlap and a
    /// declared length strictly past [`BUF_CAP_MAX`] up to [`HINTED_BUF_MAX`].
    #[test]
    fn hinted_single_pass_cap_gates_deep_open_streams() {
        let mib = 1024 * 1024u64;
        let deep = 64 * 1024 * 1024;
        assert_eq!(
            hinted_single_pass_cap(deep, Some(400 * mib)),
            Some(HINTED_BUF_MAX)
        );
        // Exact gate boundaries: the 32 MiB overlap edge and both hint ends.
        assert_eq!(
            hinted_single_pass_cap(32 * 1024 * 1024, Some(400 * mib)),
            Some(HINTED_BUF_MAX)
        );
        assert_eq!(
            hinted_single_pass_cap(32 * 1024 * 1024 - 1, Some(400 * mib)),
            None
        );
        assert_eq!(hinted_single_pass_cap(deep, Some(BUF_CAP_MAX as u64)), None);
        assert_eq!(
            hinted_single_pass_cap(deep, Some(BUF_CAP_MAX as u64 + 1)),
            Some(HINTED_BUF_MAX)
        );
        assert_eq!(
            hinted_single_pass_cap(deep, Some(HINTED_BUF_MAX as u64)),
            Some(HINTED_BUF_MAX)
        );
        assert_eq!(
            hinted_single_pass_cap(deep, Some(HINTED_BUF_MAX as u64 + 1)),
            None
        );
        assert_eq!(hinted_single_pass_cap(deep, Some(600 * mib)), None);
        assert_eq!(
            hinted_single_pass_cap(2 * 1024 * 1024, Some(400 * mib)),
            None
        );
        assert_eq!(hinted_single_pass_cap(deep, None), None);
        let hinted = EncoderOptions::new(Level::Balanced)
            .workers(4)
            .with_input_shape(InputShape::default().with_len(400 * mib));
        let core = MtEncoderCore::new(&hinted);
        assert_eq!(core.buf_max(), HINTED_BUF_MAX);
        assert!(core.spare.is_none());
        // Shallow rows keep the stock open cap at the same hint.
        let shallow = EncoderOptions::new(Level::Fast)
            .workers(4)
            .with_input_shape(InputShape::default().with_len(400 * mib));
        let shallow_core = MtEncoderCore::new(&shallow);
        assert_eq!(shallow_core.buf_max(), BUF_CAP_MAX);
        // A pledge past the open cap keeps the fixed-grid ceiling instead.
        let pledged = EncoderOptions::new(Level::Balanced)
            .workers(4)
            .pledged_size(Some(BUF_CAP_MAX as u64 + 8 * mib));
        let pledged_core = MtEncoderCore::new(&pledged);
        assert_eq!(pledged_core.buf_max(), PLEDGED_BUF_MAX);
    }

    /// The frame-level LDM split cache arms only on the unpledged,
    /// dictionary-free, far-alive row frame with a 32 MiB strip and no
    /// other prefill owner; every excluded shape declines, and the cache is
    /// shared by pointer across the frame's eligible posts.
    #[test]
    fn ldm_split_cache_arms_only_for_open_far_alive_row_jobs() {
        let row = || FrameBalStore::Row(Arc::from(vec![0u8; 16].into_boxed_slice()));
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        core.bal_store = row();
        core.far_class = FarClass::Alive;
        core.overlap = 32 * 1024 * 1024;
        assert!(core.ldm_splits_subject());
        assert!(core.ldm_splits.is_none());
        let first = core.job_ldm_splits();
        let second = core.job_ldm_splits();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(core.ldm_splits.is_some());

        core.overlap = 32 * 1024 * 1024 - 1;
        assert!(!core.ldm_splits_subject());
        core.overlap = 32 * 1024 * 1024;

        core.bal_store = FrameBalStore::Chain;
        assert!(!core.ldm_splits_subject());
        core.bal_store = row();

        core.job_ldm = LdmArming::JobPrefix;
        assert!(!core.ldm_splits_subject());
        core.job_ldm = LdmArming::FarDead;
        assert!(!core.ldm_splits_subject());
        core.job_ldm = LdmArming::Job;

        core.ldm_mode = crate::LdmMode::Disable;
        assert!(!core.ldm_splits_subject());
        core.ldm_mode = crate::LdmMode::Auto;

        core.pledged = Some(1 << 30);
        assert!(!core.ldm_splits_subject());
        core.pledged = None;

        let dict = Arc::new(crate::encoding::dictionary::EncDictionary::parse(&[1, 2, 3]).unwrap());
        core.dict = Some(dict);
        assert!(!core.ldm_splits_subject());
        core.dict = None;

        core.feed = Some(SerialLdmFeed::new_open(1 << 26, 64 << 10));
        assert!(!core.ldm_splits_subject());
        core.feed = None;

        core.ldm_chain = Some(LdmChain {
            state: take_pooled_state(),
            med: 0,
            stop: 0,
            cadence: 0,
            publishes: Vec::new(),
            upto: 0,
            next_pub: 0,
            done: true,
            parked: None,
            staged: Vec::new(),
        });
        assert!(!core.ldm_splits_subject());
        core.ldm_chain = None;
        assert!(core.ldm_splits_subject());

        // Pledged chain capture: the mid-size and windowed capture lattices
        // arm on their JobPrefix chain jobs, while fast capture, deep LDM,
        // other stores and short strips decline.
        core.pledged = Some(1 << 30);
        core.bal_store = FrameBalStore::Chain;
        core.far_class = FarClass::Alive;
        core.job_ldm = LdmArming::JobPrefix;
        core.overlap = 64 * 1024 * 1024;
        assert!(core.ldm_splits_subject());
        core.overlap = 32 * 1024 * 1024 - 1;
        assert!(!core.ldm_splits_subject());
        core.overlap = 64 * 1024 * 1024;
        core.ldm_chain = Some(LdmChain {
            state: take_pooled_state(),
            med: 0,
            stop: 0,
            cadence: 0,
            publishes: Vec::new(),
            upto: 0,
            next_pub: 0,
            done: true,
            parked: None,
            staged: Vec::new(),
        });
        assert!(core.ldm_splits_subject());
        core.ldm_chain = None;
        core.fast_capture = FastCapture::Engaged { med: 0 };
        assert!(!core.ldm_splits_subject());
        core.fast_capture = FastCapture::Stock;
        core.deep_ldm = DeepLdm::Engaged;
        assert!(!core.ldm_splits_subject());
        core.deep_ldm = DeepLdm::Off;
        core.bal_store = FrameBalStore::Row(Arc::from(vec![0u8; 16].into_boxed_slice()));
        assert!(!core.ldm_splits_subject());
        core.bal_store = FrameBalStore::Chain;
        core.ldm_mode = crate::LdmMode::Disable;
        assert!(!core.ldm_splits_subject());
        core.ldm_mode = crate::LdmMode::Auto;
        core.feed = Some(SerialLdmFeed::new_open(1 << 26, 64 << 10));
        assert!(!core.ldm_splits_subject());
        core.feed = None;
        assert!(core.ldm_splits_subject());
    }

    /// A pledged chain capture arms the shared split cache and keeps the
    /// bulk frame byte for byte at two worker counts: the cached fills run
    /// in the capture path, so the pin covers the full write/finish flow
    /// through the capture lattice and its snapshot adopters.
    #[test]
    fn pledged_capture_arms_split_cache_and_keeps_bulk_bytes() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024;
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut data: Vec<u8> = (0..33 * mib)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((state >> 33) as u8) % 220
            })
            .collect();
        // One repeated 8-byte window on the 128 KiB capture screen's stride
        // multiple; the 220 symbols clear its sampled alphabet bar.
        let head = data[..8].to_vec();
        data[13325..13333].copy_from_slice(&head);
        let options = |workers| {
            EncoderOptions::new(Level::Balanced)
                .workers(workers)
                .checksum(false)
                .pledged_size(Some(data.len() as u64))
        };
        let bulk = crate::bulk::compress_with(&data, &options(4)).unwrap();
        for workers in [4u32, 8] {
            let mut core = MtEncoderCore::new(&options(workers));
            core.write(&data).unwrap();
            assert!(
                core.ldm_splits.is_some(),
                "pledged capture must arm the split cache at w{workers}"
            );
            core.finish().unwrap();
            assert_eq!(
                undelivered(&core),
                bulk,
                "pledged capture frame moved at w{workers}"
            );
        }
    }

    /// The unpledged schedule keeps a burst's jobs equal while a pledged one
    /// keeps the fixed bulk grid.
    #[test]
    fn growing_grid_scales_jobs_with_stream() {
        let unpledged = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
        let floor = unpledged.job_end(0);
        assert_eq!(floor, MIN_JOB_SIZE.max(unpledged.overlap) as u64);
        // Epochs of 4 jobs double the size: the job at 60 MiB opens the
        // 16 MiB epoch, and every job it bursts with is equally large.
        let mib = (1024 * 1024) as u64;
        assert_eq!(unpledged.job_end(60 * mib) - 60 * mib, 16 * mib);
        for o in [0, floor, 60 * mib - 1, 60 * mib, 61 * mib] {
            let (lo, size) = unpledged.growing_epoch(o);
            assert_eq!(unpledged.growing_epoch_end(o), lo + 4 * size);
        }

        let pledged = MtEncoderCore::new(
            &EncoderOptions::new(Level::Fastest)
                .workers(4)
                .pledged_size(Some(64 * 1024 * 1024)),
        );
        assert_eq!(
            pledged.job_end(0),
            pledged.job_end(32 * 1024 * 1024) - 32 * 1024 * 1024
        );
    }

    /// The open btlazy stream's twin-dense Dense pin: the growing grid's
    /// strip-sized epochs replay the cold sort on every job, so the class
    /// re-grids to the same pinned `Fixed` grid bulk and pledged cut. The
    /// fixture is a tile-dense 70-symbol head: Dense at the 128 KiB class
    /// verdict (wide alphabet, long twins), far-twin-dense over the 4 MiB
    /// screen, and below the LDM alphabet bar so the deep band stays off.
    #[test]
    fn open_btlazy_twin_dense_dense_head_pins_the_grid() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024usize;
        let mut state = 0x243f_6a88_85a3_08d3u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let block: Vec<u8> = (0..4096).map(|_| (rand() % 70) as u8).collect();
        let data: Vec<u8> = block.iter().copied().cycle().take(32 * mib).collect();
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Best).workers(4));
        core.write(&data).unwrap();
        core.resolve_bt_domain();
        assert_eq!(core.bt_domain, Some(BtDomain::DenseCompare));
        assert!(
            matches!(core.grid, JobGrid::Fixed(size) if size == 4 * core.overlap),
            "the open grid must take the four-strip pin"
        );
    }

    /// The open btlazy grid pin stages the same 4 MiB head sample: a
    /// forced small-window shape whose first growing epoch ends below that
    /// span keeps the growing grid, independent of pooled buffer capacity
    /// and write cadence.
    #[test]
    fn open_btlazy_grid_pin_requires_an_epoch_past_the_head_sample() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024usize;
        let mut state = 0x243f_6a88_85a3_08d3u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let block: Vec<u8> = (0..4096).map(|_| (rand() % 70) as u8).collect();
        let data: Vec<u8> = block.iter().copied().cycle().take(4 * mib).collect();
        let mut core = MtEncoderCore::new(
            &EncoderOptions::new(Level::Best)
                .workers(2)
                .with_input_shape(InputShape {
                    len: None,
                    window_log: Some(19),
                }),
        );
        core.buf.extend_from_slice(&data);
        core.pos = data.len() as u64;
        core.resolve_bt_domain();
        assert!(
            matches!(core.bt_domain, Some(BtDomain::DenseCompare)),
            "the fixture head must resolve the dense twin class"
        );
        assert!(
            matches!(core.grid, JobGrid::Growing),
            "a first epoch below the 4 MiB sample must not pin the grid"
        );
        assert_eq!(
            growing_first_epoch_end(512 * 1024, 2),
            2 * mib as u64,
            "the small-window first epoch sits below the sample"
        );
    }

    /// The open deep band resolves onto the pinned bulk grid, not a
    /// ramped lattice: the staged head (wide alphabet with 8-byte
    /// repeats) arms the class and sets `Fixed(btlazy_job_size(overlap))`,
    /// matching the pledged and bulk job size so the armed open bytes are
    /// worker-independent apart from the header.
    #[test]
    fn open_deep_band_regrids_to_the_pinned_bulk_grid() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mut patterns = Vec::new();
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..128 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut block = Vec::with_capacity(1024);
        let mut pick = 0xdead_beef_cafeu64;
        while block.len() < 1024 {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            block.extend_from_slice(&patterns[(pick >> 33) as usize % patterns.len()]);
        }
        let data: Vec<u8> = block.iter().copied().cycle().take(256 * 1024).collect();
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Best).workers(4));
        core.write(&data).unwrap();
        core.resolve_bt_domain();
        let strip = core.overlap;
        core.pos = DEEP_LDM_STAGE_SPAN;
        core.resolve_deep_ldm();
        assert!(matches!(core.deep_ldm, DeepLdm::Engaged));
        assert!(
            matches!(core.grid, JobGrid::Fixed(size) if size == btlazy_job_size(strip)),
            "the open deep band must use the pinned bulk job size"
        );
    }

    /// The open deep band arms the serial LDM feed only on the dense-long
    /// binary head class (`BtDomain::DenseCompare`): both the dense fixture
    /// and a wide sparse head pass the deep band's alphabet/repeat screen,
    /// and only the dense head arms `feed`; job zero keeps the cold
    /// windowed start either way.
    #[test]
    fn open_dense_binary_deep_band_arms_the_serial_ldm_feed() {
        let dense = feed_dense_head(MAX_BLOCK_SIZE as usize);
        assert_eq!(
            bt_domain_class(&dense[..MAX_BLOCK_SIZE as usize]),
            BtDomain::DenseCompare
        );
        assert!(!bt_domain_sparse_wide(&dense[..MAX_BLOCK_SIZE as usize]));
        assert!(ldm_head_parses(&dense[..MAX_BLOCK_SIZE as usize]));
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Best).workers(4));
        core.write(&dense).unwrap();
        core.pos = DEEP_LDM_STAGE_SPAN;
        core.resolve_bt_domain();
        let strip = core.overlap;
        assert_eq!(strip, 1 << 21, "the compare-volume class takes 2 MiB");
        core.resolve_deep_ldm();
        assert!(matches!(core.deep_ldm, DeepLdm::Engaged));
        assert_eq!(btlazy_job_size(strip), 8 << 20);
        assert!(matches!(core.grid, JobGrid::Fixed(size) if size == btlazy_job_size(strip)));
        assert_eq!(core.overlap, 1 << 26);
        assert_eq!(
            core.feed.as_ref().map(SerialLdmFeed::window),
            Some(1 << 26),
            "the dense-long binary head arms the open serial LDM feed"
        );
        assert!(core.deep_feed_windowed_job0(0));
        assert!(!core.deep_feed_windowed_job0(btlazy_job_size(strip) as u64));

        // A wide sparse head with a short repeat passes the deep band's
        // head screens but stays outside the dense-long branch: the
        // windowed per-job fill keeps the frame.
        let mut sparse = Vec::with_capacity(MAX_BLOCK_SIZE as usize);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        while sparse.len() < MAX_BLOCK_SIZE as usize {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            sparse.extend_from_slice(&state.to_le_bytes());
        }
        sparse.truncate(MAX_BLOCK_SIZE as usize);
        let key: [u8; 8] = sparse[..8].try_into().unwrap();
        sparse[4095..4103].copy_from_slice(&key);
        assert_eq!(bt_domain_class(&sparse), BtDomain::Dense);
        assert!(bt_domain_sparse_wide(&sparse));
        assert!(ldm_head_parses(&sparse));
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Best).workers(4));
        core.write(&sparse).unwrap();
        core.pos = DEEP_LDM_STAGE_SPAN;
        core.resolve_bt_domain();
        let strip = core.overlap;
        assert_eq!(strip, 1 << 22, "the sparse wide class keeps 4 MiB");
        core.resolve_deep_ldm();
        assert!(matches!(core.deep_ldm, DeepLdm::Engaged));
        assert!(core.feed.is_none());
        assert!(matches!(core.grid, JobGrid::Fixed(size) if size == btlazy_job_size(strip)));
    }

    /// The Growing grid's job size stops doubling at the buffer-scale cap
    /// (see `growing_job_cap`), and an overlap above the cap clamps the
    /// first epoch too — a whole epoch stages before it posts, so the
    /// staged span must stay bounded for any stream length.
    #[test]
    fn growing_grid_caps_job_size() {
        let mib = 1024 * 1024u64;
        // Fastest at w8: overlap 768 KiB, so the cap is the strip-adjusted
        // BUF_CAP_MAX share. Deep in the stream every epoch runs at it.
        let core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(8));
        let cap = core.growing_job_cap() as u64;
        assert_eq!(cap, (BUF_CAP_MAX as u64 - core.overlap as u64) / 8);
        for o in [512 * mib, 4096 * mib] {
            let (lo, size) = core.growing_epoch(o);
            assert_eq!(size, cap, "past the ladder the epoch size sits at the cap");
            assert_eq!(
                core.growing_epoch(o + 1024 * mib).1,
                cap,
                "no further growth"
            );
            assert_eq!(
                core.growing_epoch_end(o),
                lo + 8 * cap,
                "capped epochs keep the burst span bounded"
            );
        }
        // Balanced at w8: the 64 MiB whole-window strip exceeds the cap, so
        // the first epoch's jobs clamp to it instead of staging
        // burst_jobs x 64 MiB up front.
        let core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(8));
        let cap = core.growing_job_cap() as u64;
        assert_eq!(core.overlap as u64, 64 * mib);
        assert!(cap < core.overlap as u64);
        assert_eq!(core.job_end(0), cap);
        assert_eq!(core.growing_epoch_end(0), 8 * cap);
        // strip + staged epoch stays at the buffer's own scale.
        assert!(core.overlap as u64 + 8 * cap <= BUF_CAP_MAX as u64);
    }

    /// The staging gate's wide-head stand-down: a chain-row stream whose
    /// head predicts Keep resolves its reach at staging without ever
    /// posting a donation. `choice` stays Keep, no donation task runs, and
    /// the donated-state carry a resolved Keep verdict installs
    /// (`resolve_probe`) never appears, so job zero parses undonated. A
    /// narrow head posts the donation as before, pinned mid-stream on the
    /// growing grid where no epoch is due yet; the poll at the next
    /// `post_ready` consumes a landed verdict for free, so the post shows
    /// as the parked wait or as the carry the Keep verdict installed.
    #[test]
    fn wide_head_stages_keep_without_donation() {
        let mib = 1024 * 1024usize;
        let data = dllish(16 * mib);
        assert!(
            head_predicts_keep(&data),
            "dllish's head is the wide class the stand-down bets on"
        );
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        core.write(&data[..8 * mib]).unwrap();
        assert!(!core.probe_pending);
        assert!(core.probe_wait.is_none());
        assert_eq!(core.choice, ReachChoice::Keep);
        assert!(
            core.donation.is_none(),
            "the stand-down resolves Keep before any post"
        );
        core.write(&data[8 * mib..]).unwrap();
        core.finish().unwrap();
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));

        // Narrow twin: a 16-symbol tile repeated at a near-local lag
        // (skewed's shape) posts the donation. The observation point stays
        // mid-stream where no epoch is due, but a landed verdict is
        // consumed for free at the next `post_ready` poll, so the wait may
        // already be resolved here; the Keep verdict's donated carry
        // (see `resolve_probe`) is the posted wait's other trace.
        let mut tile = Vec::with_capacity(16 * 1024);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        while tile.len() < 16 * 1024 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            tile.push((state >> 33) as u8 % 16);
        }
        let mut narrow = Vec::with_capacity(16 * mib);
        while narrow.len() < 16 * mib {
            narrow.extend_from_slice(&tile);
        }
        assert!(!head_predicts_keep(&narrow));
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        core.write(&narrow[..8 * mib]).unwrap();
        assert!(!core.probe_pending);
        assert!(
            core.probe_wait.is_some() || core.donation.is_some(),
            "a narrow head still posts the donation"
        );
        core.write(&narrow[8 * mib..]).unwrap();
        core.finish().unwrap();
        let mut out = vec![0u8; narrow.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
        assert_eq!((n, &out[..n]), (narrow.len(), &narrow[..]));
    }

    /// The donated continuation's span bound (mtjobs finding 1): the
    /// growing tail re-slice floors its jobs at MIN_JOB_SIZE, half the
    /// probe span, so an open balanced stream at five workers or more
    /// whose total lands in [PROBE_MIN_FRAME, 2 * burst_jobs MiB) cuts
    /// job zero below the span while the donation is parked, and the
    /// assembled frame encodes the band between job one and the span
    /// twice. Pinned across that band at R85's live parameters (eight
    /// workers, a 16-symbol unit repeated at a 1 MiB lag: narrow head,
    /// Keep verdict), with the below-gate control and the span-edge
    /// total on either side, all in one process so pooled residue stays
    /// an input dimension.
    #[test]
    fn donated_span_survives_the_growing_tail_reslice() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024usize;
        let mut unit = Vec::with_capacity(mib);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        while unit.len() < mib {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            unit.push((state >> 33) as u8 % 16);
        }
        // The band edges: below the staging gate no donation exists, the
        // gate itself opens the band, and 2 x burst_jobs MiB re-slices
        // job zero exactly onto the span.
        for total in [
            reach_probe::PROBE_MIN_FRAME as usize - 128 * 1024,
            reach_probe::PROBE_MIN_FRAME as usize,
            12 * mib,
            15 * mib,
            16 * mib,
        ] {
            let mut data = Vec::with_capacity(total);
            while data.len() < total {
                let take = (total - data.len()).min(mib);
                data.extend_from_slice(&unit[..take]);
            }
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(8));
            core.write(&data).unwrap();
            if total as u64 >= reach_probe::PROBE_MIN_FRAME {
                assert!(
                    core.probe_wait.is_some() || core.donation.is_some(),
                    "the narrow head keeps the donation at {total}"
                );
            }
            core.finish().unwrap();
            assert_eq!(
                core.choice,
                ReachChoice::Keep,
                "the 1 MiB lag is the keep class"
            );
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
            assert_eq!((n, &out[..n]), (data.len(), &data[..]), "total {total}");
        }
    }

    /// Open row-twin tail fixture: 64 printable symbols in a 256 KiB block
    /// repeated over the frame, so the balanced head resolves RowHead, the
    /// reach probe keeps the stock reach (the period sits past the shrink
    /// reach) and the far screen caps the strip (every repeat inside the
    /// 4 MiB reach).
    fn row_tail_fixture(len: usize) -> Vec<u8> {
        let mut block = vec![0u8; 256 * 1024];
        let mut state = 0x1234_5678_9abc_def0u64;
        for b in &mut block {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            *b = b'a' + ((state >> 33) % 64) as u8;
        }
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let take = (len - out.len()).min(block.len());
            out.extend_from_slice(&block[..take]);
        }
        out
    }

    /// The open row twin's finish tail arms the shared row-strip build and
    /// every adopter roundtrips: fail here if the demand gate, the snapshot
    /// ownership transfer or the pooled builder spill leaves a frame
    /// unbuildable or run-dependent. Same-worker runs repeat in one process
    /// so pooled table and spare residue is an input dimension.
    #[test]
    fn open_row_tail_shared_strip_is_pooled_deterministic() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let mib = 1024 * 1024usize;
        let data = row_tail_fixture(16 * mib);
        let mut reference = Vec::new();
        for workers in [4u32, 8] {
            let mut frames = Vec::new();
            for _ in 0..2 {
                let mut core =
                    MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(workers));
                core.write(&data).unwrap();
                core.finish_begin().unwrap();
                assert!(
                    core.shared_row.is_some(),
                    "the open row tail arms the shared build at {workers} workers"
                );
                while !core.finished {
                    core.finish_step(false).unwrap();
                }
                let frame = undelivered(&core);
                let mut out = vec![0u8; data.len()];
                let mut decoder = FrameDecoder::new();
                let n = decoder.decode_all(&frame, &mut out).unwrap();
                assert_eq!((n, &out[..n]), (data.len(), &data[..]));
                frames.push(frame);
            }
            assert_eq!(
                frames[0], frames[1],
                "pooled runs must encode the same frame at {workers} workers"
            );
            if workers == 8 {
                reference = frames.pop().unwrap();
            }
        }
        // A warm pooled pass on the eight-worker grid matches the reference
        // after the four-worker frame left its own table geometry behind.
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(8));
        core.write(&data).unwrap();
        core.finish().unwrap();
        assert_eq!(undelivered(&core), reference);
    }

    /// A frame poison observed while the finish drain waits for the shared
    /// row-strip build's first demand must abort the gate under its own
    /// guard and wake searching adopters, not deadlock on a second lock of
    /// the gate monitor.
    #[test]
    fn shared_row_demand_wait_aborts_on_poison() {
        let gate = Arc::new(StreamRowGate {
            share: Monitor::new(SharedStripPublish {
                published: Vec::new(),
                demanded: false,
                aborted: false,
                finished: 0,
                adopters: 1,
            }),
            poison: Mutex::new(None),
        });
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(1));
        core.shared_row = Some(StreamRowBuild {
            gate: gate.clone(),
            starts: vec![1024],
            next: 0,
            filled: 0,
            builder: Some(take_pooled_state()),
        });
        core.shared.inner.lock().unwrap().poison = Some(alloc::boxed::Box::new(43u32));
        core.shared.poisoned.store(true, Ordering::Release);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            core.wait_shared_row_demand();
            tx.send(()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the poison must abort the shared-row wait, not deadlock the gate lock");
        assert!(
            gate.share.lock().aborted,
            "the abort wakes waiting adopters"
        );
    }

    /// The finish drain's segment advance observes a frame poison or an
    /// all-gated adopter set and retires the builder with the gate aborted,
    /// so no adopter can wait on a snapshot the drain will never publish.
    #[test]
    fn shared_row_advance_retires_on_poison_and_all_gated() {
        let make_gate = |adopters: usize| {
            Arc::new(StreamRowGate {
                share: Monitor::new(SharedStripPublish {
                    published: Vec::new(),
                    demanded: false,
                    aborted: false,
                    finished: 0,
                    adopters,
                }),
                poison: Mutex::new(None),
            })
        };
        // Poison before the segment advance: retire and abort immediately.
        let gate = make_gate(1);
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(1));
        core.shared_row = Some(StreamRowBuild {
            gate: gate.clone(),
            starts: vec![1024],
            next: 0,
            filled: 0,
            builder: Some(take_pooled_state()),
        });
        core.shared.inner.lock().unwrap().poison = Some(alloc::boxed::Box::new(43u32));
        core.shared.poisoned.store(true, Ordering::Release);
        assert!(!core.advance_shared_row(), "the poisoned build must retire");
        assert!(core.shared_row.is_none());
        assert!(gate.share.lock().aborted);

        // Every adopter ended without touching a table: retire the build
        // and abort the gate so no snapshot is demanded.
        let gate = make_gate(1);
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(1));
        core.shared_row = Some(StreamRowBuild {
            gate: gate.clone(),
            starts: vec![1024],
            next: 0,
            filled: 0,
            builder: Some(take_pooled_state()),
        });
        gate.share.lock().finished = 1;
        assert!(
            !core.advance_shared_row(),
            "the all-gated set must retire the build"
        );
        assert!(core.shared_row.is_none());
        assert!(gate.share.lock().aborted);
    }

    /// The finish tail's shared prefix fill stands down (see
    /// [`SPF_BUILD_ENGAGED`]): an eligible one-epoch stream must not build
    /// and must still roundtrip through the stock per-job fills. Failing
    /// here after re-enabling the build means the adoption pin
    /// (`SpfPlan::pick`'s newest-at-or-below schedule and the run-to-run
    /// frame equality) has to be restored with it.
    #[test]
    fn spf_finish_tail_build_stands_down() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let data = spfish(16 * 1024 * 1024);
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Balanced).workers(4));
        core.write(&data).unwrap();
        // The growing grid's first epoch spans far past this stream:
        // nothing posted, the finish tail owns every job and the build's
        // eligibility holds.
        assert_eq!(core.job_start, 0);
        assert!(core.build_spf(core.pos).is_none());
        core.finish().unwrap();
        let frame = undelivered(&core);
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&frame, &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// The open fast capture arms its shared prefix walk and every
    /// above-median job adopts or cold-fills it without moving the frame
    /// bytes: fail here if the walk's purity contract (a banked prefix
    /// equals the cold fill of the same span) breaks.
    #[test]
    fn fast_open_capture_prefix_walk_roundtrips() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let data = dllish(2 * far_screen::SCREEN_SPAN);
        let mut frames = Vec::new();
        for workers in [4, 8] {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(workers));
            core.write(&data).unwrap();
            assert!(
                matches!(core.fast_capture, FastCapture::Engaged { .. }),
                "the fixture must arm the open capture"
            );
            assert!(core.fast_prefix.is_some());
            core.finish().unwrap();
            let frame = undelivered(&core);
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder.decode_all(&frame, &mut out).unwrap();
            assert_eq!((n, &out[..n]), (data.len(), &data[..]));
            frames.push(frame);
        }
        assert_eq!(
            frames[0], frames[1],
            "the capture lattice is worker-count free below the 60 MiB split"
        );
    }

    /// The pledged-size contract on the mt core itself: a write pushing the
    /// fed total past the pledge fails that write itself (libzstd's
    /// srcSize_wrong at the first overrun); an under-run still slips past
    /// every write and fails finish before anything is assembled or closed.
    #[test]
    fn pledged_mismatch_fails_write_and_finish() {
        // Over-run: the offending write refuses, nothing staged.
        let mut core = MtEncoderCore::new(
            &EncoderOptions::new(Level::Fastest)
                .workers(4)
                .pledged_size(Some(10)),
        );
        match core.write(&[b'x'; 20]) {
            Err(crate::Error::PledgedSizeMismatch {
                pledged: 10,
                actual: 20,
            }) => {},
            other => panic!("over-run: got {other:?}"),
        }
        assert!(!core.is_finished());
        assert_eq!(core.pending_output(), 0);
        // Exactly-pledged input must still succeed through finish.
        core.write(&[b'x'; 10]).unwrap();
        core.finish().unwrap();

        // Under-run: detected at finish.
        let mut core = MtEncoderCore::new(
            &EncoderOptions::new(Level::Fastest)
                .workers(4)
                .pledged_size(Some(100)),
        );
        core.write(&[b'x'; 20]).unwrap();
        match core.finish() {
            Err(crate::Error::PledgedSizeMismatch {
                pledged: 100,
                actual: 20,
            }) => {},
            other => panic!("under-run: got {other:?}"),
        }
        assert!(!core.is_finished());
        assert_eq!(core.pending_output(), 0);
    }

    /// A stream ending exactly on an epoch boundary has its last jobs
    /// already posted (and possibly still in flight) at finish: the tail
    /// path must not skip their assembly, and a flush at the same point
    /// must still surface them (visibility promise).
    #[test]
    fn epoch_end_finish_assembles_pending() {
        let mib = 1024 * 1024usize;
        // Fastest with 4 workers: the first epoch is exactly 4 MiB.
        let data = textish(4 * mib);
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
        core.write(&data).unwrap();
        core.finish().unwrap();
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));

        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
        core.write(&data).unwrap();
        core.flush_block();
        assert!(core.pending_output() > 0);
        core.finish().unwrap();
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// The stepped drain's handoff contract: past EOF every pump pull
    /// advances one `finish_step(true)` slice, and a slice must be able to
    /// return with assembled output undelivered while a later job is still
    /// pending — the read path delivers between slices, so bytes flow
    /// during the straggler wait instead of stacking behind it. A pull
    /// that returns while `finishing && !finished` can only have taken the
    /// handoff arm (the step blocks otherwise), so the state itself is the
    /// pin. The fixture needs the straggler window in every profile: the
    /// tail's textish parse runs orders of magnitude slower than the
    /// pump's memcpy even in release, so the last job is still running
    /// when the EOF pull steps the drain and the random-head jobs'
    /// assemblies land while it runs. A random-only fixture collapses
    /// that margin under the assemble cost in release and the pin goes
    /// racy.
    #[test]
    fn finish_step_hands_off_undelivered_output() {
        // The read loop's own shape: pull, deliver through `split_output`
        // (the wall-maintaining consumer), pull again.
        fn deliver(core: &mut MtEncoderCore, delivered: &mut Vec<u8>) {
            while core.pending_output() > 0 {
                let mut chunk = vec![0u8; core.pending_output()];
                let n = core.split_output(&mut chunk);
                delivered.extend_from_slice(&chunk[..n]);
            }
        }
        // A random head (free of the long-match skips that make fully
        // compressible fixtures finish inside a feed pull) plus a slow
        // textish tail carrying the straggler job.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut data = (0..8 * 1024 * 1024)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                (state >> 33) as u8
            })
            .collect::<Vec<_>>();
        data.extend_from_slice(&textish(4 * 1024 * 1024));
        let mut core = MtEncoderCore::new(
            &EncoderOptions::new(Level::Opt)
                .workers(2)
                .pledged_size(Some(data.len() as u64)),
        );
        let mut src = &data[..];
        let mut delivered = Vec::new();
        let mut handed_off = false;
        while !core.is_finished() {
            core.pump_direct(&mut src).unwrap();
            if core.finishing && !core.finished {
                handed_off = true;
            }
            deliver(&mut core, &mut delivered);
        }
        deliver(&mut core, &mut delivered);
        assert!(
            handed_off,
            "some finish step must hand off undelivered output"
        );
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&delivered, &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// `close_empty`'s closing shape: a stream that fed nothing closes
    /// through the read path's own steps — the single EOF pull runs
    /// `finish_begin` and the first `finish_step`, which finds no pending
    /// job and closes through `finish_end`'s empty raw last block — the
    /// single-threaded path's own closer, not a dedicated empty-frame arm.
    #[test]
    fn empty_stream_closes_through_the_step_path() {
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(2));
        let mut src = &b""[..];
        core.pump_direct(&mut src).unwrap();
        assert!(core.is_finished(), "the empty close needs no second pull");
        assert!(core.close_empty);
        // The frame ends with the empty raw last block (a 3-byte header:
        // last-block bit set, raw type, size 0), behind the checksum the
        // `hash` feature's default appends.
        let cksum = cfg!(feature = "hash") as usize * 4;
        let frame = undelivered(&core);
        let tail = &frame[frame.len() - cksum - 3..frame.len() - cksum];
        assert_eq!(tail, &[1, 0, 0], "the closer is the empty raw last block");
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut []).unwrap();
        assert_eq!(n, 0);
    }

    /// Scripted writer: each scripted call accepts n bytes (or errors); past
    /// the script everything is accepted.
    struct ScriptedWriter {
        script: VecDeque<std::io::Result<usize>>,
        received: Vec<u8>,
    }

    impl std::io::Write for ScriptedWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match self.script.pop_front() {
                Some(Ok(n)) => {
                    let n = n.min(buf.len());
                    self.received.extend_from_slice(&buf[..n]);
                    Ok(n)
                },
                Some(Err(e)) => Err(e),
                None => {
                    self.received.extend_from_slice(buf);
                    Ok(buf.len())
                },
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Regression: a partial underlying write followed by an error must keep
    /// the undelivered tail in the output buffer so the retry resumes there —
    /// clearing on error dropped a frame stretch the writer never received.
    #[test]
    fn write_output_to_preserves_tail_on_error() {
        let data = textish(4 * 1024 * 1024);
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
        core.write(&data).unwrap();
        core.flush_block();
        assert!(core.pending_output() > 0);
        let mut flaky = ScriptedWriter {
            script: [
                Ok(1),
                Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
            ]
            .into(),
            received: Vec::new(),
        };
        assert!(core.write_output_to(&mut flaky).is_err());
        assert_eq!(flaky.received.len(), 1);
        assert!(core.pending_output() > 0);
        // The retry resumes into the same writer; finish closes the frame.
        core.write_output_to(&mut flaky).unwrap();
        core.finish().unwrap();
        core.write_output_to(&mut flaky).unwrap();
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&flaky.received, &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// Cross-encoder lease reuse through the global thread pool:
    /// sequential encoders (whose workers park between encoders and are
    /// re-leased) stay byte-identical, and many encoders leasing
    /// concurrently all produce the reference bytes.
    #[test]
    fn pool_lease_reuse_deterministic() {
        let data = textish(512 * 1024);
        let mut reference = None;
        for _ in 0..4 {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(4));
            core.write(&data).unwrap();
            core.finish().unwrap();
            match &reference {
                Some(bytes) => assert_eq!(&undelivered(&core), bytes, "sequential reuse"),
                None => reference = Some(undelivered(&core)),
            }
        }
        let reference = reference.unwrap();
        let mut handles = Vec::new();
        for t in 0..16usize {
            let data = data.clone();
            let reference = reference.clone();
            handles.push(std::thread::spawn(move || {
                for _ in 0..4 {
                    let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(4));
                    core.write(&data).unwrap();
                    core.finish().unwrap();
                    assert_eq!(undelivered(&core), reference, "concurrent lease {t}");
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }

    /// Dropping mid-stream retires the leases with jobs possibly still
    /// queued or in flight: no hang, and the pool still serves a full
    /// encode identically afterwards.
    #[test]
    fn pool_drop_midstream() {
        let data = textish(9 * 1024 * 1024);
        for _ in 0..4 {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
            core.write(&data).unwrap();
            // Drop here: the first epoch's jobs are posted, later bytes
            // are not.
        }
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
        core.write(&data).unwrap();
        core.finish().unwrap();
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// A long unpledged stream crosses many growth points and burst/tail
    /// shapes; the frame must decode to the fed bytes, and — no flush
    /// involved — the frame bytes must not depend on how it was written.
    #[test]
    fn growing_grid_roundtrip() {
        let data = textish(20 * 1024 * 1024 + 31);
        let mut reference = None;
        for chunk in [1024 * 1024, 300 * 1024, usize::MAX] {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
            for piece in data.chunks(chunk) {
                core.write(piece).unwrap();
            }
            core.finish().unwrap();
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
            assert_eq!((n, &out[..n]), (data.len(), &data[..]), "chunk {chunk}");
            match &reference {
                Some(bytes) => assert_eq!(&undelivered(&core), bytes, "chunk {chunk}"),
                None => reference = Some(undelivered(&core)),
            }
        }
    }

    /// The retired generation's release covers exactly the spans no
    /// unfinished view reaches (see `MtEncoderCore::frozen_coverage`): a done
    /// job has read its view last, and a view into an older generation holds
    /// none of this one.
    #[test]
    fn frozen_coverage_spans_the_unfinished_views() {
        fn view_job(backing: &[u8], base: u64, end: usize, done: bool) -> Arc<Job> {
            Arc::new(Job {
                level: Level::Fastest,
                choice: ReachChoice::Keep,
                bt_domain: BtDomain::Far,
                opt_fill: OptStripFill::Ring,
                shape: InputShape {
                    len: None,
                    window_log: None,
                },
                dict: None,
                ldm_mode: crate::LdmMode::Auto,
                bal_head: None,
                head: None,
                kind: JobKind::Encode {
                    src: FrozenSrc {
                        ptr: backing.as_ptr(),
                        end,
                    },
                    first: 0,
                    last_frame_block: false,
                    overlap: 0,
                    ldm: LdmArming::Job,
                    ldm_splits: None,
                    spf: Mutex::new(JobSpfStream::None),
                    donation: Mutex::new(None),
                    view_base: base,
                    out: Mutex::new(EncodedSeg::default()),
                    done: core::sync::atomic::AtomicBool::new(done),
                },
            })
        }
        let backing = [0u8; 32];
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(1));
        core.pending.push_back(view_job(&backing, 2, 6, false));
        core.pending.push_back(view_job(&backing, 8, 4, false));
        // A done job reaching lower must not widen the retired allocation.
        core.pending.push_back(view_job(&backing, 1, 30, true));
        assert_eq!(core.frozen_coverage(0, 32), Some((2, 12)));
        assert_eq!(core.frozen_coverage(4, 32), Some((8, 12)));
        assert_eq!(core.frozen_coverage(12, 32), None);
        // The release's byte spans are derived from the pair: the head below
        // the lowest view and the tail above the newest one.
        assert_eq!(uncovered_spans(0, 32, (2, 12)), (2, 20));
        assert_eq!(uncovered_spans(4, 32, (8, 12)), (4, 24));
        // A view past the generation's end clamps to it instead of naming a
        // range outside the allocation.
        core.pending.push_back(view_job(&backing, 40, 8, false));
        assert_eq!(core.frozen_coverage(0, 32), Some((2, 32)));
        assert_eq!(uncovered_spans(0, 32, (2, 32)), (2, 0));
        // A census wholly outside the generation releases nothing.
        let mut past = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(1));
        past.pending.push_back(view_job(&backing, 40, 8, false));
        assert_eq!(past.frozen_coverage(0, 32), None);
    }

    /// The hugepage advice rounds its range like the release's spans: a
    /// constant 4 KiB mask is rejected with `EINVAL` on 16 and 64 KiB page
    /// kernels, where the placement hint then does nothing. The sizes are
    /// injected so the pin does not read the host's.
    #[cfg(target_os = "linux")]
    #[test]
    fn hugepage_advice_rounds_to_the_injected_page_size() {
        // A 4 KiB-aligned base that lands inside the first 64 KiB page, and a
        // capacity of eight 64 KiB pages: the 4 KiB mask would advise
        // 0x2000..0x42000, which no wider-page kernel accepts.
        let base = 0x2000;
        let capacity = 0x4_0000;
        for page in [4096usize, 16384, 65536] {
            let (lo, hi) = hugepage_advice_span(base, capacity, page).unwrap();
            assert_eq!(lo % page, 0, "advice start is not page-aligned");
            assert_eq!(hi % page, 0, "advice end is not page-aligned");
            assert_eq!(lo, base.next_multiple_of(page));
            assert_eq!(hi, (base + capacity) / page * page);
        }
        // Less than one page inside the capacity, and an unusable page size,
        // advise nothing rather than a misrounded range.
        assert_eq!(hugepage_advice_span(base, 0x1000, 65536), None);
        assert_eq!(hugepage_advice_span(base, capacity, 0), None);
        assert_eq!(hugepage_advice_span(base, capacity, 65536 + 1), None);
    }

    /// The release rounds its spans to the kernel's page size: a constant
    /// 4 KiB mask is rejected outright on 16 and 64 KiB page kernels, which
    /// made the whole release a silent no-op there. The sizes are injected so
    /// the pin does not read the host's.
    #[cfg(target_os = "linux")]
    #[test]
    fn release_spans_round_inward_to_the_page_size() {
        let base = 0x1_0000;
        for page in [4096usize, 16384, 65536] {
            // A span shorter than one page releases nothing; one page and a
            // partial page keep the page entirely inside them.
            assert_eq!(rounded_span(base, base + page / 2, page), None);
            assert_eq!(
                rounded_span(base, base + page, page),
                Some((base, base + page))
            );
            assert_eq!(
                rounded_span(base, base + page + 1, page),
                Some((base, base + page))
            );
            assert_eq!(
                rounded_span(base + page / 2, base + 2 * page, page),
                Some((base + page, base + 2 * page))
            );
            // The tail span rounds the same way from its own ends.
            assert_eq!(
                rounded_span(base + 2 * page, base + 3 * page - 1, page),
                None
            );
            assert_eq!(
                rounded_span(base + 2 * page, base + 3 * page, page),
                Some((base + 2 * page, base + 3 * page))
            );
            // An unusable size releases nothing rather than misrounding.
            assert_eq!(rounded_span(base, base + page, 0), None);
            assert_eq!(rounded_span(base, base + page, page + 1), None);
        }
    }

    /// The derivation behind the release's alignment, read from the host
    /// kernel: a failed query leaves 0, which rounds every span away and
    /// turns the release into a no-op no byte gate sees. The classes the
    /// rounding handles are 4, 16 and 64 KiB pages.
    #[cfg(target_os = "linux")]
    #[test]
    fn page_size_resolves_to_a_usable_alignment() {
        let page = page_size();
        assert!(
            page.is_power_of_two(),
            "page size {page} is not a power of two"
        );
        assert!(
            page >= 4096,
            "page size {page} is below the 4 KiB class the release rounds to"
        );
        assert_eq!(
            rounded_span(0, 4 * page, page),
            Some((0, 4 * page)),
            "the derived size does not round a whole span"
        );
    }

    /// One write_all far above the buffer cap must not size the reserve to
    /// the slice: growth stays the BUF_CAP_MAX ladder plus one bounded
    /// step, and the stream still round-trips — the write loop refills
    /// through bounded recycling steps while its posts open dead prefix to
    /// wrap.
    #[test]
    fn huge_single_write_bounds_reserve() {
        let _mem = heavy_mem(HeavyMem::CapScale);
        let len = BUF_CAP_MAX + BUF_CAP_MAX / 4;
        // A repeating ramp rather than zeros: a wrap releases the retired
        // generation's uncovered pages, and a zeroed live span would decode
        // equal to an all-zero payload.
        let input: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(4));
        core.write(&input).unwrap();
        let cap = core.buf.capacity();
        assert!(
            cap <= BUF_CAP_MAX + PUMP_STEP_MAX + 64 * 1024,
            "single huge write grew the reserve to {cap}"
        );
        // The wrap swaps generations instead of waiting, so the stream laps
        // with at most one generation retired behind its readers and a spare
        // parked for the next capture.
        assert!(core.buf_base > 0, "the lapping stream never wrapped");
        assert!(
            core.retired.len() <= 1,
            "retired {} generations",
            core.retired.len()
        );
        core.finish().unwrap();
        core.reap_generations();
        assert!(
            core.retired.is_empty(),
            "a drained stream kept a generation"
        );
        assert!(core.spare.is_some(), "the rotation parked no spare");
        let output = undelivered(&core);
        drop(core);
        let mut out = vec![1u8; len];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&output, &mut out).unwrap();
        assert_eq!(n, len);
        assert_eq!(out, input, "decoded content diverged");
    }

    /// A published poison observed by a drain must resume the unwind: the
    /// aborted job assembles as an empty slot like any completion, so a
    /// drain that returned instead would ship a frame missing the poisoned
    /// job's bytes as Ok. The state is built by hand (a real race's window
    /// is not schedulable): the worker's claimed job aborted and pending,
    /// the payload published behind the flag — exactly what
    /// `QueueShared::publish_poison` leaves behind.
    #[test]
    fn drain_all_resumes_published_poison() {
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(2));
        let job = Arc::new(Job {
            level: Level::Fastest,
            choice: ReachChoice::Keep,
            bt_domain: BtDomain::Far,
            opt_fill: OptStripFill::Ring,
            shape: InputShape {
                len: None,
                window_log: None,
            },
            dict: None,
            ldm_mode: crate::LdmMode::Auto,
            bal_head: None,
            head: None,
            kind: JobKind::Encode {
                // The job never runs; the view only needs a stable address
                // for the struct to exist.
                src: FrozenSrc::freeze(&core.buf, 0, 0),
                first: 0,
                last_frame_block: false,
                overlap: 0,
                ldm: LdmArming::Job,
                ldm_splits: None,
                spf: Mutex::new(JobSpfStream::None),
                donation: Mutex::new(None),
                view_base: 0,
                out: Mutex::new(EncodedSeg::default()),
                done: core::sync::atomic::AtomicBool::new(false),
            },
        });
        job.abort();
        core.pending.push_back(job);
        core.shared.inner.lock().unwrap().poison = Some(alloc::boxed::Box::new(41u32));
        core.shared.poisoned.store(true, Ordering::Release);
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            core.drain_all();
        }));
        let payload = attempt.expect_err("a published poison must resume, not drain as Ok");
        assert_eq!(payload.downcast_ref::<u32>(), Some(&41));
    }

    /// The drain livelock behind todo 39: a worker panic with another
    /// posted job still queued keeps `n_incomplete` above zero (workers
    /// stop claiming under the poison flag), so `drain_all` reaches
    /// `surface_poison` on neither branch and the poisoned `wait_progress`
    /// return spins the loop hot. The state is built by hand like the test
    /// above — the panicking worker's epilogue (publish, own decrement,
    /// tick) with the second job left unclaimed behind it — and the
    /// watchdog bounds the drain, so a regression fails the suite instead
    /// of hanging it.
    #[test]
    fn drain_all_surfaces_poison_behind_a_queued_job() {
        fn queued_job(core: &MtEncoderCore) -> Arc<Job> {
            Arc::new(Job {
                level: Level::Fastest,
                choice: ReachChoice::Keep,
                bt_domain: BtDomain::Far,
                opt_fill: OptStripFill::Ring,
                shape: InputShape {
                    len: None,
                    window_log: None,
                },
                dict: None,
                ldm_mode: crate::LdmMode::Auto,
                bal_head: None,
                head: None,
                kind: JobKind::Encode {
                    // The job never runs; the view only needs a stable
                    // address for the struct to exist.
                    src: FrozenSrc::freeze(&core.buf, 0, 0),
                    first: 0,
                    last_frame_block: false,
                    overlap: 0,
                    ldm: LdmArming::Job,
                    ldm_splits: None,
                    spf: Mutex::new(JobSpfStream::None),
                    donation: Mutex::new(None),
                    view_base: 0,
                    out: Mutex::new(EncodedSeg::default()),
                    done: core::sync::atomic::AtomicBool::new(false),
                },
            })
        }
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(1));
        let claimed = queued_job(&core);
        let queued = queued_job(&core);
        // The posts' registration (each post increments before the queue
        // push, see `post_job`).
        core.shared.n_incomplete.fetch_add(2, Ordering::Release);
        core.pending.push_back(claimed.clone());
        core.pending.push_back(queued.clone());
        // The claimed job left the queue before the panic; the queued one
        // never does (workers stop claiming under the poison flag).
        core.shared
            .inner
            .lock()
            .unwrap()
            .queue
            .push_back(queued.clone());
        // The panicking worker's epilogue from `serve_queue`'s Err arm:
        // publish (payload, flag, abort the claimed job), decrement its own
        // count, tick.
        core.shared
            .publish_poison(&claimed, alloc::boxed::Box::new(39u32));
        core.shared.n_incomplete.fetch_sub(1, Ordering::Release);
        core.shared.completed.fetch_add(1, Ordering::AcqRel);
        core.shared.progressed.notify_all();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                core.drain_all();
            }));
            tx.send(attempt).unwrap();
        });
        let attempt = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("drain_all must surface the poison, not spin on the queued job");
        let payload = attempt.expect_err("a published poison must resume, not drain as Ok");
        assert_eq!(payload.downcast_ref::<u32>(), Some(&39));
    }

    /// The fail-safe arm of the `(poisoned, poison)` table: a set flag with
    /// no payload behind it is unreachable by the publish ordering, but a
    /// silent return there would assemble a frame missing the poisoned
    /// job's bytes as Ok — the corruption 08df499c fixed. The breach must
    /// fail fast instead. State built by hand, like the test above.
    #[test]
    fn surface_poison_without_payload_panics() {
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(2));
        core.shared.poisoned.store(true, Ordering::Release);
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            core.surface_poison();
        }));
        let payload = attempt.expect_err("flag-without-payload must panic, not return");
        let msg = payload
            .downcast_ref::<&'static str>()
            .expect("panic payload is the invariant message");
        assert!(
            msg.contains("the flag must never be observed ahead of the payload"),
            "{msg}"
        );
    }

    /// The publish order behind the flag invariant: after
    /// `publish_poison`, a reader that sees the flag set finds the payload
    /// in the queue state, and the aborted job is done (assemblable).
    #[test]
    fn publish_poison_orders_payload_before_flag() {
        let core = MtEncoderCore::new(&EncoderOptions::new(Level::Fastest).workers(2));
        let job = Arc::new(Job {
            level: Level::Fastest,
            choice: ReachChoice::Keep,
            bt_domain: BtDomain::Far,
            opt_fill: OptStripFill::Ring,
            shape: InputShape {
                len: None,
                window_log: None,
            },
            dict: None,
            ldm_mode: crate::LdmMode::Auto,
            bal_head: None,
            head: None,
            kind: JobKind::Encode {
                src: FrozenSrc::freeze(&core.buf, 0, 0),
                first: 0,
                last_frame_block: false,
                overlap: 0,
                ldm: LdmArming::Job,
                ldm_splits: None,
                spf: Mutex::new(JobSpfStream::None),
                donation: Mutex::new(None),
                view_base: 0,
                out: Mutex::new(EncodedSeg::default()),
                done: core::sync::atomic::AtomicBool::new(false),
            },
        });
        core.shared
            .publish_poison(&job, alloc::boxed::Box::new(7u16));
        assert!(core.shared.poisoned.load(Ordering::Acquire));
        assert!(core.shared.inner.lock().unwrap().poison.is_some());
        assert!(job.is_done());
        // The caller (serve_queue) owns the counts: publish must not touch
        // them.
        assert_eq!(core.shared.n_incomplete.load(Ordering::Acquire), 0);
    }

    /// The open-length capture lattice's boundaries: the early refined
    /// offsets, then the 16 MiB grid, with the worker-keyed `[52, 68)`
    /// split at 60 MiB.
    #[test]
    fn open_capture_lattice_bounds() {
        let mib = 1024 * 1024u64;
        let early = 14 * mib + 3 * MAX_BLOCK_SIZE as u64;
        assert_eq!(early % MAX_BLOCK_SIZE as u64, 0, "block-aligned early cut");
        for workers in [1u32, 4, OPEN_CAPTURE_SPLIT_WORKERS, 16] {
            assert_eq!(MtEncoderCore::capture_boundary(0, workers), 4 * mib);
            assert_eq!(MtEncoderCore::capture_boundary(4 * mib, workers), 8 * mib);
            assert_eq!(MtEncoderCore::capture_boundary(7 * mib, workers), 8 * mib);
            assert_eq!(MtEncoderCore::capture_boundary(8 * mib, workers), early);
            assert_eq!(MtEncoderCore::capture_boundary(10 * mib, workers), early);
            assert_eq!(MtEncoderCore::capture_boundary(early, workers), 20 * mib);
            assert_eq!(MtEncoderCore::capture_boundary(20 * mib, workers), 28 * mib);
            assert_eq!(MtEncoderCore::capture_boundary(28 * mib, workers), 36 * mib);
            assert_eq!(MtEncoderCore::capture_boundary(36 * mib, workers), 52 * mib);
            let split = if workers >= OPEN_CAPTURE_SPLIT_WORKERS {
                60 * mib
            } else {
                68 * mib
            };
            assert_eq!(MtEncoderCore::capture_boundary(52 * mib, workers), split);
            assert_eq!(
                MtEncoderCore::capture_boundary(56 * mib, workers),
                split,
                "an off-lattice start re-aligns on the next boundary"
            );
            assert_eq!(MtEncoderCore::capture_boundary(60 * mib, workers), 68 * mib);
            assert_eq!(MtEncoderCore::capture_boundary(68 * mib, workers), 84 * mib);
            assert_eq!(
                MtEncoderCore::capture_boundary(512 * mib, workers),
                516 * mib
            );
        }
    }

    /// dll-shaped synthetic: wide-alphabet fragments, one 4 KiB near pair
    /// (the screen's cheap-reject bar) and a 1.5 MiB fragment-pool cycle,
    /// so the twin bar fills past the screen's near span the way dll100's
    /// 3.56 MiB fill does, plus a whole-sequence repeat at a distance past
    /// every fast row's stock window (the far class only the armed capture
    /// serves).
    fn dllish(len: usize) -> Vec<u8> {
        let frag = 64 * 1024;
        let pool = 24usize;
        let mut frags = Vec::with_capacity(pool);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..pool {
            let mut f = Vec::with_capacity(frag);
            while f.len() < frag {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                f.extend_from_slice(&state.to_le_bytes());
            }
            frags.push(f);
        }
        let half = len / 2;
        let mut base = Vec::with_capacity(half);
        let mut k = 0usize;
        while base.len() < half {
            let f = &frags[k % pool];
            let take = f.len().min(half - base.len());
            base.extend_from_slice(&f[..take]);
            k += 1;
        }
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&base);
        out.extend_from_slice(&base);
        out.truncate(len);
        // The near pair: the cheap-reject bar needs one twin inside the
        // near span, which the 1.5 MiB pool cycle leaves empty. It reads
        // past the first page, where `spfish` overwrites.
        out.copy_within(4096..8192, (128 << 10) + 4096);
        out
    }

    /// A chain-row fixture the spf build serves (see
    /// `spf_finish_tail_adoption_is_pinned`): the dll-class body keeps the
    /// far-repeat veto alive (the whole first half repeats at the
    /// half-stream distance), under a head the engagement screen parses —
    /// the screen's stride over the 2 MiB probe span is odd (1025), so
    /// `dllish`'s doubled-fragment lags (multiples of 64 KiB) never align
    /// with the sampling grid; a 1025-periodic 4 KiB prefix puts a strided
    /// collision in the first few samples instead.
    fn spfish(len: usize) -> Vec<u8> {
        let mut data = dllish(len);
        for (i, b) in (0..1025u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
            .cycle()
            .take(4096)
            .enumerate()
        {
            data[i] = b;
        }
        data
    }

    /// The declared window log off a serialized frame header (magic + FHD
    /// + window descriptor), for pinning the arming's header observable.
    fn header_window_log(frame: &[u8]) -> u32 {
        assert_eq!(&frame[..4], &[0x28, 0xb5, 0x2f, 0xfd], "frame magic");
        let fhd = frame[4];
        assert_eq!(fhd >> 5 & 1, 0, "unpledged frames keep the windowed form");
        let wd = frame[5];
        10 + u32::from(wd >> 3)
    }

    /// The unpledged fast-row stream arms the far-class capture: the
    /// header declares the far window, the armed size stays in the armed
    /// ST body's class (the accepted job-split cost), and the armed bytes
    /// are identical across worker counts (the fixture stays below the
    /// worker-keyed split) and write chunkings.
    #[test]
    fn open_capture_arms_deterministically() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let data = dllish(20 * 1024 * 1024);
        let mut reference = None;
        for workers in [2u32, 4, 8, 16] {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(workers));
            core.write(&data).unwrap();
            core.finish().unwrap();
            assert_eq!(
                header_window_log(&undelivered(&core)),
                26,
                "w{workers} armed header"
            );
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
            assert_eq!(
                (n, &out[..n]),
                (data.len(), &data[..]),
                "w{workers} roundtrip"
            );
            match &reference {
                Some(bytes) => assert_eq!(&undelivered(&core), bytes, "w{workers} bytes"),
                None => reference = Some(undelivered(&core)),
            }
        }
        // Chunk-pattern invariance without a flush: ragged writes and 64
        // KiB pulls emit the one-shot frame exactly.
        for chunk in [7usize, 17, 64 * 1024, 1024 * 1024] {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(8));
            let mut off = 0;
            while off < data.len() {
                // Ragged: the last piece of each round is one byte short.
                let mut n = chunk.min(data.len() - off);
                if n == chunk && off + n < data.len() {
                    n -= 1;
                }
                core.write(&data[off..off + n]).unwrap();
                off += n;
            }
            core.finish().unwrap();
            assert_eq!(
                &undelivered(&core),
                reference.as_ref().unwrap(),
                "chunk {chunk}"
            );
        }
        // The armed ST body (the same screen, frame-continuous) bounds the
        // mt frame's split cost.
        let mut st = crate::stream::encoder_core::FrameEncoderCoreSt::new(
            &EncoderOptions::new(Level::Fast).workers(1),
        );
        st.write(&data).unwrap();
        st.finish().unwrap();
        let st_len = st.pending_output();
        let mt_len = reference.as_ref().unwrap().len();
        assert!(
            mt_len <= st_len + st_len / 50,
            "armed mt {mt_len} vs armed st {st_len} (split cost > 2%)"
        );
    }

    /// A flush inside the staging span cancels the capture: the header
    /// keeps the stock window and the frame is the stock growing-grid
    /// shape (deterministic for an identical write/flush sequence).
    #[test]
    fn open_capture_flush_below_gate_stays_stock() {
        let data = dllish(20 * 1024 * 1024);
        let mut reference = None;
        for _ in 0..2 {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(4));
            core.write(&data[..3 * 1024 * 1024]).unwrap();
            core.flush_block();
            core.write(&data[3 * 1024 * 1024..]).unwrap();
            core.finish().unwrap();
            assert!(
                header_window_log(&undelivered(&core)) < 25,
                "a flush below the gate must keep the stock window"
            );
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
            assert_eq!((n, &out[..n]), (data.len(), &data[..]));
            match &reference {
                Some(bytes) => assert_eq!(&undelivered(&core), bytes),
                None => reference = Some(undelivered(&core)),
            }
        }
    }

    /// A stream ending inside the staging span never armed: the stock
    /// window and the stock schedule stand.
    #[test]
    fn open_capture_end_below_gate_stays_stock() {
        let data = dllish(3 * 1024 * 1024 + 5);
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(4));
        core.write(&data).unwrap();
        core.finish().unwrap();
        assert!(
            header_window_log(&undelivered(&core)) < 25,
            "no arming below the gate"
        );
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// A random head never arms (collision-level twins): the unpledged
    /// stream keeps the stock window and schedule.
    #[test]
    fn open_capture_random_stays_stock() {
        let mut data = vec![0u8; 8 * 1024 * 1024];
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for b in &mut data {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            *b = (state >> 56) as u8;
        }
        let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(4));
        core.write(&data).unwrap();
        core.finish().unwrap();
        assert!(
            header_window_log(&undelivered(&core)) < 25,
            "random stays stock"
        );
        let mut out = vec![0u8; data.len()];
        let mut decoder = FrameDecoder::new();
        let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
        assert_eq!((n, &out[..n]), (data.len(), &data[..]));
    }

    /// A flush after the engagement is the documented rebases: the frame
    /// re-grids at the flush point (the clamped band walk re-aligns) and
    /// stays deterministic for an identical write/flush sequence.
    #[test]
    fn open_capture_flush_after_engagement_rebases_deterministically() {
        let data = dllish(20 * 1024 * 1024);
        let mut reference = None;
        for _ in 0..2 {
            let mut core = MtEncoderCore::new(&EncoderOptions::new(Level::Fast).workers(8));
            core.write(&data[..10 * 1024 * 1024]).unwrap();
            core.flush_block();
            core.write(&data[10 * 1024 * 1024..]).unwrap();
            core.finish().unwrap();
            assert_eq!(
                header_window_log(&undelivered(&core)),
                26,
                "engaged stays armed"
            );
            let mut out = vec![0u8; data.len()];
            let mut decoder = FrameDecoder::new();
            let n = decoder.decode_all(&undelivered(&core), &mut out).unwrap();
            assert_eq!((n, &out[..n]), (data.len(), &data[..]));
            match &reference {
                Some(bytes) => assert_eq!(&undelivered(&core), bytes),
                None => reference = Some(undelivered(&core)),
            }
        }
    }

    /// A huge pledge must not size the initial reserve to the job grid
    /// (workers x job_size at the MAX_JOB_SIZE ceiling — the CLI always
    /// pledges the file size, so a 16 GiB file at -T8 would reserve
    /// ~8 GiB up front and hold the first that-much input resident for
    /// the whole stream). The reserve is a scheduling scale capped at
    /// BUF_CAP_MAX; the pump grows into the live need through make_space,
    /// whose wrap recycles at the grid lines the unpledged path already
    /// runs at. Covers both reserve sites: the constructor and the probe
    /// settle's re-reserve (the Balanced pledge stages a probe, so its
    /// decided schedule re-reserves at finish).
    #[test]
    fn huge_pledge_caps_initial_reserve() {
        for level in [Level::Fastest, Level::Balanced] {
            let options = EncoderOptions::new(level)
                .workers(8)
                .pledged_size(Some(16 * 1024 * 1024 * 1024));
            let mut core = MtEncoderCore::new(&options);
            assert!(
                core.buf.capacity() <= BUF_CAP_MAX,
                "huge pledge reserved {} at construction ({level:?})",
                core.buf.capacity()
            );
            // The 16 GiB pledge is never met: finish fails, deliberately
            // unchecked — only the reserve sizes are under test here.
            let _ = core.finish();
            assert!(
                core.buf.capacity() <= BUF_CAP_MAX,
                "huge pledge reserved {} at the probe settle ({level:?})",
                core.buf.capacity()
            );
            drop(core);
        }
    }
}

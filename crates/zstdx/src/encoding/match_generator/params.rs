//! Per-level search parameters and the level ladder: one [`LevelParams`]
//! row per numeric level, plus the LDM/dubt-head arming policy the rows
//! feed into. Split out of [`super`] so the driver's table machinery does
//! not carry the strategy tables.

use super::{HASH_LOG, MAX_WINDOW, MIN_MATCH, MatchGeneratorDriver};
#[cfg(feature = "std")]
use super::{HASH_READ, read8};
use crate::{
    InputShape, Level,
    encoding::{
        far_screen,
        opt::OptKnobs,
        reach_probe::{KEEP_REACH, SHRINK_REACH},
    },
};

/// Which search loop the matcher runs. The `chain` buffer is the second
/// table for the two-table strategies and empty for [`Strategy::Fast`].
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Strategy {
    /// One single-probe table keyed by a 5-byte hash (level Fastest,
    /// libzstd's `fast`).
    Fast,
    /// Two single-probe tables: an 8-byte long hash in `table` and a
    /// 5-byte short hash in `chain` (level Fast, libzstd's `dfast`).
    /// The payload is the short-table log.
    Dfast(u32),
    /// Head table plus chain links walked up to the level's search depth
    /// with lazy deferral (levels above Fast, libzstd's `lazy` family).
    /// The payload is the chain-table log.
    Chain(u32),
    /// Tagged row matcher (libzstd's `ZSTD_RowFindBestMatch`): the head
    /// table is an array of rows of `1 << payload` u32 entries, each with
    /// a parallel tag byte per slot (the tag row's byte 0 doubles as the
    /// insertion head, cycling backwards). Candidates live in one cache
    /// line per row instead of a chain-link chase, so the search iterates
    /// the row's tag matches newest-first with no dependent loads between
    /// them. Rows 5-12.
    Row(u32),
    /// Optimal-price parser over a binary match tree (levels Opt/Ultra,
    /// libzstd's btopt/btultra). The `chain` buffer holds the tree ring.
    Opt(OptKnobs),
    /// Lazy2 selection over the optimal parser's binary tree (rows 13-15,
    /// libzstd's `btlazy2`): the tree of [`Strategy::Opt`] without the DP.
    /// The `chain` buffer holds the tree ring.
    BtLazy(OptKnobs),
}

/// Per-level search parameters. One row per numeric level (0-22), modeled
/// on libzstd's `clevels.h` large-source table and adapted to this crate's
/// strategy family: libzstd's greedy/lazy/lazy2 map onto [`Strategy::Chain`]
/// with `lazy_depth` 0/1/2 and `min_match` from the row's search length,
/// btlazy2 onto [`Strategy::BtLazy`], and btopt/btultra(2) onto
/// [`Strategy::Opt`] knobs. Deviations from the libzstd rows are documented
/// per row.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct LevelParams {
    pub(super) hash_log: u32,
    /// Match window; also the window declared in the frame header.
    pub(super) window: usize,
    pub(super) strategy: Strategy,
    /// Chain-family searches per position (libzstd's `1 << searchLog`).
    pub(super) search_depth: u32,
    /// 0 = greedy, 1 = lazy, 2 = lazy2 (libzstd's deferred-position count).
    pub(super) lazy_depth: u32,
    /// Shortest hash-chain match worth emitting; libzstd's searchLength.
    /// Repcode matches stay legal from MIN_MATCH up.
    pub(super) min_match: u32,
    /// Parse the frame's cold-start head through the btlazy2 driver before
    /// this row's chain takes over (see [`HEAD_LIMIT`]).
    pub(super) dubt_head: bool,
    /// Run the gear-hash long-distance matcher as an extra candidate
    /// source for the chain scan (see [`super::ldm`]).
    pub(super) ldm: bool,
    /// Chain search-domain override (the walk's reach), for rows whose
    /// far distance classes ride LDM candidates instead of the window:
    /// the window (frame header, buffer, LDM reach) stays the row's
    /// `window`; `None` keeps search domain == window.
    pub(super) chain_reach: Option<usize>,
    /// Known-declared source at or below libzstd's small-input cParams
    /// boundary (srcSize <= 128 KiB): the small-input policy band, where
    /// row switch shortens accepted matches and slows the miss ramp
    /// (see the parse loops). Never set for unknown-length streams.
    pub(super) small_src: bool,
}

/// `Ord::min`/`max`/`clamp` are trait methods of a non-const trait, so
/// the const ladder geometry below cannot call them; these inherent
/// forms carry the same semantics for the const-callable ladder paths.
const fn min_u32(a: u32, b: u32) -> u32 {
    if a < b {
        a
    } else {
        b
    }
}

const fn max_u32(a: u32, b: u32) -> u32 {
    if a > b {
        a
    } else {
        b
    }
}

const fn max_u64(a: u64, b: u64) -> u64 {
    if a > b {
        a
    } else {
        b
    }
}

const fn min_usize(a: usize, b: usize) -> usize {
    if a < b {
        a
    } else {
        b
    }
}

const fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

const fn clamp_u32(v: u32, lo: u32, hi: u32) -> u32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

const fn fast(hash_log: u32, window: usize) -> LevelParams {
    LevelParams {
        hash_log,
        window,
        strategy: Strategy::Fast,
        search_depth: 1,
        lazy_depth: 0,
        min_match: MIN_MATCH as u32,
        dubt_head: false,
        ldm: false,
        chain_reach: None,
        small_src: false,
    }
}

const fn dfast(hash_log: u32, small_log: u32, window: usize) -> LevelParams {
    LevelParams {
        hash_log,
        window,
        strategy: Strategy::Dfast(small_log),
        search_depth: 0,
        lazy_depth: 0,
        min_match: MIN_MATCH as u32,
        dubt_head: false,
        ldm: false,
        chain_reach: None,
        small_src: false,
    }
}

const fn chain(
    hash_log: u32,
    chain_log: u32,
    window: usize,
    search_depth: u32,
    lazy_depth: u32,
) -> LevelParams {
    LevelParams {
        hash_log,
        window,
        strategy: Strategy::Chain(chain_log),
        search_depth,
        lazy_depth,
        min_match: 5,
        dubt_head: false,
        ldm: false,
        chain_reach: None,
        small_src: false,
    }
}

/// A [`Strategy::Row`] row: `search_depth` is the per-search candidate
/// budget (libzstd's `1 << min(searchLog, rowLog)` attempts).
const fn row(
    hash_log: u32,
    row_log: u32,
    window: usize,
    search_depth: u32,
    lazy_depth: u32,
) -> LevelParams {
    LevelParams {
        hash_log,
        window,
        strategy: Strategy::Row(row_log),
        search_depth,
        lazy_depth,
        min_match: 5,
        dubt_head: false,
        ldm: false,
        chain_reach: None,
        small_src: false,
    }
}

/// `chain` with the cold-start DUBT head enabled (row 9).
const fn with_head(mut p: LevelParams) -> LevelParams {
    p.dubt_head = true;
    p
}

/// `chain` with the gear-hash long-distance matcher as an extra candidate
/// source (see [`super::ldm`]).
const fn with_ldm(mut p: LevelParams) -> LevelParams {
    p.ldm = true;
    p
}

/// `chain` with the search domain (walk reach) narrowed below the window:
/// LDM candidates carry the classes beyond it.
const fn with_chain_reach(mut p: LevelParams, reach: usize) -> LevelParams {
    p.chain_reach = Some(reach);
    p
}

const fn opt(hash_log: u32, window: usize, knobs: OptKnobs) -> LevelParams {
    LevelParams {
        hash_log,
        window,
        strategy: Strategy::Opt(knobs),
        search_depth: 0,
        lazy_depth: 0,
        min_match: knobs.min_match,
        dubt_head: false,
        ldm: false,
        chain_reach: None,
        small_src: false,
    }
}

const fn btlazy(hash_log: u32, window: usize, knobs: OptKnobs) -> LevelParams {
    LevelParams {
        hash_log,
        window,
        strategy: Strategy::BtLazy(knobs),
        search_depth: 0,
        lazy_depth: 2,
        min_match: knobs.mls,
        dubt_head: false,
        ldm: false,
        chain_reach: None,
        small_src: false,
    }
}

/// btlazy2 row knobs: `min_match` stays 4 (the lazy family's accept bar and
/// repcode compare width — libzstd's loop), while `mls` carries the row's
/// searchLength (5: hash5 keys the tree). `sufficient_len` is the rows'
/// targetLength. The DUBT finder keys off `search_log`/`bt_log` alone —
/// its fill is O(1) by construction, so the opt tree's fill-budget knobs
/// carry defaults that the strategy never reads.
const fn bt_knobs(search_log: u32, bt_log: u32) -> OptKnobs {
    OptKnobs {
        search_log,
        insert_log: search_log,
        sufficient_len: 32,
        min_match: 4,
        mls: 5,
        bt_log,
        hash3_log: 0,
        ultra: false,
        pays_gate: false,
    }
}

/// A ladder btlazy2 row's knobs (rows 13-15): the stock `bt_knobs` form
/// with the store gate armed (see [`OptKnobs::pays_gate`]). The geometry
/// (search log, ring) is the row's own; the frame's domain class (see
/// [`BtDomain`]) narrows it on near-local heads.
const fn bt_row_knobs(search_log: u32, bt_log: u32) -> OptKnobs {
    let mut k = bt_knobs(search_log, bt_log);
    k.pays_gate = true;
    k
}

/// Cold-start DUBT head (row 9): the span of frame-start blocks parsed
/// through the btlazy2 driver before the chain takes over. The chain's
/// newest-first selection is the balanced tier's json edge but accepts
/// nearer-shorter candidates while the tables are still filling (text's
/// cold-start tile deficit); the tree's oldest-first order closes exactly
/// that window, and after it the chain parses at parity. The span covers
/// the measured deficit (the corpus's first tile, 768 KiB) plus the tile
/// behind it: matches into the freshly covered region are tree-selected
/// too, worth more than the head's own span again on the tiled corpus.
pub(super) const HEAD_LIMIT: u64 = 9 * crate::common::MAX_BLOCK_SIZE as u64;
/// Frames shorter than this keep the pure chain parse: a head would cover
/// the whole input (small payloads are all cold start, and json-class
/// smalls favor the chain's selection).
pub(super) const HEAD_MIN_TOTAL: u64 = 4 << 20;
/// Distinct bytes required in the first parsed block for the head to run:
/// on small-symbol alphabets the tree's batch sort collapses at any search
/// depth (skewed), while the chain's selection there has no deficit.
pub(super) const HEAD_SYMS_MIN: u32 = 48;
/// Head-table log (the heads table the btlazy bridge sizes from
/// `dubt_table`); the ring and search knobs ride [`HEAD_KNOBS`].
pub(super) const HEAD_HASH_LOG: u32 = 20;
/// Head knobs: S4 search (libzstd's L13 depth — shallower trees accept
/// nearer-shorter candidates again, S1-S3 measured at -1.3 to -4.4% vs
/// zstd-9) over a 1 MiB ring — head candidates never sit further back
/// than the head span itself.
pub(super) const HEAD_KNOBS: OptKnobs = bt_knobs(4, 20);

/// Quiet blocks before the LDM generation latch shuts off: a winless
/// megabyte is a shape whose far class either does not exist or never
/// wins — the split pass (gear + xxh over every 64-byte window, ~9 cyc/B
/// measured) is pure tax from there on. Any win resets the latch; the
/// false-kill risk (a far duplicate isolated by winless content on both
/// sides) is bounded by the canary revival below.
pub(super) const LDM_QUIET: u8 = 16;

/// Blocks between canary generations while latched off: one block per
/// megabyte re-runs the split pass, and a canary whose beyond-reach
/// candidates exist revives the matcher — far-match density can ramp up
/// anywhere in the file, and the quiet stretch that latched cannot prove
/// the class absent beyond what it scanned.
pub(super) const LDM_CANARY: u8 = 8;

/// Smallest source-downsized window that arms LDM under
/// [`LdmArming::Frame`]: one step under the row's W26, so a 32 MiB source
/// (clamped to W25) still arms — the dll32-class far classes measured
/// −19.7% size there — while the quiet latch bounds the discovery cost the
/// same-size far-less shapes pay.
pub(crate) const LDM_MIDSIZE_WINDOW: usize = 1 << 25;

/// The full-band far window (the fast rows' screen class and the
/// windowed capture band's floor).
pub(crate) const LDM_FULL_WINDOW: usize = 1 << 26;

/// Sampled distinct-byte count the mid-size population's first parsed
/// block must show to stay armed: low alphabets (skewed's 16 symbols,
/// text's ~100 ASCII) produce structural 64-byte repeats whose far twins
/// never survive the price of their offset — candidates exist and keep
/// the latch alive, but no sequence ever emits, so the split pass runs at
/// near-always-on duty (skewed measured −35% solo). Binary content (dll,
/// 256) clears it by a wide margin. The full-window population skips the
/// check (its bytes are frozen).
pub(crate) const LDM_SYMS_MIN: u32 = 128;

/// Why a block the scan will not parse reaches the LDM indexer.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum LdmFill {
    /// Parsed by the cold-start DUBT head: real content, and the far class
    /// sources the frame start through it.
    Head,
    /// Incompressibility-gated or RLE-skipped: max-entropy or uniform
    /// bytes whose 64-byte windows hold no twin worth a far offset.
    Skipped,
}

/// Strided distinct-byte count over `win[start..end]`, the incompressibility
/// gate's sampling idiom: ~2048 samples read a 128-symbol alphabet to ~100,
/// a 256-symbol one to ~247 — both margins around [`LDM_SYMS_MIN`] are wide.
/// Stops once `limit` distinct bytes are counted and returns `limit`, so
/// threshold comparisons stay exact while wide heads exit early.
pub(super) fn sampled_distinct(win: &[u8], start: usize, end: usize, limit: u32) -> u32 {
    let stride = ((end - start) >> 11) | 1;
    let mut bitmap = [0u64; 4];
    let mut i = start;
    while i < end {
        let block_end = i.saturating_add(stride * 64).min(end);
        while i < block_end {
            let b = win[i] as usize;
            bitmap[b >> 6] |= 1 << (b & 63);
            i += stride;
        }
        if bitmap.iter().map(|w| w.count_ones()).sum::<u32>() >= limit {
            return limit;
        }
    }
    bitmap
        .iter()
        .map(|w| w.count_ones())
        .sum::<u32>()
        .min(limit)
}

/// The bulk-mt prefix-LDM engagement screen over the frame's first block:
/// a wide alphabet (the mid-size population's own gate, [`LDM_SYMS_MIN`])
/// plus one strided 8-byte repeat — the same evidence class
/// `skip_if_incompressible`'s probe collects, reduced to its hit
/// predicate (a collision anywhere keeps the whole block matchable
/// there). Binary heads hit within the first few thousand samples;
/// max-entropy heads never hit, so the strip fill's unconditional split
/// pass is not bought for frames whose blocks go raw.
#[cfg(feature = "std")]
pub(crate) fn ldm_head_parses(head: &[u8]) -> bool {
    if sampled_distinct(head, 0, head.len(), LDM_SYMS_MIN) < LDM_SYMS_MIN {
        return false;
    }
    let stride = (head.len() >> 11) | 1;
    // Slot count one below the block gate's probe: an engagement screen,
    // not a byte-affecting decision — the 47-bit content hash keeps
    // false hits at ~1e-7 per screen.
    let mut probe = [0u32; 1 << 12];
    let mut i = 0usize;
    while i + HASH_READ <= head.len() {
        let h = read8(head, i).wrapping_mul(0xcf1b_bcdc_b7a5_6463);
        let slot = (h >> 52) as usize;
        let tag = h as u32;
        if probe[slot] == tag {
            return true;
        }
        probe[slot] = tag;
        i += stride;
    }
    false
}

/// Far-repeat veto for the streaming strip cap (see `encoder_mt`'s
/// `FarClass`): whether far-lag hash collisions dominate the span's
/// strided samples — content whose matches come from beyond the row's
/// search domain (tiling or templating at periods past the reach). The
/// slot always keeps its latest sample, so a uniform span self-collides
/// at the stride only (near, never counted) and an incidental
/// long-distance 8-gram whose slot a nearer sample reclaims stays
/// unseen; leakage from near-periodic shapes (an 8-gram whose nearer twin
/// the stride missed) measures a few percent of samples, so the dominance
/// bar sits well above it while any paying far class covers a
/// double-digit fraction.
#[cfg(feature = "std")]
pub(crate) fn far_repeat_dominant(win: &[u8], reach: usize) -> bool {
    const SLOTS: usize = 1 << 17;
    const STRIDE: usize = 4 * 1024;
    // Far-dominant: hits reach one twelfth of the samples (~8%).
    const DOMINANCE_DEN: u32 = 12;
    let far = (reach / STRIDE).max(1);
    let mut probe = alloc::vec![(0u32, 0u32); SLOTS];
    let mut hits = 0u32;
    let mut samples = 0u32;
    let mut i = 0usize;
    while i + HASH_READ <= win.len() {
        let h = read8(win, i).wrapping_mul(0xcf1b_bcdc_b7a5_6463);
        let slot = ((h >> 45) as usize) & (SLOTS - 1);
        let tag = h as u32;
        let (prev_tag, prev_idx) = probe[slot];
        if prev_tag == tag && samples.saturating_sub(prev_idx) >= far as u32 {
            hits += 1;
        }
        probe[slot] = (tag, samples);
        i += STRIDE;
        samples += 1;
    }
    hits * DOMINANCE_DEN >= samples
}

/// Where a driver's LDM history domain ends, deciding the size gate's bar
/// (see [`ldm_min_window`]). Set before `reset`; pooled drivers re-derive
/// their arming on every reset.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum LdmArming {
    /// Frame-continuous history (bulk and single-threaded streaming): the
    /// mid-size bar arms, and the quiet latch bounds the split-pass tax on
    /// shapes whose far class never shows.
    #[default]
    Frame,
    /// [`Frame`] on a source whose pre-header far-class screen accepted
    /// the head sample (encoding::far_screen): identical semantics, plus
    /// the fast rows' window widening reaches the mid-size band (declared
    /// length >= LDM_MIDSIZE_WINDOW) instead of requiring the full
    /// window — and an open-ended frame (no declared length, the
    /// unpledged stream entry) widens on the accept alone. A user-forced
    /// windowLog never reaches here: the far-class lattice stands down
    /// under one (the lift only raises an AUTO window, see
    /// `fast_row_far_class`).
    FrameScreened,
    /// A multithreaded job: the table restarts per job, so only strip- and
    /// own-span-sourced candidates exist — the strip fill is an
    /// unconditional per-job split pass that far-less shapes pay in full,
    /// so the bar stays at the unclamped row window and mid-size frames
    /// keep the pure chain parse in MT (deterministic: the bar depends on
    /// the frame's shape alone, never the worker assignment).
    /// Constructed by the std-gated mt paths only.
    #[cfg(feature = "std")]
    Job,
    /// A multithreaded job whose strip reaches back through the frame's
    /// own prefix (the mt paths' mid-size LDM capture): the strip content
    /// is exactly what the frame-continuous path would have indexed by the
    /// same position, so the mid-size bar arms and the far class survives
    /// the job split — the per-job fill tax the `Job` bar guards against is
    /// paid once by the shared build instead of per job. Also the donated
    /// reach-probe span's arming when the frame's Keep verdict would
    /// engage the capture (the donated span must parse as the kept frame's
    /// job zero would — see `mt::donation_arming` and the stream core's
    /// `post_donation`). Constructed by the std-gated mt paths only.
    #[cfg(feature = "std")]
    JobPrefix,
    /// A streaming job on a far-dead frame (both far-class screens
    /// rejected it, or the explicit `Disable` started the frame
    /// far-dead; see `encoder_mt`'s `FarClass`): every job's strip caps
    /// at the frame storage's search domain, so no beyond-reach history
    /// exists to source a far candidate — LDM never arms. Constructed by
    /// the std-gated stream mt path only.
    #[cfg(feature = "std")]
    FarDead,
    /// The reach probe's parses: the keep parse's span sits below the
    /// row's chain reach, so no candidate can survive the beyond-reach
    /// filter there (the shrink parse never arms at all — a shrunk parse
    /// abandons LDM, see the size gate). Skipping the split pass is
    /// byte-exact either way: it changes no sequence the probe could cost.
    ProbeKeep,
}

/// The size gate's arming bar: the smallest (post source-clamp) window
/// that arms LDM under `arming`, or `None` to never arm.
pub(super) const fn ldm_min_window(arming: LdmArming) -> Option<usize> {
    match arming {
        LdmArming::Frame | LdmArming::FrameScreened => Some(LDM_MIDSIZE_WINDOW),
        #[cfg(feature = "std")]
        // R85: a plain job's LDM bar is the frame bar. The old FULL bar
        // disarmed every deep-row job on a [32,64) MiB source, where the
        // declared-length clamp pulls the window below 1<<26 while the
        // row's own ST frame arms at the midsize bar: the job's DUBT tree
        // then carried the whole far class (dll32 best mt8 +25% size at
        // 458 GiB compares against ST's 2.08).
        LdmArming::Job => Some(LDM_MIDSIZE_WINDOW),
        #[cfg(feature = "std")]
        LdmArming::JobPrefix => Some(LDM_MIDSIZE_WINDOW),
        #[cfg(feature = "std")]
        LdmArming::FarDead => None,
        LdmArming::ProbeKeep => None,
    }
}

/// Lifecycle of the cold-start DUBT head (row 9, see [`HEAD_LIMIT`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum HeadPhase {
    /// Not running this frame: the row opts out, the input is too small,
    /// the alphabet gate failed, or a strip/dictionary prefilled the start.
    Off,
    /// Armed at the frame start; the first parsed block evaluates the
    /// alphabet gate and arms the head tables.
    Armed,
    /// Gate passed; head blocks parse through the btlazy2 driver.
    Running,
    /// The head parsed its span and handed off to the chain.
    Done,
}

/// Span of the frame head the btlazy2 rows parse at libzstd's exact
/// probe step ([`LazyStep::Dense`]): text.best's measured deficit sat
/// entirely inside the first 448 KiB (4 blocks covers it with margin),
/// and beyond it the steady ramp's skipping is the measured win on
/// json/skewed-class shapes.
pub(super) const BT_DENSE_LIMIT: u64 = 4 * crate::common::MAX_BLOCK_SIZE as u64;

/// Lifecycle of the btlazy2 rows' cold-head probe step (the Best tier's
/// counterpart of [`HeadPhase`], which stays row-9-specific): the frame's
/// first searching block inside [`BT_DENSE_LIMIT`] evaluates the
/// [`HEAD_SYMS_MIN`] alphabet gate — json-class heads (39 symbols) and
/// low alphabets keep the steady ramp, so their bytes stay identical —
/// then the head blocks parse dense until the limit. Strip- or
/// dictionary-warm starts never arm (a prefilled job is not a cold
/// head), matching the row-9 head's arming rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BtStepPhase {
    /// Waiting for the frame's first searching block.
    Armed,
    /// Gate passed; head blocks parse at libzstd's probe step.
    Dense,
    /// Gate failed, scope exhausted, or a warm start: steady ramp.
    Off,
}

/// The opt rows' fill budget, one compare below the search depth. The fill
/// threads the positions the parser itself skips (price-skip gaps, emission
/// advances, jump interiors), and a shallower threading of exactly those
/// positions trades candidate depth for wall at the opt tier's product
/// point. The ladder keeps the search-depth fill elsewhere: the ultra rows'
/// fills are a percent-class share of their walk volume and the tier's
/// identity is density, and the small-source and dictionary rows keep C's
/// own geometry.
const fn fill_knobs(
    search_log: u32,
    sufficient_len: u32,
    min_match: u32,
    bt_log: u32,
    ultra: bool,
) -> OptKnobs {
    let mut k = knobs(search_log, sufficient_len, min_match, bt_log, ultra);
    k.insert_log = search_log - 1;
    k
}

const fn knobs(
    search_log: u32,
    sufficient_len: u32,
    min_match: u32,
    bt_log: u32,
    ultra: bool,
) -> OptKnobs {
    OptKnobs {
        search_log,
        insert_log: search_log,
        sufficient_len,
        min_match,
        mls: min_match,
        bt_log,
        hash3_log: if min_match == 3 {
            17
        } else {
            0
        },
        ultra,
        pays_gate: false,
    }
}

/// The per-level parameter ladder, indexed by numeric level. Level 0 (raw
/// blocks) never matches; its row only keeps the state reusable.
///
/// libzstd rows for reference (W, C, H, S, L, TL, strategy):
/// 1: 19,13,14,fast · 2: 20,15,16,fast · 3: 21,16,17,dfast · 4: 21,18,18,dfast ·
/// 5: 21,18,19,greedy · 6: 21,18,19,lazy · 7: 21,19,20,lazy · 8-12: lazy2 ·
/// 13-15: btlazy2 · 16-17: btopt · 18: btultra · 19-22: btultra2.
pub(super) const LEVEL_PARAMS: [LevelParams; 23] = [
    // 0: raw blocks.
    fast(HASH_LOG, MAX_WINDOW),
    // 1: libzstd L1 keeps a W19/H14 table; our H15/768 KiB row is the
    // tuned Fastest tier (beyond-W21 expansion measured a loss). LDM arms
    // only where the arming context widens the window to the far domain
    // (see `apply_level`); every stock-window frame stays byte-identical.
    with_ldm(fast(HASH_LOG, MAX_WINDOW)),
    with_ldm(fast(16, 1 << 20)),
    // 3: the tuned Fast tier; same-window A/B sits within 0.03% of
    // libzstd's L3 dfast (H17 long / C16 short). LDM arms only where the
    // arming context widens the window to the far domain (see
    // `apply_level`); every stock-window frame stays byte-identical.
    with_ldm(dfast(17, 16, 1 << 21)),
    with_ldm(dfast(18, 18, 1 << 21)),
    // Lazy band 5-12: the tagged row matcher (libzstd's own storage for
    // these rows). 5-8 (libzstd's L5-8: H19/H19/H20/H20, S3/S3/S4/S4,
    // greedy/lazy/lazy/lazy2) run 8/8/15/15 attempts at libzstd parity
    // — halving l7/l8 to 8 measured -15% json time for +1.2pp text and
    // +1.1pp dll32 size, a trade the tier's ratio identity refuses.
    // 10-12 (libzstd's L10-12: H22/H22/H23, S5/S6/S6, lazy2, TL16/16/32)
    // take rowLog BOUNDED(4, searchLog, 6) = 5/6/6 at 31/63/63 attempts
    // — the old chain rows ran depth 16/32/32, half libzstd's
    // searchLog by the old Balanced calibration. The 2026-09-21 two-axis
    // calibration kept parity: halving to 16/31/31 buys json x1.65->1.36
    // and text x0.52->0.48 but costs size on every column (+0.4-0.6%
    // json, +0.5-0.8% text, +0.1-0.15% dll32, +0.2-0.3% dll100);
    // rowLog 5 on 11/12 and L12 at H22 both lose size and collapse the
    // rungs onto their neighbors. The head tables sit one step under
    // libzstd's H (21/21/22 against 22/22/23): the row's candidate
    // collection is the tier's wall and its retention loss costs at most
    // 0.14 percent of size on text and dll32, against 8.7 to 19 percent
    // of wall on every column (see docs/src/dev/perf/matchers.md).
    // The chain's link chase is latency-bound
    // (~66 cyc/step over a 4-6 MiB two-table working set); a row keeps its
    // 1<<rowLog
    // newest same-bucket candidates inside rowLog 5-6's 2-4 cache lines,
    // trading unbounded chain depth for scan-locality. Selection
    // semantics (literal-aware lazy walk, store gate, miss ramp) stay the
    // chain's.
    row(19, 4, 1 << 21, 8, 0),
    row(19, 4, 1 << 21, 8, 1),
    row(20, 4, 1 << 21, 16, 1),
    row(20, 4, 1 << 21, 16, 2),
    // 9: the Balanced tier's row. libzstd's L9 is W22; the chain stays
    // C20, aliasing beyond 1 MiB like libzstd's cLog-below-wLog chains.
    // Wide-alphabet frames take the row-storage twin through
    // [`BalancedStore`] (see `balanced_row_params`): the chain walk's
    // link chase is the tier's latency wall, and the twin keeps this
    // row's window and LDM far domain; its cold-start head is behind
    // [`BALANCED_ROW_HEAD_COLD_START`].
    // The cold-start head parses the first HEAD_LIMIT bytes through the
    // DUBT tree: the chain's newest-first selection accepts nearer-shorter
    // candidates while no cross-tile history exists yet (the text
    // cold-start deficit), which the tree's oldest-first order closes.
    // LDM adds the gear-hash candidate source for the window's far
    // distance classes (see [`super::ldm`]).
    with_ldm(with_head(with_chain_reach(
        chain(21, 20, 1 << 26, 8, 2),
        1 << 22,
    ))),
    row(21, 5, 1 << 22, 32, 2),
    row(21, 6, 1 << 22, 64, 2),
    row(22, 6, 1 << 22, 64, 2),
    // 13: the Best tier: btlazy2 — the DUBT tree (O(1) fill, search-time
    // batch sort) under lazy2 selection, libzstd's L13-15 rows (S4/5/6,
    // searchLength 5, TL 32). Two deviations from the libzstd rows, both
    // measured against the balanced tier's json-class edge (the 2026-11-24
    // anomaly: the stock rows read 8.5 percent sparser than the balanced
    // row on jsonreal, 15 on json): the selection gates literal-offset
    // candidates through the chain family's store gate
    // ([`OptKnobs::pays_gate`]) — the port's longest-match acceptance
    // emitted five-byte matches megabytes back whose offset add bits cost
    // more than the literals they displaced — and the tree domain is a
    // per-frame class (see [`BtDomain`]): the stock row carries the far
    // repeat class's geometry, an 8 MiB reach and a 64 MiB ring at the
    // measured domain frontier's knee (R135: the 16 MiB point buys 4.22
    // percent of jsonreal size for 0.88x wall at level 13), the wide
    // classes whose repeats the 4 MiB domain serves resolve down to that
    // domain, and near-local heads resolve down to SHRINK_REACH. The
    // frame window still rides LDM's W26 far reach.
    with_ldm(with_chain_reach(
        btlazy(22, 1 << 26, bt_row_knobs(4, 23)),
        1 << 23,
    )),
    with_ldm(with_chain_reach(
        btlazy(23, 1 << 26, bt_row_knobs(5, 23)),
        1 << 23,
    )),
    with_ldm(with_chain_reach(
        btlazy(23, 1 << 26, bt_row_knobs(6, 23)),
        1 << 23,
    )),
    // 16: libzstd's btopt rows begin. The opt family keeps a wide frame
    // window (W26, the LDM far reach — C's --long shape) with the tree's
    // search domain at the stock row window via `chain_reach`; LDM carries
    // the distance classes beyond the domain.
    with_ldm(with_chain_reach(
        opt(22, 1 << 26, fill_knobs(5, 48, 4, 22, false)),
        1 << 22,
    )),
    // 17: the Opt tier; libzstd's L17 row with the ring capped one below
    // its C23 (shorter candidate walks: json −18% time for +0.16% dll).
    with_ldm(with_chain_reach(
        opt(22, 1 << 26, fill_knobs(5, 64, 4, 22, false)),
        1 << 23,
    )),
    // 18: btultra: fractional-bit prices, mls 3 (hash3 at H17).
    with_ldm(with_chain_reach(
        opt(22, 1 << 26, knobs(6, 64, 3, 23, true)),
        1 << 23,
    )),
    // 19: the Ultra tier. libzstd's C24 ring is byte-identical to C23
    // here (proven), so the ring stays 23.
    with_ldm(with_chain_reach(
        opt(22, 1 << 26, knobs(7, 256, 3, 23, true)),
        1 << 23,
    )),
    // 20-22: libzstd widens to W25-27 with C25-27/H23-25. The ring caps
    // at 24 and the hash stays at 22: the ring carries TWO u32 link slots
    // per position (libzstd's chainTable one), so libzstd's own C27/H25
    // geometry would land near 640 MiB per encoder — and these tables
    // ride every MT worker's pooled state — where the caps hold the row
    // at ~144 MiB (H23 measured 0.06-0.13% sparser on json — pure
    // dilution); windows widen to W24-26, the reach dll-class data needs.
    // These rows carry no LDM: the ladder's beyond-window far classes
    // belong to the W26+LDM rows 16-19.
    opt(22, 1 << 24, knobs(7, 256, 3, 23, true)),
    opt(22, 1 << 25, knobs(7, 512, 3, 24, true)),
    opt(22, 1 << 26, knobs(8, 999, 3, 24, true)),
];

pub(super) const fn params_for_level(level: Level) -> LevelParams {
    LEVEL_PARAMS[clamp_i32(level.as_i32(), 0, 22) as usize]
}

/// Upper bound of the small-input policy band: libzstd's small-src
/// cParams table boundary (srcSize <= 128 KiB).
pub(crate) const SMALL_SRC_MAX: u64 = 128 * 1024;

/// The class swap's level-4 boundary: libzstd's <= 16 KiB column swaps
/// its level-4 row to greedy while the 128/256 KiB columns keep dfast —
/// the one class-shift arm whose size boundary sits below
/// [`SMALL_SRC_MAX`].
const SMALL_SRC_CLASS_L4_MAX: u64 = 16 * 1024;

/// [`params_for_level`] adjusted to what the caller declared about the
/// input: a forced window log overrides the row's window first, then a
/// known length downsizes (libzstd's override-then-adjust order, so a
/// known smaller length still clamps a forced window). Raw-block frames
/// keep the row untouched (their declared window never affects bytes, and
/// staying shape-independent keeps outputs stable).
/// The small-src band's row choice for levels 9/10 (R27): R8's swap
/// bought text/dll-class density at a per-position cost the shapes the
/// stock row already served could not pay back (json-64K l9: -89 B for
/// 184->54 MiB/s; skewed-64K: +188 B and 41->4411 MiB/s the other way),
/// so the frame's head decides which row it gets.
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub(crate) enum SmallSrcRow {
    /// R8's `btlazy(17, sLog 5)` swap row — the default: every pure
    /// `(level, shape)` query (headers, strip geometry) and every frame
    /// whose head never reaches a matching entry keeps R8's bytes.
    #[default]
    Btlazy,
    /// The level's own row (9: the DUBT-head chain, 10: the row matcher).
    Stock,
}

/// Head sample the row verdict reads: `sampled_distinct`'s stride keeps
/// it at ~2048 samples whatever the span, a fixed few-microsecond cost
/// on the band's single-block frames.
pub(crate) const SMALL_SRC_HEAD_SPAN: usize = 8 * 1024;

/// The swap's sampled-alphabet bar: json reads 38-39 distinct and skewed
/// 16 below it, text 66-79, dll32 108-213 and random 251-256 above
/// (corpus heads at 1K-128K, both levels — the swap's size wins sit
/// exactly on the wide-alphabet side: text -130..-1596 B, dll32
/// -53..-3389 B, while skewed loses +5..+792 B).
const SMALL_SRC_SWAP_SYMS: u32 = 48;

/// Whether a frame head's sampled alphabet clears the btlazy swap's bar
/// (see [`SmallSrcRow`]). A pure function of the head bytes.
pub(crate) fn small_src_btlazy_head(head: &[u8]) -> bool {
    sampled_distinct(head, 0, head.len(), SMALL_SRC_SWAP_SYMS) >= SMALL_SRC_SWAP_SYMS
}

/// The row band's per-frame attempts diet (rows 5-12): the tagged row
/// matcher's per-search candidate budget, decided by the frame head's
/// sampled alphabet. At libzstd-parity attempts the band's json cells sit
/// x1.4-1.7 behind libzstd while carrying 8-20% density leads — json's
/// dense near-repeats make every one of the 8-63 attempts a real
/// candidate, so the attempts ARE the search volume — while the blanket
/// cut costs text/dll-class frames ratio they do not have to spare (the
/// halving calibrations measured +0.9-1.6% text size at rows 5-8 and
/// +0.5% at 10-12). A narrow sampled alphabet is the separating
/// evidence (the small-src swap's own calibration numbers): json-class
/// frames take [`RowAttempts::Light`] and spend their own cushion,
/// every wide-alphabet frame keeps the stock bytes exactly.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub(crate) enum RowAttempts {
    /// The ladder's stock rows at libzstd-parity attempts — the default
    /// of every frame and of every pure `(level, shape)` query
    /// (headers, strip geometry).
    #[default]
    Stock,
    /// The reduced candidate budget for narrow-alphabet frame heads
    /// (see [`row_light_search_depth`]), the smaller head table at rows
    /// 5-8 (see [`row_light_head_steps`]), and the balanced twin's dll
    /// class (see [`BalancedStore::Row`] and
    /// [`BALANCED_ROW_LIGHT_ATTEMPTS`]).
    Light,
}

/// Head sample the attempts verdict reads (see [`RowAttempts`]): the
/// same span the small-src row verdict samples.
pub(crate) const ROW_ATTEMPTS_HEAD_SPAN: usize = 8 * 1024;

/// The attempts diet's sampled-alphabet bar (see [`RowAttempts`]): json
/// heads read 38-39 distinct and skewed 16 below it, text 66-79, dll
/// 108-213 and random 251-256 above (the small-src swap's corpus
/// calibration, measured on heads at 1K-128K).
const ROW_ATTEMPTS_LIGHT_SYMS: u32 = 48;

/// Whether a frame head's sampled alphabet takes [`RowAttempts::Light`]
/// (see [`RowAttempts`]). A pure function of the head bytes.
pub(crate) fn row_attempts_light(head: &[u8]) -> bool {
    sampled_distinct(head, 0, head.len(), ROW_ATTEMPTS_LIGHT_SYMS) < ROW_ATTEMPTS_LIGHT_SYMS
}

/// The deep ladder rows' (16-22) narrow-alphabet effort class, decided by
/// the frame head's sampled alphabet (see [`deep_narrow_head`]).
///
/// The opt family's parse visits every position with its ring search, and
/// its DP prices each candidate against the block's own tables. On a
/// narrow alphabet that per-position work buys nothing: measured
/// single-threaded on 32 MiB, `skewed` (16 sampled symbols) reads 16,810,627
/// B at level 16 in 7.32 s and 16,814,561 B at level 18 in 14.37 s, where
/// the balanced chain row 9 reaches 16,782,193 B in 0.016 s — every deep
/// row is sparser and 450x slower than a row nine rungs below it, and 5 KB
/// sparser than libzstd's own 16,805,362 B at level 16. The same rows win
/// on every other corpus shape (level 16 against row 9: json 1.4, text 10.2,
/// jsonreal 2.5 at row 17, textreal 8.6 and dll100 11.0 percent denser), so
/// the verdict is the head alphabet rather than the level.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub(crate) enum DeepEffort {
    /// The level's own row — the default of every frame and of every pure
    /// `(level, shape)` query (headers, strip geometry).
    #[default]
    Stock,
    /// The balanced tier's chain row 9 at the deep level (see
    /// [`deep_narrow_row`]).
    Narrow,
}

/// Head sample the deep-row verdict reads (see [`DeepEffort`]): the same
/// 8 KiB span the row-band verdicts sample.
pub(crate) const DEEP_EFFORT_HEAD_SPAN: usize = 8 * 1024;

/// The deep-row verdict's sampled-alphabet bar (see [`DeepEffort`]): the
/// corpus head sweep at that span reads skewed 16, json 39, jsonreal 63,
/// text 69, textreal 77, dll 145 and random 255, so 24 separates the class
/// whose deep rows are dominated (skewed, 1.5x below) from the nearest
/// shape whose deep rows win (json, 1.6x above).
const DEEP_NARROW_SYMS: u32 = 24;

/// Whether a frame head's sampled alphabet takes [`DeepEffort::Narrow`]
/// (see [`DeepEffort`]). A pure function of the head bytes.
pub(crate) fn deep_narrow_head(head: &[u8]) -> bool {
    sampled_distinct(head, 0, head.len(), DEEP_NARROW_SYMS) < DEEP_NARROW_SYMS
}

/// The narrow arm's row (see [`DeepEffort`]): the balanced tier's chain row
/// 9 — H21, C20, depth 8, lazy2, the cold-start DUBT head and a 4 MiB walk
/// domain — at the deep level's own window. The head it carries stands
/// down on these heads through its own 48-symbol alphabet gate, and LDM's
/// mid-size screen stands the far class down, so the row's parse is the
/// dense chain scan alone.
const fn deep_narrow_row(level: i32) -> Option<LevelParams> {
    match level {
        16..=22 => Some(LEVEL_PARAMS[9]),
        _ => None,
    }
}

/// The Light candidate budget per row-band level (see [`RowAttempts`]):
/// 2/3/5/8 at rows 5-8 and 12/32/32 at rows 10-12, calibrated against
/// the stock 8/8/16/16 and 32/64/64 — json -13..-23% time per halving
/// (the greedy row converts worst per step, lazy2 best), spent against
/// the band's 4.8-16% json density lead: l5 lands at -4.8% bytes vs
/// zstd-5 and x1.29, l8-l12 at -16% and x1.19-1.25.
const fn row_light_search_depth(level: i32) -> Option<u32> {
    match level {
        5 => Some(2),
        6 => Some(3),
        7 => Some(5),
        8 => Some(8),
        10 => Some(12),
        11 | 12 => Some(32),
        _ => None,
    }
}

/// Whether a row takes the attempts diet's head-log component (see
/// [`row_light_head_steps`]).
pub(crate) const fn row_light_head_band(level: i32) -> bool {
    matches!(level, 5..=8)
}

/// Head-log steps the Light class takes at rows 5-8 (see [`RowAttempts`]).
/// Those rows' wall is the candidate collection, and a narrow-alphabet
/// frame's repeats sit near-local, where a smaller table's newest-wins
/// churn keeps the same candidates. Two steps measured on the 32 MiB bulk
/// single-threaded json cells at x 1.289/1.288/1.289/1.232 to
/// 1.115/1.101/1.133/1.081 with sizes -0.618/-0.596/-0.018/-0.095 percent.
/// One step pays more size than wall on every row (see the negative
/// record's R137 sweep), and the same table on the wide-alphabet classes
/// costs text 1.0 to 1.9 percent of size and the dll class most of its
/// frame because its 1-2 MiB repeats need the wider table's retention, so
/// the steps ride the narrow-head verdict. The rows 10-12 Light class
/// keeps its stock log: those rows run one log under libzstd already.
const fn row_light_head_steps(level: i32) -> Option<u32> {
    if row_light_head_band(level) {
        Some(2)
    } else {
        None
    }
}

/// The opt rows' MT job strip tree-fill bound (see
/// [`MatchGeneratorDriver::opt_tree_strip`]), decided once per frame from
/// the frame head's content-aligned twin density.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum OptStripFill {
    /// One ring of the strip's tail: the non-ultra rows' landed bound. A
    /// head carrying far twins at megabyte distances needs the strip's
    /// head region indexed before the parse walks into it.
    #[default]
    Ring,
    /// The stock half reach: a head without far twins repeats inside the
    /// row's own reach, so the ring's extra fill buys no candidates (row
    /// 16's json reads 1,238 to 1,407 ms for +454 B under the ring).
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    HalfReach,
}

/// The btlazy2 ladder rows' (13-15) tree search domain class, decided by
/// the frame head's sampled alphabet (see [`bt_domain_near`]) and its
/// sampled twin reading (see [`head_twins`]).
///
/// The classes are measured on the real cells at 32 MiB level 13, with the
/// domain forced under one binary (six position-rotating rounds each side,
/// sizes against zstd-13): a 4 MiB domain runs 1.55x textreal's and 1.33x
/// jsonreal's 16 MiB wall and produces 2.9 percent denser textreal against
/// 9.5 percent sparser jsonreal; an 8 MiB domain sits at 1.17x on both and
/// 1.3 points denser textreal against 3.1 sparser jsonreal. Rows 14-15 read
/// wider margins of the same sign (4 MiB runs 1.80x and 2.02x textreal's
/// wall at 3.5 and 3.9 percent denser), and every other measured wide class
/// (text, json, skewed, random) is equal or denser at 4 MiB. Only the far
/// repeat class pays for a wide ring; a narrow head's repeats are
/// near-local, where a wide domain only feeds the selection far candidates
/// whose offsets cost more than the literals they displace. The
/// compare-volume head class takes a 2 MiB domain: its twin-dense buckets
/// make the ring's working set the parse's latency term, and the lighter
/// class measured 1.1 to 1.6 percent sparser on the dll cells while still
/// 15 to 18 percent denser than zstd-13 (R156 lane E). Every frame and
/// every MT job starts at [`BtDomain::Far`]; the verdict is per-frame state
/// resolved once from the frame head (the single-threaded entries at their
/// first matching entry, the job paths from the caller's resolved class —
/// see [`MatchGeneratorDriver::set_bt_domain`]), and pure `(level, shape)`
/// queries never resolve one, so headers and strip geometry keep the Far
/// row.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum BtDomain {
    /// The far repeat class ([`BT_DOMAIN_FAR_MIN`]) whose multi-megabyte
    /// match mass the 4 MiB domain cannot serve: the ladder rows' stock
    /// geometry, an 8 MiB reach and a 64 MiB ring at the measured
    /// frontier's knee. The 16 MiB point above it is a ratio buy this row
    /// does not take (R135: 0.88x wall for 4.22 percent of jsonreal.best).
    #[default]
    Far,
    /// Near-local heads: the domain shrinks to the chain row's probe
    /// shrink reach ([`SHRINK_REACH`], measured optimal for the json
    /// class), with the tree ring sized to it.
    Near,
    /// The stock ladder domain — a 4 MiB ring and reach: the sparse wide
    /// heads the far repeat class does not claim, whose far-probe body
    /// promotion ([`bt_domain_class_frame`]) can widen to [`BtDomain::Far`].
    Dense,
    /// The compare-volume wide class ([`BT_DENSE_COMMON`]): a 2 MiB ring
    /// and reach, the narrowest tree domain that keeps the dll cells'
    /// byte lead while fitting the per-worker working set.
    DenseCompare,
}

/// Head sample the domain verdict reads: the same 8 KiB span the
/// small-src, attempts and storage verdicts sample.
pub(crate) const BT_DOMAIN_HEAD_SPAN: usize = 8 * 1024;

/// The domain verdict's sampled-alphabet bar: the same 48-symbol bar as
/// [`BALANCED_ROW_SYMS`]/[`ROW_ATTEMPTS_LIGHT_SYMS`] — json heads read
/// 38-39 distinct and skewed 16 below it, text 66-79 and dll 108-213
/// above, and jsonreal's 66 sits above it with its far class.
const BT_DOMAIN_NEAR_SYMS: u32 = 48;

/// Whether a frame head's sampled alphabet takes [`BtDomain::Near`] (see
/// [`BtDomain`]). A pure function of the head bytes, over the verdict's
/// own 8 KiB sample span whatever longer head the caller holds.
pub(crate) fn bt_domain_near(head: &[u8]) -> bool {
    let span = head.len().min(BT_DOMAIN_HEAD_SPAN);
    sampled_distinct(head, 0, span, BT_DOMAIN_NEAR_SYMS) < BT_DOMAIN_NEAR_SYMS
}

/// The dense-class scan's sample span: the first block's worth of head
/// bytes, the same span every path's resolution can see (the btlazy rows
/// run no pre-split, so the single-threaded entry's first-matching-entry
/// window and the multithreaded frame-head sample are this exact span).
pub(crate) const BT_DOMAIN_DENSE_SPAN: usize = 128 * 1024;

/// The dense-class scan's sample stride and key width.
const BT_DENSE_STRIDE: usize = 64;
const BT_DENSE_KEY: usize = 8;

/// The compare-volume class's bar on a sampled twin's forward common
/// length: the class whose wide ring multiplies the compare volume.
/// Structured-text repeats (jsonreal's key names, text's tiles) run under
/// it; the binary class's multi-hundred-byte twins (dll100's ELF mix: 39 of
/// 2047 samples at 512 bytes or more) run over it.
const BT_DENSE_COMMON: usize = 512;

/// The compare-volume class's verdict bar: the sample fraction whose 8-byte
/// key hits an earlier sample with at least [`BT_DENSE_COMMON`] common
/// bytes. dll100 and dll32 read 1.9 percent, jsonreal 0.24, textreal/text
/// and every narrow head 0, so the bar sits mid-gap on both margins.
const BT_DENSE_MIN: usize = 128;

/// The far class's bar on a sampled twin's forward common length: a repeat
/// this long pays the offset an 8 MiB candidate costs, so the share of
/// sampled positions carrying one is the head's reading on the repeat class
/// the 4 MiB domain cannot serve. dll100 orders the two bars (32.5 percent
/// at 8 bytes, 3.2 at 32, 1.9 at 512), so the far bar sits below the
/// compare-volume bar and the class resolution tests it second.
const BT_DOMAIN_FAR_COMMON: usize = 32;

/// The far class's verdict bar (see [`head_twins`]): the sample fraction
/// whose 8-byte key hits an earlier sample with at least
/// [`BT_DOMAIN_FAR_COMMON`] common bytes. Measured over 128 KiB heads: the
/// jsonreal class reads 5.6 to 18.5 percent (three regions of the payload),
/// textreal 0.34 to 0.54, text 0.83 to 0.88, json 1.2 and the binary class
/// 3.2, so the bar sits an order of magnitude clear of the widest measured
/// margin on both sides.
const BT_DOMAIN_FAR_MIN: usize = 50;

/// The dense-class scan's slot count (latest-wins, one slot per key hash).
const BT_DENSE_SLOTS: usize = 4096;
const BT_DENSE_PRIME: u64 = 0x9e37_79b9_7f4a_7c15;

/// A head's sampled twin reading (see [`head_twins`]).
pub(super) struct HeadTwins {
    /// Hits whose forward common length reaches [`BT_DENSE_COMMON`].
    pub(super) long: usize,
    /// Hits whose forward common length reaches [`BT_DOMAIN_FAR_COMMON`].
    pub(super) mid: usize,
    pub(super) samples: usize,
}

impl HeadTwins {
    /// Whether the compare-volume bar clears (see [`BT_DENSE_MIN`]).
    fn dense(&self) -> bool {
        self.samples > 0 && self.long * BT_DENSE_MIN >= self.samples
    }

    /// Whether the far-repeat bar clears (see [`BT_DOMAIN_FAR_MIN`]).
    fn far(&self) -> bool {
        self.samples > 0 && self.mid * BT_DOMAIN_FAR_MIN >= self.samples
    }
}

/// Sample the head's repeat structure: an 8-byte-key latest-wins scan at
/// [`BT_DENSE_STRIDE`] over the head's first [`BT_DOMAIN_DENSE_SPAN`] bytes,
/// counting sampled positions whose key hits an earlier sample and whose
/// forward common length clears each class's bar. A pure function of the
/// head bytes.
pub(super) fn head_twins(head: &[u8]) -> HeadTwins {
    let span = head.len().min(BT_DOMAIN_DENSE_SPAN);
    let mut twins = HeadTwins {
        long: 0,
        mid: 0,
        samples: 0,
    };
    let mut hashes = [0u32; BT_DENSE_SLOTS];
    let mut poss = [u32::MAX; BT_DENSE_SLOTS];
    let mut p = 0usize;
    while p + BT_DENSE_KEY <= span {
        let key = u64::from_le_bytes(head[p..p + BT_DENSE_KEY].try_into().unwrap());
        let hash = (key.wrapping_mul(BT_DENSE_PRIME) >> 32) as u32;
        let slot = (hash >> 20) as usize;
        let prev = poss[slot] as usize;
        // A stale hash match only inflates the compare count: the forward
        // compare below rejects any false twin before it can count.
        if prev != u32::MAX as usize && hashes[slot] == hash {
            let mut n = 0usize;
            while n < BT_DENSE_COMMON && p + n < span && head[prev + n] == head[p + n] {
                n += 1;
            }
            if n >= BT_DOMAIN_FAR_COMMON {
                twins.mid += 1;
            }
            if n >= BT_DENSE_COMMON {
                twins.long += 1;
            }
        }
        hashes[slot] = hash;
        poss[slot] = p as u32;
        twins.samples += 1;
        p += BT_DENSE_STRIDE;
    }
    twins
}

/// The frame head's domain class (see [`BtDomain`]): the narrow-alphabet
/// bar first, then the head's sampled twin reading on the wide remainder.
/// The two wide classes split on repeat length: a head whose twins reach
/// [`BT_DENSE_COMMON`] takes the compare-volume class's 2 MiB domain, one
/// whose twins reach only [`BT_DOMAIN_FAR_COMMON`] in enough places keeps
/// the far repeat class's 8 MiB reach, and a head without that repeat mass
/// keeps the sparse wide class's 4 MiB domain (see the frontier on
/// [`BtDomain::Dense`] and [`BtDomain::DenseCompare`]). A pure function
/// of the head bytes; every resolution path feeds it the same head span
/// (see [`BT_DOMAIN_DENSE_SPAN`]).
pub(crate) fn bt_domain_class(head: &[u8]) -> BtDomain {
    bt_domain_class_parts(head).0
}

/// [`bt_domain_class`]'s head verdict plus whether it took the sparse wide
/// `Dense` branch (the only branch the body probe can promote).
fn bt_domain_class_parts(head: &[u8]) -> (BtDomain, bool) {
    if bt_domain_near(head) {
        return (BtDomain::Near, false);
    }
    let twins = head_twins(head);
    if twins.dense() {
        (BtDomain::DenseCompare, false)
    } else if twins.far() || twins.samples == 0 {
        (BtDomain::Far, false)
    } else {
        (BtDomain::Dense, true)
    }
}

/// Whether [`bt_domain_class`] took the sparse wide `Dense` branch, the
/// only branch the body probe can promote.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(crate) fn bt_domain_sparse_wide(head: &[u8]) -> bool {
    matches!(bt_domain_class_parts(head), (BtDomain::Dense, true))
}

/// Whether the frame's own LDM arm is live over this window and head
/// alphabet: the far repeat band is already served without widening the
/// tree domain.
fn ldm_serves_far(
    params: &LevelParams,
    ldm_mode: crate::LdmMode,
    ldm_arming: LdmArming,
    head: &[u8],
) -> bool {
    let ldm = match ldm_mode {
        crate::LdmMode::Auto => params.ldm,
        crate::LdmMode::Enable => true,
        crate::LdmMode::Disable => false,
    };
    let live = ldm
        && params.chain_reach != Some(SHRINK_REACH)
        && match ldm_mode {
            crate::LdmMode::Enable => true,
            crate::LdmMode::Disable => false,
            crate::LdmMode::Auto => {
                ldm_min_window(ldm_arming).is_some_and(|bar| params.window >= bar)
            },
        };
    let head = &head[..head.len().min(BT_DOMAIN_DENSE_SPAN)];
    live && sampled_distinct(head, 0, head.len(), LDM_SYMS_MIN) >= LDM_SYMS_MIN
}

/// Whether a sparse wide head's body promotes its frame to the far
/// domain: runs the body probe once and stands down when the row's LDM
/// arm already serves the far band over this window and alphabet.
fn body_promotes(
    head: &[u8],
    frame: &[u8],
    params: &LevelParams,
    ldm_mode: crate::LdmMode,
    ldm_arming: LdmArming,
) -> bool {
    !ldm_serves_far(params, ldm_mode, ldm_arming, head) && far_screen::body_far_repeat(frame)
}

/// Whether the frame still needs the body probe: a sparse wide `Dense`
/// head on a btlazy row whose own LDM arm does not already serve the far
/// band over this window and alphabet.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(crate) fn bt_domain_needs_body(
    head: &[u8],
    level: Level,
    shape: InputShape,
    ldm_mode: crate::LdmMode,
    ldm_arming: LdmArming,
) -> bool {
    if !(13..=15).contains(&level.as_i32()) || !bt_domain_sparse_wide(head) {
        return false;
    }
    let params = params_for_row(
        level,
        shape,
        SmallSrcRow::Btlazy,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    !ldm_serves_far(&params, ldm_mode, ldm_arming, head)
}

/// The frame's domain class from its head and body under the row's LDM
/// stand-down. A sparse wide head whose body clears the far-repeat bar
/// ([`far_screen::body_far_repeat`]) promotes to [`BtDomain::Far`];
/// every other class keeps the head verdict. The body probe runs only on
/// the sparse wide branch, so the compare-volume head class, the near
/// alphabet and the far head class keep their head-only decisions.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(crate) fn bt_domain_class_frame(
    head: &[u8],
    frame: &[u8],
    level: Level,
    shape: InputShape,
    ldm_mode: crate::LdmMode,
    ldm_arming: LdmArming,
) -> BtDomain {
    let (domain, sparse) = bt_domain_class_parts(head);
    if !(sparse && domain == BtDomain::Dense) || !(13..=15).contains(&level.as_i32()) {
        return domain;
    }
    let params = params_for_row(
        level,
        shape,
        SmallSrcRow::Btlazy,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    if body_promotes(head, frame, &params, ldm_mode, ldm_arming) {
        BtDomain::Far
    } else {
        domain
    }
}

impl MatchGeneratorDriver {
    /// Pre-resolve the btlazy rows' frame domain from the frame's body
    /// before the first block: a sparse wide head whose body clears the
    /// far-repeat bar keeps `Far` by clearing the pending head resolve;
    /// every other class stays on that head resolve. No-op outside the
    /// btlazy band and below a beyond-Dense candidate distance.
    pub(crate) fn adopt_body_domain(&mut self, frame: &[u8], level: Level) {
        if !matches!(level.as_i32(), 13..=15) {
            return;
        }
        let head = &frame[..frame.len().min(BT_DOMAIN_DENSE_SPAN)];
        let (domain, sparse) = bt_domain_class_parts(head);
        if !(sparse && domain == BtDomain::Dense) {
            return;
        }
        if body_promotes(head, frame, &self.params, self.ldm_mode, self.ldm_arming) {
            self.set_bt_domain(BtDomain::Far, level);
        }
    }

    /// Whether the driver's frame still needs the body probe before its
    /// first block (see [`bt_domain_needs_body`]), evaluated over the
    /// driver's own arming and shape.
    pub(crate) fn needs_body_domain(&self, head: &[u8], level: Level) -> bool {
        if !(13..=15).contains(&level.as_i32())
            || !matches!(bt_domain_class_parts(head), (BtDomain::Dense, true))
        {
            return false;
        }
        !ldm_serves_far(&self.params, self.ldm_mode, self.ldm_arming, head)
    }
}

/// The balanced row's candidate storage, decided by the frame head's
/// sampled alphabet (see [`balanced_store`]). The chain walk is
/// latency-bound at about 66 cycles per link step over the 12 MiB
/// two-table working set, a regime wide-alphabet shapes pay in full
/// because their candidates sit megabytes apart, while libzstd's own
/// lazy-family rows hold every candidate inside one cache line per
/// bucket. Narrow-alphabet frames keep the chain: their dense
/// near-repeats are the chain's selection edge (json's reach-probe
/// shrink is its ratio win), and the row's per-search scan volume is
/// real work there (json measured x1.73 against the chain's x0.77).
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub(crate) enum BalancedStore {
    /// The ladder's stock hash-chain row 9 — the default of every frame
    /// at reset, of every pure `(level, shape)` query (headers, strip
    /// geometry) and of every multithreaded job.
    #[default]
    Chain,
    /// The tagged row matcher at the balanced row's window and search
    /// domain (dll-class heads; see [`BALANCED_ROW_HEAD_SYMS`]): wide
    /// alphabets whose duplicated mass lives in the 1-16 MiB distance
    /// classes the row reach serves and whose cold start the chain's
    /// literal-aware selection already serves best.
    Row,
    /// [`BalancedStore::Row`] plus the DUBT cold-start head (text-class
    /// heads): the row shares the chain's newest-first cold-start
    /// deficit — nearer-shorter candidates while no cross-tile history
    /// exists — which the tree's oldest-first order closes. The band
    /// keeps the head's code but not its parse
    /// ([`BALANCED_ROW_HEAD_COLD_START`]).
    RowHead,
}

/// Head sample the storage verdict reads: the same 8 KiB span the
/// small-src and attempts verdicts sample.
pub(crate) const BALANCED_STORE_HEAD_SPAN: usize = 8 * 1024;

/// The storage verdict's sampled-alphabet bar: json heads read 38-39
/// distinct bytes and skewed 16 below it, text 66-79 and dll 108-213
/// above (the small-src swap's corpus calibration, measured on heads at
/// 1K-128K).
const BALANCED_ROW_SYMS: u32 = 48;

/// The cold-head bar inside the wide class: text heads read 66-79 below
/// it, dll 108-213 above.
const BALANCED_ROW_HEAD_SYMS: u32 = 96;

/// The frame head's storage verdict (see [`BalancedStore`]). A pure
/// function of the head bytes.
pub(crate) fn balanced_store(head: &[u8]) -> BalancedStore {
    let syms = sampled_distinct(head, 0, head.len(), BALANCED_ROW_HEAD_SYMS);
    if syms >= BALANCED_ROW_HEAD_SYMS {
        BalancedStore::Row
    } else if syms >= BALANCED_ROW_SYMS {
        BalancedStore::RowHead
    } else {
        BalancedStore::Chain
    }
}

/// Whether the [`BalancedStore::RowHead`] band runs the cold-start DUBT
/// head. The class verdict keeps the band (its alphabet separates it from
/// the dll class's [`BalancedStore::Row`], which takes the dieted attempts
/// budget), but the head's parse is a per-frame cost the band's own
/// content does not repay: on 8 MiB level-9 slices the head plus its
/// handoff is 27.4% (jsonreal) and 19.1% (textreal) of the encode for
/// +0.058% and +0.080% size on the 32 MiB cells, while the tiled `text`
/// shape is its one real buyer at +2.53%. The head's code stays behind
/// this switch so a future band policy can re-key it without re-deriving
/// the parse. No head-byte discriminator separates `text` from textreal
/// (the exact-twin scans read 0 on both), so the choice is per class.
const BALANCED_ROW_HEAD_COLD_START: bool = false;

/// The row twin's chain reach: its search domain, one step under the
/// 24-bit packed row entry's wrap (see [`balanced_row_params`]).
pub(crate) const BALANCED_ROW_REACH: usize = 1 << 24;

/// The balanced row's row-storage twin (see [`BalancedStore`]): libzstd's
/// own L9 geometry (H21 at rowLog 4, 15 attempts, lazy2) at this ladder's
/// W26 window and LDM far domain, with the search domain capped at W24 —
/// the row entry's 24-bit position domain wraps past 16 MiB, so the
/// reach check must stay inside it or wrapped older entries rebuild as
/// phantom in-window candidates, and LDM owns the classes beyond the cap
/// through generate's `offset > reach` retain bar.
const fn balanced_row_params(store: BalancedStore) -> LevelParams {
    let p = with_ldm(with_chain_reach(
        row(21, 4, 1 << 26, 16, 2),
        BALANCED_ROW_REACH,
    ));
    match store {
        BalancedStore::RowHead if BALANCED_ROW_HEAD_COLD_START => with_head(p),
        _ => p,
    }
}

/// The dll class's attempts budget inside the storage verdict (see
/// [`BalancedStore::Row`]): the twin's stock budget of 16 candidates (15
/// at the width-minus-one cap) pays 15 verifies per search over rows whose
/// density the LDM far classes already own — the 31-attempt refusal's own
/// finding — so the dieted class resolves [`RowAttempts::Light`] and
/// takes this budget instead. Calibrated on dll100 and dll32 balanced
/// bulk single-thread against the stock 15: 8 keeps both size bars with
/// wide margins at +0.36 and +0.24 percent size for +10 percent wall,
/// while 12 buys half the wall and 4 spends +1.03 percent size on dll100
/// for a far worse marginal rate (the calibration table is in the
/// matchers record). A static per-frame verdict only: the R79 per-block
/// oracle bound found no live search statistic predicting the profitable
/// budget (0.01-0.41 correlation), and the blanket halving of every row
/// stays refused.
pub(crate) const BALANCED_ROW_LIGHT_ATTEMPTS: u32 = 8;

/// Whether a level's small-src frames adopt a class-swap row behind the
/// head verdict (see [`small_src_class_row`]): libzstd's srcSize-keyed
/// clevels columns change strategy class one band earlier than the
/// default table, and the plain ladder trails those classes on
/// wide-alphabet small frames. Level 4's arm carries its own 16 KiB
/// boundary inside `small_src_class_row`, so the verdict it pends here
/// is inert above the boundary (the class row returns None and the
/// ladder row resolves either way).
pub(super) const fn small_src_class_swapped(level: i32) -> bool {
    matches!(level, 4..=10)
}

/// The class swap's extended band, 4 and 5-8 and 11-17, on plain frames
/// only. A dictionary frame resolves [`SmallSrcRow::Stock`] before its
/// own row semantics (see `load_dictionary`), because `small_dict_row`'s
/// band owns these levels there; 9/10 keep R8's swap row on every frame,
/// so they stay out (the seed-image projection mirrors this predicate).
/// Level 4 stands down over the whole 128 KiB small-src span: above its
/// 16 KiB swap boundary the class row returns None, so the stock
/// resolution coincides with the swap one at dfast.
pub(super) const fn small_src_class_plain_only(level: i32) -> bool {
    matches!(level, 4 | 5..=8 | 11..=17)
}

/// The row a small-src frame adopts through the class swap: libzstd's
/// srcSize-keyed clevels columns change strategy class one band earlier
/// than the default table — its 16 KiB column runs btlazy2 from 9 and
/// btopt from 11, its 128 KiB column btlazy2 at 11-12, btopt at 13-15
/// and btultra at 16-17 — while this ladder keeps the row matcher through
/// 12 and non-ultra rows at 13-17. Measured against the 1.5.7 CLI at
/// 1-64 KiB (the R76 plain-frame differential), text l5-12 read
/// +7..+16% and dll l11-17 +3..+20%. The swap maps the band onto this
/// engine's own rows: 5-10 take R8's btlazy row behind the same
/// 48-symbol head verdict as 9/10 (narrow-alphabet frames keep their
/// ladder rows — the swap's per-position cost is a speed trade the
/// low-alphabet classes do not pay back), and 11-17 take the ladder's
/// 18 row ungated (the opt-ultra class the columns run from 13; the
/// head verdict would hold json's 32-39-symbol frames on the deficit
/// rows, and every measured shape — json l14 16K +117 B, dll l11 2K
/// +21 B — reads smaller on the 18 row, narrow alphabets included).
/// R77 added the 16 KiB column's level-4 arm behind its own size
/// boundary: that column runs greedy where the ladder keeps dfast (the
/// 128/256 KiB columns do not), so level 4 at a known length <= 16 KiB
/// takes R8's row behind the same head verdict as 5-10.
const fn small_src_class_row(level: i32, len: Option<u64>) -> Option<LevelParams> {
    match level {
        // The 16 KiB column's greedy row one rung down (R77): the column
        // swaps level 4 to greedy where the 128/256 KiB columns keep
        // dfast, and 32 KiB frames sit at parity, so the boundary is the
        // column's own. Literal ports of the column's chain row left text
        // l4 +2.3..+5.2% behind the CLI (the row matcher's own greedy row
        // +6..+12%), while R8's btlazy row reads ahead of the reference's
        // greedy itself — the engine's own row, behind the same
        // 48-symbol head verdict as 5-10.
        4 if matches!(len, Some(n) if n <= SMALL_SRC_CLASS_L4_MAX) => {
            Some(btlazy(17, 1 << 17, bt_knobs(5, 16)))
        },
        5..=10 => Some(btlazy(17, 1 << 17, bt_knobs(5, 16))),
        11..=17 => Some(LEVEL_PARAMS[18]),
        _ => None,
    }
}

pub(super) fn params_for(level: Level, shape: InputShape) -> LevelParams {
    params_for_row(
        level,
        shape,
        SmallSrcRow::Btlazy,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    )
}

pub(super) const fn params_for_row(
    level: Level,
    shape: InputShape,
    row: SmallSrcRow,
    attempts: RowAttempts,
    store: BalancedStore,
    bt_domain: BtDomain,
    deep: DeepEffort,
) -> LevelParams {
    let mut p = params_for_level(level);
    if let Some(wl) = shape.window_log {
        p.window = 1usize << clamp_u32(wl, 10, 27);
    }
    p.small_src = matches!(shape.len, Some(n) if n <= SMALL_SRC_MAX);
    // Small-input class swap (libzstd's srcSize-keyed clevels columns;
    // see [`small_src_class_row`]). R8 swapped the balanced tier's 9/10
    // lazy2 rows to a btlazy row — the chain's newest-first selection
    // accepts nearer-shorter candidates where the tiny window leaves the
    // tree's full coverage cheap, and the DUBT parse measured strictly
    // smaller on every class (text 16 KiB -282 B vs the chain, json
    // -107, skewed +9). R27 made the swap a head verdict (`row`): the
    // 64K-128K band pays the row's per-position cost at 2-4x for none of
    // that size on the low-alphabet classes (see [`SmallSrcRow`]); R76
    // extended the same class shift and verdict to the columns' own bands
    // (see [`small_src_class_row`]).
    if matches!(row, SmallSrcRow::Btlazy)
        && p.small_src
        && let Some(swap) = small_src_class_row(level.as_i32(), shape.len)
    {
        // A forced window rides the swap like every other row: C applies the
        // user's windowLog AFTER the small-table pick
        // (ZSTD_getCParamsFromCCtxParams: table -> ZSTD_overrideCParams ->
        // adjustCParams), so the swap's declared window is the forced one
        // (the source clamp below can only lower it further, and the
        // geometry clamps to that final window exactly like the ladder
        // rows' path).
        let mut swapped = swap;
        if let Some(wl) = shape.window_log {
            swapped.window = 1usize << clamp_u32(wl, 10, 27);
        }
        let mut p = adjust_params(swapped, shape.len);
        // The replacement row's constructor defaults the flag to
        // false; the frame IS small — the downstream small-src gates
        // (the btlazy tree's hash width screen) read it from the
        // adopted row, not from this branch.
        p.small_src = true;
        return p;
    }
    // The deep ladder rows' narrow-alphabet effort class (see
    // [`DeepEffort`]): a narrow head runs the balanced tier's chain row.
    // Only the opt rows reach here (the small-src swap returned above), and
    // the level guard keeps a future deep row out of the substitution until
    // its class is measured.
    if matches!(deep, DeepEffort::Narrow)
        && let Some(cheap) = deep_narrow_row(level.as_i32())
    {
        let mut swapped = cheap;
        if let Some(wl) = shape.window_log {
            swapped.window = 1usize << clamp_u32(wl, 10, 27);
        }
        return adjust_params(swapped, shape.len);
    }
    // The balanced row's storage substitution (see [`BalancedStore`]):
    // only the stock chain row 9 qualifies — the small-src swap above
    // returned early, and a forced window rides the twin like every
    // other row. The verdict engages on frame-continuous
    // single-threaded frames of at least the reach probe's size bar (see
    // the entry points), so pure queries, MT jobs and smaller frames
    // keep the stock chain bytes.
    if !matches!(store, BalancedStore::Chain)
        && level.as_i32() == 9
        && matches!(p.strategy, Strategy::Chain(_))
        && matches!(p.chain_reach, Some(KEEP_REACH))
    {
        let mut swapped = balanced_row_params(store);
        // The dll class's attempts diet: a resolved Light verdict takes the
        // twin's reduced candidate budget (see [`BALANCED_ROW_LIGHT_ATTEMPTS`]);
        // the text class resolves Stock and keeps the stock budget.
        if let RowAttempts::Light = attempts {
            swapped.search_depth = BALANCED_ROW_LIGHT_ATTEMPTS;
        }
        if let Some(wl) = shape.window_log {
            swapped.window = 1usize << clamp_u32(wl, 10, 27);
        }
        return adjust_params(swapped, shape.len);
    }
    // The btlazy rows' domain class (see [`BtDomain`]): a near-local head
    // shrinks the tree ring and search domain to the chain row's probe
    // shrink reach, the compare-volume class to 2 MiB and the sparse wide
    // class keeps 4 MiB. Only the ladder rows 13-15 reach here as btlazy2
    // — the small-src swap rows returned above, and the level guard keeps
    // a future btlazy row out of the substitution until its class is
    // measured.
    if matches!(level.as_i32(), 13..=15)
        && let Strategy::BtLazy(knobs) = p.strategy
    {
        match bt_domain {
            BtDomain::Near => {
                p.strategy = Strategy::BtLazy(OptKnobs {
                    bt_log: SHRINK_REACH.trailing_zeros(),
                    ..knobs
                });
                p.chain_reach = Some(SHRINK_REACH);
            },
            BtDomain::Dense => {
                p.strategy = Strategy::BtLazy(OptKnobs {
                    bt_log: 22,
                    ..knobs
                });
                p.chain_reach = Some(1 << 22);
            },
            BtDomain::DenseCompare => {
                p.strategy = Strategy::BtLazy(OptKnobs {
                    bt_log: 21,
                    ..knobs
                });
                p.chain_reach = Some(1 << 21);
            },
            BtDomain::Far => {},
        }
    }
    // Small-input policy (libzstd's small-src rows run searchLength 4 at
    // every lazy-family level): the row matcher's default 5 prices
    // literals against long-run entropy; a <= 128 KiB block accepts the
    // shorter matches its tiny window makes common.
    if p.small_src && matches!(p.strategy, Strategy::Row(_)) {
        p.min_match = 4;
    }
    // The row band's attempts diet (see [`RowAttempts`]): a resolved
    // Light verdict takes the reduced candidate budget and, at rows 5-8,
    // the smaller head table (see [`row_light_head_steps`]). Pure queries
    // never resolve a verdict, so headers and strip geometry keep the
    // stock row.
    if let RowAttempts::Light = attempts {
        if let Some(depth) = row_light_search_depth(level.as_i32()) {
            p.search_depth = depth;
        }
        if let Some(steps) = row_light_head_steps(level.as_i32()) {
            p.hash_log = p.hash_log.saturating_sub(steps);
        }
    }
    let p = if level.as_i32() == 0 {
        p
    } else {
        adjust_params(p, shape.len)
    };
    // C sizes the opt family's 3-byte table at MIN(17, windowLog)
    // (zstd_compress.c:2027); `adjust_params` applies that clamp only
    // under a known length, so a forced window carries it here.
    let wlog = p.window.trailing_zeros();
    match p.strategy {
        Strategy::Opt(mut knobs) => {
            knobs.hash3_log = min_u32(knobs.hash3_log, wlog);
            LevelParams {
                strategy: Strategy::Opt(knobs),
                ..p
            }
        },
        Strategy::BtLazy(mut knobs) => {
            knobs.hash3_log = min_u32(knobs.hash3_log, wlog);
            LevelParams {
                strategy: Strategy::BtLazy(knobs),
                ..p
            }
        },
        _ => p,
    }
}

/// Downsize a row for a known source length — the window half of
/// libzstd's `ZSTD_adjustCParams_internal`: the window clamps to the
/// source's log (so small inputs never pay large-input reach or memory).
/// `None` (unknown size) skips the window downsize, like libzstd's
/// ZSTD_CONTENTSIZE_UNKNOWN — but the geometry clamp below still runs:
/// C bounds every search loop by `ZSTD_getLowestMatchIndex` at the FINAL
/// windowLog unconditionally (`windowLow = curr - (1 << windowLog)` in
/// zstd_lazy.c/zstd_opt.c), so a forced window on an unknown-length
/// stream must shrink the domain too (todo 26: the ring-reach rows
/// scanned past the declared window and libzstd rejected the frames).
const fn adjust_params(mut p: LevelParams, src: Option<u64>) -> LevelParams {
    if let Some(n) = src {
        // srcLog = ceil(log2(max(n, 2^HASHLOG_MIN))), floored at the frame
        // format's minimum window log. A known-empty source clamps too:
        // tSize 0 lands at the HASHLOG_MIN floor, so a windowed empty
        // frame declares the format's 1 KiB minimum, C's srcLog ladder.
        let t = max_u64(n, 1 << 6);
        let src_log = max_u32(64 - (t - 1).leading_zeros(), 10);
        // Non-power-of-two windows (the Fastest row's 768 KiB) round up.
        let wlog = min_u32(64 - (p.window as u64 - 1).leading_zeros(), src_log);
        p.window = 1usize << wlog;
    }
    clamp_geometry_to_window(p)
}

/// The unconditional half of the adjustment: the search domain and every
/// table log clamp to the row's FINAL window log, whatever declared it
/// (a source clamp or a forced `window_log`). Mirrors C's relations in
/// `ZSTD_adjustCParams_internal` (`hashLog > dictAndWindowLog+1` and
/// `cycleLog > dictAndWindowLog` clamps): our bt ring stores two u32
/// link slots per position, so its `bt_log` IS the cycle log (C's
/// `chainLog - btScale`), hence `bt_log <= windowLog`. The stock ladder
/// rows satisfy every relation by construction (`chain_reach <= window`),
/// so this only fires under a forced window or a source clamp —
/// unknown-length stock frames keep their exact bytes.
const fn clamp_geometry_to_window(mut p: LevelParams) -> LevelParams {
    let wlog = 64 - (p.window as u64 - 1).leading_zeros();
    p.chain_reach = match p.chain_reach {
        Some(r) => Some(min_usize(r, p.window)),
        None => None,
    };
    p.hash_log = min_u32(p.hash_log, wlog + 1);
    p.strategy = match p.strategy {
        Strategy::Dfast(small) => Strategy::Dfast(min_u32(small, wlog + 1)),
        Strategy::Chain(c) => Strategy::Chain(min_u32(c, wlog)),
        // The row layout is size-invariant: rel_row + entries lands below
        // 2^hash_log for any row_log (the hash width shrinks with it), so
        // only a degenerate row_log at or above hash_log needs the clamp.
        Strategy::Row(rl) => Strategy::Row(min_u32(rl, wlog)),
        Strategy::Opt(mut knobs) => {
            knobs.bt_log = min_u32(knobs.bt_log, wlog);
            knobs.hash3_log = min_u32(knobs.hash3_log, wlog);
            Strategy::Opt(knobs)
        },
        Strategy::BtLazy(mut knobs) => {
            knobs.bt_log = min_u32(knobs.bt_log, wlog);
            knobs.hash3_log = min_u32(knobs.hash3_log, wlog);
            Strategy::BtLazy(knobs)
        },
        Strategy::Fast => Strategy::Fast,
    };
    p
}

/// The <= 16 KiB clevels table's row a dictionary frame adopts when its
/// pledged payload is small (see `load_dictionary`): the chain rows
/// (levels 4-8) carry their fixture-tuned depths; the opt rows (11-22)
/// are [`small_dict_opt_row`]'s strategy-class swap. Levels 9-10 map to
/// `None` — their small-table rows are btlazy2, and the fixture has our
/// rows at or past the CLI there (2026-09-21: -9 raw -0.2%).
pub(super) enum SmallDictRow {
    /// The table's greedy/lazy/lazy2 row as a plain-chain parse at
    /// H14/C14 (`depth`/`lazy` tuned past libzstd's 1<<S on the fixture).
    Chain { depth: u32, lazy: u32 },
    /// The table's btopt/btultra/btultra2 row as a [`Strategy::Opt`]
    /// parse.
    Opt(LevelParams),
}

/// Resolve the <= 16 KiB clevels row for a dictionary frame's level (see
/// [`SmallDictRow`]); `window`/`shape` feed the opt rows' construction.
pub(super) fn small_dict_row(level: i32, window: usize, shape: InputShape) -> Option<SmallDictRow> {
    match level {
        4 => Some(SmallDictRow::Chain {
            depth: 128,
            lazy: 0,
        }),
        5 => Some(SmallDictRow::Chain { depth: 64, lazy: 1 }),
        6 | 7 => Some(SmallDictRow::Chain { depth: 64, lazy: 2 }),
        8 => Some(SmallDictRow::Chain {
            depth: 256,
            lazy: 2,
        }),
        11..=22 => small_dict_opt_row(level, window, shape).map(SmallDictRow::Opt),
        _ => None,
    }
}

/// The <= 16 KiB clevels table's opt-family rows (levels 11-22): btopt at
/// 11-12, btultra at 13-15, btultra2 from 16 — one [`Strategy::Opt`] row
/// per level carrying the table's (searchLog, searchLength, targetLength)
/// knobs at hash H14 through row 13 and H15 from 14, ring C15. `window`
/// is the live shape-clamped frame window (the swap replaces the strategy
/// class and table geometry, not the reach — the landed chain swap's
/// rule); `adjust_params` then clamps the logs exactly like libzstd's
/// `ZSTD_adjustCParams_internal` (ring and hash3 floored by the source's
/// log, mirroring its `hashLog3 = MIN(17, windowLog)`).
fn small_dict_opt_row(level: i32, window: usize, shape: InputShape) -> Option<LevelParams> {
    // The row's searchLog (floored at 4: the tree saturates from 1<<4 up,
    // a 1<<3 budget leaves 27 B on the fixture) and hashLog (H14 through
    // row 13, H15 from 14). The remaining knobs are tuned past the table
    // on the fixture (see `load_dictionary`): the price model is ultra for
    // every row (the table's btopt rows at 11-12 lose 2.4 pp raw with
    // integer prices on this parser), searchLength is 3 (row 11's 4 loses
    // 27 B), and targetLength is off — 999 (every row T 12-512 loses to
    // the full DP; the early-stop jump is a large-input speed knob).
    let (search_log, hash_log) = match level {
        11 | 12 => (4, 14),
        13 => (5, 14),
        14 | 17 => (6, 15),
        15 | 18 => (7, 15),
        16 => (5, 15),
        19 | 20 => (8, 15),
        21 => (9, 15),
        22 => (10, 15),
        _ => return None,
    };
    Some(adjust_params(
        opt(hash_log, window, knobs(search_log, 999, 3, 15, true)),
        shape.len,
    ))
}

/// Walk the whole reachable ladder grid and check every geometry relation
/// the matcher's table sizing relies on, returning the count of
/// same-row-count/different-head-span row-level pairs found (the R68
/// rows-kept lockstep precondition — see `resize_tables`'s Row arm).
///
/// The grid is the distinct-geometry cross product reachable through
/// `params_for_row`: every level 0..=22, every head-verdict axis
/// (`SmallSrcRow` × `RowAttempts` × `BtDomain`), one source-length
/// representative per class the geometry reads (the unknown length plus the
/// largest power of two at or below each of [`SMALL_SRC_CLASS_L4_MAX`] and
/// [`SMALL_SRC_MAX`], and the format's widest length) and, since todo 26, the
/// forced-window axis (`None` plus 10..=27 up to the representative's own
/// log): the geometry clamp runs on the unknown length too, so every
/// (len × window) cell must keep the domain/geometry relations below. Cells
/// a class or the clamp makes identical are walked once; that is what keeps
/// the evaluation inside the const evaluator's step budget.
///
/// Relations proven per cell (a violation fails the build):
/// - `hash_log` stays within 10..=30, so `1 << hash_log` fits a usize head span on every target;
/// - a row row keeps `row_log < hash_log` (the row layout's rel_row + entries address below the
///   head span; a degenerate row_log at or above hash_log would collapse the rows to one and break
///   the scan's row extraction), and its row count is a power of two that exactly partitions the
///   head span (`rows * (1 << row_log) == 1 << hash_log`);
/// - a dfast row keeps its short-table log at or below the head log;
/// - the search domain and table geometry sit inside the final window (todo 26): `chain_reach <=
///   window`, the chain/row/bt logs `<= wlog`, `hash_log <= wlog+1` — the exact relations of
///   `clamp_geometry_to_window`, so a resolution path that forgets the clamp fails the build
///   instead of emitting window-violating frames.
///
/// The pair walk then covers the pooled-driver transition the R68 bug #3
/// class rode: for every pair of row levels at the same cell with equal
/// row counts but different head spans, the rows-kept branch must rehead
/// the fused buffer — both spans are powers of two, so the
/// truncate/zero-extend lands exactly, and the row-heads count is
/// unchanged. The count is pinned by [`LADDER_ROW_COLLISIONS`] below, so
/// a ladder edit that adds or removes a collision fails the build and
/// forces a re-verification of the lockstep branch.
#[allow(clippy::too_many_lines)]
const fn prove_ladder_geometry() -> usize {
    const VARIANTS: [(SmallSrcRow, RowAttempts, BalancedStore, BtDomain); 40] = [
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::Far,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::Near,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::Dense,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Chain,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Row,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Light,
            BalancedStore::Row,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::DenseCompare,
        ),
        (
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::RowHead,
            BtDomain::DenseCompare,
        ),
    ];
    // Source-length axis: `params_for_row` reads the length only through
    // the small-src threshold, the level-4 class threshold and the source
    // log clamp, so one representative per class covers every cell the
    // runtime can reach — the unknown length, each class's largest power of
    // two, and the format's widest length.
    const SOURCE_CELLS: [Option<u64>; 4] = [
        None,
        Some(1 << SMALL_SRC_CLASS_L4_MAX.trailing_zeros()),
        Some(1 << SMALL_SRC_MAX.trailing_zeros()),
        Some(1 << 27),
    ];
    let mut collisions = 0usize;
    let mut variant = 0usize;
    while variant < VARIANTS.len() {
        let (row, attempts, store, bt_domain) = VARIANTS[variant];
        let mut src_axis = 0usize;
        while src_axis < SOURCE_CELLS.len() {
            let len = SOURCE_CELLS[src_axis];
            // Window-axis value 0 is the natural window (`None`), the rest a
            // forced log 10..=27. A known length clamps a forced window down
            // to `min(window_log, src_log)` (`adjust_params`), so a window
            // above the cell's own log reproduces the saturated cell exactly
            // and the walk stops there. The unknown-length row has no source
            // clamp, and level 0 skips the adjustment entirely but keeps
            // window-independent relations and row geometry, so those cells
            // walk every window.
            let w_max = match len {
                None => 18,
                Some(n) => n.trailing_zeros() - 9,
            };
            let mut w_axis = 0u32;
            while w_axis <= w_max {
                let window_log = if w_axis == 0 {
                    None
                } else {
                    Some(w_axis + 9)
                };
                let shape = InputShape { len, window_log };
                // The cell's row-family geometry, for the pair walk below.
                let mut heads = [0usize; 23];
                let mut rows = [0usize; 23];
                let mut row_levels = 0usize;
                let mut level = 0i32;
                while level <= 22 {
                    let p = params_for_row(
                        Level::from_zstd(level),
                        shape,
                        row,
                        attempts,
                        store,
                        bt_domain,
                        DeepEffort::Stock,
                    );
                    assert!(p.hash_log >= 10 && p.hash_log <= 30, "hash_log out of span");
                    // The todo-26 domain/geometry relations: everything a
                    // search can walk sits inside the final window. Level
                    // 0 opts out (raw blocks never match; the row skips
                    // the adjustment to stay shape-independent).
                    let wlog = 64 - (p.window as u64 - 1).leading_zeros();
                    if level != 0 {
                        assert!(p.hash_log <= wlog + 1, "hash_log above window+1");
                        if let Some(r) = p.chain_reach {
                            assert!(r <= p.window, "chain_reach above the window");
                        }
                    }
                    match p.strategy {
                        Strategy::Row(rl) => {
                            assert!(rl < p.hash_log, "row_log at/above hash_log");
                            // Every row_log dispatch site instantiates
                            // 4/5/6 (anything else falls to the 6 arm).
                            assert!(rl >= 4 && rl <= 6, "row_log outside the instantiated set");
                            if level != 0 {
                                assert!(rl <= wlog, "row_log above the window");
                            }
                            let cell_rows = 1usize << (p.hash_log - rl);
                            assert!(
                                cell_rows * (1usize << rl) == 1usize << p.hash_log,
                                "rows do not partition the head span"
                            );
                            assert!(cell_rows.is_power_of_two() && cell_rows >= 2);
                            heads[row_levels] = 1usize << p.hash_log;
                            rows[row_levels] = cell_rows;
                            row_levels += 1;
                        },
                        Strategy::Dfast(small) => {
                            assert!(small <= p.hash_log, "dfast short table above the head");
                            if level != 0 {
                                assert!(small <= wlog + 1, "dfast short table above window+1");
                            }
                        },
                        Strategy::Chain(c) => {
                            if level != 0 {
                                assert!(c <= wlog, "chain log above the window");
                            }
                        },
                        Strategy::Opt(knobs) | Strategy::BtLazy(knobs) => {
                            if level != 0 {
                                assert!(knobs.bt_log <= wlog, "bt ring above the window");
                            }
                        },
                        Strategy::Fast => {},
                    }
                    level += 1;
                }
                // Pair walk: the rows-kept lockstep transitions.
                let mut i = 0usize;
                while i < row_levels {
                    let mut j = i + 1;
                    while j < row_levels {
                        if rows[i] == rows[j] && heads[i] != heads[j] {
                            collisions += 1;
                            assert!(heads[i].is_power_of_two() && heads[j].is_power_of_two());
                        }
                        j += 1;
                    }
                    i += 1;
                }
                w_axis += 1;
            }
            src_axis += 1;
        }
        variant += 1;
    }
    collisions
}

/// The pinned [`prove_ladder_geometry`] collision count: every entry is a
/// row-level pair whose pooled-driver transition takes the rows-kept
/// rehead branch. A ladder edit that moves this number fails the build —
/// re-verify the lockstep branch in `resize_tables` (the R68 bug #3
/// precondition: same row count at different hash logs).
// The verdict axes are forty cells (the btlazy domain verdict's dense
// classes tripled them and the compare-volume class added a fourth
// repetition; BtDomain cannot change row-strategy geometry — the Near,
// Dense and DenseCompare substitutions only touch Strategy::BtLazy rows —
// so the count quadrupled exactly, 4 x 936, from the three-domain 3 x 936
// and before rows 10-12 moved their head table one log down). The walk is
// 40 x 53 x 23 cells: one representative per source-length class times the
// windows that class can clamp, so every cell with distinct geometry is
// walked once. The undeduped 40 x 361 x 23 grid is what overran the const
// evaluator's long_running_const_eval budget. The rows 5-8 Light class's
// two head-log steps moved the count 3 x 1280 to 3 x 936: a narrower head
// span leaves fewer row-level pairs sharing a row count.
const LADDER_ROW_COLLISIONS: usize = prove_ladder_geometry();
const _: () = assert!(
    LADDER_ROW_COLLISIONS == 3744,
    "row-geometry collision count moved: re-verify resize_tables' rows-kept lockstep branch"
);

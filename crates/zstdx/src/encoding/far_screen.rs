//! Pre-header far-class screen for the fast rows' mid-size LDM band.
//!
//! The R19 fast/dfast LDM arming keys on declared geometry alone: the
//! frame header serializes before any block parses, so widening the row's
//! stock window (768 KiB-2 MiB) to the far domain could only key on the
//! declared length, which cannot separate a 32 MiB far-class source from
//! a same-size random one (the window descriptor byte would move on
//! both). The bulk path and a pledged stream hold their head bytes
//! before that decision point, so they run this screen there: a
//! content-aligned sampling pass over the first [`SCREEN_SPAN`] bytes
//! that accepts only wide-alphabet heads with dense 64-byte twins.
//!
//! Sampling mirrors the LDM split pass's own trick: a per-byte gear hash
//! (bit `n` of the state depends on the last `n` bytes, so the whole
//! state is a function of exactly the last 64 bytes) whose trigger
//! condition — top 8 bits all zero — fires at content-relative positions,
//! so two copies of one fragment trigger identically whatever their
//! absolute offsets. A position-grid sample would miss every misaligned
//! twin. Fingerprint equality is 64-bit, so a random head produces
//! collision-level twin counts (measured: exactly 0 twins on the 32 MiB
//! corpus random at every sampled span).

use alloc::{vec, vec::Vec};

// `mt_capture_window`'s geometry constants (that entry is mt-only).
#[cfg(feature = "std")]
use super::match_generator::{LDM_FULL_WINDOW, LDM_MIDSIZE_WINDOW, fast_row_far_class};
use super::{
    gear::gear4,
    match_generator::{LDM_SYMS_MIN, LdmArming},
    util::is_uniform,
};

/// Head sample the screen reads. dll32's head carries 35, 296, 355 and
/// 3,627 twins at its 1, 2, 3 and 4 MiB points, so the 3-4 MiB distance
/// class holds 3.3K of them and the span must reach past it for the
/// verdict to see more than the near-field tail.
pub(crate) const SCREEN_SPAN: usize = 4 << 20;

/// Twins (duplicate window fingerprints) an accepted head must show, the
/// far-repeat density class. Measured over 4 MiB head samples of the
/// encode cells: textreal carries 277 twins, json, skewed, random and
/// zeros 0, dll100 3,627, jsonreal 5,317 and the tiled text head 6,107.
/// The count alone does not separate jsonreal from the paying classes
/// (5,317 against 3,627), so the fill's lag carries the verdict (see
/// [`BarLag::Far`]). The bar sits 1.85x over the prose head, and the
/// prose head rejects at the sample's end, paying the whole scan.
const TWIN_ACCEPT: usize = 512;

/// Sample chunk the twin walk covers per early-exit step (see
/// [`twin_scan`]). A chunk is the accept's granularity: the far classes
/// reach the bar inside their first few chunks, so their accept stops
/// there.
const WALK_CHUNK: usize = 256 << 10;

/// The near span: the walk's opening, the reject heuristic's sample, and
/// the lag boundary. A head whose first [`REJECT_SPAN`] walked bytes show
/// fewer than [`REJECT_TWINS`] twins is sparse: the rejected class pays
/// the span scan, not the whole sample (a random 32 MiB head at the
/// fastest row measured −19% wall before it). dll32's opening carries 35
/// twins (its twin mass sits past 3 MiB); the miss-class is a far-class
/// source whose head opens with a novel run this long — it stays stock
/// (a missed arming, never a broken one). A head that fills
/// [`TWIN_ACCEPT`] inside the span is the near-repeat class, which the
/// far capture cannot pay for (see [`BarLag::Far`]): jsonreal fills at
/// 0.52 MiB, 1.9x under this boundary, and dll32 at 3.86 MiB, 3.7x past
/// it.
const REJECT_SPAN: usize = 1 << 20;
const REJECT_TWINS: usize = 8;

/// The screen's verdict on a head sample.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FarHead {
    /// Wide alphabet plus dense content-aligned 64-byte twins: the source
    /// carries the far class, and the mid-size band may arm.
    FarRepeats,
    /// Narrow alphabet (the runtime alphabet gate's own bar — structural
    /// low-alphabet repeats never survive their offset price) or
    /// collision-level twin density.
    Sparse,
}

/// Resolve a frame's LDM arming context from its head sample: callers
/// gate on `match_generator::fast_row_screen_pending` (the fast rows'
/// mid-size band), so a `FarRepeats` head arms the band via
/// [`LdmArming::FrameScreened`].
pub(crate) fn frame_arming(head: &[u8]) -> LdmArming {
    if screen(head) == FarHead::FarRepeats {
        LdmArming::FrameScreened
    } else {
        LdmArming::Frame
    }
}

/// The bulk-mt planner's fast-row capture window (the R21 port of the
/// R19/R20 far class to multithreaded frames): the far window a captured
/// frame's jobs widen to, when the frame's own evidence arms it — the
/// full band (declared length >= LDM_FULL_WINDOW) on geometry exactly as
/// the frame-continuous entry, the mid-size band on this screen's verdict
/// over `span` (the caller's head sample, clamped to [`SCREEN_SPAN`]).
/// `None` for every other class: the chain rows derive their capture
/// window from their own row parameters, and a rejected or below-band
/// fast row keeps the stock per-job parse. Deterministic in the input and
/// level alone, so the grid and the frame bytes stay worker-independent.
#[cfg(feature = "std")]
pub(crate) fn mt_capture_window(
    level: crate::Level,
    shape: crate::InputShape,
    span: &[u8],
) -> Option<u64> {
    let len = shape.len?;
    if !fast_row_far_class(level, shape) || len < LDM_MIDSIZE_WINDOW as u64 {
        return None;
    }
    if len >= LDM_FULL_WINDOW as u64 {
        return Some(LDM_FULL_WINDOW as u64);
    }
    let span = &span[..span.len().min(SCREEN_SPAN)];
    (screen(span) == FarHead::FarRepeats).then_some(LDM_FULL_WINDOW as u64)
}

/// One random u64 per byte value (libzstd's `ZSTD_ldm_gearTab` idiom).
/// Const-generated with splitmix64: the table's job is randomness, not
/// secrecy, and a generated table keeps 2 KiB of literals out of the
/// source.
static GEAR_TAB: [u64; 256] = gear_table();

const fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

const fn gear_table() -> [u64; 256] {
    let mut t = [0u64; 256];
    let mut i = 0usize;
    while i < 256 {
        t[i] = mix64(i as u64 ^ 0x1d8e_4e27_c47d_124f);
        i += 1;
    }
    t
}

/// Window size the trigger and fingerprint read (LDM's
/// `MIN_MATCH_LENGTH`).
const WIN: usize = 64;
/// Trigger mask: the gear state's top 8 bits — one trigger per ~256 bytes
/// on random content. The judgement costs one table probe per trigger,
/// which dwarfs the walk it rides on, so the grid is coarser than LDM's
/// own `HASH_RATE_LOG` rate: a class's twin count scales with the grid,
/// and [`TWIN_ACCEPT`] names the same density class on this one.
const TRIGGER_MASK: u64 = u64::MAX << 56;

/// 64-byte window fingerprint: an 8-lane multiply-xor fold, one lane
/// per 8-byte tile of the window, with a splitmix-style finalizer
/// (screen-local; LDM's own `split_fp` differs, which costs nothing —
/// the screen only ever compares its own fingerprints). The tile fold
/// keeps a twin a whole-window property: a prefix fold twins structured
/// records that differ past the shared prefix wholesale.
#[inline(always)]
fn window_fp(win: &[u8]) -> u64 {
    debug_assert_eq!(win.len(), WIN);
    let lane = |k: usize| u64::from_le_bytes(win[k * 8..k * 8 + 8].try_into().unwrap());
    let acc = lane(0).wrapping_mul(0xa076_1d64_78bd_642f)
        ^ lane(1).wrapping_mul(0xe703_7ed1_a0b4_28db)
        ^ lane(2).wrapping_mul(0x8ebc_6af0_9c88_c6e3)
        ^ lane(3).wrapping_mul(0x5899_65cc_7587_4f13)
        ^ lane(4).wrapping_mul(0x1d8e_4e27_c47d_124f)
        ^ lane(5).wrapping_mul(0xeb44_acca_b455_d165)
        ^ lane(6).wrapping_mul(0xc685_6960_5a92_1e65)
        ^ lane(7).wrapping_mul(0x7394_4f5b_82d3_8245);
    mix64(acc)
}

/// Strided distinct-byte count, the incompressibility gate's sampling
/// idiom: an eighth of the bytes reads a 128-symbol alphabet to ~110, a
/// 256-symbol one to ~248. The count is capped at [`LDM_SYMS_MIN`] (the
/// only consumer compares against that bar; the cap also lets a
/// wide-alphabet head stop the walk the moment the bar is met) and a
/// head whose first [`STAGE1_BYTES`] are a single byte rejects without
/// reading the rest — the strided walk is otherwise a fixed
/// ~512K-iteration cost on every flat head a 40 GB/s row would
/// otherwise spend microseconds on.
///
/// Prefix the RLE probe reads: 4 KiB covers an RLE opening fully while
/// every class that must reach the full scan (json ~110 distinct,
/// text/random ~248) shows its mix within the first few dozen bytes.
/// The probe is a single SIMD uniformity pass, not a counting walk —
/// per-byte counting on the strided samples cost text.fast ~3% wall
/// (every screen call pays it, and wide-alphabet heads never take the
/// RLE exit).
const STAGE1_BYTES: usize = 4 * 1024;
const CAP_HUNT: usize = 4096;
fn strided_distinct(head: &[u8]) -> u32 {
    let probe = &head[..head.len().min(STAGE1_BYTES)];
    if is_uniform(probe) {
        return 0;
    }
    let mut seen = [false; 256];
    let mut n = 0u32;
    for &b in head.iter().step_by(8).take(CAP_HUNT) {
        let seen = &mut seen[b as usize];
        if !*seen {
            *seen = true;
            n += 1;
            if n >= LDM_SYMS_MIN {
                return LDM_SYMS_MIN;
            }
        }
    }
    // The remainder runs cap-free: a body with an early return keeps
    // its loop un-rotated (the always-capped walk measured 2-3x the
    // per-element cost of the old loop on text.fast, which never
    // reaches the bar).
    let start = (CAP_HUNT * 8).min(head.len());
    for &b in head[start..].iter().step_by(8) {
        let seen = &mut seen[b as usize];
        if !*seen {
            *seen = true;
            n += 1;
        }
    }
    n
}

/// Insert `fp` into the open-addressed table; `true` when an equal
/// fingerprint already sat there (a twin). Slot 0 doubles as the empty
/// sentinel, so a fingerprint that hashes to 0 itself is skipped (a
/// 2^-64 event, deterministic either way).
#[inline]
fn twin_insert(table: &mut [u64], mask: usize, fp: u64) -> bool {
    if fp == 0 {
        return false;
    }
    let mut slot = (fp as usize) & mask;
    loop {
        let e = table[slot];
        if e == fp {
            return true;
        }
        if e == 0 {
            table[slot] = fp;
            return false;
        }
        slot = (slot + 1) & mask;
    }
}

/// Fingerprint-and-insert the window ending at byte `p` (inclusive);
/// `false` before the first full window fills or when the window is not
/// a twin.
#[inline]
fn twin_at(head: &[u8], table: &mut [u64], mask: usize, p: usize) -> bool {
    p + 1 >= WIN && {
        let fp = window_fp(&head[p + 1 - WIN..=p]);
        twin_insert(table, mask, fp)
    }
}

/// The screen over a head sample (`head.len() <= SCREEN_SPAN`; callers
/// clamp). The alphabet bar runs first (a strided pass, µs-scale) —
/// low-alphabet heads reject without the sampling pass — then the
/// content-aligned twin count (see [`twin_scan`]).
pub(crate) fn screen(head: &[u8]) -> FarHead {
    if head.len() < WIN || strided_distinct(head) < LDM_SYMS_MIN {
        return FarHead::Sparse;
    }
    if twin_scan(head, BarLag::Far) {
        FarHead::FarRepeats
    } else {
        FarHead::Sparse
    }
}

/// The head sample's far-twin density on its own, without the alphabet bar:
/// the same sampling pass [`screen`] runs. The narrow-alphabet classes
/// carry exact content-aligned twins well past the screen's own gate — the
/// tiled `text` head reads 6,107 twins over 4 MiB and 102 sampled symbols
/// — so a caller keying on repeat distance alone (the opt rows' MT strip
/// fill bound, see `MatchGeneratorDriver::opt_strip_fill`) reads this.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(crate) fn far_twin_density(head: &[u8]) -> bool {
    head.len() >= WIN && twin_scan(head, BarLag::Any)
}

/// Where the twin bar must fill: the lag the counted twins sit at decides
/// the head's class.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BarLag {
    /// Anywhere in the sample: [`far_twin_density`], the opt rows'
    /// strip-fill bound, reads repeat distance alone.
    Any,
    /// Past the near span only. A head that fills the bar inside
    /// [`REJECT_SPAN`] repeats at near distance, where the far capture pays
    /// wall for little density: a 4 MiB jsonreal head fills it at 0.52 MiB
    /// and the armed capture reads +2.2 percent at stream level 1 for 3.0x
    /// the open stream-mt wall (see docs/src/dev/perf/matchers.md). dll32
    /// and dll100 fill it at 3.86 MiB, and their frames read 43 to 214
    /// percent sparser with the capture demoted.
    Far,
}

/// The content-aligned twin count: `true` when the bar fills at the
/// [`BarLag`] rule, `false` at the sample's end, and `false` past
/// [`REJECT_SPAN`] for a twinless opening so a sparse head stops the scan
/// early. A trigger that fires accepts only a window fingerprint already
/// in the table.
fn twin_scan(head: &[u8], lag: BarLag) -> bool {
    // One slot per ~48 bytes of head (expected inserts: one per ~256
    // bytes on the trigger grid) keeps the load factor far under two
    // thirds; 4 MiB heads land at 128 Ki slots — 1 MiB, L2-resident.
    let slots = (head.len() / 48).next_power_of_two();
    let mask = slots - 1;
    let mut table = vec![0u64; slots];
    let mut twins = 0usize;
    // A twin needs both of its copies, so the walk order is the accept's
    // span. The sample's opening runs first, which is also the lag
    // boundary's sample: a class whose repeats live inside it (jsonreal's
    // half MiB) fills the bar there, and the twinless class stops at its
    // end.
    let opening = head.len().min(REJECT_SPAN);
    let mut start = 0usize;
    while start < opening {
        let lo = (start + WALK_CHUNK).min(opening);
        // A fill inside the opening is the near-repeat class: it reads
        // repeat distance alone, which is the capture's blind side.
        if twin_chunk(head, &mut table, mask, start, lo, &mut twins) {
            return lag == BarLag::Any;
        }
        start = lo;
    }
    if opening == REJECT_SPAN && twins < REJECT_TWINS {
        return false;
    }
    // The rest runs from both ends inward. The far classes pair distant
    // copies: dll32's opening carries 35 twins and its last quarter MiB
    // another 1,022, so its bar is reached as soon as the tail joins the
    // opening, and the middle is never read.
    let (mut low, mut high) = (opening, head.len());
    let mut from_tail = true;
    while high > low {
        let (lo, hi) = if from_tail {
            (high.saturating_sub(WALK_CHUNK).max(low), high)
        } else {
            (low, (low + WALK_CHUNK).min(high))
        };
        if twin_chunk(head, &mut table, mask, lo, hi, &mut twins) {
            return true;
        }
        if from_tail {
            high = lo;
        } else {
            low = hi;
        }
        from_tail = !from_tail;
    }
    false
}

/// Walk one chunk `[lo, hi)` of the sample, `true` at [`TWIN_ACCEPT`]. The
/// chunk is primed with the [`WIN`] bytes below it, so every position is
/// counted with its own window whatever chunk order the walk takes, and
/// the walk reports the straight walk's count.
fn twin_chunk(
    head: &[u8],
    table: &mut [u64],
    mask: usize,
    lo: usize,
    hi: usize,
    twins: &mut usize,
) -> bool {
    let mut h = 0xffff_ffff_0000_0000u64;
    let mut i = 0usize;
    let mut count = *twins;
    if lo >= WIN {
        // The chain state at `lo` is a function of the [`WIN`] bytes below
        // it; the primed positions belong to the chunk that covers them.
        i = lo - WIN;
        while i < lo {
            h = gear4(&GEAR_TAB, &head[i..], h).3;
            i += 4;
        }
    }
    while i + 4 <= hi {
        // SAFETY: the loop guard keeps `i + 4 <= hi <= head.len()`.
        let w = unsafe { head.get_unchecked(i..) };
        let (c1, c2, c3, c4) = gear4(&GEAR_TAB, w, h);
        h = c4;
        if c1 & TRIGGER_MASK == 0 && twin_at(head, table, mask, i) {
            count += 1;
            if count >= TWIN_ACCEPT {
                *twins = count;
                return true;
            }
        }
        if c2 & TRIGGER_MASK == 0 && twin_at(head, table, mask, i + 1) {
            count += 1;
            if count >= TWIN_ACCEPT {
                *twins = count;
                return true;
            }
        }
        if c3 & TRIGGER_MASK == 0 && twin_at(head, table, mask, i + 2) {
            count += 1;
            if count >= TWIN_ACCEPT {
                *twins = count;
                return true;
            }
        }
        if c4 & TRIGGER_MASK == 0 && twin_at(head, table, mask, i + 3) {
            count += 1;
            if count >= TWIN_ACCEPT {
                *twins = count;
                return true;
            }
        }
        i += 4;
    }
    *twins = count;
    false
}

/// Head sample bytes the body probe reads.
pub(crate) const BODY_PROBE_SPAN: usize = 16 << 20;
/// The dense tree domain's reach; twins at or below it stay with the
/// 4 MiB class.
const BODY_DENSE_REACH: usize = 1 << 22;
/// Smallest frame with a body byte beyond the dense reach.
pub(crate) const BODY_PROBE_MIN_FRAME: usize = BODY_DENSE_REACH + WIN + 1;
/// The far tree domain's reach; the band above it is served by neither
/// the dense nor the body probe.
const BODY_FAR_REACH: usize = 1 << 23;
/// Structured-spot sample geometry: 128 spots of 128 bytes across the
/// probe span (~0.1 percent of the span).
const BODY_SPOTS: usize = 128;
const BODY_SPOT_LEN: usize = 128;
/// A spot whose distinct byte count stays below this bar has a
/// compressible alphabet: uniform random 128-byte spots read 90 to 111,
/// prose and tiled text 30 to 47, binary files under 72.
const BODY_STRUCTURED_DISTINCT: u32 = 75;
/// The far-share bar's denominator: `far * 128 >= anchors`.
const BODY_FAR_SHARE_DEN: usize = 128;
/// The far-class promotion bars: at least 1/128 of sampled anchors in the
/// band, and at least this many absolute anchors.
const BODY_FAR_MIN: usize = 16;
/// Near-periodic exit: after this much of the probe span, a near-repeat
/// share above 1/4 with no far twin reads the tiled class and stops.
const BODY_NEAR_EXIT: usize = 4 << 20;
const BODY_NEAR_DEN: usize = 4;

/// A body probe reading (diagnostics: the class decision reads
/// [`BodyFar::promotes`]).
#[derive(Clone, Copy, Default)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct BodyFar {
    pub(crate) structured: usize,
    pub(crate) anchors: usize,
    pub(crate) near: usize,
    pub(crate) far: usize,
    pub(crate) aborted: bool,
    pub(crate) lane: Option<u8>,
}

impl BodyFar {
    /// Whether the reading promotes a sparse wide head to `Far`.
    pub(crate) fn promotes(&self) -> bool {
        self.lane.is_some()
            && !self.aborted
            && self.far >= BODY_FAR_MIN
            && self.far * BODY_FAR_SHARE_DEN >= self.anchors
    }
}

#[inline(always)]
fn lane_byte(b: u8) -> u8 {
    (b ^ (b >> 4)) & 15
}

/// Exact per-byte zero flag for the lane bytes (values below 0x80, so
/// the `+0x7f` per byte cannot carry across): 0x80 on zero bytes.
#[inline(always)]
fn lane_zero_mask(v: u64) -> u64 {
    let t = (v & 0x7f7f_7f7f_7f7f_7f7f).wrapping_add(0x7f7f_7f7f_7f7f_7f7f);
    !(t | v) & 0x8080_8080_8080_8080
}

/// The folded-lane lane value selected from the structured spots, plus
/// the structured-spot count (0 means every spot looked max-entropy).
fn pick_body_lane(span: &[u8]) -> (Option<u8>, usize) {
    let n = span.len();
    let mut counts = [0u64; 16];
    let mut total = 0u64;
    let mut structured = 0usize;
    for k in 0..BODY_SPOTS {
        let at = (((n.saturating_sub(BODY_SPOT_LEN)) as u128 * k as u128)
            / (BODY_SPOTS - 1) as u128) as usize;
        let spot = &span[at..(at + BODY_SPOT_LEN).min(n)];
        let mut bitmap = [0u64; 4];
        for &b in spot {
            bitmap[(b >> 6) as usize] |= 1u64 << (b & 63);
        }
        let distinct: u32 = bitmap.iter().map(|w| w.count_ones()).sum();
        if distinct < BODY_STRUCTURED_DISTINCT {
            structured += 1;
            for &b in spot {
                counts[lane_byte(b) as usize] += 1;
                total += 1;
            }
        }
    }
    if structured == 0 {
        return (None, 0);
    }
    let mut best = 0usize;
    let mut besterr = u64::MAX;
    for (v, &c) in counts.iter().enumerate() {
        let err = (c * 16).abs_diff(total);
        if err < besterr {
            besterr = err;
            best = v;
        }
    }
    (Some(best as u8), structured)
}

/// Latest-position fingerprint table for the body probe: each entry packs
/// `(fp << 32) | pos`, zero marks an empty slot (fingerprint 0 never
/// inserts). Capped so a pathological anchor explosion aborts the probe
/// instead of growing without bound.
struct BodyTwinTable {
    slots: usize,
    entries: Vec<u64>,
}

impl BodyTwinTable {
    fn new(span_len: usize) -> Self {
        let est = (span_len / 256).max(64);
        let slots = est.next_power_of_two().min(1 << 18);
        Self {
            slots,
            entries: vec![0u64; slots],
        }
    }

    #[inline(always)]
    fn insert(&mut self, fp: u32, pos: u32) -> u8 {
        if fp == 0 {
            return 0;
        }
        let mask = self.slots - 1;
        let packed = (fp as u64) << 32 | pos as u64;
        let mut slot = fp as usize & mask;
        loop {
            let e = self.entries[slot];
            let efp = (e >> 32) as u32;
            if efp == fp {
                let dist = pos.wrapping_sub(e as u32);
                self.entries[slot] = packed;
                return if (dist as usize) <= BODY_DENSE_REACH {
                    1
                } else if (dist as usize) <= BODY_FAR_REACH {
                    2
                } else {
                    0
                };
            }
            if e == 0 {
                self.entries[slot] = packed;
                return 0;
            }
            slot = (slot + 1) & mask;
        }
    }
}

#[inline(always)]
fn body_fp(win: &[u8]) -> u32 {
    let fp = window_fp(win);
    (fp ^ (fp >> 32)) as u32
}

/// Portable body scan: SWAR triple-lane matching over 6-byte strides.
#[allow(clippy::many_single_char_names)]
fn scan_body_portable(span: &[u8], lane: u8) -> (usize, usize, usize, bool) {
    let mut tab = BodyTwinTable::new(span.len());
    let (mut anchors, mut near, mut far) = (0usize, 0usize, 0usize);
    let end = span.len();
    let vp = (lane as u64) * 0x0101_0101_0101_0101;
    let mut next_check = BODY_NEAR_EXIT;
    let mut i = 0usize;
    while i + 8 + WIN <= end {
        let w = u64::from_le_bytes(span[i..i + 8].try_into().unwrap());
        let lanes = (w ^ (w >> 4)) & 0x0f0f_0f0f_0f0f_0f0f;
        let z = lane_zero_mask(lanes ^ vp);
        let mut tri = z & (z >> 8) & (z >> 16) & 0x0000_ffff_ffff_ffff;
        while tri != 0 {
            let j = (tri.trailing_zeros() >> 3) as usize;
            tri &= tri - 1;
            let p = i + j;
            anchors += 1;
            match tab.insert(body_fp(&span[p..p + WIN]), p as u32) {
                1 => near += 1,
                2 => far += 1,
                _ => {},
            }
            if anchors > tab.slots / 2 {
                return (anchors, near, far, true);
            }
        }
        if i >= next_check {
            if far == 0 && anchors >= 64 && near * BODY_NEAR_DEN >= anchors {
                return (anchors, near, far, false);
            }
            next_check += 1 << 20;
        }
        i += 6;
    }
    while i + WIN <= end {
        let b = &span[i..];
        if lane_byte(b[0]) == lane && lane_byte(b[1]) == lane && lane_byte(b[2]) == lane {
            anchors += 1;
            match tab.insert(body_fp(&b[..WIN]), i as u32) {
                1 => near += 1,
                2 => far += 1,
                _ => {},
            }
            if anchors > tab.slots / 2 {
                return (anchors, near, far, true);
            }
        }
        i += 1;
    }
    (anchors, near, far, false)
}

/// AVX-512BW body scan: one 64-byte lane compare per step, 62-byte
/// stride so every triple start is covered exactly once.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f,avx512bw")]
#[allow(clippy::many_single_char_names)]
unsafe fn scan_body_avx512(span: &[u8], lane: u8) -> (usize, usize, usize, bool) {
    // SAFETY: the runtime dispatch checked avx512f and avx512bw; every
    // load and compare stays inside the slice bounds.
    unsafe {
        use core::arch::x86_64::*;
        let mut tab = BodyTwinTable::new(span.len());
        let (mut anchors, mut near, mut far) = (0usize, 0usize, 0usize);
        let end = span.len();
        let vv = _mm512_set1_epi8(lane as i8);
        let m0f = _mm512_set1_epi8(0x0f);
        let mut next_check = BODY_NEAR_EXIT;
        let mut i = 0usize;
        while i + 64 + 62 <= end {
            let w = _mm512_loadu_si512(span.as_ptr().add(i).cast());
            let hi = _mm512_and_si512(_mm512_srli_epi16(w, 4), m0f);
            let lo = _mm512_and_si512(w, m0f);
            let lanes = _mm512_xor_si512(lo, hi);
            let eq = _mm512_cmpeq_epi8_mask(lanes, vv);
            let mut tri = eq & (eq >> 1) & (eq >> 2);
            tri &= (1u64 << 62) - 1;
            while tri != 0 {
                let j = tri.trailing_zeros() as usize;
                tri &= tri - 1;
                let p = i + j;
                anchors += 1;
                match tab.insert(body_fp(&span[p..p + WIN]), p as u32) {
                    1 => near += 1,
                    2 => far += 1,
                    _ => {},
                }
                if anchors > tab.slots / 2 {
                    return (anchors, near, far, true);
                }
            }
            if i >= next_check {
                if far == 0 && anchors >= 64 && near * BODY_NEAR_DEN >= anchors {
                    return (anchors, near, far, false);
                }
                next_check += 1 << 20;
            }
            i += 62;
        }
        while i + WIN <= end {
            let b = &span[i..];
            if lane_byte(b[0]) == lane
                && b.len() > 2
                && lane_byte(b[1]) == lane
                && lane_byte(b[2]) == lane
            {
                anchors += 1;
                match tab.insert(body_fp(&b[..WIN]), i as u32) {
                    1 => near += 1,
                    2 => far += 1,
                    _ => {},
                }
                if anchors > tab.slots / 2 {
                    return (anchors, near, far, true);
                }
            }
            i += 1;
        }
        (anchors, near, far, false)
    }
}

/// Dispatch the body scan to the AVX-512 twin when admitted and present.
fn scan_body(span: &[u8], lane: u8) -> (usize, usize, usize, bool) {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        use crate::common::simd::{self, SimdTier};
        if simd::allows(SimdTier::Avx512)
            && std::is_x86_feature_detected!("avx512f")
            && std::is_x86_feature_detected!("avx512bw")
        {
            // SAFETY: both required features were just detected.
            return unsafe { scan_body_avx512(span, lane) };
        }
    }
    scan_body_portable(span, lane)
}

#[cfg(all(test, feature = "std"))]
std::thread_local! {
    static BODY_PROBES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Reset this thread's body-probe call count (tests).
#[cfg(all(test, feature = "std"))]
pub(crate) fn reset_body_probe_count() {
    BODY_PROBES.with(|c| c.set(0));
}

/// Body-probe calls on this thread (tests).
#[cfg(all(test, feature = "std"))]
pub(crate) fn body_probe_count() -> usize {
    BODY_PROBES.with(core::cell::Cell::get)
}

/// The sparse-head body fixture: 128 KiB of wide-alphabet sparse bytes
/// followed by a structured body whose copied 2 MiB region sits 6 MiB
/// plus an arbitrary misaligning offset later (tests).
#[cfg(test)]
pub(crate) fn sparse_head_body_fixture(copy: bool) -> Vec<u8> {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789 .,;:-_=/";
    let len = 12usize << 20;
    let head_len = 128 << 10;
    let mut s = 0x1234_5678_9abc_def0u64;
    let mut frame = Vec::with_capacity(len);
    for _ in 0..len {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        frame.push(ALPHABET[((s >> 32) as usize) % ALPHABET.len()]);
    }
    let mut s = 0x0fed_cba9_8765_4321u64;
    for b in &mut frame[..head_len] {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        *b = (s >> 32) as u8;
    }
    if copy {
        let src = 1usize << 20;
        let dup = 2usize << 20;
        let dst = src + (6usize << 20) + 1234;
        let region = frame[src..src + dup].to_vec();
        frame[dst..dst + dup].copy_from_slice(&region);
    }
    frame
}

/// Bounded body sample for the Best rows' frame domain: the frame's
/// first [`BODY_PROBE_SPAN`] bytes scanned for 64-byte-window twins whose
/// nearest earlier sampled copy sits in the band beyond `Dense`'s reach
/// (4, 8] MiB. Such a frame's head can be sparse while its body carries
/// multi-megabyte duplicated regions, which the 128 KiB head statistic
/// cannot see.
///
/// The scan is contiguous so every twin pair's nearer copies sit inside
/// the sampled span and the nearest-earlier-distance reading stays exact
/// on periodic content. Only content-defined anchors are fingerprinted:
/// three consecutive bytes whose folded low nibble equals the selected
/// lane. The lane is chosen from structured spots (low-alphabet), so a
/// uniform random frame reads no structured spots and skips the scan.
///
/// Cost: a 16 KiB structured-spot sample plus a vectorised byte scan of
/// at most 16 MiB; a periodic near-repeat frame exits once near copies
/// dominate, a sparse frame pays the whole span.
pub(crate) fn body_far_reading(frame: &[u8]) -> BodyFar {
    #[cfg(all(test, feature = "std"))]
    BODY_PROBES.with(|c| c.set(c.get() + 1));
    let span_len = frame.len().min(BODY_PROBE_SPAN);
    if span_len <= BODY_DENSE_REACH + WIN {
        return BodyFar::default();
    }
    let span = &frame[..span_len];
    let (lane, structured) = pick_body_lane(span);
    let Some(lane) = lane else {
        return BodyFar {
            structured,
            ..BodyFar::default()
        };
    };
    let (anchors, near, far, aborted) = scan_body(span, lane);
    BodyFar {
        structured,
        anchors,
        near,
        far,
        aborted,
        lane: Some(lane),
    }
}

/// Whether the frame carries enough beyond-Dense repeat mass to promote a
/// sparse wide head to `Far` (see [`body_far_reading`]).
pub(crate) fn body_far_repeat(frame: &[u8]) -> bool {
    body_far_reading(frame).promotes()
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    /// The bar cap fires without walking the rest: a wide-alphabet head
    /// reports `LDM_SYMS_MIN` however long it is.
    #[test]
    fn wide_head_caps_at_the_bar() {
        let mut head = vec![0u8; 64 * 1024];
        for (i, b) in head.iter_mut().enumerate() {
            *b = mix64(i as u64) as u8;
        }
        assert_eq!(strided_distinct(&head), LDM_SYMS_MIN);
    }

    /// A single-symbol-dominated opening rejects in the first stage
    /// without reading the rest — the zeros-class head the 09-27 pass
    /// measured paying the whole walk.
    #[test]
    fn rle_head_rejects_in_stage_one() {
        assert_eq!(strided_distinct(&vec![0u8; 64 * 1024]), 0);
    }

    /// The documented miss-class: an RLE opening whose head turns
    /// wide-alphabet past the first stage still rejects — a missed
    /// arming, never a broken one.
    #[test]
    fn rle_opening_then_wide_rejects() {
        let mut head = vec![7u8; STAGE1_BYTES];
        head.extend((0u16..256).map(|v| v as u8).cycle().take(2048));
        assert_eq!(strided_distinct(&head), 0);
    }

    /// Below the stage boundary the scan covers the whole head and
    /// reports the plain strided count (i*31%256 at stride 8: eight
    /// distinct samples).
    #[test]
    fn short_head_counts_every_sample() {
        let mut head = [0u8; 64];
        for (i, b) in head.iter_mut().enumerate() {
            *b = (i * 31 % 256) as u8;
        }
        assert_eq!(strided_distinct(&head), 8);
    }

    /// Two windows sharing their first 15 bytes but differing past them
    /// fingerprint apart. The overlapping-lane fold this replaced keyed
    /// on exactly those 15 bytes, so skeleton-sharing records collided
    /// as twins; the tile fold pins twin equality to the whole window.
    #[test]
    fn skeleton_sharing_windows_fingerprint_apart() {
        let mut a = [0u8; WIN];
        let mut b = [0u8; WIN];
        for i in 0..15 {
            a[i] = mix64(i as u64) as u8;
            b[i] = a[i];
        }
        for i in 15..WIN {
            a[i] = mix64(0x100 + i as u64) as u8;
            b[i] = mix64(0x200 + i as u64) as u8;
        }
        assert_ne!(window_fp(&a), window_fp(&b));
    }

    /// Identical windows fingerprint equal: the twin pass compares
    /// fingerprints alone, never bytes.
    #[test]
    fn identical_windows_fingerprint_equal() {
        let mut a = [0u8; WIN];
        for (i, b) in a.iter_mut().enumerate() {
            *b = mix64(i as u64 ^ 0xa5) as u8;
        }
        let b = a;
        assert_eq!(window_fp(&a), window_fp(&b));
    }

    /// The density reads past the alphabet bar: a narrow-alphabet head
    /// whose 64-byte windows repeat (the tiled `text` class's shape) still
    /// clears it where [`screen`] rejects before the sampling pass, and a
    /// wide twinless head never does.
    #[test]
    fn twin_density_reads_past_the_alphabet_bar() {
        // A narrow-alphabet block repeated every 256 KiB: the second copy
        // twins inside the twinless-opening reject span.
        let block: Vec<u8> = (0..256 * 1024)
            .map(|i| (mix64(i as u64 ^ 0x9e) % 100) as u8)
            .collect();
        let narrow_tiled: Vec<u8> = block.iter().copied().cycle().take(4 << 20).collect();
        assert_eq!(screen(&narrow_tiled), FarHead::Sparse);
        assert!(far_twin_density(&narrow_tiled));
        let mut state = 0x0123_4567_89ab_cdefu64;
        let wide: Vec<u8> = (0..SCREEN_SPAN)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 32) as u8
            })
            .collect();
        assert!(!far_twin_density(&wide));
    }

    /// The bar's classes on the sample's span: a twinless head rejects at
    /// [`REJECT_SPAN`], a head carrying the prose class's twin mass (48
    /// 1 KiB pairs, the textreal cell's scale) rejects, a duplicated block
    /// inside the near span rejects (the jsonreal class, whose bar fills at
    /// 0.52 MiB), and a head that keeps the opening open and then fills
    /// the bar past the span arms (the dll class, whose bar fills at
    /// 3.86 MiB).
    #[test]
    fn twin_accept_bar_separates_prose_from_duplicated_blocks() {
        let base: Vec<u8> = (0..SCREEN_SPAN)
            .map(|i| mix64(i as u64 ^ 0x51) as u8)
            .collect();
        let mut prose = base.clone();
        for k in 0..48 {
            let a = (128 << 10) + k * (8 << 10);
            prose.copy_within(a..a + 1024, a + (32 << 10));
        }
        assert_eq!(screen(&base), FarHead::Sparse);
        assert_eq!(screen(&prose), FarHead::Sparse);
        let mut near = base.clone();
        near.copy_within(..512 << 10, 512 << 10);
        assert_eq!(screen(&near), FarHead::Sparse);
        let mut far = base.clone();
        far.copy_within(..64 << 10, 512 << 10);
        far.copy_within(
            1280 << 10..(1280 << 10) + (512 << 10),
            (1280 << 10) + (512 << 10),
        );
        assert_eq!(screen(&far), FarHead::FarRepeats);
    }

    /// A pair whose copies straddle the walk chunks is counted once the
    /// second copy is walked, and the walk's opening reject keeps a
    /// far-class source with a sparse opening (the dll32 shape, whose bar
    /// is reached by its tail chunks).
    #[test]
    fn twin_walk_counts_pairs_across_the_walk_chunks() {
        let base: Vec<u8> = (0..SCREEN_SPAN)
            .map(|i| mix64(i as u64 ^ 0x2f) as u8)
            .collect();
        let mut far = base.clone();
        for k in 0..40 {
            let a = (128 << 10) + k * (8 << 10);
            far.copy_within(a..a + 1024, a + (32 << 10));
        }
        far.copy_within(2 << 20..(2 << 20) + (512 << 10), 3 << 20);
        assert_eq!(screen(&far), FarHead::FarRepeats);
    }
}

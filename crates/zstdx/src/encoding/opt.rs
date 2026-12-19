//! Optimal-price parser: a port of libzstd's btopt / btultra strategies
//! (`zstd_opt.c`). Matches come from a lazily-filled binary search tree over
//! suffixes (one `smaller`/`larger` child pair per position); every probed
//! position runs a forward DP over stretches ("a match followed by N
//! literals") priced with adaptive fractional-bit statistics, and the cheapest
//! path is emitted as sequences.
//!
//! The price state (symbol frequencies) persists across blocks: the first
//! block seeds from its own literal histogram plus libzstd's baseline
//! sequence-stat tables, later blocks downscale the accumulated statistics,
//! and every emitted sequence increments them (`ZSTD_rescaleFreqs` /
//! `ZSTD_updateStats`). `Ultra` additionally re-parses once purely to seed
//! the statistics (`ZSTD_initStats_ultra`): the first block at a frame start,
//! or the strip tail preceding a multithreaded job.

use alloc::vec::Vec;

// Window reads and the C-form hashes: match_generator/hash.rs is the
// canonical home; re-exported so dubt/btlazy's `opt::` imports hold.
pub(in crate::encoding) use super::match_generator::{hash3_at, hash4_at, hash5_at, hit3, read4};
use super::{
    SeqWord,
    ldm::LdmSeq,
    match_generator::{HASH_READ, push_seq_packed},
    seq_codes::{LL_META, ML_META, encode_literal_length, encode_match_len},
    util::first_diff_byte,
};
mod priceset;

/// Prices are fixed-point with 1/256-bit resolution (BITCOST_ACCURACY = 8).
const BITCOST_MULTIPLIER: u32 = 256;
const MAX_PRICE: u32 = 1 << 30;
/// DP window; matches reaching beyond this trigger immediate encoding.
pub(crate) const OPT_NUM: usize = 1 << 12;
pub(crate) const OPT_SIZE: usize = OPT_NUM + 3;
/// Per-length ML price mirror size (see [`OptState::ml_len_price`]). The
/// DP's mlen scans price lengths up to `sufficient_len` (the jump branches
/// take anything longer), and the ladder's widest row sets 999.
const ML_LEN_PRICES: usize = 1 << 10;
/// Literal frequency scaling factor so stats adapt within a block.
const LITFREQ_ADD: u32 = 2;
/// Blocks at or below this size price symbols from the predefined tables.
const PREDEF_THRESHOLD: usize = 8;
/// Job-boundary seeding span (one block): the strip tail parsed as a
/// self-contained frame to seed the statistics. Longer spans measured
/// neutral-to-worse (basin noise), and one block is the frame-start
/// pass's own depth (it seeds the first block itself); the block-tiled
/// shapes make the seed expensive (a 256 KiB isolated span sits below
/// text's tile period, so its parse runs literal-dense — half the span,
/// half the seed cost).
const SEED_SPAN: u64 = crate::common::MAX_BLOCK_SIZE as u64;

/// Emitted matches longer than this advance the fill cursor to the last
/// eight bytes of the match, skipping its interior fill. The tree descent
/// already applies that cursor to improving candidates it finds; emitted
/// sequences whose offset exceeds the match length, repcode hits and the
/// hash3 early return leave the cursor behind, so the next fill re-indexes
/// the whole interior. Long matches dominate the fill on tiled and
/// repeated content while their interior positions rarely win as
/// candidates; the threshold is priced in `docs/src/dev/perf/matchers.md`.
const LONG_MATCH_EMIT_SKIP: usize = 64;

/// Fill-side tree compares per inserted position on the opt tier row
/// (level 17): the search keeps the full 32, the fill spends 20 to fund
/// the deeper threading of parser-skipped positions.
const OPT17_FILL_BUDGET: usize = 20;

/// Density floor for the far-window admission, the widened adoption's
/// span below the strip's own fill bound (see [`Finder::strip_base`]): a
/// far twin region runs multi-KiB, so one admitted position per stride
/// still indexes every bucket the region hits, while the insert descents
/// the span pays are latency-bound per insert whatever the compare form.
const FAR_ADMIT_STRIDE: usize = 256;

/// Stride of the head-slot-only fill over the adopted strip's reach band
/// below the dense tree-fill bound: one table write per eight positions,
/// no insert descents (see [`Finder::fill_reach_heads`]).
const REACH_HEAD_STRIDE: usize = 8;

/// A tree-table entry: a position in its stored form
/// `(position + origin + POS_BIAS) mod 2^32`. Packing, resolving and the
/// never-valid [`EMPTY`] live on the type, so a raw u32 cannot stand in
/// for an entry and an entry cannot be mistaken for a position or a ring
/// index. The ring is keyed by the ABSOLUTE position's low bits (see
/// [`Finder::ring_base`]), which the stored form does not share once the
/// origin advances.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PackedPos(u32);

impl PackedPos {
    /// Wrap a raw slot value read out of the head or ring tables.
    #[inline(always)]
    fn from_slot(v: u32) -> Self {
        Self(v)
    }

    /// The stored form, for slot writes.
    #[inline(always)]
    fn slot(self) -> u32 {
        self.0
    }
}

/// The never-valid table entry (also written to terminate tree links).
const EMPTY: PackedPos = PackedPos(0);
/// Storage bias: keeps position 0's entry nonzero — the tagged form
/// resolved position 0 as a candidate, so the bias preserves that — and
/// cancels in the distance math at read time.
const POS_BIAS: u32 = 1;
/// The tables are a random-access window-sized working set (48 MiB at
/// Opt, 80 at Ultra), where entry width dominates cache/TLB latency; the
/// entries are u32 like the rest of the matcher: `(position + origin +
/// POS_BIAS) mod 2^32`, with the origin advancing past every position the
/// state has ever written at each invalidation point (`Matcher::reset`
/// per frame/job, ultra's pass-1 at frame starts) — the u64 form's
/// 16-bit epoch replaced by monotone coordinates, so invalidation stays
/// O(1) with no clears. A stale entry from an earlier origin rebuilds as
/// `cand = q - advance < 0` (the advance exceeds every written position)
/// and dies on the range check; only after 4 GiB of cumulative positions
/// on one pooled state can the wrapped advance resurface an old entry as
/// an in-window phantom that the byte verify then arbitrates — the same
/// accepted class the u32 chain tables carry. Live entries rebuild
/// exactly: the true distance is far below 2^32.
///
/// Whole-bit weight: `highbit32(stat+1)` scaled (libzstd's `ZSTD_bitWeight`).
#[inline(always)]
fn bit_weight(stat: u32) -> u32 {
    (stat + 1).ilog2() * BITCOST_MULTIPLIER
}

/// Fractional-bit weight: log2 approximated by linear interpolation
/// (`ZSTD_fracWeight`).
#[inline(always)]
fn frac_weight(raw: u32) -> u32 {
    let stat = raw + 1;
    let hb = stat.ilog2();
    debug_assert!(hb < 23, "weight shift overflow");
    (hb * BITCOST_MULTIPLIER) + ((stat << 8) >> hb)
}

/// `ZSTD_newRep`: repcode history after one sequence with wire offset
/// `off_base` and `ll0` literal-length-zero flag. A real offset rotates
/// the cache with the used distance at the front; a repcode re-indexes by
/// `off_base - 1 + ll0` — index 0 re-uses rep0 and keeps the cache, 1
/// pulls rep1 to the front, 2 rotates rep2 in, and 3 re-uses rep0 - 1
/// (the parser only proposes that one once the distance verifies as
/// nonzero; the saturate keeps the decoder-grade total order).
#[inline]
fn new_rep(rep: &[u32; 3], off_base: u32, ll0: bool) -> [u32; 3] {
    let [s0, s1, s2] = *rep;
    if off_base > 3 {
        return [off_base - 3, s0, s1];
    }
    match off_base - 1 + ll0 as u32 {
        0 => [s0, s1, s2],
        1 => [s1, s0, s2],
        2 => [s2, s0, s1],
        _ => [s0.saturating_sub(1), s0, s1],
    }
}

/// One candidate match: wire offset (repcodes 1..=3, literal offset + 3) and
/// length (`ZSTD_match_t`).
#[derive(Clone, Copy)]
pub(crate) struct Match {
    pub(crate) off: u32,
    pub(crate) len: u32,
}

/// Cursor over this block's long-distance candidates ([`super::ldm`]), the
/// port of libzstd's `ZSTD_optLdm_t`: one active candidate span at a time.
/// A collection position inside the span is offered the remaining length —
/// generation verified the span against the offset-shifted source, and
/// contiguity carries that agreement to any interior position. Collection
/// positions ascend monotonically across the block (series start at the end
/// of the previous series' path), so one cursor serves both call sites of
/// [`Finder::get_all_matches`].
struct LdmCursor<'a> {
    seqs: &'a [LdmSeq],
    next: usize,
    /// (offset, span end) of the candidate the parse may currently be
    /// inside; `None` between spans.
    active: Option<(u32, u64)>,
}

impl<'a> LdmCursor<'a> {
    fn new(seqs: &'a [LdmSeq]) -> Self {
        LdmCursor {
            seqs,
            next: 0,
            active: None,
        }
    }

    /// Advance to `pos` and, when an active span covers it, append the
    /// remaining length as a candidate (`ZSTD_optLdm_maybeAddMatch`: kept
    /// only when strictly longer than the longest collected match, keeping
    /// the matches array strictly increasing). Returns whether an appended
    /// candidate out-lengthed the tree's own best — the quiet latch's "won"
    /// signal, the chain-side `ldm_won` semantics (an injection-time flag,
    /// not an emission flag).
    #[inline]
    fn add(&mut self, matches: &mut [Match], nb: &mut usize, pos: u64, min_match: u32) -> bool {
        let seqs = self.seqs;
        if seqs.is_empty() {
            return false;
        }
        if self.active.is_some_and(|(_, end)| pos >= end) {
            self.active = None;
        }
        while self.active.is_none() && self.next < seqs.len() {
            let s = seqs[self.next];
            if s.split > pos {
                break;
            }
            self.next += 1;
            let end = s.split + s.len as u64;
            if pos < end {
                self.active = Some((s.offset.get(), end));
            }
        }
        let Some(&(off, end)) = self.active.as_ref() else {
            return false;
        };
        let len = (end - pos) as u32;
        if len < min_match || *nb >= OPT_NUM {
            return false;
        }
        if *nb != 0 && len <= matches[*nb - 1].len {
            return false;
        }
        matches[*nb] = Match { off: off + 3, len };
        *nb += 1;
        true
    }
}

/// One DP entry: the stretch ending at this relative position — `mlen` bytes
/// of match (off) followed by `litlen` literals, with the repcode history
/// at this position (`ZSTD_optimal_t`). The running price lives in a
/// parallel SoA array (`OptScratch::prices`): the mlen scans touch one
/// price per variant length, and a lane run over consecutive lengths reads
/// consecutive prices as one stream.
#[derive(Clone, Copy)]
struct Optimal {
    off: u32,
    mlen: u32,
    litlen: u32,
    rep: [u32; 3],
}

impl Default for Optimal {
    fn default() -> Self {
        Self {
            off: 0,
            mlen: 0,
            litlen: 0,
            rep: [1, 4, 8],
        }
    }
}

/// Per-strategy knobs (libzstd clevels 16-19 as the reference points).
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct OptKnobs {
    /// Tree compares per search (`searchLog`).
    pub search_log: u32,
    /// Matches longer than this are encoded immediately (`targetLength`).
    pub sufficient_len: u32,
    /// Shortest match the parser records; also the repcode check width
    /// (libzstd's parser `minMatch`, 3 or 4).
    pub min_match: u32,
    /// Main hash width in bytes (libzstd's `mls` template, 3-5; independent
    /// of `min_match` — libzstd hashes 5 bytes at level 16 while the parser
    /// still accepts 4-byte matches).
    pub mls: u32,
    /// Tree ring size as a power of two in positions (2 slots each).
    pub bt_log: u32,
    /// Fill-side tree compares per inserted position (2^log); the search
    /// keeps the full `search_log`. Only the optimal parser fills through
    /// this tree today (the btlazy2 rows run the DUBT finder, whose fill
    /// is O(1) by construction).
    pub insert_log: u32,
    /// Single-probe 3-byte table; 0 disables (only Ultra uses one).
    pub hash3_log: u32,
    /// btultra family: fractional prices, match+1-literal recheck, 2-pass
    /// first-block statistics seeding.
    pub ultra: bool,
    /// The btlazy2 rows' store gate: a literal-offset tree candidate must
    /// clear [`crate::encoding::match_generator::pays_for_offset_lit`]
    /// (displaced literals priced at the fed-back code lengths) before it
    /// may displace literals — the chain family's store gate, which the
    /// btlazy port lacked: its longest-match acceptance flooded json-class
    /// frames with five-byte matches megabytes back, each paying its full
    /// offset in add bits. `false` keeps the port's libzstd-parity
    /// acceptance (the row-9 DUBT head, the small-src swap rows and the
    /// optimal parser, which prices candidates in its own DP).
    pub pays_gate: bool,
}

/// Price statistics persisting across blocks; a zero `lit_length_sum` means
/// "first block" and re-seeds (`ZSTD_rescaleFreqs`).
///
/// The price-table mirrors below hold the per-symbol weight folded with
/// each code's fixed surcharge (`LL_META`/`ML_META` bits, the match
/// surcharge, the non-ultra offset handicap), so a price lookup is one
/// masked read plus the base price. Each table is a power of two long and
/// every index function stays below it, so the mask drops the bounds
/// check. The mirrors are pure functions of the frequencies at one
/// `ULTRA` instantiation: every path that writes a frequency rewrites its
/// mirror entry, and every `rescale_freqs` rebuilds all of them (a pooled
/// state that switches `ULTRA` re-seeds on its first block, which runs
/// the first-block branch and the rebuild). Entries above the widest code
/// are never read.
#[derive(Clone, PartialEq)]
pub(crate) struct OptState {
    lit_freq: [u32; 256],
    lit_length_freq: [u32; 36],
    match_length_freq: [u32; 53],
    /// Indexed by `highbit32(off_base)`.
    off_code_freq: [u32; 32],
    /// `WEIGHT(lit_freq[b])`; the price clamp stays at lookup because the
    /// base price moves per series.
    lit_weight: [u32; 256],
    /// `LL_META[code].1 * BITCOST_MULTIPLIER - WEIGHT(ll_freq[code])`,
    /// indexed by literal-length code.
    ll_price: [u32; 64],
    /// `ML_META[code].1 * BITCOST_MULTIPLIER - WEIGHT(ml_freq[code])`
    /// plus the `BITCOST_MULTIPLIER / 5` match surcharge, indexed by
    /// match-length code.
    ml_price: [u32; 128],
    /// `match_price_len_term` over lengths — the per-length form of
    /// `ml_price`, dense so the DP's mlen lanes read one cell each (and a
    /// lane run over consecutive lengths loads one contiguous stretch)
    /// instead of re-running the ML code conversion per lane. Maintained
    /// at every point that writes `ml_price` by projecting the touched
    /// code's length band; under predef the band holds the predef form
    /// (`weight(len - 3)`) instead.
    ml_len_price: [u32; ML_LEN_PRICES],
    /// `code * BITCOST_MULTIPLIER - WEIGHT(off_freq[code])` plus the
    /// non-ultra long-offset handicap, indexed by `highbit32(off_base)`.
    off_price: [u32; 32],
    lit_sum: u32,
    lit_length_sum: u32,
    match_length_sum: u32,
    off_code_sum: u32,
    lit_base_price: u32,
    lit_length_base_price: u32,
    match_length_base_price: u32,
    off_code_base_price: u32,
    /// Price from the predefined distributions (tiny blocks).
    predef: bool,
}

/// Per-block DP scratch, reused across blocks; ~130 KiB, so allocated only
/// when an opt strategy is actually selected.
pub(crate) struct OptScratch {
    /// The DP's running prices, one cell per `opt` entry (the SoA half of
    /// [`Optimal`]); `MAX_PRICE` where the entry form carried it.
    prices: Vec<u32>,
    opt: Vec<Optimal>,
    matches: Vec<Match>,
}

impl OptScratch {
    pub(crate) fn new() -> Self {
        Self {
            prices: alloc::vec![MAX_PRICE; OPT_SIZE],
            opt: alloc::vec![Optimal::default(); OPT_SIZE],
            matches: alloc::vec![Match { off: 1, len: 0 }; OPT_SIZE],
        }
    }
}

/// libzstd's baseline first-block statistics (no dictionary in play here).
const BASE_LL_FREQS: [u32; 36] = [
    4, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1,
];
const BASE_OFF_FREQS: [u32; 32] = [
    6, 2, 1, 1, 2, 3, 4, 4, 4, 3, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
];

fn downscale_stats(table: &mut [u32], shift: u32, base1: bool) -> u32 {
    let mut sum = 0;
    for stat in table.iter_mut() {
        let base = if base1 {
            1
        } else {
            (*stat > 0) as u32
        };
        *stat = base + (*stat >> shift);
        sum += *stat;
    }
    sum
}

fn scale_stats(table: &mut [u32], target_log: u32) -> u32 {
    let prev: u32 = table.iter().sum();
    let factor = prev >> target_log;
    if factor <= 1 {
        return prev;
    }
    downscale_stats(table, factor.ilog2(), true)
}

#[inline(always)]
fn weight<const ULTRA: bool>(stat: u32) -> u32 {
    if ULTRA {
        frac_weight(stat)
    } else {
        bit_weight(stat)
    }
}

/// `WEIGHT` for a whole table through the f32 bit pattern: for
/// `stat + 1 < 2^24` the conversion is exact, the exponent field reads
/// `highbit32(stat + 1) + 127` and the top mantissa bits carry the
/// fraction, so `bits >> 23` and `bits >> 15` give the whole-bit and
/// fractional weights up to a constant. The loop has no integer log, so
/// it vectorizes. A table holding any statistic of `2^24` or above is
/// redone with the integer form, which wraps exactly like the scalar
/// path does there.
fn weights_bulk<const ULTRA: bool>(stats: &[u32], out: &mut [u32]) {
    let len = stats.len().min(out.len());
    let (stats, out) = (&stats[..len], &mut out[..len]);
    let mut seen = 0u32;
    let bits = |stat: u32| (stat.wrapping_add(1) as f32).to_bits();
    if ULTRA {
        for (weight_out, &stat) in out.iter_mut().zip(stats) {
            seen |= stat.wrapping_add(1);
            *weight_out = (bits(stat) >> 15).wrapping_sub(126 * BITCOST_MULTIPLIER);
        }
    } else {
        for (weight_out, &stat) in out.iter_mut().zip(stats) {
            seen |= stat.wrapping_add(1);
            *weight_out = ((bits(stat) >> 23).wrapping_sub(127)).wrapping_mul(BITCOST_MULTIPLIER);
        }
    }
    if seen >= 1 << 24 {
        // The scalar form's release semantics, spelled total: the shift
        // wraps past 2^24 and the debug assert in `frac_weight` does not
        // hold there, so the arithmetic is inline.
        for (weight_out, &stat) in out.iter_mut().zip(stats) {
            let stat = stat.wrapping_add(1);
            let hb = (stat | 1).ilog2();
            *weight_out = if ULTRA {
                (hb * BITCOST_MULTIPLIER).wrapping_add((stat << 8) >> hb)
            } else {
                hb * BITCOST_MULTIPLIER
            };
        }
    }
}

/// Incremental literal-length price: price(lit_length) minus
/// price(lit_length - 1), wrapped mod 2^32. The increment is 0 within an
/// ll code band and can go negative only across a band crossing (a
/// longer band with a lower price). The wrapped value keeps the DP's
/// u32 wrapping sums exact; the fix block's i32 compares fold the sign
/// back because every total lives inside (-2^31, 2^31) — prices are
/// bitcost units below 2^16, and the only larger term is the MAX_PRICE
/// marker at 2^30.
#[inline]
fn ll_inc_price<const ULTRA: bool>(state: &OptState, lit_length: u32) -> u32 {
    state
        .lit_length_price::<ULTRA>(lit_length)
        .wrapping_sub(state.lit_length_price::<ULTRA>(lit_length - 1))
}

impl OptState {
    pub(crate) fn new() -> Self {
        Self {
            lit_freq: [0; 256],
            lit_length_freq: [0; 36],
            match_length_freq: [0; 53],
            off_code_freq: [0; 32],
            lit_weight: [0; 256],
            ll_price: [0; 64],
            ml_price: [0; 128],
            ml_len_price: [0; ML_LEN_PRICES],
            off_price: [0; 32],
            lit_sum: 0,
            lit_length_sum: 0,
            match_length_sum: 0,
            off_code_sum: 0,
            lit_base_price: 0,
            lit_length_base_price: 0,
            match_length_base_price: 0,
            off_code_base_price: 0,
            predef: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.lit_length_sum = 0;
    }

    /// Project one ML code's price over its length band into
    /// `ml_len_price` (the band `[ML_META[code].0, ML_META[code + 1].0)`,
    /// clipped to the mirror). Runs at every `ml_price` write; under
    /// predef the band holds the predef length price instead.
    fn ml_len_fill_band<const ULTRA: bool>(&mut self, code: usize) {
        let lo = ML_META[code].0 as usize;
        let hi = if code + 1 < ML_META.len() {
            ML_META[code + 1].0 as usize
        } else {
            ML_META[code].0 as usize + (1 << 16)
        };
        for len in lo.max(3)..hi.min(ML_LEN_PRICES) {
            self.ml_len_price[len] = if self.predef {
                weight::<ULTRA>(len as u32 - 3)
            } else {
                self.ml_price[code]
            };
        }
    }

    fn set_base_prices<const ULTRA: bool>(&mut self) {
        self.lit_base_price = weight::<ULTRA>(self.lit_sum);
        self.lit_length_base_price = weight::<ULTRA>(self.lit_length_sum);
        self.match_length_base_price = weight::<ULTRA>(self.match_length_sum);
        self.off_code_base_price = weight::<ULTRA>(self.off_code_sum);
    }

    /// Rebuild every price-table mirror from the frequencies (see the
    /// struct doc). Runs on every rescale and on the dictionary seeding,
    /// the two points where whole tables change.
    fn rebuild_price_tables<const ULTRA: bool>(&mut self) {
        weights_bulk::<ULTRA>(&self.lit_freq, &mut self.lit_weight[..]);
        // Entry arithmetic wraps like C's u32: a code with no extra bits
        // and a nonzero weight wraps the entry, and the lookup's add of
        // the base price wraps it back to the true price (the base is at
        // or above the weight, so the true price is representable).
        let mut weight_of = [0u32; 128];
        weights_bulk::<ULTRA>(&self.lit_length_freq, &mut weight_of[..36]);
        for code in 0..self.lit_length_freq.len() {
            self.ll_price[code] =
                (LL_META[code].1 as u32 * BITCOST_MULTIPLIER).wrapping_sub(weight_of[code]);
        }
        weights_bulk::<ULTRA>(&self.match_length_freq, &mut weight_of[..53]);
        for (code, &w) in weight_of[..self.match_length_freq.len()].iter().enumerate() {
            self.ml_price[code] = (ML_META[code].1 as u32 * BITCOST_MULTIPLIER)
                .wrapping_sub(w)
                .wrapping_add(BITCOST_MULTIPLIER / 5);
        }
        for code in 0..ML_META.len() {
            self.ml_len_fill_band::<ULTRA>(code);
        }
        weights_bulk::<ULTRA>(&self.off_code_freq, &mut weight_of[..32]);
        for (code, &w) in weight_of[..self.off_code_freq.len()].iter().enumerate() {
            let handicap = if !ULTRA && code >= 20 {
                (code as u32 - 19) * 2 * BITCOST_MULTIPLIER
            } else {
                0
            };
            self.off_price[code] = (code as u32 * BITCOST_MULTIPLIER)
                .wrapping_sub(w)
                .wrapping_add(handicap);
        }
    }

    /// `ZSTD_rescaleFreqs`: seed the first block, downscale afterwards.
    fn rescale_freqs<const ULTRA: bool>(&mut self, src: &[u8]) {
        self.predef = src.len() <= PREDEF_THRESHOLD;
        if self.lit_length_sum == 0 {
            self.lit_freq = [0; 256];
            for &b in src {
                self.lit_freq[b as usize] += 1;
            }
            self.lit_sum = downscale_stats(&mut self.lit_freq, 8, false);
            self.lit_length_freq = BASE_LL_FREQS;
            self.lit_length_sum = self.lit_length_freq.iter().sum();
            self.match_length_freq = [1; 53];
            self.match_length_sum = 53;
            self.off_code_freq = BASE_OFF_FREQS;
            self.off_code_sum = self.off_code_freq.iter().sum();
        } else {
            self.lit_sum = scale_stats(&mut self.lit_freq, 12);
            self.lit_length_sum = scale_stats(&mut self.lit_length_freq, 11);
            self.match_length_sum = scale_stats(&mut self.match_length_freq, 11);
            self.off_code_sum = scale_stats(&mut self.off_code_freq, 11);
        }
        self.rebuild_price_tables::<ULTRA>();
        self.set_base_prices::<ULTRA>();
    }

    /// `ZSTD_rescaleFreqs`' dictionary branch: a formatted dictionary
    /// seeds the first block's statistics from its own entropy tables,
    /// inverting each table's per-symbol cost at the branch's scales
    /// (literals `1 << (11 - bits)`, sequence codes `1 << (10 - bits)`),
    /// with a floor of 1 for symbols the table does not carry. This
    /// prior replaces the statistics-parse seeding: libzstd gates
    /// `ZSTD_initStats_ultra` off whenever a dictionary is loaded.
    pub(crate) fn seed_from_dict_tables<const ULTRA: bool>(
        &mut self,
        huff: &crate::huff0::huff0_encoder::HuffmanTable,
        ll: &crate::fse::fse_encoder::FSETable,
        ml: &crate::fse::fse_encoder::FSETable,
        of: &crate::fse::fse_encoder::FSETable,
    ) {
        let seq_freq = |table: &crate::fse::fse_encoder::FSETable, code: usize| -> u32 {
            let bits = table.max_nb_bits(code as u8);
            if bits == 0 || bits >= 10 {
                1
            } else {
                1 << (10 - bits)
            }
        };
        for b in 0..256u16 {
            let bits = huff.code_bits(b as u8) as u32;
            self.lit_freq[b as usize] = if bits == 0 || bits > 11 {
                1
            } else {
                1 << (11 - bits)
            };
        }
        self.lit_sum = self.lit_freq.iter().sum();
        for code in 0..self.lit_length_freq.len() {
            self.lit_length_freq[code] = seq_freq(ll, code);
        }
        self.lit_length_sum = self.lit_length_freq.iter().sum();
        for code in 0..self.match_length_freq.len() {
            self.match_length_freq[code] = seq_freq(ml, code);
        }
        self.match_length_sum = self.match_length_freq.iter().sum();
        for code in 0..self.off_code_freq.len() {
            self.off_code_freq[code] = seq_freq(of, code);
        }
        self.off_code_sum = self.off_code_freq.iter().sum();
        self.predef = false;
        self.rebuild_price_tables::<ULTRA>();
        self.set_base_prices::<ULTRA>();
    }

    /// `ZSTD_updateStats`: fold one emitted sequence into the statistics
    /// and the price-table mirrors of every entry it touches.
    fn update_stats<const ULTRA: bool>(
        &mut self,
        lit_length: u32,
        literals: &[u8],
        off_base: u32,
        match_length: u32,
    ) {
        for &b in literals {
            let freq = &mut self.lit_freq[b as usize];
            *freq += LITFREQ_ADD;
            self.lit_weight[b as usize] = weight::<ULTRA>(*freq);
        }
        self.lit_sum += lit_length * LITFREQ_ADD;
        let (ll_code, ..) = encode_literal_length(lit_length);
        let ll_freq = &mut self.lit_length_freq[ll_code as usize];
        *ll_freq += 1;
        self.ll_price[ll_code as usize] = (LL_META[ll_code as usize].1 as u32 * BITCOST_MULTIPLIER)
            .wrapping_sub(weight::<ULTRA>(*ll_freq));
        self.lit_length_sum += 1;
        let off_code = off_base.ilog2() as usize;
        let off_freq = &mut self.off_code_freq[off_code];
        *off_freq += 1;
        let handicap = if !ULTRA && off_code >= 20 {
            (off_code as u32 - 19) * 2 * BITCOST_MULTIPLIER
        } else {
            0
        };
        self.off_price[off_code] = (off_code as u32 * BITCOST_MULTIPLIER)
            .wrapping_sub(weight::<ULTRA>(*off_freq))
            .wrapping_add(handicap);
        self.off_code_sum += 1;
        let (ml_code, ..) = encode_match_len(match_length);
        let ml_freq = &mut self.match_length_freq[ml_code as usize];
        *ml_freq += 1;
        self.ml_price[ml_code as usize] = (ML_META[ml_code as usize].1 as u32 * BITCOST_MULTIPLIER)
            .wrapping_sub(weight::<ULTRA>(*ml_freq))
            .wrapping_add(BITCOST_MULTIPLIER / 5);
        self.match_length_sum += 1;
        self.ml_len_fill_band::<ULTRA>(ml_code as usize);
    }

    /// Price of one literal byte (`ZSTD_rawLiteralsCost` for length 1).
    #[inline]
    fn lit_price<const ULTRA: bool>(&self, lit: u8) -> u32 {
        if self.predef {
            return 6 * BITCOST_MULTIPLIER;
        }
        // The mirror holds the weight; the max clamp reads the live base
        // price, which `set_base_prices` moves per series.
        let price = self.lit_weight[lit as usize];
        let max = self.lit_base_price - BITCOST_MULTIPLIER;
        self.lit_base_price - price.min(max)
    }

    /// Price of the literal-length code (`ZSTD_litLengthPrice`).
    #[inline]
    fn lit_length_price<const ULTRA: bool>(&self, lit_length: u32) -> u32 {
        if self.predef {
            return weight::<ULTRA>(lit_length);
        }
        let max_len = crate::common::MAX_BLOCK_SIZE;
        if lit_length == max_len {
            // Dead in practice: a block's literal run never spans
            // MAX_BLOCK_SIZE (DP stretches end at the block tail; C never
            // prices an unrepresentable ll either).
            debug_assert!(false, "unrepresentable literal run priced");
            // Not representable in the format; price as one bit over the max.
            return BITCOST_MULTIPLIER + self.lit_length_price::<ULTRA>(max_len - 1);
        }
        let (code, ..) = encode_literal_length(lit_length);
        // The code ladder stays; the bits and the frequency weight ride
        // the mirror. The mask is a no-op below 64 and kills the bounds
        // check.
        self.ll_price[code as usize & 63].wrapping_add(self.lit_length_base_price)
    }

    /// Price of the match half of a sequence (`ZSTD_getMatchPrice`), split
    /// so a match's mlen variant scans pay the offset half once: the
    /// off-base code (`off_base.ilog2()`) and the offset/ML base prices
    /// are invariant across every variant of one match. The split's
    /// wrapping adds commute mod 2^32, so it sums to the unsplit price
    /// bit for bit. Assembled form for the price-parity tests; the DP
    /// reads the two halves separately.
    #[cfg(test)]
    #[inline]
    fn match_price<const ULTRA: bool>(&self, off_base: u32, match_length: u32) -> u32 {
        self.match_price_off_term::<ULTRA>(off_base)
            .wrapping_add(self.match_price_len_term::<ULTRA>(match_length))
    }

    /// `ZSTD_getMatchPrice`'s offset half: the offset code's price plus the
    /// offset and match-length base prices (predef: the offset code's
    /// fixed bit cost).
    #[inline]
    fn match_price_off_term<const ULTRA: bool>(&self, off_base: u32) -> u32 {
        let off_code = off_base.ilog2();
        if self.predef {
            return (16 + off_code) * BITCOST_MULTIPLIER;
        }
        // The mirror carries the per-code weight with the non-ultra
        // long-offset handicap folded in; the mask is a no-op in range
        // and kills the bounds check.
        self.off_price[off_code as usize & 31]
            .wrapping_add(self.off_code_base_price)
            .wrapping_add(self.match_length_base_price)
    }

    /// `ZSTD_getMatchPrice`'s length half: the ML code's price (predef: the
    /// fractional weight of the length itself). Lengths below the
    /// per-length mirror read it — one load in place of the code conversion
    /// plus the per-code gather, and the mirror carries the predef form
    /// too; longer lengths keep the per-code form (only the price-parity
    /// tests price these).
    #[inline]
    fn match_price_len_term<const ULTRA: bool>(&self, match_length: u32) -> u32 {
        debug_assert!(match_length >= 3);
        if match_length < ML_LEN_PRICES as u32 {
            return self.ml_len_price[match_length as usize];
        }
        if self.predef {
            return weight::<ULTRA>(match_length - 3);
        }
        let (ml_code, ..) = encode_match_len(match_length);
        self.ml_price[ml_code as usize & 127]
    }
}

/// One-word prime of both compare forms: the recorded real-corpus compare
/// profile is a mean of 8 bytes from a mean 3.7-verified prefix, so most
/// compares resolve inside their first word and skip the run's two-phase
/// entry and the asm loop's indirect entry stub. Returns the first mismatching
/// position, or `None` when the word matches.
/// The caller keeps `start + 8 <= room`, which bounds both reads at the block
/// end, and `cand <= idx`, which bounds the candidate side.
#[inline(always)]
fn mismatch_in_word(win: &[u8], idx: usize, cand: usize, start: usize) -> Option<usize> {
    // SAFETY: the caller's bound covers both reads; unaligned because
    // byte-granular.
    unsafe {
        let base = win.as_ptr();
        let a = base.add(idx + start).cast::<u64>().read_unaligned();
        let b = base.add(cand + start).cast::<u64>().read_unaligned();
        let diff = a ^ b;
        if diff != 0 {
            Some(start + first_diff_byte(diff))
        } else {
            None
        }
    }
}

/// Whether the candidate's byte is lower at the first differing byte of two
/// native-endian window words.
#[inline(always)]
fn ord_word(cand: u64, own: u64) -> bool {
    #[cfg(target_endian = "little")]
    {
        cand.swap_bytes() < own.swap_bytes()
    }
    #[cfg(target_endian = "big")]
    {
        cand < own
    }
}

/// One tree-descent compare from the carried common prefix `start`: prime up
/// to two 8-byte window words in place and take both the match length and the
/// candidate's order from their xor, falling back to the compare primitive
/// only when both words are equal. `limit` is the compare's bound in the
/// window-index domain; every byte below `start` is equal by the descent's
/// subtree invariant, so each resolved length and order is exact. The caller
/// keeps `cand < idx` and `start < limit - idx`, which bounds the candidate
/// side below the read position's own reads inside the block.
#[inline(always)]
fn compare_from<const LONG: bool>(
    win: &[u8],
    idx: usize,
    cand: usize,
    start: usize,
    limit: usize,
) -> (usize, Option<bool>) {
    let room = limit - idx;
    debug_assert!(cand < idx && start < room);
    // SAFETY: `idx + start + 8 <= limit <= win.len()` in each armed branch,
    // and `cand < idx` bounds the candidate-side reads.
    unsafe {
        let base = win.as_ptr();
        if start + 16 <= room {
            let own0 = base.add(idx + start).cast::<u64>().read_unaligned();
            let cand0 = base.add(cand + start).cast::<u64>().read_unaligned();
            let d0 = own0 ^ cand0;
            if d0 != 0 {
                return (start + first_diff_byte(d0), Some(ord_word(cand0, own0)));
            }
            let own1 = base.add(idx + start + 8).cast::<u64>().read_unaligned();
            let cand1 = base.add(cand + start + 8).cast::<u64>().read_unaligned();
            let d1 = own1 ^ cand1;
            if d1 != 0 {
                return (start + 8 + first_diff_byte(d1), Some(ord_word(cand1, own1)));
            }
            let full = if LONG {
                count_from_long(win, idx, cand, start + 16, limit)
            } else {
                count_from(win, idx, cand, start + 16, limit)
            };
            return (full, None);
        }
        if start + 8 <= room {
            let own0 = base.add(idx + start).cast::<u64>().read_unaligned();
            let cand0 = base.add(cand + start).cast::<u64>().read_unaligned();
            let d0 = own0 ^ cand0;
            if d0 != 0 {
                return (start + first_diff_byte(d0), Some(ord_word(cand0, own0)));
            }
            let full = if LONG {
                count_from_long(win, idx, cand, start + 8, limit)
            } else {
                count_from(win, idx, cand, start + 8, limit)
            };
            return (full, None);
        }
        let full = if LONG {
            count_from_long(win, idx, cand, start, limit)
        } else {
            count_from(win, idx, cand, start, limit)
        };
        (full, None)
    }
}

/// Common-prefix length of `win[idx..]` and `win[cand..]` given `start`
/// pre-verified bytes, bounded by window index `limit`. Returns the full
/// length from offset zero, so callers take the result as-is (libzstd's
/// `ZSTD_count` returns only the delta from its start pointers).
pub(crate) fn count_from(win: &[u8], idx: usize, cand: usize, start: usize, limit: usize) -> usize {
    debug_assert!(cand <= idx && idx <= limit);
    let room = limit - idx;
    let mut start = start;
    if start + 8 <= room {
        if let Some(mismatch) = mismatch_in_word(win, idx, cand, start) {
            return mismatch;
        }
        start += 8;
    }
    let (mut len, diff) = count_run(win, idx, cand, start, room);
    if diff != 0 {
        // The mismatching pair already advanced `len` by 8.
        return len - 8 + first_diff_byte(diff);
    }
    while len < room && win[idx + len] == win[cand + len] {
        len += 1;
    }
    len
}

/// [`count_from`]'s long-compare form: same pure function, but a compare
/// still running at 64 B switches to a SIMD kernel (one masked byte
/// compare per 64/32 B step instead of the scalar u64 loop). Selected by
/// the caller's const `LONG` instantiation — the mt jobs' shallow,
/// per-job re-sorted trees pay multi-KiB twin compares the deep ST tree
/// avoids (see docs/src/dev/perf/matchers.md), so only their finders
/// monomorphize this form; the ST rows keep the scalar u64 loop.
#[inline(always)]
pub(crate) fn count_from_long(
    win: &[u8],
    idx: usize,
    cand: usize,
    start: usize,
    limit: usize,
) -> usize {
    debug_assert!(cand <= idx && idx <= limit);
    let room = limit - idx;
    let mut start = start;
    if start + 8 <= room {
        if let Some(mismatch) = mismatch_in_word(win, idx, cand, start) {
            return mismatch;
        }
        start += 8;
    }
    // Two phases so the kernel switch costs nothing per compared byte:
    // phase one is the same u64 run, just capped at the 64 B switch
    // point; only a compare still running there pays the (cold,
    // once-per-process resolved) kernel call.
    let switch_at = start + 64;
    let stop1 = switch_at.min(room);
    let (len, diff) = count_run(win, idx, cand, start, stop1);
    if diff != 0 {
        // The mismatching pair already advanced `len` by 8.
        return len - 8 + first_diff_byte(diff);
    }
    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    if len >= switch_at && len + 64 <= room {
        return count_from_kernel(win, idx, cand, len, limit);
    }
    // The scalar remainder: u64 steps to the limit, then the byte tail.
    let (mut len, diff) = count_run(win, idx, cand, len, room);
    if diff != 0 {
        // The mismatching pair already advanced `len` by 8.
        return len - 8 + first_diff_byte(diff);
    }
    while len < room && win[idx + len] == win[cand + len] {
        len += 1;
    }
    len
}

/// The u64 compare run shared by [`count_from`] and [`count_from_long`]:
/// advances `start` in 8-byte steps until a mismatching pair or `cap`.
/// Returns the advanced length and the mismatching pair's xor, 0 when the
/// run drained `cap` without mismatching; on mismatch the length points 8
/// past the pair (the asm copy's optimistic advance), so the byte result
/// is `len - 8 + tz(xor) / 8`.
#[inline(always)]
fn count_run(win: &[u8], idx: usize, cand: usize, start: usize, cap: usize) -> (usize, u64) {
    if cap < 8 {
        return (start, 0);
    }
    #[cfg(target_arch = "x86_64")]
    {
        count_run_aligned(win, idx, cand, start, cap)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        count_run_portable(win, idx, cand, start, cap)
    }
}

/// The portable u64 run: the semantic reference for
/// [`count_run_aligned`]'s hand-written loop.
// Dead in x86-64 lib builds (the asm path serves them); the differential
// test keeps it compiled there.
#[cfg_attr(not(test), allow(dead_code))]
fn count_run_portable(
    win: &[u8],
    idx: usize,
    cand: usize,
    start: usize,
    cap: usize,
) -> (usize, u64) {
    let mut len = start;
    // SAFETY: the u64 reads stay inside [.., cap) which the caller keeps
    // at or before the window end; cand <= idx bounds the candidate side.
    unsafe {
        let base = win.as_ptr();
        while len + 8 <= cap {
            let a = base.add(idx + len).cast::<u64>().read_unaligned();
            let b = base.add(cand + len).cast::<u64>().read_unaligned();
            len += 8;
            if a != b {
                return (len, a ^ b);
            }
        }
    }
    (len, 0)
}

/// `count_run` on x86-64: the hand-written two-copy loop with R32's
/// phase-proof entry (the mechanism and its binary-patch confirmation are
/// documented on `extend_match_aligned` in `match_generator::hash`). The
/// plain inlined loop straddling a 64-byte icache/op-cache line cost
/// dll100.best ~10% wall at identical instruction, branch and miss
/// counts (2026-10-25: the nbSeq emit fix at 93c84b22 shifted every dubt
/// instantiation +0x20 and rolled this loop onto a line boundary), and
/// rustc drops inline-asm `.p2align` directives, so the dual-copy entry
/// is the only stable lever.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn count_run_aligned(
    win: &[u8],
    idx: usize,
    cand: usize,
    start: usize,
    cap: usize,
) -> (usize, u64) {
    debug_assert!(cap >= 8);
    // SAFETY: the callers keep `idx`, `cand` and `cap` inside `win`.
    unsafe { count_run_aligned_ptr(win.as_ptr().add(idx), win.as_ptr().add(cand), start, cap) }
}

/// [`count_run_aligned`] over the two compare bases directly.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn count_run_aligned_ptr(
    wi: *const u8,
    wj: *const u8,
    start: usize,
    cap: usize,
) -> (usize, u64) {
    debug_assert!(cap >= 8);
    let lim8 = cap - 8;
    let mut len = start;
    let diff: u64;
    // SAFETY: baseline x86-64 instructions only. Reads exactly
    // wi[len..len+8] and wj[len..len+8] while len <= cap-8 (the caller
    // keeps cap at or before the window end and wj <= wi); writes no
    // memory and touches no stack.
    unsafe {
        core::arch::asm!(
            // Entry stub: entering at +32 from copy 1 (its head or, if
            // copy 2 slipped to +33, the pad byte just before it) always
            // lands at line phase <= 31, so the executing copy never
            // straddles a 64B line. Branchless select: k = t & 32 is 0
            // or 32 (the line-phase bit); the indirect jump's target is
            // constant per load, so it predicts.
            "leaq 1f(%rip), {t}",
            "movq {t}, {k}",
            "andq $32, {k}",
            "addq {k}, {t}",
            "jmp *{t}",
            // Loop copy 1: 27 bytes with register-independent encodings
            // (cmp/ja guard before the loads, optimistic advance before
            // the compare) + 5 pad bytes; copy 2 starts at +32, or +33
            // when a load base is rbp/r13 (disp8) — the entry then
            // executes the last pad nop first.
            "1:",
            "cmpq {lim}, {len}",
            "ja 4f",
            "movq ({wi},{len},1), {a}",
            "movq ({wj},{len},1), {b}",
            "addq $8, {len}",
            "cmpq {b}, {a}",
            "je 1b",
            "xorq {b}, {a}",
            "jmp 5f",
            ".byte 0x90,0x90,0x90,0x90,0x90",
            // Loop copy 2; its backedge and exit displacements differ
            // from copy 1's, everything else is identical.
            "2:",
            "cmpq {lim}, {len}",
            "ja 4f",
            "movq ({wi},{len},1), {a}",
            "movq ({wj},{len},1), {b}",
            "addq $8, {len}",
            "cmpq {b}, {a}",
            "je 2b",
            "xorq {b}, {a}",
            "jmp 5f",
            "4:", // length-limited exit
            "xorq {a}, {a}",
            "5:",
            wi = in(reg) wi,
            wj = in(reg) wj,
            lim = in(reg) lim8,
            len = inout(reg) len,
            // early (not late) outs: the template reads {wj} after
            // writing {a} (first load then second load), so a lateout
            // sharing {wj}'s register would corrupt the second load's
            // base.
            a = out(reg) diff,
            b = out(reg) _,
            t = out(reg) _,
            k = out(reg) _,
            options(nostack, att_syntax)
        );
    }
    (len, diff)
}

/// The kernel dispatch. The kernel choice is a pure function of the CPU
/// and the env clamp, resolved once per process; the hot-path read is one
/// relaxed load of a function pointer instead of the OnceLock's
/// get_or_init branch (the switch-point gate is only reached by compares
/// still running at 64 B, so the indirection is far off the hot compare
/// mass). Not actually cold on the long-compare rows (the mt jobs' twin
/// compares call it per candidate), where one extra call per multi-KiB
/// compare is noise.
#[cfg(all(feature = "std", target_arch = "x86_64"))]
type Kernel = fn(&[u8], usize, usize, usize, usize) -> usize;

#[cfg(all(feature = "std", target_arch = "x86_64"))]
static KERNEL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(all(feature = "std", target_arch = "x86_64"))]
#[cold]
fn count_from_kernel(win: &[u8], idx: usize, cand: usize, start: usize, limit: usize) -> usize {
    use std::sync::atomic::Ordering;

    use crate::common::simd::{self, SimdTier};
    let kernel = KERNEL.load(Ordering::Relaxed);
    let kernel = if kernel != 0 {
        // SAFETY: a nonzero cell was written from a fn item below.
        unsafe { std::mem::transmute::<usize, Kernel>(kernel) }
    } else {
        let selected: Kernel = if simd::allows(SimdTier::Avx512)
            && std::is_x86_feature_detected!("avx512bw")
        {
            // SAFETY: avx512bw detected at selection.
            |win, idx, cand, start, limit| unsafe {
                count_from_avx512(win, idx, cand, start, limit)
            }
        } else if simd::allows(SimdTier::Avx2) && std::is_x86_feature_detected!("avx2") {
            // SAFETY: avx2 detected at selection.
            |win, idx, cand, start, limit| unsafe { count_from_avx2(win, idx, cand, start, limit) }
        } else {
            count_from_scalar
        };
        KERNEL.store(selected as usize, Ordering::Relaxed);
        selected
    };
    kernel(win, idx, cand, start, limit)
}

/// 64-byte step of [`count_from`]: one masked byte compare per step.
#[cfg(all(feature = "std", target_arch = "x86_64"))]
#[target_feature(enable = "avx512bw")]
unsafe fn count_from_avx512(
    win: &[u8],
    idx: usize,
    cand: usize,
    start: usize,
    limit: usize,
) -> usize {
    use core::arch::x86_64::{_mm512_cmpneq_epi8_mask, _mm512_loadu_si512};
    let mut len = start;
    // SAFETY: the 64-byte reads stay inside [.., limit) like the scalar
    // loop's u64 reads; cand <= idx bounds the candidate side.
    unsafe {
        let base = win.as_ptr();
        while len + 64 <= limit - idx {
            let a = _mm512_loadu_si512(base.add(idx + len).cast());
            let b = _mm512_loadu_si512(base.add(cand + len).cast());
            let neq = _mm512_cmpneq_epi8_mask(a, b);
            if neq != 0 {
                return len + neq.trailing_zeros() as usize;
            }
            len += 64;
        }
    }
    count_from_scalar(win, idx, cand, len, limit)
}

/// 32-byte step of [`count_from`].
#[cfg(all(feature = "std", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn count_from_avx2(
    win: &[u8],
    idx: usize,
    cand: usize,
    start: usize,
    limit: usize,
) -> usize {
    use core::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8};
    let mut len = start;
    // SAFETY: same bounds as the scalar loop, 32-byte steps.
    unsafe {
        let base = win.as_ptr();
        while len + 32 <= limit - idx {
            let a = _mm256_loadu_si256(base.add(idx + len).cast());
            let b = _mm256_loadu_si256(base.add(cand + len).cast());
            let eq = _mm256_movemask_epi8(_mm256_cmpeq_epi8(a, b)) as u32;
            if eq != u32::MAX {
                return len + (!eq).trailing_zeros() as usize;
            }
            len += 32;
        }
    }
    count_from_scalar(win, idx, cand, len, limit)
}

#[cfg(all(feature = "std", target_arch = "x86_64"))]
#[inline(always)]
fn count_from_scalar(win: &[u8], idx: usize, cand: usize, start: usize, limit: usize) -> usize {
    let mut len = start;
    // SAFETY: the u64 reads stay inside [.., limit) which is at or before
    // the window end; cand <= idx bounds the candidate side.
    unsafe {
        let base = win.as_ptr();
        while len + 8 <= limit - idx {
            let a = base.add(idx + len).cast::<u64>().read_unaligned();
            let b = base.add(cand + len).cast::<u64>().read_unaligned();
            if a == b {
                len += 8;
            } else {
                return len + ((a ^ b).trailing_zeros() >> 3) as usize;
            }
        }
    }
    while len < limit - idx && win[idx + len] == win[cand + len] {
        len += 1;
    }
    len
}

/// L1 prefetch hint on a byte address (no-op off x86_64). The pointer is
/// only handed to the prefetch instruction, never dereferenced.
#[inline(always)]
fn prefetch_l1_byte(p: *const u8) {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: prefetch is a hint, legal on any addressable pointer.
        unsafe { core::arch::x86_64::_mm_prefetch(p.cast(), core::arch::x86_64::_MM_HINT_T0) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = p;
    }
}

/// L1 prefetch hint on a `u32` slot (no-op off x86_64).
#[inline(always)]
pub(crate) fn prefetch_l1(p: *const u32) {
    prefetch_l1_byte(p.cast());
}

/// Ring slot the entry `entry` resolves to at scan position `pos` (stored
/// form `q = pack(pos)`), masked to the ring. An invalid entry still lands
/// inside the ring, so a hint built from it cannot fault.
#[inline(always)]
fn ring_slot_of(q: u32, pos: u64, entry: u32, bt_mask: usize) -> usize {
    let dist = q.wrapping_sub(entry);
    2 * ((pos.wrapping_sub(dist as u64) as usize) & bt_mask)
}

/// Hint both children's ring nodes from the pair `(low_entry, high_entry)`.
/// The pair load names both children before the compare selects one, so the
/// next step's node line is requested under this step's compare latency.
#[inline(always)]
fn prefetch_child_nodes(
    bt: *mut u32,
    bt_mask: usize,
    q: u32,
    pos: u64,
    low_entry: u32,
    high_entry: u32,
) {
    // SAFETY: `ring_slot_of` is masked below the ring length on every entry.
    unsafe {
        prefetch_l1(bt.add(ring_slot_of(q, pos, low_entry, bt_mask)));
        prefetch_l1(bt.add(ring_slot_of(q, pos, high_entry, bt_mask)));
    }
}

/// Pointer form of [`count_run`] for the opt tree walks.
#[inline(always)]
unsafe fn count_run_ptr(wi: *const u8, wj: *const u8, start: usize, cap: usize) -> (usize, u64) {
    if cap < 8 {
        return (start, 0);
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: the caller keeps both bases and `cap` inside the window.
        unsafe { count_run_aligned_ptr(wi, wj, start, cap) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut len = start;
        // SAFETY: as the slice form; the caller bounds both pointer ranges.
        unsafe {
            while len + 8 <= cap {
                let a = wi.add(len).cast::<u64>().read_unaligned();
                let b = wj.add(len).cast::<u64>().read_unaligned();
                len += 8;
                if a != b {
                    return (len, a ^ b);
                }
            }
        }
        (len, 0)
    }
}

/// Pointer form of [`count_from`] for the opt tree walks.
#[inline(always)]
unsafe fn count_from_ptr(cur: *const u8, cand: *const u8, start: usize, room: usize) -> usize {
    let mut start = start;
    // SAFETY: the caller bounds both pointer ranges by the walk's room.
    unsafe {
        if start + 8 <= room {
            let a = cur.add(start).cast::<u64>().read_unaligned();
            let b = cand.add(start).cast::<u64>().read_unaligned();
            let d = a ^ b;
            if d != 0 {
                return start + first_diff_byte(d);
            }
            start += 8;
        }
        let (mut len, diff) = count_run_ptr(cur, cand, start, room);
        if diff != 0 {
            return len - 8 + first_diff_byte(diff);
        }
        while len < room && *cur.add(len) == *cand.add(len) {
            len += 1;
        }
        len
    }
}

/// Pointer form of [`compare_from`] for the opt tree walks: returns the
/// exact length and the candidate order directly, resolving the fallback
/// order byte at the computed length. A length that reaches the limit
/// returns `false`; the caller stops there before reading the order.
#[inline(always)]
unsafe fn compare_from_opt(
    cur: *const u8,
    cand: *const u8,
    start: usize,
    room: usize,
) -> (usize, bool) {
    debug_assert!(start < room);
    // SAFETY: `cur`/`cand` point into the window and `room` bounds the
    // reads from `cur`, with `cand < cur` bounding the candidate side.
    unsafe {
        if start + 16 <= room {
            let own0 = cur.add(start).cast::<u64>().read_unaligned();
            let cand0 = cand.add(start).cast::<u64>().read_unaligned();
            let d0 = own0 ^ cand0;
            if d0 != 0 {
                return (start + first_diff_byte(d0), ord_word(cand0, own0));
            }
            let own1 = cur.add(start + 8).cast::<u64>().read_unaligned();
            let cand1 = cand.add(start + 8).cast::<u64>().read_unaligned();
            let d1 = own1 ^ cand1;
            if d1 != 0 {
                return (start + 8 + first_diff_byte(d1), ord_word(cand1, own1));
            }
            let full = count_from_ptr(cur, cand, start + 16, room);
            let below = full < room && *cand.add(full) < *cur.add(full);
            return (full, below);
        }
        if start + 8 <= room {
            let own0 = cur.add(start).cast::<u64>().read_unaligned();
            let cand0 = cand.add(start).cast::<u64>().read_unaligned();
            let d0 = own0 ^ cand0;
            if d0 != 0 {
                return (start + first_diff_byte(d0), ord_word(cand0, own0));
            }
            let full = count_from_ptr(cur, cand, start + 8, room);
            let below = full < room && *cand.add(full) < *cur.add(full);
            return (full, below);
        }
        let full = count_from_ptr(cur, cand, start, room);
        let below = full < room && *cand.add(full) < *cur.add(full);
        (full, below)
    }
}

/// Ring slot named by a stored entry. The opt tree keys its ring by the
/// stored form's low bits: within an origin epoch this is the absolute
/// position's ring key shifted by a constant, so collision classes are the
/// same and stale entries from an earlier origin stay invalid.
#[inline(always)]
fn ring_slot_of_entry(entry: u32, bt_mask: usize) -> usize {
    2 * (entry as usize & bt_mask)
}

/// Hint both children's candidate window lines from the pair read at the
/// top of a step. `idx_q` is `(idx as u32) - pack(pos)` hoisted per walk,
/// so a child entry's window index is one wrapping add.
#[inline(always)]
fn prefetch_child_windows(win: *const u8, idx_q: u32, low_entry: u32, high_entry: u32) {
    let low = idx_q.wrapping_add(low_entry) as usize;
    let high = idx_q.wrapping_add(high_entry) as usize;
    prefetch_l1_byte(win.wrapping_add(low));
    prefetch_l1_byte(win.wrapping_add(high));
}

/// Hint both children's ring nodes from the pair read at the top of a
/// tree step.
#[inline(always)]
fn prefetch_child_nodes_entry(bt: *mut u32, bt_mask: usize, low_entry: u32, high_entry: u32) {
    // SAFETY: both slot indices are masked below the ring length.
    unsafe {
        prefetch_l1(bt.add(ring_slot_of_entry(low_entry, bt_mask)));
        prefetch_l1(bt.add(ring_slot_of_entry(high_entry, bt_mask)));
    }
}

/// Compile-time parameter profiles for the opt rows. Each stock profile
/// folds the row's hash width, ring mask, match floor, candidate budgets
/// and target length to literals; the dictionary row profiles fold the
/// small-payload geometry (H14/H15 over the C15 ring, search logs 4 to 10)
/// and keep the hash3 geometry runtime because it follows the clamped
/// window. `RUNTIME` reads the block parameters for clamped, MT and other
/// dictionary geometries. The numeric getters return zero for `RUNTIME`,
/// and the hash3 log is encoded plus one so its valid value zero stays
/// representable.
mod profile {
    pub(super) const RUNTIME: u32 = 0;
    pub(super) const OPT16: u32 = 1;
    pub(super) const OPT17: u32 = 2;
    pub(super) const ULTRA18: u32 = 3;
    // Rows 19 and 20 carry the same knobs; the search domain stays runtime.
    pub(super) const ULTRA19: u32 = 4;
    pub(super) const ULTRA21: u32 = 5;
    pub(super) const ULTRA22: u32 = 6;
    // The small-payload dictionary opt rows (see `small_dict_opt_row`):
    // hash logs 14/15 over the 15-bit ring, search logs 4 to 10.
    pub(super) const DICT14_S4: u32 = 7;
    pub(super) const DICT14_S5: u32 = 8;
    pub(super) const DICT15_S5: u32 = 9;
    pub(super) const DICT15_S6: u32 = 10;
    pub(super) const DICT15_S7: u32 = 11;
    pub(super) const DICT15_S8: u32 = 12;
    pub(super) const DICT15_S9: u32 = 13;
    pub(super) const DICT15_S10: u32 = 14;

    /// Whether the profile walks the tree in stored-entry distance space
    /// (see [`super::Finder::insert_bt1_opt`]): the ring key is the stored
    /// entry's low bits, so the seed image and the block parse must agree.
    #[inline(always)]
    pub(super) const fn distance_tree(p: u32) -> bool {
        matches!(
            p,
            OPT16
                | OPT17
                | DICT14_S4
                | DICT14_S5
                | DICT15_S5
                | DICT15_S6
                | DICT15_S7
                | DICT15_S8
                | DICT15_S9
                | DICT15_S10
        )
    }

    /// Whether the profile is a small-payload dictionary row (its hash3
    /// geometry follows the clamped window and stays runtime).
    #[inline(always)]
    pub(super) const fn dict_row(p: u32) -> bool {
        matches!(
            p,
            DICT14_S4
                | DICT14_S5
                | DICT15_S5
                | DICT15_S6
                | DICT15_S7
                | DICT15_S8
                | DICT15_S9
                | DICT15_S10
        )
    }

    #[inline(always)]
    pub(super) const fn table_log(p: u32) -> u32 {
        match p {
            OPT16 | OPT17 | ULTRA18 | ULTRA19 | ULTRA21 | ULTRA22 => 22,
            DICT14_S4 | DICT14_S5 => 14,
            DICT15_S5 | DICT15_S6 | DICT15_S7 | DICT15_S8 | DICT15_S9 | DICT15_S10 => 15,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn bt_log(p: u32) -> u32 {
        match p {
            OPT16 | OPT17 => 22,
            ULTRA18 | ULTRA19 => 23,
            ULTRA21 | ULTRA22 => 24,
            DICT14_S4 | DICT14_S5 | DICT15_S5 | DICT15_S6 | DICT15_S7 | DICT15_S8 | DICT15_S9
            | DICT15_S10 => 15,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn mls(p: u32) -> u32 {
        match p {
            OPT16 | OPT17 => 4,
            ULTRA18 | ULTRA19 | ULTRA21 | ULTRA22 => 3,
            DICT14_S4 | DICT14_S5 | DICT15_S5 | DICT15_S6 | DICT15_S7 | DICT15_S8 | DICT15_S9
            | DICT15_S10 => 3,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn min_match(p: u32) -> u32 {
        match p {
            OPT16 | OPT17 => 4,
            ULTRA18 | ULTRA19 | ULTRA21 | ULTRA22 => 3,
            DICT14_S4 | DICT14_S5 | DICT15_S5 | DICT15_S6 | DICT15_S7 | DICT15_S8 | DICT15_S9
            | DICT15_S10 => 3,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn sufficient_len(p: u32) -> u32 {
        match p {
            OPT16 => 48,
            OPT17 | ULTRA18 => 64,
            ULTRA19 => 256,
            ULTRA21 => 512,
            ULTRA22 => 999,
            DICT14_S4 | DICT14_S5 | DICT15_S5 | DICT15_S6 | DICT15_S7 | DICT15_S8 | DICT15_S9
            | DICT15_S10 => 999,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn search_log(p: u32) -> u32 {
        match p {
            OPT16 | OPT17 => 5,
            ULTRA18 => 6,
            ULTRA19 | ULTRA21 => 7,
            ULTRA22 => 8,
            DICT14_S4 => 4,
            DICT14_S5 => 5,
            DICT15_S5 => 5,
            DICT15_S6 => 6,
            DICT15_S7 => 7,
            DICT15_S8 => 8,
            DICT15_S9 => 9,
            DICT15_S10 => 10,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn insert_log(p: u32) -> u32 {
        match p {
            OPT16 | OPT17 => 4,
            ULTRA18 => 6,
            ULTRA19 | ULTRA21 => 7,
            ULTRA22 => 8,
            _ => search_log(p),
        }
    }

    #[inline(always)]
    pub(super) const fn hash3_log_plus1(p: u32) -> u32 {
        match p {
            OPT16 | OPT17 => 1,
            ULTRA18 | ULTRA19 | ULTRA21 | ULTRA22 => 18,
            _ => 0,
        }
    }
}

/// Binary-tree match finder plus the per-block constants (`ZSTD_insertBt1` /
/// `ZSTD_insertBtAndGetAllMatches`).
pub(crate) struct Finder<'a, 'b, const PROFILE: u32> {
    pub(crate) win: &'a [u8],
    pub(crate) win_base: u64,
    pub(crate) block_end_idx: usize,
    pub(crate) origin: u64,
    pub(crate) max_window: u64,
    pub(crate) table: &'b mut [u32],
    pub(crate) table_log: u32,
    pub(crate) bt: &'b mut [u32],
    /// Position mask for the ring (which holds 2 slots per position).
    pub(crate) bt_mask: usize,
    pub(crate) hash3: &'b mut [u32],
    pub(crate) hash3_log: u32,
    pub(crate) min_match: usize,
    pub(crate) mls: usize,
    pub(crate) nb_compares: usize,
    /// Fill-side budget (see [`OptKnobs::insert_log`]); the search keeps
    /// the full `nb_compares`.
    pub(crate) insert_compares: usize,
    pub(crate) sufficient_len: usize,
    pub(crate) next_update: &'b mut u64,
    /// Admission boundary of the far-window tier: positions below this
    /// absolute position advance at least [`FAR_ADMIT_STRIDE`] per insert,
    /// except the adopted strip's reach `[strip_lo, this)` when that band
    /// spans at least one ring, which takes [`Self::fill_reach_heads`].
    /// Zero admits nothing at the far floor.
    pub(crate) strip_base: u64,
    /// Base of the adopted strip (see [`Self::strip_base`]), zero
    /// everywhere else. Equal to `strip_base` disables the reach head
    /// fill.
    pub(crate) strip_lo: u64,
}

impl<const PROFILE: u32> Finder<'_, '_, PROFILE> {
    #[inline(always)]
    fn p_table_log(&self) -> u32 {
        if PROFILE == profile::RUNTIME {
            self.table_log
        } else {
            profile::table_log(PROFILE)
        }
    }

    #[inline(always)]
    fn p_mls(&self) -> usize {
        if PROFILE == profile::RUNTIME {
            self.mls
        } else {
            profile::mls(PROFILE) as usize
        }
    }

    #[inline(always)]
    fn p_min_match(&self) -> usize {
        if PROFILE == profile::RUNTIME {
            self.min_match
        } else {
            profile::min_match(PROFILE) as usize
        }
    }

    #[inline(always)]
    fn p_hash3_log(&self) -> u32 {
        if PROFILE == profile::RUNTIME || profile::dict_row(PROFILE) {
            self.hash3_log
        } else {
            profile::hash3_log_plus1(PROFILE) - 1
        }
    }

    #[inline(always)]
    fn p_hash3_empty(&self) -> bool {
        if PROFILE == profile::RUNTIME || profile::dict_row(PROFILE) {
            self.hash3.is_empty()
        } else {
            profile::hash3_log_plus1(PROFILE) == 1
        }
    }

    #[inline(always)]
    fn p_hash3_mask(&self) -> usize {
        if PROFILE == profile::RUNTIME || profile::dict_row(PROFILE) {
            self.hash3.len() - 1
        } else {
            let p = profile::hash3_log_plus1(PROFILE);
            if p == 1 {
                0
            } else {
                (1usize << (p - 1)) - 1
            }
        }
    }

    #[inline(always)]
    fn p_bt_mask(&self) -> usize {
        if PROFILE == profile::RUNTIME {
            self.bt_mask
        } else {
            (1usize << profile::bt_log(PROFILE)) - 1
        }
    }

    #[inline(always)]
    fn p_ring_positions(&self) -> u64 {
        if PROFILE == profile::RUNTIME {
            (self.bt.len() / 2) as u64
        } else {
            1u64 << profile::bt_log(PROFILE)
        }
    }

    #[inline(always)]
    fn p_nb_compares(&self) -> usize {
        if PROFILE == profile::RUNTIME {
            self.nb_compares
        } else {
            1usize << profile::search_log(PROFILE)
        }
    }

    #[inline(always)]
    fn p_insert_compares(&self) -> usize {
        if PROFILE == profile::RUNTIME {
            self.insert_compares
        } else {
            1usize << profile::insert_log(PROFILE)
        }
    }

    #[inline(always)]
    fn p_sufficient_len(&self) -> usize {
        if PROFILE == profile::RUNTIME {
            self.sufficient_len
        } else {
            profile::sufficient_len(PROFILE) as usize
        }
    }

    #[inline(always)]
    fn p_strip_base(&self) -> u64 {
        if PROFILE == profile::RUNTIME {
            self.strip_base
        } else {
            0
        }
    }

    #[inline(always)]
    fn p_strip_lo(&self) -> u64 {
        if PROFILE == profile::RUNTIME {
            self.strip_lo
        } else {
            0
        }
    }

    /// Lowest absolute position usable as a candidate when scanning `pos`.
    #[inline]
    fn cand_floor(&self, pos: u64) -> u64 {
        pos.saturating_sub(self.max_window).max(self.win_base)
    }

    /// The admission floor at `pos`: the far-window tier below
    /// [`Self::strip_base`], no floor above. The strip itself is admitted
    /// densely: the sparse floor's byte price is the MT schedule's whole
    /// deficit on the real axis (see dev/perf mt-stream, R140).
    #[inline]
    fn admit_floor(&self, pos: u64) -> usize {
        if pos < self.p_strip_base() {
            FAR_ADMIT_STRIDE
        } else {
            0
        }
    }

    /// Resolve a table entry to an absolute candidate position in
    /// `[floor, pos)`; anything else ends the walk.
    #[inline]
    fn resolve(&self, entry: PackedPos, floor: u64, pos: u64) -> Option<u64> {
        if entry == EMPTY {
            return None;
        }
        let dist = (pos as u32)
            .wrapping_add(self.origin as u32)
            .wrapping_add(POS_BIAS)
            .wrapping_sub(entry.0);
        let cand = pos.wrapping_sub(dist as u64);
        (cand >= floor && cand < pos).then_some(cand)
    }

    /// [`Self::resolve`] with the scan position's stored form hoisted by
    /// the caller: `q` is `pack(pos).0`, computed once per walk, so each
    /// step drops the two adds the stored form otherwise rebuilds. Only
    /// [`Self::get_all_matches`]'s search walk uses this form — the
    /// insert walk's hoist measured positive on every opt-row shape
    /// (see the search site).
    #[inline]
    fn resolve_q(q: u32, entry: PackedPos, floor: u64, pos: u64) -> Option<u64> {
        if entry == EMPTY {
            return None;
        }
        let dist = q.wrapping_sub(entry.0);
        let cand = pos.wrapping_sub(dist as u64);
        (cand >= floor && cand < pos).then_some(cand)
    }

    /// Pack an absolute position into its stored entry form.
    #[inline(always)]
    fn pack(&self, pos: u64) -> PackedPos {
        PackedPos(
            (pos as u32)
                .wrapping_add(self.origin as u32)
                .wrapping_add(POS_BIAS),
        )
    }

    /// Base of `abs`'s ring slots (two u32 per position). The ring is
    /// keyed by the absolute position, not by the packed entry — the
    /// origin shifts the stored form off the ring key.
    #[inline(always)]
    fn ring_base(&self, abs: u64) -> usize {
        2 * (abs as usize & self.p_bt_mask())
    }

    #[inline(always)]
    fn hash_main(&self, idx: usize) -> usize {
        match self.p_mls() {
            3 => hash3_at(self.win, idx, self.p_table_log()),
            4 => hash4_at(self.win, idx, self.p_table_log()),
            _ => hash5_at(self.win, idx, self.p_table_log()),
        }
    }

    /// Hint the head cells the search at `idx + 4` will read. The parse
    /// and the fill advance almost position by position, a search is far
    /// shorter than a head-slot miss on the window-sized tables, and the
    /// bytes at `idx + 4` sit in cache on the sequential input stream, so
    /// the next-next hash is cheap to compute here while its cell load
    /// hides behind this position's own walk. Both table families are
    /// hinted on the mls-3 rows, whose searches read the 3-byte table
    /// too. Dropped at the block tail, where `idx + 4`'s hash bytes end
    /// past the block.
    #[inline(always)]
    fn prefetch_head_ahead(&self, idx: usize) {
        let ahead = idx + 4;
        let read = if self.p_mls() == 5 {
            8
        } else {
            4
        };
        if ahead + read > self.block_end_idx {
            return;
        }
        // SAFETY: both indices are log-masked below their table lengths,
        // and the hint never dereferences.
        unsafe {
            prefetch_l1(self.table.as_ptr().add(self.hash_main(ahead)));
            if self.p_min_match() == 3 && !self.p_hash3_empty() {
                let h3 = hash3_at(self.win, ahead, self.p_hash3_log()) & self.p_hash3_mask();
                prefetch_l1(self.hash3.as_ptr().add(h3));
            }
        }
    }

    /// Insert position `idx` into the tree in stored-entry distance space
    /// for the opt rows. The candidate keeps only its distance, so the loop
    /// carries no absolute candidate, window base or floor; the tree writes,
    /// candidate order, caps and return skip match the stock descent.
    #[inline(always)]
    fn insert_bt1_opt(&mut self, idx: usize) -> usize {
        let pos = self.win_base + idx as u64;
        let floor = self.cand_floor(pos);
        let max_d = (pos - floor) as u32;
        let h = self.hash_main(idx);
        self.prefetch_head_ahead(idx);
        let q = self.pack(pos).0;
        let head = self.table[h];
        let mut cand = if head == 0 {
            None
        } else {
            let d = q.wrapping_sub(head);
            (d.wrapping_sub(1) < max_d).then_some(d)
        };
        let mut common_smaller = 0usize;
        let mut common_larger = 0usize;
        let mut best_len = 8usize;
        let mut match_end_rel = 9i32;
        let mut nb = if PROFILE == profile::OPT17 {
            OPT17_FILL_BUDGET
        } else {
            self.p_insert_compares()
        };
        let bt_mask = self.p_bt_mask();
        let ring_positions = self.p_ring_positions();
        let ring_low = pos.min(ring_positions);
        let count_limit = self.block_end_idx.min(idx + OPT_NUM);
        let room = count_limit - idx;
        let own_low = q as usize & bt_mask;
        self.table[h] = PackedPos(q).slot();
        let mut smaller_open = true;
        let mut larger_open = true;
        // SAFETY: as the stock descent's block (see `get_all_matches`);
        // the ring slots are masked and the ordering reads stay in bounds.
        unsafe {
            let bt = self.bt.as_mut_ptr();
            let cur = self.win.as_ptr().add(idx);
            let win_len = self.win.len();
            debug_assert!(2 * own_low + 1 < self.bt.len());
            let own = bt.add(2 * own_low);
            let mut smaller: *mut u32 = own;
            let mut larger: *mut u32 = own.add(1);
            while let Some(dd) = cand {
                if nb == 0 {
                    break;
                }
                nb -= 1;
                let d = dd as usize;
                let cand_ptr = cur.sub(d);
                let start = common_smaller.min(common_larger);
                let entry = q.wrapping_sub(dd);
                let ca_low = entry as usize & bt_mask;
                debug_assert!(2 * ca_low + 1 < self.bt.len());
                let node = bt.add(2 * ca_low);
                let (low_entry, high_entry) = (*node, *node.add(1));
                prefetch_child_nodes_entry(bt, bt_mask, low_entry, high_entry);
                let (ml, below) = compare_from_opt(cur, cand_ptr, start, room);
                #[cfg(feature = "job_trace")]
                super::job_trace::add_cmp(ml);
                if ml > best_len {
                    best_len = ml;
                    let rel = ml as i32 - dd as i32;
                    if rel > match_end_rel {
                        match_end_rel = rel;
                    }
                }
                if ml >= room {
                    break;
                }
                debug_assert!(idx - d + ml < win_len && idx + ml < win_len);
                if below {
                    *smaller = entry;
                    common_smaller = ml;
                    if dd as u64 >= ring_low {
                        smaller_open = false;
                        break;
                    }
                    smaller = node.add(1);
                    let e = *node.add(1);
                    cand = if e == 0 {
                        None
                    } else {
                        let d2 = q.wrapping_sub(e);
                        (d2.wrapping_sub(1) < max_d).then_some(d2)
                    };
                } else {
                    *larger = entry;
                    common_larger = ml;
                    if dd as u64 >= ring_low {
                        larger_open = false;
                        break;
                    }
                    larger = node;
                    let e = *node;
                    cand = if e == 0 {
                        None
                    } else {
                        let d2 = q.wrapping_sub(e);
                        (d2.wrapping_sub(1) < max_d).then_some(d2)
                    };
                }
            }
            if smaller_open {
                *smaller = EMPTY.slot();
            }
            if larger_open {
                *larger = EMPTY.slot();
            }
        }
        let positions = if best_len > 384 {
            (best_len - 384).min(192)
        } else {
            0
        };
        let match_skip = if match_end_rel > 9 {
            (match_end_rel - 8) as usize
        } else {
            1
        };
        positions.max(match_skip)
    }

    /// Insert position `idx` into the tree, threading its node among up to
    /// `nb_compares` candidates. Returns how many following positions the
    /// caller may skip (indexing the interior of long matches is redundant).
    /// `LONG` selects the compare form (see [`count_from_long`]): the strip
    /// crossing's descent budget runs at SIMD speed once a compare passes
    /// the kernel's switch point, every other fill keeps the stock scalar
    /// loop (both forms are pure window functions).
    fn insert_bt1<const LONG: bool>(&mut self, idx: usize) -> usize {
        if profile::distance_tree(PROFILE) {
            return self.insert_bt1_opt(idx);
        }
        let pos = self.win_base + idx as u64;
        let floor = self.cand_floor(pos);
        let h = self.hash_main(idx);
        self.prefetch_head_ahead(idx);
        let mut cand = self.resolve(PackedPos::from_slot(self.table[h]), floor, pos);
        let mut common_smaller = 0usize;
        let mut common_larger = 0usize;
        let mut best_len = 8usize;
        let mut match_end = pos + 9;
        let mut nb = self.p_insert_compares();
        let bt_low = pos.saturating_sub(self.p_ring_positions());
        // Insert-side counts cap at the DP window: the parser can only
        // exploit matches up to OPT_NUM positions, so a longer common prefix
        // cannot improve the tree's usefulness here. Without the cap,
        // re-filling a region the parser skipped (match interiors at far
        // offsets) re-counts hundreds of KB per candidate against stale
        // heads. Search-side counts stay exact; a cap hit breaks the walk
        // with the same "equal tail" semantics as the block-end hit.
        let count_limit = self.block_end_idx.min(idx + OPT_NUM);
        self.table[h] = self.pack(pos).slot();
        // The trailing EMPTY stores are suppressed when the walk stopped on
        // the ring floor: that slot holds the freshly threaded link.
        let mut smaller_open = true;
        let mut larger_open = true;
        // SAFETY: as the search walk's block (see `get_all_matches`);
        // the ordering byte reads stay under `count_limit` <= block_end_idx.
        unsafe {
            let bt = self.bt.as_mut_ptr();
            let win = self.win;
            debug_assert!(self.ring_base(pos) + 1 < self.bt.len());
            let own = bt.add(self.ring_base(pos));
            let mut smaller: *mut u32 = own;
            let mut larger: *mut u32 = own.add(1);
            while let Some(ca) = cand {
                if nb == 0 {
                    break;
                }
                nb -= 1;
                let cidx = (ca - self.win_base) as usize;
                let start = common_smaller.min(common_larger);
                debug_assert!(self.ring_base(ca) + 1 < self.bt.len());
                // The child-link address is ready under the count's
                // latency (libzstd computes `nextPtr` before `ZSTD_count`).
                let node = bt.add(self.ring_base(ca));
                let (ml, below) = compare_from::<LONG>(win, idx, cidx, start, count_limit);
                // The trace build records the compare like `dubt::count` does,
                // so the opt rows' tree volume lands in the same counter.
                #[cfg(feature = "job_trace")]
                super::job_trace::add_cmp(ml);
                if ml > best_len {
                    best_len = ml;
                    if ca + ml as u64 > match_end {
                        match_end = ca + ml as u64;
                    }
                }
                // An equal tail cannot order the candidate; stop to keep the
                // tree consistent. A cap hit is just as unordered.
                if idx + ml >= count_limit {
                    break;
                }
                debug_assert!(cidx + ml < win.len() && idx + ml < win.len());
                let cand_below = match below {
                    Some(b) => b,
                    None => *win.get_unchecked(cidx + ml) < *win.get_unchecked(idx + ml),
                };
                if cand_below {
                    *smaller = self.pack(ca).slot();
                    common_smaller = ml;
                    if ca <= bt_low {
                        smaller_open = false;
                        break;
                    }
                    smaller = node.add(1);
                    cand = self.resolve(PackedPos::from_slot(*node.add(1)), floor, pos);
                } else {
                    *larger = self.pack(ca).slot();
                    common_larger = ml;
                    if ca <= bt_low {
                        larger_open = false;
                        break;
                    }
                    larger = node;
                    cand = self.resolve(PackedPos::from_slot(*node), floor, pos);
                }
            }
            if smaller_open {
                *smaller = EMPTY.slot();
            }
            if larger_open {
                *larger = EMPTY.slot();
            }
        }
        let positions = if best_len > 384 {
            (best_len - 384).min(192)
        } else {
            0
        };
        positions.max((match_end - (pos + 8)) as usize)
    }

    /// Fill the tree with every position in `[next_update, target)`.
    pub(crate) fn update_tree(&mut self, target_idx: usize) {
        let _ = self.fill_sweep::<false>(target_idx);
    }

    /// [`Self::update_tree`] for the dictionary seed fill: returns the fill
    /// loop's next insert position and leaves `next_update` there. A long
    /// match's skip can carry the loop past `target`, and a deferred fill
    /// must resume on that skip lattice instead of re-inserting a match
    /// interior below the resumed cursor.
    #[cfg(feature = "std")]
    fn update_tree_seed(&mut self, target_idx: usize) -> usize {
        let cursor = self.fill_sweep::<false>(target_idx);
        debug_assert!(cursor >= target_idx);
        *self.next_update = self.win_base + cursor as u64;
        cursor
    }

    /// The strip parse's crossing sweep, run ahead of the parse loop (see
    /// `run_once_impl`'s arm): the same one-sweep fill [`Self::update_tree`]
    /// would perform at the block's first search, with the insert
    /// descents on the long compare form — a freshly filled, shallow tree
    /// pays the multi-KiB twin compares of the strip's duplicated regions,
    /// the regime the frame-continuous parse's prefix-bounded descents
    /// never enter. Byte-identical to the stock crossing by construction:
    /// the same inserts in the same ascending order under the same
    /// admission floor and count caps, and both compare forms are pure
    /// window functions.
    pub(crate) fn update_tree_strip(&mut self, target_idx: usize) {
        let _ = self.fill_sweep::<true>(target_idx);
    }

    /// Head-slot-only fill over the adopted strip's older reach
    /// `[strip_lo, strip_base)` at [`REACH_HEAD_STRIDE`], without ring
    /// writes. The dense tail fill rewrites this band's ring slots before
    /// any parse search runs, so these positions only root descents.
    fn fill_reach_heads(&mut self, start: usize, end: usize) {
        let log = self.p_table_log();
        let win = self.win;
        let bias = (self.origin as u32).wrapping_add(POS_BIAS);
        let mut idx = start;
        let mut pos = self.win_base + start as u64;
        let stride = REACH_HEAD_STRIDE;
        // SAFETY: idx < end <= target_idx and fill_sweep's
        // `target_idx + HASH_READ <= block_end_idx <= win.len()` bound the
        // hash reads; `table` masks to `table_log` bits.
        unsafe {
            match self.p_mls() {
                3 => {
                    while idx < end {
                        let h = hash3_at(win, idx, log);
                        *self.table.get_unchecked_mut(h) = (pos as u32).wrapping_add(bias);
                        idx += stride;
                        pos += stride as u64;
                    }
                },
                4 => {
                    while idx < end {
                        let h = hash4_at(win, idx, log);
                        *self.table.get_unchecked_mut(h) = (pos as u32).wrapping_add(bias);
                        idx += stride;
                        pos += stride as u64;
                    }
                },
                _ => {
                    while idx < end {
                        let h = hash5_at(win, idx, log);
                        *self.table.get_unchecked_mut(h) = (pos as u32).wrapping_add(bias);
                        idx += stride;
                        pos += stride as u64;
                    }
                },
            }
        }
    }

    /// The one-sweep ascending fill both entries run: insert every
    /// admitted position in `[next_update, target)` under
    /// [`Self::admit_floor`], starting from the match window's floor —
    /// positions below it can never resolve as candidates (`resolve`
    /// rejects them) nor be threaded into the ring (`bt_low` drops them),
    /// and a block the incompressibility gate skipped leaves
    /// `next_update` behind by up to the whole streak. The sweep crosses
    /// its whole span inside this one call — ascending inserts only: the
    /// ring and the prefix carries require the sweep to finish before the
    /// parse's own inserts begin. `LONG` selects the insert descents'
    /// compare form (see [`count_from_long`]).
    fn fill_sweep<const LONG: bool>(&mut self, target_idx: usize) -> usize {
        debug_assert!(target_idx + HASH_READ <= self.block_end_idx);
        let target_abs = self.win_base + target_idx as u64;
        let fill_floor = target_abs.saturating_sub(self.max_window);
        let mut idx =
            ((*self.next_update).max(self.win_base).max(fill_floor) - self.win_base) as usize;
        #[cfg(feature = "job_trace")]
        let trace = {
            let from = idx;
            super::job_trace::fill_start((target_idx - from) as u64).map(|start| {
                // The opt rows' job fills start mid-window (the tail-half
                // bound), so the strip/lag split is size-based.
                let bytes = (target_idx - from) as u64;
                (start, bytes >= super::job_trace::STRIP_MIN_BYTES, bytes)
            })
        };
        if self.p_strip_base().saturating_sub(self.p_strip_lo()) >= self.p_ring_positions() {
            let lo_idx = self.p_strip_lo().saturating_sub(self.win_base) as usize;
            let end = target_idx.min(self.p_strip_base().saturating_sub(self.win_base) as usize);
            while idx < target_idx && idx < lo_idx {
                let forward = self
                    .insert_bt1::<LONG>(idx)
                    .max(self.admit_floor(self.win_base + idx as u64))
                    .max(1);
                idx += forward;
            }
            if idx < end {
                self.fill_reach_heads(idx, end);
                idx = end;
            }
        }
        while idx < target_idx {
            // The far-window tier drops the positions between admitted
            // nodes (see [`Self::admit_floor`]).
            let forward = self
                .insert_bt1::<LONG>(idx)
                .max(self.admit_floor(self.win_base + idx as u64))
                .max(1);
            idx += forward;
        }
        #[cfg(feature = "job_trace")]
        if let Some((start, at_base, bytes)) = trace {
            super::job_trace::add_fill(start, at_base, bytes);
        }
        *self.next_update = self.win_base + target_idx as u64;
        idx
    }

    /// Fill `hash3` up to `idx` and return its newest occupant
    /// (`ZSTD_insertAndFindFirstIndexHash3`).
    fn find_hash3(&mut self, idx: usize, cursor: &mut u64) -> Option<u64> {
        debug_assert!(idx + HASH_READ <= self.block_end_idx);
        let target = self.win_base + idx as u64;
        let mut p = (*cursor).max(self.win_base);
        let mask = self.p_hash3_mask();
        #[cfg(feature = "job_trace")]
        let trace = super::job_trace::fill_start(target - p).map(|start| (start, target - p));
        // SAFETY: p is a live window position; the hash masks to the table.
        unsafe {
            while p < target {
                let h = hash3_at(self.win, (p - self.win_base) as usize, self.p_hash3_log()) & mask;
                *self.hash3.get_unchecked_mut(h) = self.pack(p).slot();
                p += 1;
            }
        }
        #[cfg(feature = "job_trace")]
        if let Some((start, bytes)) = trace {
            super::job_trace::add_hash3(start, bytes);
        }
        *cursor = target;
        let h = hash3_at(self.win, idx, self.p_hash3_log()) & mask;
        self.resolve(PackedPos::from_slot(self.hash3[h]), 0, target)
    }

    /// Fill `hash3` over `[win_base, target)` without probing -- the
    /// dict-seed prefix prefill, mirroring [`Self::update_tree`]'s eager
    /// range for the 3-byte table (see `seed_dict_tree`).
    #[cfg(feature = "std")]
    fn prefill_hash3(&mut self, target: usize) {
        if self.p_hash3_empty() {
            return;
        }
        let mask = self.p_hash3_mask();
        // SAFETY: p is a live window position; the hash masks to the table.
        unsafe {
            for p in 0..target {
                let h = hash3_at(self.win, p, self.p_hash3_log()) & mask;
                *self.hash3.get_unchecked_mut(h) = self.pack(self.win_base + p as u64).slot();
            }
        }
    }

    /// Collect every candidate at `idx` whose length strictly improves on the
    /// previous one, repcodes first (`ZSTD_insertBtAndGetAllMatches`).
    /// Returns the match count; `length_to_beat` starts at `min_match`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn get_all_matches(
        &mut self,
        matches: &mut [Match],
        idx: usize,
        rep: &[u32; 3],
        ll0: u32,
        length_to_beat: usize,
        next_update3: &mut u64,
        rep_gated: bool,
    ) -> usize {
        debug_assert!(idx + HASH_READ <= self.block_end_idx);
        let pos = self.win_base + idx as u64;
        let floor = self.cand_floor(pos);
        let mut best_len = length_to_beat - 1;
        let mut mnum = 0usize;

        // Hash and head read hoisted above the rep/hash3 phases: a rep hit
        // runs a long equal-run count loop, and uops enter the ROB in
        // program order — left below, the tree entry load waits for the
        // loop to drain before it can issue. Nothing writes `table` between
        // here and the head write below (the rep and hash3 phases touch
        // only the hash3 table and locals), so the early value is identical.
        let h = self.hash_main(idx);
        let head = self.table[h];
        self.prefetch_head_ahead(idx);

        // Repeated-offset candidates (the cheapest offsets to encode).
        if !rep_gated {
            for rep_code in ll0..3 + ll0 {
                let rep_offset = if rep_code == 3 {
                    rep[0].saturating_sub(1)
                } else {
                    rep[rep_code as usize]
                };
                let Some(cand_abs) = pos.checked_sub(rep_offset as u64) else {
                    continue;
                };
                if rep_offset == 0 || cand_abs < floor {
                    continue;
                }
                let cand = (cand_abs - self.win_base) as usize;
                // `ZSTD_readMINMATCH`: for width 3 both sides compare their
                // first three bytes (the low 24 bits of the u32 read).
                let hit = if self.p_min_match() == 3 {
                    hit3(self.win, cand, idx)
                } else {
                    read4(self.win, cand) == read4(self.win, idx)
                };
                if hit {
                    let rep_len =
                        count_from(self.win, idx, cand, self.p_min_match(), self.block_end_idx);
                    if rep_len > best_len {
                        matches[mnum] = Match {
                            off: rep_code - ll0 + 1,
                            len: rep_len as u32,
                        };
                        mnum += 1;
                        best_len = rep_len;
                        if rep_len > self.p_sufficient_len() || idx + rep_len >= self.block_end_idx
                        {
                            return mnum;
                        }
                    }
                }
            }
        }

        // Small-match table (Ultra's min_match == 3 only).
        if self.p_min_match() == 3
            && best_len < 3
            && !self.p_hash3_empty()
            && let Some(cand_abs) = self.find_hash3(idx, next_update3)
            && cand_abs >= floor
            && pos - cand_abs < (1 << 18)
        {
            let cand = (cand_abs - self.win_base) as usize;
            let mlen = count_from(self.win, idx, cand, 0, self.block_end_idx);
            if mlen >= 3 {
                matches[mnum] = Match {
                    off: (pos - cand_abs + 3) as u32,
                    len: mlen as u32,
                };
                mnum += 1;
                best_len = mlen;
                if mlen > self.p_sufficient_len() || idx + mlen >= self.block_end_idx {
                    *self.next_update = pos + 1;
                    return mnum;
                }
            }
        }
        // Opt rows walk in stored-entry distance space with child line hints.
        if profile::distance_tree(PROFILE) {
            let q = self.pack(pos).0;
            let max_d = (pos - floor) as u32;
            let mut cand = if head == 0 {
                None
            } else {
                let d = q.wrapping_sub(head);
                (d.wrapping_sub(1) < max_d).then_some(d)
            };
            let (mut common_smaller, mut common_larger) = (0usize, 0usize);
            let mut match_end_rel = 9i32;
            let mut nb = self.p_nb_compares();
            let bt_mask = self.p_bt_mask();
            let ring_low = pos.min(self.p_ring_positions());
            let room = self.block_end_idx - idx;
            let idx_q = (idx as u32).wrapping_sub(q);
            let win_ptr = self.win.as_ptr();
            let own_low = q as usize & bt_mask;
            self.table[h] = PackedPos(q).slot();
            let (mut smaller_open, mut larger_open) = (true, true);
            // SAFETY: as the stock tree walk's block: ring slots masked,
            // ordering reads under the break, matches capped by the
            // increasing best_len ladder.
            unsafe {
                let bt = self.bt.as_mut_ptr();
                let cur = win_ptr.add(idx);
                let win_len = self.win.len();
                let matches_p = matches.as_mut_ptr();
                debug_assert!(2 * own_low + 1 < self.bt.len());
                let own = bt.add(2 * own_low);
                let mut smaller: *mut u32 = own;
                let mut larger: *mut u32 = own.add(1);
                while let Some(dd) = cand {
                    if nb == 0 {
                        break;
                    }
                    nb -= 1;
                    let d = dd as usize;
                    let cand_ptr = cur.sub(d);
                    let start = common_smaller.min(common_larger);
                    let entry = q.wrapping_sub(dd);
                    let ca_low = entry as usize & bt_mask;
                    debug_assert!(2 * ca_low + 1 < self.bt.len());
                    let node = bt.add(2 * ca_low);
                    let (low_entry, high_entry) = (*node, *node.add(1));
                    prefetch_child_nodes_entry(bt, bt_mask, low_entry, high_entry);
                    prefetch_child_windows(win_ptr, idx_q, low_entry, high_entry);
                    let (ml, below) = compare_from_opt(cur, cand_ptr, start, room);
                    #[cfg(feature = "job_trace")]
                    super::job_trace::add_cmp(ml);
                    if ml > best_len {
                        best_len = ml;
                        let rel = ml as i32 - dd as i32;
                        if rel > match_end_rel {
                            match_end_rel = rel;
                        }
                        debug_assert!(mnum < matches.len());
                        *matches_p.add(mnum) = Match {
                            off: dd + 3,
                            len: ml as u32,
                        };
                        mnum += 1;
                        if ml > OPT_NUM || ml >= room {
                            break;
                        }
                    }
                    if ml >= room {
                        break;
                    }
                    debug_assert!(idx - d + ml < win_len && idx + ml < win_len);
                    if below {
                        *smaller = entry;
                        common_smaller = ml;
                        if dd as u64 >= ring_low {
                            smaller_open = false;
                            break;
                        }
                        smaller = node.add(1);
                        let e = *node.add(1);
                        cand = if e == 0 {
                            None
                        } else {
                            let d2 = q.wrapping_sub(e);
                            (d2.wrapping_sub(1) < max_d).then_some(d2)
                        };
                    } else {
                        *larger = entry;
                        common_larger = ml;
                        if dd as u64 >= ring_low {
                            larger_open = false;
                            break;
                        }
                        larger = node;
                        let e = *node;
                        cand = if e == 0 {
                            None
                        } else {
                            let d2 = q.wrapping_sub(e);
                            (d2.wrapping_sub(1) < max_d).then_some(d2)
                        };
                    }
                }
                if smaller_open {
                    *smaller = EMPTY.slot();
                }
                if larger_open {
                    *larger = EMPTY.slot();
                }
            }
            *self.next_update = self.win_base + idx as u64 + (match_end_rel - 8) as u64;
            return mnum;
        }

        // Tree search. The stored form `q` is hoisted per call so each
        // step's resolve drops its two adds; the Option-driven walk shape
        // stays (the raw-slot drive with the fused admission re-rolls the
        // descent's register allocation: json ultra +2.5% Ir, measured
        // twice), and `insert_bt1` keeps the plain resolve (its hoist
        // regressed every opt-row shape by +0.1 to +0.4% Ir).
        let q = self.pack(pos).0;
        let mut cand = Self::resolve_q(q, PackedPos::from_slot(head), floor, pos);
        let mut common_smaller = 0usize;
        let mut common_larger = 0usize;
        let mut match_end = pos + 9;
        let mut nb = self.p_nb_compares();
        let bt_low = pos.saturating_sub(self.p_ring_positions());
        self.table[h] = self.pack(pos).slot();
        // The trailing EMPTY stores are suppressed when the walk stopped on
        // the ring floor (see `insert_bt1`).
        let mut smaller_open = true;
        let mut larger_open = true;
        // SAFETY: ring slots are masked by construction (debug-pinned at
        // each raw site); the ordering byte reads stay inside the block
        // (the equal-tail break precedes them, and block_end_idx <=
        // win.len()); `mnum` is capped by the strictly-increasing best_len
        // ladder, far below the OPT_SIZE scratch (debug-pinned).
        unsafe {
            let bt = self.bt.as_mut_ptr();
            let win = self.win;
            let matches_p = matches.as_mut_ptr();
            debug_assert!(self.ring_base(pos) + 1 < self.bt.len());
            let own = bt.add(self.ring_base(pos));
            let mut smaller: *mut u32 = own;
            let mut larger: *mut u32 = own.add(1);
            while let Some(ca) = cand {
                if nb == 0 {
                    break;
                }
                nb -= 1;
                let cidx = (ca - self.win_base) as usize;
                let start = common_smaller.min(common_larger);
                debug_assert!(self.ring_base(ca) + 1 < self.bt.len());
                // The child-link address is ready under the count's
                // latency (libzstd computes `nextPtr` before `ZSTD_count`).
                let node = bt.add(self.ring_base(ca));
                // The pair load names both children before the compare.
                let (low_entry, high_entry) = (*node, *node.add(1));
                prefetch_child_nodes(bt, self.p_bt_mask(), q, pos, low_entry, high_entry);
                let (ml, below) = compare_from::<false>(win, idx, cidx, start, self.block_end_idx);
                // Trace recording as at the rep sites above.
                #[cfg(feature = "job_trace")]
                super::job_trace::add_cmp(ml);
                if ml > best_len {
                    if ca + ml as u64 > match_end {
                        match_end = ca + ml as u64;
                    }
                    best_len = ml;
                    debug_assert!(mnum < matches.len());
                    *matches_p.add(mnum) = Match {
                        off: (pos - ca + 3) as u32,
                        len: ml as u32,
                    };
                    mnum += 1;
                    if ml > OPT_NUM || idx + ml >= self.block_end_idx {
                        break;
                    }
                }
                if idx + ml >= self.block_end_idx {
                    break;
                }
                debug_assert!(cidx + ml < win.len() && idx + ml < win.len());
                let cand_below = match below {
                    Some(b) => b,
                    None => *win.get_unchecked(cidx + ml) < *win.get_unchecked(idx + ml),
                };
                if cand_below {
                    *smaller = self.pack(ca).slot();
                    common_smaller = ml;
                    if ca <= bt_low {
                        smaller_open = false;
                        break;
                    }
                    smaller = node.add(1);
                    cand = Self::resolve_q(q, PackedPos::from_slot(high_entry), floor, pos);
                } else {
                    *larger = self.pack(ca).slot();
                    common_larger = ml;
                    if ca <= bt_low {
                        larger_open = false;
                        break;
                    }
                    larger = node;
                    cand = Self::resolve_q(q, PackedPos::from_slot(low_entry), floor, pos);
                }
            }
            if smaller_open {
                *smaller = EMPTY.slot();
            }
            if larger_open {
                *larger = EMPTY.slot();
            }
        }
        // Skip re-indexing the interior of long repetitive stretches.
        *self.next_update = match_end - 8;
        mnum
    }
}

/// Stock ladder knob tuple -> compile-time profile; `RUNTIME` for every
/// other geometry.
fn stock_profile<const ULTRA: bool>(knobs: &OptKnobs) -> u32 {
    if knobs.ultra != ULTRA || knobs.pays_gate {
        return profile::RUNTIME;
    }
    match (
        knobs.search_log,
        knobs.insert_log,
        knobs.sufficient_len,
        knobs.min_match,
        knobs.mls,
        knobs.bt_log,
        knobs.hash3_log,
    ) {
        (5, 4, 48, 4, 4, 22, 0) => profile::OPT16,
        (5, 4, 64, 4, 4, 22, 0) => profile::OPT17,
        (6, 6, 64, 3, 3, 23, 17) => profile::ULTRA18,
        (7, 7, 256, 3, 3, 23, 17) => profile::ULTRA19,
        (7, 7, 512, 3, 3, 24, 17) => profile::ULTRA21,
        (8, 8, 999, 3, 3, 24, 17) => profile::ULTRA22,
        _ => profile::RUNTIME,
    }
}

/// Small-payload dictionary row knob tuple -> compile-time profile;
/// `RUNTIME` for every other dictionary geometry. Only the dict row's
/// `small_dict_opt_row` knobs (ultra prices, searchLength 3, targetLength
/// 999, H14/H15 over the C15 ring) qualify; the hash3 log follows the
/// clamped window and stays runtime.
fn dict_profile(knobs: &OptKnobs, table_len: usize, bt_len: usize, hash3_len: usize) -> u32 {
    if !knobs.ultra
        || knobs.pays_gate
        || knobs.insert_log != knobs.search_log
        || knobs.sufficient_len != 999
        || knobs.min_match != 3
        || knobs.mls != 3
        || knobs.bt_log != 15
        || knobs.hash3_log == 0
        || hash3_len != 1usize << knobs.hash3_log
    {
        return profile::RUNTIME;
    }
    let p = match (knobs.search_log, table_len) {
        (4, t) if t == 1 << 14 => profile::DICT14_S4,
        (5, t) if t == 1 << 14 => profile::DICT14_S5,
        (5, t) if t == 1 << 15 => profile::DICT15_S5,
        (6, t) if t == 1 << 15 => profile::DICT15_S6,
        (7, t) if t == 1 << 15 => profile::DICT15_S7,
        (8, t) if t == 1 << 15 => profile::DICT15_S8,
        (9, t) if t == 1 << 15 => profile::DICT15_S9,
        (10, t) if t == 1 << 15 => profile::DICT15_S10,
        _ => return profile::RUNTIME,
    };
    if bt_len == 2usize << profile::bt_log(p) {
        p
    } else {
        profile::RUNTIME
    }
}

/// Whether the runtime tables have the geometry the profile constants
/// assume.
fn profile_geometry_matches(p: u32, table_len: usize, bt_len: usize, hash3_len: usize) -> bool {
    let hlog = profile::table_log(p);
    let btlog = profile::bt_log(p);
    let h3 = profile::hash3_log_plus1(p);
    let want_h3 = if h3 > 1 {
        1usize << (h3 - 1)
    } else {
        0
    };
    table_len == 1usize << hlog && bt_len == 2usize << btlog && hash3_len == want_h3
}

/// Select the compile-time profile for one block, or `RUNTIME`. MT job
/// strips keep the runtime body; dictionary frames take the small-dict row
/// profile when their geometry matches, and the runtime body otherwise.
fn select_profile<const ULTRA: bool>(
    knobs: &OptKnobs,
    strip_top: u64,
    strip_base: u64,
    dict_prefix: bool,
    table_len: usize,
    bt_len: usize,
    hash3_len: usize,
) -> u32 {
    if strip_top != 0 || strip_base != 0 {
        return profile::RUNTIME;
    }
    if dict_prefix {
        return dict_profile(knobs, table_len, bt_len, hash3_len);
    }
    let p = stock_profile::<ULTRA>(knobs);
    if p == profile::RUNTIME || !profile_geometry_matches(p, table_len, bt_len, hash3_len) {
        return profile::RUNTIME;
    }
    p
}

/// One full block parse. Sequences append to `literals`/`seqs` exactly like
/// the other strategies; `rep` and `rep_pending` follow the emitted stream.
/// `ldm_seqs` are this block's long-distance candidates (empty when LDM is
/// not armed); the ultra seeding parse consumes the same set — its spans are
/// absolute, so a job-boundary seed (whose span precedes the block) simply
/// never reaches them. `clamp_lag` gates the fill-lag clamp below (true on
/// the alphabet-gated population: LDM armed, then disabled by the first
/// block's alphabet check). Returns whether any LDM candidate out-lengthed
/// the tree's best (the quiet latch's "won" signal).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_block<const ULTRA: bool>(
    knobs: &OptKnobs,
    win: &[u8],
    win_base: u64,
    block_start: u64,
    block_end: u64,
    max_window: u64,
    strip_top: u64,
    strip_base: u64,
    strip_lo: u64,
    ldm_seqs: &[LdmSeq],
    origin: &mut u64,
    table: &mut [u32],
    bt: &mut [u32],
    hash3: &mut [u32],
    next_update: &mut u64,
    state: &mut OptState,
    scratch: &mut OptScratch,
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
    clamp_lag: bool,
    dict_prefix: bool,
) -> bool {
    let block_len = (block_end - block_start) as usize;
    let profile_id = select_profile::<ULTRA>(
        knobs,
        strip_top,
        strip_base,
        dict_prefix,
        table.len(),
        bt.len(),
        hash3.len(),
    );
    // Seed statistics with a throwaway parse before the first real parse of
    // a fresh state (`ZSTD_initStats_ultra`, which libzstd gates to btultra2).
    // At the frame start the seed is the first block itself. At a
    // multithreaded job boundary the seed is the strip tail preceding the
    // job, parsed as a self-contained frame: prices shape the DP's parse and
    // the parse updates the prices, so a job starting from the baseline
    // tables locks into the near-offset/ll0 basin for its whole run — seeding
    // must reproduce the empty-window frame start whose parse shape the
    // prices then reinforce (seeding with the strip reachable recovers none
    // of the boundary loss; see dev/negative.md). Both weight models pay the
    // basin: armed at the opt row's job heads it reads 0.44 to 0.64 percent
    // of frame at jsonreal's stream cells and nothing at textreal (see
    // dev/perf mt-stream, R140).
    // libzstd gates `ZSTD_initStats_ultra` off whenever a dictionary is
    // loaded (`ms->window.dictLimit == ms->window.lowLimit`): a dictionary
    // frame's first-block prices come from the dictionary's own entropy
    // tables instead (see `OptState::seed_from_dict_tables`), so the seed
    // parse stands down there entirely.
    // The ultra rows seed the frame start too (their stock form); the opt
    // rows seed only where a strip was adopted, so the frame-continuous
    // parse keeps its bytes.
    if (ULTRA || strip_top > 0)
        && !dict_prefix
        && state.lit_length_sum == 0
        && block_len > PREDEF_THRESHOLD
    {
        let frame_start = block_start == 0;
        let seed_start = if frame_start {
            block_start
        } else {
            block_start.saturating_sub(SEED_SPAN).max(win_base)
        };
        let seed_end = if frame_start {
            block_end
        } else {
            block_start
        };
        if seed_end - seed_start > PREDEF_THRESHOLD as u64 {
            // The seed parse stages its literals into the same buffer as the
            // real block, whose reserve (`start_matching_codes`) covers only
            // the block's span. A job whose first block is shorter than the
            // seed span (a tail job) leaves that reserve below the seed's
            // staged bytes, and `push_seq_packed`'s 8-byte literal stores run
            // past the Vec. Establish the seed span's own reserve here.
            literals.reserve((seed_end - seed_start) as usize + 8);
            let saved_rep = *rep;
            let saved_pending = *rep_pending;
            // Re-base the window slice to the span so candidates and fills
            // clamp to the span itself (the empty-window frame start).
            let seed_win = &win[(seed_start - win_base) as usize..];
            let seed_win_base = if frame_start {
                win_base
            } else {
                seed_start
            };
            #[cfg(feature = "job_trace")]
            let trace_seed = std::time::Instant::now();
            let _ = if ULTRA {
                run_once_profile_ultra(
                    profile_id,
                    knobs,
                    seed_win,
                    seed_win_base,
                    seed_start,
                    seed_end,
                    max_window,
                    seed_win_base,
                    seed_win_base,
                    seed_win_base,
                    ldm_seqs,
                    *origin,
                    table,
                    bt,
                    hash3,
                    next_update,
                    state,
                    scratch,
                    rep,
                    rep_pending,
                    literals,
                    seqs,
                )
            } else {
                run_once_profile_opt(
                    profile_id,
                    knobs,
                    seed_win,
                    seed_win_base,
                    seed_start,
                    seed_end,
                    max_window,
                    seed_win_base,
                    seed_win_base,
                    seed_win_base,
                    ldm_seqs,
                    *origin,
                    table,
                    bt,
                    hash3,
                    next_update,
                    state,
                    scratch,
                    rep,
                    rep_pending,
                    literals,
                    seqs,
                )
            };
            #[cfg(feature = "job_trace")]
            super::job_trace::add_seed(trace_seed);
            *rep = saved_rep;
            *rep_pending = saved_pending;
            literals.clear();
            seqs.clear();
            if frame_start {
                // Drop the pass-1 tree (libzstd rewinds its window limits
                // instead; advancing the origin achieves the same
                // invalidation for free — every pass-1 entry now rebuilds
                // below the window floor).
                *origin += block_end + 1;
                *next_update = block_start;
            } else {
                // The isolated seed left the strip unindexed and its own
                // span threaded; rewind the fill cursor so the real parse
                // rebuilds the strip chain (re-inserting the seed span is
                // benign: the head rejects the duplicate position).
                *next_update = win_base;
            }
        }
    }
    let won = if ULTRA {
        run_once_profile_ultra(
            profile_id,
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            *origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        )
    } else {
        run_once_profile_opt(
            profile_id,
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            *origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        )
    };
    // libzstd `ZSTD_buildSeqStore`'s "limited update after a very long
    // match": the last improving candidate's end can leave `next_update`
    // lagging far behind the parse (on block-tiled data, one full block
    // per block), and the next block would re-index that whole stretch
    // through the tree at full compare depth. Cap the carry-over at 192
    // positions and skip the fill for the rest. C applies this
    // unconditionally; here it runs only on the alphabet-gated population
    // — where a far class is in play (LDM armed, or a window too small to
    // arm) the lagged region's in-domain candidates measurably pay
    // (dll100 −0.65%, dll16 −0.28% under the unconditional form), while
    // on the gated shapes the clamp proved output-neutral everywhere.
    // Not applied to the seeding parse above either: its cursor is reset
    // right after (C's `initStats_ultra` likewise bypasses
    // `buildSeqStore`).
    if clamp_lag && block_end > *next_update + 384 {
        *next_update = block_end - (block_end - *next_update - 384).min(192);
    }
    won
}

/// The dictionary seed-time tree machinery for the opt rows (the R58
/// seed-image fill; `win` is the freshly seeded window -- dictionary
/// content alone, `win.len() == pos`, `win_base == 0`, `next_update == 0`,
/// tables already canonicalized to zero): thread the fill prefix up to the
/// tail boundary computed by [`suffix_repeat_len`]. The statistics parse
/// libzstd seeds a dictionary frame's prices from is the dictionary's own
/// entropy tables (`ZSTD_rescaleFreqs`' dictionary branch; see
/// `OptState::seed_from_dict_tables`), never a replay parse, so this fill
/// carries no statistics side effect.
///
/// Byte-exactness vs the lazy frame fill (the seed image's restore contract):
/// - The fill re-inserts positions in ascending order with the dict-only count caps `min(win.len(),
///   idx + OPT_NUM)`. A tail position in `[len - OPT_NUM, len)` can observe payload bytes only when
///   a candidate matches its whole remaining dictionary suffix, which requires that suffix to occur
///   earlier in the dictionary; the last `HASH_READ` positions read payload bytes in their hashes.
///   The fill therefore stops at `len - min(OPT_NUM, max(suffix_repeat_len, HASH_READ))`, all
///   earlier positions diverge inside the dictionary and fill identically. The cursor keeps the
///   last insert's match skip, which can land past that bound while staying below the dictionary
///   end minus `HASH_READ`; the first block's `update_tree` resumes from the same cursor a lazy
///   full sweep reaches, with the true frame caps, and the hash3 prefill covers the same prefix.
/// - The fill starts from the canonical zero tables, which thread exactly like the residue the lazy
///   fill starts from on a pooled state (stale entries resolve to `None` and end the walk, zero
///   entries are `EMPTY` and end the walk).
#[cfg(feature = "std")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn seed_dict_tree(
    knobs: &OptKnobs,
    win: &[u8],
    max_window: u64,
    origin: u64,
    table: &mut [u32],
    bt: &mut [u32],
    hash3: &mut [u32],
    next_update: &mut u64,
) {
    debug_assert_eq!(*next_update, 0);
    let p = dict_profile(knobs, table.len(), bt.len(), hash3.len());
    macro_rules! seed {
        ($profile:expr) => {
            seed_dict_tree_impl::<$profile>(
                knobs,
                win,
                max_window,
                origin,
                table,
                bt,
                hash3,
                next_update,
            )
        };
    }
    match p {
        profile::DICT14_S4 => seed!({ profile::DICT14_S4 }),
        profile::DICT14_S5 => seed!({ profile::DICT14_S5 }),
        profile::DICT15_S5 => seed!({ profile::DICT15_S5 }),
        profile::DICT15_S6 => seed!({ profile::DICT15_S6 }),
        profile::DICT15_S7 => seed!({ profile::DICT15_S7 }),
        profile::DICT15_S8 => seed!({ profile::DICT15_S8 }),
        profile::DICT15_S9 => seed!({ profile::DICT15_S9 }),
        profile::DICT15_S10 => seed!({ profile::DICT15_S10 }),
        _ => seed!({ profile::RUNTIME }),
    }
}

/// [`seed_dict_tree`]'s fill body at the row's compile-time profile: the
/// profile fixes the tree walk and the ring-key convention, so the captured
/// image matches the block parse that will restore it.
#[cfg(feature = "std")]
#[allow(clippy::too_many_arguments)]
fn seed_dict_tree_impl<const PROFILE: u32>(
    knobs: &OptKnobs,
    win: &[u8],
    max_window: u64,
    origin: u64,
    table: &mut [u32],
    bt: &mut [u32],
    hash3: &mut [u32],
    next_update: &mut u64,
) {
    let table_log = table.len().trailing_zeros();
    let bt_mask = bt.len() / 2 - 1;
    let mut finder = Finder::<PROFILE> {
        win,
        win_base: 0,
        // The window end is the count cap: `min(keep, idx + OPT_NUM)`
        // matches the frame caps below the fill bound (see the doc).
        block_end_idx: win.len(),
        origin,
        max_window,
        table,
        table_log,
        bt,
        bt_mask,
        hash3,
        hash3_log: knobs.hash3_log,
        min_match: knobs.min_match as usize,
        mls: knobs.mls as usize,
        nb_compares: 1usize << knobs.search_log,
        insert_compares: 1usize << knobs.insert_log,
        sufficient_len: knobs.sufficient_len as usize,
        next_update,
        strip_base: 0,
        strip_lo: 0,
    };
    // The prefix fill stops `OPT_NUM` positions short of the dictionary
    // end because the frame's per-position count cap `min(block_end,
    // idx + OPT_NUM)` can read payload bytes past the dictionary there.
    // A tail position whose remaining dictionary suffix repeats earlier
    // in the dictionary can match across that boundary; any other tail
    // position diverges inside the dictionary and fills identically
    // against the dictionary alone. `suffix_repeat_len` returns the
    // longest repeating suffix (a safe upper bound, since a candidate
    // that matches the whole suffix must occur earlier), and the last
    // `HASH_READ` positions always stay with the frame because their
    // hash reads cross the dictionary end.
    let tail_repeat = suffix_repeat_len(win, OPT_NUM.min(win.len()));
    let tail = tail_repeat.max(HASH_READ).min(OPT_NUM).min(win.len());
    let fill_target = win.len() - tail;
    // A dictionary shorter than `HASH_READ` leaves the whole content to the
    // frame: `update_tree(0)`'s own `HASH_READ` margin would name the empty
    // dictionary as too short for the fill.
    let fill_cursor = if fill_target > 0 {
        finder.update_tree_seed(fill_target)
    } else {
        0
    };
    // hash3's per-block cursor derives from `next_update`
    // (`nextToUpdate3 = nextToUpdate`, zstd_opt.c:1098), which the fill
    // above advanced to its cursor. The lazy dict flow fills from
    // cursor 0, so prefill the same prefix (the rewrite of the fill's own
    // span is idempotent: same positions into the same slots, ascending
    // order).
    finder.prefill_hash3(fill_cursor);
}

/// Longest suffix of `win` (capped at `limit`) that also occurs at an
/// earlier position inside `win`: the maximum `r <= limit` such that
/// `win[ca..ca + r] == win[win.len() - r..]` for some `ca < win.len() - r`.
/// Occurrence is downward closed in `r` (an occurrence of the longer
/// suffix contains one of every shorter suffix), so the search probes
/// upward from `HASH_READ + 1` and then bisects; suffixes of at most
/// `HASH_READ` bytes are indistinguishable to the caller (its tail floor)
/// and return zero without a scan. The candidate scan walks newest-first
/// with a byte-equality word filter.
#[cfg(feature = "std")]
fn suffix_repeat_len(win: &[u8], limit: usize) -> usize {
    let keep = win.len();
    if limit <= HASH_READ || keep < 2 {
        return 0;
    }
    let occurs = |r: usize| -> bool {
        if r >= keep {
            return false;
        }
        let hay_len = keep - r;
        let pat = &win[hay_len..];
        let p0 = pat[0];
        let p0w = if r >= 8 {
            // SAFETY: `pat` holds at least eight bytes.
            unsafe { crate::bit_io::load_le64(pat.as_ptr()) }
        } else {
            0
        };
        let check = |i: usize| -> bool {
            if i + 8 <= keep {
                // SAFETY: `i + 8 <= keep` bounds the load inside `win`.
                if r >= 8 && unsafe { crate::bit_io::load_le64(win.as_ptr().add(i)) } != p0w {
                    return false;
                }
            }
            &win[i..i + r] == pat
        };
        let pat0 = u64::from_ne_bytes([p0; 8]);
        let mut i = hay_len;
        while i >= 8 {
            i -= 8;
            // SAFETY: `i + 8 <= hay_len <= keep` bounds the load inside `win`.
            let w = unsafe { crate::bit_io::load_le64(win.as_ptr().add(i)) };
            let x = w ^ pat0;
            let mut mask = x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080;
            while mask != 0 {
                let b = (63 - mask.leading_zeros()) as usize / 8;
                mask &= !(0x80u64 << (8 * b));
                if check(i + b) {
                    return true;
                }
            }
        }
        while i > 0 {
            i -= 1;
            if win[i] == p0 && check(i) {
                return true;
            }
        }
        false
    };
    let first = HASH_READ + 1;
    if first >= keep || !occurs(first) {
        return 0;
    }
    let mut lo = first;
    let mut probe = first;
    loop {
        let hi = probe.saturating_mul(2).min(limit);
        if hi <= lo {
            return lo;
        }
        if occurs(hi) {
            lo = hi;
            if lo == limit {
                return lo;
            }
            probe = hi;
        } else {
            let mut h = hi;
            while h - lo > 1 {
                let mid = lo + (h - lo) / 2;
                if occurs(mid) {
                    lo = mid;
                } else {
                    h = mid;
                }
            }
            return lo;
        }
    }
}

/// [`run_once_impl`] dispatchers: the opt and ultra wrappers keep each
/// compile-time profile an independent out-of-line body.
#[allow(clippy::too_many_arguments)]
fn run_once_profile_opt(
    profile_id: u32,
    knobs: &OptKnobs,
    win: &[u8],
    win_base: u64,
    block_start: u64,
    block_end: u64,
    max_window: u64,
    strip_top: u64,
    strip_base: u64,
    strip_lo: u64,
    ldm_seqs: &[LdmSeq],
    origin: u64,
    table: &mut [u32],
    bt: &mut [u32],
    hash3: &mut [u32],
    next_update: &mut u64,
    state: &mut OptState,
    scratch: &mut OptScratch,
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    match profile_id {
        profile::OPT16 => run_once_impl::<false, { profile::OPT16 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::OPT17 => run_once_impl::<false, { profile::OPT17 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        _ => run_once_impl::<false, { profile::RUNTIME }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
    }
}

/// [`run_once_profile_opt`]'s ultra side.
#[allow(clippy::too_many_arguments)]
fn run_once_profile_ultra(
    profile_id: u32,
    knobs: &OptKnobs,
    win: &[u8],
    win_base: u64,
    block_start: u64,
    block_end: u64,
    max_window: u64,
    strip_top: u64,
    strip_base: u64,
    strip_lo: u64,
    ldm_seqs: &[LdmSeq],
    origin: u64,
    table: &mut [u32],
    bt: &mut [u32],
    hash3: &mut [u32],
    next_update: &mut u64,
    state: &mut OptState,
    scratch: &mut OptScratch,
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    match profile_id {
        profile::ULTRA18 => run_once_impl::<true, { profile::ULTRA18 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::ULTRA19 => run_once_impl::<true, { profile::ULTRA19 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::ULTRA21 => run_once_impl::<true, { profile::ULTRA21 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::ULTRA22 => run_once_impl::<true, { profile::ULTRA22 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT14_S4 => run_once_impl::<true, { profile::DICT14_S4 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT14_S5 => run_once_impl::<true, { profile::DICT14_S5 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT15_S5 => run_once_impl::<true, { profile::DICT15_S5 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT15_S6 => run_once_impl::<true, { profile::DICT15_S6 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT15_S7 => run_once_impl::<true, { profile::DICT15_S7 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT15_S8 => run_once_impl::<true, { profile::DICT15_S8 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT15_S9 => run_once_impl::<true, { profile::DICT15_S9 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        profile::DICT15_S10 => run_once_impl::<true, { profile::DICT15_S10 }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
        _ => run_once_impl::<true, { profile::RUNTIME }>(
            knobs,
            win,
            win_base,
            block_start,
            block_end,
            max_window,
            strip_top,
            strip_base,
            strip_lo,
            ldm_seqs,
            origin,
            table,
            bt,
            hash3,
            next_update,
            state,
            scratch,
            rep,
            rep_pending,
            literals,
            seqs,
        ),
    }
}

/// The caller guarantees the tables match the knobs' logs, the window covers
/// `[win_base, block_end]`, and `bt.len() >= 2`.
// One parse/match/emit pass over a dozen pieces of shared state; splitting
// it would thread that state through every helper signature.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
#[inline(never)]
fn run_once_impl<const ULTRA: bool, const PROFILE: u32>(
    knobs: &OptKnobs,
    win: &[u8],
    win_base: u64,
    block_start: u64,
    block_end: u64,
    max_window: u64,
    strip_top: u64,
    strip_base: u64,
    strip_lo: u64,
    ldm_seqs: &[LdmSeq],
    origin: u64,
    table: &mut [u32],
    bt: &mut [u32],
    hash3: &mut [u32],
    next_update: &mut u64,
    state: &mut OptState,
    scratch: &mut OptScratch,
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    let block_end_idx = (block_end - win_base) as usize;
    let ilimit_idx = block_end_idx.saturating_sub(8);
    // Profile dispatch selects the stock ST path only, whose strip bounds
    // are both zero; fold them so the crossing arm drops from the body.
    let strip_top = if PROFILE == profile::RUNTIME {
        strip_top
    } else {
        0
    };
    let strip_base = if PROFILE == profile::RUNTIME {
        strip_base
    } else {
        0
    };
    state.rescale_freqs::<ULTRA>(&win[(block_start - win_base) as usize..block_end_idx]);

    let table_log = table.len().trailing_zeros();
    let bt_mask = bt.len() / 2 - 1;
    let mut finder = Finder::<PROFILE> {
        win,
        win_base,
        block_end_idx,
        origin,
        max_window,
        table,
        table_log,
        bt,
        bt_mask,
        hash3,
        hash3_log: knobs.hash3_log,
        min_match: knobs.min_match as usize,
        mls: knobs.mls as usize,
        nb_compares: 1usize << knobs.search_log,
        insert_compares: 1usize << knobs.insert_log,
        sufficient_len: knobs.sufficient_len as usize,
        next_update,
        strip_base,
        strip_lo,
    };
    let mut next_update3 = *finder.next_update;
    // The strip parse's crossing sweep: a job that adopted a strip crosses
    // it in one fill at the first block's first search (the fill's
    // contract), so run that sweep here, ahead of the loop, on the long
    // compare form (see [`Finder::update_tree_strip`]). The arm keys on
    // geometry alone — `strip_top` names a strip this job adopted, and the
    // cursor sits below the block — so frame-continuous parses (and every
    // steady block past the crossing) never take it and keep the stock
    // scalar fill untouched. The window-floor guard keeps the split
    // byte-exact: the sweep's target is the block's first search position
    // (`block_start`), so the floor is `block_start - max_window`, and a
    // cursor at or above it starts the sweep exactly where the stock first
    // crossing would.
    let strip_from = (*finder.next_update).max(win_base);
    if strip_top > 0
        && strip_from < block_start
        // The sweep target keeps update_tree's HASH_READ margin (a short
        // final block leaves the crossing to the parse's own calls).
        && block_start + HASH_READ as u64 <= block_end
        && strip_from >= block_start.saturating_sub(max_window)
    {
        finder.update_tree_strip((block_start - win_base) as usize);
    }

    // The very first frame position has nothing behind it.
    let mut pos = block_start + (block_start == 0) as u64;
    let mut anchor = block_start;
    let opt = &mut scratch.opt[..];
    let prices = &mut scratch.prices[..];
    let matches = &mut scratch.matches[..];
    // Debug pins for the DP core's unchecked accesses: the scratch slices
    // carry their full OPT_SIZE geometry and the window covers the whole
    // block (the caller's contract).
    debug_assert_eq!(opt.len(), OPT_SIZE);
    debug_assert_eq!(prices.len(), OPT_SIZE);
    debug_assert_eq!(matches.len(), OPT_SIZE);
    debug_assert!(block_end_idx <= win.len());
    let sufficient_len = if PROFILE == profile::RUNTIME {
        knobs.sufficient_len as usize
    } else {
        profile::sufficient_len(PROFILE) as usize
    };
    // The scans' mlen lanes price lengths up to `sufficient_len`; the
    // per-length ML mirror must cover them.
    debug_assert!(sufficient_len < ML_LEN_PRICES);
    // The ultra variant scan runs the price-set kernel (the vector form
    // when AVX-2 is up) — resolved once per block, never per node.
    let priceset_avx2 = ULTRA && priceset::avx2_ready();
    let min_match_u32 = if PROFILE == profile::RUNTIME {
        knobs.min_match
    } else {
        profile::min_match(PROFILE)
    };
    let min_match = min_match_u32 as usize;
    let mut ldm = LdmCursor::new(ldm_seqs);
    let mut ldm_won = false;

    // The outer loop runs one DP series per match group; `pos` jumps to the
    // end of every emitted sequence.
    while pos + (HASH_READ as u64) < block_end {
        let idx = (pos - win_base) as usize;
        let litlen = (pos - anchor) as u32;
        let ll0 = (litlen == 0) as u32;
        // idx + HASH_READ stays inside the block by the loop guard.
        let mut nb = if pos < *finder.next_update {
            0 // Skipped area (interior of a long match).
        } else {
            finder.update_tree(idx);
            finder.get_all_matches(
                matches,
                idx,
                rep,
                ll0,
                min_match,
                &mut next_update3,
                *rep_pending != 0,
            )
        };
        ldm_won |= ldm.add(matches, &mut nb, pos, min_match_u32);
        if nb == 0 {
            pos += 1;
            continue;
        }

        opt[0] = Optimal {
            off: 0,
            mlen: 0,
            litlen,
            rep: *rep,
        };
        prices[0] = state.lit_length_price::<ULTRA>(litlen);

        let max_ml = matches[nb - 1].len as usize;
        let mut last_stretch = Optimal::default();
        let mut cur: usize;
        let mut last_pos: usize;
        let mut jumped = false;

        if max_ml > sufficient_len {
            // Large match: encode immediately, skip the DP.
            last_stretch.litlen = 0;
            last_stretch.mlen = max_ml as u32;
            last_stretch.off = matches[nb - 1].off;
            cur = 0;
            last_pos = max_ml;
        } else {
            // Price the first match's coverage span. The ll-0 price is a
            // series invariant (the statistics only move at emission).
            let ll0_price = state.lit_length_price::<ULTRA>(0);
            let opt0_price = prices[0];
            // SAFETY: the scan's opt indices stay below OPT_SIZE: the
            // markers stop below min_match, the scan stops at max_ml,
            // which is <= sufficient_len < OPT_NUM here (the jump branch
            // above took anything longer), and the sentinel lands one
            // past that.
            unsafe {
                let mut pos_i = 1usize;
                while pos_i < min_match {
                    *prices.get_unchecked_mut(pos_i) = MAX_PRICE;
                    let e = opt.get_unchecked_mut(pos_i);
                    e.mlen = 0;
                    e.litlen = litlen + pos_i as u32;
                    pos_i += 1;
                }
                for &cand in &matches[..nb] {
                    let off = cand.off;
                    let end = cand.len as usize;
                    let off_term = state.match_price_off_term::<ULTRA>(off);
                    while pos_i <= end {
                        let price = opt0_price
                            .wrapping_add(off_term)
                            .wrapping_add(state.match_price_len_term::<ULTRA>(pos_i as u32))
                            .wrapping_add(ll0_price);
                        // Live fields only. The rep the full write would
                        // store is dead: every entry this scan writes has
                        // litlen 0, and the match-end history step rewrites
                        // such an entry's rep at its own iteration, before
                        // any rep consumer (the position's search, the rep
                        // chains behind it); the shortest-path stores copy
                        // entries whole but nothing downstream reads the
                        // stored rep.
                        *prices.get_unchecked_mut(pos_i) = price;
                        let e = opt.get_unchecked_mut(pos_i);
                        e.off = off;
                        e.mlen = pos_i as u32;
                        e.litlen = 0;
                        pos_i += 1;
                    }
                }
                last_pos = pos_i - 1;
                *prices.get_unchecked_mut(pos_i) = MAX_PRICE;
            }

            // Extend the DP across further positions.
            cur = 1;
            while cur <= last_pos {
                // SAFETY: unchecked opt/matches/window accesses only.
                // - opt: `cur` runs in 1..=last_pos and every index the block derives stays below
                //   OPT_SIZE. The jump branch takes `cur + longest >= OPT_NUM`, so the variant
                //   scan's `pos2` stays below OPT_NUM, and the recheck's `cur + 1` re-arms last_pos
                //   only below that bound. The `prev` indices subtract a match length (>= min_match
                //   >= 3) from a position an entry with litlen 0 occupies, so those sit at or above
                //   min_match and never below 0.
                // - matches: nb/nb2 are the writers' counts (the tree search stores strictly
                //   increasing lengths and the LDM cursor admits nothing past OPT_NUM), so every
                //   match index is below the array.
                // - win: every DP position keeps pos + cur <= block_end (the stored lengths cap at
                //   the block end, and the variant/recheck guards keep their extensions inside it),
                //   so the literal reads stay at or below the block's last byte.
                unsafe {
                    let idx_cur = idx + cur;

                    // Fix the current position with one literal if cheaper.
                    {
                        let prev = *opt.get_unchecked(cur - 1);
                        let prev_price = *prices.get_unchecked(cur - 1);
                        let litlen_l = prev.litlen + 1;
                        let price = prev_price
                            .wrapping_add(state.lit_price::<ULTRA>(*win.get_unchecked(idx_cur - 1)))
                            .wrapping_add(ll_inc_price::<ULTRA>(state, litlen_l));
                        if price as i32 <= *prices.get_unchecked(cur) as i32 {
                            let prev_match = *opt.get_unchecked(cur);
                            let prev_match_price = *prices.get_unchecked(cur);
                            *opt.get_unchecked_mut(cur) = prev;
                            let e = opt.get_unchecked_mut(cur);
                            e.litlen = litlen_l;
                            *prices.get_unchecked_mut(cur) = price;
                            // btultra: a match ending right here followed by one
                            // literal can beat the all-literal path. C's guard is
                            // `ip + cur < iend` (the priced literal must be in
                            // the block); the port's `+1` dropped the boundary
                            // case where that literal is the block's last byte.
                            if ULTRA
                                && prev_match.litlen == 0
                                && (ll_inc_price::<ULTRA>(state, 1) as i32) < 0
                                && pos + (cur as u64) < block_end
                            {
                                let lit_cur = state.lit_price::<ULTRA>(*win.get_unchecked(idx_cur));
                                let with1 = prev_match_price
                                    .wrapping_add(lit_cur)
                                    .wrapping_add(ll_inc_price::<ULTRA>(state, 1));
                                let with_more = price
                                    .wrapping_add(lit_cur)
                                    .wrapping_add(ll_inc_price::<ULTRA>(state, litlen_l + 1));
                                if (with1 as i32) < (with_more as i32)
                                    && with1 < *prices.get_unchecked(cur + 1)
                                {
                                    let prev_pos = cur - prev_match.mlen as usize;
                                    let prev2 = *opt.get_unchecked(prev_pos);
                                    let reps =
                                        new_rep(&prev2.rep, prev_match.off, prev2.litlen == 0);
                                    *opt.get_unchecked_mut(cur + 1) = prev_match;
                                    let e = opt.get_unchecked_mut(cur + 1);
                                    e.rep = reps;
                                    e.litlen = 1;
                                    *prices.get_unchecked_mut(cur + 1) = with1;
                                    if last_pos < cur + 1 {
                                        last_pos = cur + 1;
                                    }
                                }
                            }
                        }
                    }

                    // A stretch ending on a match rewrites the offset history.
                    if opt.get_unchecked(cur).litlen == 0 {
                        let cur_e = *opt.get_unchecked(cur);
                        let prev_pos = cur - cur_e.mlen as usize;
                        let prev_e = *opt.get_unchecked(prev_pos);
                        opt.get_unchecked_mut(cur).rep =
                            new_rep(&prev_e.rep, cur_e.off, prev_e.litlen == 0);
                    }

                    if idx_cur > ilimit_idx {
                        cur += 1;
                        continue;
                    }
                    if cur == last_pos {
                        break;
                    }
                    // btopt: skip positions the next entry already beats.
                    if !ULTRA
                        && *prices.get_unchecked(cur + 1)
                            <= *prices.get_unchecked(cur) + BITCOST_MULTIPLIER / 2
                    {
                        cur += 1;
                        continue;
                    }

                    let cur_e = *opt.get_unchecked(cur);
                    let ll0c = (cur_e.litlen == 0) as u32;
                    let base_price = *prices.get_unchecked(cur) + ll0_price;
                    // idx_cur <= ilimit_idx keeps the search 8 bytes inside the
                    // block end.
                    let mut nb2 = if pos + (cur as u64) < *finder.next_update {
                        0
                    } else {
                        finder.update_tree(idx_cur);
                        finder.get_all_matches(
                            matches,
                            idx_cur,
                            &cur_e.rep,
                            ll0c,
                            min_match,
                            &mut next_update3,
                            *rep_pending != 0,
                        )
                    };
                    ldm_won |= ldm.add(matches, &mut nb2, pos + cur as u64, min_match_u32);
                    if nb2 == 0 {
                        cur += 1;
                        continue;
                    }
                    let best = *matches.get_unchecked(nb2 - 1);
                    let longest = best.len as usize;
                    if longest > sufficient_len
                        || cur + longest >= OPT_NUM
                        || pos + (cur + longest) as u64 >= block_end
                    {
                        last_stretch.litlen = 0;
                        last_stretch.mlen = longest as u32;
                        last_stretch.off = best.off;
                        last_pos = cur + longest;
                        jumped = true;
                        break;
                    }

                    if ULTRA {
                        // The order-independent scan: one kernel call per
                        // position covers every candidate (see
                        // `opt/priceset.rs` for the bit-exactness argument).
                        if priceset_avx2 {
                            // SAFETY: the bounds the inline scan relies on
                            // below OPT_NUM — the jump guard just took
                            // `cur + longest >= OPT_NUM` — and below the
                            // per-length mirror via `sufficient_len`, with
                            // `nb2` this scan's own match count.
                            #[cfg(all(feature = "std", target_arch = "x86_64"))]
                            {
                                priceset::price_set_avx2(
                                    prices,
                                    opt,
                                    state,
                                    matches,
                                    nb2,
                                    min_match,
                                    cur,
                                    base_price,
                                    &mut last_pos,
                                );
                            }
                        } else {
                            priceset::price_set_scalar(
                                prices,
                                opt,
                                state,
                                matches,
                                nb2,
                                min_match,
                                cur,
                                base_price,
                                &mut last_pos,
                            );
                        }
                    } else {
                        for m in 0..nb2 {
                            let m_e = *matches.get_unchecked(m);
                            let off = m_e.off;
                            let last_ml = m_e.len as usize;
                            let start_ml = if m > 0 {
                                matches.get_unchecked(m - 1).len as usize + 1
                            } else {
                                min_match
                            };
                            let off_term = state.match_price_off_term::<ULTRA>(off);
                            let mut mlen = last_ml;
                            while mlen >= start_ml {
                                let pos2 = cur + mlen;
                                let price = base_price
                                    .wrapping_add(off_term)
                                    .wrapping_add(state.match_price_len_term::<ULTRA>(mlen as u32));
                                if pos2 > last_pos || price < *prices.get_unchecked(pos2) {
                                    while last_pos < pos2 {
                                        last_pos += 1;
                                        *prices.get_unchecked_mut(last_pos) = MAX_PRICE;
                                        let e = opt.get_unchecked_mut(last_pos);
                                        e.litlen = 1;
                                    }
                                    // Live fields only; the rep placeholder is
                                    // dead (see the coverage scan).
                                    let e = opt.get_unchecked_mut(pos2);
                                    e.off = off;
                                    e.mlen = mlen as u32;
                                    e.litlen = 0;
                                    *prices.get_unchecked_mut(pos2) = price;
                                } else {
                                    // btopt early abort: longer variants of this
                                    // match cannot win either.
                                    break;
                                }
                                mlen -= 1;
                            }
                        }
                    }
                    *prices.get_unchecked_mut(last_pos + 1) = MAX_PRICE;
                }
                cur += 1;
            }
            if !jumped {
                last_stretch = opt[last_pos];
                cur = last_pos - last_stretch.mlen as usize;
            }
        }

        // ---- shortest path (libzstd's _shortestPath) ----
        debug_assert_eq!(opt[0].mlen, 0);
        debug_assert!(last_pos >= last_stretch.mlen as usize);
        debug_assert_eq!(cur, last_pos - last_stretch.mlen as usize);
        if last_stretch.mlen == 0 {
            // All matches converted to literals; retry from the far end.
            pos += last_pos as u64;
            continue;
        }
        // The offset history updates flow through push_seq_packed during
        // emission (mirroring the decoder sequence by sequence); the path
        // already carries the rep state per position for the DP itself.
        if last_stretch.litlen != 0 {
            cur -= last_stretch.litlen as usize;
        }

        // Convert stretches (match + literals) into sequences (literals +
        // match) by walking the path backwards, overwriting opt in place.
        let store_end = cur + 2;
        debug_assert!(store_end < OPT_SIZE);
        opt[store_end] = last_stretch;
        let mut store_start = store_end;
        let mut stretch_pos = cur;
        loop {
            let next_stretch = opt[stretch_pos];
            opt[store_start].litlen = next_stretch.litlen;
            if next_stretch.mlen == 0 {
                break;
            }
            store_start -= 1;
            opt[store_start] = next_stretch;
            stretch_pos -= (next_stretch.litlen + next_stretch.mlen) as usize;
        }
        for entry in &opt[store_start..=store_end] {
            let litlen_s = entry.litlen;
            let mlen_s = entry.mlen;
            let off_s = entry.off;
            if mlen_s == 0 {
                // Leading literals of the series: not a sequence.
                pos = anchor + litlen_s as u64;
                continue;
            }
            let anchor_idx = (anchor - win_base) as usize;
            let start_idx = anchor_idx + litlen_s as usize;
            state.update_stats::<ULTRA>(litlen_s, &win[anchor_idx..start_idx], off_s, mlen_s);
            let (_, match_end_idx) = push_seq_packed(
                win,
                win_base,
                anchor,
                start_idx,
                mlen_s as usize,
                off_s,
                rep,
                literals,
                seqs,
            );
            if mlen_s as usize > LONG_MATCH_EMIT_SKIP {
                *finder.next_update =
                    (*finder.next_update).max((win_base + match_end_idx as u64).saturating_sub(8));
            }
            if *rep_pending != 0 && off_s > 3 {
                *rep_pending -= 1;
            }
            anchor = win_base + match_end_idx as u64;
            pos = anchor;
        }
        state.set_base_prices::<ULTRA>();
    }

    if !seqs.is_empty() && anchor < block_end {
        let tail = (anchor - win_base) as usize..block_end_idx;
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitStageBytes,
            tail.len() as u64,
        );
        literals.extend_from_slice(&win[tail]);
    }
    ldm_won
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tree entries roundtrip through the origin-biased form: a live entry
    /// resolves to its exact position whatever the origin's accumulated
    /// advance (u32 wraps included), a stale entry from an earlier origin
    /// keeps the advance and lands outside `[floor, pos)`, and [`EMPTY`]
    /// never resolves.
    #[test]
    fn tree_entry_roundtrip_across_origin() {
        let mut table = [0u32; 1 << 4];
        let mut bt = [0u32; 2 << 4];
        let mut hash3 = [0u32; 0];
        let mut next_update = 0u64;
        let mut f = Finder::<{ profile::RUNTIME }> {
            win: &[],
            win_base: 0,
            block_end_idx: 0,
            origin: 3 << 30,
            max_window: 1 << 20,
            table: &mut table,
            table_log: 4,
            bt: &mut bt,
            bt_mask: 15,
            hash3: &mut hash3,
            hash3_log: 0,
            min_match: 3,
            mls: 5,
            nb_compares: 1,
            insert_compares: 1,
            sufficient_len: 64,
            next_update: &mut next_update,
            strip_base: 0,
            strip_lo: 0,
        };
        let pos = 1 << 22;
        for delta in [1u64, 64, 4096, 1 << 20] {
            assert_eq!(f.resolve(f.pack(pos - delta), 0, pos), Some(pos - delta));
        }
        f.origin = f.origin.wrapping_add(1 << 31);
        assert_eq!(f.resolve(f.pack(pos - 5), 0, pos), Some(pos - 5));
        let stale = f.pack(pos - 5);
        f.origin = f.origin.wrapping_add(1 << 30);
        assert_eq!(f.resolve(stale, 0, pos), None);
        assert_eq!(f.resolve(EMPTY, 0, pos), None);
    }

    fn opt_knobs(
        search_log: u32,
        insert_log: u32,
        sufficient_len: u32,
        min_match: u32,
        mls: u32,
        bt_log: u32,
        hash3_log: u32,
        ultra: bool,
    ) -> OptKnobs {
        OptKnobs {
            search_log,
            insert_log,
            sufficient_len,
            min_match,
            mls,
            bt_log,
            hash3_log,
            ultra,
            pays_gate: false,
        }
    }

    /// The dispatch tuple, the profile getters and the table geometry stay
    /// in lockstep for every stock row, and every other geometry or the
    /// MT/dictionary gates fall back to the runtime profile.
    #[test]
    fn opt_profiles_track_the_stock_rows() {
        let rows = [
            (profile::OPT16, 5, 4, 48, 4, 4, 22, 0, false),
            (profile::OPT17, 5, 4, 64, 4, 4, 22, 0, false),
            (profile::ULTRA18, 6, 6, 64, 3, 3, 23, 17, true),
            (profile::ULTRA19, 7, 7, 256, 3, 3, 23, 17, true),
            (profile::ULTRA21, 7, 7, 512, 3, 3, 24, 17, true),
            (profile::ULTRA22, 8, 8, 999, 3, 3, 24, 17, true),
        ];
        for (id, search, insert, sufficient, min_m, mls, bt, h3, ultra) in rows {
            let knobs = opt_knobs(search, insert, sufficient, min_m, mls, bt, h3, ultra);
            if ultra {
                assert_eq!(stock_profile::<true>(&knobs), id);
                assert_eq!(stock_profile::<false>(&knobs), profile::RUNTIME);
            } else {
                assert_eq!(stock_profile::<false>(&knobs), id);
                assert_eq!(stock_profile::<true>(&knobs), profile::RUNTIME);
            }
            assert_eq!(profile::table_log(id), 22);
            assert_eq!(profile::bt_log(id), bt);
            assert_eq!(profile::mls(id), mls);
            assert_eq!(profile::min_match(id), min_m);
            assert_eq!(profile::sufficient_len(id), sufficient);
            assert_eq!(profile::search_log(id), search);
            assert_eq!(profile::insert_log(id), insert);
            let encoded = profile::hash3_log_plus1(id);
            assert_eq!(
                if encoded == 0 {
                    0
                } else {
                    encoded - 1
                },
                h3
            );
            let table_len = 1usize << 22;
            let bt_len = 2usize << bt;
            let hash3_len = if h3 == 0 {
                0
            } else {
                1usize << h3
            };
            assert!(profile_geometry_matches(id, table_len, bt_len, hash3_len));
            assert!(!profile_geometry_matches(
                id,
                table_len / 2,
                bt_len,
                hash3_len
            ));
            assert!(!profile_geometry_matches(
                id,
                table_len,
                bt_len / 2,
                hash3_len
            ));
            assert!(!profile_geometry_matches(
                id,
                table_len,
                bt_len,
                if h3 == 0 {
                    1
                } else {
                    hash3_len * 2
                }
            ));
        }
        let k17 = opt_knobs(5, 4, 64, 4, 4, 22, 0, false);
        let ok = |strip_top, strip_base, dict, table_len, bt_len, hash3_len| {
            select_profile::<false>(
                &k17, strip_top, strip_base, dict, table_len, bt_len, hash3_len,
            )
        };
        assert_eq!(ok(0, 0, false, 1 << 22, 2 << 22, 0), profile::OPT17);
        assert_eq!(ok(1, 0, false, 1 << 22, 2 << 22, 0), profile::RUNTIME);
        assert_eq!(ok(0, 1, false, 1 << 22, 2 << 22, 0), profile::RUNTIME);
        assert_eq!(ok(0, 0, true, 1 << 22, 2 << 22, 0), profile::RUNTIME);
        assert_eq!(ok(0, 0, false, 1 << 21, 2 << 22, 0), profile::RUNTIME);
        let mut gated = k17;
        gated.pays_gate = true;
        assert_eq!(stock_profile::<false>(&gated), profile::RUNTIME);
        let shifted = opt_knobs(5, 4, 65, 4, 4, 22, 0, false);
        assert_eq!(stock_profile::<false>(&shifted), profile::RUNTIME);
    }

    /// The strip crossing's split sweep is the stock crossing: crossing
    /// the same span through [`Finder::update_tree_strip`] up to the
    /// block boundary and the stock [`Finder::update_tree`] beyond threads
    /// the identical tree and lands the identical fill cursor as one stock
    /// call over the whole span, admission floor included, on twin-rich
    /// content that pays both compare forms past the kernel's switch
    /// point.
    #[test]
    fn strip_crossing_split_matches_stock() {
        use alloc::vec;
        // Deterministic window: random base with two duplicated multi-KiB
        // regions at far and near offsets.
        let mut win = Vec::with_capacity(96 * 1024);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        while win.len() < 96 * 1024 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            win.extend_from_slice(&state.to_le_bytes());
        }
        let (base, tail) = win.split_at_mut(40 * 1024);
        tail[..8 * 1024].copy_from_slice(&base[1024..8 * 1024 + 1024]);
        let (base, tail) = win.split_at_mut(80 * 1024);
        tail[..4 * 1024].copy_from_slice(&base[1024..4 * 1024 + 1024]);
        let table_log = 12u32;
        let bt_log = 13usize;
        let split = 64 * 1024usize;
        let target = 90 * 1024usize;
        // Two shapes: dense admission, and the widened adoption's far
        // tier below a mid-strip `strip_base`.
        let far_base = 32 * 1024u64;
        let mut results = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for (i, (split_sweep, strip_base)) in [
            (false, 0u64),
            (false, far_base),
            (true, 0),
            (true, far_base),
        ]
        .into_iter()
        .enumerate()
        {
            let mut table = vec![0u32; 1 << table_log];
            let mut bt = vec![0u32; 2 << bt_log];
            let mut hash3 = [0u32; 0];
            let mut next_update = 0u64;
            let mut finder = Finder::<{ profile::RUNTIME }> {
                win: &win,
                win_base: 0,
                block_end_idx: win.len(),
                origin: 0,
                max_window: 1 << 20,
                table: &mut table,
                table_log,
                bt: &mut bt,
                bt_mask: (1 << bt_log) - 1,
                hash3: &mut hash3,
                hash3_log: 0,
                min_match: 3,
                mls: 5,
                nb_compares: 8,
                insert_compares: 8,
                sufficient_len: 64,
                next_update: &mut next_update,
                strip_base,
                strip_lo: 0,
            };
            if split_sweep {
                finder.update_tree_strip(split);
            }
            finder.update_tree(target);
            results[i] = bt;
            results[i].extend_from_slice(&table);
            results[i].push(next_update as u32);
            results[i].push((next_update >> 32) as u32);
        }
        // Per shape, the split sweep threads the identical tree and lands
        // the identical cursor as one stock call; the far tier's sparser
        // admission must move the tree against dense admission, so the
        // far tier is live and not a dead fixture.
        assert_eq!(results[0], results[2]);
        assert_eq!(results[1], results[3]);
        assert_ne!(results[0], results[1]);
    }

    /// The reach between the strip base and the dense fill bound writes
    /// only table heads, one per [`REACH_HEAD_STRIDE`] positions, newest
    /// wins, and leaves the ring untouched.
    #[test]
    fn reach_head_fill_densifies_beyond_ring_heads() {
        use alloc::vec;
        let mut win = Vec::with_capacity(64 * 1024);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        while win.len() < 64 * 1024 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            win.extend_from_slice(&state.to_le_bytes());
        }
        let table_log = 12u32;
        let bt_log = 13usize;
        let strip_base = 32 * 1024u64;
        let mut table = vec![0u32; 1 << table_log];
        let mut bt = vec![0u32; 2 << bt_log];
        let mut hash3 = [0u32; 0];
        let mut next_update = 0u64;
        let mut finder = Finder::<{ profile::RUNTIME }> {
            win: &win,
            win_base: 0,
            block_end_idx: win.len(),
            origin: 0,
            max_window: 1 << 20,
            table: &mut table,
            table_log,
            bt: &mut bt,
            bt_mask: (1 << bt_log) - 1,
            hash3: &mut hash3,
            hash3_log: 0,
            min_match: 4,
            mls: 4,
            nb_compares: 8,
            insert_compares: 8,
            sufficient_len: 64,
            next_update: &mut next_update,
            strip_base,
            strip_lo: 0,
        };
        finder.update_tree_strip(strip_base as usize);
        let mut expected = vec![0u32; 1 << table_log];
        let mut pos = 0usize;
        while pos < strip_base as usize {
            expected[hash4_at(&win, pos, table_log)] = (pos as u32).wrapping_add(POS_BIAS);
            pos += REACH_HEAD_STRIDE;
        }
        assert_eq!(table, expected);
        assert!(bt.iter().all(|&link| link == 0));
        assert!(table.iter().any(|&slot| slot != 0));
    }

    /// A reach band narrower than one ring keeps the stock far-tier
    /// sweep, so a narrow span threads the same tree as the span with the
    /// reach head fill disabled.
    #[test]
    fn reach_head_fill_requires_a_ring_wide_band() {
        use alloc::vec;
        let mut win = Vec::with_capacity(64 * 1024);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        while win.len() < 64 * 1024 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            win.extend_from_slice(&state.to_le_bytes());
        }
        let run = |strip_lo: u64| {
            let table_log = 12u32;
            let bt_log = 13usize;
            let mut table = vec![0u32; 1 << table_log];
            let mut bt = vec![0u32; 2 << bt_log];
            let mut hash3 = [0u32; 0];
            let mut next_update = 0u64;
            let mut finder = Finder::<{ profile::RUNTIME }> {
                win: &win,
                win_base: 0,
                block_end_idx: win.len(),
                origin: 0,
                max_window: 1 << 20,
                table: &mut table,
                table_log,
                bt: &mut bt,
                bt_mask: (1 << bt_log) - 1,
                hash3: &mut hash3,
                hash3_log: 0,
                min_match: 4,
                mls: 4,
                nb_compares: 8,
                insert_compares: 8,
                sufficient_len: 64,
                next_update: &mut next_update,
                strip_base: 4 * 1024,
                strip_lo,
            };
            finder.update_tree_strip(4 * 1024);
            let mut out = table;
            out.extend_from_slice(&bt);
            out
        };
        assert_eq!(run(0), run(4 * 1024));
    }

    /// The integer weight form with the release wrap semantics, the
    /// reference for statistics past `frac_weight`'s debug bound.
    fn weight_u32<const ULTRA: bool>(stat: u32) -> u32 {
        let stat = stat.wrapping_add(1);
        let hb = (stat | 1).ilog2();
        if ULTRA {
            (hb * BITCOST_MULTIPLIER).wrapping_add((stat << 8) >> hb)
        } else {
            hb * BITCOST_MULTIPLIER
        }
    }

    #[test]
    fn bulk_weights_match_scalar_below_2p24() {
        // The f32 exponent/mantissa read must reproduce the integer weight
        // for every exact-conversion statistic, whole-bit and fractional.
        let mut stats: Vec<u32> = (0..=1024u32).collect();
        for hb in 0..24 {
            let one = 1u32 << hb;
            stats.extend([one - 1, one, one + 1, 2 * one - 1]);
        }
        stats.push((1 << 24) - 1);
        for ultra in [false, true] {
            let mut out: Vec<u32> = (0..stats.len()).map(|_| 0).collect();
            if ultra {
                weights_bulk::<true>(&stats, &mut out);
            } else {
                weights_bulk::<false>(&stats, &mut out);
            }
            for (i, &stat) in stats.iter().enumerate() {
                let scalar = if ultra {
                    weight_u32::<true>(stat)
                } else {
                    weight_u32::<false>(stat)
                };
                assert_eq!(out[i], scalar, "stat {stat}, ultra {ultra}");
            }
        }
        // Below frac_weight's debug bound the wrap form is the production
        // scalar, so the f32 read is pinned to it there.
        for stat in 0..(1 << 20) {
            assert_eq!(weight_u32::<true>(stat), frac_weight(stat));
            assert_eq!(weight_u32::<false>(stat), bit_weight(stat));
        }
    }

    #[test]
    fn bulk_weights_fall_back_at_2p24() {
        // At and above 2^24 the f32 conversion rounds, so the loop must
        // produce the integer form, which wraps like the release path.
        let stats = [(1 << 24) + 5, (1 << 25) + 12345, u32::MAX - 1];
        let mut out = [0u32; 3];
        weights_bulk::<true>(&stats, &mut out);
        for (i, &stat) in stats.iter().enumerate() {
            assert_eq!(out[i], weight_u32::<true>(stat));
        }
        weights_bulk::<false>(&stats, &mut out);
        for (i, &stat) in stats.iter().enumerate() {
            assert_eq!(out[i], weight_u32::<false>(stat));
        }
    }

    /// The price-table mirrors must equal the scalar C-form price at every
    /// statistics mutation point: after a rescale and after each
    /// `update_stats` fold.
    #[test]
    fn price_mirrors_match_scalar_formulas() {
        let src: &[u8] = b"the quick brown fox jumps over the lazy dog, and then some more bytes to grow the histogram a little";
        for ultra in [false, true] {
            let mut state = OptState::new();
            let rescale = |state: &mut OptState| {
                if ultra {
                    state.rescale_freqs::<true>(src);
                } else {
                    state.rescale_freqs::<false>(src);
                }
            };
            rescale(&mut state);
            // A spread of sequences exercising the ll/ml/offcode ladders,
            // including the non-ultra handicap band at off_code >= 20.
            for (ll, off, ml) in [
                (0u32, 1u32, 3u32),
                (1, 2, 4),
                (5, 3, 10),
                (17, 4004, 33),
                (63, 1 << 21, 258),
                (300, (1 << 23) + 7, 5000),
                (4, (1 << 25) + 100, 70_000),
                (1, 3, 3),
            ] {
                let lits: Vec<u8> = (0..ll).map(|i| (i * 7 + 3) as u8).collect();
                if ultra {
                    state.update_stats::<true>(ll, &lits, off, ml);
                } else {
                    state.update_stats::<false>(ll, &lits, off, ml);
                }
                rescale(&mut state);
                for lit_length in [0u32, 1, 2, 15, 16, 17, 18, 19, 63, 64, 65, 128, 4096, 65536] {
                    let table = if ultra {
                        state.lit_length_price::<true>(lit_length)
                    } else {
                        state.lit_length_price::<false>(lit_length)
                    };
                    let (code, _, nb) = encode_literal_length(lit_length);
                    let scalar = if ultra {
                        nb as u32 * BITCOST_MULTIPLIER + state.lit_length_base_price
                            - frac_weight(state.lit_length_freq[code as usize])
                    } else {
                        nb as u32 * BITCOST_MULTIPLIER + state.lit_length_base_price
                            - bit_weight(state.lit_length_freq[code as usize])
                    };
                    assert_eq!(table, scalar, "ll {lit_length}, ultra {ultra}");
                }
                for off in [
                    1u32,
                    2,
                    3,
                    4,
                    100,
                    4004,
                    1 << 21,
                    (1 << 23) + 7,
                    (1 << 26) + 9,
                ] {
                    for ml in [3u32, 4, 9, 33, 130, 258, 5000, 70_000] {
                        let table = if ultra {
                            state.match_price::<true>(off, ml)
                        } else {
                            state.match_price::<false>(off, ml)
                        };
                        let off_code = off.ilog2();
                        let mut scalar = off_code * BITCOST_MULTIPLIER + state.off_code_base_price;
                        scalar -= if ultra {
                            frac_weight(state.off_code_freq[off_code as usize])
                        } else {
                            bit_weight(state.off_code_freq[off_code as usize])
                        };
                        if !ultra && off_code >= 20 {
                            scalar += (off_code - 19) * 2 * BITCOST_MULTIPLIER;
                        }
                        let (ml_code, _, nb) = encode_match_len(ml);
                        scalar += nb as u32 * BITCOST_MULTIPLIER + state.match_length_base_price;
                        scalar -= if ultra {
                            frac_weight(state.match_length_freq[ml_code as usize])
                        } else {
                            bit_weight(state.match_length_freq[ml_code as usize])
                        };
                        scalar += BITCOST_MULTIPLIER / 5;
                        assert_eq!(table, scalar, "off {off} ml {ml}, ultra {ultra}");
                    }
                }
                // The per-length mirror projects `ml_price` over lengths at
                // every mutation point (the scans read it instead of the
                // per-code form).
                for len in 3u32..ML_LEN_PRICES as u32 {
                    let (ml_code, ..) = encode_match_len(len);
                    let mirror = if ultra {
                        state.match_price_len_term::<true>(len)
                    } else {
                        state.match_price_len_term::<false>(len)
                    };
                    assert_eq!(
                        mirror,
                        state.ml_price[ml_code as usize & 127],
                        "ml mirror {len}, ultra {ultra}"
                    );
                }
                for b in 0..=255u8 {
                    let table = if ultra {
                        state.lit_price::<true>(b)
                    } else {
                        state.lit_price::<false>(b)
                    };
                    let raw = if ultra {
                        frac_weight(state.lit_freq[b as usize])
                    } else {
                        bit_weight(state.lit_freq[b as usize])
                    };
                    let max = state.lit_base_price - BITCOST_MULTIPLIER;
                    let scalar = state.lit_base_price - raw.min(max);
                    assert_eq!(table, scalar, "lit {b}, ultra {ultra}");
                }
            }
        }
    }

    #[test]
    fn weights_match_reference_points() {
        // ZSTD_bitWeight: highbit32(stat+1) << 8; stat 0 and 1 both map to
        // highbit 1 == 0 bits.
        assert_eq!(bit_weight(0), 0);
        assert_eq!(bit_weight(1), 256);
        assert_eq!(bit_weight(2), 256);
        assert_eq!(bit_weight(255), 8 * 256);
        // ZSTD_fracWeight: whole part + mantissa interpolation.
        assert_eq!(frac_weight(0), 256);
        assert_eq!(frac_weight(1), 512);
        assert_eq!(frac_weight(3), 512 + 256);
    }

    /// Predef blocks price ML lengths as the weight of the length itself;
    /// the per-length mirror carries the same form, and `update_stats`'s
    /// band fills keep it stable there (they must not project the
    /// per-code mirror, which predef pricing never reads).
    #[test]
    fn ml_len_mirror_holds_the_predef_form() {
        for ultra in [false, true] {
            let mut state = OptState::new();
            if ultra {
                state.rescale_freqs::<true>(b"abc");
            } else {
                state.rescale_freqs::<false>(b"abc");
            }
            let expect = |len: u32| {
                if ultra {
                    weight::<true>(len - 3)
                } else {
                    weight::<false>(len - 3)
                }
            };
            let len_term = |state: &OptState, len: u32| {
                if ultra {
                    state.match_price_len_term::<true>(len)
                } else {
                    state.match_price_len_term::<false>(len)
                }
            };
            let lits: Vec<u8> = Vec::new();
            for (ll, off, ml) in [(0u32, 4u32, 131u32), (1, 4, 33), (0, 1 << 21, 700)] {
                if ultra {
                    state.update_stats::<true>(ll, &lits, off, ml);
                } else {
                    state.update_stats::<false>(ll, &lits, off, ml);
                }
                for len in [3u32, 4, 33, 34, 130, 131, 258, 700, 1023] {
                    assert_eq!(
                        len_term(&state, len),
                        expect(len),
                        "len {len}, ultra {ultra}"
                    );
                }
            }
        }
    }

    #[test]
    fn scaling_keeps_sums_bounded() {
        let mut table = [7000u32; 36];
        let sum = scale_stats(&mut table, 11);
        assert!(sum <= (1 << 12) + 36, "sum {sum}");
        assert!(table.iter().all(|&v| v >= 1));
    }

    /// `ZSTD_rescaleFreqs`' dictionary branch inverts the tables' bit
    /// costs at C's scales: literals `1 << (11 - nb)` with a floor of 1
    /// for absent symbols, sequence codes `1 << (10 - getMaxNbBits)`.
    #[test]
    fn dict_table_prior_inverts_bit_costs() {
        let huff =
            crate::huff0::huff0_encoder::HuffmanTable::build_from_code_lengths(&[2, 2, 2, 2]);
        let ll =
            crate::fse::fse_encoder::build_table_from_probabilities(&[2, 2, 2, 2, 2, 2, 2, 2], 4);
        let mut state = OptState::new();
        state.seed_from_dict_tables::<true>(&huff, &ll, &ll, &ll);
        // Four 2-bit symbols at scale 11, every other symbol floored at 1.
        assert_eq!(state.lit_freq[0], 1 << 9);
        assert_eq!(state.lit_freq[4], 1);
        assert_eq!(state.lit_sum, (1 << 9) * 4 + 252);
        // A flat 8-symbol FSE table at accuracy 4: every code's max-bit
        // width is 4 (the table log), so each frequency is `1 << (10 - 4)`.
        assert_eq!(state.lit_length_freq[0], 1 << 6);
        assert_eq!(
            state.lit_length_sum,
            (1 << 6) * 8 + (36 - 8),
            "carried codes at 1<<6, the absent tail floored at 1"
        );
        // The prior is dynamic (not predefined) and the first-block gate
        // sees non-zero statistics: no statistics parse follows.
        assert!(!state.predef);
        assert_ne!(state.lit_length_sum, 0);
    }

    #[test]
    fn new_rep_matches_update_semantics() {
        // A literal offset rotates the history.
        assert_eq!(new_rep(&[10, 20, 30], 13, false), [10, 10, 20]);
        // repcode 1 with literals pending re-uses rep0: no change.
        assert_eq!(new_rep(&[10, 20, 30], 1, false), [10, 20, 30]);
        // repcode 2 pulls rep1 to the front.
        assert_eq!(new_rep(&[10, 20, 30], 2, false), [20, 10, 30]);
        // repcode 1 at ll0 swaps the two most recent offsets.
        assert_eq!(new_rep(&[10, 20, 30], 1, true), [20, 10, 30]);
        // repcode 3 at ll0 uses rep0 - 1.
        assert_eq!(new_rep(&[10, 20, 30], 3, true), [9, 10, 20]);
    }

    /// The x86-64 `count_run` hands its u64 run to the same two-copy
    /// phase-proof loop `extend_match` uses (R32); the portable body is
    /// the semantic reference. Differential over planted match/mismatch
    /// shapes: a planted equal run with the mismatch placed at every byte
    /// offset of the first two u64s (the tzcnt arithmetic), nonzero
    /// starts, caps that cut an equal run mid-u64, and every tail length
    /// below 8.
    #[test]
    fn count_run_asm_matches_portable() {
        if cfg!(not(target_arch = "x86_64")) {
            return;
        }
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        // Half random noise, half a repeated 97-byte motif: runs of every
        // length mod 8 appear, ending both in mismatches and at the cap.
        let motif: Vec<u8> = (0..97).map(|_| (rand() & 0xff) as u8).collect();
        let mut win: Vec<u8> = (0..4096).map(|_| (rand() & 0xff) as u8).collect();
        while win.len() < 32 * 1024 {
            win.extend_from_slice(&motif);
        }
        win.truncate(32 * 1024);
        let mut cases: Vec<(usize, usize, usize, usize)> = Vec::new();
        for _ in 0..4000 {
            let idx = 8 + (rand() as usize) % (win.len() - 16);
            let cand = (rand() as usize) % idx;
            let start = (rand() as usize) % 128;
            let cap = 8 + (rand() as usize) % (win.len() - idx);
            cases.push((idx, cand, start, cap));
        }
        // Deterministic edges: every mismatch offset inside the first two
        // u64s of a planted repeat behind a nonzero start, caps that cut
        // the planted run mid-u64, sub-8 caps, and start past the cap.
        {
            let idx = 8192 + 40;
            let cand = idx - 32;
            for t in 0..64 {
                win[cand + t] = win[idx + t]; // plant a guaranteed-equal run at (idx, cand)
            }
            for k in 0..16 {
                win[cand + k] ^= 0x80; // mismatch exactly at offset k
                assert_eq!(
                    count_run(&win, idx, cand, 0, win.len() - idx),
                    count_run_portable(&win, idx, cand, 0, win.len() - idx),
                    "count_run with a planted mismatch at offset {k}"
                );
                win[cand + k] ^= 0x80;
            }
            for start in [0usize, 1, 7, 8, 9, 16, 33, 64] {
                for cap in [start + 8, start + 12, start + 64, win.len() - idx] {
                    assert_eq!(
                        count_run(&win, idx, cand, start, cap.min(win.len() - idx)),
                        count_run_portable(&win, idx, cand, start, cap.min(win.len() - idx)),
                        "count_run(start {start}, cap {})",
                        cap.min(win.len() - idx)
                    );
                }
            }
        }
        for cap in 0..8 {
            for start in [0usize, 3, 8, 20] {
                cases.push((100, 60, start, cap));
            }
        }
        for (idx, cand, start, cap) in cases {
            assert_eq!(
                count_run(&win, idx, cand, start, cap),
                count_run_portable(&win, idx, cand, start, cap),
                "count_run({idx}, {cand}, {start}, {cap})"
            );
        }
    }

    /// The one-word prime must not move a compare's result: both forms agree
    /// with their own unprimed reference ([`count_from_scalar`]) for a
    /// mismatch planted at every offset, at starts on and off the word grid,
    /// and for a run that drains the whole room.
    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    #[test]
    fn count_from_prime_matches_the_scalar_reference() {
        let idx = 64;
        let cand = 21;
        for room in [8usize, 9, 16, 23, 64, 100] {
            let limit = idx + room;
            for start in [0usize, 1, 3, 7, 8, 13] {
                if start + 8 > room {
                    continue;
                }
                for plant in 0..room {
                    let mut win: Vec<u8> = (0..192).map(|i| (i * 37 % 251) as u8).collect();
                    win[idx + plant] ^= 0x10;
                    assert_eq!(
                        count_from(&win, idx, cand, start, limit),
                        count_from_scalar(&win, idx, cand, start, limit),
                        "count_from(start {start}, room {room}, plant {plant})"
                    );
                    assert_eq!(
                        count_from_long(&win, idx, cand, start, limit),
                        count_from_scalar(&win, idx, cand, start, limit),
                        "count_from_long(start {start}, room {room}, plant {plant})"
                    );
                }
            }
        }
    }

    /// `compare_from` resolves the same length as the compare primitives and
    /// returns the exact child order whenever it resolves before the
    /// fallback. Bytes below `start` are equal by the descent invariant.
    /// The pointer compare and count forms used by the opt tree walks
    /// reproduce the slice reference's length and candidate order at every
    /// room, carried prefix and mismatch position, including the full-room
    /// equality case.
    #[test]
    fn compare_from_opt_matches_reference() {
        let idx = 128;
        let cand = 4;
        for room in [8usize, 9, 16, 23, 64, 100] {
            let limit = idx + room;
            for start in [0usize, 1, 3, 7, 8, 13] {
                if start >= room {
                    continue;
                }
                for plant in start..=room {
                    let mut win: Vec<u8> = (0..320).map(|i| (i * 37 % 251) as u8).collect();
                    for i in 0..plant.min(room) {
                        win[cand + i] = win[idx + i];
                    }
                    let want = count_from(&win, idx, cand, start, limit);
                    // SAFETY: both pointers and `room` are inside `win`.
                    let (ptr_ml, ptr_below) = unsafe {
                        compare_from_opt(win.as_ptr().add(idx), win.as_ptr().add(cand), start, room)
                    };
                    assert_eq!(ptr_ml, want, "room {room} start {start} plant {plant}");
                    if plant < room {
                        assert_eq!(
                            ptr_below,
                            win[cand + want] < win[idx + want],
                            "order room {room} start {start} plant {plant}"
                        );
                    } else {
                        assert_eq!(ptr_ml, room);
                        assert!(!ptr_below, "equal tail room {room} start {start}");
                    }
                }
            }
        }
    }

    /// The opt profile's distance-domain insert and search walks leave the
    /// same tree, entry cursor, next-update and match list as the runtime
    /// profile over the same window and budgets.
    #[test]
    fn opt_distance_tree_matches_runtime() {
        use alloc::vec;
        let win_len = 4096usize;
        let win_base = 100_000u64;
        let origin = 1234u64;
        let mut win = Vec::with_capacity(win_len);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        while win.len() < win_len {
            if win.len() % 97 < 60 && win.len() >= 80 {
                let back = (win.len() % 47) + 4;
                let b = win[win.len() - back];
                win.push(b);
            } else {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                win.push((state >> 33) as u8);
            }
        }
        let run_runtime = || {
            let mut table = vec![0u32; 1 << 22];
            let mut bt = vec![0u32; 2 << 22];
            let mut hash3 = [0u32; 0];
            let mut next_update = 0u64;
            let mut finder = Finder::<{ profile::RUNTIME }> {
                win: &win,
                win_base,
                block_end_idx: win_len,
                origin,
                max_window: 1 << 26,
                table: &mut table,
                table_log: 22,
                bt: &mut bt,
                bt_mask: (1 << 22) - 1,
                hash3: &mut hash3,
                hash3_log: 0,
                min_match: 4,
                mls: 4,
                nb_compares: 32,
                insert_compares: OPT17_FILL_BUDGET,
                sufficient_len: 64,
                next_update: &mut next_update,
                strip_base: 0,
                strip_lo: 0,
            };
            finder.update_tree(3000);
            finder.update_tree(3500);
            let mut matches = vec![Match { off: 0, len: 0 }; OPT_SIZE];
            let mut next_update3 = *finder.next_update;
            let rep = [13, 2000, 3001];
            let mnum =
                finder.get_all_matches(&mut matches, 3500, &rep, 0, 4, &mut next_update3, false);
            let mut out_matches = Vec::with_capacity(mnum);
            for m in &matches[..mnum] {
                out_matches.push((m.off, m.len));
            }
            (table, bt, next_update, out_matches)
        };
        let (r_table, r_bt, r_next, r_matches) = run_runtime();
        let run_opt = || {
            let mut table = vec![0u32; 1 << 22];
            let mut bt = vec![0u32; 2 << 22];
            let mut hash3 = [0u32; 0];
            let mut next_update = 0u64;
            let mut finder = Finder::<{ profile::OPT17 }> {
                win: &win,
                win_base,
                block_end_idx: win_len,
                origin,
                max_window: 1 << 26,
                table: &mut table,
                table_log: 22,
                bt: &mut bt,
                bt_mask: (1 << 22) - 1,
                hash3: &mut hash3,
                hash3_log: 0,
                min_match: 4,
                mls: 4,
                nb_compares: 32,
                insert_compares: 1 << 4,
                sufficient_len: 64,
                next_update: &mut next_update,
                strip_base: 0,
                strip_lo: 0,
            };
            finder.update_tree(3000);
            finder.update_tree(3500);
            let mut matches = vec![Match { off: 0, len: 0 }; OPT_SIZE];
            let mut next_update3 = *finder.next_update;
            let rep = [13, 2000, 3001];
            let mnum =
                finder.get_all_matches(&mut matches, 3500, &rep, 0, 4, &mut next_update3, false);
            let mut out_matches = Vec::with_capacity(mnum);
            for m in &matches[..mnum] {
                out_matches.push((m.off, m.len));
            }
            (table, bt, next_update, out_matches)
        };
        let (o_table, o_bt, o_next, o_matches) = run_opt();
        assert!(r_table == o_table, "table differs");
        let shift = (origin as u32).wrapping_add(POS_BIAS) as usize;
        let mask = (1usize << 22) - 1;
        for r in 0..(1usize << 22) {
            let o = r.wrapping_add(shift) & mask;
            assert_eq!(
                &o_bt[2 * o..2 * o + 2],
                &r_bt[2 * r..2 * r + 2],
                "ring slot {r}"
            );
        }
        assert_eq!(r_next, o_next);
        assert_eq!(r_matches, o_matches);
    }

    /// Deterministic pseudo-random byte window.
    fn test_window(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            out.push((x >> 33) as u8);
        }
        out
    }

    /// The seed tree fill's tail floor (`suffix_repeat_len` floored at
    /// `HASH_READ`) equals the brute-force longest repeating suffix, so no
    /// repeating suffix is ever left out of the frame's tail fill.
    #[cfg(feature = "std")]
    #[test]
    fn suffix_repeat_len_bounds_repeating_suffixes() {
        let mut cases: Vec<Vec<u8>> = Vec::new();
        cases.push(test_window(300, 7));
        cases.push(alloc::vec![b'a'; 260]);
        let mut copied = test_window(400, 11);
        let tail: Vec<u8> = copied[40..120].to_vec();
        copied[320..400].copy_from_slice(&tail);
        cases.push(copied);
        cases.push((0..300u32).map(|i| b'a' + (i % 7) as u8).collect());
        let mut json_like = Vec::new();
        for i in 0..24u8 {
            json_like.extend_from_slice(b"{\"id\": 12");
            json_like.push(b'0' + (i % 10));
            json_like.extend_from_slice(b", \"score\": 0.5}\n");
        }
        cases.push(json_like);
        for win in &cases {
            let keep = win.len();
            for limit in [0usize, 1, 8, 9, 17, 64, 200, 4096] {
                let mut want_r = 0usize;
                for r in 1..=limit.min(keep.saturating_sub(1)) {
                    let pat = &win[keep - r..];
                    if (0..keep - r).any(|ca| &win[ca..ca + r] == pat) {
                        want_r = r;
                    }
                }
                let got = suffix_repeat_len(win, limit)
                    .max(HASH_READ)
                    .min(limit)
                    .min(keep);
                let want = want_r.max(HASH_READ).min(limit).min(keep);
                assert_eq!(got, want, "limit {limit} keep {keep} want_r {want_r}");
            }
        }
    }

    /// The dictionary opt profile's distance-domain tree walk leaves the
    /// same search table, shifted ring, hash3 table, cursors and match list
    /// as the runtime walk over the same dictionary-row geometry.
    #[test]
    fn opt_dict_distance_profile_matches_runtime() {
        let win_len = 6000usize;
        let mut win = test_window(win_len, 23);
        let src: Vec<u8> = win[300..900].to_vec();
        win[3200..3800].copy_from_slice(&src);
        let head: Vec<u8> = win[100..300].to_vec();
        win[4100..4300].copy_from_slice(&head);
        let compare = |table_log: u32, bt_log: u32, search_log: u32, dict_profile: u32| {
            let r = opt_dict_state(profile::RUNTIME, &win, table_log, bt_log, 17, search_log);
            let o = opt_dict_state(dict_profile, &win, table_log, bt_log, 17, search_log);
            let (r_table, r_bt, r_hash3, r_next, r_next3, r_matches) = r;
            let (o_table, o_bt, o_hash3, o_next, o_next3, o_matches) = o;
            assert!(r_table == o_table, "table differs");
            let mask = (1usize << bt_log) - 1;
            for slot in 0..(1usize << bt_log) {
                let o_slot = slot.wrapping_add(POS_BIAS as usize) & mask;
                assert_eq!(
                    &o_bt[2 * o_slot..2 * o_slot + 2],
                    &r_bt[2 * slot..2 * slot + 2],
                    "ring slot {slot}"
                );
            }
            assert_eq!(r_hash3, o_hash3, "hash3 differs");
            assert_eq!(r_next, o_next);
            assert_eq!(r_next3, o_next3);
            assert_eq!(r_matches, o_matches);
        };
        compare(14, 15, 5, profile::DICT14_S5);
        compare(15, 15, 7, profile::DICT15_S7);
    }

    /// Every dictionary-row profile leaves the same search state as the
    /// runtime walk across all eight rows and the runtime hash3 geometries.
    #[test]
    fn dict_profiles_match_runtime_search_state_all_rows() {
        let win_len = 6000usize;
        let mut win = test_window(win_len, 29);
        let src: Vec<u8> = win[200..1100].to_vec();
        win[2600..3500].copy_from_slice(&src);
        let head: Vec<u8> = win[100..400].to_vec();
        win[4300..4600].copy_from_slice(&head);
        let rows = [
            (profile::DICT14_S4, 14u32, 4u32),
            (profile::DICT14_S5, 14, 5),
            (profile::DICT15_S5, 15, 5),
            (profile::DICT15_S6, 15, 6),
            (profile::DICT15_S7, 15, 7),
            (profile::DICT15_S8, 15, 8),
            (profile::DICT15_S9, 15, 9),
            (profile::DICT15_S10, 15, 10),
        ];
        let compare = |table_log: u32, search_log: u32, hash3_log: u32, dict_profile: u32| {
            let r = opt_dict_state(profile::RUNTIME, &win, table_log, 15, hash3_log, search_log);
            let o = opt_dict_state(dict_profile, &win, table_log, 15, hash3_log, search_log);
            let (r_table, r_bt, r_hash3, r_next, r_next3, r_matches) = r;
            let (o_table, o_bt, o_hash3, o_next, o_next3, o_matches) = o;
            assert_eq!(r_table, o_table, "table differs");
            let mask = (1usize << 15) - 1;
            for slot in 0..(1usize << 15) {
                let o_slot = slot.wrapping_add(POS_BIAS as usize) & mask;
                assert_eq!(
                    &o_bt[2 * o_slot..2 * o_slot + 2],
                    &r_bt[2 * slot..2 * slot + 2],
                    "ring slot {slot}"
                );
            }
            assert_eq!(r_hash3, o_hash3, "hash3 differs");
            assert_eq!(r_next, o_next);
            assert_eq!(r_next3, o_next3);
            assert_eq!(r_matches, o_matches);
        };
        for &(id, table_log, search_log) in &rows {
            compare(table_log, search_log, 17, id);
        }
        // The dictionary rows keep the hash3 geometry runtime: the same
        // profile at logs below the 17-bit default.
        compare(15, 10, 15, profile::DICT15_S10);
        compare(15, 10, 16, profile::DICT15_S10);
        compare(14, 4, 15, profile::DICT14_S4);
    }

    /// The dictionary row knobs and geometry select their profile; every
    /// other knob tuple or mismatched table geometry falls back to RUNTIME.
    #[test]
    fn dict_profiles_track_the_dict_rows_and_fallbacks() {
        let rows = [
            (profile::DICT14_S4, 4u32, 14u32),
            (profile::DICT14_S5, 5, 14),
            (profile::DICT15_S5, 5, 15),
            (profile::DICT15_S6, 6, 15),
            (profile::DICT15_S7, 7, 15),
            (profile::DICT15_S8, 8, 15),
            (profile::DICT15_S9, 9, 15),
            (profile::DICT15_S10, 10, 15),
        ];
        for (id, search, table_log) in rows {
            let knobs = OptKnobs {
                search_log: search,
                insert_log: search,
                sufficient_len: 999,
                min_match: 3,
                mls: 3,
                bt_log: 15,
                hash3_log: 16,
                ultra: true,
                pays_gate: false,
            };
            let table_len = 1usize << table_log;
            let bt_len = 2usize << 15;
            let hash3_len = 1usize << knobs.hash3_log;
            assert_eq!(dict_profile(&knobs, table_len, bt_len, hash3_len), id);
            assert_eq!(
                select_profile::<true>(&knobs, 0, 0, true, table_len, bt_len, hash3_len),
                id
            );
            assert_eq!(profile::table_log(id), table_log);
            assert_eq!(profile::bt_log(id), 15);
            assert_eq!(profile::mls(id), 3);
            assert_eq!(profile::min_match(id), 3);
            assert_eq!(profile::sufficient_len(id), 999);
            assert_eq!(profile::search_log(id), search);
            assert_eq!(profile::insert_log(id), search);
            assert!(profile::distance_tree(id));
            assert!(profile::dict_row(id));
            for h3 in [10u32, 11, 15, 16, 17] {
                let mut k = knobs;
                k.hash3_log = h3;
                assert_eq!(
                    dict_profile(&k, table_len, bt_len, 1usize << h3),
                    id,
                    "hash3 log {h3}"
                );
            }
            let mut bad = knobs;
            bad.ultra = false;
            assert_eq!(
                dict_profile(&bad, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.pays_gate = true;
            assert_eq!(
                dict_profile(&bad, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.insert_log = if search > 4 {
                search - 1
            } else {
                search + 1
            };
            assert_eq!(
                dict_profile(&bad, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.sufficient_len = 998;
            assert_eq!(
                dict_profile(&bad, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.min_match = 4;
            assert_eq!(
                dict_profile(&bad, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.mls = 4;
            assert_eq!(
                dict_profile(&bad, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.bt_log = 14;
            assert_eq!(
                dict_profile(&bad, table_len, 2usize << 14, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.bt_log = 16;
            assert_eq!(
                dict_profile(&bad, table_len, 2usize << 16, hash3_len),
                profile::RUNTIME
            );
            bad = knobs;
            bad.hash3_log = 0;
            assert_eq!(dict_profile(&bad, table_len, bt_len, 0), profile::RUNTIME);
            bad = knobs;
            bad.search_log = 11;
            bad.insert_log = 11;
            assert_eq!(
                dict_profile(&bad, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            assert_eq!(
                dict_profile(&knobs, table_len * 4, bt_len, hash3_len),
                profile::RUNTIME
            );
            assert_eq!(
                dict_profile(&knobs, table_len, 2usize << 14, hash3_len),
                profile::RUNTIME
            );
            assert_eq!(
                dict_profile(&knobs, table_len, bt_len, hash3_len * 2),
                profile::RUNTIME
            );
            assert_eq!(
                select_profile::<true>(&knobs, 1, 0, true, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            assert_eq!(
                select_profile::<true>(&knobs, 0, 1, true, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
            assert_eq!(
                select_profile::<true>(&knobs, 0, 0, false, table_len, bt_len, hash3_len),
                profile::RUNTIME
            );
        }
    }

    fn opt_dict_state(
        profile_id: u32,
        win: &[u8],
        table_log: u32,
        bt_log: u32,
        hash3_log: u32,
        search_log: u32,
    ) -> (Vec<u32>, Vec<u32>, Vec<u32>, u64, u64, Vec<(u32, u32)>) {
        macro_rules! go {
            ($p:expr) => {
                opt_dict_state_at::<$p>(win, table_log, bt_log, hash3_log, search_log)
            };
        }
        match profile_id {
            profile::RUNTIME => go!({ profile::RUNTIME }),
            profile::DICT14_S4 => go!({ profile::DICT14_S4 }),
            profile::DICT14_S5 => go!({ profile::DICT14_S5 }),
            profile::DICT15_S5 => go!({ profile::DICT15_S5 }),
            profile::DICT15_S6 => go!({ profile::DICT15_S6 }),
            profile::DICT15_S7 => go!({ profile::DICT15_S7 }),
            profile::DICT15_S8 => go!({ profile::DICT15_S8 }),
            profile::DICT15_S9 => go!({ profile::DICT15_S9 }),
            profile::DICT15_S10 => go!({ profile::DICT15_S10 }),
            _ => unreachable!("test profile"),
        }
    }

    fn opt_dict_state_at<const PROFILE: u32>(
        win: &[u8],
        table_log: u32,
        bt_log: u32,
        hash3_log: u32,
        search_log: u32,
    ) -> (Vec<u32>, Vec<u32>, Vec<u32>, u64, u64, Vec<(u32, u32)>) {
        let mut table = alloc::vec![0u32; 1usize << table_log];
        let mut bt = alloc::vec![0u32; 2usize << bt_log];
        let mut hash3 = alloc::vec![0u32; 1usize << hash3_log];
        let mut next_update = 0u64;
        let mut finder: Finder<'_, '_, PROFILE> = Finder {
            win,
            win_base: 0,
            block_end_idx: win.len(),
            origin: 0,
            max_window: 1 << 17,
            table: &mut table,
            table_log,
            bt: &mut bt,
            bt_mask: (1usize << bt_log) - 1,
            hash3: &mut hash3,
            hash3_log,
            min_match: 3,
            mls: 3,
            nb_compares: 1usize << search_log,
            insert_compares: 1usize << search_log,
            sufficient_len: 999,
            next_update: &mut next_update,
            strip_base: 0,
            strip_lo: 0,
        };
        finder.update_tree(3000);
        finder.update_tree(4200);
        let mut matches = alloc::vec![Match { off: 0, len: 0 }; OPT_SIZE];
        let mut next_update3 = 3000u64;
        let mnum = finder.get_all_matches(
            &mut matches,
            4400,
            &[1000, 2500, 4000],
            0,
            3,
            &mut next_update3,
            false,
        );
        let out = matches[..mnum].iter().map(|m| (m.off, m.len)).collect();
        (table, bt, hash3, next_update, next_update3, out)
    }

    /// The dictionary seed image's tail fill (the cached dictionary-only
    /// fill bounded by the longest repeating suffix) plus the frame's first
    /// fill leaves exactly the tree, hash3 and cursor a lazy full-window
    /// fill from cursor 0 produces, including payloads that continue the
    /// dictionary suffix across its end.
    #[cfg(feature = "std")]
    #[test]
    fn dict_seed_tail_fill_matches_frame_fill() {
        let mut dict_b = test_window(9000, 31);
        let copied: Vec<u8> = dict_b[1000..1400].to_vec();
        dict_b[8600..9000].copy_from_slice(&copied);
        let payload_b: Vec<u8> = dict_b[1400..1900].to_vec();
        let mut json_like = Vec::new();
        for i in 0..400u32 {
            let line = alloc::format!(
                "{{\"id\": {i}, \"user\": \"user_{}\", \"score\": 0.{}}}\n",
                i % 137,
                (i * 37) % 10000
            );
            json_like.extend_from_slice(line.as_bytes());
        }
        let payload_a: Vec<u8> = json_like[12000..13024].to_vec();
        let cases: Vec<(Vec<u8>, Vec<u8>)> = alloc::vec![
            (json_like, payload_a),
            (dict_b, payload_b),
            (alloc::vec![b'A'; 9000], alloc::vec![b'A'; 16]),
            (test_window(300, 41), test_window(64, 43)),
            (test_window(64, 47), test_window(16, 53)),
        ];
        let knobs_dict = OptKnobs {
            search_log: 5,
            insert_log: 5,
            sufficient_len: 999,
            min_match: 3,
            mls: 3,
            bt_log: 15,
            hash3_log: 17,
            ultra: true,
            pays_gate: false,
        };
        let knobs_runtime = OptKnobs {
            sufficient_len: 512,
            ..knobs_dict
        };
        for (dict, payload) in &cases {
            let cached = tail_fill_state::<{ profile::DICT14_S5 }>(
                &knobs_dict,
                dict,
                payload,
                14,
                15,
                17,
                true,
            );
            let reference = tail_fill_state::<{ profile::DICT14_S5 }>(
                &knobs_dict,
                dict,
                payload,
                14,
                15,
                17,
                false,
            );
            assert_eq!(cached, reference, "dict profile keep {}", dict.len());
            let cached_rt = tail_fill_state::<{ profile::RUNTIME }>(
                &knobs_runtime,
                dict,
                payload,
                14,
                15,
                17,
                true,
            );
            let reference_rt = tail_fill_state::<{ profile::RUNTIME }>(
                &knobs_runtime,
                dict,
                payload,
                14,
                15,
                17,
                false,
            );
            assert_eq!(
                cached_rt,
                reference_rt,
                "runtime profile keep {}",
                dict.len()
            );
        }
    }

    #[cfg(feature = "std")]
    #[allow(clippy::too_many_arguments)]
    fn tail_fill_state<const PROFILE: u32>(
        knobs: &OptKnobs,
        dict: &[u8],
        payload: &[u8],
        table_log: u32,
        bt_log: u32,
        hash3_log: u32,
        cached: bool,
    ) -> (Vec<u32>, Vec<u32>, Vec<u32>, u64, u64, Vec<(u32, u32)>) {
        let keep = dict.len();
        let mut table = alloc::vec![0u32; 1usize << table_log];
        let mut bt = alloc::vec![0u32; 2usize << bt_log];
        let mut hash3 = alloc::vec![0u32; 1usize << hash3_log];
        let mut next_update = 0u64;
        let max_window = 1u64 << 17;
        if cached {
            seed_dict_tree(
                knobs,
                dict,
                max_window,
                0,
                &mut table,
                &mut bt,
                &mut hash3,
                &mut next_update,
            );
        }
        let mut full = Vec::with_capacity(keep + payload.len());
        full.extend_from_slice(dict);
        full.extend_from_slice(payload);
        let block_end_idx = full.len();
        let mut next_update3 = next_update;
        let mut f = Finder::<PROFILE> {
            win: &full,
            win_base: 0,
            block_end_idx,
            origin: 0,
            max_window,
            table: &mut table,
            table_log,
            bt: &mut bt,
            bt_mask: (1usize << bt_log) - 1,
            hash3: &mut hash3,
            hash3_log,
            min_match: knobs.min_match as usize,
            mls: knobs.mls as usize,
            nb_compares: 1usize << knobs.search_log,
            insert_compares: 1usize << knobs.insert_log,
            sufficient_len: knobs.sufficient_len as usize,
            next_update: &mut next_update,
            strip_base: 0,
            strip_lo: 0,
        };
        f.update_tree(keep);
        let mut matches = alloc::vec![Match { off: 0, len: 0 }; OPT_SIZE];
        let mnum = f.get_all_matches(
            &mut matches,
            keep,
            &[u32::MAX, u32::MAX - 1, u32::MAX - 2],
            0,
            3,
            &mut next_update3,
            false,
        );
        let out = matches[..mnum].iter().map(|m| (m.off, m.len)).collect();
        (table, bt, hash3, next_update, next_update3, out)
    }

    #[test]
    fn compare_from_matches_count_and_order() {
        let idx = 128;
        let cand = 4;
        for room in [8usize, 9, 16, 23, 64, 100] {
            let limit = idx + room;
            for start in [0usize, 1, 3, 7, 8, 13] {
                if start >= room {
                    continue;
                }
                for plant in start..room {
                    let mut win: Vec<u8> = (0..320).map(|i| (i * 37 % 251) as u8).collect();
                    for i in 0..plant {
                        win[cand + i] = win[idx + i];
                    }
                    win[idx + plant] ^= 0x10;
                    let want = count_from(&win, idx, cand, start, limit);
                    assert_eq!(want, plant, "room {room} start {start} plant {plant}");
                    let (ml, below) = compare_from::<false>(&win, idx, cand, start, limit);
                    assert_eq!(ml, want, "room {room} start {start} plant {plant}");
                    if let Some(b) = below {
                        assert_eq!(
                            b,
                            win[cand + ml] < win[idx + ml],
                            "order room {room} start {start} plant {plant}"
                        );
                    }
                    let (ml_long, _) = compare_from::<true>(&win, idx, cand, start, limit);
                    assert_eq!(
                        ml_long, want,
                        "long room {room} start {start} plant {plant}"
                    );
                }
            }
        }
    }

    /// `run_block`'s ultra job-boundary seed parse stages literals into the
    /// block buffer, and `start_matching_codes` reserves only the real
    /// block's span. A job whose first block is shorter than the seed span
    /// (a tail job) therefore needs the seed to establish its own reserve;
    /// without it `push_seq_packed`'s 8-byte literal store runs past the
    /// Vec and corrupts the allocator.
    #[test]
    fn ultra_seed_parse_reserves_its_literal_span() {
        let strip = 4096usize;
        let block_len = 24usize;
        let mut win = Vec::with_capacity(strip + block_len);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        while win.len() < strip + block_len {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            win.push((state >> 33) as u8 & 3);
        }
        let knobs = OptKnobs {
            search_log: 4,
            sufficient_len: 64,
            min_match: 4,
            mls: 5,
            bt_log: 10,
            insert_log: 2,
            hash3_log: 0,
            ultra: true,
            pays_gate: false,
        };
        let mut table = alloc::vec![0u32; 1 << 10];
        let mut bt = alloc::vec![0u32; 2 << 10];
        let mut hash3 = Vec::new();
        let mut next_update = 0u64;
        let mut opt_state = OptState::new();
        let mut scratch = OptScratch::new();
        let mut rep = [1, 4, 8];
        let mut rep_pending = 0u8;
        // The real block's reserve, as `start_matching_codes` establishes it.
        let mut literals = Vec::with_capacity(block_len + 8);
        let mut seqs = Vec::new();
        let mut origin = 0u64;
        let _ = run_block::<true>(
            &knobs,
            &win,
            0,
            strip as u64,
            (strip + block_len) as u64,
            1 << 20,
            0,
            0,
            0,
            &[],
            &mut origin,
            &mut table,
            &mut bt,
            &mut hash3,
            &mut next_update,
            &mut opt_state,
            &mut scratch,
            &mut rep,
            &mut rep_pending,
            &mut literals,
            &mut seqs,
            false,
            false,
        );
        assert!(literals.capacity() >= strip + 8);
    }

    fn brute_longest_repeating_suffix(win: &[u8], limit: usize) -> usize {
        let keep = win.len();
        let max_r = limit.min(keep.saturating_sub(1));
        for r in (1..=max_r).rev() {
            let pat = &win[keep - r..];
            if (0..keep - r).any(|ca| &win[ca..ca + r] == pat) {
                return r;
            }
        }
        0
    }

    /// `suffix_repeat_len` equals the brute-force longest repeating suffix
    /// over random windows, copied-tail spans (including the `HASH_READ + 1`
    /// probe boundary) and periodic windows, with limits above and below the
    /// window length.
    #[cfg(feature = "std")]
    #[test]
    fn suffix_repeat_len_matches_bruteforce_windows() {
        let mut cases: Vec<Vec<u8>> = Vec::new();
        for len in [
            2usize, 7, 8, 9, 10, 15, 16, 17, 31, 32, 33, 64, 127, 128, 129, 257,
        ] {
            cases.push(test_window(len, 0x9e37_79b9_7f4a_7c15u64 ^ len as u64));
        }
        for (len, tail, src) in [
            (300usize, 9usize, 100usize),
            (300, 10, 100),
            (300, 64, 100),
            (300, 100, 100),
            (300, 120, 40),
            (420, 200, 10),
        ] {
            let mut w = test_window(len, 0x1234_5678_9abc_def0u64 ^ (tail * 131 + src) as u64);
            let src_bytes = w[src..src + tail].to_vec();
            w[len - tail..].copy_from_slice(&src_bytes);
            cases.push(w);
        }
        cases.push((0..300u32).map(|i| b'a' + (i % 7) as u8).collect());
        cases.push((0..600u32).map(|i| b'a' + (i % 13) as u8).collect());
        cases.push(alloc::vec![b'z'; 300]);
        for win in &cases {
            let keep = win.len();
            for limit in [
                0usize,
                1,
                8,
                9,
                10,
                63,
                64,
                128,
                keep - 1,
                keep,
                keep + 50,
                4096,
            ] {
                let want = brute_longest_repeating_suffix(win, limit);
                let got = suffix_repeat_len(win, limit);
                let expect = if want > HASH_READ {
                    want
                } else {
                    0
                };
                assert_eq!(got, expect, "limit {limit} keep {keep} want {want}");
            }
        }
    }

    /// Cached dictionary seed fill + the frame's first `update_tree` against
    /// a true lazy fill from `next_update = 0` over the full dict+payload
    /// window: returns the post-fill/search state and the seed cursor.
    #[cfg(feature = "std")]
    fn dict_tail_frame_state<const PROFILE: u32>(
        knobs: &OptKnobs,
        win: &[u8],
        keep: usize,
        table_log: u32,
        bt_log: u32,
        hash3_log: u32,
        cached: bool,
    ) -> (
        (Vec<u32>, Vec<u32>, Vec<u32>, u64, u64, Vec<(u32, u32)>),
        u64,
    ) {
        let mut table = alloc::vec![0u32; 1usize << table_log];
        let mut bt = alloc::vec![0u32; 2usize << bt_log];
        let mut hash3 = alloc::vec![0u32; 1usize << hash3_log];
        let mut next_update = 0u64;
        let max_window = 1u64 << 17;
        if cached {
            seed_dict_tree(
                knobs,
                &win[..keep],
                max_window,
                0,
                &mut table,
                &mut bt,
                &mut hash3,
                &mut next_update,
            );
        }
        let seed_cursor = next_update;
        let mut next_update3 = next_update;
        let mut finder: Finder<'_, '_, PROFILE> = Finder {
            win,
            win_base: 0,
            block_end_idx: win.len(),
            origin: 0,
            max_window,
            table: &mut table,
            table_log,
            bt: &mut bt,
            bt_mask: (1usize << bt_log) - 1,
            hash3: &mut hash3,
            hash3_log,
            min_match: knobs.min_match as usize,
            mls: knobs.mls as usize,
            nb_compares: 1usize << knobs.search_log,
            insert_compares: 1usize << knobs.insert_log,
            sufficient_len: knobs.sufficient_len as usize,
            next_update: &mut next_update,
            strip_base: 0,
            strip_lo: 0,
        };
        finder.update_tree(keep);
        let mut matches = alloc::vec![Match { off: 0, len: 0 }; OPT_SIZE];
        // Non-matching repcodes keep the call off the rep early exit so the
        // hash3 fill runs and both paths resolve from the same cursor.
        let mnum = finder.get_all_matches(
            &mut matches,
            keep,
            &[u32::MAX, u32::MAX - 1, u32::MAX - 2],
            0,
            3,
            &mut next_update3,
            false,
        );
        let out = matches[..mnum].iter().map(|m| (m.off, m.len)).collect();
        (
            (table, bt, hash3, next_update, next_update3, out),
            seed_cursor,
        )
    }

    /// The cached seed fill plus the frame's first fill equals a lazy fill
    /// over the full dict+payload window for empty, short (< `HASH_READ`),
    /// random, repeating-suffix, all-same and large dictionaries, all three
    /// profile families, and 1 KiB to 64 KiB payloads.
    #[cfg(feature = "std")]
    #[test]
    fn dict_seed_tail_fill_matches_lazy_fill_across_dictionaries() {
        let knobs14 = OptKnobs {
            search_log: 5,
            insert_log: 5,
            sufficient_len: 999,
            min_match: 3,
            mls: 3,
            bt_log: 15,
            hash3_log: 16,
            ultra: true,
            pays_gate: false,
        };
        let knobs15 = OptKnobs {
            search_log: 7,
            insert_log: 7,
            sufficient_len: 999,
            min_match: 3,
            mls: 3,
            bt_log: 15,
            hash3_log: 17,
            ultra: true,
            pays_gate: false,
        };
        let knobs_rt = OptKnobs {
            sufficient_len: 512,
            ..knobs14
        };
        macro_rules! check_tail_pair {
            (
                $label:expr,
                $profile:expr,
                $knobs:expr,
                $table_log:expr,
                $bt_log:expr,
                $hash3_log:expr,
                $dict:expr,
                $payload:expr
            ) => {{
                let dict: &[u8] = $dict;
                let payload: &[u8] = $payload;
                let keep = dict.len();
                assert_eq!(
                    dict_profile(
                        &$knobs,
                        1usize << $table_log,
                        2usize << $bt_log,
                        1usize << $hash3_log
                    ),
                    $profile,
                    "fixture profile keep {keep}"
                );
                let mut full = Vec::with_capacity(keep + payload.len());
                full.extend_from_slice(dict);
                full.extend_from_slice(payload);
                let (cached, seed_cursor) = dict_tail_frame_state::<{ $profile }>(
                    &$knobs, &full, keep, $table_log, $bt_log, $hash3_log, true,
                );
                let (lazy, lazy_cursor) = dict_tail_frame_state::<{ $profile }>(
                    &$knobs, &full, keep, $table_log, $bt_log, $hash3_log, false,
                );
                let tail = suffix_repeat_len(dict, OPT_NUM.min(keep))
                    .max(HASH_READ)
                    .min(OPT_NUM)
                    .min(keep);
                let fill_target = keep - tail;
                assert_eq!(lazy_cursor, 0);
                assert!(
                    seed_cursor as usize >= fill_target,
                    "seed cursor {seed_cursor} below fill target {fill_target} keep {keep}"
                );
                if keep >= HASH_READ {
                    assert!(
                        seed_cursor as usize + HASH_READ <= keep,
                        "seed cursor {seed_cursor} crosses the dictionary end keep {keep}"
                    );
                }
                let first_diff = |a: &[u32], b: &[u32]| {
                    a.iter()
                        .zip(b)
                        .position(|(x, y)| x != y)
                        .map(|i| (i, a[i], b[i]))
                };
                assert_eq!(
                    cached.0.len(),
                    lazy.0.len(),
                    "table len {} keep {keep}",
                    $label
                );
                assert!(
                    cached.0 == lazy.0,
                    "table differs {} keep {keep} at {:?}",
                    $label,
                    first_diff(&cached.0, &lazy.0)
                );
                assert!(
                    cached.1 == lazy.1,
                    "ring differs {} keep {keep} at {:?}",
                    $label,
                    first_diff(&cached.1, &lazy.1)
                );
                assert!(
                    cached.2 == lazy.2,
                    "hash3 differs {} keep {keep} at {:?}",
                    $label,
                    first_diff(&cached.2, &lazy.2)
                );
                assert_eq!(cached.3, lazy.3, "next_update {} keep {keep}", $label);
                assert_eq!(cached.4, lazy.4, "next_update3 {} keep {keep}", $label);
                assert_eq!(cached.5, lazy.5, "matches {} keep {keep}", $label);
            }};
        }
        let mut cases: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        for (i, keep_len) in [0usize, 1, 7, 8, 9, 16, 64].into_iter().enumerate() {
            cases.push((
                test_window(keep_len, 0x1111_2222_3333_4444u64 ^ i as u64),
                test_window(1024, 0x5555_6666_7777_8888u64 ^ i as u64),
            ));
        }
        cases.push((test_window(300, 41), test_window(16, 43)));
        let mut copied_tail = test_window(9000, 31);
        let tail_src: Vec<u8> = copied_tail[1000..1400].to_vec();
        copied_tail[8600..9000].copy_from_slice(&tail_src);
        let mut payload = copied_tail[1400..1900].to_vec();
        payload.extend_from_slice(&test_window(1024, 43));
        cases.push((copied_tail, payload));
        cases.push((alloc::vec![b'A'; 600], alloc::vec![b'A'; 64]));
        cases.push((
            (0..600u32).map(|i| b'a' + (i % 7) as u8).collect(),
            test_window(1024, 47),
        ));
        cases.push((alloc::vec![b'b'; 9000], test_window(1024, 53)));
        for (i, (dict, payload)) in cases.iter().enumerate() {
            check_tail_pair!(
                alloc::format!("DICT14_S5/{i}"),
                profile::DICT14_S5,
                knobs14,
                14,
                15,
                16,
                dict.as_slice(),
                payload.as_slice()
            );
            check_tail_pair!(
                alloc::format!("DICT15_S7/{i}"),
                profile::DICT15_S7,
                knobs15,
                15,
                15,
                17,
                dict.as_slice(),
                payload.as_slice()
            );
            check_tail_pair!(
                alloc::format!("RUNTIME/{i}"),
                profile::RUNTIME,
                knobs_rt,
                14,
                15,
                16,
                dict.as_slice(),
                payload.as_slice()
            );
        }
        let d52 = test_window(52 * 1024, 0x0bad_f00d_1234_5678);
        let p52 = test_window(1024, 0xfeed_beef_8765_4321);
        check_tail_pair!(
            "DICT15_S7/d52",
            profile::DICT15_S7,
            knobs15,
            15,
            15,
            17,
            d52.as_slice(),
            p52.as_slice()
        );
        let d64 = test_window(9000, 91);
        let p64 = test_window(64 * 1024, 93);
        check_tail_pair!(
            "DICT15_S7/d64",
            profile::DICT15_S7,
            knobs15,
            15,
            15,
            17,
            d64.as_slice(),
            p64.as_slice()
        );
    }
}

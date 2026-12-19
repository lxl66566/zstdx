//! DUBT match finder: a faithful port of libzstd's doubly-unsorted binary
//! tree (`ZSTD_updateDUBT` / `ZSTD_insertDUBT1` / `ZSTD_DUBT_findBestMatch`
//! in `zstd_lazy.c`), the finder behind libzstd's btlazy2 strategy.
//!
//! The split from the optimal parser's tree ([`super::opt::Finder`]) is the
//! fill architecture: filling a position costs three stores — hash-head
//! update, chain link to the previous head, unsorted mark — with no
//! comparisons. Sorting is amortized into the searches: a search first walks
//! its bucket's unsorted chain (reversing it into a backtrack link),
//! nullifies the chain's far end, then batch-sorts the walked nodes
//! oldest-to-newest via one budgeted tree descent each. Nodes the walk
//! never reaches stay unsorted forever — match interiors and stepped-over
//! positions pay nothing beyond the fill, which is the whole speed point.
//!
//! Like libzstd (and unlike the opt tree), entries are **u32**: the tree
//! ring and hash heads are random-access working sets sized by the window
//! (48 MiB at W22), where entry width is the dominant lever — the u64 form
//! measured x2.87 vs libzstd on skewed.best, memory-latency-bound (200M L1
//! + 100M dTLB misses per 32 MiB, one serialized load per tree step).
//!
//! Ring-residue provenance (why a frame restart needs no ring clear, only
//! a heads clear): every ring read is reached through a link whose value
//! names a position the current parse already filled — the entry points are
//! the heads and the fill-time chain link (`*slot = *table[h]`, zeroed
//! heads make both this-parse), and every followed link (unsorted chain,
//! descent child) was written by this parse's own fill or descents. The
//! fill rewrites BOTH ring slots of every position it covers, so a slot
//! holding stale content belongs to a position no this-parse link can
//! name — stale ring data is unreachable, not merely range-checked.
//! (`next_update` only ever advances past the scan, so a link never names
//! a skipped, unfilled interior position.)
//!
//! Where C's search returns the single longest match, ours prices every
//! strictly improving candidate against the position's literal scale and
//! keeps the two argmaxes the lazy selection consumes ([`Found`]) — fused
//! into the descent, so no candidate list is ever written. The wider
//! selection is the +2.5% density over zstd-13; pricing it per candidate
//! in the driver's array loop was the tier's speed deficit.
//!
//! Slot layout per ring position: `[0]` is the chain link while unsorted
//! and the smaller child once sorted; `[1]` is the unsorted mark (or the
//! backtrack link during a search's chain walk) and the larger child once
//! sorted. Because children are always older than their parent and every
//! sorted node's slots were written by a completed descent, a descent never
//! crosses an unsorted node; a corrupted or stale link can only waste
//! compares, never falsify a match — every candidate's bytes are verified
//! before use.

use super::{
    opt::{
        Match, OPT_NUM, count_from, count_from_long, hash3_at, hash4_at, hash5_at, hit3,
        prefetch_l1, read4,
    },
    util::first_diff_byte,
};

/// Whether the candidate's byte is lower at the first differing byte
/// address of two native-endian window words.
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

/// Window hash at `MLS` width, with the log folded when `HASH_LOG` is a
/// profile constant and the runtime field read otherwise. `HASH_LOG` 0 is
/// the runtime sentinel.
#[inline(always)]
fn hash_at<const MLS: usize, const HASH_LOG: u32>(win: &[u8], idx: usize, table_log: u32) -> usize {
    if HASH_LOG == 0 {
        match MLS {
            3 => hash3_at(win, idx, table_log),
            4 => hash4_at(win, idx, table_log),
            _ => hash5_at(win, idx, table_log),
        }
    } else {
        match MLS {
            3 => (((read4(win, idx) << 8).wrapping_mul(506832829)) >> (32 - HASH_LOG)) as usize,
            4 => ((read4(win, idx).wrapping_mul(2654435761)) >> (32 - HASH_LOG)) as usize,
            _ => {
                // SAFETY: callers bound-check `idx + HASH_READ <= win.len()`;
                // `read8` is the same unaligned little-endian load.
                let v = unsafe { crate::bit_io::load_le64(win.as_ptr().add(idx)) } & 0xff_ffff_ffff;
                (((v << 24).wrapping_mul(889523592379)) >> (64 - HASH_LOG)) as usize
            },
        }
    }
}

/// Offset price class (`highbit32(offBase)`); ~free for repcodes and for
/// "no candidate".
#[inline(always)]
pub(crate) fn lazy_price(off: u32) -> i32 {
    if off > 3 {
        off.ilog2() as i32
    } else {
        0
    }
}

/// Displaced-literal value of a match of `len` bytes at a position whose
/// four-byte literal scale is `s` (the driver's `lit_scale`).
#[inline(always)]
pub(crate) fn scale_value(s: i32, len: usize) -> i32 {
    debug_assert!(len >= super::match_generator::MIN_MATCH);
    s * len as i32 / 4
}

/// A candidate paired with the score its search priced it at.
#[derive(Clone, Copy)]
pub(crate) struct Scored {
    pub(crate) m: Match,
    /// `scale_value(scale, m.len) - lazy_price(m.off)`.
    pub(crate) score: i32,
}

/// One search's selection, priced against the position's literal scale:
/// the longest repcode candidate (price 0 by construction) and the best
/// literal-offset candidate by value-minus-offset-price, either side
/// absent as `None` — an absent candidate is never a len-0 `Match`. This
/// is the improving candidate set of the plain port reduced to its two
/// argmaxes — the only facts the lazy selection consumes — computed
/// inside the descent so the per-candidate array round trip (store per
/// improving candidate, reload and re-price in the driver) never happens.
pub(crate) struct Found {
    /// Longest repcode candidate; `off` is the wire off-base (1-3).
    pub(crate) rep: Option<Match>,
    /// Best literal-offset candidate by `score`.
    pub(crate) cand: Option<Scored>,
}

/// Marks a node as inserted but not yet sorted. The value 1 is also
/// position 1's stored form: a child pointer to it misreads as unsorted,
/// which at worst re-sorts an already-sorted node — bounded by the descent
/// budget and byte verification, the same ambiguity libzstd documents in
/// `ZSTD_insertDUBT1`.
const UNSORTED: u32 = 1;

/// Storage bias (kept at zero so outputs stay byte-identical to the u64
/// form: position 0's entry reads as the null link and position 1's as the
/// unsorted mark, exactly the sentinel collisions the u64 port carried).
/// The descent resolves the ring slot, the window index and the admission
/// window off the raw stored form, so a nonzero bias would have to move
/// every one of those sites with it.
const POS_BIAS: u64 = 0;

/// Cap on the batch sort's candidate age, in bytes: [`DubtFinder::insert_dubt1`]'s
/// descent spans `min(curr_idx, max_window)`, which on the wide classes is the
/// tree's own ring reach, so the descent orders the multi-megabyte twins the
/// ring admits — 154 KB of compare per candidate on `dll100` stream-mt8, where
/// the census's (1, 8 MiB] bucket carries 8.55x the single-threaded compare
/// volume at 1.2 percent more calls. Held at 2 MiB, the descent stops one ring
/// doubling inside the 4 MiB domain and drops the half of that bucket past
/// 2 MiB.
///
/// Measured (R146, one binary with the arm env-flipped, position-alternating
/// rounds, `AbReport::print`'s zstdx-over-libzstd x, so x > 1 is our deficit;
/// 2 MiB against the row's own span): `dll100.best` bulk-st 1.098 to 1.039,
/// bulk-mt8 1.530 to 1.084, bulk-mt16 1.498 to 1.074, levels 14 and 15 to 0.945
/// and 0.935 of their wall; `textreal.best` bulk 1.281 to 1.106 and stream
/// 1.192 to 1.048, levels 14 and 15 to 0.831 and 0.805; `jsonreal.best` 1.000 to
/// 0.931. Size costs +0.058 percent on `dll100` bulk and +0.060 on both MT
/// cells, +0.35 on `textreal` (the prose tree orders differently), +0.38 on
/// `jsonreal` and +0.03 on `text`. `json.best` and `text.best` move only inside
/// their cell spread; the five-point sweep of the cap re-read those two
/// non-binding arms as the descent prologue's extra `min` plus noise, not the
/// cap, and it prices 1 MiB as the density point against the shipped 2 MiB.
const SORT_AGE_CAP: usize = 2 << 20;

/// A window position in its stored u32 form — the type of every value the
/// hash heads and tree ring hold. The stored form is the absolute position's
/// low 32 bits, so the ring slot and the window index both resolve from it
/// without a widening rebuild; [`Admit`] carries the range test in the same
/// domain.
/// The domain includes the sentinels: under POS_BIAS 0 the null link is
/// position 0's stored form and [`UNSORTED`] position 1's.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PackedPos(u32);

impl PackedPos {
    /// The null link: position 0's stored form under POS_BIAS 0.
    const NULL: Self = Self(0);

    /// Truncate a position to its stored u32 form.
    #[inline(always)]
    fn pack(pos: u64) -> Self {
        Self((pos + POS_BIAS) as u32)
    }

    /// Wrap a raw slot value read out of the heads or ring.
    #[inline(always)]
    fn from_slot(v: u32) -> Self {
        Self(v)
    }

    /// The stored form, for slot writes.
    #[inline(always)]
    fn slot(self) -> u32 {
        self.0
    }

    /// Base of this value's ring slots (two u32 slots per position).
    #[inline(always)]
    fn ring_base(self, bt_mask: usize) -> usize {
        2 * (self.0 as usize & bt_mask)
    }

    /// The candidate's window index from its stored form: the latter is the
    /// candidate's absolute position, so `slot - win_base` is exact.
    #[inline(always)]
    fn index(self, win_low: u32) -> usize {
        self.0.wrapping_sub(win_low) as usize
    }
}

/// The entry-domain admission floor of a read at the position whose stored
/// form is `pos_low`, with span `span_d`: a stored form `v` is a candidate
/// iff its distance `pos_low - v` lies in `[0, span_d - 1]`, i.e. iff
/// `v >= floor` with `floor = pos_low - (span_d - 1)`. The floor is hoisted
/// per call, so the per-step test is a single compare of the raw slot value
/// and a walk never rebuilds the distance to check it.
///
/// The floor carries two of the window's edges alone. It is at least 1 on
/// every site ([`Admit::new`]), so it rejects the null link's 0 — which the
/// distance cannot tell apart from a live candidate, since its 0 rebuilds as
/// a distance inside the span once a read position sits just past a 4 GiB
/// boundary. And the upper edge needs no test, because every value a walk
/// follows is strictly older than the read position: the head and every
/// chain link were written by an earlier read or by a fill of a position
/// below the read's, and a descent writes only an admitted candidate as a
/// child, so the tree's edges only go older. That invariant is what makes
/// the floor equal to the window `[floor, pos_low)` on every admitted value,
/// and the debug walls restate it as that window so a violation fails as a
/// debug assert instead of admitting a future position.
///
/// A read position whose low 32 bits sit below `span_d` (only reachable by
/// crossing a 4 GiB boundary) inverts the floor for the candidates whose
/// stored form wrapped past that boundary: the window's `[0, pos_low)` part
/// is rejected, i.e. the newest `pos_low` positions behind the read lose
/// their candidates and the block parses sparser there. Never a false match,
/// and at most one span per 4 GiB of input.
#[derive(Clone, Copy)]
struct Admit {
    floor: u32,
    /// The window `(lo, span_m1)` the floor stands in for, i.e.
    /// `[lo, lo + span_m1) = [floor, pos_low)`.
    #[cfg(debug_assertions)]
    window: (u32, u32),
}

impl Admit {
    /// `span_d` is at least 1 at every site: the read position sits behind the
    /// window base and the span is its distance to the window's floor.
    #[inline(always)]
    fn new(pos_low: u32, span_d: u32) -> Self {
        debug_assert!(span_d >= 1, "an empty span has no floor");
        let span_m1 = span_d - 1;
        let floor = pos_low.wrapping_sub(span_m1);
        Self {
            floor,
            #[cfg(debug_assertions)]
            window: (floor, span_m1),
        }
    }

    /// Whether `v` clears the floor at this read position. Given that every
    /// value a walk follows is strictly older than the read position, this is
    /// its distance in `[1, span_d - 1]`.
    #[inline(always)]
    fn admits(self, v: PackedPos) -> bool {
        // Only the admitted side is constrained: a value below the floor is a
        // lawful rejection, while an admitted value must sit below the read
        // position, which the window states across the 4 GiB wrap.
        #[cfg(debug_assertions)]
        debug_assert!(
            v.0 < self.floor || v.0.wrapping_sub(self.window.0) < self.window.1,
            "an admitted candidate at or past the read position: {} at {:?}",
            v.0,
            self.window
        );
        v.0 >= self.floor
    }
}

/// The DUBT finder: hash heads (`table`) plus the two-slot ring (`bt`),
/// both u32 like libzstd's btlazy2 tables.
///
/// `MLS` (the tree hash width) is a const parameter: the hash selection and
/// its constants fold at compile time, the constprop libzstd gets for free
/// from its `_noDict_5` template instantiations. All live rows hash 5; the
/// 4-instantiation is the small-frame wide-alphabet row, 3 the ultra rows.
/// `LONG` selects the compare form (see [`count_from_long`]): the mt job
/// machinery instantiates `true` (the per-job re-sorted shallow trees pay
/// multi-KiB twin compares), the frame-continuous rows `false` (their
/// compares are prefix-bounded short and keep the stock scalar loop).
/// `REPS` selects the repcode-probe set (see [`super::btlazy::RepProbes`]):
/// `true` probes all three codes, `false` rep0 alone at ll0-0 searches and
/// nothing at ll0-1. The dead form compiles the rep loop's bound to one,
/// leaving every other path of this body source-identical.
///
/// The remaining const parameters carry the compile-time profile rows: a
/// non-zero `HASH_LOG`, `BT_LOG`, `SEARCH_LOG` or `WINDOW_LOG` folds the
/// corresponding runtime field to a literal, and `STOCK` folds
/// `min_match` to 4 and `sufficient_len` to 32. `ZERO_BASE` folds
/// `win_base` to zero. The 0 / false values are the runtime sentinels; the
/// dispatcher verifies every profile field against the block parameters.
/// A profiled row's search domain equals `1 << bt_log`, except the
/// dictionary small-src row, whose frame window clamps to its span and can
/// exceed the ring (`WINDOW_LOG`).
pub(crate) struct DubtFinder<
    'a,
    'b,
    const MLS: usize,
    const LONG: bool = false,
    const REPS: bool = true,
    const HASH_LOG: u32 = 0,
    const BT_LOG: u32 = 0,
    const SEARCH_LOG: u32 = 0,
    const STOCK: bool = false,
    const ZERO_BASE: bool = false,
    // Search-domain log for the dictionary small-src row, whose frame
    // window can exceed the ring (`window` clamps the span, not the ring).
    // Zero derives the domain from `BT_LOG` like the stock profiles.
    const WINDOW_LOG: u32 = 0,
> {
    pub(crate) win: &'a [u8],
    pub(crate) win_base: u64,
    pub(crate) block_end_idx: usize,
    pub(crate) max_window: u64,
    pub(crate) table: &'b mut [u32],
    pub(crate) table_log: u32,
    pub(crate) bt: &'b mut [u32],
    pub(crate) bt_mask: usize,
    pub(crate) nb_compares: usize,
    pub(crate) min_match: usize,
    pub(crate) sufficient_len: usize,
    pub(crate) next_update: &'b mut u64,
}

impl<
    const MLS: usize,
    const LONG: bool,
    const REPS: bool,
    const HASH_LOG: u32,
    const BT_LOG: u32,
    const SEARCH_LOG: u32,
    const STOCK: bool,
    const ZERO_BASE: bool,
    const WINDOW_LOG: u32,
> DubtFinder<'_, '_, MLS, LONG, REPS, HASH_LOG, BT_LOG, SEARCH_LOG, STOCK, ZERO_BASE, WINDOW_LOG>
{
    /// The window base, literal zero in the single-threaded zero-base
    /// profile.
    #[inline(always)]
    fn win_base(&self) -> u64 {
        if ZERO_BASE {
            0
        } else {
            self.win_base
        }
    }

    /// The row hash log: the const profile's literal, or the block field in
    /// the runtime profile.
    #[inline(always)]
    fn hash_log(&self) -> u32 {
        if HASH_LOG == 0 {
            self.table_log
        } else {
            HASH_LOG
        }
    }

    /// Ring position mask (`2^BT_LOG - 1`), literal in a stock profile.
    #[inline(always)]
    fn bt_mask(&self) -> usize {
        if BT_LOG == 0 {
            self.bt_mask
        } else {
            (1usize << BT_LOG) - 1
        }
    }

    /// The stock btlazy rows' search domain equals their ring reach (`1 <<
    /// bt_log`); dispatch verifies that equality, so the const profile folds
    /// the reach to a literal.
    #[inline(always)]
    pub(crate) fn max_window(&self) -> u64 {
        if WINDOW_LOG != 0 {
            1u64 << WINDOW_LOG
        } else if BT_LOG == 0 {
            self.max_window
        } else {
            1u64 << BT_LOG
        }
    }

    /// Ring positions per half.
    #[inline(always)]
    fn ring_half(&self) -> usize {
        if BT_LOG == 0 {
            self.bt.len() / 2
        } else {
            1usize << BT_LOG
        }
    }

    #[inline(always)]
    fn nb_compares(&self) -> usize {
        if SEARCH_LOG == 0 {
            self.nb_compares
        } else {
            1usize << SEARCH_LOG
        }
    }

    #[inline(always)]
    fn min_match(&self) -> usize {
        if STOCK {
            4
        } else {
            self.min_match
        }
    }

    #[inline(always)]
    fn sufficient_len(&self) -> usize {
        if STOCK {
            32
        } else {
            self.sufficient_len
        }
    }

    /// The compare proper, in the instantiation's form.
    #[inline(always)]
    fn count(win: &[u8], idx: usize, cand: usize, start: usize, limit: usize) -> usize {
        // The trace build records the matched length; the default build
        // keeps the plain tail form untouched (this inline's register
        // allocation is load-bearing, see matchers.md).
        #[cfg(feature = "job_trace")]
        {
            let ml = if LONG {
                count_from_long(win, idx, cand, start, limit)
            } else {
                count_from(win, idx, cand, start, limit)
            };
            super::job_trace::add_cmp(ml);
            ml
        }
        #[cfg(not(feature = "job_trace"))]
        if LONG {
            count_from_long(win, idx, cand, start, limit)
        } else {
            count_from(win, idx, cand, start, limit)
        }
    }

    /// Lowest absolute position usable as a candidate when scanning `pos`.
    #[inline]
    fn cand_floor(&self, pos: u64) -> u64 {
        pos.saturating_sub(self.max_window()).max(self.win_base())
    }

    #[inline(always)]
    fn hash_main(&self, idx: usize) -> usize {
        hash_at::<MLS, HASH_LOG>(self.win, idx, self.hash_log())
    }

    /// `ZSTD_updateDUBT`: fill `[next_update, target)` at three stores per
    /// position. Positions below the window floor can never resolve as
    /// candidates, so the fill starts at the floor.
    pub(crate) fn fill_to(&mut self, target_idx: usize) {
        #[cfg(feature = "job_trace")]
        {
            let rec = super::job_trace::descent_capture::CallRecord::fill(
                target_idx,
                self.win_base(),
                *self.next_update,
            );
            self.fill_to_inner(target_idx);
            super::job_trace::descent_capture::record(rec);
        }
        #[cfg(not(feature = "job_trace"))]
        self.fill_to_inner(target_idx);
    }

    fn fill_to_inner(&mut self, target_idx: usize) {
        debug_assert!(target_idx + super::match_generator::HASH_READ <= self.block_end_idx);
        let target_abs = self.win_base() + target_idx as u64;
        let fill_floor = target_abs.saturating_sub(self.max_window());
        let idx =
            ((*self.next_update).max(self.win_base()).max(fill_floor) - self.win_base()) as usize;
        fill_range::<MLS, HASH_LOG, BT_LOG>(
            self.win,
            self.table,
            self.bt,
            self.win_base(),
            self.hash_log(),
            self.bt_mask(),
            idx,
            target_idx,
        );
        *self.next_update = target_abs;
    }

    /// `ZSTD_insertDUBT1`: sort one unsorted node into the tree with a
    /// budgeted descent from its fill-time chain link. The descent threads
    /// the node's smaller/larger pointers down through the sorted nodes and
    /// nulls the trailing links (pruning the subtree below the budget).
    ///
    /// `curr_idx` is the node's window index and `unsort_idx` the chain
    /// walk's last sorted index: the prune bound `d >= unsort_d` is
    /// `cidx <= unsort_idx`, so the descent never carries a distance.
    fn insert_dubt1(&mut self, curr_idx: usize, mut nb: usize, unsort_idx: usize) {
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::DubtSorts,
            1,
        );
        // `floor < cand < curr` is `d < span_d` with the floor's span.
        let span_d = curr_idx.min(self.max_window() as usize).min(SORT_AGE_CAP);
        let win_low = self.win_base() as u32;
        let curr_low = win_low.wrapping_add(curr_idx as u32);
        let admit = Admit::new(curr_low, span_d as u32);
        // The argument is the chain walk's window index, and that walk
        // admitted only nodes above `unsort_limit`: the prune bound is a
        // lower floor of the node being inserted.
        debug_assert!(
            unsort_idx < curr_idx,
            "the prune bound must be a window index below the node"
        );
        // Compares start at byte 0: the node's own first two window words
        // are loop-invariant, and probing them in order resolves the first
        // mismatch. Bytes below the mismatch are equal, so the resolved
        // length and the first differing byte are exact.
        let block_end_idx = self.block_end_idx;
        let room = block_end_idx - curr_idx;
        let (w0, w8) = if room >= 16 {
            // SAFETY: `curr_idx + 16 <= block_end_idx <= win.len()`.
            unsafe {
                let base = self.win.as_ptr().add(curr_idx);
                (
                    base.cast::<u64>().read_unaligned(),
                    base.add(8).cast::<u64>().read_unaligned(),
                )
            }
        } else if room >= 8 {
            // SAFETY: `curr_idx + 8 <= block_end_idx <= win.len()`.
            unsafe {
                (
                    self.win
                        .as_ptr()
                        .add(curr_idx)
                        .cast::<u64>()
                        .read_unaligned(),
                    0,
                )
            }
        } else {
            (0, 0)
        };
        let mut dummy = 0u32;
        // SAFETY: ring slots are masked by construction (debug-pinned at
        // each raw site); window reads stay inside the block (count_from
        // caps at block_end and the first-word probe requires `room >= 8`).
        unsafe {
            let win = self.win.as_ptr();
            let bt = self.bt.as_mut_ptr();
            let own = 2 * (curr_low as usize & self.bt_mask());
            debug_assert!(own + 1 < self.bt.len());
            let own = bt.add(own);
            let mut smaller: *mut u32 = own;
            let mut larger: *mut u32 = own.add(1);
            let mut v: u32 = *smaller; // the fill-time chain link
            #[cfg(feature = "scan_census")]
            let mut step = 0usize;
            while nb > 0 {
                if !admit.admits(PackedPos::from_slot(v)) {
                    break;
                }
                nb -= 1;
                let cidx = PackedPos::from_slot(v).index(win_low);
                let mut below: Option<bool> = None;
                let mut at_end = false;
                let ml;
                if room >= 8 {
                    // SAFETY: `cidx < curr_idx` (tree order), so
                    // `cidx + 8 <= curr_idx + room <= block_end_idx`.
                    let cw = win.add(cidx).cast::<u64>().read_unaligned();
                    let diff = w0 ^ cw;
                    if diff != 0 {
                        ml = first_diff_byte(diff);
                        below = Some(ord_word(cw, w0));
                        #[cfg(feature = "job_trace")]
                        super::job_trace::add_cmp(ml);
                    } else if room >= 16 {
                        // SAFETY: `cidx + 16 <= block_end_idx <= win.len()`.
                        let cw8 = win.add(cidx + 8).cast::<u64>().read_unaligned();
                        let diff8 = w8 ^ cw8;
                        if diff8 != 0 {
                            ml = 8 + first_diff_byte(diff8);
                            below = Some(ord_word(cw8, w8));
                            #[cfg(feature = "job_trace")]
                            super::job_trace::add_cmp(ml);
                        } else {
                            ml = Self::count(self.win, curr_idx, cidx, 16, block_end_idx);
                            at_end = curr_idx + ml >= block_end_idx;
                        }
                    } else {
                        ml = Self::count(self.win, curr_idx, cidx, 8, block_end_idx);
                        at_end = curr_idx + ml >= block_end_idx;
                    }
                } else {
                    ml = Self::count(self.win, curr_idx, cidx, 0, block_end_idx);
                    at_end = curr_idx + ml >= block_end_idx;
                }
                #[cfg(feature = "scan_census")]
                {
                    crate::encoding::match_generator::census::cmp(
                        crate::encoding::match_generator::census::CmpSite::Sort,
                        ml as u64,
                        0,
                    );
                    crate::encoding::match_generator::census::step(
                        crate::encoding::match_generator::census::CmpSite::Sort,
                        if step == 0 {
                            crate::encoding::match_generator::census::StepClass::First
                        } else {
                            crate::encoding::match_generator::census::StepClass::Later
                        },
                        ml as u64,
                        at_end,
                    );
                    step += 1;
                }
                if at_end {
                    break;
                }
                debug_assert!(cidx + ml < self.win.len() && curr_idx + ml < self.win.len());
                debug_assert!(2 * (v as usize & self.bt_mask()) + 1 < self.bt.len());
                let node = bt.add(2 * (v as usize & self.bt_mask()));
                // The wide classes' rings exceed L1, so the batch sort hints
                // both child ring lines before the ordering compare. The
                // compare and its byte read stand between the pair and the
                // next step's child. Near's 32 KiB ring fits L1 and its
                // issue-bound cell loses to the extra work, so its profile
                // and the runtime one keep the plain child loads. One
                // unaligned read of the ring's 8-byte slot pair yields both
                // links, and the slots swap halves on big-endian.
                let pair: u64 = if BT_LOG >= 22 {
                    let pair = node.cast::<u64>().read_unaligned();
                    #[cfg(target_endian = "big")]
                    let pair = pair.rotate_left(32);
                    prefetch_l1(
                        bt.add(PackedPos::from_slot(pair as u32).ring_base(self.bt_mask())),
                    );
                    prefetch_l1(
                        bt.add(PackedPos::from_slot((pair >> 32) as u32).ring_base(self.bt_mask())),
                    );
                    pair
                } else {
                    0
                };
                let cand_below = match below {
                    Some(b) => b,
                    None => {
                        *self.win.get_unchecked(cidx + ml) < *self.win.get_unchecked(curr_idx + ml)
                    },
                };
                if cand_below {
                    *smaller = v;
                    if cidx <= unsort_idx {
                        smaller = &raw mut dummy;
                        break;
                    }
                    smaller = node.add(1);
                    v = if BT_LOG >= 22 {
                        (pair >> 32) as u32
                    } else {
                        *node.add(1)
                    };
                } else {
                    *larger = v;
                    if cidx <= unsort_idx {
                        larger = &raw mut dummy;
                        break;
                    }
                    larger = node;
                    v = if BT_LOG >= 22 {
                        pair as u32
                    } else {
                        *node
                    };
                }
            }
            *smaller = PackedPos::NULL.slot();
            *larger = PackedPos::NULL.slot();
        }
    }

    /// `ZSTD_DUBT_findBestMatch` fused with the btlazy2 selection's
    /// pricing (see [`Found`]): consume the bucket's unsorted backlog,
    /// then descend from the head pricing strictly improving candidates —
    /// repcodes first, kept by longest length (their scores are strictly
    /// increasing in it). `length_to_beat` starts at `min_match`.
    pub(crate) fn find_best(
        &mut self,
        idx: usize,
        rep: &[u32; 3],
        ll0: u32,
        length_to_beat: usize,
        rep_gated: bool,
        scale: i32,
    ) -> Found {
        #[cfg(feature = "job_trace")]
        {
            super::job_trace::descent_capture::maybe_arm(
                self.win,
                self.win_base(),
                self.table,
                self.table_log,
                self.bt,
                self.bt_mask(),
                self.nb_compares,
                self.min_match,
                self.sufficient_len,
                self.max_window,
                self.block_end_idx,
                *self.next_update,
                self.win_base() + idx as u64,
            );
            let mut rec = super::job_trace::descent_capture::CallRecord::find_best(
                idx,
                self.block_end_idx,
                rep,
                ll0,
                rep_gated,
                length_to_beat,
                scale,
                self.win_base(),
                *self.next_update,
            );
            let found = self.find_best_inner(idx, rep, ll0, length_to_beat, rep_gated, scale);
            rec.nu_after = *self.next_update;
            if let Some(m) = found.rep {
                rec.rep_len = m.len;
                rec.rep_off = m.off;
            }
            if let Some(c) = found.cand {
                rec.cand_score = c.score;
                rec.cand_off = c.m.off;
                rec.cand_len = c.m.len;
            }
            super::job_trace::descent_capture::record(rec);
            found
        }
        #[cfg(not(feature = "job_trace"))]
        self.find_best_inner(idx, rep, ll0, length_to_beat, rep_gated, scale)
    }

    fn find_best_inner(
        &mut self,
        idx: usize,
        rep: &[u32; 3],
        ll0: u32,
        length_to_beat: usize,
        rep_gated: bool,
        scale: i32,
    ) -> Found {
        debug_assert!(idx + super::match_generator::HASH_READ <= self.block_end_idx);
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::DubtSearches,
            1,
        );
        let pos = self.win_base() + idx as u64;
        let floor = self.cand_floor(pos);
        let mut best_len = length_to_beat - 1;
        let mut found = Found {
            rep: None,
            cand: None,
        };

        // Hash and head read hoisted above the rep probes: a rep hit runs a
        // long equal-run count loop, and uops enter the ROB in program
        // order — left below, the descent's entry load waits for the loop
        // to drain before it can issue. Nothing writes `table` between
        // here and the walk (the rep block, the unsorted-chain reversal,
        // nullify and batch-sort touch only bt and locals; the early exit
        // writes the head only after this read and returns), so the early
        // value is identical.
        let h = self.hash_main(idx);
        debug_assert!(h < self.table.len());
        // SAFETY: plain head read; h is masked by hash_main's table_log.
        let head = PackedPos::from_slot(unsafe { *self.table.as_ptr().add(h) });

        // Repeated-offset candidates (the cheapest offsets to encode) —
        // same contract as the optimal parser's collection walk.
        if !rep_gated {
            for rep_code in ll0..if REPS {
                3 + ll0
            } else {
                1
            } {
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
                let cand = (cand_abs - self.win_base()) as usize;
                let min_match = self.min_match();
                let hit = if min_match == 3 {
                    hit3(self.win, cand, idx)
                } else {
                    read4(self.win, cand) == read4(self.win, idx)
                };
                if hit {
                    let rep_len = Self::count(self.win, idx, cand, min_match, self.block_end_idx);
                    #[cfg(feature = "scan_census")]
                    crate::encoding::match_generator::census::cmp(
                        crate::encoding::match_generator::census::CmpSite::Rep,
                        rep_len as u64,
                        self.min_match() as u64,
                    );
                    if rep_len > best_len {
                        found.rep = Some(Match {
                            off: rep_code - ll0 + 1,
                            len: rep_len as u32,
                        });
                        best_len = rep_len;
                        if rep_len > self.sufficient_len() || idx + rep_len >= self.block_end_idx {
                            // Same table contract as the normal exit: the searched
                            // position is inserted — fill form, head + chain link
                            // + unsorted mark, exactly what the next fill_to would
                            // write — and next_update moves past it, so no later
                            // fill re-inserts it. (Runs before the main hash/head
                            // handling below; cold path.)
                            let v = PackedPos::pack(pos);
                            let slot = v.ring_base(self.bt_mask());
                            self.bt[slot] = self.table[h];
                            self.bt[slot + 1] = UNSORTED;
                            self.table[h] = v.slot();
                            *self.next_update = (*self.next_update).max(pos + 1);
                            return found;
                        }
                    }
                }
            }
        }

        // Ring reach, the smallest candidate the tree keeps: `cand <= bt_low`
        // is `cidx <= idx - ring_half` in the window-index domain.
        let ring_half = self.ring_half();
        let bt_low = pos.saturating_sub(ring_half as u64);
        let unsort_limit = bt_low.max(floor);
        let mut nb_candidates = self.nb_compares();
        let win_low = self.win_base() as u32;
        let pos_low = pos as u32;

        let mut match_end = pos + 9;
        // SAFETY: slots are masked to the ring (debug-pinned at each raw
        // site); candidate reads are floor- and pos-checked; window reads
        // as in insert_dubt1.
        unsafe {
            let bt = self.bt.as_mut_ptr();
            // Walk the unsorted chain from the head, reversing slot[1] into
            // a backtrack link toward newer nodes.
            debug_assert!(h < self.table.len());
            let mut cand = PackedPos::from_slot(*self.table.as_ptr().add(h));
            let mut prev = PackedPos::NULL;
            // `find_best` runs at `idx >= 1` (the first frame position has
            // nothing behind it), so `unsort_limit < pos` and the span is at
            // least one.
            let unsort_admit = Admit::new(pos_low, (pos - unsort_limit) as u32);
            loop {
                if !unsort_admit.admits(cand) {
                    break;
                }
                debug_assert!(cand.ring_base(self.bt_mask()) + 1 < self.bt.len());
                let node = bt.add(cand.ring_base(self.bt_mask()));
                if *node.add(1) != UNSORTED || nb_candidates <= 1 {
                    break;
                }
                *node.add(1) = prev.slot();
                prev = cand;
                cand = PackedPos::from_slot(*node);
                nb_candidates -= 1;
            }
            // Nullify the chain's far end: the boundary node becomes a
            // leaf and everything older in this bucket is orphaned —
            // libzstd's deliberate ratio-for-speed trade.
            {
                // The admission rejects the null link by its stored form, so
                // it skips the nullify block too.
                if unsort_admit.admits(cand) {
                    debug_assert!(cand.ring_base(self.bt_mask()) + 1 < self.bt.len());
                    let node = bt.add(cand.ring_base(self.bt_mask()));
                    if *node.add(1) == UNSORTED {
                        *node = PackedPos::NULL.slot();
                        *node.add(1) = PackedPos::NULL.slot();
                    }
                }
            }
            // Batch-sort the walked nodes oldest-to-newest; the backtrack
            // link must be read before the sort overwrites the slot.
            let mut m = prev;
            while m != PackedPos::NULL {
                debug_assert!(m.ring_base(self.bt_mask()) + 1 < self.bt.len());
                let node = bt.add(m.ring_base(self.bt_mask()));
                let newer = PackedPos::from_slot(*node.add(1));
                // `m` passed the admission above, so it sits inside the
                // window; `unsort_limit >= floor >= win_base` (see
                // `cand_floor`), so the prune index cannot wrap.
                self.insert_dubt1(
                    m.index(win_low),
                    nb_candidates,
                    (unsort_limit - self.win_base()) as usize,
                );
                m = newer;
                nb_candidates += 1;
            }

            // Sorted descent from the head, threading `pos` into the tree
            // while pricing strictly improving candidates. The strict `>`
            // keeps the first score maximum — the argmax (and its
            // tie-breaks) of the array loop the fusion replaced.
            *self.table.as_mut_ptr().add(h) = PackedPos::pack(pos).slot();
            let mut cand = head;
            let mut nb = self.nb_compares();
            let mut dummy = 0u32;
            let own = PackedPos::pack(pos).ring_base(self.bt_mask());
            debug_assert!(own + 1 < self.bt.len());
            let own = bt.add(own);
            let mut smaller: *mut u32 = own;
            let mut larger: *mut u32 = own.add(1);
            // The descent's entry floor, as in insert_dubt1: the candidate
            // is older than `pos` by the tree's invariant.
            let admit = Admit::new(pos_low, (idx as u64).min(self.max_window()) as u32);
            #[cfg(feature = "scan_census")]
            let mut step = 0usize;
            // `d >= ring_half` is `cidx <= idx - ring_half` in the
            // window-index domain; a window shorter than the ring admits
            // nothing past it (`cidx >= 1` by construction).
            let prune_idx = idx.saturating_sub(ring_half);
            // Compares start at byte 0: the read position's first two window
            // words are loop-invariant across the walk, and probing them in
            // order resolves the first mismatch.
            let block_end_idx = self.block_end_idx;
            let room = block_end_idx - idx;
            // SAFETY: `idx + HASH_READ <= block_end_idx <= win.len()`.
            let w0 = self.win.as_ptr().add(idx).cast::<u64>().read_unaligned();
            let w8 = if room >= 16 {
                // SAFETY: `idx + 16 <= block_end_idx <= win.len()`.
                self.win
                    .as_ptr()
                    .add(idx + 8)
                    .cast::<u64>()
                    .read_unaligned()
            } else {
                0
            };
            while nb > 0 {
                if !admit.admits(cand) {
                    break;
                }
                nb -= 1;
                let cidx = cand.index(win_low);
                let mut below: Option<bool> = None;
                let mut at_end = false;
                let ml;
                {
                    // SAFETY: `cidx < idx` (tree order), so
                    // `cidx + 8 <= block_end_idx <= win.len()`.
                    let cw = self.win.as_ptr().add(cidx).cast::<u64>().read_unaligned();
                    let diff = w0 ^ cw;
                    if diff != 0 {
                        ml = first_diff_byte(diff);
                        below = Some(ord_word(cw, w0));
                        #[cfg(feature = "job_trace")]
                        super::job_trace::add_cmp(ml);
                    } else if room >= 16 {
                        // SAFETY: `cidx + 16 <= block_end_idx <= win.len()`.
                        let cw8 = self
                            .win
                            .as_ptr()
                            .add(cidx + 8)
                            .cast::<u64>()
                            .read_unaligned();
                        let diff8 = w8 ^ cw8;
                        if diff8 != 0 {
                            ml = 8 + first_diff_byte(diff8);
                            below = Some(ord_word(cw8, w8));
                            #[cfg(feature = "job_trace")]
                            super::job_trace::add_cmp(ml);
                        } else {
                            ml = Self::count(self.win, idx, cidx, 16, block_end_idx);
                            at_end = idx + ml >= block_end_idx;
                        }
                    } else {
                        ml = Self::count(self.win, idx, cidx, 8, block_end_idx);
                        at_end = idx + ml >= block_end_idx;
                    }
                }
                #[cfg(feature = "scan_census")]
                {
                    crate::encoding::match_generator::census::cmp(
                        crate::encoding::match_generator::census::CmpSite::Descent,
                        ml as u64,
                        0,
                    );
                    crate::encoding::match_generator::census::step(
                        crate::encoding::match_generator::census::CmpSite::Descent,
                        if step == 0 {
                            crate::encoding::match_generator::census::StepClass::First
                        } else {
                            crate::encoding::match_generator::census::StepClass::Later
                        },
                        ml as u64,
                        at_end,
                    );
                    step += 1;
                }
                if ml > best_len {
                    if self.win_base() + cidx as u64 + ml as u64 > match_end {
                        match_end = self.win_base() + cidx as u64 + ml as u64;
                    }
                    best_len = ml;
                    // The admission admits only values below `pos`, so
                    // `cidx < idx` and the distance fits the entry domain.
                    let off = (idx - cidx) as u32 + 3;
                    let score = scale_value(scale, ml) - lazy_price(off);
                    if score > found.cand.map_or(i32::MIN, |c| c.score) {
                        found.cand = Some(Scored {
                            m: Match {
                                off,
                                len: ml as u32,
                            },
                            score,
                        });
                    }
                    if ml > OPT_NUM || at_end {
                        break;
                    }
                }
                if at_end {
                    break;
                }
                debug_assert!(cand.ring_base(self.bt_mask()) + 1 < self.bt.len());
                let node = bt.add(cand.ring_base(self.bt_mask()));
                // Both child links share the ring's 8-byte pair, so one
                // unaligned read yields both and the ordering compare only
                // selects the half. The slots are native u32s, so the
                // lower-address slot is the pair's low half on little-endian
                // and its high half on big-endian.
                let pair = node.cast::<u64>().read_unaligned();
                #[cfg(target_endian = "big")]
                let pair = pair.rotate_left(32);
                // Both children's ring lines are hinted here: the compare and
                // the ordering read stand between this pair and the child the
                // next step dereferences.
                prefetch_l1(bt.add(PackedPos::from_slot(pair as u32).ring_base(self.bt_mask())));
                prefetch_l1(
                    bt.add(PackedPos::from_slot((pair >> 32) as u32).ring_base(self.bt_mask())),
                );
                debug_assert!(cidx + ml < self.win.len() && idx + ml < self.win.len());
                let cand_below = match below {
                    Some(b) => b,
                    None => *self.win.get_unchecked(cidx + ml) < *self.win.get_unchecked(idx + ml),
                };
                if cand_below {
                    *smaller = cand.slot();
                    if cidx <= prune_idx {
                        smaller = &raw mut dummy;
                        break;
                    }
                    smaller = node.add(1);
                    cand = PackedPos::from_slot((pair >> 32) as u32);
                } else {
                    *larger = cand.slot();
                    if cidx <= prune_idx {
                        larger = &raw mut dummy;
                        break;
                    }
                    larger = node;
                    cand = PackedPos::from_slot(pair as u32);
                }
            }
            *smaller = PackedPos::NULL.slot();
            *larger = PackedPos::NULL.slot();
        }
        // Skip re-indexing the interior of long repetitive stretches.
        *self.next_update = match_end - 8;
        found
    }
}

/// The fill proper, as a free function so the table and ring bases arrive
/// as `&mut` slices (noalias): stores through either no longer alias the
/// locals holding the bases, so both stay pinned in registers across the
/// loop instead of reloading off the frame per position.
/// The dictionary seed-time fill (the R58 seed-image entry): [`fill_range`]
/// over `[0, target)` at the row's tree hash width -- the same three stores
/// per position the lazy `fill_to` at the first searching block writes,
/// independent of any block boundary by construction, so hoisting it is
/// byte-neutral. `table` must already be cleared (the deferred clear, run
/// eagerly by the caller) so the fill-time chain links name positions of
/// this fill alone.
#[cfg(feature = "std")]
pub(crate) fn fill_dict_range(
    mls: usize,
    win: &[u8],
    table: &mut [u32],
    bt: &mut [u32],
    target: usize,
) {
    let table_log = table.len().trailing_zeros();
    let bt_mask = bt.len() / 2 - 1;
    match mls {
        3 => fill_range::<3, 0, 0>(win, table, bt, 0, table_log, bt_mask, 0, target),
        4 => fill_range::<4, 0, 0>(win, table, bt, 0, table_log, bt_mask, 0, target),
        _ => fill_range::<5, 0, 0>(win, table, bt, 0, table_log, bt_mask, 0, target),
    }
}

#[inline]
fn fill_range<const MLS: usize, const HASH_LOG: u32, const BT_LOG: u32>(
    win: &[u8],
    table: &mut [u32],
    bt: &mut [u32],
    win_base: u64,
    table_log: u32,
    bt_mask: usize,
    mut idx: usize,
    target_idx: usize,
) {
    let table_log = if HASH_LOG == 0 {
        table_log
    } else {
        HASH_LOG
    };
    let bt_mask = if BT_LOG == 0 {
        bt_mask
    } else {
        (1usize << BT_LOG) - 1
    };
    let (table_len, bt_len) = (table.len(), bt.len());
    // SAFETY: the hash masks to the table size and the ring slot to the
    // ring by construction (debug-pinned below); positions are live window
    // offsets.
    unsafe {
        let table = table.as_mut_ptr();
        let bt = bt.as_mut_ptr();
        while idx < target_idx {
            let h = hash_at::<MLS, HASH_LOG>(win, idx, table_log);
            debug_assert!(h < table_len);
            let v = PackedPos::pack(win_base + idx as u64);
            let slot = v.ring_base(bt_mask);
            debug_assert!(slot + 1 < bt_len);
            let slot = bt.add(slot);
            *slot = *table.add(h);
            *slot.add(1) = UNSORTED;
            *table.add(h) = v.slot();
            idx += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stored value resolves to the exact window index it was packed at,
    /// across 4 GiB wraps on both sides, and `ring_base` masks the stored
    /// form onto the ring, two slots per position.
    #[test]
    fn packed_pos_roundtrip_across_cycles() {
        for win_base in [0u64, 1, 4096, 0xffff_fffe, 0x1_0000_0000, 0x0100_0000_0000] {
            for abs in [0u32, 1, 2, 1000, 0xffff_ffff] {
                let v = PackedPos::pack(win_base + abs as u64);
                assert_eq!(
                    v.index(win_base as u32),
                    abs as usize,
                    "win_base {win_base:#x} abs {abs:#x}"
                );
            }
        }
        assert_eq!(PackedPos::from_slot(7).ring_base(0xff), 14);
        assert_eq!(PackedPos::from_slot(0x100).ring_base(0xff), 0);
    }

    /// Admission is the floor `pos_low - (span_d - 1)` tested in the entry
    /// domain: outside the phantom band it accepts the whole span and rejects
    /// the position one span back; inside the band, which a read position only
    /// reaches by crossing a 4 GiB boundary, it loses the candidates whose
    /// stored form wrapped below the read position. The null link is rejected
    /// in both regimes.
    /// Synthetic span at the true boundary scale: no 4 GiB frame is built, the
    /// read position is injected.
    #[test]
    fn null_link_is_dead_at_the_4_gib_boundary() {
        const SPAN_D: u32 = 1 << 20;
        // The phantom band: the null link's 64-bit distance rebuilds inside
        // the span, so a stored-form test is what rejects it. The floor is
        // exact on the candidates whose stored form stays above the wrapped
        // floor and drops the ones that wrapped below the read position.
        for pos in [
            0x1_0000_0001u64,
            0x1_0000_1000,
            0x2_0000_0001,
            0x0100_0000_8000,
        ] {
            let pos_low = pos as u32;
            let admit = Admit::new(pos_low, SPAN_D);
            assert!(
                pos_low > 0 && pos_low < SPAN_D,
                "pos {pos:#x} is outside the phantom band"
            );
            assert!(!admit.admits(PackedPos::NULL), "pos {pos:#x}");
            // `pos - 2` packs above the wrapped floor whenever its own form
            // stays in the period's top part, and below it otherwise.
            let wrapped = PackedPos::pack(pos - 2);
            assert_eq!(
                admit.admits(wrapped),
                wrapped.slot() > pos_low,
                "pos {pos:#x}"
            );
        }
        // Outside the band the floor stands in for the whole window, across
        // read positions above 4 GiB, and rejects the position one span back.
        for pos in [
            SPAN_D as u64,
            0x1_0000_1000 + SPAN_D as u64,
            0x0100_0000_8000 + SPAN_D as u64,
        ] {
            let admit = Admit::new(pos as u32, SPAN_D);
            assert!(!admit.admits(PackedPos::NULL), "pos {pos:#x}");
            for d in [1u32, 2, 7, SPAN_D / 2, SPAN_D - 1] {
                assert!(
                    admit.admits(PackedPos::pack(pos - d as u64)),
                    "pos {pos:#x} d {d}"
                );
            }
            assert!(
                !admit.admits(PackedPos::pack(pos - SPAN_D as u64)),
                "pos {pos:#x}"
            );
        }
    }
}

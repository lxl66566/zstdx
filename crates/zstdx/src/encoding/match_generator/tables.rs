//! Hash-table maintenance and the emit helpers of the fast/dfast/chain
//! scans: the fused head/second table pair, position packing, inserts and
//! backfills, the chain walk, and the job-start table clear.

use alloc::vec::Vec;
use core::num::NonZero;

use super::{
    MIN_MATCH, PREFILL_STRIDE,
    gates::{CoveredFill, RampGate},
    hash::{
        ChainHashWidth, RUNTIME_LOG, extend_match, extend_match_gap, hash_at_log, hash_at_width,
        hash_width_word, hash5_log, hash8_at_log, hash8_word, read4, read8,
    },
    parse_row::prefetch_l1,
};
use crate::{
    common::overrun,
    decoding::sequence_execution::do_offset_history,
    encoding::{SeqWord, hugepage::HugeBuf, seq_codes::pack_seq},
};

/// The fast/dfast/chain/row strategies' two tables in one allocation —
/// `buf[..second]` the head hash table, `buf[second..]` the second table
/// (the dfast short hash or the chain links; the row family runs the whole
/// buffer as its packed grid, `second == len`), u32 entries (see
/// [`pack_pos`]). One buffer keeps a single base pointer live in the scan
/// loops: the second table's accesses are displacements off it instead of
/// a second hot pointer. Hugepage-backed past [`HugeBuf`]'s threshold.
///
/// The split is the struct's invariant (`second <= buf.len()`), and every
/// geometry change moves both fields together through the resize entries
/// below — a bare buffer resize leaves a stale span that slices past the
/// allocation (R68). Content reads and writes go through the span
/// accessors.
#[derive(Clone)]
pub(super) struct HeadTables {
    buf: HugeBuf<u32>,
    second: usize,
}

impl HeadTables {
    /// Fresh zeroed pair: `heads` head entries plus `total - heads`
    /// second-table entries.
    pub(super) fn zeroed(heads: usize, total: usize) -> Self {
        debug_assert!(heads <= total);
        Self {
            buf: HugeBuf::zeroed(total),
            second: heads,
        }
    }

    /// Overwrite from a captured pair, keeping this allocation when the
    /// lengths match: `Clone::clone_from` on the derived type would clone the
    /// buffer into a fresh mapping instead of copying in place.
    #[cfg(feature = "std")]
    pub(super) fn reuse_from(&mut self, src: &Self) {
        debug_assert_eq!(self.buf.len(), src.buf.len());
        if self.buf.len() == src.buf.len() {
            let bytes = self.buf.len() * size_of::<u32>();
            // SAFETY: both buffers hold `bytes` initialized bytes and are
            // disjoint (the live builder pair and a returned spare). The
            // streaming copy keeps the snapshot write out of the cache the
            // adopters' parses are using.
            unsafe {
                crate::common::nt_copy::copy(
                    core::slice::from_raw_parts(src.buf.as_ptr().cast::<u8>(), bytes),
                    core::slice::from_raw_parts_mut(self.buf.as_mut_ptr().cast::<u8>(), bytes),
                );
            }
        } else {
            self.buf.clone_from(&src.buf);
        }
        self.second = src.second;
    }

    /// The empty pair (the tree families carry no fused table).
    pub(super) fn empty() -> Self {
        Self {
            buf: HugeBuf::new(),
            second: 0,
        }
    }

    /// Rebuild from scratch: `heads` head entries and `total - heads`
    /// second-table entries, all zeroed. Any head-size change drops the
    /// whole buffer (the keep entries below only preserve a matching head
    /// span).
    pub(super) fn rebuild(&mut self, heads: usize, total: usize) {
        debug_assert!(heads <= total);
        *self = Self::zeroed(heads, total);
    }

    /// Keep the head span and its entries, rebuild the second table at
    /// `total` total entries: truncate to the head span, then re-extend
    /// (resize zeroes only the new tail — the fresh-second-table
    /// behavior). `total == head_len` drops the second table (the fast
    /// family's kept-heads truncate).
    pub(super) fn rebuild_second(&mut self, total: usize) {
        self.buf.truncate(self.second);
        self.buf.resize_zeroed(total);
    }

    /// Re-cut the head span at `heads` on the kept buffer (truncate, or
    /// zero-extend). The rows-kept lockstep entry: two row levels can
    /// share a row count at different hash logs (the source-length clamp
    /// shrinks the head table one log per row_log step), so the span
    /// resizes while the buffer still names the old length — the split
    /// moves here, in one place, or a stale larger span would later slice
    /// past the buffer (R68).
    pub(super) fn rehead(&mut self, heads: usize) {
        self.second = heads;
        self.buf.truncate(heads);
        self.buf.resize_zeroed(heads);
    }

    /// Drop the keep-eligibility so the next resize's head-span check
    /// misses and [`Self::rebuild`] runs: the dictionary row swap's
    /// foreign-layout guard (a kept dfast/row buffer would seed the chain
    /// head with `pack_pos` entries where it wants `pack_head`, on
    /// <= 8 KiB frames where the logs clamp to 14).
    pub(super) fn force_fresh(&mut self) {
        self.second = 0;
    }

    /// Full overwrite from a captured seed image: the buffer takes the
    /// image's length (reusing the backing at equal length) and content,
    /// and the split takes the image's value — the pair moves together.
    #[cfg(feature = "std")]
    pub(super) fn restore(&mut self, tables: &[u32], second: usize) {
        debug_assert!(second <= tables.len());
        if self.buf.len() != tables.len() {
            self.buf = HugeBuf::zeroed(tables.len());
        }
        if !tables.is_empty() {
            self.buf.copy_from_slice(tables);
        }
        self.second = second;
    }

    /// Total entry count (both spans).
    #[inline]
    pub(super) fn len(&self) -> usize {
        self.buf.len()
    }

    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Head-span length (the split point).
    #[inline]
    pub(super) fn head_len(&self) -> usize {
        self.second
    }

    /// Second-span length.
    #[inline]
    pub(super) fn second_len(&self) -> usize {
        self.buf.len() - self.second
    }

    /// The head hash table (read form; the scans take the mut forms, the
    /// only reader is the test-only state-equivalence check).
    #[cfg(all(test, feature = "std"))]
    #[inline]
    pub(super) fn heads(&self) -> &[u32] {
        &self.buf[..self.second]
    }

    #[inline]
    pub(super) fn heads_mut(&mut self) -> &mut [u32] {
        &mut self.buf[..self.second]
    }

    /// The second table.
    #[inline]
    pub(super) fn second(&self) -> &[u32] {
        &self.buf[self.second..]
    }

    #[inline]
    pub(super) fn second_mut(&mut self) -> &mut [u32] {
        &mut self.buf[self.second..]
    }

    /// Both spans at once, split at the head span.
    #[inline]
    pub(super) fn split(&mut self) -> (&mut [u32], &mut [u32]) {
        self.buf.split_at_mut(self.second)
    }

    /// The whole allocation: contents clears, and the row family's single
    /// packed table (its strategies hold `head_len == len`).
    #[cfg(any(feature = "std", test))]
    #[inline]
    pub(super) fn buf(&self) -> &[u32] {
        &self.buf
    }

    #[inline]
    pub(super) fn buf_mut(&mut self) -> &mut [u32] {
        &mut self.buf
    }

    /// Handles over the chain strategy's pair: the head table spans the
    /// head entries at `head_log`, the chain links the second span (their
    /// absolute keys mask against their own length).
    #[inline(always)]
    pub(super) fn chain_pair(&mut self, head_log: u32) -> (TableHandle, TableHandle) {
        debug_assert_eq!(self.second, 1usize << head_log);
        let (heads, links) = self.split();
        (
            TableHandle::at(heads.as_mut_ptr(), head_log),
            TableHandle::of_slice(links),
        )
    }

    /// Handles over the dfast pair: the long table spans the head entries
    /// at `long_log`, the small table follows at `split` — the one
    /// allocation's fixed displacement, so the scan loops keep a single
    /// table base live. Known-log instantiations pass their compile-time
    /// head size (equal to the span by the sizing that picked the row), so
    /// the displacement folds into the addressing mode's immediate and
    /// stays off the register live set.
    #[inline(always)]
    pub(super) fn dfast_pair(
        &mut self,
        split: usize,
        long_log: u32,
        small_log: u32,
    ) -> (TableHandle, TableHandle) {
        debug_assert_eq!(self.second, split);
        debug_assert_eq!(split, 1usize << long_log);
        debug_assert_eq!(self.buf.len() - self.second, 1usize << small_log);
        // SAFETY: the small table's span starts at the split entry, inside
        // the allocation.
        unsafe {
            (
                TableHandle::at(self.buf.as_mut_ptr(), long_log),
                TableHandle::at(self.buf.as_mut_ptr().add(split), small_log),
            )
        }
    }
}

/// Copy handle over one u32 table with power-of-two slot count: the base
/// pointer plus the slot mask. The head hash tables, the dfast pair and
/// the chain links share the shape. By value with `#[inline(always)]`
/// accessors, so a handle stays two SROA'd registers in the scan loops
/// (the slice-borrow form kept the base pointer stack-resident; see the
/// fast/dfast loop notes). `get`/`put` take a masked index and assert it;
/// the absolute-key forms mask here, which is the chain links' contract
/// (see `emit_chain`'s note on the walk side's indexing).
#[derive(Clone, Copy)]
pub(super) struct TableHandle {
    ptr: *mut u32,
    /// Slot count minus one.
    mask: usize,
}

impl TableHandle {
    /// Handle over `1 << log` slots at `ptr`. The allocation must cover
    /// the slots; the hash supplies the masking (a fill may pass a log
    /// below the allocation's, the scans' log always matches it).
    #[inline(always)]
    pub(super) fn at(ptr: *mut u32, log: u32) -> Self {
        debug_assert!(log < 32);
        Self {
            ptr,
            mask: (1usize << log) - 1,
        }
    }

    /// Handle over a whole slice (the chain links: their keys mask
    /// against the table size, not a separate log).
    #[inline(always)]
    pub(super) fn of_slice(t: &mut [u32]) -> Self {
        debug_assert!(t.len().is_power_of_two());
        Self {
            ptr: t.as_mut_ptr(),
            mask: t.len() - 1,
        }
    }

    /// Slot load; `h` is a masked index.
    #[inline(always)]
    pub(super) fn get(self, h: usize) -> u32 {
        debug_assert!(h <= self.mask);
        // SAFETY: h names a slot — at most `mask` (the assert), and the
        // allocation covers `mask + 1` slots (the constructors' contract).
        unsafe { *self.ptr.add(h) }
    }

    /// Slot store; [`get`]'s index contract.
    #[inline(always)]
    pub(super) fn put(self, h: usize, v: u32) {
        debug_assert!(h <= self.mask);
        // SAFETY: as `get`.
        unsafe { *self.ptr.add(h) = v };
    }

    /// [`get`] keyed by an absolute position masked here.
    #[inline(always)]
    pub(super) fn get_abs(self, abs: u64) -> u32 {
        self.get(abs as usize & self.mask)
    }

    /// [`put`] keyed by an absolute position masked here.
    #[inline(always)]
    pub(super) fn put_abs(self, abs: u64, v: u32) {
        self.put(abs as usize & self.mask, v);
    }

    /// Pointer to the slot `h` names: the fill prefetches the line it is
    /// about to write. [`get`]'s index contract.
    #[inline(always)]
    pub(super) fn slot_ptr(self, h: usize) -> *const u32 {
        debug_assert!(h <= self.mask);
        // SAFETY: h names a slot (the assert), and the allocation covers
        // `mask + 1` slots (the constructors' contract).
        unsafe { self.ptr.add(h) }
    }

    /// [`Self::slot_ptr`] keyed by an absolute position, the key
    /// [`Self::put_abs`] writes under.
    #[inline(always)]
    pub(super) fn abs_slot_ptr(self, abs: u64) -> *const u32 {
        self.slot_ptr(abs as usize & self.mask)
    }

    /// The linked head insert (the chain strategies' newest-wins form):
    /// the previous head moves to the position's chain link, the packed
    /// head takes the slot. The link key is the ABSOLUTE position — the
    /// walk side resolves candidates absolutely, so a window-relative
    /// index diverges from it once win_base stops being a multiple of
    /// the chain size (see the note on `emit_chain`'s loop).
    #[inline(always)]
    pub(super) fn put_linked(self, links: TableHandle, h: usize, abs: u64, origin: u64) {
        let head = self.get(h);
        links.put_abs(abs, head);
        self.put(h, pack_head(abs, origin));
    }
}

/// Read-only handle over one dictionary-side u32 table (the attached half of
/// the fast/dfast dual-state search; see [`DictMatchTables`]). By value like
/// [`TableHandle`], with a const base pointer and slot mask.
#[derive(Clone, Copy)]
pub(super) struct ReadTableHandle {
    ptr: *const u32,
    mask: usize,
}

impl ReadTableHandle {
    /// Handle over `1 << log` read-only slots. The slice must cover the whole
    /// table; the caller keeps it alive for the handle's use.
    #[cfg(feature = "std")]
    #[inline(always)]
    pub(super) fn of_slice(slice: &[u32], log: u32) -> Self {
        debug_assert_eq!(slice.len(), 1usize << log);
        Self {
            ptr: slice.as_ptr(),
            mask: (1usize << log) - 1,
        }
    }

    /// Placeholder for the non-attached scan instantiations: never read.
    #[inline(always)]
    pub(super) fn dummy() -> Self {
        Self {
            ptr: core::ptr::null(),
            mask: 0,
        }
    }

    /// Slot load; `h` is a masked index.
    #[inline(always)]
    pub(super) fn get(self, h: usize) -> u32 {
        debug_assert!(h <= self.mask);
        // SAFETY: h is masked to the table's `1 << log` slots, and the slice
        // the handle was built from is alive for the scan.
        unsafe { *self.ptr.add(h) }
    }
}

/// Read-only dictionary-side match tables attached to a dictionary frame for
/// the fast/dfast dual-state search. The layout mirrors [`HeadTables`]:
/// `data[..second]` is the head (fast; dfast long) table, `data[second..]`
/// the dfast short table; a fast table keeps `second == data.len()`. Entries
/// are the seeding's own unbiased `pack_pos` values.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(super) struct DictMatchTables {
    data: Vec<u32>,
    second: usize,
}

#[cfg_attr(not(feature = "std"), allow(dead_code))]
impl DictMatchTables {
    pub(super) fn new(data: Vec<u32>, second: usize) -> Self {
        debug_assert!(second <= data.len());
        Self { data, second }
    }

    #[inline]
    pub(super) fn buf(&self) -> &[u32] {
        &self.data
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.data.len()
    }

    #[inline]
    pub(super) fn head_len(&self) -> usize {
        self.second
    }

    #[inline]
    pub(super) fn heads(&self) -> &[u32] {
        &self.data[..self.second]
    }

    #[inline]
    pub(super) fn second(&self) -> &[u32] {
        &self.data[self.second..]
    }
}

// The opt strategies' never-valid table entry (see [`super::opt`] for the
// biased monotone-position form).
pub(super) const EMPTY: u32 = 0;

/// Encode an absolute position as a fast/dfast/chain table entry. The +1
/// bias keeps a zeroed slot dead (no position maps to zero), so fresh and
/// unwritten slots never resolve; position `2^32 - 1` collides with the
/// sentinel — one dead insert per 4 GiB cycle, pure noise.
#[inline(always)]
pub(in crate::encoding) fn pack_pos(abs: u64) -> u32 {
    (abs as u32).wrapping_add(1)
}

/// [`pack_pos`] on the chain heads' origin-shifted coordinates: the scan
/// side subtracts the same shift back out of its own position (see
/// `chain_search`'s `q`), so the shift cancels for live entries while a
/// stale entry — written under an earlier origin — keeps its advance and
/// lands far beyond the window reach. `head_origin` on the driver owns
/// the shift; the fast/dfast tables never advance it and stay on plain
/// `pack_pos` semantics.
#[inline(always)]
pub(super) fn pack_head(abs: u64, origin: u64) -> u32 {
    pack_pos(abs).wrapping_add(origin as u32)
}

/// Resolve a chain head/link entry (see [`pack_head`]) against the scan
/// position's own entry value `q = pos + origin + 1` in the u64 domain:
/// live entries (written under the current origin, whose `p + origin + 1`
/// the origin cap keeps below 2^32) resolve to their exact distance;
/// stale entries carry their advance and land far beyond the reach; the
/// empty sentinel resolves to `q >= pos + 1 > reach` — rejected by the
/// admission compare's own arithmetic, no explicit check (the u32-domain
/// form saved the u64 add per read but needed one, a measured +4% Ir on
/// the walk-heavy shapes).
#[inline(always)]
fn entry_dist(entry: u32, q: u64) -> u64 {
    q.wrapping_sub(entry as u64)
}

/// Decode a fast/dfast/chain entry against the scanning position `pos`:
/// the entry's high bits were truncated, so rebuild them from `pos` and
/// unwrap one 4 GiB cycle when the value landed above it. Live entries are
/// strictly older than `pos`, so a reconstruction at or above it wraps —
/// and a wrap that underflows unmasks a stale entry from an earlier frame
/// (whose positions share no domain with `pos`); those die like empty
/// slots. The caller's window-range check and the byte compare behind it
/// decide the rest.
///
/// The scan loops now resolve entries as distances (see [`chain_search`]
/// and the fast/dfast `resolve` closures), so only the entry-roundtrip
/// tests exercise this exact form.
#[cfg(test)]
#[inline(always)]
pub(super) fn unpack_pos(entry: u32, pos: u64) -> Option<u64> {
    if entry == 0 {
        return None;
    }
    let cand = (pos & !(u32::MAX as u64)) + entry as u64 - 1;
    let cand = if cand >= pos {
        cand.checked_sub(1 << 32)?
    } else {
        cand
    };
    Some(cand)
}

/// A scan position in the window's two coordinate forms at once: the
/// absolute position and the window base it indexes against. The chain and
/// row searches take their scan position as this type, so the window-index
/// form exists only as a derivation off one constructor — an `idx`/
/// `win_base` pair that drifted apart at a call site cannot reach a search
/// body (the raw pair crossed the helper boundary before, with the
/// `abs = win_base + idx` relation implicit).
///
/// The search bodies destructure to raw locals right at entry and keep them
/// raw through the loops: typing the walk's own locals re-rolled its
/// register allocation (the PackedPos lesson).
#[derive(Clone, Copy)]
pub(super) struct WinPos {
    base: u64,
    abs: u64,
}

impl WinPos {
    /// The position `abs` inside the window based at `base`. The scan bars
    /// hold `abs >= base` (the cursor only grows from the window floor),
    /// which every derived form relies on.
    #[inline(always)]
    pub(super) fn new(base: u64, abs: u64) -> Self {
        debug_assert!(abs >= base);
        Self { base, abs }
    }

    /// The absolute form.
    #[inline(always)]
    pub(super) fn abs(self) -> u64 {
        self.abs
    }

    /// The window base (the index form's zero point).
    #[inline(always)]
    pub(super) fn base(self) -> u64 {
        self.base
    }

    /// The window-index form: how deep `abs` sits into the window.
    #[inline(always)]
    pub(super) fn idx(self) -> usize {
        (self.abs - self.base) as usize
    }
}

/// Chain-walk search from the hash head `entry` at the scan position `pos`,
/// returning the longest match's (length, candidate window index) —
/// `(0, usize::MAX)` when nothing matched. Every candidate is beat-checked,
/// so stale chain links (see the sparse fill in rep1_chain) only cost probes,
/// never correctness.
///
/// The head entry is passed in (not loaded) because the caller's insert
/// block links its chain slot to the same value: the position is hashed and
/// the head read exactly once per scan step (nothing writes the table
/// between the probe and the insert). `#[inline(always)]` with the same
/// budget rationale as [`TableEmit::rep1_chain`]: left to its own judgment
/// the inliner outlines the body (two call sites in one scan loop), and the
/// calling convention — a closure environment re-loaded per call plus a
/// dozen stack round-trips — measured at ~66% of json.balanced cycles.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(super) fn chain_search(
    win: &[u8],
    links: TableHandle,
    pos: WinPos,
    entry: u32,
    block_end: u64,
    search_depth: usize,
    max_window: u64,
    origin: u64,
    ramp: RampGate,
) -> (usize, usize) {
    // The typed crossing ends here: the walk's own arithmetic stays on the
    // raw locals below (the type's doc).
    let idx = pos.idx();
    let pos_abs = pos.abs();
    let win_base = pos.base();
    // Oldest usable candidate age: within the level window and inside the
    // live window buffer, folded into one distance compare (below) — the
    // same resolve form as the fast loop's.
    let reach = (pos_abs - win_base).min(max_window);
    let mut best_len = 0usize;
    let mut best_cand = usize::MAX;
    let mut tried = 0usize;
    // The scan position's own entry value under the current origin (u64
    // domain; see [`entry_dist`]).
    let q = pos_abs.wrapping_add(origin).wrapping_add(1);
    let mut raw_dist = entry_dist(entry, q);
    // `dist - 1 < reach` admits exactly dist ∈ [1, reach]: dist 0 is a
    // stale slot holding this very position (pack_pos is injective per
    // 4-GiB cycle, but old-cycle slots alias anything), whose candidate
    // would byte-compare against itself; larger dist covers the empty
    // sentinel's mapped 0 via the wrap, stale-origin and 4-GiB-cycle
    // entries, and at-or-newer-than-pos reconstructions. The walk's
    // monotone (links target strictly older positions) keeps an
    // out-of-window dist the exact break the old candidate-floor check
    // was. The subtraction is wrapping for the same reason: dist 0 must
    // wrap to u64::MAX to be rejected, not panic in debug builds.
    while tried < search_depth && raw_dist.wrapping_sub(1) < reach {
        // The admission compare just proved the distance ∈ [1, reach], so
        // it is NonZero-typed from the admission to its only use — a
        // dist-0 self-compare cannot re-enter the walk's arithmetic even
        // if a later edit reworks the admission.
        debug_assert!(raw_dist != 0);
        // SAFETY: the loop condition admits the distance into [1, reach]
        // (reach is window-bounded, far below u64::MAX), so it is nonzero.
        let dist = unsafe { NonZero::new_unchecked(raw_dist) };
        let cand_abs = pos_abs - dist.get();
        let cand = (cand_abs - win_base) as usize;
        // Beat-check (libzstd's "potentially better" read): the 4 bytes
        // ending at best_len+1 decide whether the candidate can strictly
        // improve, so most hash collisions reject on one load instead of a
        // full extend. With no best yet the probe sits at 0, the plain
        // first-4 compare. The probe stays inside the block: still looping
        // means best_len is short of the block end (the break below fires
        // otherwise), so [probe, probe+4) ends at most at the block end.
        let probe = best_len.saturating_sub(3);
        if !ramp.blocks(pos_abs, cand_abs) && read4(win, cand + probe) == read4(win, idx + probe) {
            let ml = extend_match(win, idx, cand);
            if ml > best_len {
                best_len = ml;
                best_cand = cand;
                // Cannot be improved on within this block.
                if pos_abs + ml as u64 >= block_end {
                    break;
                }
            }
        }
        tried += 1;
        let entry = links.get_abs(cand_abs);
        raw_dist = entry_dist(entry, q);
    }
    (best_len, best_cand)
}

/// Store `pos` as the newest position for its hash into `table`'s `log`
/// slots, in the fast/dfast tables' epoch coordinates (`pos.abs() -
/// shift`, the driver's `fast_shift`). Caller guarantees the position's
/// window index has at least 5 bytes of window behind it.
#[inline(always)]
pub(super) fn insert_at(
    win: &[u8],
    table: TableHandle,
    pos: WinPos,
    shift: u64,
    log: u32,
    bias: u32,
) {
    table.put(
        hash_at_log(win, pos.idx(), log),
        pack_pos(pos.abs() - shift).wrapping_add(bias),
    );
}

/// Two consecutive head inserts from one window-word load: the second
/// position's 5-byte hash reads bytes `idx+1..=idx+5`, all inside the
/// first position's 8-byte word. Caller guarantees both positions are at
/// or below the insert bound.
#[inline(always)]
fn insert_pair_at(win: &[u8], table: TableHandle, win_base: u64, pos: u64, log: u32, bias: u32) {
    #[cfg(feature = "scan_census")]
    crate::encoding::match_generator::census::add(
        crate::encoding::match_generator::census::Ev::CoveredIns,
        2,
    );
    let idx = (pos - win_base) as usize;
    let v = read8(win, idx);
    let entry = pack_pos(pos).wrapping_add(bias);
    table.put(hash5_log(v, log), entry);
    table.put(hash5_log(v >> 8, log), entry.wrapping_add(1));
}

/// Dictionary-load backfill of one stride group's skipped positions (the
/// `[1, PREFILL_STRIDE)` offsets after `idx`): a position claims its slot
/// only while the slot is still empty, so the stride grid's newest-wins
/// inserts are untouched and the oldest twin of an otherwise-idle slot
/// survives (libzstd's `ZSTD_dtlm_full` fill). 5-byte hash variant.
pub(super) fn backfill_empty(
    table: TableHandle,
    win: &[u8],
    pos: WinPos,
    shift: u64,
    log: u32,
    last: usize,
) {
    let base = pos.base();
    let idx = pos.idx();
    for p in 1..PREFILL_STRIDE {
        let q = idx + p;
        if q < last {
            let h = hash_at_log(win, q, log);
            if table.get(h) == 0 {
                table.put(h, pack_pos(base + q as u64 - shift));
            }
        }
    }
}

/// [`backfill_empty`]'s 8-byte hash variant (the dfast long table).
pub(super) fn backfill8_empty(
    table: TableHandle,
    win: &[u8],
    pos: WinPos,
    shift: u64,
    log: u32,
    last: usize,
) {
    let base = pos.base();
    let idx = pos.idx();
    for p in 1..PREFILL_STRIDE {
        let q = idx + p;
        if q < last {
            let h = hash8_at_log(win, q, log);
            if table.get(h) == 0 {
                table.put(h, pack_pos(base + q as u64 - shift));
            }
        }
    }
}

/// [`insert_at`] with the chain link written too: the head insert parks a
/// candidate position whose chain slot the walk side reads, so every head
/// entry needs its link (see `prefill_window`'s stale-slot notes — a
/// link-less head entry parks the walk on a slot whose content depends on
/// whatever earlier job last wrote it).
#[inline(always)]
pub(super) fn insert_linked_at(
    win: &[u8],
    heads: TableHandle,
    links: TableHandle,
    pos: WinPos,
    log: u32,
    width: ChainHashWidth,
    origin: u64,
) {
    let h = hash_at_width(win, pos.idx(), log, width);
    heads.put_linked(links, h, pos.abs(), origin);
}

/// [`insert_linked_at`] over the grid `[from, last)` at `stride`, with both
/// lines of every insert prefetched a block ahead: the head slot is a random
/// slot of the multi-MiB head table and the link slot a random key of the
/// position-keyed link table, so the loop retires on its own write-allocate
/// misses. A 64-position block's hashes are computed and both lines
/// prefetched first, then the block is inserted in order — the same insert
/// stream, one line fetch earlier.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(super) fn chain_fill_grid(
    win: &[u8],
    heads: TableHandle,
    links: TableHandle,
    base: u64,
    log: u32,
    width: ChainHashWidth,
    origin: u64,
    from: usize,
    last: usize,
    stride: usize,
) {
    const BLOCK: usize = 64;
    let mut hashes = [0usize; BLOCK];
    let mut idx = from;
    while idx < last {
        let end = last.min(idx + BLOCK * stride);
        let mut n = 0;
        let mut i = idx;
        while i < end {
            let h = hash_at_width(win, i, log, width);
            // SAFETY: both indices are masked into their tables
            // (`hash_at_width` masks the head slot, `abs_slot_ptr` the link
            // slot); prefetch tolerates any address regardless.
            unsafe {
                prefetch_l1(heads.slot_ptr(h).cast());
                prefetch_l1(links.abs_slot_ptr(base + i as u64).cast());
            }
            hashes[n] = h;
            n += 1;
            i += stride;
        }
        for (k, &h) in hashes[..n].iter().enumerate() {
            heads.put_linked(links, h, base + (idx + k * stride) as u64, origin);
        }
        idx = end;
    }
}

/// Push one sequence's literals and packed code/add-bits streams, and
/// update the repeated-offset history. Shared by the fast, chain and opt
/// emit paths; returns the literal length and the window-relative match end.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(in crate::encoding) fn push_seq_packed(
    win: &[u8],
    win_base: u64,
    anchor: u64,
    start: usize,
    match_len: usize,
    of_value: u32,
    rep: &mut [u32; 3],
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> (u32, usize) {
    // The anchor lives inside the window and every match starts at or
    // after it (the scans' construction), so neither cursor subtraction
    // can wrap.
    let anchor_idx = (anchor - win_base) as usize;
    let ll = (start - anchor_idx) as u32;
    // Most sequences carry only a handful of literals; an out-of-line memcpy
    // per match costs more than the copy itself. Half the sequences on
    // structured data are repcode chains with no literals at all — their
    // copy is skipped outright.
    let lits = &win[anchor_idx..start];
    #[cfg(feature = "scan_census")]
    crate::encoding::match_generator::census::add(
        crate::encoding::match_generator::census::Ev::LitStageBytes,
        lits.len() as u64,
    );
    if ll == 0 {
        // The emit path only needs the history update; the resolved
        // offset is the decoder's business.
        let _ = do_offset_history(of_value, 0, rep);
        seqs.push(pack_seq(0, match_len as u32, of_value));
        return (0, start + match_len);
    }
    if lits.len() <= 8 && anchor_idx + 8 <= win.len() {
        let v = read8(win, anchor_idx);
        // SAFETY: the scan's per-block reserve (start_matching_codes)
        // covers the 8-byte store — the block's literals stay inside the
        // reserved span — and the publish keeps the length at the written
        // prefix, so `literals` never exposes uninitialized bytes. The
        // little-endian store reproduces read8's little-endian value as
        // the same bytes on every target.
        unsafe {
            let end = literals.len();
            overrun::store_u64(literals, end, v);
            overrun::publish_len(literals, end + lits.len());
        }
    } else {
        literals.extend_from_slice(lits);
    }
    let _ = do_offset_history(of_value, ll, rep);
    seqs.push(pack_seq(ll, match_len as u32, of_value));
    (ll, start + match_len)
}

/// Index a match's covered range (the chain strategies' fill policy).
/// Short matches keep every position (the dense-interior rows need the
/// phase coverage), long matches only a coarse grid, and every covered
/// position enters through [`insert_linked_at`]: a head entry without
/// its link parks a candidate the walk side cannot trust. Outlined from
/// [`TableEmit::emit_linked`] (see there).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(super) fn insert_covered(
    win: &[u8],
    table: TableHandle,
    links: TableHandle,
    win_base: u64,
    start: usize,
    match_len: usize,
    insert_max: u64,
    log: u32,
    fill: CoveredFill,
    width: ChainHashWidth,
    origin: u64,
) {
    macro_rules! put {
        ($pos:expr) => {
            insert_linked_at(win, table, links, $pos, log, width, origin)
        };
    }
    if match_len <= 16 {
        let end = (win_base + (start + match_len) as u64).min(insert_max);
        let mut p = win_base + start as u64;
        // The clamped end can fall below p — tiny windows saturate
        // insert_max to win_base, and rep-chain tails emit to MIN_MATCH of
        // the block end, not HASH_READ. Bail on the empty range: the
        // wrapped `end - p` below would peel-insert one position whose
        // hash reads past the window (fuzz-found heap overread).
        if p >= end {
            return;
        }
        // The `p >= end` guard above proves the pair order, so the naked
        // span arithmetic below cannot wrap.
        // Density-gated stride-2 form first, so the dense path below stays
        // instruction-identical on the shapes that never gate (the branch
        // lives in this outlined body, never in the scan loop).
        if fill == CoveredFill::Strided {
            // Kept rolled: the modal gated match holds 3-4 stride-2
            // inserts, where an unrolled pair form's peel and tail checks
            // cost more than they save (measured on dll100).
            while p < end {
                put!(WinPos::new(win_base, p));
                p += 2;
            }
            return;
        }
        // Peel the odd tail before the loop: `while p < end` alone unrolls
        // mod 2 behind a per-entry parity guard that mispredicts on every
        // other insert (measured on json.fastest).
        if (end - p) & 1 == 1 {
            put!(WinPos::new(win_base, p));
            p += 1;
        }
        while p < end {
            put!(WinPos::new(win_base, p));
            put!(WinPos::new(win_base, p + 1));
            p += 2;
        }
    } else if fill == CoveredFill::DictDense {
        // Dictionary-row chain emits fill the whole interior (see the
        // variant): near-duplicate dict twins sit on every phase.
        let end = (win_base + (start + match_len) as u64).min(insert_max);
        let mut p = win_base + start as u64;
        // The `p < end &&` short-circuit is the wrap-safety: the naked
        // subtraction only evaluates on the ordered side of it (an empty
        // span when the clamp put the end at/below the match start).
        if p < end && (end - p) & 1 == 1 {
            put!(WinPos::new(win_base, p));
            p += 1;
        }
        while p < end {
            put!(WinPos::new(win_base, p));
            p += 1;
        }
    } else {
        let base = win_base + start as u64;
        // match_len > 16 on this branch, so the -2 cannot wrap.
        let hi = base + match_len as u64 - 2;
        if hi <= insert_max {
            let lo = base + 2;
            put!(WinPos::new(win_base, lo));
            if hi > lo {
                put!(WinPos::new(win_base, hi));
            }
        }
    }
}

/// Shared mutable state of the single-table strategies (fast and chain):
/// the head hash table, the output streams and the per-block constants,
/// bundled so the emit helpers stay inside the register argument budget
/// (their former twelve-to-fourteen-argument free signatures moved several
/// arguments through the stack on every call).
pub(super) struct TableEmit<'a> {
    /// The head table as a Copy handle: the scan loops' own probes and the
    /// emit helpers share the one register pair (the slice field kept the
    /// base pointer memory-resident; see the fast loop's SROA note).
    pub(super) table: TableHandle,
    pub(super) literals: &'a mut Vec<u8>,
    pub(super) seqs: &'a mut Vec<SeqWord>,
    pub(super) win_base: u64,
    /// Last absolute position whose hash reads stay inside the window.
    pub(super) insert_max: u64,
    /// Log of `table` (the fast strategy's hash log).
    pub(super) hash_log: u32,
    /// Short-match interior fill policy of this block (density-coupled;
    /// see [`CoveredFill`]). Only the covered fills read it.
    pub(super) covered_fill: CoveredFill,
    /// The chain-table hash width; only the chain arm of [`insert_covered`]
    /// reads it.
    pub(super) width: ChainHashWidth,
    /// The chain heads' coordinate origin (`head_origin` on the driver);
    /// only the chain emit paths read it — the fast strategy's tables
    /// never advance it.
    pub(super) origin: u64,
    /// The covered fill starts at the scan's insert frontier (the
    /// dictionary-armed greedy row's exact-once discipline: every
    /// position enters the tables exactly once, in its own bucket).
    /// Only the chain emission reads it.
    pub(super) exact_once: bool,
}

impl TableEmit<'_> {
    /// The fast family's covered fill, outlined for the same inliner-budget
    /// reason as [`insert_covered`] but reading the fill constants off the
    /// emit context: the fast rows have no chain table, no origin and no
    /// dictionary fill, so the call carries three register arguments where
    /// the general form passes five stack slots and reloads the caller's
    /// context after the return (the fill sites sit inside the scan loop,
    /// once per emitted sequence).
    ///
    /// Short matches keep every covered position (they carry the alignment
    /// coverage on structured data); long matches only index two anchors —
    /// one just inside the start, one just before the end (zstd fast's fill
    /// policy): the scan loop already indexes the positions it probes, so
    /// interior coverage only needs seed points for the phases the scan
    /// skips over. Both anchors need [`HASH_READ`] bytes of window ahead; a
    /// match reaching the insert bound simply leaves them out.
    #[inline(never)]
    pub(super) fn insert_covered_fast(&self, win: &[u8], start: usize, match_len: usize) {
        #[cfg(feature = "scan_census")]
        {
            use crate::encoding::match_generator::census;
            census::add(census::Ev::CoveredCalls, 1);
            census::add(census::Ev::CoveredBytes, match_len as u64);
            if match_len > 16 {
                census::add(census::Ev::CoveredLong, 1);
            }
        }
        // One plain head insert per covered position (the fast tables have
        // no links and no origin; their epoch shift is 0).
        macro_rules! put {
            ($pos:expr) => {{
                #[cfg(feature = "scan_census")]
                crate::encoding::match_generator::census::add(
                    crate::encoding::match_generator::census::Ev::CoveredIns,
                    1,
                );
                insert_at(
                    win,
                    self.table,
                    WinPos::new(self.win_base, $pos),
                    0,
                    self.hash_log,
                    0,
                )
            }};
        }
        if match_len <= 16 {
            let mut p = self.win_base + start as u64;
            let end = (p + match_len as u64).min(self.insert_max);
            // The clamp can fall below p — tiny windows saturate
            // insert_max to win_base, and rep-chain tails emit to
            // MIN_MATCH of the block end, not HASH_READ. Bail on the empty
            // range: the wrapped `end - p` below would peel-insert one
            // position whose hash reads past the window (fuzz-found heap
            // overread).
            if p >= end {
                return;
            }
            // The `p >= end` guard above proves the pair order, so the naked
            // span arithmetic below cannot wrap.
            // Density-gated stride-2 form first, so the dense path below
            // stays instruction-identical on the shapes that never gate
            // (the branch lives in this outlined body, never in the scan
            // loop).
            if self.covered_fill == CoveredFill::Strided {
                // Two stride-2 positions per iteration. The selected tail
                // repeats the last stored position on an even count; that
                // repeated write carries the pair's own slot and value, so
                // the table state matches a single ascending insert run.
                while p + 2 < end {
                    put!(p);
                    put!(p + 2);
                    p += 4;
                }
                let last = if p < end {
                    p
                } else {
                    p.wrapping_sub(2)
                };
                put!(last);
                return;
            }
            while p + 1 < end {
                insert_pair_at(win, self.table, self.win_base, p, self.hash_log, 0);
                p += 2;
            }
            // The unpaired last position on an odd span; on an even span it
            // repeats the pair loop's final write, which leaves the table
            // state unchanged.
            put!(end - 1);
        } else {
            // match_len > 16 on this branch, so the -2 cannot wrap.
            let base = self.win_base + start as u64;
            let hi = base + match_len as u64 - 2;
            if hi <= self.insert_max {
                let lo = base + 2;
                put!(lo);
                if hi > lo {
                    put!(hi);
                }
            }
        }
    }

    /// [`Self::insert_covered_fast`] for an attached dictionary frame: the
    /// writes carry the payload generation bias `tag` (see
    /// `MatchGeneratorDriver::payload_tag`), the scan loop's own stores use.
    /// A non-zero `LOG` folds the hash shift to an immediate at the row's
    /// table geometry; `RUNTIME_LOG` keeps the runtime shift.
    #[inline(never)]
    pub(super) fn insert_covered_fast_attached<const LOG: u32>(
        &self,
        win: &[u8],
        start: usize,
        match_len: usize,
        tag: u32,
    ) {
        #[cfg(feature = "scan_census")]
        {
            use crate::encoding::match_generator::census;
            census::add(census::Ev::CoveredCalls, 1);
            census::add(census::Ev::CoveredBytes, match_len as u64);
            if match_len > 16 {
                census::add(census::Ev::CoveredLong, 1);
            }
        }
        let hash_log = if LOG == RUNTIME_LOG {
            self.hash_log
        } else {
            LOG
        };
        macro_rules! put {
            ($pos:expr) => {{
                #[cfg(feature = "scan_census")]
                crate::encoding::match_generator::census::add(
                    crate::encoding::match_generator::census::Ev::CoveredIns,
                    1,
                );
                insert_at(
                    win,
                    self.table,
                    WinPos::new(self.win_base, $pos),
                    0,
                    hash_log,
                    tag,
                )
            }};
        }
        if match_len <= 16 {
            let mut p = self.win_base + start as u64;
            let end = (p + match_len as u64).min(self.insert_max);
            if p >= end {
                return;
            }
            if self.covered_fill == CoveredFill::Strided {
                while p + 2 < end {
                    put!(p);
                    put!(p + 2);
                    p += 4;
                }
                let last = if p < end {
                    p
                } else {
                    p.wrapping_sub(2)
                };
                put!(last);
                return;
            }
            while p + 1 < end {
                insert_pair_at(win, self.table, self.win_base, p, hash_log, tag);
                p += 2;
            }
            put!(end - 1);
        } else {
            let base = self.win_base + start as u64;
            let hi = base + match_len as u64 - 2;
            if hi <= self.insert_max {
                let lo = base + 2;
                put!(lo);
                if hi > lo {
                    put!(hi);
                }
            }
        }
    }

    /// Emit the sequence for a match covering `match_len` bytes at window
    /// index `start`, update the repeated-offset history, index the covered
    /// range and return the new cursor (which is also the new anchor). The
    /// sequence is pushed straight into the packed code/add-bits streams the
    /// block encoder consumes — the raw (ll, ml, of) triple never gets its
    /// own buffer. The coverage indexing is outlined
    /// ([`Self::insert_covered_fast`]): with it inline, the whole helper
    /// grew past the inliner's budget, and every scan-loop call site paid a
    /// full spill/reload of the emit context (literals/seqs/rep) around the
    /// call.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit<const ATTACH: bool, const LOG: u32>(
        &mut self,
        win: &[u8],
        anchor: u64,
        start: usize,
        match_len: usize,
        of_value: u32,
        rep: &mut [u32; 3],
        tag: u32,
    ) -> u64 {
        #[cfg(feature = "scan_census")]
        {
            use crate::encoding::match_generator::census;
            census::add(census::Ev::Seqs, 1);
            census::add(census::Ev::MlSum, match_len as u64);
            census::add(census::Ev::LitSum, start as u64 - (anchor - self.win_base));
            if of_value == 1 {
                census::add(census::Ev::RepSeqs, 1);
            } else {
                census::add(census::Ev::OffSeqs, 1);
            }
        }
        let (_ll, match_end) = push_seq_packed(
            win,
            self.win_base,
            anchor,
            start,
            match_len,
            of_value,
            rep,
            self.literals,
            self.seqs,
        );
        if ATTACH {
            self.insert_covered_fast_attached::<LOG>(win, start, match_len, tag);
        } else {
            let _ = tag;
            self.insert_covered_fast(win, start, match_len);
        }
        self.win_base + match_end as u64
    }

    /// [`TableEmit::emit`] with the covered fill chain-linked: the chain
    /// strategies' repcode continuation emits through here, and a covered
    /// fill without its link parks a head entry the walk side cannot trust
    /// (see `insert_linked_at`).
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_linked(
        &mut self,
        win: &[u8],
        links: TableHandle,
        anchor: u64,
        start: usize,
        match_len: usize,
        rep: &mut [u32; 3],
    ) -> u64 {
        let (_ll, match_end) = push_seq_packed(
            win,
            self.win_base,
            anchor,
            start,
            match_len,
            1,
            rep,
            self.literals,
            self.seqs,
        );
        insert_covered(
            win,
            self.table,
            links,
            self.win_base,
            start,
            match_len,
            self.insert_max,
            self.hash_log,
            self.covered_fill,
            self.width,
            self.origin,
        );
        self.win_base + match_end as u64
    }

    /// [`TableEmit::emit`] for the chain strategies: the covered range is
    /// indexed with complete hash head plus chain links (a coarse grid for
    /// long matches, so huge runs cannot dominate the hash work), keeping
    /// later chain walks connected to same-hash predecessors.
    /// `inline(always)`: at a plain `#[inline]` LLVM leaves the chain
    /// scan's one emit call outlined, and every sequence pays the fat
    /// calling convention (ten-plus args, Vec fields through `self`) —
    /// the same disease the outlined search closure had.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_chain(
        &mut self,
        win: &[u8],
        links: TableHandle,
        hash_log: u32,
        anchor: u64,
        start: usize,
        match_len: usize,
        of_value: u32,
        rep: &mut [u32; 3],
        filled_from: u64,
    ) -> u64 {
        let (_ll, match_end) = push_seq_packed(
            win,
            self.win_base,
            anchor,
            start,
            match_len,
            of_value,
            rep,
            self.literals,
            self.seqs,
        );
        // Covered-fill stride: dense up to 64 match bytes, every 4th
        // position beyond. libzstd's lazy rows index every interior
        // position; the grid bounds the fill work of huge same-hash runs
        // at 1/4 interior candidate density — a deliberate speed-for-ratio
        // trade, the first knob to re-check on a chain-band ratio
        // regression. Dictionary rows fill dense (their parse rides
        // near-duplicate twins on the skipped phases; the fill cost is
        // bounded by the small payload).
        let step = (if match_len <= 64 || self.covered_fill == CoveredFill::DictDense {
            1
        } else {
            4
        }) as u64;
        let end_abs = (self.win_base + match_end as u64).min(self.insert_max);
        // The greedy dictionary row's fill starts at the scan's insert
        // frontier: its emission start is the scan-inserted position itself,
        // and re-inserting it links the slot to the head it had just become
        // (a self-reference that severs the bucket's older history — the
        // dictionary twins behind a hot 4-gram). Every position below the
        // frontier is already in its own bucket exactly once, and a rep
        // hit's advanced start position rides this fill as its first insert.
        let from_abs = if self.exact_once {
            (self.win_base + start as u64).max(filled_from)
        } else {
            self.win_base + start as u64
        };
        let mut p = from_abs;
        while p < end_abs {
            let i = (p - self.win_base) as usize;
            let h = hash_at_width(win, i, hash_log, self.width);
            // The chain slot key is the ABSOLUTE position — the walk side
            // resolves candidates absolutely: a window-relative index
            // diverges from it once win_base stops being a multiple of the
            // chain size (window compaction in streaming, per-block adopted
            // windows in bulk, job-relative windows in MT), scrambling every
            // walk past its first hop.
            self.table.put_linked(links, h, p, self.origin);
            p += step;
        }
        self.win_base + match_end as u64
    }

    /// Probe continuations at the second repeated offset immediately after a
    /// match (zstd fast's rep_offset2 loop). Alternating-period data chains
    /// rep0/rep1 matches back to back with zero literals; emitting with
    /// of_value 1 at ll == 0 swaps rep0/rep1, so the loop alternates distances
    /// on its own. Returns the cursor after the last chained match.
    /// `inline(always)` for the same budget reason as [`DfastEmit::rep_chain`].
    #[inline(always)]
    pub(super) fn rep1_chain<const RAMPED: bool, const ATTACH: bool, const LOG: u32>(
        &mut self,
        win: &[u8],
        chain: Option<TableHandle>,
        pos: u64,
        block_end: u64,
        rep: &mut [u32; 3],
        ramp: RampGate,
        tag: u32,
    ) -> u64 {
        let mut pos = pos;
        while block_end - pos >= MIN_MATCH as u64 {
            let Some(cand_abs) = pos.checked_sub(rep[1] as u64) else {
                break;
            };
            if cand_abs < self.win_base {
                break;
            }
            if RAMPED && ramp.blocks(pos, cand_abs) {
                break;
            }
            let pidx = (pos - self.win_base) as usize;
            let cand = (cand_abs - self.win_base) as usize;
            // With exactly MIN_MATCH bytes of block left, read4's fourth
            // compare byte lies past the window (see `rep1_row`'s twin).
            let head_matches = if block_end - pos > MIN_MATCH as u64 {
                read4(win, cand) == read4(win, pidx)
            } else {
                win[cand..cand + MIN_MATCH] == win[pidx..pidx + MIN_MATCH]
            };
            if !head_matches {
                break;
            }
            // The bound clamps the emitted length and rides the extend
            // (`extend_match_gap` is the clamp folded in, byte-identical):
            // single-segment scans pass the window end (a no-op — the
            // window buffer ends there), the chain's gap-parse pass a
            // segment end so no chained match may cross a wholesale LDM
            // emission's split.
            let ml = extend_match_gap(win, pidx, cand, (block_end - pos) as usize);
            debug_assert!(ml >= MIN_MATCH);
            pos = match chain {
                Some(links) => self.emit_linked(win, links, pos, pidx, ml, rep),
                None => self.emit::<ATTACH, LOG>(win, pos, pidx, ml, 1, rep, tag),
            };
            // The emit's literal advance can push the cursor past the
            // bound; the clamp keeps the loop-bar subtraction above
            // wrap-free — the naked wrap re-enters the loop with a huge
            // span and keeps emitting past the block (the R68 rep-tail
            // class).
            pos = pos.min(block_end);
        }
        pos
    }
}

/// Shared mutable state of the dfast strategy: the two tables, the output
/// streams and the per-block constants, bundled so the emit helpers stay
/// inside the register argument budget (their former fourteen-argument
/// signatures moved several arguments through the stack on every call).
pub(super) struct DfastEmit<'a> {
    /// Both tables as Copy handles (the scan loop's SROA discipline; see
    /// [`TableEmit::table`]).
    pub(super) long: TableHandle,
    pub(super) small: TableHandle,
    pub(super) literals: &'a mut Vec<u8>,
    pub(super) seqs: &'a mut Vec<SeqWord>,
    pub(super) win_base: u64,
    /// Last window index whose hash reads stay inside the window.
    pub(super) insert_max_idx: usize,
    pub(super) long_log: u32,
    pub(super) small_log: u32,
    /// Packed entry of window index 0 (`pack_pos(win_base)`): every table
    /// write adds its window index as a u32 instead of widening the
    /// absolute position and re-adding the bias.
    pub(super) entry_base: u32,
    /// Short-table hash width: 4 on dictionary frames (libzstd's
    /// small-table dfast rows), 5 otherwise. A field, not a const generic:
    /// these insert sites run per sequence, not per position.
    pub(super) width: ChainHashWidth,
}

/// Both dfast tables take `pos`'s entry, in the epoch coordinates
/// (`pos.abs() - shift`; the scan-side wrapper [`DfastEmit::insert_both`]
/// rebases at its own entry and passes zero). Caller guarantees the
/// position's window index plus `HASH_READ` bytes of window.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(super) fn put_both(
    long: TableHandle,
    small: TableHandle,
    win: &[u8],
    pos: WinPos,
    shift: u64,
    long_log: u32,
    small_log: u32,
    width: ChainHashWidth,
    bias: u32,
) {
    let entry = pack_pos(pos.abs() - shift).wrapping_add(bias);
    let v = read8(win, pos.idx());
    long.put(hash8_word(v, long_log), entry);
    small.put(hash_width_word(v, small_log, width), entry);
}

impl DfastEmit<'_> {
    /// Insert `idx` into both tables. Caller guarantees `idx + HASH_READ`
    /// bytes of window.
    #[inline(always)]
    pub(super) fn insert_both(&mut self, win: &[u8], idx: usize) {
        let entry = self.entry_base.wrapping_add(idx as u32);
        let v = read8(win, idx);
        self.long.put(hash8_word(v, self.long_log), entry);
        self.small
            .put(hash_width_word(v, self.small_log, self.width), entry);
    }

    /// Emit one sequence (literals from `anchor_idx`, match at `start`) and
    /// seed libzstd's complementary anchors instead of indexing every
    /// covered position: both tables take the position two past the scan
    /// position the match was found at (`curr_idx + 2`), the long table the
    /// match end minus two, the small table the match end minus one.
    /// Anchors past `insert_max_idx` are dropped; the scan tail never
    /// probes them. Returns the new anchor as a window index.
    ///
    /// `inline(always)` for the same budget reason as [`DfastEmit::rep_chain`]:
    /// at a plain `#[inline]` LLVM leaves the steady-phase sites outlined,
    /// and the eight-argument call (three stack-passed args, rep through
    /// memory, Vec fields via `self`) taxed every sequence with ~30% of
    /// the emit body (dll32 callgrind: 170 Ir/seq outlined, 26% of the
    /// whole fast encode; inlining: json.fast Ir −8.2%, dll100 wall +7%).
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit(
        &mut self,
        win: &[u8],
        anchor_idx: usize,
        curr_idx: usize,
        start: usize,
        match_len: usize,
        of_value: u32,
        rep: &mut [u32; 3],
    ) -> usize {
        let (_ll, match_end) = push_seq_packed(
            win,
            self.win_base,
            self.win_base + anchor_idx as u64,
            start,
            match_len,
            of_value,
            rep,
            self.literals,
            self.seqs,
        );
        // Every emission starts at or before `curr_idx + 1` and covers at
        // least `MIN_MATCH` bytes, so `match_end - 2 >= curr_idx + 2`.
        // Inside the insert bound the pair anchor is therefore always
        // admitted and the match-end anchors share one test; the block
        // tail, where only the pair anchor still fits, keeps its own.
        let me2 = match_end - 2;
        debug_assert!(me2 >= curr_idx + 2);
        let entry2 = self.entry_base.wrapping_add(me2 as u32);
        if me2 <= self.insert_max_idx {
            self.insert_both(win, curr_idx + 2);
            let v = read8(win, me2);
            self.long.put(hash8_word(v, self.long_log), entry2);
            if me2 < self.insert_max_idx {
                self.small.put(
                    hash_width_word(v >> 8, self.small_log, self.width),
                    entry2.wrapping_add(1),
                );
            }
        } else if curr_idx + 2 <= self.insert_max_idx {
            self.insert_both(win, curr_idx + 2);
        }
        match_end
    }

    /// [`rep1_chain`] for the dfast strategy: each repcode position goes
    /// into both tables (no complementary anchors — libzstd's offset_2 loop
    /// only re-seeds the position it consumes). Returns the cursor as a
    /// window index, which is also the new anchor.
    /// `inline(always)`: the phase-split loop instantiates its call sites
    /// twice, which halves the inliner's budget per copy — left to its own
    /// `#[inline]` judgment the helper flips to an outlined call in the
    /// steady phase and every dense-match emit pays the argument setup.
    #[inline(always)]
    pub(super) fn rep_chain<const RAMPED: bool, const CLAMP: bool>(
        &mut self,
        win: &[u8],
        pos_idx: usize,
        ilimit_idx: usize,
        rep: &mut [u32; 3],
        ramp: RampGate,
    ) -> usize {
        let mut pos = pos_idx;
        while pos <= ilimit_idx {
            // A chain candidate needs `win_base + pos >= rep[1]` and
            // `cand_abs = win_base + pos - rep[1] >= win_base`. Both reduce
            // to `pos >= rep[1]`, and the candidate's window index is the
            // same difference.
            let dist = rep[1] as usize;
            if pos < dist {
                break;
            }
            let cand = pos - dist;
            if RAMPED && ramp.blocks(self.win_base + pos as u64, self.win_base + cand as u64) {
                break;
            }
            if read4(win, cand) != read4(win, pos) {
                break;
            }
            // The gap-parse segment pass bounds the chain at the segment
            // end, `HASH_READ` past the probe margin `ilimit_idx` (C's
            // per-gap compressor call counts to the gap end): a chained
            // match may cover bytes up to the split but never cross it —
            // the wholesale emission owns the bytes from there. The bound
            // rides the extend (`extend_match_gap` is the clamp folded in,
            // byte-identical). The stock single-segment callers pass
            // `CLAMP = false` (the window ends at their block end, the
            // clamp would be a no-op).
            let ml = if CLAMP {
                extend_match_gap(win, pos, cand, ilimit_idx + super::HASH_READ - pos)
            } else {
                extend_match(win, pos, cand)
            };
            debug_assert!(ml >= MIN_MATCH);
            self.insert_both(win, pos);
            let (_ll, match_end) = push_seq_packed(
                win,
                self.win_base,
                self.win_base + pos as u64,
                pos,
                ml,
                1,
                rep,
                self.literals,
                self.seqs,
            );
            pos = match_end;
        }
        pos
    }
}

/// Zero a job-start table. Large clears stream megabytes per job through
/// the bus; non-temporal stores skip the ownership read and keep the zero
/// lines from evicting the scan's working set, while small tables stay
/// cache-warm for the probes that follow the clear.
pub(super) fn clear_table(t: &mut [u32]) {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        use crate::common::simd::{self, SimdTier};
        if t.len() >= NT_CLEAR_MIN
            && simd::allows(SimdTier::Avx512)
            && std::is_x86_feature_detected!("avx512f")
        {
            // SAFETY: the feature was just detected; the stores stay
            // inside t and the fence retires them before any read.
            unsafe { clear_table_avx512(t) };
            return;
        }
    }
    t.fill(0);
}

/// Non-temporal table clear: aligned 64-byte streaming stores plus one
/// fence. Unaligned head and tail run as plain stores.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f")]
pub(super) unsafe fn clear_table_avx512(t: &mut [u32]) {
    // SAFETY: AVX-512 intrinsics only (the fn's `target_feature` attribute
    // guarantees the CPU support), and every store below lands inside `t`.
    unsafe {
        use core::arch::x86_64::*;
        let zero = _mm512_setzero_si512();
        let mut p = t.as_mut_ptr();
        let end = p.add(t.len());
        // SAFETY: p advances only while strictly below end; the alignment head
        // and element tail each touch disjoint in-bounds ranges.
        while (p as usize) & 63 != 0 && p < end {
            *p = 0;
            p = p.add(1);
        }
        let aligned_end = (end as usize - ((end as usize) & 63)) as *mut u32;
        while p < aligned_end {
            _mm512_stream_si512(p.cast(), zero);
            p = p.add(16);
        }
        while p < end {
            *p = 0;
            p = p.add(1);
        }
        _mm_sfence();
    }
}

/// Slot count above which the job-start table clear goes non-temporal
/// (4 MiB of u32 slots): smaller tables profit more from staying cached.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
pub(super) const NT_CLEAR_MIN: usize = 1 << 20;

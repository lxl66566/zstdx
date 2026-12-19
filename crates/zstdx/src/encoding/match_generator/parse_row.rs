//! The tagged row-matcher strategy loop (rows 5-12, libzstd's
//! `ZSTD_RowFindBestMatch` storage under this crate's chain selection
//! semantics) — a method of [`super::MatchGeneratorDriver`], split out of
//! the driver file for size. Field and helper access resolves through the
//! parent module.
//!
//! Layout: the head table is an array of rows of `1 << ROW_LOG` u32
//! entries, each entry packing the tag into its top byte and the biased
//! position's low 24 bits below (`(tag << 24) | ((pos + 1) & MASK24)`; 0
//! is the never-written sentinel), the slot chosen by the position's low
//! bits — a single store per insert and a single cache line per search,
//! with every candidate position known without a dependent load: the
//! latency mechanism the chain's link chase (~66 cyc/step through a
//! 4-6 MiB two-table working set) cannot reach. This deviates from
//! libzstd's layout twice: the tag is packed into the entry (their SSE
//! compare needs contiguous tag bytes; extracting packed tags through
//! `srli+cmpeq+movemask` costs two vector ops and saves the second line
//! on every search, insert and covered-fill store). The cycling
//! insertion head is libzstd's own (`ZSTD_row_nextIndex`), kept in a
//! parallel one-byte-per-row array instead of their tag-row byte 0: the
//! array is 32-64 KiB (L2-resident against the multi-MiB entry table)
//! and off the entry line, so the fill loop's head load never serializes
//! behind its own cold-line stores, and no slot is burned on head
//! storage (libzstd's rows hold 15 of 16; ours hold all 16). 24-bit
//! positions wrap every 16 MiB; the rebuild against the scanning
//! position admits the unique candidate in `[pos - 2^24, pos)`, which the
//! window check (≤ 4 MiB) arbitrates.

use core::mem::MaybeUninit;

use super::*;

/// Tag width carved out of the row hash (libzstd's `ZSTD_ROW_HASH_TAG_BITS`).
pub(super) const ROW_TAG_BITS: u32 = 8;
pub(super) const ROW_TAG_MASK: u32 = (1 << ROW_TAG_BITS) - 1;
/// The packed entry's position width: 24 bits, wrapping every 16 MiB
/// (see [`row_unpack`]).
pub(super) const POS24_MASK: u32 = 0x00ff_ffff;

/// Scan-tail span for the block-boundary speculation census: a loop top
/// within this many bytes of the segment end.
#[cfg(feature = "scan_census")]
const SPEC_TAIL_BYTES: u64 = 256;

/// Full row hash of the `width`-byte window at `idx`: the top
/// `hash_log - ROW_LOG + ROW_TAG_BITS` bits of the width hash, as a u32 —
/// the bits above the tag select the row (`>> ROW_TAG_BITS << ROW_LOG`
/// stays below `1 << hash_log` for any `ROW_LOG <= hash_log`, which is
/// what keeps insert and search inside the tables).
#[inline(always)]
pub(super) fn row_hash_at(
    win: &[u8],
    idx: usize,
    hash_log: u32,
    row_log: u32,
    width: ChainHashWidth,
) -> u32 {
    let hbits = hash_log - row_log + ROW_TAG_BITS;
    debug_assert!(hbits <= 32);
    // SAFETY: same read contract as hash_at_width (HASH_READ bytes of
    // window ahead of idx; the callers bound-check once per loop).
    unsafe {
        let v = crate::bit_io::load_le64(win.as_ptr().add(idx)) & width.mask();
        (v.wrapping_mul(HASH_PRIME) >> (64 - hbits)) as u32
    }
}

/// [`row_hash_at`] with a compile-time hash width; `HASH_LOG` 0 keeps the
/// runtime width.
#[inline(always)]
fn row_hash_at_log<const HASH_LOG: u32, const ROW_LOG: u32>(
    win: &[u8],
    idx: usize,
    hash_log: u32,
    width: ChainHashWidth,
) -> u32 {
    if HASH_LOG == 0 {
        return row_hash_at(win, idx, hash_log, ROW_LOG, width);
    }
    let hbits = HASH_LOG - ROW_LOG + ROW_TAG_BITS;
    debug_assert!(hbits <= 32);
    // SAFETY: same read contract as row_hash_at.
    unsafe {
        let v = crate::bit_io::load_le64(win.as_ptr().add(idx)) & width.mask();
        (v.wrapping_mul(HASH_PRIME) >> (64 - hbits)) as u32
    }
}

/// L1 prefetch hint (no-op off x86_64).
#[inline(always)]
pub(super) unsafe fn prefetch_l1(p: *const u8) {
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

/// Copy handle over the row strategy's pair — the packed entry table and
/// the per-row head bytes — one value instead of two pointer arguments
/// through the search/insert/fill signatures. By value with
/// `#[inline(always)]` accessors, so the scan keeps it SROA'd (the fast
/// loop's note). The row-width masks are the const-generic `ROW_LOG`
/// forms; the handle adds no masking of its own, only the row-count
/// asserts (dead weight in release, dropped with the asserts).
#[derive(Clone, Copy)]
pub(super) struct RowHandle {
    table: *mut u32,
    heads: *mut u8,
    /// Row count (also the head-byte count; the entry table holds
    /// `rows << ROW_LOG` entries).
    rows: usize,
}

impl RowHandle {
    /// Handle over `rows` rows: `table` holds `rows << ROW_LOG` packed
    /// entries, `heads` one byte per row.
    #[inline(always)]
    pub(super) fn at(table: *mut u32, heads: *mut u8, rows: usize) -> Self {
        Self { table, heads, rows }
    }

    /// The base pointer of the row `hash` selects (the mask scan and the
    /// prefetch share it).
    #[inline(always)]
    pub(super) fn row_base<const ROW_LOG: u32>(self, hash: u32) -> *mut u32 {
        let rel_row = ((hash >> ROW_TAG_BITS) << ROW_LOG) as usize;
        debug_assert!(rel_row + (1usize << ROW_LOG) <= self.rows << ROW_LOG);
        // SAFETY: rel_row starts a full row inside the table (row_hash_at's
        // width derivation; the assert above).
        unsafe { self.table.add(rel_row) }
    }

    /// The head byte of the row `hash` selects (the last-insert slot's
    /// index; see [`row_insert`]).
    #[inline(always)]
    pub(super) fn head(self, hash: u32) -> u8 {
        let i = (hash >> ROW_TAG_BITS) as usize;
        debug_assert!(i < self.rows);
        // SAFETY: the head index is within the row count (row_hash_at's
        // width derivation; the assert above).
        unsafe { *self.heads.add(i) }
    }

    /// [`RowHandle::head`] as a pointer, for [`row_insert`]'s
    /// read-modify-write.
    #[inline(always)]
    pub(super) fn head_ptr(self, hash: u32) -> *mut u8 {
        let i = (hash >> ROW_TAG_BITS) as usize;
        debug_assert!(i < self.rows);
        // SAFETY: as `head`.
        unsafe { self.heads.add(i) }
    }
}

/// Prefetch the row `hash` selects (the scan loop's pipelining: issued
/// one search ahead, under the incumbent's shadow).
#[inline(always)]
pub(super) fn row_prefetch<const ROW_LOG: u32>(t: RowHandle, hash: u32) {
    let row = t.row_base::<ROW_LOG>(hash);
    // SAFETY: the row's entries stay inside the table (row_base's
    // contract); prefetch tolerates any address.
    unsafe {
        prefetch_l1(row.cast());
        if ROW_LOG >= 5 {
            prefetch_l1(row.add(16).cast());
        }
        if ROW_LOG >= 6 {
            prefetch_l1(row.add(32).cast());
            prefetch_l1(row.add(48).cast());
        }
    }
}

/// Pack a row entry: the tag in the top byte, the position's biased low
/// 24 bits below. A position ≡ `2^24 - 1` packs its low bits to zero and
/// reads as the sentinel — one dead insert per 16 MiB wrap.
#[inline(always)]
pub(super) fn row_entry(hash: u32, abs: u64) -> u32 {
    ((hash & ROW_TAG_MASK) << 24) | (((abs as u32).wrapping_add(1)) & POS24_MASK)
}

/// Match mask of `tag` against the row's packed entries (libzstd's
/// `ZSTD_row_getMatchMask` without the head rotation — slots are
/// position-indexed here): bit i is set iff entry i's tag equals `tag`.
/// x86_64: one SSE2 shift+compare per FOUR entries, packed in a tree
/// down to one movemask per SIXTEEN entries — each chunk of four packed
/// u32s compares whole lanes (the shift puts the tag in the lane's low
/// byte and zeroes the rest), the 32-bit lane masks saturate to 16-bit
/// and then 8-bit lanes in slot order, and the byte movemask yields one
/// bit per entry directly, so `entries / 16` loads cover a 16-entry
/// group and `ROW_LOG` in [4, 6] needs one to four groups (baseline
/// SSE2, no runtime detection). The alternative per-chunk 4-bit
/// movemasks cost two dependent shifts/ors per chunk and twice the
/// instructions. A byte-granular movemask with the lanes shifted only
/// to byte 0 was this port's founding trap: it returns one bit per BYTE
/// with the entry's bit at stride 4, so reading the bit index as a slot
/// index searched only entries 0/4/8/12 and tag-verified only entry 0 —
/// three quarters of every row invisible (text.l5 +42% size).
#[inline(always)]
pub(super) fn row_match_mask<const ROW_LOG: u32>(row: *const u32, tag: u8) -> u64 {
    let entries = 1usize << ROW_LOG;
    let mut m: u64 = 0;
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::*;
        // SAFETY: the row spans `entries` u32 slots (the caller's bounds).
        let want = unsafe { _mm_set1_epi32(tag as i32) };
        for g in (0..(entries >> 4)).rev() {
            // SAFETY: the row spans `entries` u32 slots (the caller's bounds).
            let base = unsafe { row.add(g << 4) };
            // SAFETY: `g * 16 + 15 < entries`, inside the row's slot span.
            let (c0, c1, c2, c3) = unsafe {
                (
                    _mm_loadu_si128(base.cast()),
                    _mm_loadu_si128(base.add(4).cast()),
                    _mm_loadu_si128(base.add(8).cast()),
                    _mm_loadu_si128(base.add(12).cast()),
                )
            };
            // SAFETY: baseline SSE2 register ops on the loaded chunks.
            let (e0, e1, e2, e3) = unsafe {
                (
                    _mm_cmpeq_epi32(_mm_srli_epi32(c0, 24), want),
                    _mm_cmpeq_epi32(_mm_srli_epi32(c1, 24), want),
                    _mm_cmpeq_epi32(_mm_srli_epi32(c2, 24), want),
                    _mm_cmpeq_epi32(_mm_srli_epi32(c3, 24), want),
                )
            };
            // SAFETY: baseline SSE2 pack ops; all-ones lanes stay -1.
            let bytes =
                unsafe { _mm_packs_epi16(_mm_packs_epi32(e0, e1), _mm_packs_epi32(e2, e3)) };
            // SAFETY: baseline SSE2 register op; bit i is lane i's sign.
            m = (m << 16) | unsafe { _mm_movemask_epi8(bytes) } as u64;
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // SAFETY: same span as above.
        for i in 0..entries {
            m |= u64::from((unsafe { *row.add(i) } >> 24) as u8 == tag) << i;
        }
    }
    m
}

/// Whether this CPU takes the AVX-512 row collection (under the runtime tier
/// clamp). Resolved once per block.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[inline]
fn row_avx512_ok() -> bool {
    use crate::common::simd::{self, SimdTier};
    simd::allows(SimdTier::Avx512)
        && std::is_x86_feature_detected!("avx512f")
        && std::is_x86_feature_detected!("bmi2")
        && std::is_x86_feature_detected!("popcnt")
}

#[cfg(not(all(target_arch = "x86_64", feature = "std")))]
#[inline]
fn row_avx512_ok() -> bool {
    false
}

/// Collect the row's in-window tag matches (age order) into `cands` with one
/// AVX-512 tag/distance pass, lane compress and a window line prefetch per
/// lane, returning the candidate count capped at `attempts`. Exact for the
/// packed u32 entry layout, including the zero sentinel and the `tag == 0`
/// searches. `LANES8` stores and prefetches only the first eight compressed
/// lanes, which the eight-attempt L6 profile cap leaves zero.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f,bmi2,popcnt")]
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn row_collect_avx512<const LANES8: bool>(
    row: *const u32,
    win_p: *const u8,
    cands: *mut MaybeUninit<u32>,
    tag: u32,
    pos32m1: u32,
    idxm1: u32,
    reach: u32,
    head: u32,
    attempts: usize,
) -> usize {
    use core::arch::x86_64::*;
    // SAFETY: the row spans 16 u32 slots and the caller checked the feature.
    unsafe {
        let e = _mm512_loadu_si512(row.cast());
        let tags = _mm512_srli_epi32(e, 24);
        let tmask = _mm512_cmpeq_epi32_mask(tags, _mm512_set1_epi32(tag as i32));
        let dist = _mm512_and_si512(
            _mm512_sub_epi32(_mm512_set1_epi32(pos32m1 as i32), e),
            _mm512_set1_epi32(POS24_MASK as i32),
        );
        let rmask = _mm512_cmp_epu32_mask(dist, _mm512_set1_epi32(reach as i32), _MM_CMPINT_LT);
        // A zero entry carries tag 0, so `tmask` already excludes the sentinel
        // on every other tag. The two mask registers reach GP independently
        // and combine there, keeping the tag compare off the distance chain.
        let raw: u16 = if tag == 0 {
            let nzmask = _mm512_cmpneq_epi32_mask(e, _mm512_setzero_si512());
            tmask & rmask & nzmask
        } else {
            let raw: u16;
            core::arch::asm!(
                "and {0:x}, {1:x}",
                inout(reg) tmask => raw,
                in(reg) rmask,
                options(pure, nomem, nostack)
            );
            raw
        };
        let count = raw.count_ones() as usize;
        let vmask = raw.rotate_right(head & 15);
        let hidx = _mm512_and_si512(
            _mm512_add_epi32(
                _mm512_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15),
                _mm512_set1_epi32(head as i32),
            ),
            _mm512_set1_epi32(15),
        );
        let dist_age = _mm512_permutexvar_epi32(hidx, dist);
        let cand_age = _mm512_sub_epi32(_mm512_set1_epi32(idxm1 as i32), dist_age);
        let packed = _mm512_maskz_compress_epi32(vmask, cand_age);
        macro_rules! pf4 {
            ($ch:expr) => {{
                let c0 = _mm_cvtsi128_si32($ch) as u32 as usize;
                let c1 = _mm_extract_epi32::<1>($ch) as u32 as usize;
                let c2 = _mm_extract_epi32::<2>($ch) as u32 as usize;
                let c3 = _mm_extract_epi32::<3>($ch) as u32 as usize;
                prefetch_l1(win_p.add(c0));
                prefetch_l1(win_p.add(c1));
                prefetch_l1(win_p.add(c2));
                prefetch_l1(win_p.add(c3));
            }};
        }
        macro_rules! pf4_store {
            ($ch:expr, $dst:expr) => {{
                let c0 = _mm_cvtsi128_si32($ch) as u32;
                let c1 = _mm_extract_epi32::<1>($ch) as u32;
                let c2 = _mm_extract_epi32::<2>($ch) as u32;
                let c3 = _mm_extract_epi32::<3>($ch) as u32;
                // Volatile keeps the four-byte stores from merging into a wide
                // store whose trailing bytes stall the narrow phase-2 loads.
                core::ptr::write_volatile($dst.add(0).cast::<u32>(), c0);
                core::ptr::write_volatile($dst.add(1).cast::<u32>(), c1);
                core::ptr::write_volatile($dst.add(2).cast::<u32>(), c2);
                core::ptr::write_volatile($dst.add(3).cast::<u32>(), c3);
                prefetch_l1(win_p.add(c0 as usize));
                prefetch_l1(win_p.add(c1 as usize));
                prefetch_l1(win_p.add(c2 as usize));
                prefetch_l1(win_p.add(c3 as usize));
            }};
        }
        if LANES8 {
            pf4_store!(_mm512_castsi512_si128(packed), cands);
            pf4_store!(_mm512_extracti32x4_epi32::<1>(packed), cands.add(4));
        } else {
            _mm512_storeu_si512(cands.cast(), packed);
            pf4!(_mm512_castsi512_si128(packed));
            pf4!(_mm512_extracti32x4_epi32::<1>(packed));
            pf4!(_mm512_extracti32x4_epi32::<2>(packed));
            pf4!(_mm512_extracti32x4_epi32::<3>(packed));
        }
        count.min(attempts)
    }
}
/// Row search from the scan position's full hash, returning the longest
/// match's (length, candidate window index) — `(0, usize::MAX)` when
/// nothing matched. The tag mask filters the row's entries first; the
/// survivors are collected with their window lines prefetched (libzstd's
/// `matchBuffer`: a candidate's beat-check read is a random line in the
/// multi-MiB window, and issuing the loads together lets them overlap
/// instead of each serializing behind the loop's own dependent chain —
/// an inline verify measured json.l7 x2.0 vs libzstd's row), then
/// verified exactly like the chain walk (beat-check + extend). Slots are
/// position-indexed (see row_insert), so the collection has no age
/// order; they are few (the tag is 8 bits of the same hash that selected
/// the row), and the buffer caps at the row width (rows 5-8 run
/// 8/8/15/15 attempts, rows 10-12 run 31/63/63 — the width-minus-one cap
/// matches libzstd's effective candidate count, whose tag-row byte 0
/// is the insertion head).
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(super) fn row_search<const ROW_LOG: u32, const RAMPED: bool, const LDM: bool>(
    win: &[u8],
    t: RowHandle,
    pos: WinPos,
    hash: u32,
    block_end: u64,
    attempts: usize,
    max_window: u64,
    ramp: RampGate,
) -> (usize, usize) {
    // The candidate buffer spans the row (one u32 per slot; 64 entries
    // = 256 B at ROW_LOG 6). An array length cannot key off a const
    // generic through arithmetic (generic_const_exprs), so the shipped
    // widths materialize through this compile-time dispatch — each
    // ROW_LOG instantiation carries exactly its row.
    if ROW_LOG >= 6 {
        row_search_cap::<ROW_LOG, 64, RAMPED, LDM>(
            win, t, pos, hash, block_end, attempts, max_window, ramp,
        )
    } else if ROW_LOG >= 5 {
        row_search_cap::<ROW_LOG, 32, RAMPED, LDM>(
            win, t, pos, hash, block_end, attempts, max_window, ramp,
        )
    } else {
        row_search_cap::<ROW_LOG, 16, RAMPED, LDM>(
            win, t, pos, hash, block_end, attempts, max_window, ramp,
        )
    }
}

/// [`row_search`]'s body at a fixed candidate-buffer width.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn row_search_cap<
    const ROW_LOG: u32,
    const CAND_CAP: usize,
    const RAMPED: bool,
    const LDM: bool,
>(
    win: &[u8],
    t: RowHandle,
    pos: WinPos,
    hash: u32,
    block_end: u64,
    attempts: usize,
    max_window: u64,
    ramp: RampGate,
) -> (usize, usize) {
    // The typed crossing ends here: the scan body's own arithmetic stays
    // on the raw locals below (the type's doc).
    let idx = pos.idx();
    let pos_abs = pos.abs();
    let win_base = pos.base();
    #[cfg(feature = "scan_census")]
    census::add(census::Ev::RowSearches, 1);
    let row = t.row_base::<ROW_LOG>(hash);
    let tag = (hash & ROW_TAG_MASK) as u8;
    let mut matches = row_match_mask::<ROW_LOG>(row, tag);
    // The head orders the row newest-first: rotate the slot-indexed mask
    // so its LSB is the head slot and map bit i back to slot (head + i) —
    // the attempts budget then spends on the newest candidates exactly as
    // libzstd's head-rotated mask does. No early break on the age walk:
    // pooled-state residue and the search-time rep-advanced insert leave
    // mixed ages in a row, and a break would cut the walk short of newer
    // in-window candidates behind one stale entry.
    let row_mask = (1usize << ROW_LOG) - 1;
    let head = t.head(hash) as usize & row_mask;
    // The rotated field spans exactly the row's entries. At ROW_LOG 6
    // the field is the whole u64 and `1u64 << entries` would overflow
    // (debug panic; release x86 masks the count to 0, the mask
    // collapses to 0 and the row would find nothing) — the full-row case
    // rotates without a mask instead. `head` sits in [0, row_mask]; at 0
    // the shift pair shifts by the full row width, which the mask drops,
    // so the identity needs no separate branch.
    matches = if ROW_LOG >= 6 {
        matches.rotate_right(head as u32)
    } else {
        ((matches >> head) | (matches << (row_mask + 1 - head))) & ((1u64 << (row_mask + 1)) - 1)
    };
    // Oldest usable candidate distance: within the level window and
    // inside the live window buffer. The phase-1 loop works entirely in
    // the 24-bit wrap domain: `((pos + 1) - entry) mod 2^24` IS the true
    // distance (the packing bias cancels), so the reach check and the
    // candidate rebuild are one u32 subtraction each — no 64-bit rebuild
    // per candidate. The reach compare is done on the biased `d - 1`:
    // `(pos32 - 1 - entry) & MASK < reach` admits exactly `d ∈ [1,
    // reach]`, and a dist of 0 (a slot holding this very position) wraps
    // to u32::MAX and dies on the same check. The candidate then reads
    // `(idx - 1) - (d - 1)`, so neither the distance nor a narrow type is
    // materialized.
    let reach = (pos_abs - win_base).min(max_window) as u32;
    let pos32m1 = (idx as u32).wrapping_add(win_base as u32);
    let idxm1 = (idx as u32).wrapping_sub(1);
    // Phase 1: collect the row's in-window tag matches, prefetching each
    // candidate's window line as it is found. Every slot below `n` is
    // written before the phase-2 read, so the buffer starts
    // uninitialized: zeroing `CAND_CAP` slots first is a 64-256 B stack
    // store per search that nothing reads.
    let mut cands = [const { MaybeUninit::<u32>::uninit() }; CAND_CAP];
    let mut n = 0usize;
    let mut remaining = attempts.min(CAND_CAP);
    // An unwritten zero entry has tag 0, so the sentinel test only belongs
    // to a `tag == 0` search. On any other tag a written entry whose low
    // 24 bits are zero (a position at the 16 MiB wrap) carries the same
    // nonzero top byte and resolves through the reach compare above like
    // every other entry; the zero-state sacrifice is the tag-0 entry at
    // that position, which packs to 0 and reads as the sentinel again.
    macro_rules! collect {
        ($sentinel:literal) => {
            while matches != 0 && remaining > 0 {
                let age = matches.trailing_zeros() as usize;
                matches &= !(1u64 << age);
                let slot = (head + age) & row_mask;
                debug_assert!(slot < 1usize << ROW_LOG);
                // SAFETY: slot ranges over [0, entries) — the row base's own span.
                let entry = unsafe { *row.add(slot) };
                if $sentinel && entry == 0 {
                    continue;
                }
                let t = pos32m1.wrapping_sub(entry) & POS24_MASK;
                if t >= reach {
                    continue;
                }
                let cand = idxm1.wrapping_sub(t);
                // SAFETY: the reach check bounds the candidate below and the
                // scan's HASH_READ margin above; prefetch tolerates any address
                // regardless.
                unsafe { prefetch_l1(win.as_ptr().add(cand as usize).cast()) };
                cands[n].write(cand);
                n += 1;
                remaining -= 1;
                #[cfg(feature = "scan_census")]
                census::add(census::Ev::RowCands, 1);
            }
        };
    }
    if tag == 0 {
        collect!(true);
    } else {
        collect!(false);
    }
    // Phase 2: verify the collected candidates (their loads are in
    // flight from the phase-1 prefetches).
    let mut best_len = 0usize;
    let mut best_cand = usize::MAX;
    // SAFETY: phase 1 wrote every slot below `n`, and `MaybeUninit<u32>`
    // shares its layout with `u32`.
    let filled = unsafe { core::slice::from_raw_parts(cands.as_ptr().cast::<u32>(), n) };
    // Beat-check (the chain walk's "potentially better" read): the 4 bytes
    // ending at best_len+1 reject most tag collisions on one load. The probe
    // stays inside the block by the same argument as chain_search (still
    // looping means best_len is short of the block end).
    // The LDM-armed 16-entry row keeps the scalar probe: carrying both the
    // word and its base extends the live range through phase 1 and measures
    // slower on the row-heavy cells. The other rows use the carried word.
    if LDM && ROW_LOG == 4 {
        let mut probe = 0usize;
        for &cand in filled {
            let cand = cand as usize;
            if !(RAMPED && ramp.blocks(pos_abs, win_base + cand as u64))
                && read4(win, cand + probe) == read4(win, idx + probe)
            {
                #[cfg(feature = "scan_census")]
                census::add(census::Ev::RowGates, 1);
                let ml = extend_match(win, idx, cand);
                if ml > best_len {
                    #[cfg(feature = "scan_census")]
                    census::add(census::Ev::RowImproves, 1);
                    best_len = ml;
                    best_cand = cand;
                    probe = ml - 3;
                    // Cannot be improved on within this block.
                    if pos_abs + ml as u64 >= block_end {
                        break;
                    }
                }
            }
        }
    } else {
        // The probe's window pointer and the incumbent word at it move only
        // on an improvement (a matched read4 at probe 0 guarantees ml >= 4,
        // so every later probe is `best_len - 3`), keeping the hot compare
        // one indexed candidate load against a register.
        let win_p = win.as_ptr();
        // SAFETY: `idx` is the scan position inside the window.
        let mut probe_word = unsafe { crate::bit_io::load_le32(win_p.add(idx)) };
        let mut probe_base = win_p;
        for &cand in filled {
            let cand = cand as usize;
            // SAFETY: `probe_base.add(cand)` is the probe's own candidate
            // word, inside the window by the carried-probe argument.
            let hit = !(RAMPED && ramp.blocks(pos_abs, win_base + cand as u64))
                && unsafe { crate::bit_io::load_le32(probe_base.add(cand)) } == probe_word;
            if hit {
                #[cfg(feature = "scan_census")]
                census::add(census::Ev::RowGates, 1);
                let ml = extend_match(win, idx, cand);
                if ml > best_len {
                    #[cfg(feature = "scan_census")]
                    census::add(census::Ev::RowImproves, 1);
                    best_len = ml;
                    best_cand = cand;
                    // Cannot be improved on within this block.
                    if pos_abs + ml as u64 >= block_end {
                        break;
                    }
                    let probe = ml - 3;
                    // SAFETY: without the break above, `idx + ml` stays short
                    // of the block end, so `idx + probe + 4` and
                    // `cand + probe + 4` stay inside the window.
                    unsafe {
                        probe_base = win_p.add(probe);
                        probe_word = crate::bit_io::load_le32(probe_base.add(idx));
                    }
                }
            }
        }
    }
    (best_len, best_cand)
}

/// [`row_search`] for the stock `ROW_LOG` 4 profiles that take the AVX-512
/// collect on capable CPUs. The phase-2 verify mirrors `row_search_cap`.
/// `LANES8` is the eight-attempt L6 specialization: the collect caps at eight
/// candidates and prefetches the lower two lane groups.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(super) fn row_search_avx<
    const ROW_LOG: u32,
    const RAMPED: bool,
    const LDM: bool,
    const LANES8: bool,
>(
    win: &[u8],
    t: RowHandle,
    pos: WinPos,
    hash: u32,
    block_end: u64,
    attempts: usize,
    max_window: u64,
    ramp: RampGate,
) -> (usize, usize) {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    if ROW_LOG == 4 && !LDM {
        return row_search_cap4_avx::<RAMPED, LANES8>(
            win, t, pos, hash, block_end, attempts, max_window, ramp,
        );
    }
    row_search::<ROW_LOG, RAMPED, LDM>(win, t, pos, hash, block_end, attempts, max_window, ramp)
}

/// AVX-512 collect + the stock phase-2 verify for a `ROW_LOG` 4 row search.
/// Kept separate from `row_search_cap` so the scalar profile bodies keep their
/// compiled shape.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn row_search_cap4_avx<const RAMPED: bool, const LANES8: bool>(
    win: &[u8],
    t: RowHandle,
    pos: WinPos,
    hash: u32,
    block_end: u64,
    attempts: usize,
    max_window: u64,
    ramp: RampGate,
) -> (usize, usize) {
    let idx = pos.idx();
    let pos_abs = pos.abs();
    let win_base = pos.base();
    #[cfg(feature = "scan_census")]
    census::add(census::Ev::RowSearches, 1);
    let row = t.row_base::<4>(hash);
    let tag = (hash & ROW_TAG_MASK) as u8;
    let head = t.head(hash) as usize & 15;
    let reach = (pos_abs - win_base).min(max_window) as u32;
    let pos32m1 = (idx as u32).wrapping_add(win_base as u32);
    let idxm1 = (idx as u32).wrapping_sub(1);
    let mut cands = [const { MaybeUninit::<u32>::uninit() }; 17];
    // The eight-attempt L6 profile fills at most eight lanes; the wide row
    // profiles keep all sixteen.
    let cap = if LANES8 {
        8
    } else {
        16
    };
    // SAFETY: the runtime feature check covers avx512f/bmi2/popcnt, the row
    // holds 16 u32 entries and the buffer carries 16 slots.
    let n = unsafe {
        row_collect_avx512::<LANES8>(
            row.cast_const(),
            win.as_ptr(),
            cands.as_mut_ptr(),
            u32::from(tag),
            pos32m1,
            idxm1,
            reach,
            head as u32,
            attempts.min(cap),
        )
    };
    #[cfg(feature = "scan_census")]
    census::add(census::Ev::RowCands, n as u64);
    let mut best_len = 0usize;
    let mut best_cand = usize::MAX;
    if n != 0 {
        // SAFETY: the collect wrote `n <= 16` slots and the buffer holds a
        // seventeenth. The copy can only repeat a missed beat check when the
        // pair reads past the last candidate.
        unsafe {
            let last = cands.get_unchecked(n - 1).assume_init();
            cands.get_unchecked_mut(n).write(last);
        }
    }
    let win_p = win.as_ptr();
    // SAFETY: `idx` is the scan position inside the window.
    let mut probe_word = unsafe { crate::bit_io::load_le32(win_p.add(idx)) };
    let mut probe_base = win_p;
    let mut i = 0usize;
    while i < n {
        // SAFETY: slots below `n` were initialized by the collect and slot
        // `n` by the copy above; the pair read stays inside the buffer.
        let c0 = unsafe { cands.get_unchecked(i).assume_init() } as usize;
        // SAFETY: same initialized pair as `c0`.
        let c1 = unsafe { cands.get_unchecked(i + 1).assume_init() } as usize;
        // SAFETY: `probe_base.add(c0)` is the probe's own candidate word,
        // inside the window by the carried-probe argument.
        let hit0 = !(RAMPED && ramp.blocks(pos_abs, win_base + c0 as u64))
            && unsafe { crate::bit_io::load_le32(probe_base.add(c0)) } == probe_word;
        let cand = if hit0 {
            i += 1;
            c0
        } else {
            // SAFETY: `probe_base.add(c1)` is the probe's own candidate word,
            // inside the window by the carried-probe argument.
            let hit1 = !(RAMPED && ramp.blocks(pos_abs, win_base + c1 as u64))
                && unsafe { crate::bit_io::load_le32(probe_base.add(c1)) } == probe_word;
            i += 2;
            if !hit1 {
                continue;
            }
            c1
        };
        #[cfg(feature = "scan_census")]
        census::add(census::Ev::RowGates, 1);
        let ml = extend_match(win, idx, cand);
        if ml > best_len {
            #[cfg(feature = "scan_census")]
            census::add(census::Ev::RowImproves, 1);
            best_len = ml;
            best_cand = cand;
            if pos_abs + ml as u64 >= block_end {
                break;
            }
            let probe = ml - 3;
            // SAFETY: without the break above, `idx + ml` stays short of
            // the block end, so `idx + probe + 4` and `cand + probe + 4`
            // stay inside the window.
            unsafe {
                probe_base = win_p.add(probe);
                probe_word = crate::bit_io::load_le32(probe_base.add(idx));
            }
        }
    }
    (best_len, best_cand)
}

/// Insert `abs` at the row `hash` selects, in the slot the cycling head
/// picks (libzstd's `ZSTD_row_nextIndex`: the byte names the last-insert
/// slot, the next insert takes its predecessor, so a full row evicts its
/// oldest entry — insertion order is position order, which is the
/// retention a fixed-capacity row needs: a repeat survives up to
/// `entries` same-bucket inserts instead of up to the first
/// same-row-same-phase collision a position-indexed slot suffers). The
/// head byte lives in a parallel one-byte-per-row array — off the entry
/// line (a same-line head costs the fill loop a load/compute/store chain
/// behind its own cold-line stores) and L2-resident at the row count.
#[inline(always)]
pub(super) fn row_insert<const ROW_LOG: u32>(t: RowHandle, hash: u32, abs: u64) {
    #[cfg(feature = "scan_census")]
    census::add(census::Ev::RowIns, 1);
    let hp = t.head_ptr(hash);
    // SAFETY: the head byte read/write is the row's own (head_ptr's
    // contract); the slot masks to the row width and the entry store
    // stays inside that row (row_base's contract).
    unsafe {
        let slot = usize::from(*hp).wrapping_sub(1) & ((1usize << ROW_LOG) - 1);
        *hp = slot as u8;
        *t.row_base::<ROW_LOG>(hash).add(slot) = row_entry(hash, abs);
    }
}

/// The covered fill's insert: [`row_insert`] — one head byte plus one
/// entry store per position, still cheaper than the chain's head+link
/// pair.
#[inline(always)]
pub(super) fn row_insert_fill<const ROW_LOG: u32>(t: RowHandle, hash: u32, abs: u64) {
    #[cfg(feature = "scan_census")]
    census::add(census::Ev::RowFill, 1);
    row_insert::<ROW_LOG>(t, hash, abs);
}

/// Prefetch the row line [`row_insert`] will write for `hash`: the slot the
/// head names (one 64-byte line of the row, not the search's four).
#[inline(always)]
pub(super) fn row_fill_prefetch<const ROW_LOG: u32>(t: RowHandle, hash: u32) {
    let head = t.head(hash) as usize;
    let slot = head.wrapping_sub(1) & ((1usize << ROW_LOG) - 1);
    let line = slot & !15;
    // SAFETY: the slot stays inside the row (row_insert's mask), so the
    // line starts inside the row's entry span; prefetch tolerates any
    // address regardless.
    unsafe { prefetch_l1(t.row_base::<ROW_LOG>(hash).add(line).cast()) };
}

/// [`row_insert_fill`] over the grid `[from, last)` at `stride`, with the
/// insert's line prefetched a block ahead: the store is a random row line
/// of the multi-MiB entry table, so the loop retires on its
/// write-allocate misses. The hashes of a 64-position block are computed
/// and prefetched while the previous block's inserts run, so every insert
/// starts with its line already requested — the same insert stream, one
/// block of lease.
#[inline(always)]
pub(super) fn row_fill_grid<const ROW_LOG: u32>(
    t: RowHandle,
    win: &[u8],
    hash_log: u32,
    width: ChainHashWidth,
    from: usize,
    last: usize,
    stride: usize,
    base: u64,
) {
    const BLOCK: usize = 64;
    if from >= last {
        return;
    }
    let mut cur = [0u32; BLOCK];
    let mut nxt = [0u32; BLOCK];
    let mut idx = from;
    let mut end = last.min(idx + BLOCK * stride);
    let mut cur_n = 0usize;
    let mut i = idx;
    while i < end {
        let hash = row_hash_at(win, i, hash_log, ROW_LOG, width);
        row_fill_prefetch::<ROW_LOG>(t, hash);
        cur[cur_n] = hash;
        cur_n += 1;
        i += stride;
    }
    while cur_n != 0 {
        let next_end = last.min(end + BLOCK * stride);
        let mut next_n = 0usize;
        let mut j = end;
        while j < next_end {
            let hash = row_hash_at(win, j, hash_log, ROW_LOG, width);
            row_fill_prefetch::<ROW_LOG>(t, hash);
            nxt[next_n] = hash;
            next_n += 1;
            j += stride;
        }
        for (k, &hash) in cur[..cur_n].iter().enumerate() {
            row_insert_fill::<ROW_LOG>(t, hash, base + (idx + k * stride) as u64);
        }
        idx = end;
        end = next_end;
        cur_n = next_n;
        core::mem::swap(&mut cur, &mut nxt);
    }
}

/// Shared mutable state of the row scan's emit path: the row tables as
/// one Copy handle (the scan loop's SROA discipline — the driver's slice
/// borrows must not be re-derived per call; the handle SROAs into the
/// same two base pointers raw-pointer fields kept, so the emit helpers'
/// register behavior is unchanged), the output streams and the
/// per-block constants.
pub(super) struct RowEmit<'a, const HASH_LOG: u32> {
    pub(super) tables: RowHandle,
    pub(super) literals: &'a mut Vec<u8>,
    pub(super) seqs: &'a mut Vec<SeqWord>,
    pub(super) win_base: u64,
    /// Last absolute position whose hash reads stay inside the window.
    pub(super) insert_max: u64,
    pub(super) hash_log: u32,
    pub(super) width: ChainHashWidth,
}

impl<const HASH_LOG: u32> RowEmit<'_, HASH_LOG> {
    #[inline(always)]
    fn hash_at<const ROW_LOG: u32>(&self, win: &[u8], idx: usize) -> u32 {
        row_hash_at_log::<HASH_LOG, ROW_LOG>(win, idx, self.hash_log, self.width)
    }

    /// Emit the sequence for a match covering `match_len` bytes at window
    /// index `start` and index the covered range into the rows — libzstd's
    /// update policy (`ZSTD_row_update_internal`): dense through a 384-byte
    /// span, then past that the head 96 plus the tail 32 positions dense
    /// with the middle skipped (a row's fixed capacity makes every skipped
    /// boundary anchor a permanently lost candidate, which a stride grid
    /// skips three of four — text.l5 +0.9% size on the stride form — while
    /// the skipped middle is pure fill volume: text is 99.6% match bytes,
    /// and the skip is the difference between x0.60 and x1.47 vs libzstd
    /// there; the stride middle bought dll32.l8 -0.9pp, declined — a
    /// --file-only class against a corpus-shape speed axis).
    /// `inline(always)`: the chain's `emit_chain` lesson — an outlined
    /// emit pays its calling convention per sequence.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit<const ROW_LOG: u32>(
        &mut self,
        win: &[u8],
        anchor: u64,
        start: usize,
        match_len: usize,
        of_value: u32,
        rep: &mut [u32; 3],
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
        let end_abs = (self.win_base + match_end as u64).min(self.insert_max);
        let from = self.win_base + start as u64;
        // The clamped end can fall at or below the match start: a match
        // whose start sits inside the final HASH_READ span (the one-ahead
        // rep probe and the rep continuation both land there) meets an
        // insert_max already behind it. The wrapped subtraction below would
        // peel-insert positions whose hash reads run past the window.
        if from >= end_abs {
            return self.win_base + match_end as u64;
        }
        let span = IdxRange::new(from, end_abs);
        let mut seg_end = end_abs;
        if span.len() > 384 {
            seg_end = from + 96;
        }
        let mut p = from;
        while p < seg_end {
            let i = (p - self.win_base) as usize;
            let h = self.hash_at::<ROW_LOG>(win, i);
            row_insert_fill::<ROW_LOG>(self.tables, h, p);
            p += 1;
        }
        if seg_end < end_abs {
            p = end_abs - 32;
            while p < end_abs {
                let i = (p - self.win_base) as usize;
                let h = self.hash_at::<ROW_LOG>(win, i);
                row_insert_fill::<ROW_LOG>(self.tables, h, p);
                p += 1;
            }
        }
        self.win_base + match_end as u64
    }

    /// The row strategy's repcode continuation (`TableEmit::rep1_chain`'s
    /// twin): probe the second repeated offset after every match; each
    /// consumed position is row-inserted (a rep chain's covered fill).
    #[inline(always)]
    pub(super) fn rep1_row<const ROW_LOG: u32>(
        &mut self,
        win: &[u8],
        pos: u64,
        block_end: u64,
        rep: &mut [u32; 3],
        ramp: RampGate,
    ) -> u64 {
        let mut pos = pos;
        while block_end - pos >= MIN_MATCH as u64 {
            let pidx = (pos - self.win_base) as usize;
            if pidx < rep[1] as usize {
                break;
            }
            let cand = pidx - rep[1] as usize;
            if ramp.blocks(pos, self.win_base + cand as u64) {
                break;
            }
            // With exactly MIN_MATCH bytes of block left, read4's fourth
            // compare byte lies past the window (the next block's first
            // byte mid-frame, foreign memory at the frame tail), so
            // compare only the bytes the block holds — extend_match caps
            // the match at the window end either way.
            let head_matches = if block_end - pos > MIN_MATCH as u64 {
                read4(win, cand) == read4(win, pidx)
            } else {
                win[cand..cand + MIN_MATCH] == win[pidx..pidx + MIN_MATCH]
            };
            if !head_matches {
                break;
            }
            let ml = extend_match(win, pidx, cand);
            // The bound also clamps the emitted length (rep1_chain's
            // discipline): the stock caller passes the window end (a
            // no-op — the borrowed bulk window ends at the block end), the
            // LDM gap-parse passes a segment end so no chained match may
            // cross a wholesale emission's split.
            let ml = ml.min((block_end - pos) as usize);
            debug_assert!(ml >= MIN_MATCH);
            // The row hash reads HASH_READ bytes; a probe inside the final
            // span has no full hash over in-window bytes, so it leaves no
            // table entry (the scan tail never searches one).
            if pidx + HASH_READ <= win.len() {
                let h = self.hash_at::<ROW_LOG>(win, pidx);
                row_insert_fill::<ROW_LOG>(self.tables, h, pos);
            }
            pos = self.emit::<ROW_LOG>(win, pos, pidx, ml, 1, rep);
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

/// Compile-time scan profiles for the stock ladder rows: the `ROW_LOG` 4
/// band (levels 5-9, the balanced row twin's `L9` and its dieted
/// attempts) and the `ROW_LOG` 5/6 rows (levels 10-12): each folds the
/// row-invariant parameters to literals. The runtime profile keeps the
/// block parameters for clamped, dictionary and dieted geometries.
mod row_profile {
    pub(super) const RUNTIME: u32 = 0;
    pub(super) const L5: u32 = 1;
    pub(super) const L6: u32 = 2;
    pub(super) const L7: u32 = 3;
    pub(super) const L8: u32 = 4;
    pub(super) const L9: u32 = 5;
    pub(super) const L9_LIGHT: u32 = 6;
    pub(super) const L10: u32 = 7;
    pub(super) const L11: u32 = 8;
    pub(super) const L12: u32 = 9;

    // Zero is the runtime sentinel for every field; the lazy depth is
    // encoded plus one so the valid depth 0 stays representable.
    #[inline(always)]
    pub(super) const fn attempts(p: u32) -> usize {
        match p {
            L5 | L6 | L9_LIGHT => 8,
            L10 => 31,
            L11 | L12 => 63,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn lazy_depth_plus1(p: u32) -> u32 {
        match p {
            L5 => 1,
            L6 | L7 => 2,
            L8 | L9 | L9_LIGHT | L10 | L11 | L12 => 3,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn min_match(p: u32) -> usize {
        match p {
            L5 | L6 | L7 | L8 | L9 | L9_LIGHT | L10 | L11 | L12 => 5,
            _ => 0,
        }
    }

    /// Whether the profile folds the dictionary-row flag to false; the
    /// dispatch already excludes dictionary rows.
    #[inline(always)]
    pub(super) const fn folds_dict_row(p: u32) -> bool {
        matches!(p, L10 | L11 | L12)
    }

    #[inline(always)]
    pub(super) const fn max_window(p: u32) -> u64 {
        match p {
            L5 | L6 | L7 | L8 => 1 << 21,
            L9 | L9_LIGHT => 1 << 24,
            L10 | L11 | L12 => 1 << 22,
            _ => 0,
        }
    }
}

impl MatchGeneratorDriver {
    /// The tagged row-matcher strategy loop: the chain scan's selection
    /// semantics (rep probes, the job-start seed, the literal-aware lazy
    /// walk, the store gate, backward extension, the miss ramp) over row
    /// storage — the candidate source swaps from a chain-link chase to a
    /// one-cache-line row scan.
    pub(super) fn start_matching_row<const ROW_LOG: u32, const RAMPED: bool, const LDM: bool>(
        &mut self,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
    ) {
        if !RAMPED && !self.dict_row {
            let attempts = (self.params.search_depth as usize).min((1usize << ROW_LOG) - 1);
            let profile = match (
                ROW_LOG,
                self.params.hash_log,
                attempts,
                self.params.lazy_depth,
                self.params.min_match,
                self.params.chain_reach.unwrap_or(self.params.window) as u64,
            ) {
                (4, 19, 8, 0, 5, 0x200000) => row_profile::L5,
                (4, 19, 8, 1, 5, 0x200000) => row_profile::L6,
                (4, 20, 15, 1, 5, 0x200000) => row_profile::L7,
                (4, 20, 15, 2, 5, 0x200000) => row_profile::L8,
                (4, 21, 15, 2, 5, 0x1000000) => row_profile::L9,
                (4, 21, 8, 2, 5, 0x1000000) => row_profile::L9_LIGHT,
                (5, 21, 31, 2, 5, 0x400000) => row_profile::L10,
                (6, 21, 63, 2, 5, 0x400000) => row_profile::L11,
                (6, 22, 63, 2, 5, 0x400000) => row_profile::L12,
                _ => row_profile::RUNTIME,
            };
            match profile {
                row_profile::L5 => self
                    .start_matching_row_impl::<19, { row_profile::L5 }, ROW_LOG, RAMPED, LDM, false>(
                        literals, seqs,
                    ),
                row_profile::L6 => {
                    #[cfg(all(target_arch = "x86_64", feature = "std"))]
                    if !LDM && row_avx512_ok() {
                        // SAFETY: the feature check above enables the wrapper's
                        // avx512f, bmi2 and popcnt.
                        unsafe {
                            self.start_matching_row_impl_avx512::<
                                19,
                                { row_profile::L6 },
                                ROW_LOG,
                                RAMPED,
                                LDM,
                                true,
                            >(literals, seqs);
                        }
                    } else {
                        self.start_matching_row_impl::<
                            19,
                            { row_profile::L6 },
                            ROW_LOG,
                            RAMPED,
                            LDM,
                            false,
                        >(literals, seqs);
                    }
                    #[cfg(not(all(target_arch = "x86_64", feature = "std")))]
                    self.start_matching_row_impl::<
                        19,
                        { row_profile::L6 },
                        ROW_LOG,
                        RAMPED,
                        LDM,
                        false,
                    >(literals, seqs);
                }
                row_profile::L7 => {
                    if !LDM && row_avx512_ok() {
                        self.start_matching_row_impl::<
                            20,
                            { row_profile::L7 },
                            ROW_LOG,
                            RAMPED,
                            LDM,
                            true,
                        >(literals, seqs);
                    } else {
                        self.start_matching_row_impl::<
                            20,
                            { row_profile::L7 },
                            ROW_LOG,
                            RAMPED,
                            LDM,
                            false,
                        >(literals, seqs);
                    }
                }
                row_profile::L8 => {
                    if !LDM && row_avx512_ok() {
                        self.start_matching_row_impl::<
                            20,
                            { row_profile::L8 },
                            ROW_LOG,
                            RAMPED,
                            LDM,
                            true,
                        >(literals, seqs);
                    } else {
                        self.start_matching_row_impl::<
                            20,
                            { row_profile::L8 },
                            ROW_LOG,
                            RAMPED,
                            LDM,
                            false,
                        >(literals, seqs);
                    }
                }
                row_profile::L9 => {
                    if !LDM && row_avx512_ok() {
                        self.start_matching_row_impl::<
                            21,
                            { row_profile::L9 },
                            ROW_LOG,
                            RAMPED,
                            LDM,
                            true,
                        >(literals, seqs);
                    } else {
                        self.start_matching_row_impl::<
                            21,
                            { row_profile::L9 },
                            ROW_LOG,
                            RAMPED,
                            LDM,
                            false,
                        >(literals, seqs);
                    }
                }
                row_profile::L9_LIGHT => self
                    .start_matching_row_impl::<21, { row_profile::L9_LIGHT }, ROW_LOG, RAMPED, LDM, false>(
                        literals, seqs,
                    ),
                row_profile::L10 => self
                    .start_matching_row_impl::<21, { row_profile::L10 }, ROW_LOG, RAMPED, LDM, false>(
                        literals, seqs,
                    ),
                row_profile::L11 => self
                    .start_matching_row_impl::<21, { row_profile::L11 }, ROW_LOG, RAMPED, LDM, false>(
                        literals, seqs,
                    ),
                row_profile::L12 => self
                    .start_matching_row_impl::<22, { row_profile::L12 }, ROW_LOG, RAMPED, LDM, false>(
                        literals, seqs,
                    ),
                _ => self
                    .start_matching_row_impl::<0, { row_profile::RUNTIME }, ROW_LOG, RAMPED, LDM, false>(
                        literals, seqs,
                    ),
            }
        } else {
            self.start_matching_row_impl::<0, { row_profile::RUNTIME }, ROW_LOG, RAMPED, LDM, false>(
                literals, seqs,
            );
        }
    }

    /// [`Self::start_matching_row`] body at a fixed hash width and profile;
    /// hash width 0 and profile 0 read the block parameters.
    /// Each profile compiles as its own function so the dispatch wrapper's
    /// live set does not re-roll the fallback body's register allocation.
    /// The scan body lives in `row_scan_body.incl` so the scalar and hosted
    /// AVX-512 wrappers expand the same source. `LANES8` selects the
    /// eight-attempt L6 collect geometry in the hosted wrapper.
    #[inline(never)]
    #[allow(clippy::too_many_lines)]
    fn start_matching_row_impl<
        const HASH_LOG: u32,
        const PROFILE: u32,
        const ROW_LOG: u32,
        const RAMPED: bool,
        const LDM: bool,
        const AVX_ROW: bool,
    >(
        &mut self,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
    ) {
        const LANES8: bool = false;
        include!("row_scan_body.incl");
    }

    /// [`Self::start_matching_row_impl`] hosted in an AVX-512 function so the
    /// row collect inlines at both search sites without the per-search call,
    /// return and `vzeroupper`.
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    #[target_feature(enable = "avx512f,bmi2,popcnt")]
    #[inline(never)]
    #[allow(clippy::too_many_lines)]
    unsafe fn start_matching_row_impl_avx512<
        const HASH_LOG: u32,
        const PROFILE: u32,
        const ROW_LOG: u32,
        const RAMPED: bool,
        const LDM: bool,
        const AVX_ROW: bool,
    >(
        &mut self,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
    ) {
        const LANES8: bool = true;
        include!("row_scan_body.incl");
    }
}

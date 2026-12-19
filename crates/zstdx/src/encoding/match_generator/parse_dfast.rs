//! The two-table dfast strategy loop (level Fast) — a method of [`super::MatchGeneratorDriver`],
//! split out of the driver file for size. Field and helper access resolves
//! through the parent module.

use super::*;
#[cfg(feature = "scan_census")]
use crate::encoding::match_generator::census;

/// Word read in place of a candidate whose index fails the upper bound:
/// bytes a probed window word is unlikely to match, so the unconditional
/// compare usually misses and the hit path stays cold.
const DFAST_DUMMY: [u8; 8] = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0];

/// Select the candidate address: `win + idx` when `idx < ip`, else
/// `dummy_ptr` (libzstd's `selectAddr` form). The inline asm keeps the
/// comparison branchless and prevents LLVM from turning the probe back
/// into the branchy bound form.
#[inline(always)]
fn select_candidate_ptr(idx: u32, ip: u32, win: *const u8, dummy_ptr: *const u8) -> *const u8 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: baseline x86-64 register arithmetic only; the select
    // dereferences nothing, and the operands occupy distinct registers.
    unsafe {
        let p: *const u8;
        core::arch::asm!(
            "leaq ({win}, {idx}, 1), {p}",
            "cmpl {ip:e}, {idx:e}",
            "cmovae {d}, {p}",
            idx = in(reg) idx as usize,
            ip = in(reg) ip,
            win = in(reg) win,
            d = in(reg) dummy_ptr,
            p = out(reg) p,
            options(nostack, att_syntax),
        );
        p
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let valid_ptr = win.wrapping_add(idx as usize);
        if idx < ip {
            valid_ptr
        } else {
            dummy_ptr
        }
    }
}

/// Whether a resolved table index is a live candidate for the probe at
/// window index `ip`: strictly below `ip` and no farther back than
/// `max_window`. The wrapping u64 distance rejects the empty sentinel,
/// previous-cycle entries and entries at or past `ip` in one compare, and
/// `idx + max` cannot wrap for an admitted index (`ip + max_window < 2^32`).
#[inline(always)]
pub(super) fn candidate_in_window(idx: u32, ip: usize, max_window: u64) -> bool {
    let dist = (ip as u64).wrapping_sub(idx as u64);
    dist.wrapping_sub(1) < max_window
}

/// Candidate word load kept behind the address select: the asm load cannot
/// be sunk or reordered under the branch, so the probe keeps one branch on
/// the byte compare.
#[inline(always)]
unsafe fn load_candidate_u64(p: *const u8) -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        let mut v: u64;
        // SAFETY: see the call site contract; the asm reads 8 bytes at `p`.
        unsafe {
            core::arch::asm!(
                "movq ({p}), {v}",
                p = in(reg) p,
                v = out(reg) v,
                options(nostack, att_syntax),
            );
        }
        v
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // SAFETY: see the call site contract.
        unsafe { crate::bit_io::load_le64(p) }
    }
}

/// [`load_candidate_u64`]'s 4-byte twin, for the short probe.
#[inline(always)]
unsafe fn load_candidate_u32(p: *const u8) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        let mut v: u32;
        // SAFETY: see the call site contract; the asm reads 4 bytes at `p`.
        unsafe {
            core::arch::asm!(
                "movl ({p}), {v:e}",
                p = in(reg) p,
                v = out(reg) v,
                options(nostack, att_syntax),
            );
        }
        v
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // SAFETY: see the call site contract.
        unsafe { crate::bit_io::load_le32(p) }
    }
}

impl MatchGeneratorDriver {
    /// The double-hash strategy loop (level [`Level::Fast`], libzstd's
    /// dfast): one 8-byte long-hash probe and one 5-byte short-hash probe
    /// per position — no chain walk, no lazy deferral. A two-position
    /// pipeline overlaps the hash multiplies and table loads, a short hit
    /// is upgraded by the long probe prepared for the next position, and
    /// matched ranges re-seed both tables through a few anchors (see
    /// [`DfastEmit::emit`]). The miss step grows with the literal run
    /// (one per 256 B, libzstd's `kSearchStrength` grid).
    ///
    /// Armed LDM segments the block exactly like the fast loop (see
    /// [`Self::start_matching_fast`]): each retained candidate ends the
    /// current segment at its split and is emitted wholesale there, the
    /// scan parses only the literal gap ahead of it (probe margins at
    /// `seg_limit`, forward extensions clamped at the segment end, the
    /// repcode chains bounded and clamped), and the wholesale emission
    /// rides [`DfastEmit::emit`] so the anchor backfill keeps the stock
    /// policy. An empty candidate set is one segment — the stock parse,
    /// byte-identical.
    pub(super) fn start_matching_dfast<
        const RAMPED: bool,
        const MM4: bool,
        const LONG_LOG: u32,
        const SMALL_LOG: u32,
        const LDM: bool,
        const ATTACH: bool,
    >(
        &mut self,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
    ) {
        // Attached dictionary frames take the constant-log body when the
        // seeded geometry matches a full dfast row, folding the hash shifts
        // to immediates; clamped-window shapes keep the runtime-log body.
        if ATTACH && LONG_LOG == RUNTIME_LOG && SMALL_LOG == RUNTIME_LOG {
            let long_log = self.tables.head_len().trailing_zeros();
            let small_log = self.tables.second_len().trailing_zeros();
            match (long_log, small_log) {
                (17, 16) => {
                    return self.start_matching_dfast_impl::<RAMPED, MM4, 17, 16, LDM, ATTACH>(
                        literals, seqs,
                    );
                },
                (18, 18) => {
                    return self.start_matching_dfast_impl::<RAMPED, MM4, 18, 18, LDM, ATTACH>(
                        literals, seqs,
                    );
                },
                _ => {},
            }
        }
        self.start_matching_dfast_impl::<RAMPED, MM4, LONG_LOG, SMALL_LOG, LDM, ATTACH>(
            literals, seqs,
        );
    }

    #[allow(clippy::too_many_lines)]
    fn start_matching_dfast_impl<
        const RAMPED: bool,
        const MM4: bool,
        const LONG_LOG: u32,
        const SMALL_LOG: u32,
        const LDM: bool,
        const ATTACH: bool,
    >(
        &mut self,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
    ) {
        // Coordinate epoch (see `fast_shift` on the driver, and the fast
        // loop's entry note): the body below derives every absolute from
        // the `win_base` local, so rebasing it — plus slicing the window
        // forward when the shift passed the window base — runs the whole
        // block in `abs - shift` coordinates with the loop arithmetic
        // untouched, keeping the packed entries inside their 4-GiB
        // truncation horizon at any stream size.
        let shift = self.fast_shift;
        debug_assert!(self.pos >= shift && self.anchor >= shift && self.block_end >= shift);
        let off = shift.saturating_sub(self.win_base) as usize;
        let win = &window_slice(&self.win, self.ext.as_ref())[off..];
        // Known rows instantiate with their logs as constants (the hash
        // shifts fold to immediates and the two shift registers free up);
        // clamped-window shapes pass [`RUNTIME_LOG`] for both.
        let long_log = if LONG_LOG == RUNTIME_LOG {
            self.tables.head_len().trailing_zeros()
        } else {
            LONG_LOG
        };
        let small_log = if SMALL_LOG == RUNTIME_LOG {
            self.tables.second_len().trailing_zeros()
        } else {
            SMALL_LOG
        };
        let win_base = self.win_base.saturating_sub(shift);
        // The ramp's absolute band rides the same rebase; OFF gates stay
        // OFF under the shift, and the depth is a distance.
        let mut ramp = self.ramp;
        ramp.start = ramp.start.saturating_sub(shift);
        ramp.end = ramp.end.saturating_sub(shift);
        let block_end = self.block_end - shift;
        // The window holds the committed block, so `block_end >= win_base`
        // and the subtraction cannot wrap.
        let block_len = (block_end - win_base) as usize;
        // Probing hashes 8 bytes, so the last probeable window index; the
        // insert bound coincides with it (the window ends at the block), so
        // one shared limit serves both.
        let limit_idx = block_len
            .saturating_sub(HASH_READ)
            .min(win.len().saturating_sub(HASH_READ));
        let insert_max_idx = limit_idx;
        // Armed frames keep the stock scan domain through `chain_reach`
        // (the widened window is the far domain); stock frames have none.
        let max_window = self.params.chain_reach.unwrap_or(self.params.window) as u64;
        let mut rep = self.rep;
        let mut rep_pending = self.rep_pending;
        let mut seed_offset = self.seed_offset;
        let mut seed_hits = self.seed_hits;
        let mut seed_budget = self.seed_budget;
        // Scan cursors in the rebased domain (the fields are true
        // coordinates; `win_base` above is already rebased, so the shift
        // comes out of the fields' side of the difference).
        let mut anchor_idx = (self.anchor - shift - win_base) as usize;
        let mut ip_idx = (self.pos - shift - win_base) as usize;
        // The scan's own table writes go through the Copy handles: routing
        // them through slice fields kept the pointers, log shifts and tag
        // stack-resident (a re-load per access, the classic SROA failure at
        // this loop's live-value count).
        // The two tables live in ONE allocation: the small table is a
        // fixed displacement off the long table's base (the row's const
        // log), so the loop keeps a single table base live instead of
        // two pointers — one register and its spill round-trips off the
        // hottest loop's live set. The split contract becomes the pair
        // construction ([`HeadTables::dfast_pair`]); the known-log rows
        // pass the compile-time head size so the displacement folds.
        let split = if LONG_LOG == RUNTIME_LOG {
            self.tables.head_len()
        } else {
            1usize << LONG_LOG
        };
        let (long, small) = self.tables.dfast_pair(split, long_log, small_log);
        // Attached dictionary frame: the read-only dictionary long/short
        // tables beside the payload pair, and the payload generation bias.
        let tag: u32 = if ATTACH {
            self.payload_tag
        } else {
            0
        };
        #[cfg(feature = "std")]
        let (dict_long, dict_small) = if ATTACH {
            debug_assert_eq!(shift, 0, "attached tables live in unshifted coordinates");
            let dict = self
                .dict_attach_tables()
                .expect("attached dictionary frame");
            (
                ReadTableHandle::of_slice(dict.heads(), long_log),
                ReadTableHandle::of_slice(dict.second(), small_log),
            )
        } else {
            (ReadTableHandle::dummy(), ReadTableHandle::dummy())
        };
        #[cfg(not(feature = "std"))]
        let (dict_long, dict_small) = {
            let _ = ATTACH;
            (ReadTableHandle::dummy(), ReadTableHandle::dummy())
        };
        // Dictionary frames hash the short table over 4 bytes (libzstd's
        // small-table dfast rows, minMatch 4 — see `dict_row`); every other
        // instantiation keeps the 5-byte width, so its body compiles
        // byte-identically to the pre-`MM4` form.
        let short_width = if MM4 {
            ChainHashWidth::Four
        } else {
            ChainHashWidth::Five
        };
        let mut emit = DfastEmit {
            long,
            small,
            literals,
            seqs,
            win_base,
            insert_max_idx,
            long_log,
            small_log,
            width: short_width,
            entry_base: if ATTACH {
                (win_base as u32).wrapping_add(1).wrapping_add(tag)
            } else {
                (win_base as u32).wrapping_add(1)
            },
        };

        // Long-distance candidates of this block ([`Self::ldm_generate`]):
        // `ldm_i` (a driver field) is the first unconsumed one, each
        // ending a segment at its split. Generate's anchor skip keeps
        // spans disjoint and splits ascending. The segment state is
        // memory-resident on purpose: as locals, the slice pointer and
        // length, the cursor and the win flag stayed in registers across
        // the gap-scan back edge, and that loop spills whatever it cannot
        // keep (the armed dll scan's per-event excess sits exactly there).
        // The per-boundary reloads are segment-granular and the loop's raw
        // table stores stop LLVM from hoisting them back into registers.
        // The `LDM = false` instantiation folds every access below away,
        // so the segment loop stays the stock single-segment scan.
        if LDM {
            self.ldm_i = 0;
            self.ldm_won = false;
        }

        // Resolve a table entry to a window index in the entry domain. The
        // long probe selects the window address or [`DFAST_DUMMY`] with a
        // branchless `idx < ip` compare (libzstd's selectAddr form), compares
        // the bytes there, and only on a byte match test the `idx < ip`
        // admission and the window bar; `idx = entry - lo` wraps above `ip`
        // for the empty sentinel, previous-cycle entries and entries past the
        // scanning position, so an invalid index never reaches a window
        // address. The short probe keeps the strict `idx < ip` bound form.
        //
        // `pos - shift` stays within the fast epoch span and `max_window`
        // within the window log, so `lo + ip = pos_abs + 1` never reaches
        // 2^32 and the index arithmetic is exact in u32.
        let lo = (win_base + 1) as u32;
        // The payload table's entry base carries the generation tag; the
        // dictionary handles keep the unbiased `lo`.
        let table_lo = if ATTACH {
            lo.wrapping_add(tag)
        } else {
            lo
        };
        let max_window_u32 = max_window as u32;
        debug_assert!(win_base + block_len as u64 + max_window + 1 < (1 << 32));

        // The current segment's bounds, retargeted per segment: `seg_limit`
        // is the probe margin (the stock `limit_idx` semantics inside the
        // segment), `seg_end` the clamp target for forward extensions — C's
        // per-gap compressor call counts to the gap end, so an emission may
        // cover bytes up to the split but never past it. Declared before
        // the scan macro: macro-internal identifiers resolve against the
        // definition site's locals. `$ldm` likewise: the gap bounds only
        // exist in the segmenting instantiation.
        let mut seg_limit;
        let mut seg_end;

        // Outer loop: one pass per emitted match; re-entering resets the
        // miss step. The inner loop walks single positions until a match
        // or the block tail. Like the fast loop, the body runs in two
        // phases (see `scan_fast`): the seeded phase carries the job-start
        // seed/gate state, the steady phase folds it out — this loop's live
        // set is even larger (two tables, two hash logs), so the dead
        // weight cost more here.
        macro_rules! scan_dfast {
            ($outer:lifetime, $gated:literal, $ldm:expr) => {
                // The short-match upgrade probes at ip + 1, so a pass needs a
                // full position pair inside the segment.
                if ip_idx + 1 > seg_limit {
                    break $outer;
                }
                let mut ip1_idx = ip_idx + 1;
                // One window word per position: `v0` feeds the current
                // position's hashes and compares and carries across the
                // miss step; `v1` feeds the preload at `ip1_idx`.
                let mut v0 = read8(win, ip_idx);
                let mut hl0 = hash8_word(v0, long_log);
                let mut entry_l0 = long.get(hl0);

                loop {
                // `ip1_idx` jumps ahead of `ip_idx + 1` on the miss step,
                // so this word belongs to the prepared probe only; the rep
                // probe at `ip_idx + 1` reads its own bytes.
                let v1 = read8(win, ip1_idx);
                let hs0 = hash_width_word(v0, small_log, short_width);
                let entry_s0 = small.get(hs0);
                let pos_abs = win_base + ip_idx as u64;
                // Insert after both lookups, before probing (newest-wins).
                let entry = table_lo.wrapping_add(ip_idx as u32);
                long.put(hl0, entry);
                small.put(hs0, entry);

                // Repcode pre-probe one byte ahead: the probed byte stays a
                // pending literal, so of_value 1 encodes rep0 instead of a
                // swap, and no backward extension may consume it. Gated job
                // starts skip the probe (unknown decoder history). The bound
                // is window-relative: `probe >= rep[0]` is
                // `win_base + probe >= win_base + rep[0]` with win_base
                // folded out.
                if !($gated && rep_pending != 0) {
                    let probe = ip_idx + 1;
                    if probe >= rep[0] as usize {
                        let cand = probe - rep[0] as usize;
                        if read4(win, cand) == read4(win, probe)
                            && !ramp_blocks::<RAMPED>(ramp,
                                win_base + probe as u64,
                                win_base + cand as u64,
                            )
                        {
                            // Gap bound folded into the extend
                            // (`extend_match_gap` is the clamp folded in,
                            // byte-identical): the chained emission below
                            // must not cover bytes past the split.
                            let ml = if $ldm {
                                extend_match_gap(win, probe, cand, seg_end - probe)
                            } else {
                                extend_match(win, probe, cand)
                            };
                            debug_assert!(ml >= MIN_MATCH);
                            anchor_idx =
                                emit.emit(win, anchor_idx, ip_idx, probe, ml, 1, &mut rep);
                            ip_idx = emit.rep_chain::<RAMPED, $ldm>(win, anchor_idx, seg_limit, &mut rep, ramp);
                            // The chain's matches advance the anchor too.
                            anchor_idx = ip_idx;
                            continue $outer;
                        }
                    }
                }

                // Seed-offset probe (job starts only): direct byte compare
                // at the prefill-detected long-repeat offset — neither
                // single-candidate table can serve it (see `seed_offset`).
                // Mirrors the fast loop's twin block.
                if $gated && seed_offset != 0 {
                    // Wraps huge when the seed offset reaches past pos or
                    // below the window floor; the `ci < ip_idx` compare
                    // rejects both.
                    let ci = (pos_abs - seed_offset as u64 - win_base) as usize;
                    // Strictly older than the probed position: the rep
                    // probe's pos-advance can otherwise cancel a seed
                    // offset of one into a zero-offset self-compare (the
                    // pays gate's ilog2(0)).
                    if ci < ip_idx && read4(win, ci) == v0 as u32 {
                        // Gap bound folded into the extend (the match
                        // starts at ip_idx), as above.
                        let mut ml = if $ldm {
                            extend_match_gap(win, ip_idx, ci, seg_end - ip_idx)
                        } else {
                            extend_match(win, ip_idx, ci)
                        };
                        if ml >= 6
                            && pays_for_offset(ml, ip_idx, ci, false)
                            && !ramp_blocks::<RAMPED>(ramp, pos_abs, win_base + ci as u64)
                        {
                            let mut start = ip_idx;
                            let mut c = ci;
                            let cfl = ramp_ext_floor::<RAMPED>(ramp, ci, win_base);
                            while start > anchor_idx && c > cfl && win[c - 1] == win[start - 1] {
                                c -= 1;
                                start -= 1;
                                ml += 1;
                            }
                            let of_value = (start - c + 3) as u32;
                            anchor_idx =
                                emit.emit(win, anchor_idx, ip_idx, start, ml, of_value, &mut rep);
                            rep_pending = rep_pending.saturating_sub(1);
                            seed_hits += 1;
                            if seed_hits >= SEED_MATCHES {
                                seed_offset = 0;
                            }
                            ip_idx = if rep_pending == 0 {
                                emit.rep_chain::<RAMPED, $ldm>(win, anchor_idx, seg_limit, &mut rep, ramp)
                            } else {
                                anchor_idx
                            };
                            anchor_idx = ip_idx;
                            continue $outer;
                        }
                    }
                    seed_budget -= 1;
                    if seed_budget == 0 {
                        seed_offset = 0;
                    }
                }

                let hl1 = hash8_word(v1, long_log);

                // Long probe: a full 8-byte match at the long-hash candidate.
                {
                    let idx = if ATTACH && entry_l0 > tag {
                        entry_l0.wrapping_sub(table_lo)
                    } else if ATTACH {
                        dict_long.get(hl0).wrapping_sub(lo)
                    } else {
                        entry_l0.wrapping_sub(lo)
                    };
                    let cand_ptr =
                        select_candidate_ptr(idx, ip_idx as u32, win.as_ptr(), DFAST_DUMMY.as_ptr());
                    // SAFETY: `select_candidate_ptr` picks `win + idx` only
                    // for `idx < ip_idx <= limit_idx`, so the 8-byte word lies
                    // in the window, and `DFAST_DUMMY` otherwise.
                    let word = unsafe { load_candidate_u64(cand_ptr) };
                    if word == v0 {
                        if candidate_in_window(idx, ip_idx, max_window)
                            && !ramp_blocks::<RAMPED>(ramp, pos_abs, win_base + idx as u64)
                        {
                            let cand = idx as usize;
                            let mut start = ip_idx;
                            let mut c = cand;
                            // Gap bound folded into the extend, as above.
                            let mut ml = if $ldm {
                                extend_match_gap_after8(win, ip_idx, cand, seg_end - ip_idx)
                            } else {
                                extend_match_after8(win, ip_idx, cand)
                            };
                            let cfl = ramp_ext_floor::<RAMPED>(ramp, cand, win_base);
                            // Backward catch-up into the pending literals; the
                            // offset (start - c) stays constant.
                            while start > anchor_idx && c > cfl && win[c - 1] == win[start - 1] {
                                c -= 1;
                                start -= 1;
                                ml += 1;
                            }
                            let of_value = (start - c + 3) as u32;
                            anchor_idx =
                                emit.emit(win, anchor_idx, ip_idx, start, ml, of_value, &mut rep);
                            if ip1_idx < anchor_idx {
                                // The emit moved the anchor past ip1, so the
                                // match covers it: indexing it cannot pollute
                                // later probes.
                                long.put(hl1, table_lo.wrapping_add(ip1_idx as u32));
                            }
                            // A literal offset shifts the decoder's history one
                            // slot down; after the third one a job-start gate
                            // has fully converged and repcode use is safe
                            // again.
                            if $gated {
                                rep_pending = rep_pending.saturating_sub(1);
                                ip_idx = if rep_pending == 0 {
                                    emit.rep_chain::<RAMPED, $ldm>(win, anchor_idx, seg_limit, &mut rep, ramp)
                                } else {
                                    anchor_idx
                                };
                            } else {
                                ip_idx = emit.rep_chain::<RAMPED, $ldm>(win, anchor_idx, seg_limit, &mut rep, ramp);
                            }
                            // The chain's matches advance the anchor too.
                            anchor_idx = ip_idx;
                            continue $outer;
                        }
                    }
                }

                let entry_l1 = long.get(hl1);

                // Short probe: 4 bytes at the short-hash candidate, upgraded
                // by the long probe prepared for the next position.
                {
                    let idx = if ATTACH && entry_s0 > tag {
                        entry_s0.wrapping_sub(table_lo)
                    } else if ATTACH {
                        dict_small.get(hs0).wrapping_sub(lo)
                    } else {
                        entry_s0.wrapping_sub(lo)
                    };
                    let cand_ptr = select_candidate_ptr(
                        idx,
                        ip_idx as u32,
                        win.as_ptr(),
                        DFAST_DUMMY.as_ptr(),
                    );
                    // SAFETY: `select_candidate_ptr` picks `win + idx` only
                    // for `idx < ip_idx <= limit_idx`, so the 4-byte word lies
                    // in the window, and `DFAST_DUMMY` otherwise.
                    let word = unsafe { load_candidate_u32(cand_ptr) };
                    if word == v0 as u32 {
                        if candidate_in_window(idx, ip_idx, max_window) {
                        let cand = idx as usize;
                        let mut start = ip_idx;
                        let mut c = cand;
                        // Gap bound folded into the extend, as above.
                        let mut ml = if $ldm {
                            extend_match_gap(win, ip_idx, cand, seg_end - ip_idx)
                        } else {
                            extend_match(win, ip_idx, cand)
                        };
                        let idx1 = if ATTACH && entry_l1 > tag {
                            entry_l1.wrapping_sub(table_lo)
                        } else if ATTACH {
                            dict_long.get(hl1).wrapping_sub(lo)
                        } else {
                            entry_l1.wrapping_sub(lo)
                        };
                        if idx1 < ip1_idx as u32
                            && idx1.wrapping_add(max_window_u32) >= ip1_idx as u32
                            && read8(win, idx1 as usize) == v1
                        {
                            let c1 = idx1 as usize;
                            // Gap bound folded into the extend for the
                            // upgrade candidate (its match starts at ip1).
                            let l1len = if $ldm {
                                extend_match_gap_after8(win, ip1_idx, c1, seg_end - ip1_idx)
                            } else {
                                extend_match_after8(win, ip1_idx, c1)
                            };
                            if l1len > ml {
                                start = ip1_idx;
                                c = c1;
                                ml = l1len;
                            }
                        }
                        // A ramp-blocked pair falls through to the miss
                        // advance below (never `break`: the inner loop's
                        // advance is what moves past this position).
                        if !ramp_blocks::<RAMPED>(ramp, win_base + start as u64, win_base + c as u64) {
                            let cfl = ramp_ext_floor::<RAMPED>(ramp, c, win_base);
                            while start > anchor_idx && c > cfl && win[c - 1] == win[start - 1] {
                                c -= 1;
                                start -= 1;
                                ml += 1;
                            }
                            let of_value = (start - c + 3) as u32;
                            anchor_idx =
                                emit.emit(win, anchor_idx, ip_idx, start, ml, of_value, &mut rep);
                            if ip1_idx < anchor_idx {
                                // The emit moved the anchor past ip1, so the
                                // match covers it: indexing it cannot pollute
                                // later probes.
                                long.put(hl1, table_lo.wrapping_add(ip1_idx as u32));
                            }
                            if $gated {
                                rep_pending = rep_pending.saturating_sub(1);
                                ip_idx = if rep_pending == 0 {
                                    emit.rep_chain::<RAMPED, $ldm>(win, anchor_idx, seg_limit, &mut rep, ramp)
                                } else {
                                    anchor_idx
                                };
                            } else {
                                ip_idx = emit.rep_chain::<RAMPED, $ldm>(win, anchor_idx, seg_limit, &mut rep, ramp);
                            }
                            // The chain's matches advance the anchor too.
                            anchor_idx = ip_idx;
                            continue $outer;
                        }
                    }
                    }
                }

                // Miss: advance the pair; the step grows with the literal
                // run (one per 256 B), so compressible data keeps probing
                // every byte while incompressible runs accelerate. A step
                // may overshoot the segment end; the loop bound ends the
                // gap there and the overshoot bytes stay pending literals.
                ip_idx = ip1_idx;
                ip1_idx += 1 + ((ip1_idx - anchor_idx) >> 8);
                hl0 = hl1;
                v0 = v1;
                entry_l0 = entry_l1;
                if ip1_idx > seg_limit {
                    break;
                }
            }
            // The pair left the segment: nothing left to probe.
            break $outer;
            };
        }
        // One segment per long-distance candidate (plus the final one to
        // the block end): the gap scans run the stock two-phase loop with
        // every bound retargeted at the segment's, then the candidate
        // emits wholesale at its split. The phases span segments like
        // blocks — the seeded state is the scan's, not a segment's. The
        // `ip_idx + 1 > seg_limit` entry guard holds both cursors at/below
        // `seg_limit = seg_end - HASH_READ` for the whole body, so every
        // naked `seg_end - ip_idx` / `seg_end - probe` derivation below is
        // wrap-free by the guard; splits sit at/after the block start,
        // which the entry debug_assert keeps at/after the shift.
        'segments: loop {
            // Only the segment bounds cross into the scan loop (the stock
            // body's own); the candidate re-reads at the boundary, the
            // same memory-residency form as the fast loop's segment state.
            seg_end = if LDM {
                self.ldm_seqs
                    .get(self.ldm_i)
                    .map_or(block_len, |s| (s.split - shift - win_base) as usize)
            } else {
                block_len
            };
            seg_limit = seg_end.saturating_sub(HASH_READ);
            // Seeded phase (job starts only; bulk-ST skips it entirely),
            // then the steady phase — same convergence contract as
            // `scan_fast`.
            'seeded: while (rep_pending != 0 || seed_offset != 0) && ip_idx < seg_limit {
                scan_dfast!('seeded, true, LDM);
            }
            'outer: loop {
                scan_dfast!('outer, false, LDM);
            }
            let seq = if LDM {
                self.ldm_seqs.get(self.ldm_i).copied()
            } else {
                None
            };
            let Some(seq) = seq else {
                // Last segment: the stock literals-only tail rule.
                if !emit.seqs.is_empty() && anchor_idx < block_len {
                    let len = block_len - anchor_idx;
                    #[cfg(feature = "scan_census")]
                    census::add(census::Ev::LitStageBytes, len as u64);
                    emit.literals
                        .extend_from_slice(&win[anchor_idx..anchor_idx + len]);
                }
                break 'segments;
            };
            self.ldm_i += 1;
            debug_assert_eq!(seq.split - shift, win_base + seg_end as u64);
            // The 4-byte guard only defends a stale candidate (generate
            // verified the whole span at fill time); the ramp check keeps
            // the depth guarantee — a candidate whose source sits in the
            // band below the job start cannot emit wholesale. Either
            // failure drops the candidate and re-opens the split as gap
            // bytes of the next segment, the pending literals still
            // attached.
            let cand_abs = (win_base + seg_end as u64).checked_sub(seq.offset.get() as u64);
            let valid = match cand_abs {
                Some(c) if c >= win_base && seq.len as usize >= MIN_MATCH => {
                    read4(win, (c - win_base) as usize) == read4(win, seg_end)
                        && !ramp_blocks::<RAMPED>(ramp, win_base + seg_end as u64, c)
                },
                _ => false,
            };
            if !valid {
                ip_idx = seg_end;
                continue 'segments;
            }
            // The wholesale emission: the gap's pending literals become the
            // candidate's own literal run, the match carries generate's
            // measured span, and the offset enters the repcode history like
            // any literal-offset sequence. The split lands where the gear
            // hash triggered, mid-match for misaligned twins — the emission
            // backward-extends into the pending gap literals like every
            // other emission (the offset stays constant), and rides the
            // row's own emit so the anchor backfill keeps the stock policy.
            let mut start = seg_end;
            let mut cand = (cand_abs.unwrap() - win_base) as usize;
            let mut ml = seq.len as usize;
            let cfl = ramp_ext_floor::<RAMPED>(ramp, cand, win_base);
            while start > anchor_idx && cand > cfl && win[cand - 1] == win[start - 1] {
                cand -= 1;
                start -= 1;
                ml += 1;
            }
            anchor_idx = emit.emit(
                win,
                anchor_idx,
                seg_end,
                start,
                ml,
                seq.offset.get() + 3,
                &mut rep,
            );
            self.ldm_won = true;
            // A wholesale emission is a literal-offset sequence: the
            // job-start rep gate counts it.
            rep_pending = rep_pending.saturating_sub(1);
            // Offset-2 chain after the emission (the row's convention:
            // every literal-offset emission rides rep1 while it pays),
            // bounded at the next candidate's split; a chain that covers a
            // split drops that candidate (the coverage rule — its span is
            // emitted content).
            let bound = self
                .ldm_seqs
                .get(self.ldm_i)
                .map_or(block_end, |s| s.split - shift);
            let mut cursor = anchor_idx;
            if rep_pending == 0 {
                let bound_limit = IdxRange::new(win_base, bound.max(win_base))
                    .len()
                    .saturating_sub(HASH_READ as u64) as usize;
                cursor =
                    emit.rep_chain::<RAMPED, true>(win, anchor_idx, bound_limit, &mut rep, ramp);
            }
            while self.ldm_i < self.ldm_seqs.len()
                && self.ldm_seqs[self.ldm_i].split - shift < win_base + cursor as u64
            {
                self.ldm_i += 1;
            }
            if cursor >= block_len {
                break 'segments;
            }
            ip_idx = cursor;
            anchor_idx = cursor;
        }
        if LDM {
            self.ldm_note_block(self.ldm_won);
        }
        self.pos = self.block_end;
        self.anchor = self.block_end;
        self.rep = rep;
        self.rep_pending = rep_pending;
        self.seed_offset = seed_offset;
        self.seed_hits = seed_hits;
        self.seed_budget = seed_budget;
    }
}

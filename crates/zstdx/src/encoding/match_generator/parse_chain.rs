//! The hash-chain strategy loop (levels above Fast) — a method of [`super::MatchGeneratorDriver`],
//! split out of the driver file for size. Field and helper access resolves
//! through the parent module.

use super::*;
#[cfg(feature = "scan_census")]
use crate::encoding::match_generator::census;

/// [`hash_at_width`] with a compile-time hash log; zero keeps the runtime
/// width.
#[inline(always)]
fn hash_at_width_log<const HASH_LOG: u32>(
    win: &[u8],
    idx: usize,
    log: u32,
    width: ChainHashWidth,
) -> usize {
    if HASH_LOG == 0 {
        return hash_at_width(win, idx, log, width);
    }
    // SAFETY: same read contract as hash_at_width (HASH_READ bytes of
    // window ahead of idx; the callers bound-check once per loop).
    unsafe {
        let v = crate::bit_io::load_le64(win.as_ptr().add(idx)) & width.mask();
        (v.wrapping_mul(HASH_PRIME) >> (64 - HASH_LOG)) as usize
    }
}

/// Compile-time scan profiles for the stock chain row (level 9 and the
/// balanced chain): the runtime profile keeps the block parameters for
/// clamped windows, dictionary rows and forced geometries.
mod chain_profile {
    pub(super) const RUNTIME: u32 = 0;
    pub(super) const L9_KEEP: u32 = 1;
    pub(super) const L9_SHRINK: u32 = 2;

    // Zero is the runtime sentinel for every field; the lazy depth is
    // encoded plus one so the valid depth 0 stays representable.
    #[inline(always)]
    pub(super) const fn search_depth(p: u32) -> usize {
        match p {
            L9_KEEP | L9_SHRINK => 8,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn lazy_depth_plus1(p: u32) -> u32 {
        match p {
            L9_KEEP | L9_SHRINK => 3,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn min_match(p: u32) -> usize {
        match p {
            L9_KEEP | L9_SHRINK => 5,
            _ => 0,
        }
    }

    #[inline(always)]
    pub(super) const fn max_window(p: u32) -> u64 {
        match p {
            L9_KEEP => 1 << 22,
            L9_SHRINK => 1 << 12,
            _ => 0,
        }
    }
}

impl MatchGeneratorDriver {
    /// The hash-chain strategy loop (levels above [`Level::Fastest`]):
    /// walk same-hash candidates through the chain table up to the level's
    /// search depth, prefer repcode candidates (they encode nearly free),
    /// and defer emission across up to `lazy_depth` further positions when
    /// a longer match may start there — libzstd's lazy family.
    ///
    /// Armed LDM segments the block (libzstd's `ZSTD_ldm_blockCompress`
    /// for the lazy family, the btlazy row's model): each long-distance
    /// candidate ends the current segment at its split and is emitted
    /// wholesale there, and the scan parses only the literal gap ahead of
    /// it, bounded at the split like C's per-gap compressor call (forward
    /// counts, the lazy walk and the offset-2 chain all stop there). The
    /// seam carries C's `ZSTD_ldm_limitTableUpdate`: the chain table
    /// catches up at most 512 bytes behind the emission. An empty
    /// candidate set (LDM off, gated or far-less shapes) is one segment —
    /// the stock parse, byte-identical.
    pub(super) fn start_matching_chain<const LDM: bool>(
        &mut self,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
    ) {
        let max_window = self.params.chain_reach.unwrap_or(self.params.window) as u64;
        let profile = if !self.dict_row
            && !self.ramp.is_armed()
            && self.params.hash_log == 21
            && self.params.search_depth == 8
            && self.params.lazy_depth == 2
            && self.params.min_match == 5
        {
            match max_window {
                0x400000 => chain_profile::L9_KEEP,
                0x1000 => chain_profile::L9_SHRINK,
                _ => chain_profile::RUNTIME,
            }
        } else {
            chain_profile::RUNTIME
        };
        match profile {
            chain_profile::L9_KEEP => self
                .start_matching_chain_impl::<21, { chain_profile::L9_KEEP }, LDM>(literals, seqs),
            chain_profile::L9_SHRINK => self
                .start_matching_chain_impl::<21, { chain_profile::L9_SHRINK }, LDM>(literals, seqs),
            _ => {
                self.start_matching_chain_impl::<0, { chain_profile::RUNTIME }, LDM>(literals, seqs)
            },
        }
    }

    /// [`Self::start_matching_chain`] body at a fixed hash log and profile;
    /// hash log 0 and profile 0 read the block parameters. Each profile
    /// compiles as its own function so the dispatch wrapper's live set does
    /// not re-roll the fallback body's register allocation.
    #[inline(never)]
    #[allow(clippy::too_many_lines)]
    fn start_matching_chain_impl<const HASH_LOG: u32, const PROFILE: u32, const LDM: bool>(
        &mut self,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
    ) {
        let win = window_slice(&self.win, self.ext.as_ref());
        let ramp = if PROFILE == chain_profile::RUNTIME {
            self.ramp
        } else {
            RampGate::OFF
        };
        let hash_log = if HASH_LOG == 0 {
            self.params.hash_log
        } else {
            HASH_LOG
        };
        let (heads, links) = self.tables.chain_pair(hash_log);
        let win_base = self.win_base;
        // The chain heads' coordinate origin (see `head_origin`): a
        // loop-invariant shift folded into every head insert and the walk's
        // distance resolve.
        let origin = self.head_origin;
        let block_end = self.block_end;
        let search_depth = match chain_profile::search_depth(PROFILE) {
            0 => self.params.search_depth as usize,
            v => v,
        };
        let lazy_depth = match chain_profile::lazy_depth_plus1(PROFILE) {
            0 => self.params.lazy_depth,
            v => v - 1,
        };
        let min_match = match chain_profile::min_match(PROFILE) {
            0 => self.params.min_match as usize,
            v => v,
        };
        let dict_row = if PROFILE == chain_profile::RUNTIME {
            self.dict_row
        } else {
            false
        };
        let width = ChainHashWidth::of(self.dict_row);
        // The dictionary-armed greedy row (lazy_depth 0) runs the exact-once
        // insert discipline: its emission start is the scan-inserted position
        // itself, so the covered fill must not re-insert it (a self-reference
        // severs the bucket's older history), and a rep hit's advance must
        // not plant the advanced position under the searched position's hash.
        let greedy_once = dict_row && lazy_depth == 0;
        let max_window = match chain_profile::max_window(PROFILE) {
            0 => self.params.chain_reach.unwrap_or(self.params.window) as u64,
            v => v,
        };
        // The span end is trivially at/after its start; tiny first blocks
        // never reach an emit, so the bound is never consulted when
        // `win.len() < HASH_READ`.
        let insert_max = win_base + win.len().saturating_sub(HASH_READ) as u64;
        // The scan's own table accesses go through the Copy handles (see
        // the fast loop's note on the same SROA failure); emits go through
        // the context. Derived here, before the context below takes its
        // borrow; the loop and the emit helpers never access a slot
        // concurrently, and the tables are never resized.
        let mut emit = TableEmit {
            table: heads,
            literals,
            seqs,
            win_base,
            insert_max,
            hash_log,
            // The chain's emits go through `emit_chain`; the covered-fill
            // policy only separates the dictionary rows' dense interior
            // fill from the no-dict stride grids.
            covered_fill: if dict_row {
                CoveredFill::DictDense
            } else {
                CoveredFill::Dense
            },
            width,
            origin,
            exact_once: greedy_once,
        };
        let hash_read = HASH_READ as u64;
        // Catch-up cursor (dictionary rows only; see `chain_filled`) —
        // the cursor updates unconditionally below, so the fill's guard
        // carries the `dict_row` term (no-dict frames must never take it).
        let mut next_ins = self.chain_filled;
        let mut pos = self.pos;
        let mut anchor = self.anchor;
        let mut rep = self.rep;
        let mut rep_pending = self.rep_pending;
        let mut miss_count = self.miss_count;
        let mut seed_offset = self.seed_offset;
        let mut seed_hits = self.seed_hits;
        let mut seed_budget = self.seed_budget;
        let lit_lens = &self.lit_lens;
        // Long-distance candidates of this block ([`Self::ldm_generate`]):
        // `ldm_i` is the first unconsumed one, each ending a segment at
        // its split. Generate's anchor skip keeps spans disjoint and
        // splits ascending. The `LDM = false` instantiation binds the
        // empty slice constant, so the segment loop folds to the stock
        // single-segment scan.
        let ldm_seqs: &[LdmSeq] = if LDM {
            &self.ldm_seqs[..]
        } else {
            &[]
        };
        let mut ldm_i = 0usize;
        let mut ldm_won = false;

        // Chain-walk search from the hash head `entry` at the scan position,
        // returning the longest match's (length, candidate window index):
        // the module-level [`chain_search`], inlined here and in the lazy
        // walk below. The head entry is computed once by the caller (the
        // insert block links the same value — see there). `bound` is the
        // current segment end — the block end, or the next candidate's
        // split.
        let search = |win: &[u8], pos: WinPos, entry: u32, bound: u64| -> (usize, usize) {
            chain_search(
                win,
                links,
                pos,
                entry,
                bound,
                search_depth,
                max_window,
                origin,
                ramp,
            )
        };

        // The current segment's end: the block end, or the next
        // long-distance candidate's split (retargeted per segment below).
        // Declared before the scan macro: macro-internal identifiers
        // resolve against the definition site's locals.
        let mut end;
        // The body exists in two phases (the fast loop's pattern): the
        // seeded phase carries the job-start state (`seed_offset`/
        // `seed_hits`/`seed_budget`, `rep_pending`), which only ever winds
        // down; once it converges the steady phase runs a body with all of
        // it folded out. One loop kept those four values live across every
        // iteration — pure dead weight over bulk-ST and post-convergence
        // scanning — and the register pressure they added spilled the chain
        // walk's own loop values (win_base/pos_abs/reach/depth/mask
        // reloaded from the stack on every walk step). `$gated` is a
        // literal, so the phase-only paths constant-fold away in the steady
        // instantiation. `$ldm` likewise: the gap bounds only exist in the
        // segmenting instantiation.
        macro_rules! scan_chain {
            ($restart:lifetime, $gated:literal, $ldm:expr) => {
            // Dictionary rows take libzstd's catch-up fill
            // (`ZSTD_row_update_internal` / `ZSTD_insertAndFindFirstIndex`):
            // every position stepped over since the last insert — the
            // literal-run ramp steps, the lazy walk's probes — enters the
            // tables before this probe searches, so a later duplicate of
            // any skipped byte finds its twin (match interiors are
            // `emit_chain`'s own covered fill). The no-dict rows keep the
            // tuned sparse grid (their output is byte-load-bearing).
            // `insert_max >= win_base` and the fill cursor tracks positions
            // at/after the window floor, so neither subtraction can wrap.
            if dict_row && pos > next_ins {
                let cap = (pos.min(insert_max) - win_base) as usize;
                let mut ci = (next_ins - win_base) as usize;
                while ci < cap {
                    insert_linked_at(
                        win,
                        heads,
                        links,
                        WinPos::new(win_base, win_base + ci as u64),
                        hash_log,
                        width,
                        origin,
                    );
                    ci += 1;
                }
            }
            let idx = (pos - win_base) as usize;
            // Hash and head read once per position: the search, and the
            // insert below (whose chain link wants the same previous head),
            // share them — nothing writes the table in between.
            let h = hash_at_width_log::<HASH_LOG>(win, idx, hash_log, width);
            let entry = heads.get(h);
            // Cross-position pipelining of the hash+head read (the dfast
            // ip0/ip1 pattern): the lazy walk below usually searches pos+1
            // first, and that head read is an L3-class random load that
            // would otherwise serialize in front of the walk. Issued here
            // it completes under the incumbent walk's shadow — issue
            // placement is load-bearing: after the walk's loop the loads
            // only decode behind its poorly-predicted exit branch and the
            // shadow evaporates (measured: dll +4.5% pre-walk vs +0.5%
            // post-walk). When the depth-0 rep probe advances pos the walk
            // starts at pos+2 instead and computes fresh (the None arm).
            // Skipped on the segment tail (hashing idx+1 needs HASH_READ+1
            // bytes ahead).
            let mut pre1 = (0usize, 0u32);
            let piped = end - pos > hash_read;
            if piped {
                pre1.0 = hash_at_width_log::<HASH_LOG>(win, idx + 1, hash_log, width);
                pre1.1 = heads.get(pre1.0);
            }
            let (mut best_len, mut best_cand) =
                search(win, WinPos::new(win_base, pos), entry, end);
            // Gap bound (C's per-gap compressor call counts to the gap
            // end): a chain candidate's forward run stops at the split —
            // the wholesale emission owns the bytes from there.
            if $ldm {
                best_len = best_len.min((end - pos) as usize);
            }

            // Repcode probe first when armed: with literals pending it runs
            // at the current position, otherwise one byte ahead so that
            // byte becomes the pending literal and of_value 1 stays
            // encodable (mirrors the fast loop). The offset encodes nearly
            // free, so bias it past the chain match.
            let mut rep_hit = false;
            if !$gated || rep_pending == 0 {
                let probe = if pos == anchor {
                    pos + 1
                } else {
                    pos
                };
                if let Some(cand_abs) = probe.checked_sub(rep[0] as u64)
                    && cand_abs >= win_base
                {
                    let pidx = (probe - win_base) as usize;
                    let cand = (cand_abs - win_base) as usize;
                    if read4(win, cand) == read4(win, pidx) {
                        let mut ml = extend_match(win, pidx, cand);
                        if $ldm {
                            ml = ml.min((end - probe) as usize);
                        }
                        if ml >= MIN_MATCH
                            && ml + 3 > best_len
                            && !ramp.blocks(probe, cand_abs)
                        {
                            best_len = ml;
                            best_cand = cand;
                            rep_hit = true;
                            pos = probe;
                        }
                    }
                }
            }

            // Seed-offset probe (job starts only): the prefill-detected
            // long-repeat offset as a direct candidate, before the chain's
            // candidates — clumped data buries the period twin too deep in
            // the chain for the depth-limited walk to reach (see
            // `seed_offset`). Mirrors the fast loop's twin block; the pays
            // gate below keeps a far seed honest.
            let mut seed_hit = false;
            if $gated && seed_offset != 0 {
                // Wraps huge when the seed offset reaches past pos or below
                // the window floor; the `ci < idx` compare rejects both.
                let ci = (pos - seed_offset as u64 - win_base) as usize;
                // The rep probe may have advanced `pos` one byte past this
                // iteration's `idx`; a seed offset of exactly one then
                // resolves the candidate to `idx` itself — a self-compare
                // whose zero offset the store gate below prices
                // (ilog2(0)). The seed's twin must be strictly older than
                // the probed position.
                if ci < idx && read4(win, ci) == read4(win, idx) {
                    let mut ml = extend_match(win, idx, ci);
                    // Bound against `pos`, not `idx`: the rep probe may
                    // have advanced pos one byte past this iteration's
                    // idx, and the emission start is `pos` — the match
                    // end must stay inside the segment.
                    if $ldm {
                        ml = ml.min((end - pos) as usize);
                    }
                    if ml >= 6 && ml + 3 > best_len && !ramp.blocks(pos, win_base + ci as u64) {
                        best_len = ml;
                        best_cand = ci;
                        rep_hit = false;
                        seed_hit = true;
                    }
                }
                if !seed_hit {
                    seed_budget -= 1;
                    if seed_budget == 0 {
                        seed_offset = 0;
                    }
                }
            }

            // Insert this position behind the probe (newest-wins), linking
            // the chain to the previous head. The chain slot key is the
            // absolute position — what the walk resolves candidates with.
            // The head value is the one read before the search (kept out of
            // the linked-insert's re-read): nothing has written the table
            // since. The greedy dictionary row keys the insert to the
            // SEARCHED position: a rep hit advanced `pos` one byte past
            // `idx` while the hash `h` and head `entry` belong to `idx` —
            // inserting the advanced position plants a phantom bucket entry
            // and the searched position never enters the tables. The
            // advanced position rides the emission's covered fill instead,
            // so `next_ins` claims only through the searched position.
            let insert_pos = if greedy_once { win_base + idx as u64 } else { pos };
            links.put_abs(insert_pos, entry);
            heads.put(h, pack_head(insert_pos, origin));
            next_ins = insert_pos + 1;

            // Resolve the pipelined head for the lazy walk below: the
            // insert above wrote table[h], so a pre-read of that very slot
            // must observe the new head (a fresh read at search time
            // would). The rep probe advancing pos leaves `pipe` empty —
            // its first search sits at pos+2 and computes fresh.
            let mut pipe: Option<u32> = None;
            if piped && (pos - win_base) as usize == idx {
                let (ph, mut pe) = pre1;
                if ph == h {
                    pe = pack_head(pos, origin);
                }
                pipe = Some(pe);
            }

            // Repcode matches stay legal from MIN_MATCH up regardless of the
            // row's min_match (libzstd's rep probe also checks 4 bytes).
            // The offset-pays gate is a no-dict speed calibration; a
            // dictionary frame bypasses it (libzstd has no such gate, and
            // the far-dict matches it rejects are the dict parse's
            // payload).
            if (best_len < min_match && !(rep_hit && best_len >= MIN_MATCH))
                || (!dict_row
                    && !pays_for_offset_lit(win, idx, best_len, best_cand, rep_hit, lit_lens))
            {
                // Grow the probe step on long literal runs (same policy as
                // the fast loop) so incompressible data does not pay a full
                // chain walk per byte. Faster-growing than libzstd's
                // anchor-distance grid: our per-probe chain walk is dearer,
                // and skipping over sparse-match gaps is what keeps the
                // Balanced levels fast on them. A step may overshoot the
                // segment end; the loop bound ends the gap there and the
                // overshoot bytes stay pending literals.
                miss_count += 1;
                // Dictionary frames take libzstd's anchor-distance grid
                // exactly (step 1 for the first 256 literal bytes): the
                // ramp's skipped positions are the small-dict parse's
                // missed ml-4 twins (the literal-volume residue in the -5
                // seqstats decomposition), and dict frames are not a hot
                // path. `dict_row` is constant per frame, so the no-dict
                // bodies keep the ramp alone.
                let step = if dict_row {
                    1 + ((pos - anchor) >> 8)
                } else {
                    1 + (miss_count >> 2).min(255) as u64
                };
                pos += step;
                continue $restart;
            }
            miss_count = 0;

            // Lazy evaluation, ported to libzstd lazy's alternating gain
            // walk: each next position competes on offset-aware gain — a
            // match's distance is priced at its highbit (~4 bits per length
            // byte), so a much nearer match of near-equal length displaces a
            // long-range one (the selection error that cost text ~2% ratio:
            // pure-length comparison kept far chain candidates). A repcode
            // probe rides along (rep offsets price ~free). The walk advances
            // while some probe improves; a position that fails the depth-1
            // margins gets one second-chance probe at depth-2 margins before
            // giving up — exactly libzstd's ZSTD_lazy/ZSTD_lazy2 split.
            // Long-enough matches skip straight to emission.
            let mut best_pos = pos;
            let mut best_price = if rep_hit {
                0
            } else {
                price_of((best_pos - win_base) as usize, best_cand)
            };
            // Greedy rows (lazy_depth 0) emit the first acceptable match
            // without probing further positions (libzstd's ZSTD_greedy).
            if lazy_depth > 0 && best_len < 64 {
                // The incumbent's displaced-literal value (see lit_value);
                // recomputed whenever the incumbent changes so both sides
                // of the walk's gain comparisons price in fed-back literal
                // code lengths instead of the flat 4 bits/byte.
                let mut best_v = lit_value(win, (best_pos - win_base) as usize, best_len, lit_lens);
                'lazy: loop {
                    for (attempt, &(rep_mul, rep_m, search_m)) in
                        [(3i32, 1i32, 4i32), (4, 1, 7)].iter().enumerate()
                    {
                        if attempt > 0 && lazy_depth < 2 {
                            // Second-chance margins are the depth-2 strategy.
                            break;
                        }
                        let p2 = pos + 1;
                        if end.saturating_sub(p2) < hash_read {
                            break 'lazy;
                        }
                        pos = p2;
                        let idx2 = (p2 - win_base) as usize;
                        // Pipelined hash+head for this position, issued one
                        // search back under that walk's shadow (fresh for
                        // the first step, the refresh below for the rest):
                        // no table writes happen inside the lazy walk, and
                        // every path to the next search steps exactly one
                        // position. None only before the first search and
                        // at the segment tail.
                        let entry2 = match pipe.take() {
                            Some(pre) => pre,
                            None => {
                                let hf = hash_at_width_log::<HASH_LOG>(win, idx2, hash_log, width);
                                heads.get(hf)
                            }
                        };
                        // Refresh the pipeline for the next search (this
                        // position +1); the guard equals the next attempt's
                        // own break condition, so a skipped refresh is
                        // never consumed.
                        if end.saturating_sub(p2 + 1) >= hash_read {
                            let hn =
                                hash_at_width_log::<HASH_LOG>(win, idx2 + 1, hash_log, width);
                            pipe = Some(heads.get(hn));
                        }
                        // Repcode probe at the stepped position; literals are
                        // pending by construction (the walk advanced past the
                        // anchor), so of_value 1 stays encodable. Skipped when
                        // the incumbent is itself a rep: rep-vs-rep only
                        // accepts a strictly longer ride, which the depth-0
                        // probe and rep1_chain already cover, and on
                        // rep-dense shapes the extra read4+extend per step
                        // visibly taxed scan speed.
                        if (!$gated || rep_pending == 0)
                            && !rep_hit
                            && let Some(cand_abs) = p2.checked_sub(rep[0] as u64)
                            && cand_abs >= win_base
                            && !ramp.blocks(p2, cand_abs)
                        {
                            let ci = (cand_abs - win_base) as usize;
                            if read4(win, ci) == read4(win, idx2) {
                                let mut ml = extend_match(win, idx2, ci);
                                if $ldm {
                                    ml = ml.min((end - p2) as usize);
                                }
                                if ml >= MIN_MATCH {
                                    // Same gain-cap cheap reject as the
                                    // chain probe: lit_value tops out at 6
                                    // bits per byte (the clamp).
                                    if 6 * ml as i32 * rep_mul / 4
                                        > best_v * rep_mul / 4 - best_price + rep_m
                                    {
                                        let v = lit_value(win, idx2, ml, lit_lens);
                                        // rep_mul keeps libzstd's rep discount
                                        // (3/4 of the byte value at depth 1);
                                        // at the default lens v = ml*4 and this
                                        // is the flat ml*rep_mul comparison.
                                        if v * rep_mul / 4
                                            > best_v * rep_mul / 4 - best_price + rep_m
                                        {
                                            best_len = ml;
                                            best_cand = ci;
                                            best_pos = p2;
                                            best_price = 0;
                                            best_v = v;
                                            rep_hit = true;
                                            seed_hit = false;
                                            continue 'lazy;
                                        }
                                    }
                                }
                            }
                        }
                        // Chain search at the stepped position, on the
                        // pipelined hash+head read above.
                        let (len2, cand2) = search(win, WinPos::new(win_base, p2), entry2, end);
                        let mut len2 = len2;
                        if $ldm {
                            len2 = len2.min((end - p2) as usize);
                        }
                        let price2 = if len2 >= min_match {
                            price_of((p2 - win_base) as usize, cand2)
                        } else {
                            0
                        };
                        if len2 >= min_match {
                            // Cheap reject: lit_value tops out at 6 bits per
                            // byte (the clamp), so a candidate whose gain
                            // cap cannot beat the incumbent skips the four
                            // gathers entirely.
                            if 6 * len2 as i32 - price2 > best_v - best_price + search_m {
                                let v2 = lit_value(win, idx2, len2, lit_lens);
                                if v2 - price2 > best_v - best_price + search_m {
                                    best_len = len2;
                                    best_cand = cand2;
                                    best_pos = p2;
                                    best_price = price2;
                                    best_v = v2;
                                    rep_hit = false;
                                    seed_hit = false;
                                    continue 'lazy;
                                }
                            }
                        }
                    }
                    break;
                }
            }
            let mut start = (best_pos - win_base) as usize;

            // Backward extension into the pending literals; the offset
            // (start - cand) stays constant. A repcode emission must keep
            // one literal pending: of_value 1 with a zero literal length
            // resolves to a repcode *swap* on the decoder side, not rep0.
            let anchor_idx = (anchor - win_base) as usize;
            let floor = if rep_hit {
                anchor_idx + 1
            } else {
                anchor_idx
            };
            let cfl = ramp.ext_floor(best_cand, win_base);
            let mut cand = best_cand;
            let mut ml = best_len;
            while start > floor && cand > cfl && win[cand - 1] == win[start - 1] {
                cand -= 1;
                start -= 1;
                ml += 1;
            }
            let of_value = if rep_hit {
                1
            } else {
                (start - cand + 3) as u32
            };
            anchor = emit.emit_chain(
                win,
                links,
                hash_log,
                anchor,
                start,
                ml,
                of_value,
                &mut rep,
                next_ins,
            );
            if $gated && rep_pending != 0 && of_value > 3 {
                rep_pending -= 1;
            }
            if seed_hit {
                seed_hits += 1;
                if seed_hits >= SEED_MATCHES {
                    seed_offset = 0;
                }
            }
            if $gated && rep_pending != 0 {
                pos = anchor;
            } else {
                pos = emit.rep1_chain::<true, false, RUNTIME_LOG>(
                    win,
                    Some(links),
                    anchor,
                    end,
                    &mut rep,
                    ramp,
                    0,
                );
            }
            anchor = pos;
            // The emission's covered fill indexed the sequence interior;
            // the catch-up continues from the new frontier.
            next_ins = next_ins.max(pos);
            };
        }
        // One segment per long-distance candidate (plus the final one to
        // the block end): the gap scans run the stock two-phase loop with
        // every bound retargeted at the segment end (`end`), then the
        // candidate emits wholesale at its split. Both bars hold `pos`
        // inside `[win_base, end - HASH_READ]` for the whole body, so every
        // naked `end - pos` / `pos - win_base` / `anchor - win_base`
        // derivation below is wrap-free by the bar (pos only grows, from
        // `self.pos >= win_base`).
        'segments: loop {
            let seq = if let Some(s) = ldm_seqs.get(ldm_i) {
                end = s.split;
                Some(*s)
            } else {
                end = block_end;
                None
            };
            // Seeded phase: job starts only (bulk-ST skips it entirely); each
            // emit re-checks convergence at the head, and the values only
            // ever wind down. The phase spans segments like blocks — the
            // seeded state is the scan's, not a segment's.
            'seeded: while (rep_pending != 0 || seed_offset != 0)
                && end.saturating_sub(pos) >= hash_read
            {
                scan_chain!('seeded, true, LDM);
            }
            'restart: while end.saturating_sub(pos) >= hash_read {
                scan_chain!('restart, false, LDM);
            }
            let Some(seq) = seq else {
                // Last segment: the stock literals-only tail rule.
                if !emit.seqs.is_empty() && anchor < end {
                    let tail = (anchor - win_base) as usize..(end - win_base) as usize;
                    #[cfg(feature = "scan_census")]
                    census::add(census::Ev::LitStageBytes, tail.len() as u64);
                    emit.literals.extend_from_slice(&win[tail]);
                }
                break 'segments;
            };
            ldm_i += 1;
            debug_assert_eq!(seq.split, end);
            // The 4-byte guard only defends a stale candidate (generate
            // verified the whole span at fill time); the ramp check keeps
            // the depth guarantee — a candidate whose source sits in the
            // band below the job start cannot emit wholesale. Either
            // failure drops the candidate and re-opens the split as gap
            // bytes of the next segment, the pending literals still
            // attached.
            let cand_abs = end.checked_sub(seq.offset.get() as u64);
            let valid = match cand_abs {
                Some(c) if c >= win_base && seq.len as usize >= MIN_MATCH => {
                    read4(win, (c - win_base) as usize) == read4(win, (end - win_base) as usize)
                        && !ramp.blocks(end, c)
                },
                _ => false,
            };
            if !valid {
                pos = end;
                continue 'segments;
            }
            // The wholesale emission: the gap's pending literals become the
            // candidate's own literal run, the match carries generate's
            // measured span, and the offset enters the repcode history like
            // any literal-offset sequence. The split lands where the gear
            // hash triggered, mid-match for misaligned twins — the
            // emission backward-extends into the pending gap literals like
            // every other chain emission (the offset stays constant).
            let mut start = (end - win_base) as usize;
            let mut cand = (cand_abs.unwrap() - win_base) as usize;
            let mut ml = seq.len as usize;
            let floor = (anchor - win_base) as usize;
            let cfl = ramp.ext_floor(cand, win_base);
            while start > floor && cand > cfl && win[cand - 1] == win[start - 1] {
                cand -= 1;
                start -= 1;
                ml += 1;
            }
            let (_, match_end) = push_seq_packed(
                win,
                win_base,
                anchor,
                start,
                ml,
                seq.offset.get() + 3,
                &mut rep,
                emit.literals,
                emit.seqs,
            );
            ldm_won = true;
            // A wholesale emission is a literal-offset sequence: the
            // job-start rep gate counts it.
            rep_pending = rep_pending.saturating_sub(1);
            let next = win_base + match_end as u64;
            // libzstd's ZSTD_ldm_limitTableUpdate seam: the chain table
            // catches up at most 512 bytes behind the emission, and never
            // behind the split — the interior's head stays unindexed.
            // Bulk-filling it instead feeds resume-point searches
            // twin-period candidates whose equal runs scan to the block
            // cap (the btlazy row measured the uncapped form at 238x block
            // time), and the interior is already far-matchable history
            // through the LDM table itself. Deviations from C's exact
            // `curr > nextToUpdate + 1024` guard, both measured: the fill
            // starts at the split (the gap's ramp grid stays sparse), and
            // short interiors catch up too (dll32 -853 B, dll100 -44 KB
            // against the 1024-bar form — the mid-size population's
            // 64-300 B twins need their tails indexed for later
            // in-reach chain matches).
            {
                let to = next.min(insert_max);
                // NOTE: `next - 512` wraps on a sub-512-byte emission (a
                // tiny unpledged stream's first LDM candidate), and the
                // wrapped `p` skips the catch-up fill entirely —
                // byte-load-bearing residue, do not "fix" it to saturate
                // without a dump-diff gate.
                let mut p = (next - 512).max(end).max(win_base);
                while p < to {
                    insert_linked_at(
                        win,
                        emit.table,
                        links,
                        WinPos::new(win_base, p),
                        hash_log,
                        width,
                        origin,
                    );
                    p += 1;
                }
            }
            next_ins = next_ins.max(next);
            // Offset-2 chain after the emission (the row's convention: every
            // literal-offset emission rides rep1 while it pays), bounded at
            // the next candidate's split; a chain that covers a split drops
            // that candidate (the coverage rule — its span is emitted
            // content).
            let bound = ldm_seqs.get(ldm_i).map_or(block_end, |s| s.split);
            let mut cursor = next;
            if rep_pending == 0 {
                cursor = emit.rep1_chain::<true, false, RUNTIME_LOG>(
                    win,
                    Some(links),
                    next,
                    bound,
                    &mut rep,
                    ramp,
                    0,
                );
            }
            next_ins = next_ins.max(cursor);
            while ldm_i < ldm_seqs.len() && ldm_seqs[ldm_i].split < cursor {
                ldm_i += 1;
            }
            // Fresh segment, fresh literal-run ramp (the emission reset the
            // miss streak's meaning across the skipped interior).
            miss_count = 0;
            if cursor >= block_end {
                break 'segments;
            }
            pos = cursor;
            anchor = cursor;
        }
        if LDM {
            self.ldm_note_block(ldm_won);
        }
        self.pos = block_end;
        self.anchor = block_end;
        self.miss_count = miss_count;
        self.rep = rep;
        self.rep_pending = rep_pending;
        self.seed_offset = seed_offset;
        self.seed_hits = seed_hits;
        self.seed_budget = seed_budget;
        self.chain_filled = next_ins;
    }
}

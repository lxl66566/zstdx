//! The bridge into the btlazy2 parser (rows 13-15) — a method of [`super::MatchGeneratorDriver`],
//! split out of the driver file for size. Field and helper access resolves
//! through the parent module.

use super::*;

impl MatchGeneratorDriver {
    /// The btlazy tree hash width for the current block: a declared
    /// <= 128 KiB wide-alphabet frame (text class) hashes the tree on 4
    /// bytes like the rows it mirrors, while structured frames keep the
    /// knob's 5 (their 4-byte candidates are net-negative: json 4 KiB
    /// +8 B, skewed 16 KiB +255 B under 4). The DECLARED shape gates
    /// it — the live window slice's length is capped near one block
    /// and fired on every block of large text frames when used here
    /// (32 MiB text +30% at the Best tier before the gate moved).
    fn btlazy_tree_mls(&mut self, knobs: &OptKnobs) -> usize {
        if self.params.small_src && self.win_small_wide() {
            4
        } else {
            knobs.mls as usize
        }
    }

    /// Install the dictionary-prefix tree fill for a small-src BtLazy
    /// dictionary frame, or clear `dubt_stale` through the stock path when
    /// the state is not an eligible seeded dictionary state. The seeding
    /// skips the tree capture for these shapes (the width is screened over
    /// dictionary plus block), so the first frame fills the
    /// `[0, dict_keep - HASH_READ)` prefix once per width and caches it;
    /// later frames with the same width copy the cached tables instead of
    /// re-indexing the dictionary. The prefix fill is the same ascending
    /// `fill_dict_range` the opt rows' eager fill uses, which is
    /// byte-neutral against the parse's own lazy fill (see
    /// `seed_fill_dictionary_tree`'s argument). Leaves `dubt_stale` set
    /// when the state is not eligible, so the caller runs the stock clear.
    #[cfg(feature = "std")]
    pub(super) fn adopt_dict_btlazy_fill(&mut self, knobs: OptKnobs) {
        if !self.dict_btlazy_allowed
            || self.win_base != 0
            || self.next_update != 0
            || self.dict_keep == u64::MAX
        {
            return;
        }
        let keep = self.dict_keep as usize;
        let win_len = window_slice(&self.win, self.ext.as_ref()).len();
        if keep > win_len {
            return;
        }
        let mls = self.btlazy_tree_mls(&knobs);
        let target = keep.saturating_sub(HASH_READ);
        let (table_len, bt_len) = (self.dubt_table.len(), self.dubt_bt.len());
        let cached = self
            .dict_btlazy_fill
            .as_ref()
            .is_some_and(|v| v.covers(mls, target, table_len, bt_len));
        if cached {
            let fill = self.dict_btlazy_fill.as_ref().unwrap();
            self.dubt_table.copy_from_slice(&fill.table);
            self.dubt_bt.copy_from_slice(&fill.bt);
        } else {
            self.dubt_table.fill(0);
            self.dubt_bt.fill(0);
            let win = window_slice(&self.win, self.ext.as_ref());
            // The prefix fill hashes dictionary bytes only: the last filled
            // position reads at most `mls - 1` bytes past itself, below
            // `keep` for every target at or under `keep - HASH_READ`.
            crate::encoding::dubt::fill_dict_range(
                mls,
                &win[..keep],
                &mut self.dubt_table,
                &mut self.dubt_bt,
                target,
            );
            self.dict_btlazy_fill = Some(BtlazyDictFill {
                mls,
                target,
                table: self.dubt_table.to_vec(),
                bt: self.dubt_bt.to_vec(),
            });
        }
        self.next_update = target as u64;
        self.dubt_stale = false;
    }

    /// Bridge into the btlazy2 parser (rows 13-15): the same tables and
    /// cursors as the opt bridge, no price state. The search domain is the
    /// `chain_reach` override (the stock row window; the frame window may
    /// sit wider for LDM's far classes).
    pub(super) fn start_matching_btlazy(
        &mut self,
        knobs: OptKnobs,
        literals: &mut Vec<u8>,
        seqs: &mut Vec<SeqWord>,
        step: LazyStep,
    ) -> bool {
        let tree_mls = self.btlazy_tree_mls(&knobs);
        let win = window_slice(&self.win, self.ext.as_ref());
        let mut rep = self.rep;
        let mut rep_pending = self.rep_pending;
        let max_window = self.params.chain_reach.unwrap_or(self.params.window) as u64;
        let ldm_seqs: &[LdmSeq] = &self.ldm_seqs[..];
        let Some(scratch) = self.lazy_scratch.as_mut() else {
            unreachable!("btlazy scratch allocated by apply_level")
        };
        let lit_lens = self.lit_lens;
        // Compare-form verdict (see `LongCompare`): jobs start long,
        // frame rows arm it by the parse feedback below.
        let long_compare = matches!(self.long_compare, LongCompare::Long);
        let full_reps = matches!(self.rep_probes, RepProbes::Full);
        let seq_mark = seqs.len();
        // Disjoint field borrows: the window (win/ext) against the tables.
        let ldm_won = crate::encoding::btlazy::run_block_lazy(
            &knobs,
            tree_mls,
            step,
            long_compare,
            full_reps,
            win,
            self.win_base,
            self.block_start,
            self.block_end,
            max_window,
            ldm_seqs,
            &mut self.dubt_table,
            &mut self.dubt_bt,
            &mut self.next_update,
            scratch,
            &lit_lens,
            &mut rep,
            &mut rep_pending,
            literals,
            seqs,
        );
        self.pos = self.block_end;
        self.anchor = self.block_end;
        self.rep = rep;
        self.rep_pending = rep_pending;
        // Repcode-probe verdict (see `btlazy::RepProbes`): the repcode
        // share of the block's emitted sequences is the direct price of
        // the probe set, and the `Rep0` form keeps emitting rep0
        // sequences, so a frame whose rep field comes alive re-arms one
        // block later. Wire off-codes 0 and 1 are the three repcodes.
        let all_seqs = (seqs.len() - seq_mark) as u64;
        if all_seqs >= REP_PROBE_MIN {
            let rep_seqs = seqs[seq_mark..]
                .iter()
                .filter(|s| (s.codes >> 16) <= 1)
                .count() as u64;
            self.rep_probes = if rep_seqs * REP_PROBE_RATE < all_seqs {
                RepProbes::Rep0
            } else {
                RepProbes::Full
            };
        }
        // The arming evidence: one emitted match of LONG_COMPARE_ML bytes
        // or more means a compare verified that length, which is the SIMD
        // kernel's regime. The scan short-circuits early on such shapes.
        if !long_compare
            && seqs[seq_mark..].iter().any(|s| {
                decode_packed(s.codes, s.add).1 >= crate::encoding::btlazy::LONG_COMPARE_ML
            })
        {
            self.long_compare = LongCompare::Long;
        }
        ldm_won
    }
}

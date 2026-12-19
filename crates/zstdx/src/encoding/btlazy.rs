//! btlazy2 strategy: libzstd's `ZSTD_compressBlock_btlazy2` — the
//! lazy-generic selection loop at depth 2 over the DUBT match tree
//! (`dubt.rs`): positions fill at three stores each, and sorting is
//! amortized into the searches' batch sort, so the lazy scan's
//! stepped-over positions and match interiors pay nothing beyond the fill.
//!
//! The selection prices displaced literals at the code lengths fed back by
//! the block encoder (the chain tier's measured win); before the first
//! feedback this reduces bit-for-bit to libzstd's flat `ml*4` raw gain.
//! The pricing runs inside the finder's descent (see `dubt::Found`): the
//! driver only combines the two per-search argmaxes under libzstd's
//! margins, so no candidate list crosses the call.

use alloc::vec::Vec;

use super::{
    SeqWord,
    dubt::{DubtFinder, Found, Scored, lazy_price, scale_value},
    ldm::LdmSeq,
    match_generator::{HASH_READ, MIN_MATCH, pays_for_offset_lit, push_seq_packed},
    opt::{Match, OptKnobs, count_from, count_from_long, read4},
};

/// Displaced-literal value scale of one scan position: the sum of the
/// first four bytes' code lengths fed back by the block encoder, clamped
/// to 6 bits per byte — a local selection must not let cap-priced bytes
/// dominate its decisions. With the default flat lens this is 16,
/// libzstd's raw `ml*4` gain. The clamp is folded into a per-block table
/// so the gather itself is four loads and three adds.
#[inline(always)]
fn lit_scale(win: &[u8], idx: usize, lit_clamp: &[i32; 256]) -> i32 {
    lit_clamp[win[idx] as usize]
        + lit_clamp[win[idx + 1] as usize]
        + lit_clamp[win[idx + 2] as usize]
        + lit_clamp[win[idx + 3] as usize]
}

/// Forward-count a rep0 candidate at `p`: 4 verified bytes plus the
/// extension. `None` when the offset does not resolve or the bytes differ.
/// The caller guarantees 4 readable bytes at `p`.
#[inline]
fn rep_probe<const LONG: bool>(
    win: &[u8],
    win_base: u64,
    block_end_idx: usize,
    p: u64,
    offset: u32,
) -> Option<usize> {
    let cand_abs = p.checked_sub(offset as u64)?;
    if cand_abs < win_base {
        return None;
    }
    let pidx = (p - win_base) as usize;
    let cand = (cand_abs - win_base) as usize;
    if read4(win, cand) != read4(win, pidx) {
        return None;
    }
    let len = if LONG {
        count_from_long(win, pidx, cand, MIN_MATCH, block_end_idx)
    } else {
        count_from(win, pidx, cand, MIN_MATCH, block_end_idx)
    };
    Some(len)
}

/// Per-block scratch anchor for the pooled matcher state. The fused
/// selection needs no candidate buffer; the type stays as the bridge's
/// pooling seam (`match_generator` owns the `Option`).
pub(crate) struct LazyScratch;

impl LazyScratch {
    pub(crate) fn new() -> Self {
        Self
    }
}

/// The lazy scan's probe-step policy on the miss path. `Dense` is
/// libzstd's exact lazy-family step (`1 + run >> kSearchStrength(8)`: a
/// literal run under 256 bytes searches every position). `Ramp` is the
/// tier's steady miss ramp (`1 + miss >> 2`, the fast/chain policy),
/// which steps over positions a cold head can never recover — there is
/// no indexed history behind a frame start, so a skipped matchable
/// position stays a permanent literal (text.best's whole ratio deficit
/// vs zstd-13 sat inside such runs). json/skewed-class frames parse
/// better under the ramp (+590/+2,011 B measured at the dense step), so
/// the dense step is head-scoped and alphabet-gated by the driver (see
/// `MatchGeneratorDriver::bt_lazy_step`).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum LazyStep {
    Ramp,
    Dense,
}

/// The btlazy rows' repcode-probe set per search (see [`DubtFinder`]'s
/// `REPS`). The port inherited the optimal parser's candidate set — three
/// repcode probes per search — which is alive on json-class shapes (a
/// rep1/rep2 candidate wins at one in 26 searches on text, one in 13 on
/// json) and dead on narrow-alphabet shapes: skewed's 16 symbols keep the
/// repeated-offset history permanently pointing at non-matching bytes, so
/// 58M probes per 32 MiB produce 681 hits, each probe a candidate load
/// through the miss stream the tree walk waits on. `Full` is the stock
/// set; `Rep0` probes rep0 alone at ll0-0 searches (the one code that
/// lives on every shape, and the re-arm evidence) and nothing at ll0-1.
/// The driver holds the verdict and re-derives it per block from the
/// parse's own evidence (see [`REP_PROBE_MIN`], [`REP_PROBE_RATE`]).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum RepProbes {
    Full,
    Rep0,
}

/// Verdict floors: a block emitting at least this many sequences is big
/// enough to judge. Sparse blocks (text runs about a hundred sequences
/// per block) leave the verdict untouched, keeping `Full` by default.
pub(crate) const REP_PROBE_MIN: u64 = 256;

/// Verdict bar: repcode sequences below one sequence in this many is a
/// dead rep field. The emitted shares read 11 percent on json and 34 on
/// dll32 against 0.004 on skewed, so the bar sits a factor seven below
/// the nearest dense shape and a factor 350 above skewed.
pub(crate) const REP_PROBE_RATE: u64 = 64;

/// The btlazy rows' compare-form verdict (see [`DubtFinder`]'s `LONG`).
/// Job machinery is always [`LongCompare::Long`]; frame-continuous rows
/// arm it by parse feedback — a block that emits a match of
/// [`LONG_COMPARE_ML`] bytes or more verified a compare of that length,
/// which is the SIMD kernel's switch regime. Measured per shape at rows
/// 13-15: json and skewed never emit one over 32 MiB, with every compare
/// under 64 B where the long form's phase-cap arithmetic is a pure tax
/// (-5% json wall when forced on), while dll-class and tiled-text
/// content emits them from the first blocks and carries about 90% of
/// its compared bytes in that tail. Both forms are pure functions of
/// the window bytes, so the verdict never shapes output.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum LongCompare {
    /// No long match emitted yet: scalar compare form.
    Short,
    /// A long match was emitted: SIMD compare form from the next block.
    Long,
}

/// The emitted-match length that arms [`LongCompare::Long`], aligned
/// with `count_from_long`'s 64 B kernel switch point.
pub(crate) const LONG_COMPARE_ML: u32 = 64;

/// Emitted matches longer than this advance the fill cursor to the last
/// eight bytes of the match, skipping its interior fill. Long matches
/// dominate the fill on tiled and repeated content while their interior
/// positions rarely win as candidates; the threshold is priced in
/// `docs/src/dev/perf/matchers.md`.
const LONG_MATCH_FILL_SKIP: usize = 1024;

/// Compile-time profile ids for the stock Best rows (levels 13-15) across
/// the four tree-domain classes: each row's hash log and search log with the
/// class's ring log (`Far` 23, `Dense` 22, `DenseCompare` 21, `Near` 12).
mod bt_profile {
    pub(super) const RUNTIME: u32 = 0;
    pub(super) const R13_FAR: u32 = 1;
    pub(super) const R13_DENSE: u32 = 2;
    pub(super) const R13_DENSE_COMPARE: u32 = 3;
    pub(super) const R13_NEAR: u32 = 4;
    pub(super) const R14_FAR: u32 = 5;
    pub(super) const R14_DENSE: u32 = 6;
    pub(super) const R14_DENSE_COMPARE: u32 = 7;
    pub(super) const R14_NEAR: u32 = 8;
    pub(super) const R15_FAR: u32 = 9;
    pub(super) const R15_DENSE: u32 = 10;
    pub(super) const R15_DENSE_COMPARE: u32 = 11;
    pub(super) const R15_NEAR: u32 = 12;
}

/// One full block parsed with the btlazy2 strategy. Selection is libzstd's
/// lazy-generic loop at depth 2: each position's repcode and tree
/// candidates compete on value-minus-offset-price, a two-deep lazy walk
/// chases a better start under the alternating depth-1/depth-2 margins,
/// literal-offset matches extend backward into the pending literals, and
/// the offset-2 chain follows every emission.
///
/// Armed LDM turns the block into segments (libzstd's
/// `ZSTD_ldm_blockCompress` for the lazy family): each long-distance
/// candidate is emitted wholesale at its split and the lazy loop parses
/// only the literal gap ahead of it, bounded there exactly like libzstd's
/// per-gap compressor call. Price competition between the tree and far
/// candidates stays in the opt family's parser, which visits every
/// position anyway; here a searched far-resume point pays full equal-run
/// extensions against still-agreeing near twins (measured 2.1x block time
/// on dll-class content). `ldm_seqs` is empty when LDM is not armed,
/// leaving one segment — the stock parse. Returns whether any candidate
/// was emitted (the quiet latch's "won" signal).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_block_lazy(
    knobs: &OptKnobs,
    tree_mls: usize,
    step: LazyStep,
    long_compare: bool,
    full_reps: bool,
    win: &[u8],
    win_base: u64,
    block_start: u64,
    block_end: u64,
    max_window: u64,
    ldm_seqs: &[LdmSeq],
    table: &mut [u32],
    bt: &mut [u32],
    next_update: &mut u64,
    _scratch: &mut LazyScratch,
    lit_lens: &[u8; 256],
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    let block_end_idx = (block_end - win_base) as usize;
    let table_log = table.len().trailing_zeros();
    let bt_mask = bt.len() / 2 - 1;
    // The small-src swap row's compile-time profiles: the same folding as
    // the stock rows' profiles for the clamp geometry classes the swap row
    // takes on plain frames up to 64 KiB (zero base, no store gate, tree
    // hash width 4, ring equal to the window). Wider swap frames keep the
    // runtime profile.
    if win_base == 0
        && tree_mls == 4
        && knobs.mls == 5
        && knobs.min_match == 4
        && knobs.sufficient_len == 32
        && !knobs.pays_gate
        && bt.len() == 2usize << knobs.bt_log
        && max_window == 1u64 << knobs.bt_log
    {
        macro_rules! run_swap {
            ($h:literal, $b:literal, $s:literal, $l:literal, $r:literal) => {
                block_lazy_swap_profile::<$h, $b, $s, $l, $r>(
                    step,
                    win,
                    block_start,
                    block_end,
                    max_window,
                    ldm_seqs,
                    table,
                    bt,
                    next_update,
                    lit_lens,
                    rep,
                    rep_pending,
                    literals,
                    seqs,
                )
            };
        }
        macro_rules! go_swap {
            ($h:literal, $b:literal, $s:literal) => {
                match (long_compare, full_reps) {
                    (false, false) => return run_swap!($h, $b, $s, false, false),
                    (false, true) => return run_swap!($h, $b, $s, false, true),
                    (true, false) => return run_swap!($h, $b, $s, true, false),
                    (true, true) => return run_swap!($h, $b, $s, true, true),
                }
            };
        }
        match (table_log, knobs.bt_log, knobs.search_log) {
            (11, 10, 5) => go_swap!(11, 10, 5),
            (12, 11, 5) => go_swap!(12, 11, 5),
            (13, 12, 5) => go_swap!(13, 12, 5),
            (14, 13, 5) => go_swap!(14, 13, 5),
            (15, 14, 5) => go_swap!(15, 14, 5),
            (16, 15, 5) => go_swap!(16, 15, 5),
            (17, 16, 5) => go_swap!(17, 16, 5),
            _ => {},
        }
    }
    // The dictionary small-src swap row's compile-time profiles: the same
    // geometry folding as the plain swap row, at the narrow dictionary's
    // tree hash width 5, plus the frame-window-wider-than-ring case (a
    // dictionary frame's window clamps to its span while the ring stays at
    // the row's `bt_log`).
    if win_base == 0
        && tree_mls == 5
        && knobs.mls == 5
        && knobs.min_match == 4
        && knobs.sufficient_len == 32
        && !knobs.pays_gate
        && bt.len() == 2usize << knobs.bt_log
    {
        macro_rules! run_dict {
            ($h:literal, $b:literal, $s:literal, $w:literal, $l:literal, $r:literal) => {
                block_lazy_dict_profile::<$h, $b, $s, $w, $l, $r>(
                    step,
                    win,
                    block_start,
                    block_end,
                    max_window,
                    ldm_seqs,
                    table,
                    bt,
                    next_update,
                    lit_lens,
                    rep,
                    rep_pending,
                    literals,
                    seqs,
                )
            };
        }
        macro_rules! go_dict {
            ($h:literal, $b:literal, $s:literal, $w:literal) => {{
                // Dictionary twins produce long compares, and both compare
                // forms return the same lengths, so the profile takes the
                // long form whatever the frame's verdict holds.
                match full_reps {
                    false => return run_dict!($h, $b, $s, $w, true, false),
                    true => return run_dict!($h, $b, $s, $w, true, true),
                }
            }};
        }
        if max_window == 1u64 << knobs.bt_log {
            match (table_log, knobs.bt_log, knobs.search_log) {
                (11, 10, 5) => go_dict!(11, 10, 5, 10),
                (12, 11, 5) => go_dict!(12, 11, 5, 11),
                (13, 12, 5) => go_dict!(13, 12, 5, 12),
                (14, 13, 5) => go_dict!(14, 13, 5, 13),
                (15, 14, 5) => go_dict!(15, 14, 5, 14),
                (16, 15, 5) => go_dict!(16, 15, 5, 15),
                (17, 16, 5) => go_dict!(17, 16, 5, 16),
                _ => {},
            }
        } else if max_window == 1u64 << 17
            && (table_log, knobs.bt_log, knobs.search_log) == (17, 16, 5)
        {
            go_dict!(17, 16, 5, 17);
        }
    }
    // The stock Best rows' compile-time profiles: the row's hash log, ring,
    // search budget, knobs and zero window base are all const, so the fill's
    // hash shift and ring mask and the descent's reach, prune, store gate and
    // base arithmetic fold to literals. Non-zero bases (sliding windows and
    // MT jobs), clamped windows, the unprofiled swap and dictionary
    // geometries and the row-9 head keep the runtime profile below.
    let profile = if win_base == 0
        && tree_mls == 5
        && knobs.mls == 5
        && knobs.min_match == 4
        && knobs.sufficient_len == 32
        && knobs.pays_gate
        && bt.len() == 2usize << knobs.bt_log
        && max_window == 1u64 << knobs.bt_log
    {
        match (table_log, knobs.bt_log, knobs.search_log) {
            (22, 23, 4) => bt_profile::R13_FAR,
            (22, 22, 4) => bt_profile::R13_DENSE,
            (22, 21, 4) => bt_profile::R13_DENSE_COMPARE,
            (22, 12, 4) => bt_profile::R13_NEAR,
            (23, 23, 5) => bt_profile::R14_FAR,
            (23, 22, 5) => bt_profile::R14_DENSE,
            (23, 21, 5) => bt_profile::R14_DENSE_COMPARE,
            (23, 12, 5) => bt_profile::R14_NEAR,
            (23, 23, 6) => bt_profile::R15_FAR,
            (23, 22, 6) => bt_profile::R15_DENSE,
            (23, 21, 6) => bt_profile::R15_DENSE_COMPARE,
            (23, 12, 6) => bt_profile::R15_NEAR,
            _ => bt_profile::RUNTIME,
        }
    } else {
        bt_profile::RUNTIME
    };
    macro_rules! run_profile {
        ($h:literal, $b:literal, $s:literal, $l:literal, $r:literal) => {
            block_lazy_profile::<$h, $b, $s, $l, $r>(
                step,
                win,
                win_base,
                block_start,
                block_end,
                max_window,
                ldm_seqs,
                table,
                bt,
                next_update,
                lit_lens,
                rep,
                rep_pending,
                literals,
                seqs,
            )
        };
    }
    macro_rules! go_profile {
        ($h:literal, $b:literal, $s:literal) => {
            match (long_compare, full_reps) {
                (false, false) => return run_profile!($h, $b, $s, false, false),
                (false, true) => return run_profile!($h, $b, $s, false, true),
                (true, false) => return run_profile!($h, $b, $s, true, false),
                (true, true) => return run_profile!($h, $b, $s, true, true),
            }
        };
    }
    match profile {
        bt_profile::R13_FAR => go_profile!(22, 23, 4),
        bt_profile::R13_DENSE => go_profile!(22, 22, 4),
        bt_profile::R13_DENSE_COMPARE => go_profile!(22, 21, 4),
        bt_profile::R13_NEAR => go_profile!(22, 12, 4),
        bt_profile::R14_FAR => go_profile!(23, 23, 5),
        bt_profile::R14_DENSE => go_profile!(23, 22, 5),
        bt_profile::R14_DENSE_COMPARE => go_profile!(23, 21, 5),
        bt_profile::R14_NEAR => go_profile!(23, 12, 5),
        bt_profile::R15_FAR => go_profile!(23, 23, 6),
        bt_profile::R15_DENSE => go_profile!(23, 22, 6),
        bt_profile::R15_DENSE_COMPARE => go_profile!(23, 21, 6),
        bt_profile::R15_NEAR => go_profile!(23, 12, 6),
        _ => {},
    }
    macro_rules! go {
        ($m:literal, $l:literal, $r:literal) => {{
            let mut finder: DubtFinder<'_, '_, $m, $l, $r, 0, 0, 0, false, false> = DubtFinder {
                win,
                win_base,
                block_end_idx,
                max_window,
                table,
                bt,
                next_update,
                table_log,
                bt_mask,
                nb_compares: 1usize << knobs.search_log,
                min_match: knobs.min_match as usize,
                sufficient_len: knobs.sufficient_len as usize,
            };
            block_lazy_segments::<$m, $l, $r, 0, 0, 0, false, false, 0>(
                knobs.pays_gate,
                step,
                &mut finder,
                lit_lens,
                ldm_seqs,
                block_start,
                block_end,
                win,
                win_base,
                rep,
                rep_pending,
                literals,
                seqs,
            )
        }};
    }
    // Tree hash width: the caller's policy (the small-frame screen lives
    // in the bridge, which knows the declared input shape; the knob's
    // default is the row's searchLength). The const parameter monomorphizes
    // the block loop per width — the hash selection and its constants fold,
    // the constprop libzstd gets from its `ZSTD_BtFindBestMatch_noDict_5`
    // template instantiations. `long_compare` monomorphizes the compare
    // form (see [`DubtFinder`]'s `LONG`).
    match (tree_mls, long_compare, full_reps) {
        (3, false, false) => go!(3, false, false),
        (3, false, true) => go!(3, false, true),
        (3, true, false) => go!(3, true, false),
        (3, true, true) => go!(3, true, true),
        (4, false, false) => go!(4, false, false),
        (4, false, true) => go!(4, false, true),
        (4, true, false) => go!(4, true, false),
        (4, true, true) => go!(4, true, true),
        (_, false, false) => go!(5, false, false),
        (_, false, true) => go!(5, false, true),
        (_, true, false) => go!(5, true, false),
        (_, true, true) => go!(5, true, true),
    }
}

/// One stock Best-row profile instantiation, as its own outlined function
/// so each profile's register allocation is independent of the runtime
/// dispatch's live set.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn block_lazy_profile<
    const HASH_LOG: u32,
    const BT_LOG: u32,
    const SEARCH_LOG: u32,
    const LONG: bool,
    const REPS: bool,
>(
    step: LazyStep,
    win: &[u8],
    win_base: u64,
    block_start: u64,
    block_end: u64,
    max_window: u64,
    ldm_seqs: &[LdmSeq],
    table: &mut [u32],
    bt: &mut [u32],
    next_update: &mut u64,
    lit_lens: &[u8; 256],
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    let block_end_idx = (block_end - win_base) as usize;
    let mut finder: DubtFinder<'_, '_, 5, LONG, REPS, HASH_LOG, BT_LOG, SEARCH_LOG, true, true> =
        DubtFinder {
            win,
            win_base,
            block_end_idx,
            max_window,
            table,
            table_log: HASH_LOG,
            bt,
            bt_mask: (1usize << BT_LOG) - 1,
            next_update,
            nb_compares: 1usize << SEARCH_LOG,
            min_match: 4,
            sufficient_len: 32,
        };
    block_lazy_segments::<5, LONG, REPS, HASH_LOG, BT_LOG, SEARCH_LOG, true, true, 0>(
        true,
        step,
        &mut finder,
        lit_lens,
        ldm_seqs,
        block_start,
        block_end,
        win,
        win_base,
        rep,
        rep_pending,
        literals,
        seqs,
    )
}

/// One small-src swap row profile instantiation: the swap row's clamped
/// geometry folded like a stock row's profile, with the store gate off and
/// the tree hash width fixed at 4. `win_base` is zero by the dispatcher's
/// condition, so the profile takes it as a literal.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn block_lazy_swap_profile<
    const HASH_LOG: u32,
    const BT_LOG: u32,
    const SEARCH_LOG: u32,
    const LONG: bool,
    const REPS: bool,
>(
    step: LazyStep,
    win: &[u8],
    block_start: u64,
    block_end: u64,
    max_window: u64,
    ldm_seqs: &[LdmSeq],
    table: &mut [u32],
    bt: &mut [u32],
    next_update: &mut u64,
    lit_lens: &[u8; 256],
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    let win_base = 0u64;
    let block_end_idx = block_end as usize;
    let mut finder: DubtFinder<'_, '_, 4, LONG, REPS, HASH_LOG, BT_LOG, SEARCH_LOG, true, true> =
        DubtFinder {
            win,
            win_base,
            block_end_idx,
            max_window,
            table,
            table_log: HASH_LOG,
            bt,
            bt_mask: (1usize << BT_LOG) - 1,
            next_update,
            nb_compares: 1usize << SEARCH_LOG,
            min_match: 4,
            sufficient_len: 32,
        };
    block_lazy_segments::<4, LONG, REPS, HASH_LOG, BT_LOG, SEARCH_LOG, true, true, 0>(
        false,
        step,
        &mut finder,
        lit_lens,
        ldm_seqs,
        block_start,
        block_end,
        win,
        win_base,
        rep,
        rep_pending,
        literals,
        seqs,
    )
}

/// One dictionary small-src row profile instantiation (see
/// [`run_block_lazy`]'s dictionary branch): tree hash width 5, the store
/// gate off, the row's stock compare floor and sufficient length, and the
/// frame's clamped window as the search domain.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn block_lazy_dict_profile<
    const HASH_LOG: u32,
    const BT_LOG: u32,
    const SEARCH_LOG: u32,
    const WINDOW_LOG: u32,
    const LONG: bool,
    const REPS: bool,
>(
    step: LazyStep,
    win: &[u8],
    block_start: u64,
    block_end: u64,
    max_window: u64,
    ldm_seqs: &[LdmSeq],
    table: &mut [u32],
    bt: &mut [u32],
    next_update: &mut u64,
    lit_lens: &[u8; 256],
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    let win_base = 0u64;
    let block_end_idx = block_end as usize;
    let mut finder: DubtFinder<
        '_,
        '_,
        5,
        LONG,
        REPS,
        HASH_LOG,
        BT_LOG,
        SEARCH_LOG,
        true,
        true,
        WINDOW_LOG,
    > = DubtFinder {
        win,
        win_base,
        block_end_idx,
        max_window,
        table,
        table_log: HASH_LOG,
        bt,
        bt_mask: (1usize << BT_LOG) - 1,
        next_update,
        nb_compares: 1usize << SEARCH_LOG,
        min_match: 4,
        sufficient_len: 32,
    };
    block_lazy_segments::<5, LONG, REPS, HASH_LOG, BT_LOG, SEARCH_LOG, true, true, WINDOW_LOG>(
        false,
        step,
        &mut finder,
        lit_lens,
        ldm_seqs,
        block_start,
        block_end,
        win,
        win_base,
        rep,
        rep_pending,
        literals,
        seqs,
    )
}

/// The block loop proper, monomorphized over the tree hash width, compare
/// form, and the best-row const profile.
#[allow(clippy::too_many_arguments)]
fn block_lazy_segments<
    const MLS: usize,
    const LONG: bool,
    const REPS: bool,
    const HASH_LOG: u32,
    const BT_LOG: u32,
    const SEARCH_LOG: u32,
    const STOCK: bool,
    const ZERO_BASE: bool,
    const WINDOW_LOG: u32,
>(
    pays_gate: bool,
    step: LazyStep,
    finder: &mut DubtFinder<
        '_,
        '_,
        MLS,
        LONG,
        REPS,
        HASH_LOG,
        BT_LOG,
        SEARCH_LOG,
        STOCK,
        ZERO_BASE,
        WINDOW_LOG,
    >,
    lit_lens: &[u8; 256],
    ldm_seqs: &[LdmSeq],
    block_start: u64,
    block_end: u64,
    win: &[u8],
    win_base: u64,
    rep: &mut [u32; 3],
    rep_pending: &mut u8,
    literals: &mut Vec<u8>,
    seqs: &mut Vec<SeqWord>,
) -> bool {
    let mut lit_clamp = [0i32; 256];
    for (dst, &len) in lit_clamp.iter_mut().zip(lit_lens.iter()) {
        *dst = (len as i32).min(6);
    }

    // Long-distance candidates of this block: `ldm_i` is the first
    // unconsumed one. Generate's anchor skip keeps their spans disjoint
    // and splits ascending, so each segment ends at the next split.
    // `pend` is the pending literal run's start — it crosses segment
    // seams so every emission's literal length stays exact.
    let mut ldm_i = 0usize;
    let mut ldm_won = false;
    let mut seg = block_start;
    let mut pend = block_start;

    'segments: loop {
        let (end, seq) = match ldm_seqs.get(ldm_i) {
            Some(s) => (s.split, Some(*s)),
            None => (block_end, None),
        };
        let end_idx = (end - win_base) as usize;
        finder.block_end_idx = end_idx;

        // The very first frame position has nothing behind it.
        let mut pos = seg + (seg == 0) as u64;
        let mut anchor = pend;
        let mut miss = 0u32;

        while pos + (HASH_READ as u64) < end {
            let idx = (pos - win_base) as usize;
            let ll0 = (pos == anchor) as u32;
            // Depth 0: the tree search (floor MIN_MATCH — libzstd's lazy bar
            // accepts 4-byte matches at every searchLength), then the rep0
            // probe one byte ahead when the anchor is flush (the fast and
            // chain loops' trick: that byte becomes the pending literal,
            // keeping the rep0 offset rideable at ll>=1). `best` is the
            // incumbent with its value-minus-offset-price at its own
            // position — carried so no position's scale is ever gathered
            // twice; absence is the `Option`'s.
            let mut best: Option<Scored> = None;
            let mut searched = false;
            if pos >= *finder.next_update {
                searched = true;
                finder.fill_to(idx);
                let scale = lit_scale(win, idx, &lit_clamp);
                let f: Found = finder.find_best(idx, rep, ll0, MIN_MATCH, *rep_pending != 0, scale);
                // Reps precede tree candidates in the collection order and
                // price 0, so a score tie keeps the rep — the strict-`>`
                // argmax of the array loop this replaced.
                let rep = f.rep.map(|m| Scored {
                    score: scale_value(scale, m.len as usize),
                    m,
                });
                // Knob contract (`OptKnobs::pays_gate`, armed by the
                // ladder's `bt_row_knobs` rows 13-15 and never the small-src
                // swap rows nor the row-9 DUBT head): a literal-offset tree
                // candidate displaces literals only when they cost more
                // than its offset's price at the fed-back code lengths —
                // the chain family's store gate verbatim (same arguments
                // the chain scan passes), which the port's longest-match
                // acceptance lacked: json-class frames flooded with
                // five-byte matches megabytes back, each paying its full
                // offset in add bits. All candidates at one position share
                // the scale, so gating the argmax alone decides the
                // position (a paying candidate always outscores an unpaid
                // one at the same scale). Any rework of this loop must
                // keep the gate at the depth-0 acceptance.
                let cand = f.cand.filter(|c| {
                    !pays_gate
                        || pays_for_offset_lit(
                            win,
                            idx,
                            c.m.len as usize,
                            idx - (c.m.off as usize - 3),
                            false,
                            lit_lens,
                        )
                });
                best = match (rep, cand) {
                    (Some(r), Some(c)) if r.score >= c.score => Some(r),
                    (_, Some(c)) => Some(c),
                    (Some(r), None) => Some(r),
                    (None, None) => None,
                };
            }
            if *rep_pending == 0 {
                let probe = if pos == anchor {
                    pos + 1
                } else {
                    pos
                };
                // When the probe re-derives the search's own rep0 candidate,
                // it is dead: the search probed rep0 at `pos` with the same
                // count bound and the same literal scale, so `best` already
                // holds the longest rep at price 0 and an equal score cannot
                // pass the strict `>` below. The skip's soundness condition
                // is one register compare: with `rep0 <= max_window` the
                // candidate resolves either at or above the search's floor
                // (the search probed it identically) or below the window
                // base (both skip it), and only a longer-than-domain rep0 —
                // an LDM-class offset — leaves a band the search floors
                // away but this probe, bounded at the window base, accepts.
                let covered = searched && probe == pos && rep[0] as u64 <= finder.max_window();
                if !covered
                    && let Some(ml) = rep_probe::<LONG>(win, win_base, end_idx, probe, rep[0])
                {
                    let v =
                        scale_value(lit_scale(win, (probe - win_base) as usize, &lit_clamp), ml);
                    // An empty incumbent prices 0 — the baseline the rep
                    // probe must beat.
                    if v > best.map_or(0, |b| b.score) {
                        best = Some(Scored {
                            m: Match {
                                off: 1,
                                len: ml as u32,
                            },
                            score: v,
                        });
                        pos = probe;
                    }
                }
            }
            // Every found candidate clears MIN_MATCH (the search and the rep
            // probe both count from it), so presence and the lazy bar are the
            // same fact.
            let Some(Scored {
                m: mut best,
                score: best_sv,
            }) = best
            else {
                // The fill still indexes every stepped position either way.
                pos += match step {
                    LazyStep::Ramp => {
                        miss += 1;
                        1 + (miss >> 2).min(255) as u64
                    },
                    LazyStep::Dense => 1 + ((pos - anchor) >> 8),
                };
                continue;
            };
            miss = 0;
            let mut best_pos = pos;
            let mut best_p = lazy_price(best.off);
            let mut best_v = best_sv + best_p;

            // Lazy walk (depth 2): each further position's repcode and tree
            // candidates compete under libzstd's alternating margins —
            // (rep_len x3, +1, +4) then (rep_len x4, +1, +7); a challenger
            // that clears either restarts the walk from its position. The
            // repcode is evaluated first; the search challenger then competes
            // against the updated incumbent (libzstd's order). `rep_mul`
            // keeps libzstd's rep discount (3/4 of the byte value at depth
            // 1); at the default lens the comparison is the flat `ml*mul`.
            // The x4 arm folds its `/4`s away exactly (no rounding there).
            if best.len < 64 {
                'lazy: loop {
                    macro_rules! lazy_step {
                        ($rep_mul:expr, $rep_m:expr, $search_m:expr) => {{
                            let p2 = pos + 1;
                            if end - p2 < HASH_READ as u64 {
                                break 'lazy;
                            }
                            pos = p2;
                            let idx2 = (p2 - win_base) as usize;
                            if p2 >= *finder.next_update {
                                finder.fill_to(idx2);
                                let scale2 = lit_scale(win, idx2, &lit_clamp);
                                let f = finder.find_best(
                                    idx2,
                                    rep,
                                    0,
                                    MIN_MATCH,
                                    *rep_pending != 0,
                                    scale2,
                                );
                                if let Some(rep) = f.rep {
                                    let v = scale_value(scale2, rep.len as usize);
                                    let wins = if $rep_mul == 4 {
                                        v > best_v - best_p + $rep_m
                                    } else {
                                        v * $rep_mul / 4 > best_v * $rep_mul / 4 - best_p + $rep_m
                                    };
                                    if wins {
                                        best = rep;
                                        best_pos = p2;
                                        best_v = v;
                                        best_p = 0;
                                    }
                                }
                                if let Some(c) = f.cand {
                                    if c.score > best_v - best_p + $search_m {
                                        best = c.m;
                                        best_pos = p2;
                                        let p = lazy_price(c.m.off);
                                        best_v = c.score + p;
                                        best_p = p;
                                        continue 'lazy;
                                    }
                                }
                            }
                        }};
                    }
                    lazy_step!(3, 1, 4);
                    lazy_step!(4, 1, 7);
                    break;
                }
            }

            // Backward extension into the pending literals (literal offsets
            // only: moving a repcode's start would change its ll0 form). The
            // offset stays constant.
            let mut start = (best_pos - win_base) as usize;
            let mut ml = best.len as usize;
            if best.off > 3 {
                let anchor_idx = (anchor - win_base) as usize;
                let mut cand = start - (best.off as usize - 3);
                while start > anchor_idx && cand > 0 && win[cand - 1] == win[start - 1] {
                    cand -= 1;
                    start -= 1;
                    ml += 1;
                }
            }
            let (_, match_end) = push_seq_packed(
                win, win_base, anchor, start, ml, best.off, rep, literals, seqs,
            );
            if *rep_pending != 0 && best.off > 3 {
                *rep_pending -= 1;
            }
            if ml > LONG_MATCH_FILL_SKIP {
                *finder.next_update =
                    (*finder.next_update).max((win_base + match_end as u64).saturating_sub(8));
            }
            pos = win_base + match_end as u64;
            anchor = pos;

            // Immediate offset-2 chain (libzstd's rep_offset2 loop): ll0
            // repcode sequences alternating rep0/rep1 by construction.
            while *rep_pending == 0 && end - pos >= MIN_MATCH as u64 {
                let Some(ml2) = rep_probe::<LONG>(win, win_base, end_idx, pos, rep[1]) else {
                    break;
                };
                let pidx = (pos - win_base) as usize;
                let (_, me) =
                    push_seq_packed(win, win_base, pos, pidx, ml2, 1, rep, literals, seqs);
                if ml2 > LONG_MATCH_FILL_SKIP {
                    *finder.next_update =
                        (*finder.next_update).max((win_base + me as u64).saturating_sub(8));
                }
                pos = win_base + me as u64;
                anchor = pos;
            }
        }

        // The gap's pending literals become the candidate's own literal run:
        // the emission starts at the split with no backward extension, so its
        // ll is exactly the gap length.
        let Some(seq) = seq else {
            // Last segment: the stock literals-only tail rule.
            if !seqs.is_empty() && anchor < end {
                let tail = (anchor - win_base) as usize..end_idx;
                literals.extend_from_slice(&win[tail]);
            }
            break 'segments;
        };
        ldm_i += 1;
        debug_assert_eq!(seq.split, end);
        // The 4-byte guard only defends a stale candidate (generate verified
        // the whole span at fill time); a failure drops it and re-opens the
        // segment from the split.
        let off = seq.offset.get();
        let cand_abs = end.checked_sub(off as u64);
        let valid = match cand_abs {
            Some(c) if c >= win_base && seq.len as usize >= MIN_MATCH => {
                read4(win, (c - win_base) as usize) == read4(win, end_idx)
            },
            _ => false,
        };
        if !valid {
            // The dropped candidate's split re-opens as gap bytes; `pend`
            // keeps them attached to the next emission.
            seg = end;
            pend = anchor;
            continue 'segments;
        }
        let (_, match_end) = push_seq_packed(
            win,
            win_base,
            anchor,
            end_idx,
            seq.len as usize,
            off + 3,
            rep,
            literals,
            seqs,
        );
        ldm_won = true;
        if *rep_pending != 0 {
            *rep_pending -= 1;
        }
        let next = win_base + match_end as u64;
        // libzstd's ZSTD_ldm_limitTableUpdate: the lazy tables catch up at
        // most 512 bytes behind the emission — the candidate's interior
        // stays unindexed. Indexing it feeds the resume-point search
        // twin-period candidates whose equal runs scan to the block cap
        // (measured 3x the whole-block scan volume on dll-class content).
        // The backstep is also capped at the gap past the 1024 bar (C's
        // MIN(512, curr - nextToUpdate - 1024)): the update point never
        // lands below next_update + 1024, where the bare -512 stepped
        // deeper into the gap when the emission only just cleared the bar.
        // The guard makes the subtraction positive; u64 has no C-underflow.
        if next > *finder.next_update + 1024 {
            let backstep = 512.min(next - *finder.next_update - 1024);
            *finder.next_update = next - backstep;
        }
        if next >= block_end {
            break 'segments;
        }
        seg = next;
        pend = next;
    }
    ldm_won
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::seq_codes::decode_packed;

    const HASH_LOG: usize = 18;
    const BT_LOG: u32 = 14;
    const MAX_WINDOW: u64 = 1 << BT_LOG;

    fn knobs() -> OptKnobs {
        OptKnobs {
            search_log: 4,
            sufficient_len: 32,
            min_match: 4,
            mls: 5,
            bt_log: BT_LOG,
            insert_log: 4,
            hash3_log: 0,
            ultra: false,
            pays_gate: false,
        }
    }

    fn fill_bytes(out: &mut [u8], seed: u64) {
        let mut x = seed;
        for b in out {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = (x >> 33) as u8;
        }
    }

    struct BlockResult {
        next_update: u64,
        seqs: Vec<SeqWord>,
        literals: Vec<u8>,
    }

    fn run_block(win: &[u8], rep: [u32; 3]) -> BlockResult {
        let mut table = alloc::vec![0u32; 1 << HASH_LOG];
        let mut bt = alloc::vec![0u32; 2 << BT_LOG];
        let mut next_update = 0u64;
        let mut scratch = LazyScratch::new();
        let lit_lens = [4u8; 256];
        let mut rep = rep;
        let mut rep_pending = 0u8;
        let mut literals = Vec::new();
        let mut seqs = Vec::new();
        run_block_lazy(
            &knobs(),
            5,
            LazyStep::Dense,
            false,
            false,
            win,
            0,
            0,
            win.len() as u64,
            MAX_WINDOW,
            &[],
            &mut table,
            &mut bt,
            &mut next_update,
            &mut scratch,
            &lit_lens,
            &mut rep,
            &mut rep_pending,
            &mut literals,
            &mut seqs,
        );
        BlockResult {
            next_update,
            seqs,
            literals,
        }
    }

    fn last_match_len(seqs: &[SeqWord]) -> u32 {
        let last = seqs.last().expect("the fixture must emit a sequence");
        decode_packed(last.codes, last.add).1
    }

    /// Every small-src swap profile must match the runtime profile bit for
    /// bit: the profiles only fold the swap row's clamp geometry classes
    /// (1 KiB through 64 KiB sources, table log one above the ring log) into
    /// constants.
    #[test]
    fn swap_profile_matches_runtime_path() {
        for bt_log in 10..=16u32 {
            let table_log = bt_log + 1;
            let len = 1usize << bt_log;
            let mut win = alloc::vec![0u8; len];
            let mut x = 0x0123_4567_89ab_cdefu64 ^ u64::from(bt_log);
            for b in &mut win {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = b'a' + ((x >> 33) % 69) as u8;
            }
            // Seed repeated spans so the tree, rep probes and lazy path fire.
            let take = (len / 8).max(16);
            for offset in [len / 2, len * 3 / 4] {
                let (src, dst) = win.split_at_mut(offset);
                let n = take.min(offset).min(dst.len());
                dst[..n].copy_from_slice(&src[..n]);
            }
            let profile = OptKnobs {
                search_log: 5,
                sufficient_len: 32,
                min_match: 4,
                mls: 5,
                insert_log: 5,
                bt_log,
                hash3_log: 0,
                ultra: false,
                pays_gate: false,
            };
            // `knobs.mls` only selects the profile; the block scan hashes at
            // `tree_mls`, so a different value forces the runtime path over
            // the same geometry without moving any scan behavior.
            let runtime = OptKnobs { mls: 6, ..profile };
            let run = |knobs: &OptKnobs, long_compare: bool, full_reps: bool| {
                let mut table = alloc::vec![0u32; 1 << table_log];
                let mut bt = alloc::vec![0u32; 2 << bt_log];
                let mut next_update = 0u64;
                let mut scratch = LazyScratch::new();
                let lit_lens = [4u8; 256];
                let mut rep = [1u32, 4, 8];
                let mut rep_pending = 0u8;
                let mut literals = Vec::new();
                let mut seqs = Vec::new();
                run_block_lazy(
                    knobs,
                    4,
                    LazyStep::Dense,
                    long_compare,
                    full_reps,
                    &win,
                    0,
                    0,
                    win.len() as u64,
                    1u64 << bt_log,
                    &[],
                    &mut table,
                    &mut bt,
                    &mut next_update,
                    &mut scratch,
                    &lit_lens,
                    &mut rep,
                    &mut rep_pending,
                    &mut literals,
                    &mut seqs,
                );
                (
                    next_update,
                    literals,
                    seqs.iter()
                        .map(|s| (s.codes, s.add, s.add_nb))
                        .collect::<Vec<_>>(),
                )
            };
            for (long_compare, full_reps) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let a = run(&profile, long_compare, full_reps);
                let b = run(&runtime, long_compare, full_reps);
                assert!(!a.2.is_empty(), "fixture emits sequences (bt_log {bt_log})");
                assert_eq!(
                    a, b,
                    "swap profile diverged from the runtime path (bt_log {bt_log} \
                     long={long_compare} reps={full_reps})"
                );
            }
        }
    }

    /// The dictionary small-src profile folds the row's hash/ring/search
    /// logs, the window-wider-than-ring search domain and the long compare
    /// form without moving bytes against the runtime finder.
    #[test]
    fn dict_profile_matches_runtime_path() {
        const TABLE_LOG: u32 = 17;
        const BT_LOG: u32 = 16;
        const WINDOW_LOG: u32 = 17;
        let mut win = alloc::vec![0u8; 96 * 1024];
        let mut x = 0x89ab_cdef_0123_4567u64;
        for b in &mut win {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = b'a' + ((x >> 33) % 61) as u8;
        }
        // Repeated spans inside the ring and one beyond the ring reach, so
        // the search domain's window log matters.
        for (dst_off, src_off, len) in [
            (2000usize, 0usize, 1024usize),
            (9000, 2000, 1024),
            (70_000, 100, 2048),
            (80_000, 10_000, 2048),
        ] {
            let (head, tail) = win.split_at_mut(dst_off);
            tail[..len].copy_from_slice(&head[src_off..src_off + len]);
        }
        let profile = OptKnobs {
            search_log: 5,
            sufficient_len: 32,
            min_match: 4,
            mls: 5,
            insert_log: 5,
            bt_log: BT_LOG,
            hash3_log: 0,
            ultra: false,
            pays_gate: false,
        };
        // `knobs.mls` only selects the profile; the block scan hashes at
        // `tree_mls`, so a different value forces the runtime finder over
        // the same geometry without moving any scan behavior.
        let runtime = OptKnobs { mls: 6, ..profile };
        let run = |knobs: &OptKnobs, long_compare: bool, full_reps: bool| {
            let mut table = alloc::vec![0u32; 1 << TABLE_LOG];
            let mut bt = alloc::vec![0u32; 2 << BT_LOG];
            let mut next_update = 0u64;
            let mut scratch = LazyScratch::new();
            let lit_lens = [4u8; 256];
            let mut rep = [1u32, 4, 8];
            let mut rep_pending = 0u8;
            let mut literals = Vec::new();
            let mut seqs = Vec::new();
            run_block_lazy(
                knobs,
                5,
                LazyStep::Dense,
                long_compare,
                full_reps,
                &win,
                0,
                0,
                win.len() as u64,
                1u64 << WINDOW_LOG,
                &[],
                &mut table,
                &mut bt,
                &mut next_update,
                &mut scratch,
                &lit_lens,
                &mut rep,
                &mut rep_pending,
                &mut literals,
                &mut seqs,
            );
            (
                next_update,
                literals,
                seqs.iter()
                    .map(|s| (s.codes, s.add, s.add_nb))
                    .collect::<Vec<_>>(),
            )
        };
        for (long_compare, full_reps) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let a = run(&profile, long_compare, full_reps);
            let b = run(&runtime, long_compare, full_reps);
            assert!(!a.2.is_empty(), "fixture emits sequences");
            assert_eq!(
                a, b,
                "dict profile diverged from the runtime path (long={long_compare} \
                 reps={full_reps})"
            );
        }
    }

    /// The long-emitted-match fill skip applies at produced length strictly
    /// greater than `LONG_MATCH_FILL_SKIP`: 1024 keeps the stock fill cursor,
    /// 1025 advances it to the last eight bytes of the match.
    #[test]
    fn long_match_fill_skip_threshold_edges() {
        let source = {
            let mut s = alloc::vec![0u8; LONG_MATCH_FILL_SKIP + 2];
            fill_bytes(&mut s, 0x1234_5678_9abc_def0);
            s
        };
        for match_len in [LONG_MATCH_FILL_SKIP, LONG_MATCH_FILL_SKIP + 1] {
            let start = 4096usize;
            let mut win = alloc::vec![0u8; start + match_len + 64];
            fill_bytes(&mut win, 0x0fed_cba9_8765_4321);
            win[..match_len].copy_from_slice(&source[..match_len]);
            win[start..start + match_len].copy_from_slice(&source[..match_len]);
            // Cap the match at the intended length: the byte after it differs
            // from the source's own continuation.
            win[start + match_len] = source[match_len] ^ 0xff;
            let block_end = start + match_len;
            let res = run_block(&win[..block_end], [1 << 20; 3]);
            assert_eq!(
                last_match_len(&res.seqs),
                match_len as u32,
                "fixture emits the intended match length"
            );
            let end = block_end as u64;
            if match_len == LONG_MATCH_FILL_SKIP {
                assert!(
                    res.next_update < end - 8,
                    "1024-byte matches keep the stock fill cursor (got {})",
                    res.next_update
                );
            } else {
                assert_eq!(
                    res.next_update,
                    end - 8,
                    "1025-byte matches advance next_update to end - 8"
                );
            }
            assert!(res.literals.len() >= start, "the literal prefix is staged");
        }
    }

    /// The immediate offset-2 rep chain applies the same strict threshold:
    /// a 1025-byte chained repcode advances `next_update` to end - 8 while
    /// a 1024-byte one leaves it where the searches left it.
    #[test]
    fn long_rep_chain_match_fill_skip_threshold_edges() {
        const FIRST: usize = LONG_MATCH_FILL_SKIP;
        const POS1: usize = 4096;
        const DCHAIN: usize = 2560;
        let pos2 = POS1 + FIRST;
        let cstart = pos2 - DCHAIN;
        assert!(cstart + LONG_MATCH_FILL_SKIP + 1 <= POS1);
        for chain_len in [LONG_MATCH_FILL_SKIP, LONG_MATCH_FILL_SKIP + 1] {
            let total_end = pos2 + chain_len;
            let mut win = alloc::vec![0u8; total_end];
            fill_bytes(&mut win, 0x2468_ace0_1357_9bdf);
            let first_src: Vec<u8> = win[..FIRST].to_vec();
            // The chained block starts with a byte that caps the first
            // distance-4096 match at FIRST bytes.
            let mut chained = alloc::vec![0u8; chain_len];
            fill_bytes(&mut chained, 0x9e37_79b9_7f4a_7c15);
            if chained[0] == win[FIRST] {
                chained[0] ^= 0xff;
            }
            win[cstart..cstart + chain_len].copy_from_slice(&chained);
            // The first copy of `first_src` sits at POS1, then its byte at
            // pos2 diverges (the chained block's first byte), capping the
            // tree candidate at FIRST.
            win[POS1..POS1 + FIRST].copy_from_slice(&first_src);
            win[pos2..pos2 + chain_len].copy_from_slice(&chained);
            // The initial rep0 must not already match at POS1 (otherwise the
            // first emission would be a repcode and the rep rotation that
            // arms rep[1] would not happen).
            assert_ne!(
                &win[POS1 - DCHAIN..POS1 - DCHAIN + 4],
                &first_src[..4],
                "rep0 must not shadow the tree candidate"
            );
            let res = run_block(&win, [DCHAIN as u32; 3]);
            assert_eq!(
                res.seqs.len(),
                2,
                "the fixture emits the tree match followed by the rep chain match"
            );
            assert_eq!(
                last_match_len(&res.seqs),
                chain_len as u32,
                "chain match length"
            );
            let end = total_end as u64;
            if chain_len == LONG_MATCH_FILL_SKIP {
                assert!(
                    res.next_update < end - 8,
                    "1024-byte chained repcodes keep the stock cursor (got {})",
                    res.next_update
                );
            } else {
                assert_eq!(
                    res.next_update,
                    end - 8,
                    "1025-byte chained repcodes advance next_update to end - 8"
                );
            }
        }
    }

    /// The dictionary small-src profile matches the runtime path at every
    /// clamped window log (10-16 ring-equal, 17 wider than the ring), and
    /// falls back to the runtime path for non-zero window bases, other
    /// table geometries, unmatched window logs and other tree hash widths.
    #[test]
    fn dict_profile_matches_runtime_window_logs_and_exclusions() {
        let run = |knobs: &OptKnobs,
                   tree_mls: usize,
                   win: &[u8],
                   win_base: u64,
                   block_start: u64,
                   block_end: u64,
                   max_window: u64,
                   table_log: u32,
                   bt_log: u32,
                   long_compare: bool,
                   full_reps: bool| {
            let mut table = alloc::vec![0u32; 1usize << table_log];
            let mut bt = alloc::vec![0u32; 2usize << bt_log];
            let mut next_update = 0u64;
            let mut scratch = LazyScratch::new();
            let lit_lens = [4u8; 256];
            let mut rep = [1u32, 4, 8];
            let mut rep_pending = 0u8;
            let mut literals = Vec::new();
            let mut seqs = Vec::new();
            run_block_lazy(
                knobs,
                tree_mls,
                LazyStep::Dense,
                long_compare,
                full_reps,
                win,
                win_base,
                block_start,
                block_end,
                max_window,
                &[],
                &mut table,
                &mut bt,
                &mut next_update,
                &mut scratch,
                &lit_lens,
                &mut rep,
                &mut rep_pending,
                &mut literals,
                &mut seqs,
            );
            (
                next_update,
                literals,
                seqs.iter()
                    .map(|s| (s.codes, s.add, s.add_nb))
                    .collect::<Vec<_>>(),
            )
        };
        for bt_log in 10..=16u32 {
            let table_log = bt_log + 1;
            let len = 1usize << bt_log;
            let mut win = alloc::vec![0u8; len];
            let mut x = 0x1357_9bdf_2468_ace0u64 ^ u64::from(bt_log);
            for b in &mut win {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = b'a' + ((x >> 33) % 71) as u8;
            }
            let take = (len / 8).max(16);
            for offset in [len / 2, len * 3 / 4] {
                let (src, dst) = win.split_at_mut(offset);
                let n = take.min(offset).min(dst.len());
                dst[..n].copy_from_slice(&src[..n]);
            }
            let profile = OptKnobs {
                search_log: 5,
                sufficient_len: 32,
                min_match: 4,
                mls: 5,
                insert_log: 5,
                bt_log,
                hash3_log: 0,
                ultra: false,
                pays_gate: false,
            };
            let runtime = OptKnobs { mls: 6, ..profile };
            for (long_compare, full_reps) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let a = run(
                    &profile,
                    5,
                    &win,
                    0,
                    0,
                    len as u64,
                    1u64 << bt_log,
                    table_log,
                    bt_log,
                    long_compare,
                    full_reps,
                );
                let b = run(
                    &runtime,
                    5,
                    &win,
                    0,
                    0,
                    len as u64,
                    1u64 << bt_log,
                    table_log,
                    bt_log,
                    long_compare,
                    full_reps,
                );
                assert!(!a.2.is_empty(), "fixture emits sequences (bt_log {bt_log})");
                assert_eq!(
                    a, b,
                    "dict profile diverged (bt_log {bt_log} long={long_compare} reps={full_reps})"
                );
            }
        }
        let len = 4096usize;
        let mut win = alloc::vec![0u8; len];
        fill_bytes(&mut win, 0x2468_ace0_1357_9bdf);
        for offset in [len / 2, len * 3 / 4] {
            let (src, dst) = win.split_at_mut(offset);
            let n = 512.min(dst.len());
            dst[..n].copy_from_slice(&src[..n]);
        }
        let profile = OptKnobs {
            search_log: 5,
            sufficient_len: 32,
            min_match: 4,
            mls: 5,
            insert_log: 5,
            bt_log: 12,
            hash3_log: 0,
            ultra: false,
            pays_gate: false,
        };
        let runtime = OptKnobs { mls: 6, ..profile };
        // Non-zero window base (MT job / sliding window): the profile branch
        // requires zero base, so both calls take the runtime finder.
        let a = run(
            &profile,
            5,
            &win,
            4096,
            4096 + 1024,
            4096 + len as u64,
            1u64 << 12,
            13,
            12,
            false,
            false,
        );
        let b = run(
            &runtime,
            5,
            &win,
            4096,
            4096 + 1024,
            4096 + len as u64,
            1u64 << 12,
            13,
            12,
            false,
            false,
        );
        assert_eq!(a, b, "non-zero win_base exclusion");
        // Unmatched window geometry: max_window wider than the ring but not
        // the profiled (17, 16, 5) row.
        let a = run(
            &profile,
            5,
            &win,
            0,
            0,
            len as u64,
            1u64 << 13,
            13,
            12,
            false,
            false,
        );
        let b = run(
            &runtime,
            5,
            &win,
            0,
            0,
            len as u64,
            1u64 << 13,
            13,
            12,
            false,
            false,
        );
        assert_eq!(a, b, "unmatched max_window fallback");
        // Unmatched table log for the ring: falls back to runtime.
        let a = run(
            &profile,
            5,
            &win,
            0,
            0,
            len as u64,
            1u64 << 12,
            15,
            12,
            false,
            false,
        );
        let b = run(
            &runtime,
            5,
            &win,
            0,
            0,
            len as u64,
            1u64 << 12,
            15,
            12,
            false,
            false,
        );
        assert_eq!(a, b, "unmatched table log fallback");
        // Other tree hash widths never enter the width-5 dictionary branch.
        for tree_mls in [3usize, 4usize] {
            let a = run(
                &profile,
                tree_mls,
                &win,
                0,
                0,
                len as u64,
                1u64 << 12,
                13,
                12,
                false,
                false,
            );
            let b = run(
                &runtime,
                tree_mls,
                &win,
                0,
                0,
                len as u64,
                1u64 << 12,
                13,
                12,
                false,
                false,
            );
            assert_eq!(a, b, "tree hash width {tree_mls} fallback");
        }
    }
}

//! Matching algorithm used to find repeated parts of the original data
//!
//! The Zstd format relies on finding repeated sequences of data and compressing these
//! sequences as instructions for the decoder. A sequence basically tells the decoder
//! "Go back X bytes and copy Y bytes to the end of your decode buffer".
//!
//! This is a port of the official zstd matcher family: one contiguous
//! window buffer, single-probe hash tables (newest-wins overwrite
//! semantics, dfast's second short-hash table for the Fast level), hash
//! chains for the levels above, forward match extension in u64 chunks plus
//! backward extension into pending literals. Positions are tracked as
//! absolute u64 offsets. The fast/dfast/chain table slots are u32: the
//! position biased by one and truncated (zero stays the never-written
//! sentinel), with the high bits reconstructed from the scanning position
//! and a window-range check at read time — half the working set of the
//! former u64 slots. The opt strategies' tree tables are u32 too: a
//! biased position on per-state monotone coordinates whose origin a reset
//! advances instead of clearing the tables (see [`super::opt`]).

use alloc::vec::Vec;

#[cfg(feature = "std")]
use super::block_enc::compressed::LitStreams;
use super::{
    Matcher, RepcodeState, SeqWord, Sequence,
    btlazy::{LazyScratch, LazyStep, LongCompare, REP_PROBE_MIN, REP_PROBE_RATE, RepProbes},
    hugepage::HugeBuf,
    ldm::{LdmSeq, LdmState},
    opt::{OptKnobs, OptScratch, OptState},
    reach_probe::{KEEP_REACH, ProbeStats, ReachChoice, SHRINK_REACH},
    seq_codes::decode_packed,
};
// Shared with the decoder so both sides agree on offset-history semantics.
use crate::{InputShape, Level};

/// Shortest match worth encoding; matches the format's MINMATCH range.
pub(super) const MIN_MATCH: usize = 4;
/// The hash reads a full u64, so insertable/scannable positions need this
/// many window bytes ahead to stay in bounds.
pub(super) const HASH_READ: usize = 8;
/// Hash table size as a power of two.
const HASH_LOG: u32 = 15;
/// Prefill grid spacing (libzstd's `fastHashFillStep`, also what its
/// dictionary-content load uses for fast/dfast): the strip's mid-distance
/// match coverage survives a 3x coarser grid, at a third of the fill cost.
/// Periodic-repeat locking is NOT the grid's job — see `seed_offset`; a
/// dense grid cannot provide it anyway, because on clumped data the twin
/// slot's newest entry is always a recent same-hash recurrence, burying any
/// period-old twin. The chain strategy deviates from libzstd's dense
/// dictionary fill here: its strip is the full window (libzstd's job prefix
/// is window>>3), so a dense fill would cost half the job's scan time; the
/// grid keeps the head table's first hop and the chain links (grid
/// positions link to the previous same-hash grid position) while unwritten
/// chain slots simply read as dead or stale entries, which the walk's
/// domain check already discards.
pub(crate) const PREFILL_STRIDE: usize = 3;
/// Shared row-strip builder's grid spacing (see `row_fill_grid`).
pub(crate) const SHARED_PREFILL_STRIDE: usize = 4;
/// Tail fraction of a [`Strategy::Fast`] strip that the grid fill covers, in
/// units of `slots * PREFILL_STRIDE` bytes. The strategy's table holds one
/// candidate per slot, newest-wins, and a full-window strip contributes
/// `strip / (slots * stride)` grid inserts per slot — every insert before the
/// last few per slot is overwritten before the job's scan ever probes, so
/// filling beyond the retention horizon is churn on random-class data. The
/// dropped head entries are NOT all dead, though: on a period≈window corpus
/// each period-old twin hashes its slot once per period and survives the
/// whole fill (measured: text tiles at period 441226 ride exactly these
/// entries), so the cap is only safe because the confirmed seed
/// ([`SEED_CONFIRMS`]) carries that class — never cap one without the other.
/// Fast only: dfast's long table is 2^17 (a 2 MiB strip barely reaches one
/// horizon), and chain links make the whole strip walkable.
const PREFILL_RETAIN_HORIZONS: usize = 2;
/// Which fill geometry a history window is indexed under.
#[derive(Clone, Copy, PartialEq)]
enum FillGrid {
    /// The multithreaded job strip's tuned sparse grid ([`PREFILL_STRIDE`],
    /// Fast's retention-tail cap): a strip is as long as the window, so a
    /// dense fill would rival the job's own scan cost while mid-distance
    /// coverage survives the grid.
    Strip,
    /// The dictionary load, mirroring libzstd's `ZSTD_loadDictionaryContent`
    /// as the CLI's CDict-attach route fills it (`ZSTD_dtlm_full`): the
    /// payload is parsed mostly against the dictionary, where candidate
    /// coverage dominates, and the content is at most one window long —
    /// fast/dfast take the stride grid plus every skipped position whose
    /// slot is still empty, chain takes every position densely, and the
    /// tree rows keep the lazy whole-content fill.
    Dictionary,
}
/// Which of [`MatchGeneratorDriver::fill_window_grid`]'s state-writing
/// phases this caller's consumer reads. The grid fill itself (the tables)
/// runs on every arm; the LDM ingest, the gate replay and the seed scan
/// each write state only a searching job reads.
#[derive(Clone, Copy, PartialEq)]
enum StripFill {
    /// The job path: every phase.
    Job,
    /// The windowed capture band's split prefill (see
    /// `prefill_job_strip_chain`) ingests the LDM state itself
    /// (`windowed_ldm_prefill`); the gate replay and the seed scan stay.
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    DeferredLdm,
    /// [`Self::DeferredLdm`] for a job whose shared prefix walk already
    /// installed the window-span gate probe: the strip gate replay is
    /// skipped so it cannot overwrite the accumulated table.
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    DeferredLdmSharedGate,
    /// The reach-band shared build (`fill_row_strip_shared_build`): its
    /// consumer is a [`RowSharedStrip`], which carries the tables and the
    /// cycling row heads alone, so the LDM ingest, the gate replay and the
    /// seed scan are discarded work there.
    Snapshot,
}

/// The postponed table half and seed scan of a job strip prefill: a job
/// whose blocks all gate never touches the search tables and never reads a
/// job-start seed, so the per-job clear, the grid inserts and the strip-wide
/// backward seed scan the prefill would run are discarded work there. The
/// first table-touching block runs
/// [`MatchGeneratorDriver::flush_deferred_strip`]. `data` is borrowed under
/// the job view's own lifetime contract (the caller's buffer outlives the
/// job, exactly like [`ExtWindow`]), so the fill here reads the strip span
/// without waiting on a re-adopted window. The arming method is `std`-only
/// (the MT job path is), so the state is dead on the no_std surface.
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "std"), allow(dead_code))]
struct DeferredStrip {
    data: *const u8,
    len: usize,
    /// Absolute position of `data[0]`.
    base: u64,
    kind: DeferredKind,
}

/// Which table half a pending [`DeferredStrip`] runs at its first
/// table-touching block.
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "std"), allow(dead_code))]
enum DeferredKind {
    /// The stock per-job strip fill: clear, own grid fill and seed scan.
    Own,
    /// The reach-band shared row strip: the build is demanded on the first
    /// table-touching block of any adopter, and this job then takes the
    /// prefix snapshot ending at its start and seeds.
    #[cfg(feature = "std")]
    Shared {
        share: *const crate::common::monitor::Monitor<SharedStripPublish>,
        poison: *const PoisonSlot,
    },
}

/// History kept for matching; also the window size declared in the frame header.
const MAX_WINDOW: usize = 0xc0000;

// The flags below are independent sticky per-frame/per-block latches (gate
// hold, DUBT staleness, LDM latch, strip parse, dictionary chain) with
// different clear points; they do not collapse into one state machine.
#[allow(clippy::struct_excessive_bools)]
pub struct MatchGeneratorDriver {
    /// Contiguous history: `win[0]` is absolute position `win_base`.
    /// Capacity holds two windows plus one block, so compaction (which keeps
    /// MAX_WINDOW) runs at ~1x data volume amortized; blocks are read
    /// directly into the spare tail. Hugepage-backed once a far window
    /// grows it past [`HugeBuf`]'s threshold.
    win: HugeBuf<u8>,
    /// Identity token for the content currently sitting in `win`'s prefix:
    /// bumped by every write or move that can change `win` at or below a
    /// seeded dictionary's length (reset, dictionary load, compaction,
    /// capacity moves). The dictionary seed image stores its value at
    /// capture, and a restore skips the window copy when the token still
    /// matches -- the pooled dictionary state then stops re-copying the
    /// dictionary content on every frame.
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    win_gen: u64,
    /// Identity token for the incompressibility gate's `probe` table
    /// content: bumped by every write to it (replay, clear, per-block
    /// sampling). The seed image stores its value at capture and a restore
    /// skips the 128 KiB table copy while the token matches, which holds
    /// for frames whose blocks all sit below [`GATE_MIN_BLOCK`] (the gate
    /// returns before touching the table there).
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    probe_gen: u64,
    /// Per-frame generation bias of the attached dictionary frames' payload
    /// table entries (fast/dfast dual-state search): payload writes store
    /// `pack_pos(pos).wrapping_add(payload_tag)`, and an entry at or below
    /// `payload_tag` is stale (previous frame) and falls back to the read-only
    /// dictionary tables in [`Self::dict_attach`]. The restore advances the
    /// tag past every position the previous frame wrote, so a restore never
    /// clears the table. Zero outside attached frames.
    payload_tag: u32,
    /// Read-only dictionary-side match tables attached to the current
    /// dictionary frame (fast/dfast only; see [`DictMatchTables`]);
    /// `None` on every other path. Shared with the seed image's `Arc`, so a
    /// cache hit re-attaches it without copying.
    #[cfg(feature = "std")]
    dict_attach: Option<alloc::sync::Arc<DictMatchTables>>,
    /// The loaded dictionary's full content length (before the window trim);
    /// the seeding's `shape.len` counts it, so the attached-table payload
    /// gate derives the payload length from the pair.
    #[cfg(feature = "std")]
    dict_full_len: u64,
    /// Cached dictionary prefix fill for small-src BtLazy dictionary frames
    /// (see [`Self::adopt_dict_btlazy_fill`]); cleared by reset and every
    /// dictionary load so it only ever serves the key it was built for.
    #[cfg(feature = "std")]
    dict_btlazy_fill: Option<BtlazyDictFill>,
    /// Whether this state may build and adopt [`Self::dict_btlazy_fill`]:
    /// set by the seed-image capture and restore for the BtLazy skip
    /// shapes only, so plain, multithreaded and uncached states keep the
    /// stock lazy fill.
    #[cfg(feature = "std")]
    dict_btlazy_allowed: bool,
    /// Length of the dictionary content seeded into `win` (its end in
    /// window coordinates); `u64::MAX` outside dictionary frames.
    #[cfg(feature = "std")]
    dict_keep: u64,
    /// Dictionary-prefix alphabet-screen bitmaps, keyed by the full window
    /// length the sample grid depends on; cleared by any window-content
    /// reset (see [`Self::clear_dict_screen`]).
    #[cfg(feature = "std")]
    dict_screen: [DictScreenEntry; DICT_SCREEN_SLOTS],
    #[cfg(feature = "std")]
    dict_screen_next: usize,
    /// Debug poison wall over `win`'s slack: the staged length whose
    /// [`poison::MARGIN`]-wide past-the-end span is walled (see
    /// [`Self::win_poison_fill`]); `usize::MAX` while no wall is up
    /// (fresh state, after a clear/reallocation, borrowed windows).
    #[cfg(debug_assertions)]
    win_poison_at: usize,
    /// Direct-window mode: the window points into caller-owned memory
    /// instead of `win` (see [`MatchGeneratorDriver::adopt_window`]).
    ext: Option<ExtWindow>,
    win_base: u64,
    /// Absolute end of committed data; matching runs up to `block_end`.
    pos: u64,
    block_end: u64,
    /// Start of the literals not yet covered by a sequence.
    anchor: u64,
    /// Absolute start of the last committed block (for `get_last_space`).
    block_start: u64,
    /// The fast/dfast/chain/row strategies' fused head+second table pair
    /// (see [`HeadTables`]); the tree strategies keep it empty.
    tables: HeadTables,
    /// The row strategy's per-row insertion heads (one byte per row,
    /// libzstd's `ZSTD_row_nextIndex` state): the byte names the slot the
    /// row's last insert took, the next insert takes its predecessor, so a
    /// full row evicts its oldest entry and the search's age order is the
    /// head rotation. One byte per row keeps it 32-64 KiB (L2-resident
    /// against the multi-MiB entry table) and off the entry line, so the
    /// fill loop's head load never serializes behind its own cold-line
    /// stores. Cleared per job with the head table (see
    /// [`Self::fill_window_grid`]): slot choice depends on it, so residue
    /// would leak the worker-claim order into the bytes.
    row_heads: Vec<u8>,
    /// Head hash table for the opt strategies, u32 origin-biased entries
    /// (see [`super::opt`]).
    opt_table: HugeBuf<u32>,
    /// The opt strategies' binary-tree ring: two u32 link slots per ring
    /// position; empty outside opt.
    bt: HugeBuf<u32>,
    /// Single-probe 3-byte table for the opt strategies with `min_match == 3`
    /// (libzstd's hashTable3); empty otherwise.
    hash3: Vec<u32>,
    /// The DUBT finder's hash heads for the btlazy2 strategy: u32
    /// position entries (see [`super::dubt`]), like libzstd's btlazy2
    /// tables. The random-access working set is window-sized, so entry
    /// width dominates its cache/TLB behavior.
    dubt_table: HugeBuf<u32>,
    /// The DUBT finder's two-slot tree ring for the btlazy2 strategy, u32
    /// entries like `dubt_table`; empty outside btlazy2.
    dubt_bt: HugeBuf<u32>,
    /// Content-tag table of the incompressibility gate (see
    /// [`Matcher::skip_if_incompressible`]): slot = high hash bits of a
    /// sampled 8-byte window, entry = its low 32 bits. Entries are
    /// position-independent content tags, so the table is never reset: a
    /// stale tag can only produce a spurious hit, which selects the
    /// conservative path.
    probe: Vec<u32>,
    /// Sticky incompressibility hold: set once a block clears the exact
    /// entropy pass, cleared by any gate rejection. While held, a block
    /// that passes the strided repeat probe (no repeated 8-gram, >= 208
    /// distinct sampled bytes) gates without re-running the exact
    /// histogram. The probe still bars every matchable block; what the
    /// skip accepts is the residual risk of a repeat-free block with
    /// skewed bytes (entropy < 7.97) following a gated one — its loss is
    /// the literals-only huffman saving the matcher would never have
    /// improved on, bounded by the flat ~210-256-symbol alphabet the
    /// probe's distinct screen forces (<= ~2%, synthetic shapes only;
    /// natural incompressible data sits at ~8 bits/B). Same precedent as
    /// the literals gate's `literals_gate_hold`.
    gate_hold: bool,
    /// Price statistics for the opt strategies, persisting across blocks.
    opt_state: OptState,
    /// Whether `opt_state` may carry residue that differs from the seed
    /// image's canonical copy; a clean non-opt restore skips the 7.6 KiB
    /// overwrite (see [`MatchGeneratorDriver::restore_seed_image`]).
    opt_state_dirty: bool,
    /// DP scratch for the opt strategies (~130 KiB; allocated on demand).
    opt_scratch: Option<OptScratch>,
    /// Candidate scratch for the btlazy2 strategy (~32 KiB; on demand).
    lazy_scratch: Option<LazyScratch>,
    /// Tree fill point for the opt strategies: positions below it are
    /// already inserted into the binary tree.
    next_update: u64,
    /// Strip admission ceiling for the opt rows: an MT job's parse start
    /// (set by `prefill_job_strip`), zero on every frame-continuous
    /// parse. It arms the crossing sweep (see `opt::run_once`).
    opt_strip_top: u64,
    /// Far-window admission boundary for the opt rows: the fill bound an
    /// MT job's strip prefill left in the cursor (set by
    /// `prefill_job_strip`), zero everywhere else. A ring-wide span between
    /// `opt_strip_lo` and this bound takes the head-only reach fill; below
    /// `opt_strip_lo` the fill crossing runs at the far-window density
    /// floor (see `opt::Finder`).
    opt_strip_base: u64,
    /// Lower bound of the opt row's reach head-fill span (set by
    /// `prefill_job_strip`), zero everywhere else. Equals `opt_strip_base`
    /// on a job whose candidates come from the serial LDM feed, which
    /// disables the reach head fill.
    opt_strip_lo: u64,
    /// Earliest absolute position not yet offered to the search tables
    /// (u64::MAX = none pending). An incompressibility-gated block opens
    /// the gap at its start; the next scanning block's dense catch-up
    /// ([`Self::catch_up_insertions`]) fills it and closes it — the table
    /// strategies' counterpart of the opt tree's lazy `next_update` fill.
    /// Tracked from the gate side only, so the scan loops themselves never
    /// write it (their bodies must stay byte-identical to the ungated
    /// build; the fast tiers pay pure layout noise for any growth).
    gap_start: u64,
    /// Coordinate origin of the opt tables' entries (see [`super::opt`]):
    /// every reset advances it past every position the state has written,
    /// retiring all stale entries at read time instead of clearing.
    opt_origin: u64,
    /// Coordinate origin of the chain strategy's head entries (the opt
    /// tables' scheme applied to the head table): each strip prefill —
    /// every MT job, including job zero's empty strip — advances it past
    /// every position the state has written since the last advance, so
    /// stale entries rebuild as beyond-reach distances at read time and
    /// the per-job head clear disappears (an 8 MiB H21 clear that dominated
    /// fast-compressing shapes: zeros.balanced stream-mt measured the
    /// clear at ~35% of summed job time). ST frames never advance it:
    /// their cross-frame residue semantics (window-domain validation plus
    /// byte verification) are the documented don't-clear design and stay
    /// bit-exact. The fast/dfast/row tables never advance it either —
    /// their per-job clears stand (the row's 24-bit packed positions
    /// cannot carry a 32-bit shift, and their table sizes make the clear
    /// cheap).
    ///
    /// The origin doubles as the epoch coordinate of the entry packing:
    /// the u64-domain resolve needs a live entry's `pos + origin + 1`
    /// below 2^32, so once that value approaches the bar the epoch rolls
    /// ([`Self::chain_epoch_roll`]) — the head table is cleared (every
    /// survivor is beyond every reach) and the origin restarts at a
    /// negated floor, so live entries store floor-relative positions and
    /// the resolve stays exact at any stream size. A rolled origin is a
    /// wrapped negative; every arithmetic on the field is wrapping.
    head_origin: u64,
    /// Coordinate-rebasing shift of the fast/dfast tables' packed
    /// positions (see [`Self::fast_epoch_advance`]): every entry those
    /// tables hold was written at `abs - fast_shift`, and the scans run
    /// in the same rebased coordinates, so the u64 resolve's truncated-
    /// entry rebuild stays exact at any stream size (the entries' 4-GiB
    /// truncation horizon rides the shift instead of the frame origin).
    /// Plain strip/dictionary fills restart it at the fill's own base
    /// (the tables were just cleared); the windowed capture band and
    /// mid-frame streaming advance it — with a clear — once
    /// `pos - fast_shift` passes [`FAST_EPOCH_SPAN`]. The
    /// chain/row/tree strategies never touch it; their own regimes are
    /// documented separately.
    fast_shift: u64,
    /// High-water mark of the positions this state has written into the
    /// chain heads since the last origin advance, stashed at each reset
    /// (before the cursor zeroes; `max` because the pooled bulk path
    /// resets twice and the second reset would overwrite the mark with 0)
    /// and at each strip fill (fill sites do not run the scan cursor).
    /// The next strip prefill advances `head_origin` past it — the
    /// invalidation invariant "advance exceeds every written position"
    /// (`chain_search`'s stale-entry rejection) needs the mark to cover
    /// exactly the writes since the last advance.
    strip_mark: u64,
    miss_count: usize,
    /// Short-match interior fill policy for the current block's fast scan,
    /// decided from the previous block's parse density: at least
    /// `COVERED_GATE_MIN_SEQS` sequences and `COVERED_GATE_AVG_LL` literal
    /// bytes per sequence marks dll-class sparse content, whose redundant
    /// copies keep stride-2 fill's phase coverage at ~0.04% size for half
    /// the inserts; denser parses keep every position (their shifted
    /// repeats have no duplicate copy to hit instead). Set at fast-strategy
    /// block boundaries only; reset per frame.
    covered_fill: CoveredFill,
    /// Scan instantiation of the next fast block (see [`ScanDensity`]);
    /// decided at fast-strategy block boundaries, reset per frame.
    scan_density: ScanDensity,
    params: LevelParams,
    /// Repeated-offset history, kept in lockstep with the decoder's
    /// `offset_hist` so repcode probes see the same candidates it will.
    rep: [u32; 3],
    /// Literal-offset sequences still required before repcode references
    /// are decodable: 0 means the history above is known to match the
    /// decoder's. A job that starts mid-frame (see the mt module) cannot
    /// know the decoder's history; three literal offsets shift it fully
    /// into known territory because the update is a plain 3-slot shift.
    rep_pending: u8,
    /// Huffman code lengths of the table that encoded the previous block's
    /// literals (fed back by the block encoder via `note_literal_costs`;
    /// uncovered symbols priced at the 11-bit cap — they force a rebuild
    /// and land at the longest codes). The chain strategy's store gate
    /// prices the literals a match displaces against them. Reset per
    /// frame/job so output bytes stay a function of the frame/job content
    /// alone.
    lit_lens: [u8; 256],
    /// Long-repeat offset probed directly at a multithreaded job's start
    /// (see [`Self::prefill_window`]): 0 = inactive. The fast strategy's
    /// single-probe table cannot hold a periodic repeat's twin — on clumped
    /// data every slot's newest entry is a recent same-hash recurrence, so
    /// the period is unreachable through the hash path until the scan has
    /// self-indexed a full period. The seed sidesteps the table: bytes are
    /// compared at the exact offset, so three seed matches both encode
    /// legally (literal offsets, no repcode gate) and rotate `rep` until it
    /// holds the period, which the repcode probes then ride.
    seed_offset: u32,
    /// Seed matches emitted so far; the seed retires after
    /// [`SEED_MATCHES`].
    seed_hits: u8,
    /// Probe attempts left before an unused seed retires; bounds the cost
    /// of a seed that never matches.
    seed_budget: u32,
    slice_size: usize,
    /// Caller-declared input shape (see [`Matcher::set_input_shape`]);
    /// applied at the next `reset` via [`params_for`].
    shape: InputShape,
    /// Cached small-band alphabet screen (see [`win_small_wide`]),
    /// keyed by the window it was computed from: a pooled state sees
    /// the same caller buffer across repeat calls (the small-payload
    /// pattern), and the screen is the one pass over it those calls
    /// would otherwise pay every time. A stale verdict (same buffer,
    /// mutated content) only shifts parse style, never safety.
    small_wide: Option<bool>,
    small_wide_key: (usize, usize),
    /// The frame's reach probe result (see [`super::reach_probe`]); applied
    /// inside `apply_level`, so entry points set it before `reset` or
    /// re-apply through [`Matcher::consider_reach_probe`].
    reach_choice: ReachChoice,
    /// The small-src 9/10 row verdict (R27): every frame starts at the
    /// [`SmallSrcRow::Btlazy`] default (R8's bytes), and the first
    /// matching entry's head sample may flip it to the stock row (see
    /// [`Self::resolve_small_src_row`]).
    small_src_row: SmallSrcRow,
    /// The pending head verdict, armed by [`Self::apply_level`] when the
    /// swap engaged; taken by the frame's first matching entry.
    small_src_pending: Option<Level>,
    /// The row band's attempts verdict (rows 5-12, see [`RowAttempts`]):
    /// every frame starts at [`RowAttempts::Stock`], and the first
    /// matching entry's head sample may flip it to
    /// [`RowAttempts::Light`] (see [`Self::resolve_row_attempts`]).
    row_attempts: RowAttempts,
    /// The pending attempts verdict, armed by [`Self::apply_level`] when
    /// the level's strategy is a row row; taken by the frame's first
    /// matching entry.
    row_attempts_pending: Option<Level>,
    /// The deep ladder rows' effort verdict (levels 16-22, see
    /// [`DeepEffort`]): every frame starts at [`DeepEffort::Stock`], and
    /// the first matching entry's head sample may flip it to
    /// [`DeepEffort::Narrow`] (see [`Self::resolve_deep_effort`]).
    deep_effort: DeepEffort,
    /// The pending deep-row verdict, armed by [`Self::apply_level`] when
    /// the level is a deep ladder row; taken by the frame's first
    /// matching entry.
    deep_effort_pending: Option<Level>,
    /// The balanced row's storage verdict (row 9, see [`BalancedStore`]):
    /// every frame starts at [`BalancedStore::Chain`], and a
    /// frame-continuous entry point whose head sample reads wide may flip
    /// it before the first block parses (see
    /// [`Self::consider_balanced_store`]).
    bal_store: BalancedStore,
    /// The btlazy2 ladder rows' domain verdict (rows 13-15, see
    /// [`BtDomain`]): every frame starts at [`BtDomain::Far`], and the
    /// first matching entry's head sample may flip it to
    /// [`BtDomain::Near`], [`BtDomain::Dense`] or
    /// [`BtDomain::DenseCompare`] (see
    /// [`Self::resolve_bt_domain`]). MT jobs and dictionary frames never
    /// resolve one, so they keep the default class and cannot inherit
    /// another frame's parse.
    bt_domain: BtDomain,
    /// The pending domain verdict, armed by [`Self::apply_level`] on a
    /// btlazy2 ladder row; taken by the frame's first matching entry.
    bt_domain_pending: Option<Level>,
    /// The opt rows' MT strip tree-fill bound (see [`OptStripFill`] and
    /// [`Self::opt_strip_fill`]): the frame's head verdict, pinned by
    /// [`Self::set_opt_strip_fill`] before the first job. Frame-continuous
    /// parses keep the ring, which no strip prefill reads.
    opt_strip_fill: OptStripFill,
    /// LDM arming context (see [`LdmArming`]); applied inside
    /// [`Self::apply_level`]'s size gate, so entry points set it before
    /// `reset`.
    ldm_arming: LdmArming,
    /// Explicit LDM switch (see [`crate::LdmMode`]): `Auto` leaves the
    /// arming policy to [`Self::ldm_arming`] and the row; `Enable`/`Disable`
    /// force the size gate and stand the fast rows' window widening down.
    /// Entry points re-declare it before `reset`; every state take
    /// (`reset_slice_state`) restores `Auto`, so pooled drivers carry no
    /// residue into paths that never set it (the mt jobs).
    ldm_mode: crate::LdmMode,
    /// Cold-start DUBT head lifecycle (see [`HeadPhase`]).
    dubt_head: HeadPhase,
    /// Cold-head probe-step phase for the btlazy2 rows (see
    /// [`BtStepPhase`]).
    bt_step: BtStepPhase,

    /// The btlazy rows' compare-form verdict (see [`LongCompare`]):
    /// frame rows arm `Long` by parse feedback (an emitted match of
    /// `LONG_COMPARE_ML` bytes), jobs start there. Re-derived with the
    /// arming context; never shapes output (both compare forms are pure
    /// window functions).
    long_compare: LongCompare,
    /// The btlazy rows' repcode-probe verdict (see [`btlazy::RepProbes`]):
    /// starts `Full` per frame, flips on the per-block evidence the
    /// bridge folds below.
    rep_probes: RepProbes,
    /// Live reach-probe accumulator while a donating entry point runs the
    /// frame's own keep-side blocks as the probe's keep measurement (see
    /// [`super::reach_probe`]); `None` on every other path, so the
    /// accumulation itself costs one branch per block.
    probe_stats: Option<alloc::boxed::Box<ProbeStats>>,
    /// The DUBT tables carry a previous frame's positions and must be
    /// zeroed before this frame's first search (their u32 entries carry no
    /// coordinate origin). Set at `reset`, consumed at the first btlazy
    /// block that searches: a frame of RLE/raw blocks never touches the
    /// tables, so it never pays the clear.
    dubt_stale: bool,
    /// Gear-hash long-distance matcher state for chain rows with
    /// [`LevelParams::ldm`] (see [`super::ldm`]); `None` elsewhere.
    ldm: Option<LdmState>,
    /// Frame-level LDM split cache for one armed stream job's stock strip
    /// prefill (see [`super::ldm::LdmSplitCache`]): set by the stream core
    /// around the job's parse and cleared before the state returns to its
    /// pool; `None` on every other path.
    #[cfg(feature = "std")]
    ldm_splits: Option<alloc::sync::Arc<super::ldm::LdmSplitCache>>,
    /// Absolute frame offset of the armed job's window view index 0.
    #[cfg(feature = "std")]
    ldm_splits_abs_base: u64,
    /// The alphabet gate's parking spot for [`Self::ldm`]: the state is
    /// disabled for the frame, not dropped — a pooled state on a
    /// low-alphabet shape once re-allocated the table on every frame.
    ldm_parked: Option<LdmState>,
    /// Long-distance candidates of the block being scanned (regenerated
    /// per block by [`Self::ldm_generate`]).
    ldm_seqs: Vec<LdmSeq>,
    /// The serial feed's published candidates for the job being scanned
    /// (see `mt::compress_slice_mt`): when present, [`Self::ldm_generate`]
    /// slices this instead of running the parked own-state restart, and
    /// the opt parse's far-class domain widening keys on it. Owned per
    /// job; `reset` clears it, so a pooled driver never carries another
    /// job's candidates.
    ldm_feed: Option<Vec<LdmSeq>>,
    /// Scan-transient segment cursor of the armed fast rows: the first
    /// unconsumed candidate of `ldm_seqs`. Memory-resident by design (see
    /// `start_matching_fast`), written at each scan entry and consumed at
    /// its exit, never live across blocks.
    ldm_i: usize,
    /// Scan-transient armed flag of the same scans: whether any candidate
    /// was emitted wholesale. Same lifetime discipline as `ldm_i`.
    ldm_won: bool,
    /// Consecutive winless scanned blocks past the reach horizon (see
    /// [`LDM_QUIET`]); counts toward the shutoff latch.
    ldm_quiet: u8,
    /// Shutoff: generation stops after [`LDM_QUIET`] quiet blocks and
    /// drops to one canary block per [`LDM_CANARY`] — shapes whose repeats
    /// all sit inside the chain's domain never pay the full split pass
    /// again, and a canary that finds the far class revives it. Reset per
    /// frame and job.
    ldm_dead: bool,
    /// Blocks since the last canary while shut off.
    ldm_canary: u8,
    /// Whether the mid-size population's alphabet gate already ran (once
    /// per frame, at the first parsed or filled block).
    ldm_checked: bool,
    /// A run of gated blocks left the LDM fill pending (see
    /// [`Self::ldm_fill_through`]): the run needs no candidates until a
    /// scan, and an incompressible run that never reaches one needs no
    /// indexing at all.
    ldm_deferred: bool,
    /// Set by [`Self::prefill_window`]: this driver parses job strips (or a
    /// dictionary prefill), not a frame-continuous stream. Gates the opt
    /// fill-lag clamp, whose output-neutrality is proven for
    /// frame-continuous parses only (a job-restart parse measurably used
    /// the lagged region's candidates).
    strip_parse: bool,
    /// A job strip prefill whose table half and seed scan wait for the
    /// job's first table-touching block (see [`DeferredStrip`]): set by
    /// [`Self::prefill_job_strip`], consumed by [`Self::flush_deferred_strip`].
    deferred_strip: Option<DeferredStrip>,
    /// Dictionary frame on a chain or dfast row ([`Self::load_dictionary`]):
    /// the parse switches to libzstd's small-table dict-row semantics — chain
    /// rows take the 4-byte hash width, accept bar 4, no offset-pays gate,
    /// deeper walk; dfast rows take the 4-byte short-hash width (the long
    /// probe stays 8-byte). Cleared by [`Self::reset`]; a no-dict frame never
    /// touches it.
    dict_row: bool,
    /// Whether dictionary content precedes the frame's data
    /// ([`Self::load_dictionary`] sets it, the seed image restores it,
    /// `reset` and non-empty strip prefills clear it). libzstd never runs
    /// `ZSTD_initStats_ultra` on such a frame, so the ultra seed parse
    /// stands down (see `opt::run_block`).
    dict_prefix: bool,
    /// A dictionary frame ([`Self::load_dictionary`] sets it, [`Self::reset`]
    /// clears it). The row band's frame head verdicts sample the frame's own
    /// bytes, which a dictionary frame's window leads with dictionary
    /// content, so those frames keep the stock rows.
    dict_frame: bool,
    /// Armed deep-offset ramp for the current job ([`RampGate`]); OFF on
    /// every single-job path.
    ramp: RampGate,
    /// Chain-scan catch-up cursor for dictionary rows (libzstd's
    /// `nextToUpdate`): the first position the next probe's catch-up fill
    /// has not inserted. `u64::MAX` disables the fill — the no-dict rows
    /// keep their tuned sparse insert grid (byte-load-bearing output).
    chain_filled: u64,
}

/// Borrowed window for the slice-compression path. The caller guarantees the
/// buffer stays alive and unmodified until the matcher is reset or dropped;
/// only the single thread that called `adopt_window` touches it.
struct ExtWindow {
    data: *const u8,
    len: usize,
}

// SAFETY: the `ExtWindow` pointer never escapes the matcher, and the
// compress_slice entry points keep the borrowed buffer on the same thread's
// stack for the whole call.
unsafe impl Send for MatchGeneratorDriver {}

#[cfg(feature = "std")]
use super::ldm::LdmSnapshot;

/// Payload ceiling for the small-dictionary strategy swap (libzstd's
/// <= 16 KiB clevels table boundary, keyed on the payload alone on the
/// loadDictionary route — see `load_dictionary`).
const SMALL_DICT_PAYLOAD_MAX: u64 = 16 * 1024;
/// Span ceiling for the dict-row parse semantics (payload + dict, the
/// shape's `len` — see `load_dictionary`): libzstd keys its small-input
/// clevels tables by rSize = srcSize + dictSize on the loadDictionary
/// route (`ZSTD_getCParamRowSize`), and above its largest boundary
/// (256 KB) every row is stock — the large table's lazy rows are
/// searchLength 5 with stock search budgets, no dict adjustments. A
/// frame whose known span passes the ceiling disarms the dict-row
/// width/accept-bar semantics the same way (the x8 chain walk budget
/// stays armed at every dict span — see `load_dictionary`).
const DICT_ROW_SPAN_MAX: u64 = 256 * 1024;
/// Hash log of the <= 16 KiB table's chain rows, R12 geometry: the table's
/// H14 dilutes 4-byte candidate classes once the dictionary's content and
/// the payload share one table (~20 KiB of positions over 16 KiB of
/// buckets — hot 4-grams bury their older dict twins past any walk depth;
/// H15/H16 measure byte-identical, H14 loses ~11 B on the fixture).
const SMALL_DICT_HASH_LOG: u32 = 15;
/// Chain ring log of the same rows, R12 geometry: the ring must cover the
/// dict content plus the payload (up to 32 KiB — exactly C15). At the
/// table's C14 the payload's inserts alias the dict head's chain slots and
/// sever every walk into it (libzstd never runs this shape: its chainLog
/// clamps through `ZSTD_dictAndWindowLog`, and the CDict route keeps the
/// dict in its own match state).
const SMALL_DICT_CHAIN_LOG: u32 = 15;
/// Smallest largest prefix strip that engages the shared prefix fill;
/// below it the tail jobs' own parallel fills are the cheaper schedule.
#[cfg(feature = "std")]
pub(crate) const SPF_MIN_PREFIX: u64 = 8 * 1024 * 1024;
/// Shared-prefix-fill segment length: the soft bound between build polls
/// and the slack past the target boundary a segment may run while
/// searching for the next exact (batch-freeze) boundary.
#[cfg(feature = "std")]
pub(crate) const SPF_SEG: u64 = 1024 * 1024;

/// Roll bar for the chain heads' coordinate epoch (`head_origin`): the
/// u64-domain entry resolve needs a live entry's `pos + origin + 1` below
/// 2^32, so once the entry value a scan or strip fill would write
/// approaches the bar, the epoch rolls (clear + floor-relative restart;
/// see [`MatchGeneratorDriver::chain_epoch_roll`]). The half-GiB margin
/// below 2^32 covers the block extent, window and strip-fill slack that
/// can pass between the per-block trigger checks.
const CHAIN_EPOCH_ROLL: i64 = (1 << 32) - (1 << 29);

/// Span of one fast/dfast position epoch (`fast_shift`): the rebased
/// coordinates of a live entry and a scanning position must stay within
/// 2^32 of each other, and every strategy on these tables caps its
/// match window far below the half-span headroom this leaves (the
/// widest armed reach is 4 MiB). Advancing past it is one table clear
/// per ~2 GiB of frame, so the epoch never costs a reachable candidate
/// (entries older than the clear are already beyond every reach).
pub(super) const FAST_EPOCH_SPAN: u64 = 1 << 31;

/// Largest dictionary-frame span (`dict + payload`, the seeding shape's
/// length) that takes the fast/dfast attached-table representation. The
/// payload table entries carry a per-frame generation bias (see
/// [`MatchGeneratorDriver::payload_tag`]) in the packed u32 position
/// domain, so the tag plus the frame's written positions must stay below
/// 2^32; bounding the span leaves room for the bias history and keeps the
/// copy-elision to the small-payload cells whose per-call table copy
/// dominates. Frames past the bound keep the seed-image table copy.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(super) const ATTACH_SPAN_MAX: u64 = 16 * 1024 * 1024;

/// Largest dictionary-frame payload that takes the attached representation,
/// per table family: the copy it removes is the table's fixed size (the
/// fast head 128 KiB, dfast's pair 768 KiB at the small-payload rows) while
/// the dual-state probe pays an extra stale-slot dictionary read per payload
/// probe, so past this band the parse dominates and the copied seed image
/// stays faster. Measured rows behind the two bars: fast is flat at 8 KiB
/// (json -5%, text flat) and regresses +2-4% at 16 KiB; dfast saves -62% at
/// 4 KiB, -50% at 8 KiB json (-41% text), -29% at 16 KiB json (-16% text)
/// and -11% at 32 KiB json, and regresses ~+7% on text at 64 KiB.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(super) const ATTACH_PAYLOAD_MAX_FAST: u64 = 8 * 1024;
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(super) const ATTACH_PAYLOAD_MAX_DFAST: u64 = 32 * 1024;

/// Captured strip-fill state of a [`MatchGeneratorDriver`] (the streaming
/// core's shared prefix fill): the chain row's head/chain grid tables plus
/// the LDM fill state after a fill covering `[base, base + upto)` —
/// `upto` an LDM batch-freeze point, the one boundary kind where a fill
/// may be split and resumed exactly (see `LdmState::fill_to_freeze`).
/// Tail jobs whose strip extends the same prefix adopt it via
/// [`MatchGeneratorDriver::adopt_strip_snapshot`] instead of re-running
/// the whole strip fill.
#[cfg(feature = "std")]
pub(crate) struct StripSnapshot {
    /// The fused head+chain buffer with its split (the pair moves as one;
    /// see [`HeadTables`]).
    tables: HeadTables,
    ldm: Option<LdmSnapshot>,
    /// The builder's head coordinate origin: the adopted entries resolve
    /// against it, so the adopter must take it with the tables (its own
    /// origin is unrelated history).
    origin: u64,
    /// Absolute stream offset the fill covered.
    upto: u64,
}

/// The row family's packed entry table plus its per-row cycling heads: the
/// pair a shared-strip prefix snapshot carries and an adopter returns for
/// the build's next snapshot copy.
#[cfg(feature = "std")]
pub(crate) struct RowStripTables {
    tables: HeadTables,
    row_heads: Vec<u8>,
}

/// The reach-band shared strip's captured build state: the row family's
/// packed entry table plus its per-row cycling heads after a grid fill of
/// `[0, upto)`. The 24-bit wrap resolves an entry written at any
/// frame-absolute position exactly for every in-window candidate — the
/// +1 packing bias and the tag byte cancel mod 2^24, so the distance
/// arithmetic needs no per-job coordinate domain — and entries beyond a
/// job's window alias to wrapped in-window positions the byte verify
/// rejects or accepts as real matches, the same class the
/// frame-continuous row parse runs under past 2^24.
///
/// A prefix snapshot ending at a job's start holds that job's near
/// history as its newest entries per row, so the adopter takes the table
/// as it stands: the stock-strip replay the whole-union snapshot needed
/// has nothing to repair.
#[cfg(feature = "std")]
pub(crate) struct RowSharedStrip {
    tables: RowStripTables,
    /// Absolute prefix length the fill covered (a job-boundary start).
    upto: u64,
}

/// Pool for the shared row strip's publication: the calling thread runs the
/// union build only once an adopter reaches its first table-touching block,
/// so an all-gated frame pays neither the build nor the per-adopter clone
/// and LDM ingest. The build fills in job-boundary segments and publishes a
/// prefix snapshot at each boundary, so each adopter starts as soon as its
/// own prefix is indexed instead of waiting for the whole union.
#[cfg(feature = "std")]
pub(crate) struct SharedStripPublish {
    /// Published prefix snapshots and returned spare tables, in one queue:
    /// each snapshot's boundary serves one job and is removed when that
    /// adopter takes it.
    pub(crate) published: Vec<SharedStripEntry>,
    /// Set by the first adopter that reaches a table-touching block.
    pub(crate) demanded: bool,
    /// Set when the build panicked or the pool is unwinding: adopters run the
    /// stock per-job strip fill instead.
    pub(crate) aborted: bool,
    /// Adopters that finished without touching a table.
    pub(crate) finished: usize,
    /// Total adopter jobs (every job after job zero).
    pub(crate) adopters: usize,
}

/// One item in the shared row strip's publication queue.
#[cfg(feature = "std")]
pub(crate) enum SharedStripEntry {
    /// A prefix snapshot at a job boundary, waiting for its adopter.
    Snapshot(RowSharedStrip),
    /// Tables returned by an adopter, reused for a later snapshot: the
    /// builder copies into a resident mapping instead of allocating,
    /// first-touching and unmapping a fresh hugepage buffer at every boundary.
    Spare(RowStripTables),
}

/// The pool slot a caller-side build panic parks in (see
/// `mt::run_caller_builds`).
#[cfg(feature = "std")]
pub(crate) type PoisonSlot = std::sync::Mutex<Option<alloc::boxed::Box<dyn core::any::Any + Send>>>;

/// One adopter's handle on the shared row strip's publication.
#[cfg(feature = "std")]
#[derive(Clone, Copy)]
pub(crate) struct SharedRowStripGate<'a> {
    pub(crate) share: &'a crate::common::monitor::Monitor<SharedStripPublish>,
    pub(crate) poison: &'a PoisonSlot,
}

#[cfg(feature = "std")]
impl SharedRowStripGate<'_> {
    /// Demand the build and wait for the prefix snapshot covering `upto`
    /// (the job's own start). `None` when the frame is already unwinding:
    /// the caller then runs the stock strip fill, whose bytes are discarded
    /// with the frame while the ordered assembly drains.
    fn demand(&self, upto: u64) -> Option<RowSharedStrip> {
        let mut g = self.share.lock();
        loop {
            if let Some(i) = g
                .published
                .iter()
                .position(|e| matches!(e, SharedStripEntry::Snapshot(s) if s.upto == upto))
            {
                return match g.published.swap_remove(i) {
                    SharedStripEntry::Snapshot(s) => Some(s),
                    SharedStripEntry::Spare(_) => unreachable!(),
                };
            }
            if g.aborted {
                #[cfg(test)]
                crate::encoding::mt::note_poison_wake();
                return None;
            }
            if !g.demanded {
                g.demanded = true;
                self.share.notify_all();
            }
            if self.poison.lock().unwrap().is_some() {
                #[cfg(test)]
                crate::encoding::mt::note_poison_wake();
                return None;
            }
            g = self.share.wait(g);
        }
    }

    /// Record one adopter that ended without touching a table.
    fn finish_without_demand(&self) {
        let mut g = self.share.lock();
        g.finished += 1;
        let all = g.finished >= g.adopters;
        drop(g);
        if all {
            self.share.notify_all();
        }
    }
}

/// Whether the calling thread must run the shared row-strip build: waits for
/// an adopter demand, for every adopter to finish without one, or for the pool
/// poison. `false` marks the gate aborted so a later demander falls back.
#[cfg(feature = "std")]
pub(crate) fn await_shared_strip_demand(
    share: &crate::common::monitor::Monitor<SharedStripPublish>,
    poison: &PoisonSlot,
) -> bool {
    let mut g = share.lock();
    loop {
        if g.aborted {
            return false;
        }
        if poison.lock().unwrap().is_some() {
            g.aborted = true;
            drop(g);
            share.notify_all();
            return false;
        }
        if g.demanded {
            return true;
        }
        if g.finished >= g.adopters {
            return false;
        }
        g = share.wait(g);
    }
}

/// Publish the prefix snapshot covering `[0, upto)`: the builder copies its
/// live row tables into an adopter-returned spare when one waits in the
/// queue, else into a fresh buffer, then hands the snapshot to the adopter
/// waiting on this boundary.
#[cfg(feature = "std")]
pub(crate) fn publish_row_strip_snapshot(
    matcher: &MatchGeneratorDriver,
    share: &crate::common::monitor::Monitor<SharedStripPublish>,
    upto: u64,
) {
    let mut g = share.lock();
    let spare = g
        .published
        .iter()
        .position(|e| matches!(e, SharedStripEntry::Spare(_)))
        .map(|i| match g.published.swap_remove(i) {
            SharedStripEntry::Spare(s) => s,
            SharedStripEntry::Snapshot(_) => unreachable!(),
        });
    drop(g);
    let snapshot = matcher.row_strip_snapshot(upto, spare);
    let mut g = share.lock();
    g.published.push(SharedStripEntry::Snapshot(snapshot));
    drop(g);
    share.notify_all();
}

/// [`publish_row_strip_snapshot`] at the last boundary: the builder has no
/// later segment to fill, so its live tables move into the snapshot and a
/// waiting matching spare becomes the builder's resident pair instead of
/// paying one copy.
#[cfg(feature = "std")]
pub(crate) fn publish_row_strip_snapshot_move(
    matcher: &mut MatchGeneratorDriver,
    share: &crate::common::monitor::Monitor<SharedStripPublish>,
    upto: u64,
) {
    let mut g = share.lock();
    let spare = g
        .published
        .iter()
        .position(|e| matches!(e, SharedStripEntry::Spare(_)))
        .map(|i| match g.published.swap_remove(i) {
            SharedStripEntry::Spare(s) => s,
            SharedStripEntry::Snapshot(_) => unreachable!(),
        });
    drop(g);
    let snapshot = matcher.row_strip_snapshot_move(upto, spare);
    let mut g = share.lock();
    g.published.push(SharedStripEntry::Snapshot(snapshot));
    drop(g);
    share.notify_all();
}

/// Captured LDM fill state for a shared prefix fill: the LDM table after a
/// sequential fill of `[0, upto)` stopped at a batch-freeze point. Two
/// builds publish it, the windowed capture band's publisher and the stream
/// finish tail's shared prefix fill; a job adopts it and continues the
/// fill to its own start — and the adoption is byte-invariant in `upto`
/// while `upto` sits at or above the job's window base: a freeze-point
/// continuation is exact, so restoring any covering snapshot and filling
/// the remainder produces the same table as the from-scratch fill of
/// `[0, start)`. An adoption below the window base re-arms there, and the
/// re-armed buckets' insert phase then depends on `upto` (see
/// [`MatchGeneratorDriver::windowed_ldm_prefill`]), so the adopter side
/// pins each job to a snapshot that covers its base — which one is a
/// lattice pick, never claim timing.
#[cfg(feature = "std")]
pub(crate) struct LdmPrefixSnapshot {
    pub(super) ldm: LdmSnapshot,
    /// Absolute stream offset the fill covered (the freeze point).
    pub(crate) upto: u64,
}

/// Cached dictionary prefix fill for the small-src BtLazy dictionary
/// frames (see [`MatchGeneratorDriver::adopt_dict_btlazy_fill`]): the
/// seeding skips the tree capture for those shapes because the tree hash
/// width is screened over dictionary plus block, so the frame fills the
/// `[0, keep - HASH_READ)` prefix once per width and caches the tables
/// here; later frames with the same width adopt the cached fill instead of
/// re-indexing the dictionary.
#[cfg(feature = "std")]
pub(super) struct BtlazyDictFill {
    /// Tree hash width the prefix was filled with (the screen's 4 or the
    /// row's searchLength).
    mls: usize,
    /// Fill bound (the dictionary length minus [`HASH_READ`]).
    target: usize,
    /// The filled DUBT head table and tree ring.
    table: Vec<u32>,
    bt: Vec<u32>,
}

#[cfg(feature = "std")]
impl BtlazyDictFill {
    /// Whether this fill covers `(mls, target)` over tables of the given
    /// geometry.
    fn covers(&self, mls: usize, target: usize, table_len: usize, bt_len: usize) -> bool {
        self.mls == mls
            && self.target == target
            && self.table.len() == table_len
            && self.bt.len() == bt_len
    }
}

/// Cached dictionary-prefix sample bitmaps for the small-band alphabet
/// screen (see [`MatchGeneratorDriver::win_small_wide`]): the two strided
/// scans over the dictionary content are computed once per window length
/// and frame calls fold only the payload tail's samples onto them.
#[cfg(feature = "std")]
#[derive(Clone, Copy)]
struct DictScreenEntry {
    win_len: usize,
    words128: [u64; 4],
    words512: [u64; 4],
}

#[cfg(feature = "std")]
impl DictScreenEntry {
    const EMPTY: Self = Self {
        win_len: usize::MAX,
        words128: [0; 4],
        words512: [0; 4],
    };
}

#[cfg(feature = "std")]
const DICT_SCREEN_SLOTS: usize = 4;

/// Captured post-seed state of a [`MatchGeneratorDriver`] for the
/// dictionary re-seed image cache (see `super::dictionary`): everything a
/// `reset` + `load_dictionary` pair leaves behind, in the canonical form a
/// FRESH driver holds after the same seeding (the capture sites
/// canonicalize the few lazy caches first -- see
/// [`MatchGeneratorDriver::canonicalize_for_seed_capture`]). Restore is a
/// full overwrite of the same set, in place, so a restored driver parses
/// exactly like a freshly seeded one.
///
/// The tree families' tables (`opt_table`/`bt`/`hash3`, `dubt_table`/
/// `dubt_bt`) ARE captured since R58: the seeding eagerly fills them over
/// the dictionary content (see
/// [`MatchGeneratorDriver::seed_fill_dictionary_tree`]) after
/// canonicalizing them (and the opt coordinate origin) to zero, so the
/// captured bytes are a pure function of the cache key and a restore
/// replaces the first searching block's random-access tree fill with one
/// sequential copy. The skip shapes that keep the lazy fill (opt rows with
/// dictionary content beyond the stock search domain, btlazy rows on
/// small-src shapes) capture whatever the seeding left: pooled residue,
/// which the frame retires exactly as R57 did -- the opt entries through
/// the coordinate origin advance the restore re-runs over the live
/// residue (`opt_origin += pos + 1`, reset's own move; the captured value
/// would rewind below the entries written since the capture), the DUBT
/// ring behind heads the deferred `dubt_stale` clear zeroes.
///
/// The fast/dfast attached form (see [`dict_attach_ok`]) captures the
/// dictionary-filled table once as a read-only `Arc` in `attach` instead of
/// in `tables`: a restore re-attaches it beside the frame's own payload
/// table, whose entries are tagged with `MatchGeneratorDriver::payload_tag`;
/// the restore advances the tag past every position the previous frame wrote
/// so the stale payload entries fall back to the dictionary table without a
/// copy. The payload table itself is not captured; a plain reset materializes
/// the exact single-tree state by merging the live payload entries over the
/// attached dictionary table.
///
/// Deliberately NOT captured, each with its neutrality argument:
/// - `shape`: the seeding's every shape-derived decision is the cache key's `DictSeedKey` half, so
///   the image carries no shape of its own; the restore leaves the live shape in place and
///   `seed_with_cache` sets the current call's around it (mid-frame shape readers -- the reach
///   probe's re-entry -- must see this call's shape, not the capturing call's).
/// - the chain ring beyond the dictionary's positions: those slots keep the previous frame's links
///   (a fresh state holds zeros there), but a chain walk only ever reads the link slot of an
///   INSERTED position -- every insert writes its own slot first -- and the dict fill rebuilds
///   every head, so stale slots are unreachable state.
/// - `opt_scratch`, `lazy_scratch`: per-block DP/candidate scratch, written before read.
/// - `probe_stats`, `small_wide`/`small_wide_key`: restored to the fresh form (`None`); the
///   verdicts are recomputed lazily over identical bytes.
/// - `ldm_seqs`: restored empty (regenerated per block).
/// - `ldm_parked`: parking only; its content is stale-cleared before any read when `apply_level`
///   swaps it in.
/// - `win` beyond `pos`: never read below `pos`; `ext`: `None` after seeding. `slice_size`/`win`
///   capacity: the image is only ever restored into the very state it was captured on (the cache
///   slot rides the state), so allocation identity is preserved by construction. The content copy
///   itself is skipped when the live window's `win_gen` still matches the captured token (see
///   [`MatchGeneratorDriver::win_gen`]), since the pooled dictionary state then still holds the
///   captured prefix bytes.
// The bool set mirrors the driver's own sticky-flag family (see its
// `struct_excessive_bools` note): independent latches with distinct
// clear points, not one state machine.
#[cfg(feature = "std")]
#[allow(clippy::struct_excessive_bools)]
pub struct DriverSeedImage {
    /// Seeded window content, `win[..pos]` at capture time.
    win: Vec<u8>,
    /// The driver's window identity token at capture (see
    /// [`MatchGeneratorDriver::win_gen`]): a restore skips the content
    /// copy when the live window still carries this token.
    win_gen: u64,
    /// The fused head/second/row table (`tables[..]`) with its `second`
    /// split; empty for the opt/btlazy rows (their seeding writes none of
    /// it -- see the type doc) and for the fast/dfast attached form (the
    /// read-only dictionary half lives in `attach` instead).
    tables: Vec<u32>,
    second: usize,
    /// Read-only dictionary-side match tables for the fast/dfast attached
    /// form: the seeding's dictionary-filled table held in an `Arc`, so a
    /// restore re-attaches it beside the frame's own payload table instead
    /// of copying it back into `tables`.
    attach: Option<alloc::sync::Arc<DictMatchTables>>,
    row_heads: Vec<u8>,
    probe: Vec<u32>,
    /// The driver's gate-probe identity token at capture (see
    /// [`MatchGeneratorDriver::probe_gen`]): a restore skips the table
    /// copy when the live table still carries this token.
    probe_gen: u64,
    /// The opt family's filled tree tables (see the type doc); empty
    /// outside the family or on the lazy-fill skip shapes.
    opt_table: Vec<u32>,
    bt: Vec<u32>,
    hash3: Vec<u32>,
    /// The btlazy family's filled tables, same contract.
    dubt_table: Vec<u32>,
    dubt_bt: Vec<u32>,
    /// Active LDM state after the dict fill, `None` when the row left LDM
    /// disarmed; `ldm_stale` marks the fill-skipped form (a restart with
    /// the clear deferred -- table content dead).
    ldm: Option<LdmSnapshot>,
    ldm_stale: bool,
    // Scalar block, restored verbatim.
    win_base: u64,
    pos: u64,
    block_end: u64,
    anchor: u64,
    block_start: u64,
    next_update: u64,
    gap_start: u64,
    opt_origin: u64,
    head_origin: u64,
    fast_shift: u64,
    miss_count: usize,
    covered_fill: CoveredFill,
    scan_density: ScanDensity,
    params: LevelParams,
    rep: [u32; 3],
    rep_pending: u8,
    lit_lens: [u8; 256],
    seed_offset: u32,
    seed_hits: u8,
    seed_budget: u32,
    reach_choice: ReachChoice,
    small_src_row: SmallSrcRow,
    row_attempts: RowAttempts,
    deep_effort: DeepEffort,
    ldm_arming: LdmArming,
    ldm_mode: crate::LdmMode,
    dubt_head: HeadPhase,
    bt_step: BtStepPhase,

    long_compare: LongCompare,
    rep_probes: RepProbes,
    dubt_stale: bool,
    ldm_quiet: u8,
    ldm_dead: bool,
    ldm_canary: u8,
    ldm_checked: bool,
    strip_parse: bool,
    dict_row: bool,
    dict_prefix: bool,
    gate_hold: bool,
    ramp: RampGate,
    chain_filled: u64,
    opt_state: OptState,
}

/// The dictionary seeding's shape-derived decisions: the shape half of the
/// seed-image cache's key (`dictionary::SeedCache`). [`dict_seed_key`]
/// resolves `(level, shape, LDM mode, dict length)` through the same
/// arithmetic `apply_level` and `load_dictionary` run, so two shapes with
/// equal keys seed byte-identical state whatever their exact lengths —
/// every length read in the seeding funnels through the resolved table
/// geometry (the clamp and the LDM length bars), the dict-row span classes,
/// the small-dict row swap and the literals-stream class held here. The
/// image restores none of the shape itself: the live call's shape is set
/// around the restore, and its seeding-relevant content is exactly this
/// key.
#[cfg(feature = "std")]
#[derive(Clone, PartialEq)]
pub struct DictSeedKey {
    params: LevelParams,
    dict_row: bool,
    /// Whether the fast/dfast attached-table representation applies (see
    /// [`dict_attach_ok`]): part of the key because a capture under one
    /// representation can only restore under the same one.
    attach_ok: bool,
    lit_streams: LitStreams,
}

#[cfg(feature = "std")]
impl DictSeedKey {
    pub(crate) fn lit_streams(&self) -> LitStreams {
        self.lit_streams
    }
}

// Diagnostics-only: the params half is opaque (`LevelParams` carries no
// Debug; a class-flip assertion failure names its payload pair, which is
// the input that matters).
#[cfg(feature = "std")]
impl core::fmt::Debug for DictSeedKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DictSeedKey")
            .field("dict_row", &self.dict_row)
            .field("lit_streams", &self.lit_streams)
            .finish_non_exhaustive()
    }
}

/// Resolve [`DictSeedKey`] for a dictionary seeding's inputs. Pure — the
/// matcher's own state never enters (the seeding's remaining inputs are
/// forced to the dict-frame determinism at every
/// `dictionary::seed_with_cache` call: the stock row verdicts, the Keep
/// reach, the Frame arming context). [`MatchGeneratorDriver::
/// seed_key_mirror_ok`] pins this arithmetic to what the real seeding left
/// on the driver, debug-asserted at every capture and swept in the tests.
/// `load_dictionary`'s mid-band dictionary row for the opt family: on a
/// known payload above the small-band swap, inside the armed span, the
/// non-ultra (btopt) rows follow libzstd's srcSize columns, which run
/// levels 16-17 as btultra — parser min match and hash width 3 plus the
/// fractional-price model — while the row's geometry stays stock. Shared
/// by the seeding and the seed-key mirror so the two cannot drift.
fn midband_dict_opt_row(strategy: &mut Strategy) {
    if !matches!(strategy, Strategy::Opt(knobs) if !knobs.ultra) {
        return;
    }
    let Strategy::Opt(knobs) = strategy else {
        unreachable!("the guard pinned the variant")
    };
    knobs.min_match = 3;
    knobs.mls = 3;
    knobs.ultra = true;
}

#[cfg(feature = "std")]
pub(crate) fn dict_seed_key(
    level: Level,
    shape: InputShape,
    ldm: crate::LdmMode,
    dict_len: u64,
) -> DictSeedKey {
    // `apply_level`'s resolution: the stock verdicts resolve the row, the
    // Keep reach takes no shrink replacement, and the LDM switch runs its
    // fast/dfast window split under the length bars (the lift only raises
    // an AUTO window — a forced windowLog stands it down).
    // `load_dictionary` resolves the extended class-swap band (5-8,
    // 11-17) to the ladder row on dictionary frames; mirror the starting
    // verdict so the projection stays the frame's own decision path.
    let base_row = if shape.len.is_some_and(|n| n <= SMALL_SRC_MAX)
        && small_src_class_plain_only(level.as_i32())
    {
        SmallSrcRow::Stock
    } else {
        SmallSrcRow::Btlazy
    };
    let mut params = params_for_row(
        level,
        shape,
        base_row,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    match ldm {
        crate::LdmMode::Auto => {},
        crate::LdmMode::Disable => params.ldm = false,
        crate::LdmMode::Enable => params.ldm = true,
    }
    if params.ldm && matches!(params.strategy, Strategy::Fast | Strategy::Dfast(_)) {
        match ldm {
            crate::LdmMode::Enable => {
                // The stock query carries the same starting verdict the
                // real path's `self.small_src_row` holds at its own Enable
                // arm (the stand-down's Stock at the plain-only levels,
                // the Btlazy default elsewhere): the class swap's level-4
                // arm changes the queried row's window at <= 16 KiB, so a
                // hard-coded Btlazy would drift the projection there.
                let stock = params_for_row(
                    level,
                    InputShape {
                        len: shape.len,
                        window_log: None,
                    },
                    base_row,
                    RowAttempts::Stock,
                    BalancedStore::Chain,
                    BtDomain::Far,
                    DeepEffort::Stock,
                )
                .window
                .next_power_of_two();
                if stock < params.window {
                    params.chain_reach = Some(stock);
                }
            },
            crate::LdmMode::Auto
                if shape.window_log.is_none()
                    && params.window < LDM_FULL_WINDOW
                    && matches!(shape.len, Some(n) if n >= LDM_FULL_WINDOW as u64) =>
            {
                params.chain_reach = Some(params.window.next_power_of_two());
                params.window = LDM_FULL_WINDOW;
            },
            _ => {},
        }
    }
    // `load_dictionary`'s row semantics, in its order: the span classes
    // arm the dict-row knobs (the x8 chain-walk budget runs at every span,
    // the width keys on the armed one), then the small-payload row swap
    // replaces the geometry wholesale.
    let dict_rows_armed = match shape.len {
        Some(span) => span <= DICT_ROW_SPAN_MAX,
        None => dict_len + 499 <= DICT_ROW_SPAN_MAX,
    };
    let mut dict_row = dict_rows_armed
        && matches!(
            params.strategy,
            Strategy::Chain(_) | Strategy::Dfast(_) | Strategy::Row(_)
        );
    if dict_rows_armed && matches!(params.strategy, Strategy::Chain(_) | Strategy::Row(_)) {
        params.min_match = MIN_MATCH as u32;
    }
    if matches!(params.strategy, Strategy::Chain(_)) {
        params.search_depth *= 8;
    }
    let payload = shape.len.map(|n| n.saturating_sub(dict_len));
    if let Some(payload) = payload
        && payload <= SMALL_DICT_PAYLOAD_MAX
        && dict_rows_armed
    {
        match small_dict_row(level.as_i32(), params.window, shape) {
            Some(SmallDictRow::Chain { depth, lazy }) => {
                params.hash_log = SMALL_DICT_HASH_LOG;
                params.strategy = Strategy::Chain(SMALL_DICT_CHAIN_LOG);
                params.search_depth = depth;
                params.lazy_depth = lazy;
                params.min_match = MIN_MATCH as u32;
                dict_row = true;
            },
            Some(SmallDictRow::Opt(row)) => params = row,
            None => {},
        }
    } else if dict_rows_armed && payload.is_some() {
        midband_dict_opt_row(&mut params.strategy);
    }
    let attach_ok = dict_attach_ok(shape, &params, dict_row, dict_len);
    DictSeedKey {
        params,
        dict_row,
        attach_ok,
        lit_streams: LitStreams::for_frame(shape.len),
    }
}

/// Whether a dictionary seeding's resolved shape and params take the
/// fast/dfast attached-table representation (see [`ATTACH_SPAN_MAX`]). A
/// pure function of the seeding's own resolutions, shared by
/// [`dict_seed_key`], the capture, and the mirror gate.
#[cfg(feature = "std")]
fn dict_attach_ok(shape: InputShape, params: &LevelParams, dict_row: bool, dict_len: u64) -> bool {
    let Some(span) = shape.len else {
        return false;
    };
    if span > ATTACH_SPAN_MAX {
        return false;
    }
    let payload = span.saturating_sub(dict_len);
    match params.strategy {
        Strategy::Fast => payload <= ATTACH_PAYLOAD_MAX_FAST,
        // The dfast attached form runs the dictionary-row MM4 body so the
        // dictionary fill's short-table width matches the scan's; it folds
        // the log only when the seeded tables match a full dfast row.
        Strategy::Dfast(_) => dict_row && payload <= ATTACH_PAYLOAD_MAX_DFAST,
        _ => false,
    }
}

/// Resolve the active window (owned or borrowed). A free function so callers
/// can split-borrow `win`/`ext` against `&mut table`.
fn window_slice<'a>(win: &'a [u8], ext: Option<&'a ExtWindow>) -> &'a [u8] {
    match ext {
        None => win,
        // SAFETY: the ExtWindow invariant (caller buffer alive and unchanged
        // until reset) makes this slice valid for as long as the matcher is.
        Some(e) => unsafe { core::slice::from_raw_parts(e.data, e.len) },
    }
}

impl MatchGeneratorDriver {
    /// The window size frames compressed at `level` (and, when known, the
    /// source length) declare in their header; usable without constructing
    /// an instance. Must agree with the matcher's own reset call.
    pub fn window_for_level(level: Level, shape: InputShape) -> u64 {
        params_for(level, shape).window as u64
    }

    /// The opt family's tree-filled share of a job strip: one ring's worth
    /// (`1 << bt_log` positions), because the ring is keyed by the
    /// absolute position's low bits — the strip's tail rewrites the head's
    /// slots once the fill passes the ring, and filling less than the ring
    /// drops its oldest candidates. The strip tree-fill is the tier's
    /// largest per-job cost (40-73% of summed job time across shapes; see
    /// dev/perf), so the non-ultra rows stop at the ring; their strips are
    /// the reach, one or two rings wide. A head without far twins keeps the
    /// stock half reach instead: its repeats live inside the row's own
    /// reach, and the ring's extra fill then buys wall, not candidates
    /// ([`OptStripFill`]). The LDM table inside the prefill still ingests
    /// the whole strip (the far class's server on armed frames). Ultra
    /// keeps the full domain — the density flagship's row, C's btultra2
    /// parity.
    /// The frame-level [`Self::opt_tree_strip`] over the resolved shape and
    /// fill verdict (the opt rows' pinned-grid key reads the same strip).
    #[cfg(feature = "std")]
    pub(crate) fn opt_tree_strip_for(level: Level, shape: InputShape, fill: OptStripFill) -> u64 {
        Self::opt_tree_strip(&params_for(level, shape), fill)
    }

    #[cfg(feature = "std")]
    fn opt_tree_strip(p: &LevelParams, fill: OptStripFill) -> u64 {
        let reach = p.chain_reach.unwrap_or(p.window) as u64;
        match p.strategy {
            Strategy::Opt(knobs) if !knobs.ultra => match fill {
                OptStripFill::Ring => reach.min(1 << knobs.bt_log),
                OptStripFill::HalfReach => reach / 2,
            },
            _ => reach,
        }
    }

    /// The frame head's [`OptStripFill`] verdict: the far screen's
    /// content-aligned twin density without its alphabet bar (see
    /// `far_screen::far_twin_density`). Only a row whose two bounds differ
    /// pays the [`far_screen::SCREEN_SPAN`] scan — row 16, whose strip is
    /// one ring wide; rows 17+ hold one ring inside the half reach either
    /// way and the ultra rows keep the full domain.
    #[cfg(feature = "std")]
    pub(crate) fn opt_strip_fill(level: Level, head: &[u8]) -> OptStripFill {
        let p = params_for_level(level);
        let Strategy::Opt(knobs) = p.strategy else {
            return OptStripFill::Ring;
        };
        let reach = p.chain_reach.unwrap_or(p.window) as u64;
        if knobs.ultra || reach / 2 >= reach.min(1 << knobs.bt_log) {
            return OptStripFill::Ring;
        }
        let span = head.len().min(super::far_screen::SCREEN_SPAN);
        if super::far_screen::far_twin_density(&head[..span]) {
            OptStripFill::Ring
        } else {
            OptStripFill::HalfReach
        }
    }

    /// Pin the frame's [`OptStripFill`] verdict: the MT job paths resolve
    /// it from the frame head before any job posts (see
    /// [`Self::opt_strip_fill`]), so no job re-resolves the density from
    /// its strip window — a strip tail samples content the frame head never
    /// promised.
    #[cfg(feature = "std")]
    pub(crate) fn set_opt_strip_fill(&mut self, fill: OptStripFill) {
        self.opt_strip_fill = fill;
    }

    /// Whether the level runs a btlazy2 row (the Best family, levels
    /// 13-15): the rows whose MT job grid `mt::btlazy_job_size` pins
    /// worker-independently at four search domains per job (R85; see
    /// `mt.rs`).
    #[cfg(feature = "std")]
    pub(crate) fn btlazy_row(level: Level) -> bool {
        matches!(
            params_for(level, InputShape::default()).strategy,
            Strategy::BtLazy(_)
        )
    }

    /// Whether the level runs an opt-family row (levels 16-19 and their
    /// small-src swaps resolved through the frame's shape).
    #[cfg(feature = "std")]
    pub(crate) fn opt_row(level: Level, shape: InputShape) -> bool {
        matches!(params_for(level, shape).strategy, Strategy::Opt(_))
    }

    /// The multithreaded job strip: the dense matchers' search domain.
    /// LDM rows keep a wide frame window (their far reach) but only the
    /// chain's domain needs cross-job strip coverage — within a job the
    /// LDM table accumulates over the job's own span, and distances beyond
    /// the strip are a bounded per-job loss against the strip-fill and
    /// job-size cost a full-window strip would charge.
    pub fn strip_for_level(level: Level, shape: InputShape) -> u64 {
        let p = params_for(level, shape);
        p.chain_reach.unwrap_or(p.window) as u64
    }

    /// The open-ended streaming-MT job's history span: the level's whole
    /// window for the chain rows (their LDM far class rides cross-job
    /// through the adopted window), the search domain for the opt and
    /// btlazy2 rows (their LDM restarts per job exactly like the bulk
    /// path, so a full-window job floor would only serialize sub-window
    /// streams without buying reach). A pledged stream core does not read
    /// this: it runs the bulk strip ([`Self::strip_for_choice`]) for both
    /// its grid floor and its history span, keeping the pledged bytes on
    /// the bulk frame's. The btlazy rows' span keys on the frame's domain
    /// class through [`Self::stream_overlap_domain_for`]; this form keeps
    /// the default class.
    pub fn stream_overlap_for(level: Level, shape: InputShape) -> u64 {
        Self::stream_overlap_domain_for(level, shape, BtDomain::Far)
    }

    /// [`Self::stream_overlap_for`] under an explicit domain class: the
    /// dense class re-keys the btlazy rows' span to the stock domain.
    pub(crate) fn stream_overlap_domain_for(
        level: Level,
        shape: InputShape,
        bt_domain: BtDomain,
    ) -> u64 {
        let p = params_for_row(
            level,
            shape,
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            Self::strip_domain(bt_domain),
            DeepEffort::Stock,
        );
        match p.strategy {
            Strategy::Opt(_) | Strategy::BtLazy(_) => p.chain_reach.unwrap_or(p.window) as u64,
            _ => p.window as u64,
        }
    }

    /// Whether the row's strip fill is the chain grid plus the LDM split
    /// pass — the shape [`StripSnapshot`]'s build/adopt machinery
    /// implements. The opt/btlazy rows fill different tables (their
    /// `chain` stays empty) and must not engage the shared prefix fill.
    #[cfg(feature = "std")]
    pub(crate) fn spf_strip_fill(level: Level, shape: InputShape) -> bool {
        matches!(params_for(level, shape).strategy, Strategy::Chain(_))
    }

    /// The window whose jobs run cross-job LDM history under
    /// [`LdmArming::JobPrefix`] (the bulk path's LDM capture): the chain
    /// row at its stock reach, a Keep verdict (a shrunk frame abandons
    /// LDM) and a window at least the mid-size bar. Two bands share the
    /// arming: `[LDM_MIDSIZE_WINDOW, LDM_FULL_WINDOW)` runs whole-prefix
    /// strips (every job's window strip is a frame prefix), while
    /// `LDM_FULL_WINDOW` and beyond runs the windowed model (see
    /// [`Self::windowed_ldm_capture`]) — chain tables over the reach tail,
    /// LDM over the whole window through the shared prefix build's
    /// snapshots. `None` keeps the per-job [`LdmArming::Job`] model.
    #[cfg(feature = "std")]
    pub(crate) fn prefix_ldm_window(
        level: Level,
        shape: InputShape,
        choice: ReachChoice,
    ) -> Option<u64> {
        let p = params_for(level, shape);
        (Self::spf_strip_fill(level, shape)
            && p.ldm
            && choice == ReachChoice::Keep
            && p.window >= LDM_MIDSIZE_WINDOW)
            .then_some(p.window as u64)
    }

    /// Whether the capture window runs the windowed job model (the
    /// full-window band of [`Self::prefix_ldm_window`]): beyond
    /// [`LDM_FULL_WINDOW`] a job's window strip reaches back past the
    /// frame prefix into mid-stream history, so the job keeps its chain
    /// strip at the reach (the beyond-reach strip has exactly one reader,
    /// LDM) and takes its LDM history from the shared prefix build's
    /// snapshots instead (see `LdmPrefixSnapshot`).
    #[cfg(feature = "std")]
    pub(crate) fn windowed_ldm_capture(window: u64) -> bool {
        window >= LDM_FULL_WINDOW as u64
    }

    /// The deep tree rows' (btlazy2, levels 13-15) windowed-LDM window:
    /// the row's own clamped window when the row's LDM capability is on
    /// and the reach verdict kept the stock domain — each MT job then
    /// carries its LDM history over the whole window through the
    /// snapshot-less windowed prefill (see `windowed_ldm_prefill`) while
    /// the DUBT tree keeps its reach-tail strip, so the far class beyond
    /// the tree domain survives the job split exactly as the
    /// frame-continuous parse holds it. `None` keeps the per-job strip
    /// restart (the stock job model). The btlazy rows are never probe
    /// subjects, so `choice` is their stock `Keep` whenever they run. The
    /// opt family stays out: its finder's insert compares re-pay the
    /// cold-tree long-compare class once the far class is alive in a job
    /// (measured out, see dev/negative/mt-stream.md).
    #[cfg(feature = "std")]
    pub(crate) fn deep_ldm_window(
        level: Level,
        shape: InputShape,
        choice: ReachChoice,
    ) -> Option<u64> {
        let p = params_for(level, shape);
        (matches!(p.strategy, Strategy::BtLazy(_))
            && p.ldm
            && choice == ReachChoice::Keep
            && p.window >= LDM_MIDSIZE_WINDOW)
            .then_some(p.window as u64)
    }

    /// The opt family's serial-LDM feed window: the row's own clamped
    /// window on the same engagement keys the deep band uses — LDM
    /// capability, a kept reach verdict and the mid-size bar. The feed
    /// publishes frame-continuous far sequences ahead of every job (see
    /// `mt::opt_ldm_feed_band`); the window names the candidates' reach
    /// and the gate replay's span, while the jobs keep the stock strip
    /// windows and trees (the opt consumer prices the stored span, which
    /// generation verified over the whole input). `None` keeps the
    /// per-job LDM restart. The opt rows are never probe subjects, so
    /// `choice` is their stock `Keep` whenever they run.
    #[cfg(feature = "std")]
    pub(crate) fn opt_ldm_feed_window(
        level: Level,
        shape: InputShape,
        choice: ReachChoice,
    ) -> Option<u64> {
        let p = params_for(level, shape);
        (matches!(p.strategy, Strategy::Opt(_))
            && p.ldm
            && choice == ReachChoice::Keep
            && p.window >= LDM_MIDSIZE_WINDOW)
            .then_some(p.window as u64)
    }

    /// The opt family's serial-LDM feed beyond-reach retain: the consumer's
    /// dense tree domain (one ring, `1 << bt_log`) rather than the strip
    /// reach. Row 17's strip reaches 8 MiB while its ring holds 4 MiB, so a
    /// retain keyed to the strip drops the 4 to 8 MiB near band the dense
    /// tree fill never covers; rows whose ring equals their reach keep the
    /// strip bar. [`Self::prefill_job_strip`] leaves that near band at the
    /// far admission stride when the feed arms, so publishing it from the
    /// frame-continuous pass is its only dense candidate source.
    #[cfg(feature = "std")]
    pub(crate) fn opt_ldm_feed_reach(
        level: Level,
        shape: InputShape,
        choice: ReachChoice,
        bt_domain: BtDomain,
    ) -> u64 {
        let strip = Self::strip_for_choice(level, shape, choice, bt_domain);
        match params_for(level, shape).strategy {
            Strategy::Opt(knobs) => strip.min(1u64 << knobs.bt_log),
            _ => strip,
        }
    }

    /// Whether the shape-adaptive reach probe (see `super::reach_probe`)
    /// may decide this frame's reach: only the Balanced chain row with its
    /// stock reach still in place — the opt rows share the `chain_reach`
    /// field (their tree search domain) without being probe subjects, and a
    /// shape-clamped reach means the window itself is small, with nothing
    /// left to trade away.
    pub fn reach_probe_eligible(level: Level, shape: InputShape) -> bool {
        let p = params_for(level, shape);
        matches!(p.strategy, Strategy::Chain(_)) && p.chain_reach == Some(KEEP_REACH)
    }

    /// The history strip an MT job borrows (and fully indexes) as its
    /// match window, under the frame's reach probe result: a shrunk chain
    /// domain shrinks the strip with it — the strip needs to cover the
    /// dense search, and the LDM far class rides within-job history (the
    /// probe's own measurement priced the near-local shape without
    /// cross-strip far matches mattering). The span is `chain_reach`
    /// where the row carries one, the window otherwise, and the frame's
    /// domain class ([`BtDomain`]) keys the btlazy rows' domain — pure
    /// callers that hold no frame head pass the default.
    #[cfg(feature = "std")]
    pub(crate) fn strip_for_choice(
        level: Level,
        shape: InputShape,
        choice: ReachChoice,
        bt_domain: BtDomain,
    ) -> u64 {
        let p = params_for_row(
            level,
            shape,
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            Self::strip_domain(bt_domain),
            DeepEffort::Stock,
        );
        if choice == ReachChoice::Shrink && p.chain_reach == Some(KEEP_REACH) {
            SHRINK_REACH as u64
        } else {
            p.chain_reach.unwrap_or(p.window) as u64
        }
    }

    /// The strip a frame of the given domain class borrows: the Dense
    /// class re-keys it to the stock domain (the geometry the R111-era
    /// frames ran), while the Near class keeps the default row's strip —
    /// its 4 KiB tree cannot read a wider strip, but the strip still
    /// carries the LDM's within-job history, and the default span keeps
    /// the near-class MT frames on their pinned bytes.
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    fn strip_domain(bt_domain: BtDomain) -> BtDomain {
        match bt_domain {
            BtDomain::Near => BtDomain::Far,
            domain => domain,
        }
    }

    /// The row's clamped match window: what the trait's `window_size`
    /// returns for a live driver at this level and shape.
    // Only the std-gated mt module's geometry helpers read it.
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    pub(crate) fn window_size_for(level: Level, shape: InputShape) -> u64 {
        params_for(level, shape).window as u64
    }

    /// Declare the frame's reach probe result (see [`super::reach_probe`])
    /// before `reset`; the choice survives resets until changed.
    pub(crate) fn set_reach_choice(&mut self, choice: ReachChoice) {
        self.reach_choice = choice;
    }

    /// Apply a reach verdict taken before the frame's first block: no
    /// block has been matched yet, so re-deriving the params is the whole
    /// state change, and the tables' sizes are reach-independent. A
    /// shrunk frame disarms the cold-start head here too (the reset path
    /// checks the same condition at arm time).
    fn apply_reach_choice(&mut self, choice: ReachChoice, level: Level) {
        if choice == self.reach_choice {
            return;
        }
        self.reach_choice = choice;
        self.apply_level(level);
        if choice == ReachChoice::Shrink && self.dubt_head == HeadPhase::Armed {
            self.dubt_head = HeadPhase::Off;
        }
    }

    /// The current reach verdict; reads the pooled-residue contract in
    /// tests (see `stream::encoder_core`'s pool round-trip test).
    #[cfg(all(test, feature = "std"))]
    pub(crate) const fn reach_choice(&self) -> ReachChoice {
        self.reach_choice
    }

    /// Clear the parse tables for a fresh deterministic parse on a driver
    /// whose allocations persist across reach flips: the probe's pooled
    /// driver parses keep and shrink sides (and the feedback prefix)
    /// back-to-back over the same bytes, and a reach flip no longer
    /// reallocates the tables (see [`Self::apply_level`]) — same-bytes
    /// residue would otherwise alias as candidates.
    pub(crate) fn clear_parse_tables(&mut self) {
        if !self.tables.is_empty() {
            clear_table(self.tables.buf_mut());
        }
        if matches!(self.params.strategy, Strategy::BtLazy(_)) {
            self.dubt_table.fill(0);
        }
    }

    /// Donation mode (see [`Self::probe_stats`]): the real parse feeds the
    /// reach measurement while it runs, so the keep side's cost is the
    /// frame's own parse — entropy feedback, LDM and the gate included —
    /// not a re-parse without them. One branch per block otherwise.
    pub(crate) fn absorb_probe_stats(&mut self, literals: &[u8], seqs: &[SeqWord]) {
        let Some(stats) = &mut self.probe_stats else {
            return;
        };
        if seqs.is_empty() {
            // A zero-sequence block's literals are the block itself.
            // Direct field reads: the stats borrow keeps this disjoint.
            // The window always holds the committed block, so the cursor
            // pair cannot wrap.
            let start = (self.block_start - self.win_base) as usize;
            let win = window_slice(&self.win, self.ext.as_ref());
            stats.absorb_literals(&win[start..]);
        } else {
            stats.absorb_literals(literals);
            stats.absorb_seqs(seqs);
        }
    }

    /// Declare the driver's LDM arming context (see [`LdmArming`]) before
    /// `reset`; like the reach choice it survives resets until changed.
    pub(crate) fn set_ldm_arming(&mut self, arming: LdmArming) {
        self.ldm_arming = arming;
        self.long_compare = Self::long_compare_for(arming);
    }

    /// The compare-form verdict an arming context starts with (see
    /// [`LongCompare`]): jobs take the long form outright, frames arm it
    /// by parse feedback.
    fn long_compare_for(arming: LdmArming) -> LongCompare {
        match arming {
            LdmArming::Frame | LdmArming::FrameScreened => LongCompare::Short,
            LdmArming::ProbeKeep => LongCompare::Long,
            #[cfg(feature = "std")]
            LdmArming::Job | LdmArming::JobPrefix | LdmArming::FarDead => LongCompare::Long,
        }
    }

    /// Declare the frame's explicit LDM switch (see [`crate::LdmMode`])
    /// before `reset` — the reset's `apply_level` reads it. Unlike the
    /// arming context this is per-frame intent: pooled states restore
    /// `Auto` at every take, so single-threaded entry points set it fresh
    /// each frame.
    pub(crate) fn set_ldm_mode(&mut self, mode: crate::LdmMode) {
        self.ldm_mode = mode;
    }

    /// Largest block the frame may carry: the format caps blocks at the
    /// declared window (RFC 8878: Block_Maximum_Size = min(window, 128K)),
    /// so a forced or downsized window below 128 KiB shrinks the blocks.
    pub fn block_size(&self) -> usize {
        (crate::common::MAX_BLOCK_SIZE as usize).min(self.params.window)
    }

    /// The staged tail region behind `block_tail`'s current extension:
    /// the bytes the Read-path fill wrote, for the pre-split decision
    /// (owned-window drivers only).
    pub(crate) fn staged_window(&self) -> &[u8] {
        debug_assert!(self.ext.is_none());
        // Valid only between `block_tail` (which extends the length by
        // `slice_size`) and the matching `commit_block`; the assert pins
        // that contract against a wrapped slice start.
        debug_assert!(self.win.len() >= self.slice_size);
        &self.win[self.win.len() - self.slice_size..]
    }

    /// The pre-split detector's effort level for the active row (see
    /// [`super::pre_split`]): libzstd's `splitLevels[]` strategy mapping —
    /// the lazy family walks chunk fingerprints (greedy and lazy share a
    /// row). Three exemptions, all measured on dll100/dll32 (see
    /// docs/src/dev/perf/encoding.md): the single-probe rows (fast/dfast)
    /// pay 4-6% of their throughput for noise-level size deltas, the
    /// tree-fill rows (btlazy2/opt) restart their per-block tree state on
    /// every cut (dll100 best −10% wall for a +0.06% size, opt +1.0%
    /// size), and the opt rows additionally carry the post-parse splitter
    /// on the same inputs.
    pub(crate) fn pre_split_level(&self) -> Option<super::pre_split::SplitLevel> {
        use super::pre_split::SplitLevel;
        match self.params.strategy {
            Strategy::Fast | Strategy::Dfast(_) | Strategy::BtLazy(_) | Strategy::Opt(_) => None,
            Strategy::Row(_) | Strategy::Chain(_) => match self.params.lazy_depth {
                0 | 1 => Some(SplitLevel::chunked(1)),
                _ => Some(SplitLevel::chunked(2)),
            },
        }
    }

    /// Create a matcher whose blocks hold `slice_size` bytes of input (the
    /// zstd block maximum is 128 KiB).
    pub fn new(slice_size: usize) -> Self {
        // Two windows of capacity: compacting down to MAX_WINDOW then only
        // after another MAX_WINDOW of input means the copy_within runs at
        // ~1x data volume instead of once per block.
        Self {
            win: HugeBuf::with_capacity(2 * MAX_WINDOW + slice_size),
            win_gen: 0,
            probe_gen: 0,
            payload_tag: 0,
            #[cfg(feature = "std")]
            dict_attach: None,
            #[cfg(feature = "std")]
            dict_full_len: 0,
            #[cfg(feature = "std")]
            dict_btlazy_fill: None,
            #[cfg(feature = "std")]
            dict_btlazy_allowed: false,
            #[cfg(feature = "std")]
            dict_keep: u64::MAX,
            #[cfg(feature = "std")]
            dict_screen: [DictScreenEntry::EMPTY; DICT_SCREEN_SLOTS],
            #[cfg(feature = "std")]
            dict_screen_next: 0,
            #[cfg(debug_assertions)]
            win_poison_at: usize::MAX,
            ext: None,
            win_base: 0,
            pos: 0,
            block_end: 0,
            anchor: 0,
            block_start: 0,
            tables: HeadTables::zeroed(1usize << HASH_LOG, 1usize << HASH_LOG),
            row_heads: Vec::new(),
            opt_table: HugeBuf::new(),
            bt: HugeBuf::new(),
            hash3: Vec::new(),
            dubt_table: HugeBuf::new(),
            dubt_bt: HugeBuf::new(),
            probe: Vec::new(),
            gate_hold: false,
            opt_state: OptState::new(),
            opt_state_dirty: false,
            opt_scratch: None,
            lazy_scratch: None,
            next_update: 0,
            opt_strip_top: 0,
            opt_strip_base: 0,
            opt_strip_lo: 0,
            gap_start: u64::MAX,
            // Epoch 0 is the never-valid state of a zeroed table.
            opt_origin: 0,
            head_origin: 0,
            fast_shift: 0,
            strip_mark: 0,
            miss_count: 0,
            covered_fill: CoveredFill::Dense,
            scan_density: ScanDensity::Plain,
            params: LEVEL_PARAMS[1],
            shape: InputShape::default(),
            small_wide: None,
            small_wide_key: (0, 0),
            reach_choice: ReachChoice::Keep,
            ldm_arming: LdmArming::Frame,
            ldm_mode: crate::LdmMode::Auto,
            dubt_head: HeadPhase::Off,
            bt_step: BtStepPhase::Off,
            long_compare: LongCompare::Short,
            rep_probes: RepProbes::Full,
            probe_stats: None,
            dubt_stale: false,
            ldm: None,
            #[cfg(feature = "std")]
            ldm_splits: None,
            #[cfg(feature = "std")]
            ldm_splits_abs_base: 0,
            ldm_parked: None,
            ldm_seqs: Vec::new(),
            ldm_feed: None,
            ldm_i: 0,
            ldm_won: false,
            ldm_quiet: 0,
            ldm_dead: false,
            ldm_canary: 0,
            ldm_checked: false,
            ldm_deferred: false,
            strip_parse: false,
            deferred_strip: None,
            dict_row: false,
            dict_prefix: false,
            dict_frame: false,
            rep: [1, 4, 8],
            rep_pending: 0,
            lit_lens: DEFAULT_LIT_LENS,
            seed_offset: 0,
            seed_hits: 0,
            seed_budget: 0,
            small_src_row: SmallSrcRow::Btlazy,
            small_src_pending: None,
            row_attempts: RowAttempts::Stock,
            deep_effort: DeepEffort::Stock,
            bal_store: BalancedStore::Chain,
            bt_domain: BtDomain::Far,
            bt_domain_pending: None,
            opt_strip_fill: OptStripFill::Ring,
            row_attempts_pending: None,
            deep_effort_pending: None,
            slice_size,
            ramp: RampGate::OFF,
            chain_filled: u64::MAX,
        }
    }

    /// Create a matcher for direct-window mode: no owned window is allocated
    /// and blocks are handed over through [`Self::adopt_window`] instead of
    /// [`Matcher::block_tail`].
    pub fn new_direct() -> Self {
        Self {
            win: HugeBuf::new(),
            win_gen: 0,
            probe_gen: 0,
            payload_tag: 0,
            #[cfg(feature = "std")]
            dict_attach: None,
            #[cfg(feature = "std")]
            dict_full_len: 0,
            #[cfg(feature = "std")]
            dict_btlazy_fill: None,
            #[cfg(feature = "std")]
            dict_btlazy_allowed: false,
            #[cfg(feature = "std")]
            dict_keep: u64::MAX,
            #[cfg(feature = "std")]
            dict_screen: [DictScreenEntry::EMPTY; DICT_SCREEN_SLOTS],
            #[cfg(feature = "std")]
            dict_screen_next: 0,
            #[cfg(debug_assertions)]
            win_poison_at: usize::MAX,
            ext: None,
            win_base: 0,
            pos: 0,
            block_end: 0,
            anchor: 0,
            block_start: 0,
            tables: HeadTables::zeroed(1usize << HASH_LOG, 1usize << HASH_LOG),
            row_heads: Vec::new(),
            opt_table: HugeBuf::new(),
            bt: HugeBuf::new(),
            hash3: Vec::new(),
            dubt_table: HugeBuf::new(),
            dubt_bt: HugeBuf::new(),
            probe: Vec::new(),
            gate_hold: false,
            opt_state: OptState::new(),
            opt_state_dirty: false,
            opt_scratch: None,
            lazy_scratch: None,
            next_update: 0,
            opt_strip_top: 0,
            opt_strip_base: 0,
            opt_strip_lo: 0,
            gap_start: u64::MAX,
            opt_origin: 0,
            head_origin: 0,
            fast_shift: 0,
            strip_mark: 0,
            miss_count: 0,
            covered_fill: CoveredFill::Dense,
            scan_density: ScanDensity::Plain,
            params: LEVEL_PARAMS[1],
            shape: InputShape::default(),
            small_wide: None,
            small_wide_key: (0, 0),
            reach_choice: ReachChoice::Keep,
            ldm_arming: LdmArming::Frame,
            ldm_mode: crate::LdmMode::Auto,
            dubt_head: HeadPhase::Off,
            bt_step: BtStepPhase::Off,
            long_compare: LongCompare::Short,
            rep_probes: RepProbes::Full,
            probe_stats: None,
            dubt_stale: false,
            ldm: None,
            #[cfg(feature = "std")]
            ldm_splits: None,
            #[cfg(feature = "std")]
            ldm_splits_abs_base: 0,
            ldm_parked: None,
            ldm_seqs: Vec::new(),
            ldm_feed: None,
            ldm_i: 0,
            ldm_won: false,
            ldm_quiet: 0,
            ldm_dead: false,
            ldm_canary: 0,
            ldm_checked: false,
            ldm_deferred: false,
            strip_parse: false,
            deferred_strip: None,
            dict_row: false,
            dict_prefix: false,
            dict_frame: false,
            rep: [1, 4, 8],
            rep_pending: 0,
            lit_lens: DEFAULT_LIT_LENS,
            seed_offset: 0,
            seed_hits: 0,
            seed_budget: 0,
            small_src_row: SmallSrcRow::Btlazy,
            small_src_pending: None,
            row_attempts: RowAttempts::Stock,
            deep_effort: DeepEffort::Stock,
            bal_store: BalancedStore::Chain,
            bt_domain: BtDomain::Far,
            bt_domain_pending: None,
            opt_strip_fill: OptStripFill::Ring,
            row_attempts_pending: None,
            deep_effort_pending: None,
            slice_size: 0,
            ramp: RampGate::OFF,
            chain_filled: u64::MAX,
        }
    }

    /// The small-band alphabet screen over the adopted window (see
    /// [`small_dense_wide`]), cached by window identity (the field's
    /// contract). True only for wide-alphabet (text-class) frames.
    #[cfg(feature = "std")]
    fn clear_dict_screen(&mut self) {
        for entry in &mut self.dict_screen {
            entry.win_len = usize::MAX;
        }
        self.dict_screen_next = 0;
    }

    fn win_small_wide(&mut self) -> bool {
        let win = window_slice(&self.win, self.ext.as_ref());
        let key = (win.as_ptr() as usize, win.len());
        if self.small_wide.is_none() || self.small_wide_key != key {
            #[cfg(feature = "std")]
            let verdict = if self.ext.is_none()
                && self.win_base == 0
                && self.dict_keep != u64::MAX
                && self.dict_keep > 0
                && self.dict_keep as usize <= win.len()
            {
                let dict_len = self.dict_keep as usize;
                let win_len = win.len();
                let entry = match self.dict_screen.iter().find(|e| e.win_len == win_len) {
                    Some(e) => *e,
                    None => {
                        let mut words128 = [0u64; 4];
                        let mut words512 = [0u64; 4];
                        prefix_sample_words(win, dict_len, 128, &mut words128);
                        prefix_sample_words(win, dict_len, 512, &mut words512);
                        let entry = DictScreenEntry {
                            win_len,
                            words128,
                            words512,
                        };
                        let slot = self.dict_screen_next % DICT_SCREEN_SLOTS;
                        self.dict_screen_next = (slot + 1) % DICT_SCREEN_SLOTS;
                        self.dict_screen[slot] = entry;
                        entry
                    },
                };
                small_dense_wide_with_prefix(win, dict_len, &entry.words128, &entry.words512)
            } else {
                small_dense_wide(win)
            };
            #[cfg(not(feature = "std"))]
            let verdict = small_dense_wide(win);
            self.small_wide = Some(verdict);
            self.small_wide_key = key;
        }
        self.small_wide.unwrap()
    }

    /// The dense bars' verdict for the fast/dfast rows: the alphabet
    /// screen, or a tiny frame joined in unconditionally
    /// ([`SMALL_DENSE_TINY_MAX`]; the cached key's length is the screened
    /// window's).
    fn win_small_wide_fast(&mut self) -> bool {
        self.win_small_wide() || self.small_wide_key.1 <= SMALL_DENSE_TINY_MAX
    }

    /// Size the search tables for `params` — the table-family body of
    /// [`Self::apply_level`], shared with the dictionary row swap in
    /// [`Self::load_dictionary`] (a swapped frame re-keys its tables the
    /// same way a level change does). Exactly one table family is live
    /// per strategy; switching families drops the other's buffers. Within
    /// a family the reallocation keys on the tables' lengths, not on the
    /// whole params struct: a params-only change (the reach probe's
    /// chain_reach switch, a window clamp that leaves the logs) must not
    /// drop and re-zero same-sized tables — the probe's Keep/Shrink
    /// alternation once re-zeroed the chain family on every parse, a
    /// fixed cost that dwarfed RLE-class frames (zeros.balanced's 2.9x
    /// regression). Kept tables carry the previous parse's entries;
    /// candidates are window-guarded and byte-verified, the same
    /// accepted residue as the equal-params path (which never cleared
    /// either).
    fn resize_tables(&mut self, params: &LevelParams) {
        let heads_len = 1usize << params.hash_log;
        // A row buffer's span can equal a heads family's span at the same
        // hash log, but its entries are tag-packed, not positions: kept as
        // chain heads they steer the walk through byte-verified garbage
        // (the R78 pooled row-to-chain split, caught by the stream dump on
        // skewed). The heads families keep their spans only among
        // themselves; the row arm keeps its own buffer by row count.
        let heads_kept = self.tables.head_len() == heads_len
            && !matches!(self.params.strategy, Strategy::Row(_));
        // The fused buffer preserves the two-table keep/refresh semantics
        // exactly through the pair's resize entries: a kept head with a
        // resized second table truncates and re-extends (resize zeroes
        // only the new tail), which is today's fresh-second-table
        // behavior; any head-size change drops the whole buffer like the
        // old two allocations.
        match params.strategy {
            Strategy::Fast => {
                if !heads_kept {
                    self.tables.rebuild(heads_len, heads_len);
                } else if self.tables.len() != heads_len {
                    self.tables.rebuild_second(heads_len);
                }
            },
            Strategy::Dfast(small_log) => {
                let total = heads_len + (1usize << small_log);
                if heads_kept && self.tables.len() == total {
                    // both kept
                } else if heads_kept {
                    self.tables.rebuild_second(total);
                } else {
                    self.tables.rebuild(heads_len, total);
                }
            },
            Strategy::Chain(chain_log) => {
                let total = heads_len + (1usize << chain_log);
                if heads_kept && self.tables.len() == total {
                    // both kept
                } else if heads_kept {
                    self.tables.rebuild_second(total);
                } else {
                    self.tables.rebuild(heads_len, total);
                }
            },
            Strategy::Row(row_log) => {
                // The row layout is structurally different from the
                // single-head families (packed tag+position entries,
                // cycling insertion), so a kept same-sized buffer
                // would carry heads-family residue: reallocate on any
                // switch, keep only a same-row resize. The head bytes
                // follow the same keep/refresh rule over the row
                // count (a row_log change inside one hash_log
                // resizes them).
                let rows = 1usize << params.hash_log.saturating_sub(row_log);
                let rows_kept = matches!(self.params.strategy, Strategy::Row(_))
                    && self.row_heads.len() == rows;
                if !rows_kept {
                    self.tables.rebuild(heads_len, heads_len);
                    self.row_heads = alloc::vec![0u8; rows];
                } else if self.tables.len() != heads_len {
                    // `rows_kept` diverges from `heads_kept` here: two row
                    // levels can share a row count at different hash logs
                    // (the source-length clamp shrinks the head table one
                    // log per row_log step), so this branch resizes the
                    // head span while the buffer still names the old one —
                    // the split and the buffer move together inside
                    // `rehead`, or a stale larger span would later slice
                    // past the buffer (the fast family's heads-kept
                    // truncate cannot grow). The const pair walk in
                    // `params.rs` (`LADDER_ROW_COLLISIONS`, whose pinned count
                    // lives beside the walker)
                    // pins every such collision over the whole ladder
                    // grid, so an edit that adds one fails the build.
                    self.tables.rehead(heads_len);
                    self.row_heads.truncate(rows);
                    self.row_heads.resize(rows, 0);
                }
            },
            Strategy::Opt(knobs) => {
                if self.opt_table.len() != 1usize << params.hash_log {
                    // EMPTY is the zero bit pattern (hugepage::BufElem).
                    self.opt_table = HugeBuf::zeroed(1usize << params.hash_log);
                }
                // The tree ring: two link slots per ring position.
                if self.bt.len() != 2usize << knobs.bt_log {
                    self.bt = HugeBuf::zeroed(2usize << knobs.bt_log);
                }
                let want_h3 = usize::from(knobs.hash3_log > 0) << knobs.hash3_log;
                if self.hash3.len() != want_h3 {
                    self.hash3 = if knobs.hash3_log > 0 {
                        alloc::vec![EMPTY; 1usize << knobs.hash3_log]
                    } else {
                        Vec::new()
                    };
                }
                self.tables = HeadTables::empty();
            },
            Strategy::BtLazy(knobs) => {
                if self.dubt_table.len() != 1usize << params.hash_log {
                    self.dubt_table = HugeBuf::zeroed(1usize << params.hash_log);
                }
                if self.dubt_bt.len() != 2usize << knobs.bt_log {
                    self.dubt_bt = HugeBuf::zeroed(2usize << knobs.bt_log);
                }
                self.opt_table = HugeBuf::new();
                self.bt = HugeBuf::new();
                self.hash3 = Vec::new();
                self.tables = HeadTables::empty();
            },
        }
        if !matches!(params.strategy, Strategy::Opt(_) | Strategy::BtLazy(_)) {
            self.opt_table = HugeBuf::new();
            self.bt = HugeBuf::new();
            self.hash3 = Vec::new();
        }
        if !matches!(params.strategy, Strategy::BtLazy(_)) {
            self.dubt_table = HugeBuf::new();
            self.dubt_bt = HugeBuf::new();
        }
        if matches!(params.strategy, Strategy::Opt(_)) && self.opt_scratch.is_none() {
            self.opt_scratch = Some(OptScratch::new());
        }
        if matches!(params.strategy, Strategy::BtLazy(_)) && self.lazy_scratch.is_none() {
            self.lazy_scratch = Some(LazyScratch::new());
        }
        // The split invariant (`second <= buf.len()`) is [`HeadTables`]'s
        // own: every geometry change above went through its resize
        // entries, which move the pair together, so every consumer's
        // unchecked span slice holds on a pooled driver across frames.
    }

    /// Size the search tables for `level` (no-op when unchanged), so pooled
    /// states re-size at most once per level or hint change.
    fn apply_level(&mut self, level: Level) {
        let mut params = params_for_row(
            level,
            self.shape,
            self.small_src_row,
            self.row_attempts,
            self.bal_store,
            self.bt_domain,
            self.deep_effort,
        );
        // The frame's reach probe result: only a probe-subject row's
        // stock reach is replaceable — never a shape-clamped one, and
        // never a row that merely shares the KEEP_REACH value: the
        // btlazy rows 13-15 and opt row 16 ride `chain_reach` as their
        // tree search domain at exactly KEEP_REACH without being probe
        // subjects (see `reach_probe_eligible`). The value check alone
        // let a pooled driver's Shrink verdict from an earlier row-9
        // frame collapse a later Best-tier frame's 4 MiB domain to
        // SHRINK_REACH — the single-threaded stream cores never
        // re-declare the choice, so the bytes depended on what the
        // pooled core compressed before (R63's dump --stream gate:
        // json 32 MiB, -721,873 B).
        if self.reach_choice == ReachChoice::Shrink
            && params.chain_reach == Some(KEEP_REACH)
            && matches!(params.strategy, Strategy::Chain(_))
        {
            params.chain_reach = Some(SHRINK_REACH);
        }
        // Fast/dfast LDM arming (R19): the row's stock window (768 KiB-2 MiB)
        // is the SCAN's domain; a frame-continuous caller whose declared
        // length reaches the full far window widens the declared window to
        // the far domain (the buffer, frame header and LDM reach) with the
        // scan domain preserved through `chain_reach` — the opt rows'
        // window/domain split. The length bar keeps every smaller frame's
        // header and parse byte-identical (the 32 MiB corpus population
        // included), and the arming-context check keeps unengaged MT jobs
        // stock. The lift only raises an AUTO window: a user-forced
        // windowLog is a hard cap in C (the LDM default lift runs BEFORE
        // `ZSTD_overrideCParams` in ZSTD_getCParamsFromCCtxParams, and
        // adjustCParams never raises the window — the `--long=10`
        // memory-bound shape), so a forced window at or past the far
        // domain arms on its own geometry and one below it keeps the
        // forced window (the far screens and capture windows stood down
        // with it, see `fast_row_far_class`; this guard holds the
        // length-driven Frame bar to the same rule). R20: a
        // frame-continuous caller that ran the pre-header
        // far-class screen (`FrameScreened`, see
        // `fast_row_screen_pending`) arms the mid-size band too — the
        // screen, not the header-time geometry, separated the far-class
        // source from the same-size random one. R23: an unpledged stream
        // (no declared length) passes the screened bar on the verdict
        // alone — the same evidence with no geometry to check against,
        // and a window descriptor is a maximum, so shorter content stays
        // legal. R21: a capture job
        // (`JobPrefix`, an arming only the mt planner's own screen or
        // geometry engages — see `far_screen::mt_capture_window`) parses
        // with the far window its frame declared; chain rows take nothing
        // here (their capture window is the row's own).
        // The explicit LDM switch (R55): Auto keeps the row's policy;
        // Disable disarms the split pass everywhere (the fast rows'
        // widening below exists to feed it, so it stands down too);
        // Enable forces the row's LDM capability on and lifts the size
        // gate's bar below. The tagged Row strategies (rows 5-8, 10-12)
        // have no LDM candidate feed in their parse — Enable is inert
        // there (the one fidelity note, see the compat deviations).
        match self.ldm_mode {
            crate::LdmMode::Auto => {},
            crate::LdmMode::Disable => params.ldm = false,
            crate::LdmMode::Enable => params.ldm = true,
        }
        let declared = |bar: u64| matches!(self.shape.len, Some(n) if n >= bar);
        // The screened bar minus the length: the screen's accept is the
        // evidence, so an open-ended frame (declared length `None`, the
        // unpledged stream entry) passes it too.
        let screened = |bar: u64| !matches!(self.shape.len, Some(n) if n < bar);
        if params.ldm && matches!(params.strategy, Strategy::Fast | Strategy::Dfast(_)) {
            match self.ldm_mode {
                // R55: explicit enable — the resolved window (the enable
                // default of 27 or the user's forced one) plays the far
                // window and the scan domain stays the stock row window:
                // the same split the auto arm below makes on the screen's
                // evidence, with the user's word in its place. Without the
                // split the scan domain would cover the whole raised
                // window and the LDM consumer's beyond-reach filter would
                // drop every candidate (they are the dense tables' own
                // class there).
                crate::LdmMode::Enable => {
                    let stock = params_for_row(
                        level,
                        InputShape {
                            len: self.shape.len,
                            window_log: None,
                        },
                        self.small_src_row,
                        self.row_attempts,
                        self.bal_store,
                        self.bt_domain,
                        DeepEffort::Stock,
                    )
                    .window
                    .next_power_of_two();
                    if stock < params.window {
                        params.chain_reach = Some(stock);
                    }
                },
                crate::LdmMode::Auto
                    if self.shape.window_log.is_none()
                        && params.window < LDM_FULL_WINDOW
                        && match self.ldm_arming {
                            LdmArming::Frame => declared(LDM_FULL_WINDOW as u64),
                            LdmArming::FrameScreened => screened(LDM_MIDSIZE_WINDOW as u64),
                            // The screened form, not the declared one: the unpledged
                            // stream's engaged capture jobs (R24) carry `JobPrefix`
                            // with no declared length — the screen that armed the
                            // frame is the evidence, exactly the FrameScreened rule.
                            // Every other JobPrefix site holds a declared length, so
                            // the two predicates agree there.
                            #[cfg(feature = "std")]
                            LdmArming::JobPrefix => screened(LDM_MIDSIZE_WINDOW as u64),
                            _ => false,
                        } =>
                {
                    // The preserved scan domain is the stock window as a power of
                    // two: a declared length at or past the row's window rounds it
                    // there (`adjust_params`), and an open-length frame that armed
                    // staged at least the screen's 4 MiB span, so the same rounding
                    // is the length a pledged twin would have declared — without it
                    // the Fastest row's 768 KiB domain would parse the 768 KiB-1 MiB
                    // offset band differently than every armed pledged frame.
                    params.chain_reach = Some(params.window.next_power_of_two());
                    params.window = LDM_FULL_WINDOW;
                },
                _ => {},
            }
        }
        // The reach change alone must not re-derive anything: the tables'
        // sizes are reach-independent, and the reach flips twice per probe
        // (keep, shrink, then the executed choice) plus once per shrunk
        // restart — a full-table realloc on each flip is pure page-fault
        // churn. Only table-shaping fields (strategy with its logs, hash
        // log, window) re-derive; every reach consumer reads `self.params`
        // live, and the reach-flipping sites clear their residue
        // explicitly (`restart_shrunk`, the probe parse below).
        let tables_change = params.strategy != self.params.strategy
            || params.hash_log != self.params.hash_log
            || params.window != self.params.window;
        if tables_change {
            self.resize_tables(&params);
            // The owned window (streaming path) compacts down to the level's
            // window; grow the buffer so block_tail's set_len stays inside
            // the capacity. Direct-window matchers (slice size zero) never
            // use block_tail.
            if self.slice_size > 0 {
                let need = 2 * params.window + self.slice_size;
                if self.win.capacity() < need {
                    self.win.reserve(need - self.win.len());
                    self.win_gen = self.win_gen.wrapping_add(1);
                    // A reallocation moves the walled span; the next
                    // staging re-establishes it.
                    #[cfg(debug_assertions)]
                    self.win_poison_drop();
                } else if self.win.len() <= need
                    && self.win.capacity() > need + super::hugepage::HUGE_ALIGN
                {
                    // Level-down: release the kept capacity down to the
                    // incoming row's declared need. A pooled core that
                    // once served a far-window row otherwise runs every
                    // later small-window frame inside the old
                    // hugepage-backed mapping kept by capacity — the
                    // settled-regime penalty measured at -18 to -19
                    // percent (see docs/src/dev/perf/encoding.md). The
                    // live prefix moves along; a later up-transition pays
                    // one re-grow whose cost sits at noise on the deep
                    // rows' own frames (the transition already zeroes
                    // fresh DUBT tables). The one-hugepage slack keeps
                    // same-class re-homes from thrashing.
                    self.win.shrink_capacity_to(need);
                    self.win_gen = self.win_gen.wrapping_add(1);
                    #[cfg(debug_assertions)]
                    self.win_poison_drop();
                }
            }
        }
        self.params = params;
        // The size gate: the split pass costs real cycles per byte even
        // cheapened (see ldm.rs), so LDM arms only where the window the
        // source clamp left is worth it —
        // the bar depends on the driver's arming context ([`LdmArming`]),
        // so this check runs on every apply, not only on params changes
        // (a pooled driver can re-arm between identical-param frames). A
        // shrunk frame abandons the far domain entirely: the probe decided
        // near-locality from a parse without LDM (its candidates cannot
        // surface in the probe span at the stock reach), and the executed
        // shrunk parse matches that measurement exactly.
        let ldm_wanted = params.ldm
            && params.chain_reach != Some(SHRINK_REACH)
            && matches!(
                params.strategy,
                Strategy::Fast
                    | Strategy::Dfast(_)
                    | Strategy::Chain(_)
                    | Strategy::Row(_)
                    | Strategy::Opt(_)
                    | Strategy::BtLazy(_)
            )
            && match self.ldm_mode {
                // Explicit enable: armed at whatever window the source
                // clamp left, as libzstd keeps LDM on below its auto bar
                // once the flag is set. A Shrink verdict still withholds
                // the far domain (the probe measured near-locality from a
                // parse without LDM; the override does not revisit it).
                crate::LdmMode::Enable => true,
                _ => ldm_min_window(self.ldm_arming).is_some_and(|bar| params.window >= bar),
            };
        let ldm_sized = self
            .ldm
            .as_ref()
            .is_some_and(|l| l.window() == params.window as u64);
        self.ldm = match (ldm_wanted, ldm_sized) {
            (true, true) => self.ldm.take(),
            (true, false) => match self.ldm_parked.take() {
                Some(parked) if parked.window() == params.window as u64 => Some(parked),
                _ => Some(LdmState::new(
                    (params.window as u64).ilog2(),
                    params.window as u64,
                )),
            },
            (false, _) => None,
        };
        // R27: the swap's engagement arms the head verdict — resolved at
        // the frame's first matching entry, where the head sits in the
        // window. The stock row clears it, so the flip's own re-apply
        // stays a single pass.
        self.small_src_pending = (self.small_src_row == SmallSrcRow::Btlazy
            && self.params.small_src
            && small_src_class_swapped(level.as_i32()))
        .then_some(level);
        // A row-band level arms the attempts verdict — resolved at the
        // frame's first matching entry, where the head sits in the window
        // (the small-src verdict's discipline). Stock-only arming keeps a
        // resolved Light frame from re-arming across the re-applies (the
        // reach probe's flips).
        self.row_attempts_pending = (self.row_attempts == RowAttempts::Stock
            && matches!(self.params.strategy, Strategy::Row(_)))
        .then_some(level);
        // A deep ladder row arms the effort verdict — resolved at the
        // frame's first matching entry from the same head sample the
        // row-band verdicts read (see [`DeepEffort`]). Stock-only arming
        // keeps a resolved Narrow frame from re-arming across the
        // resolve's own re-apply and the reach probe's flips; the level
        // guard is the same band the row substitution serves.
        self.deep_effort_pending = (self.deep_effort == DeepEffort::Stock
            && (16..=22).contains(&level.as_i32()))
        .then_some(level);
        // A btlazy2 ladder row (13-15) arms the domain verdict — resolved
        // at the frame's first matching entry from the same head sample
        // the row-band verdicts read (see [`Self::resolve_bt_domain`]).
        // Stock-only arming keeps a resolved Near frame from re-arming
        // across the resolve's own re-apply, and the strategy check keeps
        // the small-src swap rows (levels 4-10, whose own rows sit below
        // the change point) out of the substitution.
        self.bt_domain_pending = (self.bt_domain == BtDomain::Far
            && (13..=15).contains(&level.as_i32())
            && matches!(self.params.strategy, Strategy::BtLazy(_)))
        .then_some(level);
    }

    /// Re-derive the per-frame state that keys on the active strategy
    /// (the deferred DUBT-stale clear, the btlazy cold-head step phase,
    /// the DUBT head lifecycle). Shared by `reset` and the small-src row
    /// flip, which re-derives the strategy before the frame's first
    /// block parses.
    fn strategy_phase_reset(&mut self) {
        self.dubt_stale = matches!(self.params.strategy, Strategy::BtLazy(_));
        self.bt_step = if matches!(self.params.strategy, Strategy::BtLazy(_)) {
            BtStepPhase::Armed
        } else {
            BtStepPhase::Off
        };
        self.long_compare = Self::long_compare_for(self.ldm_arming);
        self.dubt_head = if self.head_eligible() {
            HeadPhase::Armed
        } else {
            HeadPhase::Off
        };
    }

    /// The live configuration as a plain record for the `cfg_dump` probe.
    #[cfg(feature = "cfg_dump")]
    pub(crate) fn cfg_snapshot(&self) -> super::cfg_dump::DriverCfg {
        use super::cfg_dump::{StoreTag, StrategyTag};
        let strategy = match self.params.strategy {
            Strategy::Fast => StrategyTag::Fast,
            Strategy::Dfast(l) => StrategyTag::Dfast(l),
            Strategy::Chain(l) => StrategyTag::Chain(l),
            Strategy::Row(l) => StrategyTag::Row(l),
            Strategy::Opt(k) => StrategyTag::Opt {
                bt_log: k.bt_log,
                hash3_log: k.hash3_log,
            },
            Strategy::BtLazy(k) => StrategyTag::BtLazy {
                bt_log: k.bt_log,
                hash3_log: k.hash3_log,
            },
        };
        super::cfg_dump::DriverCfg {
            strategy,
            hash_log: self.params.hash_log,
            window: self.params.window,
            chain_reach: self.params.chain_reach,
            search_depth: self.params.search_depth,
            lazy_depth: self.params.lazy_depth,
            min_match: self.params.min_match,
            small_src: self.params.small_src,
            row_attempts_light: self.row_attempts == RowAttempts::Light,
            deep_effort_narrow: self.deep_effort == DeepEffort::Narrow,
            store: match self.bal_store {
                BalancedStore::Chain => StoreTag::Chain,
                BalancedStore::Row => StoreTag::Row,
                BalancedStore::RowHead => StoreTag::RowHead,
            },
            small_src_row_stock: self.small_src_row == SmallSrcRow::Stock,
            ldm: self.ldm.as_ref().map(LdmState::cfg_snapshot),
            rep_pending: self.rep_pending,
            seed_offset: self.seed_offset,
        }
    }

    /// Record a configuration flip for the `cfg_dump` probe.
    #[cfg(feature = "cfg_dump")]
    fn cfg_flip(&self, site: &'static str) {
        super::cfg_dump::record(super::cfg_dump::Record::Flip(super::cfg_dump::FlipRecord {
            site,
            cfg: self.cfg_snapshot(),
        }));
    }

    /// Resolve the pending small-src 9/10 row verdict from the frame's
    /// head (R27): the band's frames are a single block, so the first
    /// matching entry holds the whole head in its window. A narrow
    /// sampled alphabet keeps the level's own row — the swap's density
    /// rides the wide-alphabet repeat classes (text, dll; see
    /// [`SmallSrcRow`]'s calibration), while the low-alphabet shapes pay
    /// its per-position cost for at most noise-level size. Dictionary
    /// frames never resolve here (their window head is dictionary
    /// content, not the frame's own; `load_dictionary` cancels the
    /// pending verdict and they keep the swap).
    fn resolve_small_src_row(&mut self) {
        if let Some(level) = self.small_src_pending.take() {
            let head = window_slice(&self.win, self.ext.as_ref());
            let span = head.len().min(SMALL_SRC_HEAD_SPAN);
            if span > 0 && !small_src_btlazy_head(&head[..span]) {
                self.small_src_row = SmallSrcRow::Stock;
                self.apply_level(level);
                self.strategy_phase_reset();
                #[cfg(feature = "cfg_dump")]
                self.cfg_flip("small_src_row_stock");
                // The stock row at level 10 is the row matcher: the flip's
                // re-apply armed the attempts verdict, and the same head
                // sample decides it now (the frame is already inside its
                // first matching entry).
                self.resolve_row_attempts();
                self.resolve_deep_effort();
            }
        }
    }

    /// Resolve the row band's attempts verdict from a head sample the
    /// caller holds before the matcher tables are sized (see
    /// [`RowAttempts`]): the multithreaded job paths call this over the
    /// job's strip head before their prefill, which the resolve's table
    /// resize (the Light class's head log at rows 5-8) would otherwise
    /// drop. The sample is final for the job: the first-matching-entry
    /// resolve (`resolve_row_attempts`) must not re-run it from the same
    /// strip's tail. A row the band's small-src swap replaced keeps its
    /// own row.
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    pub(crate) fn consider_row_attempts(&mut self, head: &[u8], level: Level) {
        if !matches!(self.params.strategy, Strategy::Row(_)) || self.dict_frame {
            return;
        }
        let span = head.len().min(ROW_ATTEMPTS_HEAD_SPAN);
        let attempts = if span > 0 && row_attempts_light(&head[..span]) {
            RowAttempts::Light
        } else {
            RowAttempts::Stock
        };
        if attempts != self.row_attempts {
            self.row_attempts = attempts;
            self.apply_level(level);
            #[cfg(feature = "cfg_dump")]
            if matches!(attempts, RowAttempts::Light) {
                self.cfg_flip("row_attempts_light");
            }
        }
        // Armed by the reset and by the Light arm's own re-apply check; the
        // verdict stands for the job regardless of which class it resolved.
        self.row_attempts_pending = None;
    }

    /// Resolve the pending row-band attempts verdict from the frame's
    /// head (see [`RowAttempts`]): a narrow sampled alphabet takes the
    /// reduced candidate budget and the smaller head table for the frame.
    /// Like [`Self::resolve_small_src_row`], this runs at the frame's
    /// first matching entry, where the head sits in the window and before
    /// the scan writes the tables; dictionary frames never resolve (the
    /// head a resolution would sample is dictionary content —
    /// `load_dictionary` cancels the pending verdict).
    fn resolve_row_attempts(&mut self) {
        if let Some(level) = self.row_attempts_pending.take() {
            let head = window_slice(&self.win, self.ext.as_ref());
            let span = head.len().min(ROW_ATTEMPTS_HEAD_SPAN);
            if span > 0 && row_attempts_light(&head[..span]) {
                self.row_attempts = RowAttempts::Light;
                self.apply_level(level);
                #[cfg(feature = "cfg_dump")]
                self.cfg_flip("row_attempts_light");
            }
        }
    }

    /// Resolve the pending deep-row effort verdict from the frame's head
    /// (see [`DeepEffort`]): a narrow sampled alphabet runs the balanced
    /// tier's chain row at the deep level. Like
    /// [`Self::resolve_row_attempts`], this runs at the frame's first
    /// matching entry, where the head sits in the window; a multithreaded
    /// job samples its own strip head, so the verdict is deterministic per
    /// job grid (the rows 5-12 discipline). Dictionary frames never
    /// resolve (the head a resolution would sample is dictionary content —
    /// `load_dictionary` cancels the pending verdict).
    fn resolve_deep_effort(&mut self) {
        if let Some(level) = self.deep_effort_pending.take() {
            let head = window_slice(&self.win, self.ext.as_ref());
            let span = head.len().min(DEEP_EFFORT_HEAD_SPAN);
            if span > 0 && deep_narrow_head(&head[..span]) {
                self.deep_effort = DeepEffort::Narrow;
                self.apply_level(level);
                self.strategy_phase_reset();
                #[cfg(feature = "cfg_dump")]
                self.cfg_flip("deep_effort_narrow");
            }
        }
    }

    /// Resolve the pending btlazy2 domain verdict from the frame's head
    /// (see [`BtDomain`]): a narrow sampled alphabet shrinks the tree ring
    /// and search domain to the probe's shrink reach, a wide head whose
    /// sampled twins sit in the far repeat class keeps the Far geometry,
    /// and every other wide head keeps the stock ladder domain.
    /// The resolve runs at the frame's first matching entry, where the
    /// window holds the frame's first block — the same head span the job
    /// paths resolve from the caller's sample (the btlazy rows run no
    /// pre-split, so the two spans are identical). Entry points holding a
    /// frame body resolve the sparse wide head's promotion earlier through
    /// [`Self::adopt_body_domain`]; the pending path is the head-only
    /// fallback for open streams. The resolve's re-apply takes the
    /// `tables_change` path (the ring log is part of the strategy payload),
    /// and `strategy_phase_reset` re-arms the DUBT-stale clear so the
    /// resized tables start from the frame's own fill.
    fn resolve_bt_domain(&mut self) {
        if let Some(level) = self.bt_domain_pending.take() {
            let head = window_slice(&self.win, self.ext.as_ref());
            let span = head.len().min(BT_DOMAIN_DENSE_SPAN);
            let domain = bt_domain_class(&head[..span]);
            if domain != BtDomain::Far {
                self.bt_domain = domain;
                self.apply_level(level);
                self.strategy_phase_reset();
                #[cfg(feature = "cfg_dump")]
                self.cfg_flip(if matches!(domain, BtDomain::Near) {
                    "bt_domain_near"
                } else {
                    "bt_domain_dense"
                });
            }
        }
    }

    /// Pin the frame's domain class from a head sample the calling entry
    /// point holds (see [`BtDomain`]): the multithreaded job paths, whose
    /// first matching entry resolves over strip bytes rather than the
    /// frame head — a strip tail samples content the head never promised
    /// (the open stream's middle job flipped Near off its strip tail and
    /// lost the frame's [4K, 16M) match class for that job). The class is
    /// per-frame state decided once at the frame's head, so this clears
    /// the pending resolve the reset armed and the job never re-resolves
    /// from its strip window.
    #[cfg_attr(not(feature = "std"), allow(dead_code))]
    pub(crate) fn set_bt_domain(&mut self, domain: BtDomain, level: Level) {
        // The verdict owns only the btlazy2 ladder rows (the resolve's own
        // arming condition); a swapped row (the small-src Opt rows, the
        // dictionary rows) keeps the reset's default and only the pending
        // strip resolve dies here.
        if (13..=15).contains(&level.as_i32())
            && matches!(self.params.strategy, Strategy::BtLazy(_))
            && self.bt_domain != domain
        {
            self.bt_domain = domain;
            self.apply_level(level);
            self.strategy_phase_reset();
        }
        self.bt_domain_pending = None;
        #[cfg(feature = "cfg_dump")]
        self.cfg_flip("bt_domain_job");
    }

    /// Resolve the balanced row's storage verdict from a head sample the
    /// calling entry point holds (see [`BalancedStore`]): the bulk slice
    /// and pledged stream cores see the frame's head before its first
    /// block parses, and those are exactly the frame-continuous paths the
    /// verdict engages on. A [`BalancedStore::Chain`] sample on an
    /// already-stock driver is a no-op, so narrow frames keep the probe's
    /// bytes end to end.
    ///
    /// The dll class's attempts diet resolves from the same sample: the
    /// bare-row class takes [`RowAttempts::Light`] (the twin's reduced
    /// budget, applied by `params_for_row`), every other class resolves
    /// Stock, and the resolved Light keeps the pending row-band verdict
    /// from re-arming on the twin's first matching entry.
    pub(crate) fn consider_balanced_store(&mut self, head: &[u8], level: Level) {
        let (store, attempts) = Self::balanced_verdict(head);
        if store == self.bal_store && attempts == self.row_attempts {
            return;
        }
        self.bal_store = store;
        self.row_attempts = attempts;
        // The twin's attempts verdict is final here: the store's own head
        // sample resolved it (Row's wide class pays the Light budget,
        // RowHead's narrower one keeps Stock), so the pending re-resolution
        // `apply_level` armed must not run — on an MT job its sample would
        // be the strip bytes below the job start, not the frame head.
        self.apply_level(level);
        self.row_attempts_pending = None;
        self.strategy_phase_reset();
        #[cfg(feature = "cfg_dump")]
        self.cfg_flip("balanced_store");
    }

    /// The head sample's storage verdict and its attempt budget: the plain
    /// `Row` class takes the Light budget, every other class Stock.
    fn balanced_verdict(head: &[u8]) -> (BalancedStore, RowAttempts) {
        let span = head.len().min(BALANCED_STORE_HEAD_SPAN);
        let store = balanced_store(&head[..span]);
        let attempts = if store == BalancedStore::Row {
            RowAttempts::Light
        } else {
            RowAttempts::Stock
        };
        (store, attempts)
    }

    /// Reset a state for a frame whose storage verdict the frame head
    /// already resolved (see [`Self::balanced_verdict`]): applying the final
    /// geometry directly keeps the row family's resident tables across
    /// frames instead of rebuilding the chain default and the row twin in
    /// two resizes. The job's strip table half clears or adopts before any
    /// read (see [`DeferredStrip`]), so the kept tables carry no residue.
    pub(crate) fn reset_balanced(&mut self, level: Level, head: &[u8]) {
        let verdict = Self::balanced_verdict(head);
        self.reset_frame(level, Some(verdict));
    }

    /// The frame reset shared by `reset` and `reset_balanced`; `verdict`
    /// pre-resolves the balanced-row storage and attempt budget.
    fn reset_frame(&mut self, level: Level, verdict: Option<(BalancedStore, RowAttempts)>) {
        self.opt_state_dirty = true;
        // The attached dictionary frame's payload table is only half of the
        // single-tree table a plain frame inherits as residue: merge the
        // read-only dictionary half back in before the reset overwrites the
        // geometry, so a plain frame after a dictionary frame sees exactly
        // the table the single-tree restore would have left.
        self.materialize_dict_attach();
        // Teardown of the ended frame's window first: `apply_level`'s
        // capacity policy (grow, and the level-down shrink) runs against
        // an empty buffer, so a shrink never copies the dead prefix.
        self.ext = None;
        self.win.clear();
        self.win_gen = self.win_gen.wrapping_add(1);
        #[cfg(feature = "std")]
        {
            self.dict_btlazy_fill = None;
            self.dict_btlazy_allowed = false;
            self.dict_keep = u64::MAX;
            self.dict_full_len = 0;
            self.clear_dict_screen();
        }
        // The cleared backing's wall span is stale; the frame's first
        // staging re-establishes it.
        #[cfg(debug_assertions)]
        self.win_poison_drop();
        // Every frame starts at the small-src row default (R8's swap): the
        // head verdict is per-frame state, resolved at the first matching
        // entry (see `resolve_small_src_row`).
        self.small_src_row = SmallSrcRow::Btlazy;
        self.dict_frame = false;
        // Every frame starts at the stock deep-row effort: the verdict is
        // per-frame state, resolved at the first matching entry.
        self.deep_effort = DeepEffort::Stock;
        let (bal_store, row_attempts) = match verdict {
            Some(v) => v,
            // The stock default: a frame without a head sample never
            // resolves the storage verdict and cannot inherit another
            // frame's row parse.
            None => (BalancedStore::Chain, RowAttempts::Stock),
        };
        self.row_attempts = row_attempts;
        self.bal_store = bal_store;
        // Every frame starts at the stock domain class (see [`BtDomain`]);
        // the verdict is per-frame state, resolved at the first matching
        // entry like the small-src and attempts verdicts.
        self.bt_domain = BtDomain::Far;
        self.opt_strip_fill = OptStripFill::Ring;
        self.dict_prefix = false;
        self.opt_strip_top = 0;
        self.opt_strip_base = 0;
        self.opt_strip_lo = 0;
        self.apply_level(level);
        if verdict.is_some() {
            // The head sample already resolved the storage verdict: the
            // pending re-resolution would sample a job's strip bytes below
            // its start (see `consider_balanced_store`).
            self.row_attempts_pending = None;
        }
        // Stale opt-table entries from previous frames decode below the
        // window floor once the origin advances past them (read before the
        // cursor zeroes below); the u32 tables need no reset. The DUBT
        // finder carries no origin either, but its clear is deferred to
        // the first searching block (`dubt_stale`): frame positions
        // restart at zero and old absolute positions would alias the new
        // window, while RLE/raw-only frames never read the tables at all.
        // The deferred clear covers the heads only — the ring is
        // unreachable residue once the heads are zeroed (see the BtLazy
        // arm's provenance note).
        self.opt_origin += self.pos + 1;
        // Stash the chain heads' write high-water before the cursor zeroes
        // (see `strip_mark`): the next strip prefill advances `head_origin`
        // past it.
        self.strip_mark = self.strip_mark.max(self.pos);
        // A rolled chain epoch leaves the origin at a negated floor of the
        // ended frame, and fresh frame positions would resolve below it.
        // That regime only arises past the roll bar — where the residue is
        // beyond every reach anyway — so the epoch restarts outright;
        // un-rolled origins keep the don't-clear residue semantics
        // bit-exact.
        if matches!(self.params.strategy, Strategy::Chain(_)) && (self.head_origin as i64) < 0 {
            clear_table(self.tables.heads_mut());
            self.head_origin = 0;
        }
        self.win_base = 0;
        self.pos = 0;
        self.block_end = 0;
        self.anchor = 0;
        self.block_start = 0;
        // Frame positions restart at zero; the fast/dfast tables' residue
        // stays in the documented don't-clear semantics, re-read against
        // the fresh frame's unshifted coordinates.
        self.fast_shift = 0;
        self.strategy_phase_reset();
        self.miss_count = 0;
        self.covered_fill = CoveredFill::Dense;
        self.scan_density = ScanDensity::Plain;
        self.ramp = RampGate::OFF;
        // Matches the decoder's per-frame offset_hist reset.
        self.rep = [1, 4, 8];
        self.rep_pending = 0;
        // The repcode-probe verdict is per-frame evidence (see
        // `btlazy::RepProbes`): a pooled driver must not carry a dead
        // verdict into a frame whose head may be repcode-live.
        self.rep_probes = RepProbes::Full;
        self.lit_lens = DEFAULT_LIT_LENS;
        self.seed_offset = 0;
        self.seed_hits = 0;
        self.seed_budget = 0;
        // The opt parser re-seeds its statistics and re-fills its tree.
        self.next_update = 0;
        self.gap_start = u64::MAX;
        self.gate_hold = false;
        if let Some(ldm) = &mut self.ldm {
            ldm.restart(0);
        }
        self.ldm_deferred = false;
        // The gate's repeat probe is history, not capacity: a pooled state
        // starts each frame as a fresh one (see `seed_gate_probe`).
        if !self.probe.is_empty() {
            self.probe.fill(0);
            self.probe_gen = self.probe_gen.wrapping_add(1);
        }
        self.ldm_seqs.clear();
        self.ldm_feed = None;
        self.ldm_quiet = 0;
        self.ldm_dead = false;
        self.ldm_canary = 0;
        self.ldm_checked = false;
        self.strip_parse = false;
        // A pending job strip dies with the frame: its bytes' owner is gone.
        self.deferred_strip = None;
        self.dict_row = false;
        self.chain_filled = u64::MAX;
        self.opt_state.reset();
    }

    /// Point the window at caller-owned memory: `data` holds the bytes at
    /// absolute offset `base`. The caller must then declare the block to
    /// match with [`Self::set_block`]. `data` must stay alive and unmodified
    /// until the next `adopt_window` or `reset`.
    pub fn adopt_window(&mut self, data: &[u8], base: u64) {
        debug_assert!(self.ext.is_some() || self.win.is_empty());
        debug_assert_ne!(data, &[][..]);
        // The outgoing window is the last one that holds a deferred LDM
        // span's head: flush before the incoming window's base rises past
        // it (the owned-window path flushes in `block_tail` instead).
        if self.ldm_deferred && self.ldm.as_ref().is_some_and(|ldm| base > ldm.fed()) {
            let end = self.win_base + self.ext.as_ref().map_or(0, |e| e.len) as u64;
            self.ldm_fill_through(end);
        }
        self.ext = Some(ExtWindow {
            data: data.as_ptr(),
            len: data.len(),
        });
        self.win_base = base;
    }

    /// Load dictionary content as the frame's match history, for the
    /// owned-window path (call after `reset`, before the first
    /// `block_tail`). The dictionary occupies positions `[0, n)`; frame
    /// data starts at `n`. `rep` is the dictionary's repeated-offset
    /// history (already validated against the content length by the
    /// caller). Content beyond the level's window is unreachable and
    /// dropped. The prefill indexes the surviving content under the
    /// dictionary grid (see `FillGrid::Dictionary`; seed detection
    /// included), so matches into the dictionary cost nothing extra at
    /// scan time.
    pub fn load_dictionary(&mut self, content: &[u8], rep: [u32; 3], level: Level) {
        debug_assert!(self.ext.is_none() && self.win.is_empty() && self.pos == 0);
        // The pending small-src row verdict dies here: the window head a
        // resolution would sample is dictionary content, not the frame's
        // own, so dictionary frames keep R8's swap row at 9/10. The
        // pending attempts verdict dies with it, for the same reason, and
        // the storage verdict stands down with them. The pending domain
        // verdict dies too — a dictionary frame's head is dictionary
        // content, and the small-dict rows own levels 13-15 there anyway.
        self.small_src_pending = None;
        self.row_attempts_pending = None;
        self.deep_effort_pending = None;
        self.bt_domain_pending = None;
        self.bal_store = BalancedStore::Chain;
        self.dict_frame = true;
        // The extended class-swap band (5-8, 11-17) stands down here:
        // `small_dict_row`'s band owns these levels on dictionary frames,
        // and its rows key on the ladder strategy; 9/10 keep R8's swap
        // row, as ever.
        if self.params.small_src && small_src_class_plain_only(level.as_i32()) {
            self.small_src_row = SmallSrcRow::Stock;
            self.apply_level(level);
            self.strategy_phase_reset();
            self.small_src_pending = None;
            self.row_attempts_pending = None;
            self.deep_effort_pending = None;
            self.bt_domain_pending = None;
        }
        let dict_len = content.len() as u64;
        let keep = content.len().min(self.params.window);
        #[cfg(feature = "std")]
        {
            // A load always ends any cached tree fill: the tables' prefix
            // content is the previous dictionary's until the frame's own
            // fill runs.
            self.dict_btlazy_fill = None;
            self.dict_btlazy_allowed = false;
            self.dict_keep = keep as u64;
            self.clear_dict_screen();
            // The full dictionary length (before the window trim): the
            // attached-table payload gate keys on the seeding's
            // `dict + payload` shape against it.
            self.dict_full_len = dict_len;
        }
        let content = &content[content.len() - keep..];
        self.win.clear();
        self.win.extend_from_slice(content);
        self.win_gen = self.win_gen.wrapping_add(1);
        // Borrowed window: no staging happens while ext is set, and the
        // re-extension above moved the walled span.
        #[cfg(debug_assertions)]
        self.win_poison_drop();
        self.win_base = 0;
        self.pos = keep as u64;
        self.anchor = keep as u64;
        self.block_start = keep as u64;
        self.block_end = keep as u64;
        self.rep = rep;
        self.rep_pending = 0;
        // Chain and dfast rows parsing over dictionary content switch to
        // libzstd's small-table dict-row semantics; the knobs alone
        // measurably do nothing (or lose), the combinations convert
        // (fixture grid, 54-file systemd holdout, summed bytes, zstdx-raw
        // dict at -5/-9):
        // - hash width 4: libzstd hashes minMatch bytes, and its small-input tables select width-4
        //   rows for the lazy family at levels 5-12 and dfast at 4 (payload+dict <= 128 KiB);
        //   near-duplicate dict lines diverging at byte 5 are candidates there, invisible to our
        //   5-byte width. Alone the dilution loses (8708 -> 8736 / 8442 -> 8451 B).
        // - accept bar 4: greedy/lazy/lazy2 store any candidate >= 4 (the row's searchLength only
        //   shapes the hash); ours is min_match 5. Worth 103/166 B on top of the rest; without the
        //   width change it does nothing (the 4-byte twins are never candidates).
        // - no offset-pays gate: the far-dict matches the gate rejects (5 bits/byte literal bar)
        //   are exactly the dict's payload — bypassing it is worth 49/95 B on top of the two above.
        // - walk depth x8 of the no-dict budget: the 4-byte table is dilute; the newest-first walk
        //   needs the extra attempts to reach older dict twins (x2: 8640/8278; x4: 8551/8269; x8:
        //   8518/8259, already past the zstd CLI's 8272; x16: 8499/8259).
        // Combined at x8: -5 raw 8708 -> 8518 (CLI 8230), -9 raw
        // 8442 -> 8259. The dfast row's width-4 short hash carries no extra
        // knobs (its accept bar is already 4 and its probes are
        // single-candidate); the long probe stays 8-byte — libzstd's dfast
        // hashes 8 there whatever the row. Dict frames are not a hot path
        // (1.4 ms/file on the fixture at -5/-9 either way); no-dict params
        // and widths stay put (byte-identical no-dict output).
        // R50 span test: the width-4 dict-row semantics are tuned for the
        // small-payload regime (the fixture grid's <= 16 KiB payloads,
        // where the parse lives inside the dict's dense twin field) and
        // dilute a large homogeneous frame — 32 MiB json paid +2.1/+17.7%
        // vs plain-ST at fast/balanced (dict-ST 6,472,761 vs 6,336,107 at
        // -3, 5,486,229 vs 4,661,011 at -9): the 4-byte candidate classes
        // bury the far twins a large frame parses for, and every accepted
        // ml-4 match fragments the sequence stream. Above
        // DICT_ROW_SPAN_MAX (payload + dict, `self.shape.len` — libzstd's
        // own rSize key and 256 KB table boundary, above which its rows
        // are all stock) the width disarms: width-5 hashing, stock
        // min_match, miss ramp and offset-pays gate. The x8 chain walk
        // budget stays armed at every dict span — with the stock width the
        // deep walk converts on large frames too (32 MiB dict-ST -9:
        // json 4,697,443 -> 4,589,941, text 61,797 -> 59,827; it was the
        // width that made it lose here). An unknown span keys the same
        // ceiling by the dict's own size — libzstd's unpledged dict stream
        // resolves its table from `ZSTD_getCParamRowSize`'s unknown arm,
        // which wraps CONTENTSIZE_UNKNOWN + dictSize + 500 to
        // dictSize + 499, so a dict past the ceiling runs its large table
        // there too (R53; both our streaming cores keep the span `None`).
        let dict_rows_armed = match self.shape.len {
            Some(span) => span <= DICT_ROW_SPAN_MAX,
            None => dict_len + 499 <= DICT_ROW_SPAN_MAX,
        };
        if dict_rows_armed
            && matches!(
                self.params.strategy,
                Strategy::Chain(_) | Strategy::Dfast(_) | Strategy::Row(_)
            )
        {
            self.dict_row = true;
        }
        if dict_rows_armed && matches!(self.params.strategy, Strategy::Chain(_) | Strategy::Row(_))
        {
            self.params.min_match = MIN_MATCH as u32;
        }
        if matches!(self.params.strategy, Strategy::Chain(_)) {
            self.params.search_depth *= 8;
        }
        // libzstd resolves a copied dictionary frame's parameters by the
        // PAYLOAD's size alone — the dict's bytes are match-state content,
        // not counted (`ZSTD_getCParamRowSize` on the loadDictionary route):
        // a payload <= 16 KiB selects the <= 16 KiB clevels table (verified
        // per knob on the fixture: overriding the CLI's default -4/-12/-16
        // row value by value — wlog/clog/hlog/slog/mml/tlen — leaves its
        // output byte-identical; its rows 4-8 are plain-chain greedy/lazy/
        // lazy2 at W14/H14/C14, 9-10 btlazy2, 11-12 btopt, 13-15 btultra,
        // 16+ btultra2, all at C15). Our ladder keeps the large-table
        // strategy classes with only window/hash clamps — the -4..-8 and
        // -11..-17 dict residues — so the frame adopts the small-table row
        // wholesale: the chain rows 4-8 and the opt rows 11-22 (the tree
        // rows 9-10 stay ours; the fixture has them at or past the CLI).
        // The frame window keeps its shape-clamped size (>= libzstd's
        // W14): the swap targets the strategy class and table geometry,
        // not the reach. Unknown payload sizes (unpledged streams) keep
        // the large-table row, like libzstd's CONTENTSIZE_UNKNOWN. The
        // swap is a fixture-tuned deviation keyed on the payload alone —
        // libzstd's rSize counts the dict too (verified on the 1.5.7
        // reference: a 100 KiB dict + 4 KiB payload runs the <= 128 KiB
        // table's dfast row) — and it holds only inside the armed span:
        // above `DICT_ROW_SPAN_MAX` libzstd runs stock rows whatever the
        // payload, and a huge dict leaves the <= 16 KiB geometry dilute
        // (H14 tables over ~20x their content; R53).
        let payload = self.shape.len.map(|n| n.saturating_sub(dict_len));
        if let Some(payload) = payload
            && payload <= SMALL_DICT_PAYLOAD_MAX
            && dict_rows_armed
        {
            match small_dict_row(level.as_i32(), self.params.window, self.shape) {
                // Chain depths are tuned past libzstd's 1<<S
                // (16/8/16/64/256): the dict's dense twin field converts
                // extra attempts at 4-6 (fixture sweep 1x/4x/8x: -4
                // +1.6/+0.9/+0.8%, -5 +3.0/+1.4/+1.2%, -6 +2.4/+2.1/flat,
                // 7-8 flat from 64/256 up — re-confirmed saturated under
                // the R12 ring/hash/fill geometry).
                Some(SmallDictRow::Chain { depth, lazy }) => {
                    let mut row = self.params;
                    row.hash_log = SMALL_DICT_HASH_LOG;
                    row.strategy = Strategy::Chain(SMALL_DICT_CHAIN_LOG);
                    row.search_depth = depth;
                    row.lazy_depth = lazy;
                    row.min_match = MIN_MATCH as u32;
                    self.dict_row = true;
                    // The adopted row starts from fresh tables whatever
                    // the previous family left (a kept dfast/row buffer
                    // would seed the head with foreign-layout entries on
                    // <= 8 KiB frames, where the logs clamp to 14).
                    self.tables.force_fresh();
                    self.resize_tables(&row);
                    self.params = row;
                },
                // The opt rows keep the table's searchLog and hashLog
                // (ring C15) with the price model, searchLength and
                // targetLength tuned past the table rows on the fixture
                // (see `small_dict_opt_row`): the early-stop targetLength
                // and btopt's integer prices each lose 1-2.5 pp raw here,
                // and the knobs saturate — every level 11-22 parses to the
                // same bytes. The tree indexes the dictionary lazily from
                // `next_update` 0 (the `fill_window_grid` arm below),
                // matching libzstd's load-time `ZSTD_updateTree` coverage.
                Some(SmallDictRow::Opt(row)) => {
                    self.resize_tables(&row);
                    self.params = row;
                },
                None => {},
            }
        } else if dict_rows_armed && payload.is_some() {
            // The mid-band dictionary row for the btopt rows (the knob
            // semantics on [`midband_dict_opt_row`]): the mid-band dll
            // dictionary cells read 350-620 B behind the reference on the
            // stock rows while every btultra row reads ahead.
            midband_dict_opt_row(&mut self.params.strategy);
        }
        // The owned window is filled above; prefill over the caller's slice
        // avoids the self-borrow (identical bytes). The dictionary grid:
        // libzstd fills dictionary content more densely than an mt strip
        // (see FillGrid::Dictionary) — small payloads parse against this
        // window, so candidate coverage dominates.
        self.fill_window_grid(
            content,
            0,
            FillGrid::Dictionary,
            StripFill::Job,
            SHARED_PREFILL_STRIDE,
        );
        self.dict_prefix = true;
    }

    /// libzstd's `ZSTD_rescaleFreqs` dictionary branch: a formatted
    /// dictionary's own entropy tables are the opt family's first-block
    /// price prior (no statistics parse runs on a dictionary frame).
    pub fn seed_opt_prices_from_dict(
        &mut self,
        huff: &crate::huff0::huff0_encoder::HuffmanTable,
        ll: &crate::fse::fse_encoder::FSETable,
        ml: &crate::fse::fse_encoder::FSETable,
        of: &crate::fse::fse_encoder::FSETable,
    ) {
        let ultra = match self.params.strategy {
            Strategy::Opt(knobs) => knobs.ultra,
            _ => return,
        };
        if ultra {
            self.opt_state
                .seed_from_dict_tables::<true>(huff, ll, ml, of);
        } else {
            self.opt_state
                .seed_from_dict_tables::<false>(huff, ll, ml, of);
        }
    }

    /// Declare `[start, end)` (absolute offsets inside the adopted window)
    /// as the block to match next. Matching restarts at `start`; the history
    /// below it is only a match source.
    pub fn set_block(&mut self, start: u64, end: u64) {
        debug_assert!(start >= self.win_base);
        debug_assert!(end <= self.win_base + self.ext.as_ref().map_or(0, |e| e.len) as u64);
        self.pos = start;
        self.block_start = start;
        self.block_end = end;
        self.anchor = start;
    }

    /// Forbid repcode references until three literal-offset sequences have
    /// rewritten the repeated-offset history. Used by multithreaded jobs
    /// that start mid-frame: the decoder's history there is unknown, and a
    /// repcode reference to a stale value would copy from the wrong place.
    /// Mirrors libzstd's `ZSTD_invalidateRepCodes`.
    pub fn gate_repcodes(&mut self) {
        self.rep_pending = 3;
    }

    /// Arm the deep-offset ramp for a job that starts at `job_start`
    /// (see `RampGate`); `depth == 0` disarms it. Job zero needs no ramp:
    /// no output exists below the frame start, so cross-boundary reads are
    /// impossible there.
    ///
    /// Panics on the tree rows (`BtLazy`, `Opt`): their parses never read
    /// the gate, so an armed ramp would be silently ignored — the frame
    /// stays legal, but a piece-decode experiment on it measures nothing
    /// (crossing reads of unbounded shallowness fail the executor's
    /// validation or, worse, slip past it). Fail fast instead. The wiring
    /// points for a real integration: in `dubt::find_best` the rep loop
    /// and the sorted descent (band rejection per candidate); in
    /// `btlazy::run_block_lazy` the depth-0 and offset-2 `rep_probe`s, the
    /// literal-offset backward extension (floor at the boundary, like
    /// `RampGate::ext_floor`) and the LDM far-candidate validation; the
    /// opt family needs the same over its DP collection walk.
    pub fn arm_ramp(&mut self, job_start: u64, depth: u64) {
        assert!(
            !matches!(self.params.strategy, Strategy::BtLazy(_) | Strategy::Opt(_)),
            "the deep-offset ramp is not wired into the btlazy2/opt parses (it holds for the \
             fast/dfast/chain rows only); refusing to arm",
        );
        self.ramp = if depth == 0 {
            RampGate::OFF
        } else {
            RampGate {
                start: job_start,
                end: job_start.saturating_add(depth),
                depth,
            }
        };
    }

    /// Prepare the matcher for a multithreaded job and index a strip of
    /// borrowed history — `data` holds the bytes at absolute offset `base` —
    /// into the search tables, so a scan that starts after it can match into
    /// it (the job path adopts the previous job's tail as match window;
    /// without this pass the tables hold no position inside that window and
    /// sequences never reference it). Grid positions are linked
    /// oldest-to-newest, keeping the newest-wins order the walks rely on.
    /// The opt strategies need no explicit fill: their tree fills lazily
    /// from `next_update`, so rewinding it to the strip start makes the
    /// first search index the strip through the regular tree-fill path.
    ///
    /// The u32 head tables are zeroed first, even for an empty strip: the
    /// pooled state carries whatever earlier jobs — this frame or a
    /// previous one — left, and a leftover entry that decodes into the
    /// window with matching bytes is a legal-looking candidate whose
    /// presence depends on which worker ran which job. Clearing makes the
    /// candidates a function of this job's strip and scan alone, so the
    /// frame bytes stay reproducible; libzstd's job path clears its tables
    /// per job for the same reason. The chain strategy's link table needs
    /// no clear: a chain slot is only ever read at a candidate position,
    /// and candidates arise only from the cleared head table or from head
    /// inserts this job links on the spot (`insert_linked_at` — the
    /// link-less form once let a pooled previous job's slot resolve a
    /// head-hopped candidate, making the output claim-order-dependent);
    /// slots below this job's inserts stay stale and unreachable. The
    /// dfast `chain` buffer is a second probed head table and is cleared.
    /// The opt tables need no clear (their entries carry the coordinate
    /// origin, advanced by the per-job reset).
    /// An MT job adopting `data` as its history strip at absolute offset
    /// `base`: [`Self::prefill_window`]'s full semantics, with the opt
    /// rows' tree fill bounded to one ring of the strip's tail
    /// ([`Self::opt_tree_strip`]) — an assignment, not a further min: a
    /// fresh state's cursor sits at 0 and a pooled one at the previous
    /// job's end, and both must land on the bound, not under it. The LDM
    /// block inside `prefill_window` still ingests the whole strip (the
    /// far class's server on armed frames; the whole-strip-halved form is
    /// dll100-gated, see dev/negative).
    #[cfg(feature = "std")]
    pub(crate) fn prefill_job_strip(&mut self, data: &[u8], base: u64) {
        self.prefill_job_strip_fill(data, base, StripFill::Job);
    }

    /// [`Self::prefill_job_strip`]'s table half: the per-job clear, grid
    /// fill, gate replay and seed scan, with the LDM state left to the
    /// shared prefix fill's adopter ([`Self::adopt_strip_ldm`]).
    #[cfg(feature = "std")]
    pub(crate) fn prefill_job_strip_ldm(&mut self, data: &[u8], base: u64) {
        self.prefill_job_strip_fill(data, base, StripFill::DeferredLdm);
    }

    #[cfg(feature = "std")]
    fn prefill_job_strip_fill(&mut self, data: &[u8], base: u64, fill: StripFill) {
        self.defer_job_strip_prefill(data, base);
        self.fill_window_grid(data, base, FillGrid::Strip, fill, SHARED_PREFILL_STRIDE);
        if matches!(self.params.strategy, Strategy::Opt(_)) {
            let tree_back = Self::opt_tree_strip(&self.params, self.opt_strip_fill);
            let bound = base + (data.len() as u64).saturating_sub(tree_back);
            self.next_update = self.next_update.max(bound);
            // The far window below the fill bound runs at the coarser far
            // floor. An empty strip (job zero) leaves both at zero.
            self.opt_strip_base = self.next_update;
            self.opt_strip_top = base + data.len() as u64;
            // Jobs with the serial LDM feed armed keep the stock far-tier
            // sweep; the reach head fill stands down there.
            self.opt_strip_lo = if self.ldm_feed.is_none() {
                base
            } else {
                self.opt_strip_base
            };
        }
    }

    /// Arm the table half and the seed scan of the prefill
    /// [`Self::prefill_job_strip`] runs for the job's first table-touching
    /// block instead (see [`DeferredStrip`]). The chain rows keep the eager
    /// fill: their grid is reach-tailed ([`Self::strip_fill_floor`]) and
    /// their per-job epoch advance rides it. The row family's grid is
    /// reach-tailed too, its seed scan spans the whole strip, and an
    /// incompressibility-gated job reads none of them.
    #[cfg(feature = "std")]
    fn defer_job_strip_prefill(&mut self, data: &[u8], base: u64) {
        self.deferred_strip = match self.params.strategy {
            Strategy::Row(_) => Some(DeferredStrip {
                data: data.as_ptr(),
                len: data.len(),
                base,
                kind: DeferredKind::Own,
            }),
            _ => None,
        };
    }

    /// Run a deferred strip's table half (see [`DeferredStrip`]) ahead of the
    /// first table-touching block's own inserts: the stock clear, grid fill
    /// and seed scan, or the shared row-strip adoption that demands the
    /// calling thread's build.
    #[cfg(feature = "std")]
    fn flush_deferred_strip(&mut self) {
        let Some(p) = self.deferred_strip.take() else {
            return;
        };
        match p.kind {
            DeferredKind::Own => self.flush_own_strip(p.data, p.len, p.base),
            DeferredKind::Shared { share, poison } => {
                let gate = SharedRowStripGate {
                    // SAFETY: the monitor lives on the posting thread's stack
                    // for the whole job scope, and this block runs inside it.
                    share: unsafe { &*share },
                    // SAFETY: the poison lives beside the monitor for the
                    // same scope.
                    poison: unsafe { &*poison },
                };
                match gate.demand(p.base + p.len as u64) {
                    Some(shared) => {
                        // SAFETY: the job view outlives the job (the
                        // `adopt_window` contract), and the prefill handed
                        // this driver that strip.
                        let data = unsafe { core::slice::from_raw_parts(p.data, p.len) };
                        let spare = self.adopt_row_strip_shared(shared, data);
                        let mut g = gate.share.lock();
                        g.published.push(SharedStripEntry::Spare(spare));
                    },
                    None => self.flush_own_strip(p.data, p.len, p.base),
                }
            },
        }
    }

    /// The stock per-job table half: clear, row grid fill from the reach
    /// tail and seed scan. Also the shared adoption's abort fallback while
    /// the frame unwinds.
    #[cfg(feature = "std")]
    fn flush_own_strip(&mut self, data_ptr: *const u8, len: usize, base: u64) {
        #[cfg(feature = "job_trace")]
        let trace_clear = std::time::Instant::now();
        clear_table(self.tables.heads_mut());
        // A kept row table (`reset_balanced`) carries its previous head bytes
        // into the shared-abort fallback that skips `fill_window_grid`'s clear.
        self.row_heads.fill(0);
        #[cfg(feature = "job_trace")]
        super::job_trace::add_clear(trace_clear);
        // SAFETY: the job view outlives the job (the `adopt_window`
        // contract), and the prefill handed this driver that strip.
        let data = unsafe { core::slice::from_raw_parts(data_ptr, len) };
        if data.len() >= HASH_READ {
            let last = data.len() - HASH_READ;
            self.row_grid_fill_at(data, base, self.strip_fill_floor(last), last);
            self.acquire_seed(data, last);
        }
    }

    /// Report a still-pending deferred strip at job end: an adopter that
    /// never touched a table releases the build demand count.
    #[cfg(feature = "std")]
    pub(crate) fn finish_deferred_strip(&mut self) {
        let Some(p) = self.deferred_strip.take() else {
            return;
        };
        if let DeferredKind::Shared { share, poison } = p.kind {
            let gate = SharedRowStripGate {
                // SAFETY: same posting-scope contract as
                // `flush_deferred_strip`.
                share: unsafe { &*share },
                // SAFETY: same posting-scope contract.
                poison: unsafe { &*poison },
            };
            gate.finish_without_demand();
        }
    }

    /// Install or clear the frame-level LDM split cache for the next stock
    /// strip fill (see [`super::ldm::LdmSplitCache`]): `abs_base` is the
    /// absolute frame offset of the job view's index 0, and the cached
    /// fills' window view starts there. The stream core sets it around one
    /// armed job's parse and clears it before the driver returns to its
    /// pool.
    #[cfg(feature = "std")]
    pub(crate) fn set_ldm_split_cache(
        &mut self,
        cache: Option<&alloc::sync::Arc<super::ldm::LdmSplitCache>>,
        abs_base: u64,
    ) {
        self.ldm_splits = cache.cloned();
        self.ldm_splits_abs_base = abs_base;
    }

    /// Capture the current strip-fill state (see [`StripSnapshot`]):
    /// valid right after `prefill_window`/`strip_fill_continue` on a
    /// chain-row driver, where the strip fill is the head/chain grid plus
    /// the LDM split pass.
    #[cfg(feature = "std")]
    pub(crate) fn snapshot_strip_fill(&self, upto: u64) -> StripSnapshot {
        debug_assert!(matches!(self.params.strategy, Strategy::Chain(_)));
        StripSnapshot {
            tables: self.tables.clone(),
            ldm: self.ldm.as_ref().map(LdmState::snapshot),
            origin: self.head_origin,
            upto,
        }
    }

    /// The shared strip's builder half: the strip grid fill over the shared
    /// span and nothing else — the adopters run their own stock-span LDM
    /// state, gate replay and seed scan, so the builder's copies of all
    /// three are discarded work (see [`RowSharedStrip`]'s fields).
    #[cfg(feature = "std")]
    pub(crate) fn fill_row_strip_shared_build(&mut self, data: &[u8], base: u64, stride: usize) {
        debug_assert!(matches!(stride, PREFILL_STRIDE | SHARED_PREFILL_STRIDE));
        self.fill_window_grid(data, base, FillGrid::Strip, StripFill::Snapshot, stride);
    }

    /// Continue the shared strip's build grid from the prefix `[base, base +
    /// from)` to `[base, base + data.len())`: the row grid's cycling heads
    /// resume at the aligned cut a from-scratch fill of the longer prefix
    /// would next take, so incremental boundary snapshots match the
    /// from-scratch fills at every cut.
    #[cfg(feature = "std")]
    pub(crate) fn fill_row_strip_shared_segment(
        &mut self,
        data: &[u8],
        base: u64,
        from: u64,
        stride: usize,
    ) {
        debug_assert!(matches!(self.params.strategy, Strategy::Row(_)));
        debug_assert!(matches!(stride, PREFILL_STRIDE | SHARED_PREFILL_STRIDE));
        if data.len() < HASH_READ {
            return;
        }
        let last = data.len() - HASH_READ;
        self.row_grid_fill_shared(data, base, from, last, stride);
    }

    /// [`Self::row_grid_fill`] at the shared builder's grid spacing.
    #[cfg(feature = "std")]
    fn row_grid_fill_shared(
        &mut self,
        data: &[u8],
        base: u64,
        from: u64,
        last: usize,
        stride: usize,
    ) {
        let idx = (from as usize).saturating_sub(HASH_READ).div_ceil(stride) * stride;
        let hash_log = self.params.hash_log;
        let width = ChainHashWidth::of(self.dict_row);
        let tables = RowHandle::at(
            self.tables.buf_mut().as_mut_ptr(),
            self.row_heads.as_mut_ptr(),
            self.row_heads.len(),
        );
        let Strategy::Row(row_log) = self.params.strategy else {
            unreachable!();
        };
        match row_log {
            4 => row_fill_grid::<4>(tables, data, hash_log, width, idx, last, stride, base),
            5 => row_fill_grid::<5>(tables, data, hash_log, width, idx, last, stride, base),
            _ => row_fill_grid::<6>(tables, data, hash_log, width, idx, last, stride, base),
        }
    }

    /// The shared strip's build capture: the row family's whole entry
    /// table plus the cycling heads (the pair a per-job fill clears
    /// together) after the fill covered `[0, upto)`. A spare pair of the
    /// same geometry is copied into in place (its resident mapping keeps
    /// the copy from faulting fresh pages); `None` allocates a fresh one.
    #[cfg(feature = "std")]
    pub(crate) fn row_strip_snapshot(
        &self,
        upto: u64,
        spare: Option<RowStripTables>,
    ) -> RowSharedStrip {
        debug_assert!(matches!(self.params.strategy, Strategy::Row(_)));
        let tables = match spare.filter(|s| {
            s.tables.len() == self.tables.len() && s.row_heads.len() == self.row_heads.len()
        }) {
            Some(mut s) => {
                s.tables.reuse_from(&self.tables);
                s.row_heads.clone_from_slice(&self.row_heads);
                s
            },
            None => RowStripTables {
                tables: self.tables.clone(),
                row_heads: self.row_heads.clone(),
            },
        };
        RowSharedStrip { tables, upto }
    }

    /// [`Self::row_strip_snapshot`] for the last boundary: the builder's
    /// live pair moves into the returned snapshot and a matching spare
    /// becomes the builder's resident pair; a spare of another geometry
    /// falls back to the copy form.
    #[cfg(feature = "std")]
    pub(crate) fn row_strip_snapshot_move(
        &mut self,
        upto: u64,
        spare: Option<RowStripTables>,
    ) -> RowSharedStrip {
        debug_assert!(matches!(self.params.strategy, Strategy::Row(_)));
        match spare.filter(|s| {
            s.tables.len() == self.tables.len() && s.row_heads.len() == self.row_heads.len()
        }) {
            Some(spare) => {
                let old_tables = core::mem::replace(&mut self.tables, spare.tables);
                let old_heads = core::mem::replace(&mut self.row_heads, spare.row_heads);
                RowSharedStrip {
                    tables: RowStripTables {
                        tables: old_tables,
                        row_heads: old_heads,
                    },
                    upto,
                }
            },
            None => self.row_strip_snapshot(upto, None),
        }
    }

    /// Arm one shared-strip adopter: the table-independent half runs now (the
    /// gap and latch flags, the LDM restart with its strip fill deferred to
    /// the next consumer, the uniform scan and the gate replay), while the
    /// table half (the shared prefix clone and the seed scan) waits for the
    /// job's first table-touching block (see [`Self::flush_deferred_strip`]).
    /// An all-gated job therefore reads neither the build nor the tables.
    #[cfg(feature = "std")]
    pub(crate) fn arm_job_strip_shared(
        &mut self,
        strip_win: &[u8],
        strip_base: u64,
        gate: SharedRowStripGate<'_>,
    ) {
        debug_assert!(matches!(self.params.strategy, Strategy::Row(_)));
        self.gap_start = u64::MAX;
        self.gate_hold = false;
        self.strip_parse = true;
        self.ldm_quiet = 0;
        self.ldm_dead = false;
        self.ldm_canary = 0;
        if let Some(ldm) = &mut self.ldm {
            ldm.restart(strip_base);
            self.ldm_deferred = strip_win.len() >= super::ldm::MIN_MATCH_LENGTH;
        } else {
            self.ldm_deferred = false;
        }
        #[cfg(feature = "job_trace")]
        let trace_gate = std::time::Instant::now();
        let uniform = super::util::is_uniform(strip_win);
        self.seed_gate_probe(strip_win, uniform);
        #[cfg(feature = "job_trace")]
        super::job_trace::add_row_adopt(super::job_trace::RowAdoptPhase::Gate, trace_gate);
        self.deferred_strip = Some(DeferredStrip {
            data: strip_win.as_ptr(),
            len: strip_win.len(),
            base: strip_base,
            kind: DeferredKind::Shared {
                share: gate.share,
                poison: gate.poison,
            },
        });
    }

    /// The shared strip's adopter, table half: take the prefix snapshot
    /// ending at this job's start in place of the per-job clear-plus-fill.
    /// The snapshot's newest entries per row are the job's own near history,
    /// so no stock-strip replay follows (see [`RowSharedStrip`]); the seed
    /// scan still reads the job's stock strip span. The snapshot is owned
    /// by this adopter alone, so its tables move in place of a copy and the
    /// driver's previous pair returns for the build's next snapshot.
    #[cfg(feature = "std")]
    pub(crate) fn adopt_row_strip_shared(
        &mut self,
        shared: RowSharedStrip,
        strip_win: &[u8],
    ) -> RowStripTables {
        debug_assert!(matches!(self.params.strategy, Strategy::Row(_)));
        #[cfg(feature = "job_trace")]
        let trace_clone = std::time::Instant::now();
        self.dubt_head = HeadPhase::Off;
        self.bt_step = BtStepPhase::Off;
        self.dict_prefix = false;
        let RowStripTables { tables, row_heads } = shared.tables;
        debug_assert_eq!(self.tables.len(), tables.len());
        debug_assert_eq!(self.row_heads.len(), row_heads.len());
        let old_tables = core::mem::replace(&mut self.tables, tables);
        let old_heads = core::mem::replace(&mut self.row_heads, row_heads);
        #[cfg(feature = "job_trace")]
        super::job_trace::add_row_adopt(super::job_trace::RowAdoptPhase::Clone, trace_clone);
        if strip_win.len() >= HASH_READ {
            let last = strip_win.len() - HASH_READ;
            self.acquire_seed(strip_win, last);
        }
        RowStripTables {
            tables: old_tables,
            row_heads: old_heads,
        }
    }

    /// Continue this driver's own strip fill from `[base, base + from)`
    /// to `[base, data.len())` — the adopter's half of the shared prefix
    /// fill (see [`StripSnapshot`] and [`LdmPrefixSnapshot`]). No clears,
    /// no seed: exactly the work a from-scratch `prefill_window` over the
    /// longer span would still do after having filled the shorter one,
    /// resumed at a freeze point (see `strip_fill_segment`).
    #[cfg(feature = "std")]
    pub(crate) fn strip_fill_continue(&mut self, data: &[u8], base: u64, from: u64) {
        debug_assert!(matches!(
            self.params.strategy,
            Strategy::Chain(_) | Strategy::Row(_)
        ));
        self.ldm_deferred = false;
        if let Some(ldm) = self.ldm.as_mut() {
            debug_assert_eq!(ldm.fed(), base + from);
            if data.len() as u64 > from {
                #[cfg(feature = "job_trace")]
                let trace_ldm = std::time::Instant::now();
                ldm.fill(data, base, base + from, base + data.len() as u64);
                #[cfg(feature = "job_trace")]
                crate::encoding::job_trace::add_adopt_ldm(trace_ldm);
            }
        }
        if data.len() < HASH_READ {
            return;
        }
        let last = data.len() - HASH_READ;
        #[cfg(feature = "job_trace")]
        let trace_chain = std::time::Instant::now();
        self.strip_grid_fill(data, base, from, last);
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_adopt_chain(trace_chain);
    }

    /// The builder's half of the shared prefix fill: advance the strip
    /// fill from `[base, base + from)` to the first LDM batch-freeze at
    /// or beyond `soft` (bounded by `data.len()`), returning the absolute
    /// freeze point — the boundary a snapshot may be taken at (see
    /// `LdmState::fill_to_freeze` for why freeze points are the exact
    /// boundaries). `None` when no freeze lands before `data.len()`.
    #[cfg(feature = "std")]
    pub(crate) fn strip_fill_segment(
        &mut self,
        data: &[u8],
        base: u64,
        from: u64,
        soft: u64,
    ) -> Option<u64> {
        debug_assert!(matches!(
            self.params.strategy,
            Strategy::Chain(_) | Strategy::Row(_)
        ));
        #[cfg(feature = "job_trace")]
        let trace_ldm = std::time::Instant::now();
        let upto = self.ldm.as_mut().and_then(|ldm| {
            debug_assert_eq!(ldm.fed(), base + from);
            if data.len() as u64 > from {
                ldm.fill_to_freeze(data, base, base + from, base + data.len() as u64, soft)
            } else {
                None
            }
        });
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_spf_ldm(trace_ldm);
        let upto = upto?;
        // The grid fill covers the same prefix [0, upto): its stride
        // alignment resumes from `from` and its extent is the freeze
        // point's HASH_READ margin, exactly as a from-scratch fill of
        // that prefix would cover.
        if upto > base + HASH_READ as u64 {
            #[cfg(feature = "job_trace")]
            let trace_chain = std::time::Instant::now();
            self.strip_grid_fill(data, base, from, (upto - base - HASH_READ as u64) as usize);
            #[cfg(feature = "job_trace")]
            crate::encoding::job_trace::add_spf_chain(trace_chain);
        }
        Some(upto)
    }

    /// Adopt a prefix snapshot as this job's strip prefill and continue
    /// the fill to this job's own strip end: `data` is the job's whole
    /// strip at absolute offset `base`, `snap.upto` the prefix the
    /// snapshot covers. Table contents afterwards are bit-identical to
    /// `prefill_window(data, base)`; the non-table fields mirror it too,
    /// and the job-start seed scan runs per job (it reads the strip tail).
    #[cfg(feature = "std")]
    pub(crate) fn adopt_strip_snapshot(&mut self, snap: &StripSnapshot, data: &[u8], base: u64) {
        debug_assert!(matches!(self.params.strategy, Strategy::Chain(_)));
        debug_assert_eq!(self.tables.len(), snap.tables.len());
        debug_assert_eq!(self.tables.head_len(), snap.tables.head_len());
        debug_assert!(snap.upto <= base + data.len() as u64);
        self.dubt_head = HeadPhase::Off;
        self.bt_step = BtStepPhase::Off;
        self.tables.clone_from(&snap.tables);
        // The snapshot's entries carry the builder's origin; the full
        // table copy leaves no adopter residue, so no invalidation is
        // needed — the origins simply swap.
        self.head_origin = snap.origin;
        self.gap_start = u64::MAX;
        self.gate_hold = false;
        self.strip_parse = true;
        self.ldm_quiet = 0;
        self.ldm_dead = false;
        self.ldm_canary = 0;
        match (&mut self.ldm, &snap.ldm) {
            (Some(ldm), Some(snap_ldm)) => ldm.restore(snap_ldm),
            (None, None) => {},
            _ => unreachable!("same row params arm LDM identically"),
        }
        // The adopter's probe walk collapses on a uniform strip exactly
        // like the from-scratch fill's (the remainder fill below stays on
        // the stock loop — snapshot continuations are alive-frame
        // exotica, not the zeros-class fast path).
        let uniform = super::util::is_uniform(data);
        self.seed_gate_probe(data, uniform);
        self.strip_fill_continue(data, base, snap.upto - base);
        if data.len() < HASH_READ {
            return;
        }
        let last = data.len() - HASH_READ;
        self.acquire_seed(data, last);
    }

    /// Adopt a shared prefix fill's LDM state (see
    /// [`LdmPrefixSnapshot`]) as this job's strip prefill: `data` is the
    /// job's whole strip at absolute offset `base`, and its table half
    /// already ran the stock per-job fill ([`Self::prefill_job_strip_ldm`]).
    /// The snapshot covers `[0, snap.upto)`, so the fill continues to the
    /// strip's end and the LDM table afterwards is bit-identical to
    /// `prefill_window(data, base)`'s.
    #[cfg(feature = "std")]
    pub(crate) fn adopt_strip_ldm(&mut self, snap: &LdmPrefixSnapshot, data: &[u8], base: u64) {
        debug_assert!(matches!(
            self.params.strategy,
            Strategy::Chain(_) | Strategy::Row(_)
        ));
        debug_assert!(snap.upto >= base);
        debug_assert!(snap.upto <= base + data.len() as u64);
        let Some(ldm) = self.ldm.as_mut() else {
            unreachable!("same row params arm LDM identically");
        };
        ldm.restore(&snap.ldm);
        self.ldm_deferred = false;
        self.ldm_quiet = 0;
        self.ldm_dead = false;
        self.ldm_canary = 0;
        debug_assert_eq!(ldm.fed(), snap.upto);
        if data.len() as u64 > snap.upto - base {
            #[cfg(feature = "job_trace")]
            let trace_ldm = std::time::Instant::now();
            ldm.fill(data, base, snap.upto, base + data.len() as u64);
            #[cfg(feature = "job_trace")]
            crate::encoding::job_trace::add_adopt_ldm(trace_ldm);
        }
    }

    /// Reset the incompressibility gate's repeat probe to exactly the
    /// prefilled history: the per-block sample pass `skip_if_incompressible`
    /// accumulates, replayed over the strip up front — same block-sized
    /// segments, same per-segment stride — so the filter ends where a
    /// from-scratch scan of the strip would have left it (block-phase
    /// included: a repeat at a block-multiple displacement finds its twin
    /// on the segment grid a scan would have planted, which a single
    /// whole-strip stride misses for most phases). A block whose only
    /// twins sit inside the job's matchable history — near twins in a
    /// reach strip, far twins in a window strip the armed LDM serves —
    /// then probes a hit instead of gating. The clear matters as much as
    /// the replay: a pooled matcher's probe otherwise carries whatever
    /// earlier jobs sampled, so the gate's verdicts (and the frame bytes)
    /// depended on which worker ran which job.
    fn seed_gate_probe(&mut self, data: &[u8], uniform: bool) {
        self.probe_gen = self.probe_gen.wrapping_add(1);
        if self.probe.is_empty() {
            if data.len() < GATE_MIN_BLOCK {
                return;
            }
            self.probe.resize(1 << GATE_PROBE_LOG, 0);
        } else {
            self.probe.fill(0);
            // The clear is the whole replay for a strip that cannot hold
            // one gate block: the uniform sample below would read off a
            // zero-length strip's dangling pointer (a pooled probe warm
            // from a previous job met an empty segment at a freeze
            // boundary and faulted at address 1).
            if data.len() < GATE_MIN_BLOCK {
                return;
            }
        }
        if uniform {
            // Every sample of a uniform strip hashes to one slot with one
            // tag: the walk's final table is the clear plus a single
            // store (any position reads the same 8 bytes).
            let h = read8(data, 0).wrapping_mul(GATE_HASH_MUL);
            self.probe[(h >> (64 - GATE_PROBE_LOG)) as usize] = h as u32;
            return;
        }
        #[cfg(feature = "job_trace")]
        let trace_gate = std::time::Instant::now();
        let block = self.block_size();
        // Last-writer-wins replay, walked backward: a slot's final content
        // is the tag of its last forward sample, which is exactly its first
        // backward visit, so once every slot is visited the samples below
        // cannot change the table and the walk stops. Coupon-collector over
        // 32K slots expects ~slots * H(slots) ≈ 0.35M samples; the field
        // strips' measured stops sit at ~0.40M of a 64 MiB strip's ~1.03M
        // (a 2.6x cut), and the strip bytes below the stop never load.
        // Degenerate strips (fewer distinct sample hashes than slots) never
        // stop early and pay the bitmap test over the same enumeration the
        // forward pass would, same final table.
        debug_assert_eq!(self.probe.len(), 1 << GATE_PROBE_LOG);
        let mut decided = [0u64; (1 << GATE_PROBE_LOG) / 64];
        let mut undecided = 1usize << GATE_PROBE_LOG;
        // Segment starts are the multiples of `block` (every non-final
        // segment is exactly `block`), the final one holds the remainder.
        let mut off = ((data.len() - 1) / block) * block;
        'segs: loop {
            let seg = (data.len() - off).min(block);
            if seg >= GATE_MIN_BLOCK {
                let stride = (seg >> 11) | 1;
                // The forward pass sampled off, off+stride, ... while
                // i + HASH_READ <= off + seg; this is that grid's last
                // sample, and the loop below walks it back to `off`.
                let mut i = off + (seg - HASH_READ) / stride * stride;
                loop {
                    let h = read8(data, i).wrapping_mul(GATE_HASH_MUL);
                    let slot = (h >> (64 - GATE_PROBE_LOG)) as usize;
                    let bit = 1u64 << (slot % 64);
                    if decided[slot / 64] & bit == 0 {
                        decided[slot / 64] |= bit;
                        self.probe[slot] = h as u32;
                        undecided -= 1;
                        if undecided == 0 {
                            break 'segs;
                        }
                    }
                    if i == off {
                        break;
                    }
                    i -= stride;
                }
            }
            if off == 0 {
                break;
            }
            off -= block;
        }
        #[cfg(feature = "job_trace")]
        super::job_trace::add_gate(trace_gate);
    }

    /// The chain row's stride-3 grid fill over `[resume, last)` (see
    /// `prefill_window`'s Chain arm — the same loop, entry point split so
    /// a continuation resumes at the aligned stride position the
    /// from-scratch pass would next take). The fill's extent is capped at
    /// the reach tail below its own end (see [`Self::strip_fill_floor`]):
    /// a continuation whose resume point already sits inside the tail
    /// fills only the tail remainder.
    #[cfg(feature = "std")]
    fn chain_grid_fill(&mut self, data: &[u8], base: u64, from: u64, last: usize) {
        let hash_log = self.params.hash_log;
        let (heads, links) = self.tables.chain_pair(hash_log);
        // The from-scratch loop runs idx = 0, 3, 6, ... while idx < last;
        // a prefix fill to `from` exited at the first aligned idx >=
        // from - HASH_READ, which is exactly where this resumes.
        let mut idx = (from as usize)
            .saturating_sub(HASH_READ)
            .div_ceil(PREFILL_STRIDE)
            * PREFILL_STRIDE;
        idx = idx.max(self.strip_fill_floor(last));
        let origin = self.head_origin;
        while idx < last {
            // The grid keeps the stock 5-byte head hash (hash_at_log's
            // form; the width-carrying fills run in prefill_window).
            insert_linked_at(
                data,
                heads,
                links,
                WinPos::new(base, base + idx as u64),
                hash_log,
                ChainHashWidth::Five,
                origin,
            );
            idx += PREFILL_STRIDE;
        }
        // A fill writer the scan cursor never sees (spf builders and
        // adopters run fills without scanning): fold its extent into the
        // origin's write mark.
        self.strip_mark = self.strip_mark.max(base + last as u64);
    }

    /// The Row family's stride grid fill over `[resume, last)` —
    /// `prefill_window`'s Row arm with the same split entry point, so a
    /// continuation resumes at the aligned position the from-scratch pass
    /// would next take. The row heads ride along, which is what makes an
    /// aligned cut exact: the inserts continue the snapshot's slot cycling.
    #[cfg(feature = "std")]
    fn row_grid_fill(&mut self, data: &[u8], base: u64, from: u64, last: usize) {
        // The from-scratch loop runs idx = 0, 3, 6, ... while idx < last;
        // a prefix fill to `from` exited at the first aligned idx >=
        // from - HASH_READ, which is exactly where this resumes.
        let idx = (from as usize)
            .saturating_sub(HASH_READ)
            .div_ceil(PREFILL_STRIDE)
            * PREFILL_STRIDE;
        self.row_grid_fill_at(data, base, idx, last);
    }

    /// [`Self::row_grid_fill`] from an explicit stride-aligned index.
    #[cfg(feature = "std")]
    fn row_grid_fill_at(&mut self, data: &[u8], base: u64, idx: usize, last: usize) {
        let hash_log = self.params.hash_log;
        let width = ChainHashWidth::of(self.dict_row);
        let tables = RowHandle::at(
            self.tables.buf_mut().as_mut_ptr(),
            self.row_heads.as_mut_ptr(),
            self.row_heads.len(),
        );
        let Strategy::Row(row_log) = self.params.strategy else {
            unreachable!();
        };
        match row_log {
            4 => row_fill_grid::<4>(
                tables,
                data,
                hash_log,
                width,
                idx,
                last,
                PREFILL_STRIDE,
                base,
            ),
            5 => row_fill_grid::<5>(
                tables,
                data,
                hash_log,
                width,
                idx,
                last,
                PREFILL_STRIDE,
                base,
            ),
            _ => row_fill_grid::<6>(
                tables,
                data,
                hash_log,
                width,
                idx,
                last,
                PREFILL_STRIDE,
                base,
            ),
        }
    }

    /// The shared strip fill's grid half in the calling row's storage:
    /// resume the grid inserts [`Self::fill_window_grid`] runs from the
    /// aligned position a from-scratch fill of the same prefix would next
    /// take.
    #[cfg(feature = "std")]
    fn strip_grid_fill(&mut self, data: &[u8], base: u64, from: u64, last: usize) {
        match self.params.strategy {
            Strategy::Chain(_) => self.chain_grid_fill(data, base, from, last),
            Strategy::Row(_) => self.row_grid_fill(data, base, from, last),
            _ => unreachable!("only the chain and row grids share a strip fill"),
        }
    }

    /// The stride-aligned start index below which a strip fill skips
    /// grid positions: both the chain walk and the row search admit a
    /// candidate only within `chain_reach` of the scan position (the
    /// far-dead strip cap uses the same bound), so positions further
    /// below the fill's end than the reach are unobservable. The chain
    /// head table is newest-wins, so a head below the floor dies at the
    /// walk's first distance check and a tail link into the skipped
    /// region resolves against one more dead candidate before the same
    /// break. The row keeps the newest entries per bucket in insert
    /// order, so the skipped older entries only leave unused capacity
    /// slots that the search's reach test rejects and body inserts
    /// overwrite first. The observable table state is identical to the
    /// full-strip fill's, so the parse bytes cannot move. `last` is the
    /// fill's insert bound (the job start's HASH_READ margin, or a
    /// builder segment's freeze), keeping the cap local to each fill: a
    /// segment or adopter continuation shorter than the reach fills
    /// whole, and any job's within-reach span is covered by its own
    /// fill's tail.
    fn strip_fill_floor(&self, last: usize) -> usize {
        let reach = self.params.chain_reach.unwrap_or(self.params.window);
        last.saturating_sub(reach).div_ceil(PREFILL_STRIDE) * PREFILL_STRIDE
    }

    pub fn prefill_window(&mut self, data: &[u8], base: u64) {
        self.fill_window_grid(
            data,
            base,
            FillGrid::Strip,
            StripFill::Job,
            SHARED_PREFILL_STRIDE,
        );
    }

    /// The windowed capture band's job prefill, chain side only: exactly
    /// [`Self::prefill_window`] over the job's reach tail (heads, links,
    /// gate replay and seed scan identical to a stock job's), except the
    /// LDM state is left untouched — [`Self::windowed_ldm_prefill`] owns
    /// it, filling the whole window span instead of the strip.
    #[cfg(feature = "std")]
    pub(crate) fn prefill_job_strip_chain(&mut self, data: &[u8], base: u64) {
        self.fill_window_grid(
            data,
            base,
            FillGrid::Strip,
            StripFill::DeferredLdm,
            SHARED_PREFILL_STRIDE,
        );
    }

    /// [`Self::prefill_job_strip_chain`] for a job whose gate probe was
    /// installed from the shared prefix walk (see
    /// [`Self::windowed_ldm_adopted_shared`]): the strip gate replay is
    /// skipped, leaving the accumulated window table in place.
    #[cfg(feature = "std")]
    pub(crate) fn prefill_job_strip_chain_shared_gate(&mut self, data: &[u8], base: u64) {
        self.fill_window_grid(
            data,
            base,
            FillGrid::Strip,
            StripFill::DeferredLdmSharedGate,
            SHARED_PREFILL_STRIDE,
        );
    }

    /// The windowed capture band's LDM half (see
    /// [`MatchGeneratorDriver::windowed_ldm_capture`]): seed the LDM state
    /// for a job starting at `job_start` whose LDM window is
    /// `[ldm_base, job_start)` inside `ldm_win`, either from scratch
    /// (`snap = None`; `ldm_base == 0` restarts and fills the whole frame
    /// prefix — bit-identical to what an adoption would leave, while a
    /// mid-stream `ldm_base > 0` cold re-arms there: the entries the gap
    /// leaves missing sit beyond the job's window and die on the distance
    /// filter, the re-arm's entry floor blinds only the span's first
    /// 64 bytes, and the fresh round-robin start reshuffles which of two
    /// equal-length bucket hits the first-longest tie-break takes — a
    /// bounded per-job perturbation, not a candidate loss) or by adopting
    /// a snapshot and continuing the fill from its freeze point
    /// (byte-invariant in `upto` while `upto >= ldm_base` — the mt
    /// adopter only hands covering snapshots here; a snapshot older than
    /// `ldm_base` re-arms there with the byte-derived rolling state,
    /// though its bucket phase stays `upto`-dependent, see
    /// [`LdmPrefixSnapshot`]). `origin` is the absolute position of
    /// `ldm_win`'s index 0: the bulk frames pass 0 (absolute indexing),
    /// while the pledged stream's strip-based job views pass their
    /// strip base, so the adoption shifts the snapshot's positions into
    /// view coordinates (see [`LdmState::restore_shifted`]) — the
    /// snapshot-free arm ignores it (a cold restart is
    /// coordinate-frame-free).
    #[cfg(feature = "std")]
    pub(crate) fn windowed_ldm_prefill(
        &mut self,
        ldm_win: &[u8],
        ldm_base: u64,
        job_start: u64,
        snap: Option<&LdmPrefixSnapshot>,
        origin: u64,
    ) {
        debug_assert_eq!(ldm_base + ldm_win.len() as u64, job_start);
        let Some(ldm) = self.ldm.as_mut() else {
            debug_assert!(snap.is_none(), "same row params arm LDM identically");
            return;
        };
        match snap {
            Some(s) if origin == 0 => ldm.restore(&s.ldm),
            Some(s) => ldm.restore_shifted(&s.ldm, origin),
            None => ldm.restart(ldm_base),
        }
        let cached = self.ldm_splits.as_deref();
        let abs_base = self.ldm_splits_abs_base;
        #[cfg(feature = "job_trace")]
        let trace_ldm = std::time::Instant::now();
        let from = ldm.fed().max(ldm_base);
        if from < job_start {
            // The cache holds frame-absolute splits while the job view's
            // positions are view-relative: the window must start at the
            // view's own base for the cached fill's mapping.
            if ldm_base == 0
                && let Some(cache) = cached
            {
                ldm.fill_cached(ldm_win, from, job_start, cache, abs_base);
            } else {
                ldm.fill(ldm_win, ldm_base, from, job_start);
            }
        }
        #[cfg(feature = "job_trace")]
        super::job_trace::add_ldm_fill(trace_ldm);
        self.windowed_ldm_scans(ldm_win);
    }

    /// The job-start gate replay of [`Self::windowed_ldm_scans`]: the
    /// incompressibility probe must see the history the LDM serves, not
    /// just the chain's reach tail, so a fresh worker does not gate
    /// far-only blocks raw before LDM sees them.
    #[cfg(feature = "std")]
    fn windowed_ldm_gate(&mut self, ldm_win: &[u8]) {
        debug_assert!(self.ldm.is_some());
        self.reset_ldm_gate_flags();
        #[cfg(feature = "job_trace")]
        let trace_uniform = std::time::Instant::now();
        let uniform = super::util::is_uniform(ldm_win);
        #[cfg(feature = "job_trace")]
        super::job_trace::add_uniform(trace_uniform);
        self.seed_gate_probe(ldm_win, uniform);
    }

    /// The job-start screens of [`Self::windowed_ldm_prefill`]: the gate
    /// replay plus the periodic seed scan over the window span. The seed
    /// scan serves the parses that probe the job-start seed offset; the
    /// tree rows' parses never read it, so their window span skips the
    /// backward walk.
    #[cfg(feature = "std")]
    fn windowed_ldm_scans(&mut self, ldm_win: &[u8]) {
        self.windowed_ldm_gate(ldm_win);
        if ldm_win.len() >= HASH_READ
            && matches!(
                self.params.strategy,
                Strategy::Fast | Strategy::Dfast(_) | Strategy::Chain(_) | Strategy::Row(_)
            )
        {
            self.acquire_seed(ldm_win, ldm_win.len() - HASH_READ);
        }
    }

    /// Adopt another driver's LDM fill in place (the stream core's fast
    /// open capture prefix walk): both drivers carry the same row params,
    /// so `window`/`stop_mask`/`hash_mask` already agree and the fill
    /// state transfers wholesale. The caller then runs
    /// [`Self::windowed_ldm_adopted`] for the job-start screens.
    #[cfg(feature = "std")]
    pub(crate) fn adopt_ldm_from(&mut self, other: &Self, origin: u64) {
        match (self.ldm.as_mut(), other.ldm.as_ref()) {
            (Some(dst), Some(src)) => dst.copy_from_shifted(src, origin),
            (None, None) => {},
            _ => unreachable!("the shared prefix walk matches the job's row params"),
        }
    }

    /// The job-start screens for a job whose LDM state
    /// [`Self::adopt_ldm_from`] already placed at its start: the gate
    /// replay alone. The shared prefix walk's LDM table already indexes
    /// the frame's far repeats, so the adopted arm skips the O(window)
    /// seed scan; the gate replay stays because the incompressibility
    /// gate still needs the window's history to keep far-only blocks
    /// matchable.
    #[cfg(feature = "std")]
    pub(crate) fn windowed_ldm_adopted(&mut self, ldm_win: &[u8]) {
        if self.ldm.is_some() {
            self.windowed_ldm_gate(ldm_win);
        }
    }

    /// The windowed gate's LDM job-boundary flags, shared by the stock
    /// replay and the shared-probe adoption.
    #[cfg(feature = "std")]
    fn reset_ldm_gate_flags(&mut self) {
        self.ldm_quiet = 0;
        self.ldm_dead = false;
        self.ldm_canary = 0;
        self.ldm_deferred = false;
    }

    /// Install the shared prefix walk's gate-probe table in place of the
    /// window-span replay: the walk accumulated the frame prefix's last
    /// sample tags gap by gap (see [`SharedGatePrefix`]), and a prefix job's
    /// window is the whole accumulated span. Resets the same job-boundary
    /// flags [`Self::windowed_ldm_gate`] does.
    #[cfg(feature = "std")]
    pub(crate) fn windowed_ldm_adopted_shared(&mut self, shared: &SharedGatePrefix) {
        if self.ldm.is_some() {
            self.reset_ldm_gate_flags();
            if self.probe.len() != 1 << GATE_PROBE_LOG {
                self.probe.resize(1 << GATE_PROBE_LOG, 0);
            }
            shared.copy_into(&mut self.probe);
            self.probe_gen = self.probe_gen.wrapping_add(1);
        }
    }

    /// Scan one block-aligned gap at the gate's forward sample grid using
    /// this row's block size (see [`SharedGateGap::scan`]).
    #[cfg(feature = "std")]
    pub(crate) fn shared_gate_scan(&self, data: &[u8]) -> SharedGateGap {
        SharedGateGap::scan(data, self.block_size())
    }

    /// Install a published far-candidate feed for one job (the serial LDM
    /// feed, see `mt::compress_slice_mt`): the driver's own LDM state
    /// parks for the job's duration and [`Self::ldm_generate`] slices the
    /// feed per block. The next `reset` clears the feed and re-derives
    /// the parked state, so a pooled driver never carries another job's
    /// candidates.
    #[cfg(feature = "std")]
    pub(crate) fn install_ldm_feed(&mut self, feed: Vec<LdmSeq>) {
        self.ldm_parked = self.ldm.take().or_else(|| self.ldm_parked.take());
        self.ldm_feed = Some(feed);
        self.ldm_deferred = false;
        self.ldm_quiet = 0;
        self.ldm_dead = false;
        self.ldm_canary = 0;
    }

    /// The feed job's window-span gate replay: the whole-span seeding
    /// [`Self::windowed_ldm_prefill`] runs for the deep band, minus its
    /// LDM state work (the feed published the candidates ahead of time).
    /// A fresh worker's gate otherwise kills far-only blocks before any
    /// candidate can serve them.
    #[cfg(feature = "std")]
    pub(crate) fn seed_gate_span(&mut self, span: &[u8]) {
        let uniform = super::util::is_uniform(span);
        self.seed_gate_probe(span, uniform);
    }

    /// The windowed capture band's builder half (see
    /// `LdmPrefixSnapshot`): advance this driver's LDM fill from
    /// `[base, base + from)` to the first batch-freeze at or beyond
    /// `soft` (bounded by `data.len()`), chain tables untouched. `None`
    /// when no freeze lands before the end.
    #[cfg(feature = "std")]
    pub(crate) fn ldm_fill_segment(
        &mut self,
        data: &[u8],
        base: u64,
        from: u64,
        soft: u64,
    ) -> Option<u64> {
        let ldm = self.ldm.as_mut()?;
        debug_assert_eq!(ldm.fed(), base + from);
        if data.len() as u64 > from {
            ldm.fill_to_freeze(data, base, base + from, base + data.len() as u64, soft)
        } else {
            None
        }
    }

    /// The fast open capture's incremental prefix fill (see `LdmPrefixWalk`
    /// in the stream core): index every split of `[from, to)` from `data`,
    /// which starts at `win_base`. The state is fresh at the frame start
    /// and advances contiguously, so the span's insert order is the one a
    /// cold job fill over `[0, to)` runs.
    #[cfg(feature = "std")]
    pub(crate) fn ldm_fill_prefix(&mut self, data: &[u8], win_base: u64, from: u64, to: u64) {
        if let Some(ldm) = self.ldm.as_mut() {
            ldm.fill_walk(data, win_base, from, to);
        }
    }

    /// Capture the LDM fill state for [`Self::windowed_ldm_prefill`];
    /// valid right after `ldm_fill_segment` (or the empty-strip restart
    /// of `prefill_window`).
    #[cfg(feature = "std")]
    pub(crate) fn ldm_snapshot(&self, upto: u64) -> LdmPrefixSnapshot {
        let ldm = self.ldm.as_ref().expect("the capture class arms LDM");
        LdmPrefixSnapshot {
            ldm: ldm.snapshot(),
            upto,
        }
    }

    /// The windowed chain publisher's staged fill (see [`LdmChain`]): the
    /// scan [`Self::ldm_fill_segment`] runs, staging the segment's split
    /// positions instead of inserting them. `None` when the buffered data
    /// runs short of the next freeze, with the state untouched (nothing
    /// consumed, no rewind); [`Self::ldm_insert_splits`] then runs the
    /// inserts on the staged splits.
    #[cfg(feature = "std")]
    pub(crate) fn ldm_seek_freeze(
        &mut self,
        staged: &mut Vec<u64>,
        data: &[u8],
        base: u64,
        from: u64,
        soft: u64,
    ) -> Option<u64> {
        let ldm = self.ldm.as_mut()?;
        debug_assert_eq!(ldm.fed(), base + from);
        if data.len() as u64 > from {
            ldm.seek_freeze(
                staged,
                data,
                base,
                base + from,
                base + data.len() as u64,
                soft,
            )
        } else {
            None
        }
    }

    /// [`Self::ldm_seek_freeze`]'s insert run over the staged splits.
    #[cfg(feature = "std")]
    pub(crate) fn ldm_insert_splits(&mut self, data: &[u8], base: u64, staged: &[u64]) {
        let ldm = self.ldm.as_mut().expect("the capture class arms LDM");
        ldm.insert_splits(data, base, staged);
    }

    /// Index a history window into the search tables under one of the two
    /// fill geometries (see [`FillGrid`]): the shared prologue and strategy
    /// dispatch of [`Self::prefill_window`] and the dictionary load.
    /// `fill` names which of the state-writing phases this caller's
    /// consumer reads (see [`StripFill`]).
    fn fill_window_grid(
        &mut self,
        data: &[u8],
        base: u64,
        grid: FillGrid,
        fill: StripFill,
        snapshot_stride: usize,
    ) {
        // A strip fill replaces the tables' whole content; an attached
        // dictionary frame's payload table is only half of the single-tree
        // table, so merge before the fill overwrites it (single-tree
        // semantics on any path that reaches here attached).
        if grid != FillGrid::Dictionary {
            self.materialize_dict_attach();
        }
        // A job strip's table half waits for the first table-touching block
        // (see [`DeferredStrip`]); every other caller fills here.
        let deferred =
            fill == StripFill::Job && grid == FillGrid::Strip && self.deferred_strip.is_some();
        debug_assert!(!deferred || matches!(self.params.strategy, Strategy::Row(_)));
        // The head applies only to a genuinely cold start: a non-empty
        // strip (mt jobs with history, dictionary content) is warm, while
        // the empty strip is mt job zero — a frame start, so the head
        // arms exactly as at reset (pooled states arrive here directly).
        self.dubt_head = if data.is_empty() && self.head_eligible() {
            HeadPhase::Armed
        } else {
            HeadPhase::Off
        };
        // A non-empty strip is a later MT job over frame data, not a
        // dictionary frame's first block (job zero's strip is empty).
        if !data.is_empty() {
            self.dict_prefix = false;
        }
        // The same cold-start rule for the btlazy2 rows' probe step: the
        // empty strip is a genuine frame start (mt job zero, or reset),
        // anything prefilled is warm.
        self.bt_step = if data.is_empty() && matches!(self.params.strategy, Strategy::BtLazy(_)) {
            BtStepPhase::Armed
        } else {
            BtStepPhase::Off
        };
        if matches!(self.params.strategy, Strategy::Chain(_)) && grid == FillGrid::Strip {
            // The chain row's head invalidation is the coordinate-origin
            // advance (see `head_origin`): `strip_mark` covers every
            // position this state has written since the last advance, so
            // every stale entry rebuilds as a beyond-reach distance —
            // exactly the clear's semantics, at O(1) cost instead of an
            // 8 MiB NT clear per job. The resolve needs a live entry's
            // `pos + origin + 1` below 2^32, so when the advance would
            // drive this fill's entries against that horizon — or below
            // zero, against a still-negated rolled origin — the epoch
            // rolls instead (`chain_epoch_roll`): the clear subsumes the
            // advance's invalidation and the origin restarts at the
            // fill's floor, keeping entries exact at any stream size.
            // Dictionary loads keep the clear below: the dtlm backfills
            // read the empty sentinel off the slots themselves.
            let advanced = self.head_origin as i64 + (self.strip_mark + 1) as i64;
            if advanced + (base + data.len() as u64) as i64 >= CHAIN_EPOCH_ROLL
                || (advanced + base as i64) < 0
            {
                self.chain_epoch_roll(base.min(self.win_base));
            } else {
                self.head_origin = self.head_origin.wrapping_add(self.strip_mark + 1);
            }
            self.strip_mark = 0;
        } else {
            // The row family's deferred table half (see [`DeferredStrip`]):
            // the first table-touching block clears instead.
            if !deferred {
                #[cfg(feature = "job_trace")]
                let trace_clear = std::time::Instant::now();
                clear_table(self.tables.heads_mut());
                #[cfg(feature = "job_trace")]
                super::job_trace::add_clear(trace_clear);
            }
            // The clear restarts the fast/dfast tables' coordinate epoch
            // at the fill's base — except the windowed capture band
            // (`DeferredLdm`): its jobs adopt a window reaching below the
            // strip base, so no fill-time floor is slice-free there and
            // the scan-side epoch trigger re-anchors instead (first
            // block past the span, at the adopted window floor). Plain
            // strips cover their job's whole adopt window
            // (`chain_overlap == overlap`), the dictionary grid carries
            // base 0, and empty frame-start strips keep 0.
            if matches!(self.params.strategy, Strategy::Fast | Strategy::Dfast(_))
                && fill == StripFill::Job
            {
                self.fast_shift = base;
            }
        }
        // The row heads choose slots, so they carry the same per-job
        // determinism contract as the head table (a stale head would make
        // this job's slot layout depend on the pooled state's history).
        self.row_heads.fill(0);
        // The DUBT finder's entries carry no epoch tag, so a job restarts
        // its tree from scratch regardless of strip length. The eager
        // heads clear is deferred to the first searching block instead
        // (`dubt_stale`): nothing between the prefill and it reads the
        // heads (the BtLazy arm prefills nothing into the tree — the fill
        // is the finder's own, from `next_update`), so the deferred clear
        // is the only one, and the ring needs no clear at all (see the
        // BtLazy arm's provenance note).
        if matches!(self.params.strategy, Strategy::BtLazy(_)) {
            self.dubt_stale = true;
        }
        if !deferred && !matches!(self.params.strategy, Strategy::Chain(_)) {
            self.tables.second_mut().fill(0);
        }
        // The strip (grid fill below, or nothing for opt) is the tables'
        // entire content: any gap a previous job left open ends here, and
        // the job's own blocks re-open it as they gate.
        self.gap_start = u64::MAX;
        self.gate_hold = false;
        // LDM job boundary: entries from earlier jobs must not shape this
        // one's output (pooled matchers), and the strip is the job's
        // candidate history — same content the grid fill indexes below.
        // The opt and btlazy2 rows sample the strip's alphabet first: the
        // fill is an unconditional split pass, and a low-alphabet strip
        // (json-class source above the full-window bar) never yields a
        // paying far class (the frame-start alphabet gate's rule, applied
        // to the job's own history). The chain row keeps its frozen
        // ungated flow.
        self.strip_parse = true;
        // (the opt rows' tree-fill bound lives in `prefill_job_strip`)
        if fill != StripFill::Job {
            // The windowed capture band: `windowed_ldm_prefill` owns the
            // LDM state (whole-window span, snapshot adoption). The shared
            // build's snapshot carries no LDM state at all.
        } else if let Some(ldm) = &mut self.ldm {
            ldm.restart(base);
            self.ldm_deferred = false;
            self.ldm_quiet = 0;
            self.ldm_dead = false;
            self.ldm_canary = 0;
            let gated = matches!(self.params.strategy, Strategy::Opt(_) | Strategy::BtLazy(_))
                && sampled_distinct(data, 0, data.len(), LDM_SYMS_MIN) < LDM_SYMS_MIN;
            if data.len() >= super::ldm::MIN_MATCH_LENGTH && !gated {
                #[cfg(feature = "job_trace")]
                let trace_ldm = std::time::Instant::now();
                #[cfg(feature = "std")]
                let cached = base == 0 && self.ldm_splits.is_some();
                #[cfg(feature = "std")]
                if cached {
                    let cache = self
                        .ldm_splits
                        .as_deref()
                        .expect("checked ldm_splits above");
                    ldm.fill_cached(
                        data,
                        base,
                        base + data.len() as u64,
                        cache,
                        self.ldm_splits_abs_base,
                    );
                }
                #[cfg(not(feature = "std"))]
                let cached = false;
                if !cached {
                    ldm.fill(data, base, base, base + data.len() as u64);
                }
                #[cfg(feature = "job_trace")]
                super::job_trace::add_ldm_fill(trace_ldm);
            }
        }
        // A fully uniform strip (see `util::is_uniform`) collapses both the
        // probe walk above and the strategy grid fills below to O(1)
        // table state; non-uniform strips exit the check on the first
        // 64-byte block. Dictionary loads keep the stock paths (cold,
        // once per dictionary).
        #[cfg(feature = "job_trace")]
        let trace_uniform = std::time::Instant::now();
        let uniform = grid == FillGrid::Strip && super::util::is_uniform(data);
        #[cfg(feature = "job_trace")]
        super::job_trace::add_uniform(trace_uniform);
        if !matches!(fill, StripFill::Snapshot | StripFill::DeferredLdmSharedGate) {
            self.seed_gate_probe(data, uniform);
        }
        if data.len() < HASH_READ {
            return;
        }
        let last = data.len() - HASH_READ;
        match self.params.strategy {
            Strategy::Opt(_) => {
                self.next_update = self.next_update.min(base);
            },
            Strategy::BtLazy(_) => {
                self.next_update = base;
            },
            Strategy::Fast => {
                // Sparse grid, oldest-to-newest, newest-wins per slot — the
                // single-strategy table has no chain to walk, so a buried
                // twin is unreachable (see PREFILL_STRIDE). Positions ride
                // the epoch shift set above the strategy arms.
                let shift = self.fast_shift;
                // Only the strip grid follows the upcoming scan's
                // instantiation: the dictionary grid indexes content the
                // whole frame parses against, whatever its blocks' density.
                let log = match grid {
                    FillGrid::Strip => self.fast_fill_log(),
                    FillGrid::Dictionary => self.params.hash_log,
                };
                let table = self.tables.heads_mut();
                let heads = TableHandle::at(table.as_mut_ptr(), log);
                match grid {
                    FillGrid::Strip => {
                        // Only the strip's retention tail is inserted
                        // (PREFILL_RETAIN_HORIZONS); the seed scan below
                        // still sees the whole strip, so period-long repeats
                        // keep their reach.
                        let retain = table.len() * PREFILL_STRIDE * PREFILL_RETAIN_HORIZONS;
                        let mut idx = last.saturating_sub(retain);
                        while idx < last {
                            insert_at(
                                data,
                                heads,
                                WinPos::new(base, base + idx as u64),
                                shift,
                                log,
                                0,
                            );
                            idx += PREFILL_STRIDE;
                        }
                    },
                    FillGrid::Dictionary => {
                        // Whole content on the stride grid, then every
                        // skipped position whose slot is still empty claims
                        // it (libzstd's dtlm_full backfill): the oldest
                        // twin of a collision survives, where the strip's
                        // retention cap would drop dictionary-head entries.
                        let mut idx = 0;
                        while idx < last {
                            let pos = WinPos::new(base, base + idx as u64);
                            insert_at(data, heads, pos, shift, log, 0);
                            backfill_empty(heads, data, pos, shift, log, last);
                            idx += PREFILL_STRIDE;
                        }
                    },
                }
                self.acquire_seed(data, last);
            },
            Strategy::Dfast(small_log) => {
                let shift = self.fast_shift;
                let long_log = self.params.hash_log;
                // The short table keys 4-byte windows on dictionary frames
                // (the scan's `MM4` row; see `dict_row`).
                let width = ChainHashWidth::of(self.dict_row);
                let (long, small) = self
                    .tables
                    .dfast_pair(1usize << long_log, long_log, small_log);
                let mut idx = 0;
                while idx < last {
                    let pos = WinPos::new(base, base + idx as u64);
                    put_both(long, small, data, pos, shift, long_log, small_log, width, 0);
                    if grid == FillGrid::Dictionary && idx + 2 < last {
                        // Beyond libzstd's dict fill, whose small table
                        // stays on the stride grid (off-grid twins stay
                        // reachable only through the long probe's
                        // empty-slot backfill, mml 8): dense small
                        // writes make off-grid 4-class dict twins
                        // candidates — 13/15 of the remaining missed
                        // sources in the fixture decomposition.
                        small.put(
                            hash_at_width(data, idx + 1, small_log, width),
                            pack_pos(base + idx as u64 + 1 - shift),
                        );
                        small.put(
                            hash_at_width(data, idx + 2, small_log, width),
                            pack_pos(base + idx as u64 + 2 - shift),
                        );
                    }
                    if grid == FillGrid::Dictionary {
                        // The long table takes the empty-slot backfill
                        // (libzstd's fillDoubleHashTableForCDict).
                        backfill8_empty(long, data, pos, shift, long_log, last);
                    }
                    idx += PREFILL_STRIDE;
                }
                // The double table is as burial-prone as the fast one for
                // period-long twins: both probes are single-candidate.
                self.acquire_seed(data, last);
            },
            Strategy::Chain(_) => {
                let hash_log = self.params.hash_log;
                let width = ChainHashWidth::of(self.dict_row);
                let (heads, links) = self.tables.chain_pair(hash_log);
                // Strip: the stride grid (PREFILL_STRIDE's note — a windowed
                // strip cannot afford a dense fill). Dictionary: every
                // position, oldest-to-newest, linked — libzstd's dict load
                // (`ZSTD_insertAndFindFirstIndex`) indexes the whole content
                // this way, and a small payload's parse rides the chain
                // walk, where a stride grid leaves two thirds of the
                // dictionary unreachable as candidates.
                let stride = if grid == FillGrid::Strip {
                    PREFILL_STRIDE
                } else {
                    1
                };
                let origin = self.head_origin;
                #[cfg(feature = "job_trace")]
                let trace_grid = std::time::Instant::now();
                // Uniform strip: every grid position hashes to one slot
                // and links to its predecessor, so the stock fill's
                // observable final state is the newest grid position in
                // that head slot plus the top of its chain column. A walk
                // reads one chain slot per admitted candidate and admits
                // at most `search_depth` candidates, and every candidate
                // below the strip's top can only be reached through those
                // top links (heads are identical to the stock fill's, and
                // every other slot holds the same stale entries the stock
                // fill leaves in place — uniformity keeps it from writing
                // any other head), so links below depth+1 are unreachable
                // state. The guard keeps strips whose grid is shallower
                // than the written links on the stock loop (there the
                // column bottoms out at the first grid position's stale
                // link and the stock path is cheap anyway).
                let depth = self.params.search_depth as usize;
                if grid == FillGrid::Strip && uniform && last > (depth + 2) * PREFILL_STRIDE {
                    let h0 = hash_at_width(data, 0, hash_log, width);
                    let newest = base + (((last - 1) / PREFILL_STRIDE) * PREFILL_STRIDE) as u64;
                    for k in 0..=depth {
                        let pos = newest - k as u64 * PREFILL_STRIDE as u64;
                        links.put_abs(pos, pack_head(pos - PREFILL_STRIDE as u64, origin));
                    }
                    heads.put(h0, pack_head(newest, origin));
                } else {
                    // Strip grids start at the reach tail
                    // (`strip_fill_floor`): the whole-window streaming
                    // strip's beyond-reach positions are unobservable, so
                    // the fill skips them. Dictionary grids keep every
                    // position (dense links, stride 1) — a small payload's
                    // parse rides the chain walk through the content.
                    let mut idx = if grid == FillGrid::Strip {
                        self.strip_fill_floor(last)
                    } else {
                        0
                    };
                    if grid == FillGrid::Strip {
                        chain_fill_grid(
                            data, heads, links, base, hash_log, width, origin, idx, last, stride,
                        );
                    } else {
                        while idx < last {
                            insert_linked_at(
                                data,
                                heads,
                                links,
                                WinPos::new(base, base + idx as u64),
                                hash_log,
                                width,
                                origin,
                            );
                            idx += stride;
                        }
                    }
                }
                #[cfg(feature = "job_trace")]
                super::job_trace::add_grid_fill(trace_grid);
                // The fill is a table writer the scan cursor never sees
                // (fill-only states, spf builders): fold its extent into
                // the origin's write mark.
                self.strip_mark = self.strip_mark.max(base + last as u64);
                // The head table's first hop is as burial-prone as the fast
                // strategy's single probe; seed the walk-independent path.
                // (The dictionary grid's dense links make every position a
                // walkable candidate, so the seed is strip-only there.)
                if grid == FillGrid::Strip && fill != StripFill::Snapshot {
                    self.acquire_seed(data, last);
                }
                // The catch-up cursor for dictionary-row scans starts at
                // the fill's frontier: everything below it is table
                // content (dense on the dictionary grid, the tuned stride
                // grid on strips — whose sparse layout stands).
                self.chain_filled = base + last as u64;
            },
            Strategy::Row(row_log) => {
                let hash_log = self.params.hash_log;
                let width = ChainHashWidth::of(self.dict_row);
                let tables = RowHandle::at(
                    self.tables.buf_mut().as_mut_ptr(),
                    self.row_heads.as_mut_ptr(),
                    self.row_heads.len(),
                );
                // Same geometry decision as the chain arm: the strip is a
                // full window, so it takes the stride grid; dictionary
                // content is at most one window and parses against it, so
                // every position enters a row (the eviction age is the
                // only reach a row has — a strided dict fill would leave
                // two thirds of it unreachable).
                let stride = if grid == FillGrid::Strip {
                    if fill == StripFill::Snapshot {
                        snapshot_stride
                    } else {
                        PREFILL_STRIDE
                    }
                } else {
                    1
                };
                if !deferred {
                    // Shared-strip snapshots keep the whole-prefix insert
                    // stream their incremental exactness contract pins;
                    // job strip fills start at the reach tail.
                    let from = if grid == FillGrid::Strip && fill != StripFill::Snapshot {
                        self.strip_fill_floor(last)
                    } else {
                        0
                    };
                    match row_log {
                        4 => {
                            row_fill_grid::<4>(
                                tables, data, hash_log, width, from, last, stride, base,
                            );
                        },
                        5 => {
                            row_fill_grid::<5>(
                                tables, data, hash_log, width, from, last, stride, base,
                            );
                        },
                        _ => {
                            row_fill_grid::<6>(
                                tables, data, hash_log, width, from, last, stride, base,
                            );
                        },
                    }
                }
                // The row's candidates evict at 15/31/63 same-bucket
                // inserts: a period-long repeat riding the strip survives
                // in its row only when the bucket stays quiet, so the
                // strip keeps the seed path (dictionary fills are dense).
                // A deferred strip runs its seed scan in the flush.
                if grid == FillGrid::Strip && fill != StripFill::Snapshot && !deferred {
                    self.acquire_seed(data, last);
                }
            },
        }
    }

    #[inline(always)]
    fn idx_of(&self, abs: u64) -> usize {
        (abs - self.win_base) as usize
    }

    /// Scan back from the strip's tail for the nearest position whose 8
    /// bytes equal the tail's, whose preceding [`SEED_AGREE`] bytes agree,
    /// and whose [`SEED_CONFIRMS`] anchors agree, and install its distance
    /// as the job-start seed offset (see `seed_offset`). Word-level repeats
    /// die at ~15 agreeing bytes and local block repeats at the confirms, so
    /// only a genuine long repeat — a period riding the strip, or a
    /// duplicated block — qualifies. The offset is by construction inside
    /// the strip, hence inside the window, so seed matches are always
    /// encodable. `last` is the strip's final insertable index; the anchor
    /// bytes `[last, last + 8)` abut the job start.
    fn acquire_seed(&mut self, data: &[u8], last: usize) {
        #[cfg(feature = "job_trace")]
        let trace_seed = std::time::Instant::now();
        let a8 = read8(data, last);
        if let Some(u) = seed_scan(data, last, a8) {
            self.seed_offset = (last - u) as u32;
            self.seed_hits = 0;
            self.seed_budget = SEED_BUDGET;
        }
        #[cfg(feature = "job_trace")]
        super::job_trace::add_seed_scan(trace_seed);
    }

    /// Canonicalize the lazy per-frame caches to the fresh-driver form
    /// ahead of a seed-image capture (see [`DriverSeedImage`]): the probe
    /// accumulator is dropped (donation is the only thing that begins
    /// one), the small-band alphabet screen is invalidated (its window
    /// key would match the restored buffer pointer-for-pointer, silently
    /// reusing a verdict the capture-time frame computed), and the opt
    /// price statistics return to the all-zero fresh form
    /// (`rescale_freqs` re-seeds identically from a zero
    /// `lit_length_sum` either way, so this is output-neutral for the
    /// capturing frame too).
    /// Whether the driver's post-seeding resolutions equal [`dict_seed_key`]'s
    /// for the same inputs — the drift gate for the key's mirror of
    /// `apply_level` + `load_dictionary` (debug-asserted at every capture in
    /// `dictionary::seed_with_cache`, swept across the threshold ladder in
    /// the tests).
    #[cfg(feature = "std")]
    pub(crate) fn seed_key_mirror_ok(&self, key: &DictSeedKey) -> bool {
        self.params == key.params
            && self.dict_row == key.dict_row
            && dict_attach_ok(self.shape, &self.params, self.dict_row, self.dict_full_len)
                == key.attach_ok
    }

    #[cfg(feature = "std")]
    pub(crate) fn canonicalize_for_seed_capture(&mut self) {
        self.probe_stats = None;
        self.small_wide = None;
        self.small_wide_key = (0, 0);
        self.opt_state = OptState::new();
        self.opt_state_dirty = true;
        // The small-src BtLazy skip shape (see `dict_tree_filled`) builds
        // and caches its dictionary prefix fill inside the first frame (the
        // width is screened over dictionary plus block); every other shape
        // restores its tree from the image.
        self.dict_btlazy_fill = None;
        self.dict_btlazy_allowed =
            matches!(self.params.strategy, Strategy::BtLazy(_)) && !self.dict_tree_filled();
    }

    /// Test gate for the small-src BtLazy dictionary fill cache: the tree
    /// hash width of the cached prefix fill, `None` when nothing is cached
    /// or the state may not adopt one.
    #[cfg(all(test, feature = "std"))]
    pub(crate) fn dict_btlazy_fill_mls(&self) -> Option<usize> {
        if self.dict_btlazy_allowed {
            self.dict_btlazy_fill.as_ref().map(|v| v.mls)
        } else {
            None
        }
    }

    /// Whether the eager dictionary tree fill applies to this seeded
    /// state (see [`Self::seed_fill_dictionary_tree`]'s skip notes): the
    /// capture and the exactness gate key off the same predicate.
    #[cfg(feature = "std")]
    pub(crate) fn dict_tree_filled(&self) -> bool {
        match self.params.strategy {
            Strategy::Opt(_) => {
                self.pos <= self.params.chain_reach.unwrap_or(self.params.window) as u64
            },
            Strategy::BtLazy(_) => !self.params.small_src,
            _ => false,
        }
    }

    /// Eagerly fill the tree families' tables over the seeded dictionary
    /// content, ahead of the seed-image capture (R58): the opt rows'
    /// `update_tree` -- with the ultra rows' frame-start statistics parse
    /// replayed first, so the frame skips its own -- and the btlazy rows'
    /// DUBT fill (the reset's deferred heads clear run here). The image
    /// then captures the FILLED tree and a restore replaces the first
    /// searching block's random-access fill with one sequential copy.
    ///
    /// Byte-neutral against the lazy fill by construction (the exact
    /// arguments in `opt::seed_dict_tree` and `dubt::fill_dict_range`):
    /// the opt fill's count caps are `min(keep, idx + OPT_NUM)`, equal to
    /// the frame's `min(keep + first_block_len, idx + OPT_NUM)` for every
    /// position the eager fill threads (it stops at the suffix-repeat bound
    /// and carries the loop cursor past it), so the first block's
    /// `update_tree` resumes from the same cursor with the true frame caps
    /// over the same prefix tree and skip lattice; the DUBT fill is
    /// block-boundary-independent. The tables are canonicalized to zero
    /// first (and the opt coordinate origin to 0 -- zeroed tables carry no
    /// residue to invalidate, and `resolve`/the DUBT range checks read a
    /// zero entry as dead whatever the origin), so the captured image is a
    /// pure function of the cache key: no pooled residue, no
    /// history-dependent origin bias.
    ///
    /// Skipped -- keeping the lazy fill and the R58-pre image semantics of
    /// uncaptured (residue) tree tables -- where inputs only the frame can
    /// know would change the content: opt rows whose dictionary content
    /// reaches past the stock search domain (the frame's LDM alphabet gate
    /// parks LDM at the first block, moving the fill floor between the
    /// stock reach and the LDM-widened window), and btlazy rows on
    /// small-src shapes (the tree hash width is screened over
    /// dictionary+block, the block unknowable here).
    #[cfg(feature = "std")]
    pub(crate) fn seed_fill_dictionary_tree(&mut self) {
        debug_assert!(self.ext.is_none() && self.win_base == 0 && self.next_update == 0);
        let keep = self.pos as usize;
        match self.params.strategy {
            Strategy::Opt(knobs) => {
                let reach = self.params.chain_reach.unwrap_or(self.params.window) as u64;
                if keep as u64 > reach {
                    return;
                }
                // EMPTY is the zero bit pattern for all three tables.
                self.opt_table.fill(0);
                self.bt.fill(0);
                self.hash3.fill(0);
                self.opt_origin = 0;
                let mut max_window = reach;
                if self.ldm.is_some() {
                    max_window = max_window.max(self.params.window as u64);
                }
                let win = window_slice(&self.win, self.ext.as_ref());
                super::opt::seed_dict_tree(
                    &knobs,
                    win,
                    max_window,
                    self.opt_origin,
                    &mut self.opt_table,
                    &mut self.bt,
                    &mut self.hash3,
                    &mut self.next_update,
                );
            },
            Strategy::BtLazy(knobs) => {
                if self.params.small_src {
                    return;
                }
                self.dubt_table.fill(0);
                self.dubt_bt.fill(0);
                self.dubt_stale = false;
                let target = keep.saturating_sub(HASH_READ);
                if target > 0 {
                    let win = window_slice(&self.win, self.ext.as_ref());
                    super::dubt::fill_dict_range(
                        knobs.mls as usize,
                        win,
                        &mut self.dubt_table,
                        &mut self.dubt_bt,
                        target,
                    );
                    self.next_update = target as u64;
                }
            },
            _ => {},
        }
    }

    /// The attached read-only dictionary match tables, when the current
    /// frame runs the fast/dfast dual-state search. `None` in every other
    /// row and on the non-attached build.
    #[cfg_attr(not(feature = "std"), allow(clippy::unused_self))]
    #[inline]
    fn dict_attach_tables(&self) -> Option<&DictMatchTables> {
        #[cfg(feature = "std")]
        {
            self.dict_attach.as_deref()
        }
        #[cfg(not(feature = "std"))]
        {
            None
        }
    }

    /// Generation bias of the attached payload table's entries (`0` outside
    /// attached frames).
    #[inline]
    fn attach_bias(&self) -> u32 {
        if self.dict_attach_tables().is_some() {
            self.payload_tag
        } else {
            0
        }
    }

    /// Merge the attached dictionary table under the live payload entries
    /// and detach: the table becomes the exact single-tree table the
    /// dictionary frame leaves behind. Plain frames' residue carries it, and
    /// an attached stream past its span pledge continues on it.
    #[inline]
    fn materialize_dict_attach(&mut self) {
        #[cfg(feature = "std")]
        if let Some(dict) = self.dict_attach.take() {
            let tag = self.payload_tag;
            if self.tables.len() == dict.len() && self.tables.head_len() == dict.head_len() {
                let data = self.tables.buf_mut();
                for (slot, &d) in data.iter_mut().zip(dict.buf()) {
                    let e = *slot;
                    *slot = if e > tag {
                        e.wrapping_sub(tag)
                    } else {
                        d
                    };
                }
            } else {
                self.tables.restore(dict.buf(), dict.head_len());
            }
        }
        self.payload_tag = 0;
    }

    /// Drop the attached dictionary tables without materializing (the
    /// single-tree table is being cleared, as on the fast/dfast epoch
    /// rollover).
    fn drop_dict_attach(&mut self) {
        #[cfg(feature = "std")]
        {
            self.dict_attach = None;
        }
        self.payload_tag = 0;
    }

    /// Build the read-only dictionary table snapshot for the attached
    /// representation and clear the live payload table; returns the `Arc`
    /// the seed image carries.
    #[cfg(feature = "std")]
    fn take_attach_tables_for_capture(&mut self) -> Option<alloc::sync::Arc<DictMatchTables>> {
        if !dict_attach_ok(self.shape, &self.params, self.dict_row, self.dict_full_len) {
            return None;
        }
        // Dictionary fill clears the tables with fast_shift 0 (see
        // `fill_window_grid`); the attached scans rely on that coordinate.
        debug_assert_eq!(self.fast_shift, 0);
        if self.fast_shift != 0 {
            return None;
        }
        let second = self.tables.head_len();
        let dict = alloc::sync::Arc::new(DictMatchTables::new(self.tables.buf().to_vec(), second));
        clear_table(self.tables.buf_mut());
        self.payload_tag = 0;
        self.dict_attach = Some(alloc::sync::Arc::clone(&dict));
        Some(dict)
    }

    /// Restore the attached state of a seed image: re-attach the read-only
    /// dictionary tables and advance the payload generation bias past every
    /// position the previous frame wrote (so its entries read stale), or
    /// clear once when the live table is not the previous attached frame's.
    #[cfg(feature = "std")]
    fn restore_dict_attach(
        &mut self,
        dict: &alloc::sync::Arc<DictMatchTables>,
        image: &DriverSeedImage,
    ) {
        debug_assert_eq!(image.second, dict.head_len());
        let geom_match =
            self.tables.len() == dict.len() && self.tables.head_len() == dict.head_len();
        let can_reuse = self.dict_attach.is_some() && geom_match;
        let mut tag = 0u32;
        if can_reuse {
            let prev_max = self
                .pos
                .saturating_sub(self.fast_shift)
                .min(u32::MAX as u64) as u32;
            let reserve =
                (ATTACH_SPAN_MAX + crate::common::MAX_BLOCK_SIZE as u64 + 2).min(u32::MAX as u64);
            let next = self.payload_tag as u64 + prev_max as u64 + 1;
            if next <= u32::MAX as u64 - reserve {
                tag = next as u32;
            } else {
                clear_table(self.tables.buf_mut());
            }
        } else if geom_match {
            clear_table(self.tables.buf_mut());
        } else {
            self.tables.rebuild(dict.head_len(), dict.len());
        }
        self.payload_tag = tag;
        self.dict_attach = Some(alloc::sync::Arc::clone(dict));
    }

    /// Capture the post-seed image (see [`DriverSeedImage`]); call after
    /// `reset` + `load_dictionary` with
    /// [`Self::canonicalize_for_seed_capture`] and
    /// [`Self::seed_fill_dictionary_tree`] applied.
    #[cfg(feature = "std")]
    pub(crate) fn capture_seed_image(&mut self) -> DriverSeedImage {
        let attach = self.take_attach_tables_for_capture();
        let ldm_stale = self.ldm.as_ref().is_some_and(LdmState::is_stale);
        let filled = self.dict_tree_filled();
        DriverSeedImage {
            win: self.win.to_vec(),
            win_gen: self.win_gen,
            tables: if attach.is_some() {
                Vec::new()
            } else {
                self.tables.buf().to_vec()
            },
            second: self.tables.head_len(),
            attach,
            row_heads: self.row_heads.clone(),
            probe: self.probe.clone(),
            probe_gen: self.probe_gen,
            // The skip shapes capture no tree bytes: their live content is
            // pooled residue the frame retires (R57 semantics), so an
            // image-sized copy per restore would be pure waste.
            opt_table: if filled {
                self.opt_table.to_vec()
            } else {
                Vec::new()
            },
            bt: if filled {
                self.bt.to_vec()
            } else {
                Vec::new()
            },
            hash3: if filled {
                self.hash3.clone()
            } else {
                Vec::new()
            },
            dubt_table: if filled {
                self.dubt_table.to_vec()
            } else {
                Vec::new()
            },
            dubt_bt: if filled {
                self.dubt_bt.to_vec()
            } else {
                Vec::new()
            },
            ldm: match (&self.ldm, ldm_stale) {
                (Some(ldm), false) => Some(ldm.snapshot()),
                _ => None,
            },
            ldm_stale,
            win_base: self.win_base,
            pos: self.pos,
            block_end: self.block_end,
            anchor: self.anchor,
            block_start: self.block_start,
            next_update: self.next_update,
            gap_start: self.gap_start,
            opt_origin: self.opt_origin,
            head_origin: self.head_origin,
            fast_shift: self.fast_shift,
            miss_count: self.miss_count,
            covered_fill: self.covered_fill,
            scan_density: self.scan_density,
            params: self.params,
            rep: self.rep,
            rep_pending: self.rep_pending,
            lit_lens: self.lit_lens,
            seed_offset: self.seed_offset,
            seed_hits: self.seed_hits,
            seed_budget: self.seed_budget,
            reach_choice: self.reach_choice,
            small_src_row: self.small_src_row,
            row_attempts: self.row_attempts,
            deep_effort: self.deep_effort,
            ldm_arming: self.ldm_arming,
            ldm_mode: self.ldm_mode,
            dubt_head: self.dubt_head,
            bt_step: self.bt_step,
            long_compare: self.long_compare,
            rep_probes: self.rep_probes,
            dubt_stale: self.dubt_stale,
            ldm_quiet: self.ldm_quiet,
            ldm_dead: self.ldm_dead,
            ldm_canary: self.ldm_canary,
            ldm_checked: self.ldm_checked,
            strip_parse: self.strip_parse,
            dict_row: self.dict_row,
            dict_prefix: self.dict_prefix,
            gate_hold: self.gate_hold,
            ramp: self.ramp,
            chain_filled: self.chain_filled,
            opt_state: self.opt_state.clone(),
        }
    }

    /// The uncaptured table families' bookkeeping, mirroring
    /// `resize_tables`'s family arms: the opt rows' `opt_table`/`bt`/
    /// `hash3` and the btlazy rows' `dubt_table`/`dubt_bt` (plus their
    /// scratch) exist exactly at the image's geometry, and every other
    /// family's buffers are empty. A same-key hit finds this already in
    /// place (the capturing state ran `resize_tables` itself); the
    /// length checks cover a key-displacing frame that flipped the
    /// family in between.
    #[cfg(feature = "std")]
    fn ensure_family_buffers(&mut self, params: &LevelParams) {
        match params.strategy {
            Strategy::Opt(knobs) => {
                if self.opt_table.len() != 1usize << params.hash_log {
                    self.opt_table = HugeBuf::zeroed(1usize << params.hash_log);
                }
                if self.bt.len() != 2usize << knobs.bt_log {
                    self.bt = HugeBuf::zeroed(2usize << knobs.bt_log);
                }
                let want_h3 = usize::from(knobs.hash3_log > 0) << knobs.hash3_log;
                if self.hash3.len() != want_h3 {
                    self.hash3 = if knobs.hash3_log > 0 {
                        alloc::vec![EMPTY; 1usize << knobs.hash3_log]
                    } else {
                        Vec::new()
                    };
                }
                self.dubt_table = HugeBuf::new();
                self.dubt_bt = HugeBuf::new();
                if self.opt_scratch.is_none() {
                    self.opt_scratch = Some(OptScratch::new());
                }
            },
            Strategy::BtLazy(knobs) => {
                if self.dubt_table.len() != 1usize << params.hash_log {
                    self.dubt_table = HugeBuf::zeroed(1usize << params.hash_log);
                }
                if self.dubt_bt.len() != 2usize << knobs.bt_log {
                    self.dubt_bt = HugeBuf::zeroed(2usize << knobs.bt_log);
                }
                self.opt_table = HugeBuf::new();
                self.bt = HugeBuf::new();
                self.hash3 = Vec::new();
                if self.lazy_scratch.is_none() {
                    self.lazy_scratch = Some(LazyScratch::new());
                }
            },
            _ => {
                self.opt_table = HugeBuf::new();
                self.bt = HugeBuf::new();
                self.hash3 = Vec::new();
                self.dubt_table = HugeBuf::new();
                self.dubt_bt = HugeBuf::new();
            },
        }
    }

    /// Restore a captured seed image in place (see [`DriverSeedImage`]):
    /// the full overwrite of everything seeding wrote, so the driver
    /// parses exactly like the freshly seeded one it was captured from.
    /// The stored `shape` is the caller's business (see the type doc): the
    /// restore never touches it.
    #[cfg(feature = "std")]
    pub(crate) fn restore_seed_image(&mut self, image: &DriverSeedImage) {
        self.ensure_family_buffers(&image.params);
        // Two scalars are computed against the CURRENT residue (the same
        // moves `reset` itself runs) before the scalar block below
        // overwrites `pos`: the chain heads' write high-water (the
        // coverage invariant wants the state's own history, and a
        // superset high-water only over-advances a future origin, the
        // safe direction), and -- on the opt family's SKIP shapes only --
        // the opt coordinate origin: the image carries no tree bytes
        // there, so the live tables' residue must retire through the
        // reset move (advance past every position the state has
        // written); restoring the captured value would rewind the
        // origin below entries the frames since the capture wrote,
        // leaving them live as candidates at shifted positions. The
        // filled shapes restore the captured (canonical zero) origin: it
        // pairs with the wholesale-copied table bytes.
        let strip_mark = self.strip_mark.max(self.pos);
        let opt_origin =
            if matches!(image.params.strategy, Strategy::Opt(_)) && image.opt_table.is_empty() {
                self.opt_origin.wrapping_add(self.pos + 1)
            } else {
                image.opt_origin
            };
        // Window content: the live buffer already holds the image's bytes
        // whenever nothing rewrote or moved the window since the capture
        // (`win_gen` match), so only its length is restored; any other
        // state takes the captured copy. Both leave `win[..pos]` equal to
        // the image's prefix.
        if self.win_gen == image.win_gen && self.win.len() >= image.win.len() {
            self.win.truncate(image.win.len());
        } else {
            self.win.clear();
            self.win.extend_from_slice(&image.win);
            self.win_gen = image.win_gen;
        }
        #[cfg(debug_assertions)]
        self.win_poison_drop();
        #[cfg(feature = "std")]
        if let Some(dict) = image.attach.as_ref() {
            self.restore_dict_attach(dict, image);
        } else {
            // The image carries the whole single-tree table; any previous
            // attached frame's dictionary half is superseded by it.
            self.drop_dict_attach();
            self.tables.restore(&image.tables, image.second);
        }
        #[cfg(not(feature = "std"))]
        self.tables.restore(&image.tables, image.second);
        if self.row_heads.len() == image.row_heads.len() {
            self.row_heads.copy_from_slice(&image.row_heads);
        } else {
            self.row_heads.clone_from(&image.row_heads);
        }
        if self.probe_gen == image.probe_gen && self.probe.len() == image.probe.len() {
            // The live table still carries the captured content (no gate
            // pass rewrote it since the capture): nothing to copy.
        } else if self.probe.len() == image.probe.len() {
            self.probe.copy_from_slice(&image.probe);
            self.probe_gen = image.probe_gen;
        } else {
            self.probe.clone_from(&image.probe);
            self.probe_gen = image.probe_gen;
        }
        // Tree families: a filled image overwrites the tables wholesale
        // (length-checked in-place copies; a same-key hit on the capturing
        // state matches lengths, `ensure_family_buffers` covered a
        // family-flip frame in between). An EMPTY image field is the skip
        // shapes' marker: the live buffers keep their geometry and residue,
        // exactly R57's uncaptured semantics.
        if !image.opt_table.is_empty() {
            if self.opt_table.len() != image.opt_table.len() {
                self.opt_table = HugeBuf::zeroed(image.opt_table.len());
            }
            self.opt_table.copy_from_slice(&image.opt_table);
        }
        if !image.bt.is_empty() {
            if self.bt.len() != image.bt.len() {
                self.bt = HugeBuf::zeroed(image.bt.len());
            }
            self.bt.copy_from_slice(&image.bt);
        }
        if !image.hash3.is_empty() {
            if self.hash3.len() != image.hash3.len() {
                self.hash3 = alloc::vec![0u32; image.hash3.len()];
            }
            self.hash3.copy_from_slice(&image.hash3);
        }
        if !image.dubt_table.is_empty() {
            if self.dubt_table.len() != image.dubt_table.len() {
                self.dubt_table = HugeBuf::zeroed(image.dubt_table.len());
            }
            self.dubt_table.copy_from_slice(&image.dubt_table);
        }
        if !image.dubt_bt.is_empty() {
            if self.dubt_bt.len() != image.dubt_bt.len() {
                self.dubt_bt = HugeBuf::zeroed(image.dubt_bt.len());
            }
            self.dubt_bt.copy_from_slice(&image.dubt_bt);
        }
        // LDM: adopt the captured fill state; the stale (fill-skipped)
        // form is a plain deferred restart; a captured `None` disarms the
        // live state (parked rather than dropped when a spot is free).
        self.ldm_deferred = false;
        match (&image.ldm, image.ldm_stale) {
            (Some(snap), false) => {
                if self
                    .ldm
                    .as_ref()
                    .is_none_or(|l| l.window() != image.params.window as u64)
                {
                    self.ldm = Some(LdmState::new(
                        (image.params.window as u64).ilog2(),
                        image.params.window as u64,
                    ));
                }
                self.ldm.as_mut().unwrap().restore(snap);
            },
            (None, false) => {
                if let Some(live) = self.ldm.take() {
                    self.ldm_parked = self.ldm_parked.take().or(Some(live));
                }
            },
            (_, true) => {
                if self.ldm.is_none() {
                    self.ldm = Some(LdmState::new(
                        (image.params.window as u64).ilog2(),
                        image.params.window as u64,
                    ));
                }
                self.ldm.as_mut().unwrap().restart(0);
            },
        }
        // Scalars.
        self.win_base = image.win_base;
        self.pos = image.pos;
        self.block_end = image.block_end;
        self.anchor = image.anchor;
        self.block_start = image.block_start;
        self.next_update = image.next_update;
        self.gap_start = image.gap_start;
        self.opt_origin = opt_origin;
        self.head_origin = image.head_origin;
        self.fast_shift = image.fast_shift;
        self.strip_mark = strip_mark;
        self.miss_count = image.miss_count;
        self.covered_fill = image.covered_fill;
        self.scan_density = image.scan_density;
        self.params = image.params;
        self.rep = image.rep;
        self.rep_pending = image.rep_pending;
        self.lit_lens = image.lit_lens;
        self.seed_offset = image.seed_offset;
        self.seed_hits = image.seed_hits;
        self.seed_budget = image.seed_budget;
        self.reach_choice = image.reach_choice;
        self.small_src_row = image.small_src_row;
        self.row_attempts = image.row_attempts;
        self.deep_effort = image.deep_effort;
        self.ldm_arming = image.ldm_arming;
        self.ldm_mode = image.ldm_mode;
        self.dubt_head = image.dubt_head;
        self.bt_step = image.bt_step;
        self.long_compare = image.long_compare;
        self.rep_probes = image.rep_probes;
        self.dubt_stale = image.dubt_stale;
        self.ldm_quiet = image.ldm_quiet;
        self.ldm_dead = image.ldm_dead;
        self.ldm_canary = image.ldm_canary;
        self.ldm_checked = image.ldm_checked;
        self.strip_parse = image.strip_parse;
        self.dict_row = image.dict_row;
        self.dict_prefix = image.dict_prefix;
        self.gate_hold = image.gate_hold;
        self.ramp = image.ramp;
        self.chain_filled = image.chain_filled;
        // Non-opt images carry the canonical zero copy: only an opt frame
        // (or an uncanonicalized reset) can leave live residue to clear.
        if matches!(image.params.strategy, Strategy::Opt(_)) {
            self.opt_state = image.opt_state.clone();
            self.opt_state_dirty = true;
        } else if self.opt_state_dirty {
            self.opt_state = image.opt_state.clone();
            self.opt_state_dirty = false;
        }
        // The image's seeded position is the dictionary length; the small-src
        // BtLazy skip shape rebuilds and reuses its cached tree fill (see
        // `adopt_dict_btlazy_fill`), every other shape either carries its
        // tree in the image or retires the live residue.
        let btlazy_skip =
            matches!(image.params.strategy, Strategy::BtLazy(_)) && image.dubt_table.is_empty();
        self.dict_btlazy_allowed = btlazy_skip;
        self.dict_keep = image.pos;
        if !btlazy_skip {
            self.dict_btlazy_fill = None;
        }
        // Canonical fresh forms for the deliberately-uncaptured fields
        // (see [`DriverSeedImage`]'s doc).
        self.ext = None;
        self.probe_stats = None;
        self.small_wide = None;
        self.small_wide_key = (0, 0);
        self.opt_strip_top = 0;
        self.opt_strip_base = 0;
        self.opt_strip_lo = 0;
        self.ldm_seqs.clear();
        self.small_src_pending = None;
        self.row_attempts_pending = None;
        self.deep_effort_pending = None;
        // Canonical fresh domain (see [`BtDomain`]): dictionary frames
        // never resolve a domain verdict (`load_dictionary` cancels the
        // pending, and the small-dict rows own levels 13-15 there).
        self.bt_domain = BtDomain::Far;
        self.bt_domain_pending = None;
    }
}

impl Matcher for MatchGeneratorDriver {
    /// The effort row through the trait's u8 routing (see `pre_split`).
    fn pre_split_effort(&self) -> u8 {
        match self.pre_split_level() {
            None => u8::MAX,
            Some(super::pre_split::SplitLevel::Borders) => 0,
            Some(super::pre_split::SplitLevel::Chunks { rate, .. }) => match rate {
                43 => 1,
                11 => 2,
                5 => 3,
                _ => 4,
            },
        }
    }

    fn staged_tail(&self) -> &[u8] {
        self.staged_window()
    }

    fn set_input_shape(&mut self, shape: InputShape) {
        self.shape = shape;
    }

    fn set_ldm_mode(&mut self, mode: crate::LdmMode) {
        self.ldm_mode = mode;
    }

    /// Start accumulating a reach-probe cost off this driver's real parses
    /// (donation mode; see `probe_stats`). No effect on the parse.
    fn begin_probe_stats(&mut self) {
        self.probe_stats = Some(alloc::boxed::Box::default());
    }

    /// Take the accumulated probe cost in bits (order-0 literals plus the
    /// sequence-code estimate); `None` when no accumulation was begun.
    fn take_probe_cost(&mut self) -> Option<f64> {
        self.probe_stats.take().map(|stats| stats.cost_bits())
    }

    /// Rebuild this state as a fresh shrunk-reach frame after a donated
    /// keep parse measured Shrink. The keep parse's table residue covers
    /// the same bytes at the same positions, so unlike cross-frame pool
    /// residue the byte-verify cannot arbitrate it — the parse tables and
    /// the gate's sampled-hash history return to the fresh-state content.
    /// (`apply_level` already reallocates both tables zeroed on the reach
    /// change; the explicit clears keep this correct even where the params
    /// compare equal.)
    fn restart_shrunk(&mut self, level: Level) {
        self.set_reach_choice(ReachChoice::Shrink);
        self.reset(level);
        if !self.tables.is_empty() {
            clear_table(self.tables.heads_mut());
            // Same fresh-state contract for the row heads (see
            // fill_window_grid).
            self.row_heads.fill(0);
        }
        if !self.tables.second().is_empty() && matches!(self.params.strategy, Strategy::Chain(_)) {
            // The dfast small table doubles as `chain`; its strategies never
            // reach here, but the clear stays strategy-exact regardless.
            self.tables.second_mut().fill(0);
        }
        self.probe.clear();
        self.probe_gen = self.probe_gen.wrapping_add(1);
    }

    fn consider_balanced_store(&mut self, head: &[u8], level: Level) {
        MatchGeneratorDriver::consider_balanced_store(self, head, level);
    }

    fn consider_reach_probe(&mut self, head: &[u8], level: Level) {
        let choice = super::reach_probe::probe_reach_choice(head, level, self.shape);
        self.apply_reach_choice(choice, level);
    }

    /// [`Self::consider_reach_probe`] on a frame the caller already
    /// cleared through the probe's size gate (see
    /// `reach_probe::probe_staged`): an open stream's core reaches the
    /// probe's span only after the frame's own minimum size has streamed,
    /// so no declared length exists to re-check.
    fn consider_reach_probe_staged(&mut self, head: &[u8], level: Level) {
        let choice = super::reach_probe::probe_staged(head, level, self.shape);
        self.apply_reach_choice(choice, level);
    }

    /// See the inherent [`MatchGeneratorDriver::load_dictionary`] — the
    /// trait view.
    fn load_dictionary(&mut self, content: &[u8], rep: [u32; 3], level: Level) {
        self.load_dictionary(content, rep, level);
    }

    fn seed_opt_prices_from_dict(
        &mut self,
        huff: &crate::huff0::huff0_encoder::HuffmanTable,
        ll: &crate::fse::fse_encoder::FSETable,
        ml: &crate::fse::fse_encoder::FSETable,
        of: &crate::fse::fse_encoder::FSETable,
    ) {
        MatchGeneratorDriver::seed_opt_prices_from_dict(self, huff, ll, ml, of);
    }

    #[cfg(feature = "std")]
    fn force_dict_frame_inputs(&mut self) {
        // The deterministic dict-frame inputs (see `dictionary::seed_with_cache`):
        // dictionary frames keep the stock reach and the frame-continuous
        // arming context whatever the pooled state's residue holds.
        self.set_reach_choice(ReachChoice::Keep);
        self.set_ldm_arming(LdmArming::Frame);
    }

    #[cfg(feature = "std")]
    fn canonicalize_for_seed_capture(&mut self) {
        MatchGeneratorDriver::canonicalize_for_seed_capture(self);
    }

    #[cfg(feature = "std")]
    fn seed_fill_dictionary_tree(&mut self) {
        MatchGeneratorDriver::seed_fill_dictionary_tree(self);
    }

    #[cfg(feature = "std")]
    fn capture_seed_image(&mut self) -> Option<DriverSeedImage> {
        Some(MatchGeneratorDriver::capture_seed_image(self))
    }

    #[cfg(feature = "std")]
    fn restore_seed_image(&mut self, image: &DriverSeedImage) {
        MatchGeneratorDriver::restore_seed_image(self, image);
    }

    #[cfg(feature = "std")]
    fn seed_key_mirror_ok(&self, key: &DictSeedKey) -> bool {
        MatchGeneratorDriver::seed_key_mirror_ok(self, key)
    }

    fn reset(&mut self, level: Level) {
        self.reset_frame(level, None);
    }

    fn window_size(&self) -> u64 {
        self.params.window as u64
    }

    /// The inherent window-clamped value, routed through the trait so
    /// generic `Matcher` contexts (e.g. `FrameCompressor<M>`) see the RFC
    /// 8878 cap instead of the 128 KiB default.
    fn block_size(&self) -> usize {
        MatchGeneratorDriver::block_size(self)
    }

    fn repcode_snapshot(&self) -> RepcodeState {
        RepcodeState {
            rep: self.rep,
            gate_pending: self.rep_pending,
        }
    }

    fn restore_repcode(&mut self, state: RepcodeState) {
        self.rep = state.rep;
        self.rep_pending = state.gate_pending;
    }

    fn note_literal_costs(&mut self, lengths: &[u8; 256]) {
        // Uncovered symbols price at the format's 11-bit cap: emitting one
        // forces a table rebuild and lands it at the longest codes.
        for (i, &nb) in lengths.iter().enumerate() {
            self.lit_lens[i] = if nb == 0 {
                11
            } else {
                nb
            };
        }
    }

    fn block_splitting_enabled(&self) -> bool {
        // libzstd's ZSTD_resolveBlockSplitterMode auto rule: the opt
        // strategies with a window of at least 2^17 (the row as adjusted
        // to the declared input shape).
        matches!(self.params.strategy, Strategy::Opt(_)) && self.params.window >= (1 << 17)
    }

    fn kept_stock_small_src_row(&mut self) -> bool {
        self.resolve_small_src_row();
        self.small_src_row == SmallSrcRow::Stock
    }

    fn block_tail(&mut self) -> &mut [u8] {
        debug_assert!(self.ext.is_none(), "block_tail is owned-window only");
        // Everything since the last staging (the parse, the last-space
        // reads, the skip probes) read the window; none of it may have
        // crossed the staged tail. Runs before the compaction below
        // moves the bytes.
        #[cfg(debug_assertions)]
        self.win_poison_assert("block_tail entry");
        if self.win.len() + self.slice_size > self.win.capacity() {
            let keep = self.win.len().min(self.params.window);
            let drop = self.win.len() - keep;
            // The compaction drops this window's head: a deferred LDM span
            // reads those bytes, so it fills before they move out.
            if self.ldm_deferred {
                self.ldm_fill_through(self.win_base + self.win.len() as u64);
            }
            self.win.copy_within(drop.., 0);
            self.win.truncate(keep);
            self.win_gen = self.win_gen.wrapping_add(1);
            self.win_base += drop as u64;
        }
        let old = self.win.len();
        // SAFETY: the capacity check above guarantees old + slice_size fits.
        // The caller writes the block into the returned slice and passes the
        // written count to commit_block, which shrinks the length back to
        // exactly that, so the never-written tail bytes are never observed.
        unsafe { self.win.set_len(old + self.slice_size) };
        // Wall the slack past the staged tail for the staging round and
        // the parse that follows its commit.
        #[cfg(debug_assertions)]
        self.win_poison_fill();
        &mut self.win[old..]
    }

    fn block_tail_open(&mut self) -> &mut [u8] {
        debug_assert!(self.ext.is_none(), "block_tail is owned-window only");
        // The reservation contract: a preceding `block_tail` opened this
        // block's tail and `commit_block` closes it.
        debug_assert!(self.win.len() >= self.slice_size, "block tail is closed");
        let old = self.win.len() - self.slice_size;
        &mut self.win[old..]
    }

    fn get_last_space(&mut self) -> &[u8] {
        &window_slice(&self.win, self.ext.as_ref())[self.idx_of(self.block_start)..]
    }

    fn commit_block(&mut self, read_bytes: usize) {
        debug_assert!(self.ext.is_none(), "commit_block is owned-window only");
        // Pairs with the `block_tail` call that staged the tail slice; the
        // assert pins that contract against a wrapped length.
        debug_assert!(self.win.len() >= self.slice_size);
        // The staged wall must be intact: the caller's tail writes and
        // the pre-split decision stayed inside the staged tail.
        #[cfg(debug_assertions)]
        self.win_poison_assert("commit_block");
        let old_len = self.win.len() - self.slice_size;
        // SAFETY: the caller wrote read_bytes bytes into the tail slice
        // handed out by block_tail.
        unsafe { self.win.set_len(old_len + read_bytes) };
        // Matching restarts at the head of the freshly committed block; the
        // window behind it is only a match source.
        self.pos = self.win_base + old_len as u64;
        self.block_start = self.pos;
        self.block_end = self.win_base + self.win.len() as u64;
        self.anchor = self.pos;
    }

    fn start_matching(&mut self, mut handle_sequence: impl for<'a> FnMut(Sequence<'a>)) {
        self.resolve_small_src_row();
        self.resolve_row_attempts();
        self.resolve_deep_effort();
        self.resolve_bt_domain();
        let mut literals = Vec::new();
        let mut seqs: Vec<SeqWord> = Vec::new();
        self.start_matching_codes(&mut literals, &mut seqs);
        // Rebuild the interleaved callback order from the collected
        // buffers: each sequence's ll literals came right before it.
        // Zero-sequence blocks staged nothing; their literals are the block
        // itself, handed over straight from the window.
        let zero_seq = seqs.is_empty();
        let mut offset = 0usize;
        for &word in &seqs {
            let (ll, ml, of) = decode_packed(word.codes, word.add);
            let lits = &literals[offset..offset + ll as usize];
            offset += ll as usize;
            handle_sequence(Sequence::Triple {
                literals: lits,
                offset: of as usize,
                match_len: ml as usize,
            });
        }
        if zero_seq {
            handle_sequence(Sequence::Literals {
                literals: self.get_last_space(),
            });
        } else {
            handle_sequence(Sequence::Literals {
                literals: &literals[offset..],
            });
        }
    }

    fn start_matching_codes(&mut self, literals: &mut Vec<u8>, seqs: &mut Vec<SeqWord>) {
        // The scan's literal store budget, established once up front (the
        // overrun module's per-block contract): every literal the block can
        // stage sits in the pending span `[anchor, block_end)` — each block
        // byte enters the stream at most once — and the 8-byte word store
        // of a short literal run may overrun the published length by up to
        // 7 bytes. `push_seq_packed`'s stores rely on this reserve instead
        // of re-checking the capacity per sequence.
        literals.reserve(IdxRange::new(self.anchor, self.block_end).len() as usize + 8);
        self.start_matching_codes_inner(literals, seqs);
        // The parse read the window up to the block end; the wall past
        // the staged tail must be intact (the wrapper covers every
        // return path of the body below).
        #[cfg(debug_assertions)]
        self.win_poison_assert("start_matching_codes");
    }

    // Outlined on purpose: with the body inlined into `compress_fastest`
    // the block loop's layout shifted and text.fastest lost 7% wall at
    // +0.4% instructions (pure placement). One cold call per block.
    #[inline(never)]
    fn skip_if_incompressible(&mut self) -> bool {
        let win = window_slice(&self.win, self.ext.as_ref());
        // The window holds the committed block, so the cursor pair cannot
        // wrap.
        let block = &win[(self.block_start - self.win_base) as usize..];
        let total = block.len();
        if total < GATE_MIN_BLOCK {
            return false;
        }
        if self.probe.is_empty() {
            self.probe.resize(1 << GATE_PROBE_LOG, 0);
        }
        self.probe_gen = self.probe_gen.wrapping_add(1);
        let probe = &mut self.probe;
        // Strided repeat probe: a hit means a colliding 47-bit content hash
        // exists somewhere in the history sampled so far — near-certainly
        // the same 8 bytes — so the block may be matchable and must not be
        // gated. The odd stride avoids period locking against structured
        // inputs. Any match region of a stride's length or more holds a
        // sample, so only short sparse matches escape detection — those are
        // worth under a percent of the block, the price the threshold below
        // already accepted. A hit exits immediately: any single repeat
        // keeps the whole block matchable.
        //
        // The same pass accumulates a sampled byte bitmap: distinct < 208
        // (the literals gate's pre-screen bar) rules the entropy bar out
        // outright, keeping low-alphabet corpora out of the exact histogram
        // below.
        let stride = (total >> 11) | 1;
        let mut bitmap = [0u64; 4];
        let mut i = 0usize;
        // Micro-screen checkpoints: a block whose sampled distinct count is
        // implausibly low for a max-entropy source (uniform bytes expect 57
        // distinct at 64 samples, 221 at 512) sits far below the entropy
        // bar — text-like alphabets (~70 symbols) and 16-letter skewed exit
        // at the first or second checkpoint instead of paying the rest of
        // the probe pass. Rejecting is always the conservative side, so the
        // screens cannot mis-gate.
        let (mut screen1, mut screen2) = (64 * stride, 512 * stride);
        while i + HASH_READ <= total {
            let h = read8(block, i).wrapping_mul(GATE_HASH_MUL);
            let slot = (h >> (64 - GATE_PROBE_LOG)) as usize;
            let tag = h as u32;
            if probe[slot] == tag {
                self.gate_hold = false;
                return false;
            }
            probe[slot] = tag;
            let b = h as u8 as usize;
            bitmap[b >> 6] |= 1 << (b & 63);
            if i == screen1 {
                screen1 = usize::MAX;
                if bitmap.iter().map(|w| w.count_ones()).sum::<u32>() < 32 {
                    self.gate_hold = false;
                    return false;
                }
            } else if i == screen2 {
                screen2 = usize::MAX;
                if bitmap.iter().map(|w| w.count_ones()).sum::<u32>() < 96 {
                    self.gate_hold = false;
                    return false;
                }
            }
            i += stride;
        }
        let distinct: u32 = bitmap.iter().map(|w| w.count_ones()).sum();
        if distinct < 208 {
            self.gate_hold = false;
            return false;
        }
        // The sticky hold skips the exact pass on steady-state
        // incompressible runs (see the field's risk model); the first block
        // of every run always pays it.
        if !self.gate_hold {
            // Exact byte histogram (four lanes break the store-forward chain):
            // the entropy decision must not ride on a sample's noise band —
            // a block wrongly kept below the bar forces a full scan (plus the
            // table catch-up fill), hundreds of times the histogram cost.
            let mut lanes = [[0u32; 256]; 4];
            let (chunks, remainder) = block.as_chunks::<4>();
            for chunk in chunks {
                lanes[0][chunk[0] as usize] += 1;
                lanes[1][chunk[1] as usize] += 1;
                lanes[2][chunk[2] as usize] += 1;
                lanes[3][chunk[3] as usize] += 1;
            }
            for &b in remainder {
                lanes[0][b as usize] += 1;
            }
            let total_f = total as f64;
            let mut entropy_bits = 0.0f64;
            let mut distinct = 0u32;
            for (s, &c0) in lanes[0].iter().enumerate() {
                let c = c0 + lanes[1][s] + lanes[2][s] + lanes[3][s];
                if c > 0 {
                    distinct += 1;
                    entropy_bits -=
                        c as f64 * crate::fse::fse_encoder::approx_log2(c as f64 / total_f);
                }
            }
            // Miller-Madow bias correction, as in the literals entropy gate.
            let bits_per_byte =
                entropy_bits / total_f + (distinct as f64 - 1.0) * 0.7213_4752_0559_1157 / total_f;
            // Well past the literals gate's reject floor: huffman on literals
            // this dense saves under 0.4% before the table description, and the
            // probe above already ruled out matches worth more.
            if bits_per_byte < 7.97 {
                return false;
            }
            self.gate_hold = true;
        }
        // Advance the cursors only. The opt strategies' tree fills the
        // skipped range lazily from `next_update`; the table strategies
        // open the gap at the block start, and the next scan's
        // `catch_up_insertions` restores the block as match history before
        // any probe reads the tables — so a later duplicate of a gated
        // block still matches.
        if self.gap_start == u64::MAX {
            self.gap_start = self.block_start;
        }
        // Donation mode: a gated block's cost model is its own bytes as
        // literals (the frame emits it raw). Runs before the cursor
        // advance: the block borrow must not straddle the LDM fill call.
        if let Some(stats) = &mut self.probe_stats {
            stats.absorb_literals(block);
        }
        self.ldm_fill_block(LdmFill::Skipped);
        self.pos = self.block_end;
        self.anchor = self.block_end;
        true
    }

    fn skip_matching(&mut self) {
        // An RLE block inserts into the strip's tables (see
        // [`Self::flush_deferred_strip`]).
        #[cfg(feature = "std")]
        self.flush_deferred_strip();
        self.resolve_small_src_row();
        self.resolve_row_attempts();
        self.resolve_deep_effort();
        self.resolve_bt_domain();
        // Only called for RLE blocks so far: every 5-byte window in a
        // uniform run hashes to the same slot, so indexing each byte just
        // rewrites one table entry. The first position covers that slot;
        // future probes into the run resolve through it or the repcode
        // chain. The opt strategies skip even that: their tree fills
        // lazily from `next_update`, which stays at the block start and
        // covers the run on the next block's fill.
        // The window holds the committed block, so the cursor pair cannot
        // wrap.
        let idx = (self.block_start - self.win_base) as usize;
        let attach_bias = self.attach_bias();
        let win = window_slice(&self.win, self.ext.as_ref());
        if idx + HASH_READ <= win.len() {
            match self.params.strategy {
                Strategy::Opt(_) | Strategy::BtLazy(_) => {},
                Strategy::Chain(_) => {
                    // The head hash uses params.hash_log; the pattern's
                    // payload is the chain-table log (they differ on rows
                    // whose head table outsizes the chain table).
                    let h = hash_at_width(
                        win,
                        idx,
                        self.params.hash_log,
                        ChainHashWidth::of(self.dict_row),
                    );
                    let (heads, links) = self.tables.chain_pair(self.params.hash_log);
                    heads.put_linked(links, h, self.block_start, self.head_origin);
                },
                Strategy::Dfast(small_log) => {
                    let (long, small) = self.tables.dfast_pair(
                        1usize << self.params.hash_log,
                        self.params.hash_log,
                        small_log,
                    );
                    put_both(
                        long,
                        small,
                        win,
                        WinPos::new(self.win_base, self.block_start),
                        self.fast_shift,
                        self.params.hash_log,
                        small_log,
                        ChainHashWidth::of(self.dict_row),
                        attach_bias,
                    );
                },
                Strategy::Fast => {
                    let log = self.fast_fill_log();
                    insert_at(
                        win,
                        TableHandle::at(self.tables.heads_mut().as_mut_ptr(), log),
                        WinPos::new(self.win_base, self.block_start),
                        self.fast_shift,
                        log,
                        attach_bias,
                    );
                },
                Strategy::Row(row_log) => {
                    // Same single-insert policy as the chain arm: a uniform
                    // run hashes every position to one row, and the newest
                    // insert covers it.
                    let h = row_hash_at(
                        win,
                        idx,
                        self.params.hash_log,
                        row_log,
                        ChainHashWidth::of(self.dict_row),
                    );
                    let tables = RowHandle::at(
                        self.tables.buf_mut().as_mut_ptr(),
                        self.row_heads.as_mut_ptr(),
                        self.row_heads.len(),
                    );
                    match row_log {
                        4 => row_insert::<4>(tables, h, self.block_start),
                        5 => row_insert::<5>(tables, h, self.block_start),
                        _ => row_insert::<6>(tables, h, self.block_start),
                    }
                },
            }
        }
        self.ldm_fill_block(LdmFill::Skipped);
        self.pos = self.block_end;
        self.anchor = self.block_end;
        // The skip's window reads stayed inside the staged tail.
        #[cfg(debug_assertions)]
        self.win_poison_assert("skip_matching");
    }
}

impl MatchGeneratorDriver {
    /// Debug poison wall over the owned window's staging slack: the
    /// allocation past the staged tail is the ASAN-blind overread zone
    /// (the R68 class survived exactly there), and `HugeBuf`'s deref
    /// stops at the logical length, so the helper widens the length to
    /// the capacity for the fill and shrinks it back. The wall always
    /// sits past the STAGED length, never past the committed one: the
    /// streaming cores fill the staged tail across several calls (the
    /// feed path's partial block, the read core's replayed carry), so
    /// only the span no caller may touch — beyond the full staged tail —
    /// is walled. A full-block commit lands the wall directly past the
    /// block end, where every parse overread crosses it.
    #[cfg(debug_assertions)]
    fn win_poison_fill(&mut self) {
        let len = self.win.len();
        let wide = len.saturating_add(poison::MARGIN).min(self.win.capacity());
        if wide > len {
            // SAFETY: `wide` stays inside the capacity; the fill below
            // writes the whole span, so no read ever sees it unwritten.
            unsafe { self.win.set_len(wide) };
            poison::fill_margin(&mut self.win, len);
            // SAFETY: shrinking back to the pre-widen length, whose bytes
            // were the buffer's live contents all along.
            unsafe { self.win.set_len(len) };
        }
        self.win_poison_at = len;
    }

    /// Assert the wall from the last [`Self::win_poison_fill`] intact;
    /// `ctx` names this checkpoint so the panic localizes the offender.
    #[cfg(debug_assertions)]
    fn win_poison_assert(&mut self, ctx: &str) {
        let at = self.win_poison_at;
        if at == usize::MAX {
            return;
        }
        let len = self.win.len();
        debug_assert!(at >= len, "wall below the logical length");
        let wide = at.saturating_add(poison::MARGIN).min(self.win.capacity());
        if wide > at {
            // SAFETY: `wide` stays inside the capacity, and the span was
            // written by the fill — a disturbance is exactly what the
            // check reports.
            unsafe { self.win.set_len(wide) };
            poison::assert_margin(&self.win, at, ctx);
            // SAFETY: shrinking back to the pre-widen length, whose bytes
            // were the buffer's live contents all along.
            unsafe { self.win.set_len(len) };
        }
    }

    /// Drop the wall: a clear or reallocation moves or frees the walled
    /// span (the bytes past a copied prefix come back unwritten), so the
    /// next staging must re-establish it.
    #[cfg(debug_assertions)]
    fn win_poison_drop(&mut self) {
        self.win_poison_at = usize::MAX;
    }

    /// [`Self::start_matching_codes`]'s body, split so the poison wall
    /// check above runs on every return path.
    #[allow(clippy::too_many_lines)]
    fn start_matching_codes_inner(&mut self, literals: &mut Vec<u8>, seqs: &mut Vec<SeqWord>) {
        // The first table-touching block runs a job strip's deferred table
        // half (see [`DeferredStrip`]), ahead of the catch-up fill and of
        // this scan's own inserts.
        #[cfg(feature = "std")]
        self.flush_deferred_strip();
        self.resolve_small_src_row();
        self.resolve_row_attempts();
        self.resolve_deep_effort();
        self.resolve_bt_domain();
        if self.head_block() {
            // The head parses through the btlazy2 driver; its bytes stay
            // LDM-indexed so later chain blocks can match far into them.
            // The head itself consumes no candidates (row 9's parse is
            // frozen; `reset` already emptied the block's set, this covers
            // a pooled state mid-frame) and its blocks never count quiet.
            self.ldm_fill_block(LdmFill::Head);
            self.ldm_seqs.clear();
            self.start_matching_btlazy(HEAD_KNOBS, literals, seqs, LazyStep::Ramp);
            self.finish_head();
            self.absorb_probe_stats(literals, seqs);
            return;
        }
        #[cfg(feature = "std")]
        if self.dict_attach.is_some()
            && (!self.dict_prefix || self.pos.saturating_sub(self.fast_shift) > ATTACH_SPAN_MAX)
        {
            // The attached representation's tagged u32 entries reserve room
            // for every block a frame up to `ATTACH_SPAN_MAX` can write; a
            // stream past its pledge (or a path that dropped the dictionary
            // prefix through a strip prefill) merges the dictionary half
            // back in and continues on the stock single-tree table.
            self.materialize_dict_attach();
        }
        if !matches!(self.params.strategy, Strategy::Opt(_) | Strategy::BtLazy(_)) {
            // Fast/dfast epoch rollover first, so the gap fill below and
            // the scan write the same rebased coordinates the cleared
            // tables restart in. The chain heads' epoch rollover rides the
            // same spot for the same reason; strips already roll at their
            // fill, so this trigger only covers the scan-side span (single
            // frames on streaming and borrowed bulk windows). The shift is
            // only ever set to a value at/below the scan position (0, a
            // fill base, an epoch floor), so the subtraction cannot wrap.
            if matches!(self.params.strategy, Strategy::Fast | Strategy::Dfast(_))
                && self.pos - self.fast_shift > FAST_EPOCH_SPAN
            {
                self.fast_epoch_advance();
            }
            if matches!(self.params.strategy, Strategy::Chain(_))
                && (self.pos.wrapping_add(self.head_origin) as i64) >= CHAIN_EPOCH_ROLL
            {
                self.chain_epoch_roll(self.win_base);
            }
            self.catch_up_insertions();
            // The reopened gap is now table content (the helper filled it
            // up to its HASH_READ tail margin); the dictionary rows'
            // catch-up cursor must not re-insert the range — a re-linked
            // position resurfaces as the bucket's newest (phantom
            // recency) — and continues from the helper's own bound.
            if self.dict_row {
                self.chain_filled = self.block_start.saturating_sub(HASH_READ as u64);
            }
        }
        match self.params.strategy {
            Strategy::Fast => {
                // The LDM candidate set is generated ahead of the scan
                // (the chain row's order: alphabet gate first, then
                // generate); the consuming axis is compile-time below.
                self.ldm_alphabet_gate();
                self.ldm_generate();
                // The instantiation pair is compile-time: plain blocks run
                // a body with every dense-mode lever folded out. The log
                // axis is a const for the dense body only: its re-roll
                // measured json −3.4% Ir while the plain body's re-roll
                // measured dll +1.4% (the register freed by the constant
                // shift is a lottery per body — the negative notes'
                // lesson), so the plain body keeps the runtime-log codegen
                // byte for byte. The dense const is [`DENSE_HASH_LOG`], the
                // small-table geometry the covered-symbol bar pays for on
                // json-class frames; clamped-window shapes (hash log below
                // the row) and dictionary frames (their content is indexed
                // under the row's geometry) take the [`RUNTIME_LOG`]
                // instantiation either way. The LDM axis follows the chain
                // row's pattern: the empty candidate set (LDM off, gated,
                // latched, far-less) takes the `LDM = false` instantiation,
                // which binds the empty slice constant and folds back to
                // the stock single-segment scan.
                macro_rules! scan_fast {
                    ($ldm:literal, $attach:literal) => {
                        match (self.ramp.is_armed(), self.scan_density) {
                            (false, ScanDensity::Plain) => {
                                if self.params.small_src && self.win_small_wide_fast() {
                                    self.start_matching_fast::<false, false, RUNTIME_LOG, true, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                } else {
                                    self.start_matching_fast::<false, false, RUNTIME_LOG, false, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                }
                            },
                            (true, ScanDensity::Plain) => {
                                if self.params.small_src && self.win_small_wide_fast() {
                                    self.start_matching_fast::<true, false, RUNTIME_LOG, true, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                } else {
                                    self.start_matching_fast::<true, false, RUNTIME_LOG, false, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                }
                            },
                            (false, ScanDensity::Dense) => {
                                if self.params.hash_log == HASH_LOG && !self.dict_prefix {
                                    self.start_matching_fast::<false, true, DENSE_HASH_LOG, false, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                } else {
                                    self.start_matching_fast::<false, true, RUNTIME_LOG, false, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                }
                            },
                            (true, ScanDensity::Dense) => {
                                if self.params.hash_log == HASH_LOG && !self.dict_prefix {
                                    self.start_matching_fast::<true, true, DENSE_HASH_LOG, false, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                } else {
                                    self.start_matching_fast::<true, true, RUNTIME_LOG, false, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                }
                            },
                        }
                    };
                }
                let attach = self.dict_attach_tables().is_some();
                if self.ldm.is_some() {
                    if attach {
                        scan_fast!(true, true);
                    } else {
                        scan_fast!(true, false);
                    }
                } else if attach {
                    scan_fast!(false, true);
                } else {
                    scan_fast!(false, false);
                }
                // This block's parse density picks the next block's
                // covered-fill policy. Structured shapes never fire
                // (json sits at 2.6-3.0 literal bytes per sequence; text
                // and skewed only ever fire literal-run tails below the
                // sequence floor), so their bytes stay identical.
                self.covered_fill = if seqs.len() >= COVERED_GATE_MIN_SEQS
                    && literals.len() >= COVERED_GATE_AVG_LL * seqs.len()
                {
                    CoveredFill::Strided
                } else {
                    CoveredFill::Dense
                };
                // Same-block dispatch of the next scan's instantiation:
                // match-dense, literal-light parses over a narrow literal
                // alphabet (the fed-back table's coverage) run dense.
                // Frame starts stay plain (no parse yet; DEFAULT_LIT_LENS
                // reads as a 256-wide alphabet).
                self.scan_density = if seqs.len() >= DENSE_GATE_MIN_SEQS
                    && literals.len() < DENSE_GATE_MAX_AVG_LL * seqs.len()
                    && covered_lit_symbols(&self.lit_lens) < DENSE_GATE_SYMS_MAX
                {
                    ScanDensity::Dense
                } else {
                    ScanDensity::Plain
                };
            },
            Strategy::Dfast(_) => {
                // The LDM candidate set is generated ahead of the scan
                // (the chain row's order); the consuming axis is
                // compile-time below, folding to the stock scan on the
                // empty set exactly like the fast arm.
                self.ldm_alphabet_gate();
                self.ldm_generate();
                // Key on the tables' actual lengths (what the scan body
                // derives): the two full rows cover every input the level
                // clamp leaves at full tables; smaller inputs (clamped
                // windows, shrunken logs) take the runtime-log
                // instantiation. Dictionary frames take the `MM4` body: an
                // attached frame folds the log inside
                // `start_matching_dfast` when its seeded tables match a
                // full row, every other dictionary shape stays runtime-log.
                // Small-input policy (libzstd's small-src rows run the
                // dfast short table at minMatch 4, i.e. a 4-byte hash): a
                // <= 128 KiB wide-alphabet frame takes the MM4 runtime-log body —
                // the dict rows' instantiation, so no new codegen — while
                // structured frames keep the 5-byte width (their 4-byte
                // candidates are net-negative).
                macro_rules! scan_dfast {
                    ($ldm:literal, $attach:literal) => {
                        if self.dict_row || (self.params.small_src && self.win_small_wide_fast()) {
                            if self.ramp.is_armed() {
                                self.start_matching_dfast::<
                                                            true,
                                                            true,
                                                            RUNTIME_LOG,
                                                            RUNTIME_LOG,
                                                            $ldm,
                                                            $attach,
                                                        >(literals, seqs);
                            } else {
                                self.start_matching_dfast::<
                                                            false,
                                                            true,
                                                            RUNTIME_LOG,
                                                            RUNTIME_LOG,
                                                            $ldm,
                                                            $attach,
                                                        >(literals, seqs);
                            }
                        } else {
                            let long_log = self.tables.head_len().trailing_zeros();
                            let small_log = self.tables.second_len().trailing_zeros();
                            match (self.ramp.is_armed(), long_log, small_log) {
                                (false, 17, 16) => {
                                    self.start_matching_dfast::<false, false, 17, 16, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                },
                                (true, 17, 16) => {
                                    self.start_matching_dfast::<true, false, 17, 16, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                },
                                (false, 18, 18) => {
                                    self.start_matching_dfast::<false, false, 18, 18, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                },
                                (true, 18, 18) => {
                                    self.start_matching_dfast::<true, false, 18, 18, $ldm, $attach>(
                                        literals, seqs,
                                    );
                                },
                                (armed, ..) => {
                                    if armed {
                                        self.start_matching_dfast::<
                                                                    true,
                                                                    false,
                                                                    RUNTIME_LOG,
                                                                    RUNTIME_LOG,
                                                                    $ldm,
                                                            $attach,
                                                                >(literals, seqs);
                                    } else {
                                        self.start_matching_dfast::<
                                                                    false,
                                                                    false,
                                                                    RUNTIME_LOG,
                                                                    RUNTIME_LOG,
                                                                    $ldm,
                                                            $attach,
                                                                >(literals, seqs);
                                    }
                                },
                            }
                        }
                    };
                }
                if self.dict_attach_tables().is_some() {
                    // Attached dictionary frames are gated to the dict-row
                    // geometry: the MM4 body, constant-log when the seeded
                    // tables match a full dfast row, with the payload table
                    // beside the read-only dictionary pair.
                    debug_assert!(self.dict_row);
                    if self.ldm.is_some() {
                        if self.ramp.is_armed() {
                            self.start_matching_dfast::<
                                true,
                                true,
                                RUNTIME_LOG,
                                RUNTIME_LOG,
                                true,
                                true,
                            >(literals, seqs);
                        } else {
                            self.start_matching_dfast::<
                                false,
                                true,
                                RUNTIME_LOG,
                                RUNTIME_LOG,
                                true,
                                true,
                            >(literals, seqs);
                        }
                    } else if self.ramp.is_armed() {
                        self.start_matching_dfast::<
                            true,
                            true,
                            RUNTIME_LOG,
                            RUNTIME_LOG,
                            false,
                            true,
                        >(literals, seqs);
                    } else {
                        self.start_matching_dfast::<
                            false,
                            true,
                            RUNTIME_LOG,
                            RUNTIME_LOG,
                            false,
                            true,
                        >(literals, seqs);
                    }
                } else if self.ldm.is_some() {
                    scan_dfast!(true, false);
                } else {
                    scan_dfast!(false, false);
                }
            },
            Strategy::Chain(_) => {
                self.ldm_alphabet_gate();
                self.ldm_generate();
                if self.ldm.is_some() {
                    self.start_matching_chain::<true>(literals, seqs);
                } else {
                    self.start_matching_chain::<false>(literals, seqs);
                }
            },
            Strategy::Row(row_log) => {
                // The LDM candidate set is generated ahead of the scan
                // (the chain row's order: alphabet gate first, then
                // generate); the consuming axis is compile-time below,
                // folding to the stock scan on the empty set exactly like
                // the chain arm.
                self.ldm_alphabet_gate();
                self.ldm_generate();
                // The ramp gate folds out of the per-candidate loop on
                // disarmed frames (the fast loop's RAMPED discipline; the
                // env-gated ramp never arms on default paths).
                macro_rules! scan_row_ldm {
                    ($ldm:literal) => {
                        if self.ramp.is_armed() {
                            match row_log {
                                4 => self.start_matching_row::<4, true, $ldm>(literals, seqs),
                                5 => self.start_matching_row::<5, true, $ldm>(literals, seqs),
                                _ => self.start_matching_row::<6, true, $ldm>(literals, seqs),
                            }
                        } else {
                            match row_log {
                                4 => self.start_matching_row::<4, false, $ldm>(literals, seqs),
                                5 => self.start_matching_row::<5, false, $ldm>(literals, seqs),
                                _ => self.start_matching_row::<6, false, $ldm>(literals, seqs),
                            }
                        }
                    };
                }
                if self.ldm.is_some() {
                    scan_row_ldm!(true);
                } else {
                    scan_row_ldm!(false);
                }
            },
            Strategy::Opt(knobs) => {
                self.ldm_alphabet_gate();
                self.ldm_generate();
                let won = self.start_matching_opt(knobs, literals, seqs);
                self.ldm_note_block(won);
            },
            Strategy::BtLazy(knobs) => {
                // The reset's deferred clear lands at the first searching
                // block (see `dubt_stale`). Heads only: the ring needs no
                // clear once the heads are zeroed — every ring read is
                // reached through a link (a fill-time chain link, a head, a
                // descent child) whose value names a position this frame
                // already filled, and the fill rewrites both ring slots of
                // every position it covers, so stale ring slots sit at
                // positions no this-frame link can ever name (see
                // `dubt.rs`'s provenance note).
                if self.dubt_stale {
                    #[cfg(feature = "std")]
                    self.adopt_dict_btlazy_fill(knobs);
                    if self.dubt_stale {
                        self.dubt_table.fill(0);
                        self.dubt_stale = false;
                    }
                }
                let step = self.bt_lazy_step();
                self.ldm_alphabet_gate();
                self.ldm_generate();
                let won = self.start_matching_btlazy(knobs, literals, seqs, step);
                self.ldm_note_block(won);
            },
        }
        self.absorb_probe_stats(literals, seqs);
    }

    /// LDM-index a block the scan will not parse (incompressibility-gated,
    /// RLE-skipped, or parsed by the DUBT head): the bytes stay matchable
    /// far-distance history for later blocks, and the rolling hash stays
    /// fed to the block end. The mid-size population skips `Skipped`
    /// blocks entirely: such a frame cannot latch through them (no scan
    /// runs, so quiet never counts — random paid half its speed in fills
    /// for entries nothing can match), and max-entropy or uniform windows
    /// carry no far class anyway. The full-window population keeps the
    /// fill unconditionally (its bytes are frozen).
    fn ldm_fill_block(&mut self, why: LdmFill) {
        self.ldm_alphabet_gate();
        // Skipped blocks stop filling except for the full-window population
        // (the chain row, and the armed fast/dfast rows whose widened
        // window is that same frozen population), whose bytes are frozen.
        // The opt rows have no frozen
        // population, so they exempt Skipped blocks at every window: the
        // latch cannot fire through them either way (no scan runs), and
        // max-entropy or uniform windows carry no far class.
        if why == LdmFill::Skipped
            && !(matches!(
                self.params.strategy,
                Strategy::Chain(_) | Strategy::Fast | Strategy::Dfast(_) | Strategy::Row(_)
            ) && self.params.window >= LDM_FULL_WINDOW)
        {
            return;
        }
        if self.ldm.is_none() {
            return;
        }
        if why == LdmFill::Skipped {
            // Deferred to the next consumer: a gated run that never reaches
            // a scan needs no candidates, and the flushing fill indexes the
            // union span in the per-block fills' own insert order.
            self.ldm_deferred = true;
            return;
        }
        if self.ldm_deferred {
            // The union span: the gated run this block follows, then this
            // block.
            self.ldm_fill_through(self.block_end);
            return;
        }
        // No run pending: index this block alone. A fed position below the
        // block start is the mid-size population's skipped run, which the
        // next `generate` re-arms across instead of indexing.
        let win = window_slice(&self.win, self.ext.as_ref());
        self.ldm
            .as_mut()
            .unwrap()
            .fill(win, self.win_base, self.block_start, self.block_end);
    }

    /// Fill the LDM index from its fed position through `end`, covering
    /// whatever [`Self::ldm_fill_block`] deferred: one pass over the union
    /// span inserts the same splits in the same order the per-block fills
    /// would have (every deferred block's fill was skipped, so nothing
    /// inserted in between), and the rolling state is continuous across
    /// the span. Callers only reach here while the window still holds the
    /// span's bytes.
    fn ldm_fill_through(&mut self, end: u64) {
        self.ldm_deferred = false;
        let Some(ldm) = &mut self.ldm else { return };
        let base = ldm.fed();
        if end <= base {
            return;
        }
        let win = window_slice(&self.win, self.ext.as_ref());
        debug_assert!(self.win_base <= base);
        ldm.fill(win, self.win_base, base, end);
    }

    /// The mid-size population's alphabet gate ([`LDM_SYMS_MIN`]): run
    /// once per frame at the first block that reaches LDM, before any of
    /// its own indexing — a poor alphabet disarms outright, bounding the
    /// split-pass tax at the head span already filled. Every population
    /// gates at every window (2026-09-24, with the chain row's gap-parse
    /// consumer): the full-window exemption's blind spot was the unpledged
    /// stream, whose unknown size leaves the row window unclamped at W26 —
    /// a low-alphabet stream then armed LDM with no latch floor (quiet
    /// never counts inside the first window), and the wholesale consumer
    /// emits its structural candidates where the injection model merely
    /// priced them (text.balanced stream +436 B). The sample spans the
    /// job's whole fed window, not the committed block alone, because the
    /// split table the gate prices already covers that window: a
    /// block-aligned narrow span (the low-alphabet region a concatenated
    /// binary's job start lands in, 53 and 68 sampled distinct against
    /// 225-240 over the same jobs' windows at the dll400 field shape)
    /// parked `LdmState`s whose window carries the wide alphabet. The
    /// union sample arms strictly more often than the block sample, runs
    /// once per frame or job at the first LDM block, and stays cheap: the
    /// strided walk takes at most 2048 samples whatever the span. dll100
    /// and every corpus cell keep their bytes.
    fn ldm_alphabet_gate(&mut self) {
        if self.ldm_checked || self.ldm.is_none() {
            return;
        }
        self.ldm_checked = true;
        let win = window_slice(&self.win, self.ext.as_ref());
        // The window holds the committed block, so the cursor pairs cannot
        // wrap.
        let end = (self.block_end - self.win_base) as usize;
        if sampled_distinct(win, 0, end, LDM_SYMS_MIN) < LDM_SYMS_MIN {
            // Park, don't drop: the pooled state re-arms the same window
            // next frame, and the re-allocation churned megabytes on
            // low-alphabet shapes (the zeros regression's residue).
            self.ldm_parked = self.ldm.take();
            self.ldm_deferred = false;
            self.ldm_seqs.clear();
        }
    }

    /// Post-block latch bookkeeping, shared by the consumers (the chain
    /// scan's `ldm_won`, the optimal parser's out-length signal): a block
    /// whose LDM candidate won resets the quiet counter; a winless block
    /// past the far-history horizon counts quiet, and [`LDM_QUIET`]
    /// consecutive quiet blocks latch the generator off. Quiet counts only
    /// where a beyond-reach twin could exist at all — the frame's first
    /// `window` bytes have no content far enough back — and stops once the
    /// latch is on (a canary revival is the only event that needs the
    /// counter again, and it resets it).
    fn ldm_note_block(&mut self, won: bool) {
        if self.ldm.is_none() {
            return;
        }
        if won {
            self.ldm_quiet = 0;
        } else if !self.ldm_dead
            // The window holds the committed block, so the cursor pair
            // cannot wrap.
            && self.block_end - self.win_base > self.params.window as u64
        {
            self.ldm_quiet += 1;
            if self.ldm_quiet >= LDM_QUIET {
                self.ldm_dead = true;
            }
        }
    }

    /// Generate this block's long-distance candidates into
    /// [`Self::ldm_seqs`] ahead of the consuming scan (chain or optimal
    /// parser).
    #[inline(never)]
    fn ldm_generate(&mut self) {
        self.ldm_seqs.clear();
        if let Some(feed) = self.ldm_feed.as_deref() {
            // The serial feed: candidates were generated frame-continuously
            // ahead of every job (the beyond-reach filter ran at
            // publication), so this block's set is the published span's
            // slice by split position. The publication chunk bounds a
            // span's length at a global block lattice; a job's own block
            // end can sit earlier (a start off that lattice), so clip the
            // stored span at this block's end exactly as a same-block
            // generation would.
            let lo = feed.partition_point(|s| s.split < self.pos);
            let hi = feed.partition_point(|s| s.split < self.block_end);
            for s in &feed[lo..hi] {
                let end = (s.split + s.len as u64).min(self.block_end);
                if end > s.split {
                    self.ldm_seqs.push(LdmSeq {
                        split: s.split,
                        offset: s.offset,
                        len: (end - s.split) as u32,
                    });
                }
            }
            return;
        }
        // The gated run below comes first: a latched-off generator still
        // owes the fill its rolling state, and the flush is a no-op when
        // nothing was deferred.
        if self.ldm_deferred {
            self.ldm_fill_through(self.pos);
        }
        if self.ldm_dead {
            self.ldm_canary += 1;
            if self.ldm_canary < LDM_CANARY {
                return;
            }
            self.ldm_canary = 0;
        }
        if let Some(ldm) = &mut self.ldm {
            let win = window_slice(&self.win, self.ext.as_ref());
            let reach = self.params.chain_reach.unwrap_or(self.params.window) as u64;
            ldm.generate(
                &mut self.ldm_seqs,
                win,
                self.win_base,
                self.pos,
                self.block_end,
            );
            // Only offsets beyond the consumer's search domain survive:
            // nearer candidates are the dense tables' own class (the
            // newest-wins heads already serve the modal repeat distance),
            // and probing them measured as pure interference — a far read
            // per split plus a miss-step clamp on tiled data.
            self.ldm_seqs.retain(|s| s.offset.get() as u64 > reach);
            if self.ldm_dead && !self.ldm_seqs.is_empty() {
                self.ldm_dead = false;
                self.ldm_quiet = 0;
            }
        }
    }

    /// Roll the fast/dfast tables into a fresh coordinate epoch (see
    /// `fast_shift`): clear both tables and restart the shift at the
    /// window floor — or at `pos - FAST_EPOCH_SPAN` when the window
    /// itself spans past that (a borrowed full-input window on a >2-GiB
    /// bulk encode, where the floor must move with the scan). Either
    /// choice keeps the shift at or below every position the cleared
    /// tables will hold and within one span of the scan, which is all the
    /// truncated-entry resolve needs; the cleared entries are all beyond
    /// every strategy's match reach, so the rollover costs no candidate.
    /// (The caller's `pos - fast_shift > FAST_EPOCH_SPAN` trigger holds
    /// `pos` above the span, so the floor subtraction cannot wrap.)
    fn fast_epoch_advance(&mut self) {
        debug_assert!(matches!(
            self.params.strategy,
            Strategy::Fast | Strategy::Dfast(_)
        ));
        self.drop_dict_attach();
        clear_table(self.tables.buf_mut());
        self.fast_shift = self.win_base.max(self.pos - FAST_EPOCH_SPAN);
    }

    /// Roll the chain heads into a fresh coordinate epoch (see
    /// `head_origin`): clear the head table and restart the origin at the
    /// negated `floor`, so every position written afterwards packs as
    /// `pos - floor + 1` — window-relative at the scan's floor,
    /// strip-relative at a fill's — keeping the u64-domain resolve exact
    /// at any stream size. The cleared entries sit GiBs beyond every
    /// strategy's reach (the roll bar towers over any window), so the
    /// rollover costs no candidate; the floor is at or below every
    /// position the scans and fills can still write, which also keeps the
    /// empty sentinel's `q > reach` rejection exact.
    fn chain_epoch_roll(&mut self, floor: u64) {
        debug_assert!(matches!(self.params.strategy, Strategy::Chain(_)));
        clear_table(self.tables.heads_mut());
        self.head_origin = floor.wrapping_neg();
    }

    /// Hash log of the table writes that target the upcoming fast scan
    /// (the gap fill, the strip fill, the RLE insert). A dense block of a
    /// full-row no-dict frame scans the gated [`DENSE_HASH_LOG`] half, so
    /// its fills must index the same half or their candidates stay
    /// invisible. The strip fill runs ahead of a job's first block and
    /// reads the verdict the previous block left behind — the same verdict
    /// that block's dispatch consumes.
    fn fast_fill_log(&self) -> u32 {
        if self.scan_density == ScanDensity::Dense
            && self.params.hash_log == HASH_LOG
            && !self.dict_prefix
        {
            DENSE_HASH_LOG
        } else {
            self.params.hash_log
        }
    }

    /// Dense catch-up fill for the table strategies: the positions an
    /// incompressibility-gated block skipped ([`Matcher::skip_if_incompressible`])
    /// become searchable again before the next scan reads the tables. Gated
    /// blocks are near-certainly matchless, so this only ever runs on a
    /// gate→scan transition — an all-random input never pays it, and mixed
    /// input pays it once per gated streak. The fill is dense and
    /// oldest-to-newest exactly like a scan's miss-path inserts, so the
    /// tables come back scan-equivalent up to the fill convention's
    /// one-position tail margin (see the bound note inside); positions
    /// older than the match window cannot resolve and are skipped (the
    /// same clamp as the opt tree's fill).
    #[inline(never)]
    fn catch_up_insertions(&mut self) {
        if self.gap_start == u64::MAX {
            return;
        }
        let block_start = self.block_start;
        let win_base = self.win_base;
        let from = self
            .gap_start
            .max(win_base)
            .max(block_start.saturating_sub(self.params.window as u64));
        // Each insert hashes HASH_READ bytes at `idx`, but the window only
        // guarantees coverage up to the gated block's end: a block of fewer
        // than HASH_READ bytes right after a gated one (bulk/MT windows
        // borrow the caller's slice) would overread. A scan of the gated
        // block itself inserts through `block_start - HASH_READ` inclusive
        // (its loop stops with `block_end - pos >= HASH_READ` yet still
        // stores at that pos); this exclusive bound stops one position
        // earlier — the same tail margin as every other fill path
        // (`last = len - HASH_READ; while idx < last`), so the tables come
        // back scan-equivalent up to that shared conservatism and never
        // past the coverage the window guarantees.
        // The window holds the committed block, so `block_start >= win_base`
        // and the subtraction cannot wrap.
        let to = ((block_start - win_base) as usize).saturating_sub(HASH_READ);
        let win = window_slice(&self.win, self.ext.as_ref());
        // `from` is floored at `win_base` above, so the index derivation
        // cannot wrap.
        let mut idx = (from - win_base) as usize;
        // The fast/dfast inserts ride their tables' coordinate epoch
        // (`fast_shift`; zero on chain/row states, which never set it).
        let shift = self.fast_shift;
        let attach_bias = self.attach_bias();
        match self.params.strategy {
            Strategy::Fast => {
                let log = self.fast_fill_log();
                let heads = TableHandle::at(self.tables.heads_mut().as_mut_ptr(), log);
                while idx < to {
                    insert_at(
                        win,
                        heads,
                        WinPos::new(win_base, win_base + idx as u64),
                        shift,
                        log,
                        attach_bias,
                    );
                    idx += 1;
                }
            },
            Strategy::Dfast(small_log) => {
                let long_log = self.params.hash_log;
                let width = ChainHashWidth::of(self.dict_row);
                let (long, small) = self
                    .tables
                    .dfast_pair(1usize << long_log, long_log, small_log);
                while idx < to {
                    put_both(
                        long,
                        small,
                        win,
                        WinPos::new(win_base, win_base + idx as u64),
                        shift,
                        long_log,
                        small_log,
                        width,
                        attach_bias,
                    );
                    idx += 1;
                }
            },
            Strategy::Chain(_) => {
                let hash_log = self.params.hash_log;
                let width = ChainHashWidth::of(self.dict_row);
                let (heads, links) = self.tables.chain_pair(hash_log);
                let origin = self.head_origin;
                while idx < to {
                    insert_linked_at(
                        win,
                        heads,
                        links,
                        WinPos::new(win_base, win_base + idx as u64),
                        hash_log,
                        width,
                        origin,
                    );
                    idx += 1;
                }
            },
            Strategy::Row(row_log) => {
                let hash_log = self.params.hash_log;
                let width = ChainHashWidth::of(self.dict_row);
                let tables = RowHandle::at(
                    self.tables.buf_mut().as_mut_ptr(),
                    self.row_heads.as_mut_ptr(),
                    self.row_heads.len(),
                );
                while idx < to {
                    let h = row_hash_at(win, idx, hash_log, row_log, width);
                    match row_log {
                        4 => row_insert_fill::<4>(tables, h, win_base + idx as u64),
                        5 => row_insert_fill::<5>(tables, h, win_base + idx as u64),
                        _ => row_insert_fill::<6>(tables, h, win_base + idx as u64),
                    }
                    idx += 1;
                }
            },
            // The tree strategies fill their tree lazily from `next_update`.
            Strategy::Opt(_) | Strategy::BtLazy(_) => {},
        }
        self.gap_start = u64::MAX;
    }
}

#[cfg(feature = "scan_census")]
pub(crate) mod census;
mod gates;
mod hash;
mod params;
mod parse_btlazy;
mod parse_chain;
mod parse_dfast;
mod parse_fast;
mod parse_opt;
mod parse_row;
mod price;
mod range;
mod tables;
#[cfg(test)]
mod tests;

pub(super) use gates::RampGate;
#[cfg(feature = "std")]
pub(crate) use gates::SharedGatePrefix;
use gates::*;
use hash::*;
pub(in crate::encoding) use hash::{
    extend_match, hash3_at, hash4_at, hash5_at, hit3, read4, read8,
};
// SMALL_SRC_MAX feeds only `dict_seed_key`'s std-gated body.
#[cfg(feature = "std")]
#[cfg(feature = "std")]
use params::SMALL_SRC_MAX;
#[cfg(feature = "std")]
use params::params_for_level;
// The row-band verdict's head sample feeds the job path alone.
#[cfg(feature = "std")]
pub(crate) use params::row_light_head_band;
#[cfg(feature = "std")]
pub(crate) use params::{
    BALANCED_ROW_REACH, bt_domain_class_frame, bt_domain_needs_body, bt_domain_sparse_wide,
};
pub(crate) use params::{
    BALANCED_STORE_HEAD_SPAN, BT_DOMAIN_DENSE_SPAN, BalancedStore, BtDomain, LDM_FULL_WINDOW,
    LDM_MIDSIZE_WINDOW, LDM_SYMS_MIN, LdmArming, OptStripFill, ROW_ATTEMPTS_HEAD_SPAN,
    balanced_store, bt_domain_class,
};
use params::{
    BT_DENSE_LIMIT, BtStepPhase, DEEP_EFFORT_HEAD_SPAN, DeepEffort, HEAD_HASH_LOG, HEAD_KNOBS,
    HEAD_LIMIT, HEAD_MIN_TOTAL, HEAD_SYMS_MIN, HeadPhase, LDM_CANARY, LDM_QUIET, LEVEL_PARAMS,
    LdmFill, LevelParams, RowAttempts, SMALL_SRC_HEAD_SPAN, SmallDictRow, SmallSrcRow, Strategy,
    deep_narrow_head, ldm_min_window, params_for, params_for_row, row_attempts_light,
    sampled_distinct, small_dict_row, small_src_btlazy_head, small_src_class_plain_only,
    small_src_class_swapped,
};
#[cfg(feature = "std")]
pub(crate) use params::{far_repeat_dominant, ldm_head_parses};
use range::IdxRange;

#[cfg(debug_assertions)]
use super::poison;

/// Whether `level`/`shape` names a fast/dfast LDM row whose stock window
/// sits below the far domain — the population the pre-header far-class
/// screen (encoding::far_screen) serves. Every far-class arming context
/// for these rows keys on this plus a declared-length bar (see
/// `apply_level` and `far_screen::mt_capture_window`). A user-forced
/// windowLog opts out: the window the lift would raise is the user's
/// memory bound (C's override order — `ZSTD_getCParamsFromCCtxParams`
/// applies the forced windowLog after the LDM default, and adjustCParams
/// never raises it), so under one the whole far-class lattice (screens,
/// capture windows) stands down exactly as under an explicit LDM switch.
pub(crate) fn fast_row_far_class(level: Level, shape: InputShape) -> bool {
    let params = params_for(level, shape);
    params.ldm
        && matches!(params.strategy, Strategy::Fast | Strategy::Dfast(_))
        && params.window < LDM_FULL_WINDOW
        && shape.window_log.is_none()
}

/// Whether a frame at `level`/`shape` should run the pre-header far-class
/// screen (encoding::far_screen): a fast/dfast row with LDM whose stock
/// window sits below the far domain and whose declared length lands in
/// the mid-size band [LDM_MIDSIZE_WINDOW, LDM_FULL_WINDOW) — at the full
/// window the declared length arms on its own geometry, below the band
/// the row never arms, so neither side runs a screen (and no screen may
/// run at the full window: a far-class file whose repeats start past the
/// sample would be falsely rejected there, where geometry must keep
/// arming it). An unpledged stream (no declared length) always screens:
/// no length exists to band-check, so the screen's own verdict is the
/// arming evidence — a window descriptor is a maximum, content may run
/// shorter — and a stream ending or flushing below the screen's staging
/// span never pays it (the core cancels the pending screen there).
pub(crate) fn fast_row_screen_pending(level: Level, shape: InputShape) -> bool {
    fast_row_far_class(level, shape)
        && match shape.len {
            None => true,
            Some(n) => (LDM_MIDSIZE_WINDOW as u64..LDM_FULL_WINDOW as u64).contains(&n),
        }
}
/// Whether two seeded drivers hold the same REACHABLE state: the seed
/// image cache's exactness gate (compare a freshly seeded driver with one
/// restored into pooled residue). Every captured field is compared; the
/// uncaptured pieces follow their neutrality contracts from
/// [`DriverSeedImage`]'s doc — the tree tables fully on the eager-fill
/// shapes and by length only on the skip shapes, the chain ring beyond
/// the dictionary's written slots (stale links there are unreachable: a
/// walk only reads slots of inserted positions), `ldm_parked` and the
/// scratch buffers not at all.
#[cfg(all(test, feature = "std"))]
pub(crate) fn same_seeded_state(a: &MatchGeneratorDriver, b: &MatchGeneratorDriver) -> bool {
    let scalars = a.win_base == b.win_base
        && a.pos == b.pos
        && a.block_end == b.block_end
        && a.anchor == b.anchor
        && a.block_start == b.block_start
        && a.next_update == b.next_update
        && a.gap_start == b.gap_start
        && a.head_origin == b.head_origin
        && a.fast_shift == b.fast_shift
        && a.miss_count == b.miss_count
        && a.covered_fill == b.covered_fill
        && a.scan_density == b.scan_density
        && a.params == b.params
        && a.rep == b.rep
        && a.rep_pending == b.rep_pending
        && a.lit_lens == b.lit_lens
        && a.seed_offset == b.seed_offset
        && a.seed_hits == b.seed_hits
        && a.seed_budget == b.seed_budget
        && a.shape == b.shape
        && a.reach_choice == b.reach_choice
        && a.small_src_row == b.small_src_row
        && a.row_attempts == b.row_attempts
        && a.deep_effort == b.deep_effort
        && a.bt_domain == b.bt_domain
        && a.ldm_arming == b.ldm_arming
        && a.ldm_mode == b.ldm_mode
        && a.dubt_head == b.dubt_head
        && a.bt_step == b.bt_step
        && a.long_compare == b.long_compare
        && a.rep_probes == b.rep_probes
        && a.dubt_stale == b.dubt_stale
        && a.ldm_quiet == b.ldm_quiet
        && a.ldm_dead == b.ldm_dead
        && a.ldm_canary == b.ldm_canary
        && a.ldm_checked == b.ldm_checked
        && a.strip_parse == b.strip_parse
        && a.deferred_strip.is_none()
        && b.deferred_strip.is_none()
        && a.dict_row == b.dict_row
        && a.gate_hold == b.gate_hold
        && a.ramp == b.ramp
        && a.chain_filled == b.chain_filled
        && a.opt_state == b.opt_state
        && a.tables.head_len() == b.tables.head_len()
        && a.ext.is_none()
        && b.ext.is_none()
        && a.probe_stats.is_none()
        && b.probe_stats.is_none()
        && a.small_src_pending.is_none()
        && b.small_src_pending.is_none()
        && a.row_attempts_pending.is_none()
        && b.row_attempts_pending.is_none()
        && a.deep_effort_pending.is_none()
        && b.deep_effort_pending.is_none()
        && a.bt_domain_pending.is_none()
        && b.bt_domain_pending.is_none()
        && a.small_wide.is_none()
        && b.small_wide.is_none()
        && a.ldm_seqs.is_empty()
        && b.ldm_seqs.is_empty();
    // Coordinate origins. The eager-fill shapes canonicalized the opt
    // origin to 0 (zeroed tables carry no residue to invalidate), so the
    // restored value is the captured one and equality is the equivalence.
    // The skip shapes keep R57's reasoning: the origin is restored against
    // the state's own residue (reset's own moves), not replayed from the
    // capture; the opt-family value is equivalent when it retires every
    // position the state has written, and outside the opt family
    // `opt_table` is empty so the value is inert. `strip_mark` (restored
    // as reset's stash) is consumed only by strip prefills, which these
    // single-threaded states never run; a superset high-water only
    // over-advances a future origin — the safe direction — so coverage
    // subsumption is the equivalence.
    let tree_canonical = a.dict_tree_filled();
    let opt = matches!(a.params.strategy, Strategy::Opt(_));
    let origins = if tree_canonical {
        a.opt_origin == b.opt_origin
    } else {
        (!opt || b.opt_origin > b.pos) && b.opt_origin >= a.opt_origin
    } && b.strip_mark >= a.strip_mark;
    // Head tables: fully cleared and refilled at seeding. The chain ring
    // is position-keyed: only the dictionary's own slots are written
    // (a fresh state holds zeros in the rest; residue there is
    // unreachable). An attached fast/dfast state keeps its dictionary half
    // out of `tables`: the logical table is the attached snapshot with no
    // live payload writes, so compare that snapshot to the fresh state's
    // full table (and to the other state's snapshot when both attach).
    let tables = {
        let no_live_payload = |d: &MatchGeneratorDriver| {
            let tag = d.payload_tag;
            d.tables.buf().iter().all(|&e| e <= tag)
        };
        match (a.dict_attach_tables(), b.dict_attach_tables()) {
            (None, None) => {
                a.tables.heads() == b.tables.heads() && {
                    let (ring_a, ring_b) = (a.tables.second(), b.tables.second());
                    let written = (a.pos as usize).min(ring_a.len());
                    ring_a.len() == ring_b.len() && ring_a[..written] == ring_b[..written]
                }
            },
            (Some(da), Some(db)) => {
                da.buf() == db.buf()
                    && da.head_len() == db.head_len()
                    && a.tables.len() == da.len()
                    && b.tables.len() == db.len()
                    && no_live_payload(a)
                    && no_live_payload(b)
            },
            (None, Some(db)) => {
                a.tables.buf() == db.buf()
                    && a.tables.head_len() == db.head_len()
                    && b.tables.len() == db.len()
                    && no_live_payload(b)
            },
            (Some(da), None) => {
                b.tables.buf() == da.buf()
                    && b.tables.head_len() == da.head_len()
                    && a.tables.len() == da.len()
                    && no_live_payload(a)
            },
        }
    };
    // Tree tables: full equality on the eager-fill shapes (the seeding
    // canonicalized them to zero before filling, so every slot -- written
    // by the fill or not -- is a function of the key alone); length-only
    // on the skip shapes (residue rides the neutrality contracts).
    let tree_tables = if tree_canonical {
        a.opt_table == b.opt_table
            && a.bt == b.bt
            && a.hash3 == b.hash3
            && a.dubt_table == b.dubt_table
            && a.dubt_bt == b.dubt_bt
    } else {
        a.opt_table.len() == b.opt_table.len()
            && a.bt.len() == b.bt.len()
            && a.hash3.len() == b.hash3.len()
            && a.dubt_table.len() == b.dubt_table.len()
            && a.dubt_bt.len() == b.dubt_bt.len()
    };
    let buffers = window_slice(&a.win, None) == window_slice(&b.win, None)
        && a.row_heads == b.row_heads
        && a.probe == b.probe
        && tree_tables;
    let ldm = match (&a.ldm, &b.ldm) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            LdmState::is_stale(x) == LdmState::is_stale(y)
                && (LdmState::is_stale(x) || x.snapshot().same_as(&y.snapshot()))
        },
        _ => false,
    };
    scalars && origins && tables && buffers && ldm
}

use parse_row::{RowHandle, row_fill_grid, row_hash_at, row_insert, row_insert_fill};
pub(in crate::encoding) use price::pays_for_offset_lit;
use price::*;
use tables::*;
pub(in crate::encoding) use tables::{pack_pos, push_seq_packed};

/// The shared row-strip snapshots move into their adopter instead of copying
/// and the adopter's previous tables return as a builder spare: the moved
/// snapshot must land the same tables as a stock fill and a reused spare
/// must carry the next prefix's tables bit for bit.
#[cfg(all(test, feature = "std"))]
mod row_strip_spare_tests {
    use super::*;

    fn wide_frame(len: usize) -> Vec<u8> {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        (0..len).map(|_| (rand() >> 24) as u8).collect()
    }

    fn row_driver(head: &[u8]) -> MatchGeneratorDriver {
        let mut d = MatchGeneratorDriver::new_direct();
        d.set_ldm_arming(LdmArming::Job);
        d.reset(Level::Balanced);
        d.consider_balanced_store(head, Level::Balanced);
        assert!(
            matches!(d.params.strategy, Strategy::Row(_)),
            "the fixture must resolve the row class"
        );
        d
    }

    fn stock_tables(frame: &[u8], cut: usize, head: &[u8]) -> (Vec<u32>, Vec<u8>) {
        let mut stock = row_driver(head);
        stock.row_grid_fill_shared(&frame[..cut], 0, 0, cut - HASH_READ, SHARED_PREFILL_STRIDE);
        (stock.tables.buf().to_vec(), stock.row_heads)
    }

    #[test]
    fn row_strip_snapshot_adopts_owned_tables_and_reuses_spares() {
        let data = wide_frame(1 << 20);
        let head = data[..8192].to_vec();
        let cut1 = 384 * 1024usize;
        let cut2 = 768 * 1024usize;

        let mut builder = row_driver(&head);
        builder.fill_row_strip_shared_build(&data[..cut1], 0, SHARED_PREFILL_STRIDE);
        let snap1 = builder.row_strip_snapshot(cut1 as u64, None);
        assert_eq!(snap1.upto, cut1 as u64);

        // The adopter takes the snapshot's tables by move and returns its
        // own pair as the next spare.
        let mut adopter = row_driver(&head);
        let old_heads = adopter.row_heads.clone();
        let spare = adopter.adopt_row_strip_shared(snap1, &data[..cut1]);
        let (stock_tables1, stock_heads1) = stock_tables(&data, cut1, &head);
        assert_eq!(adopter.tables.buf(), &stock_tables1[..], "adopted tables");
        assert_eq!(adopter.row_heads, stock_heads1, "adopted heads");
        assert_eq!(
            spare.row_heads, old_heads,
            "the returned pair is the driver's old one"
        );

        // A snapshot copied into the returned spare must reproduce the next
        // prefix, so the reused mapping carries the same bytes as a fresh
        // buffer.
        let spare_ptr = spare.tables.buf().as_ptr();
        let mut builder2 = row_driver(&head);
        builder2.fill_row_strip_shared_build(&data[..cut2], 0, SHARED_PREFILL_STRIDE);
        let snap2 = builder2.row_strip_snapshot(cut2 as u64, Some(spare));
        let (stock_tables2, stock_heads2) = stock_tables(&data, cut2, &head);
        assert_eq!(
            snap2.tables.tables.buf(),
            &stock_tables2[..],
            "reused spare tables"
        );
        assert_eq!(
            snap2.tables.tables.buf().as_ptr(),
            spare_ptr,
            "reused spare mapping"
        );
        assert_eq!(snap2.tables.row_heads, stock_heads2, "reused spare heads");
    }

    #[test]
    fn row_strip_snapshot_move_swaps_the_live_and_spare_pairs() {
        let data = wide_frame(1 << 20);
        let head = data[..8192].to_vec();
        let cut = 512 * 1024usize;
        let mut builder = row_driver(&head);
        builder.fill_row_strip_shared_build(&data[..cut], 0, SHARED_PREFILL_STRIDE);
        let live_ptr = builder.tables.buf().as_ptr();

        let mut donor = row_driver(&head);
        donor.tables.buf_mut()[3] = 0xdead_beef;
        donor.row_heads[5] = 9;
        let spare_ptr = donor.tables.buf().as_ptr();
        let spare = RowStripTables {
            tables: donor.tables,
            row_heads: donor.row_heads,
        };

        let snap = builder.row_strip_snapshot_move(cut as u64, Some(spare));
        let (stock_tables, stock_heads) = stock_tables(&data, cut, &head);
        assert_eq!(snap.tables.tables.buf(), &stock_tables[..], "moved tables");
        assert_eq!(snap.tables.row_heads, stock_heads, "moved heads");
        assert_eq!(
            snap.tables.tables.buf().as_ptr(),
            live_ptr,
            "snapshot owns live"
        );
        assert_eq!(
            builder.tables.buf().as_ptr(),
            spare_ptr,
            "builder owns spare"
        );
        assert_eq!(builder.tables.buf()[3], 0xdead_beef, "spare content kept");
        assert_eq!(builder.row_heads[5], 9, "spare heads kept");
    }

    /// The shared-strip abort fallback clears the kept row table and cycling
    /// heads before its own grid fill: a reset state carries the previous
    /// frame's pair into `arm_job_strip_shared`, which skips
    /// `fill_window_grid`'s clear. The fallback must land the fresh driver's
    /// stock fill byte for byte.
    #[test]
    fn shared_abort_fallback_clears_stale_row_tables_and_heads() {
        let data = wide_frame(1 << 20);
        let head = data[..8192].to_vec();
        let cut = 512 * 1024usize;
        let mut d = row_driver(&head);
        d.fill_row_strip_shared_build(&data, 0, SHARED_PREFILL_STRIDE);
        assert!(
            d.row_heads.iter().any(|&h| h != 0),
            "the fixture must leave cycling heads behind"
        );
        d.reset_balanced(Level::Balanced, &head);
        assert!(
            d.row_heads.iter().any(|&h| h != 0),
            "reset_balanced keeps the previous frame's heads"
        );
        let share = crate::common::monitor::Monitor::new(SharedStripPublish {
            published: Vec::new(),
            demanded: false,
            aborted: true,
            finished: 0,
            adopters: 1,
        });
        let poison: PoisonSlot = std::sync::Mutex::new(None);
        d.arm_job_strip_shared(&data[..cut], 0, SharedRowStripGate {
            share: &share,
            poison: &poison,
        });
        d.flush_deferred_strip();

        let mut fresh = row_driver(&head);
        fresh.prefill_job_strip(&data[..cut], 0);
        fresh.flush_deferred_strip();
        assert_eq!(d.tables.buf(), fresh.tables.buf(), "abort fallback tables");
        assert_eq!(d.row_heads, fresh.row_heads, "abort fallback heads");
        assert_eq!(d.seed_offset, fresh.seed_offset, "abort fallback seed");
    }
}

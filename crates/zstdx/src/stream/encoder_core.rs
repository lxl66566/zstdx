//! The incremental frame-encoding core shared by the stream encoders.
//!
//! It assembles the same building blocks as [`FrameCompressor`]'s loop
//! (matcher window, block encoder, frame checksum) but is fed explicitly
//! instead of pulling from a [`Read`]: [`FrameEncoderCore::write`] stages
//! bytes, full blocks are committed and encoded as they fill, and
//! [`FrameEncoderCore::finish`] emits the last block plus checksum. With no
//! intermediate flushes the output matches [`encoding::compress`] over the
//! same bytes, and the one divergence class is a hint-less balanced-row
//! stream that clears [`reach_probe::PROBE_MIN_FRAME`] streamed bytes: the
//! core then runs the row's head verdicts (see
//! [`FrameEncoderCoreSt::resolve_head_verdicts`]) and the frame carries
//! their bytes while the one-shot keeps the stock parse.

use alloc::vec::Vec;

use crate::{
    EncoderOptions, Error, Level, Result,
    blocks::block::BlockType,
    common::MAX_BLOCK_SIZE,
    encoding::{
        Matcher,
        block_enc::compressed::{BlockScratch, DictEntropy, LitStreams, SeqCostMode},
        block_header::BlockHeader,
        checksum::{BlockChecksum, FrameHasher},
        compress_fastest, far_screen,
        frame_compressor::{CompressState, FseTables},
        frame_header::FrameHeader,
        match_generator::{
            BALANCED_STORE_HEAD_SPAN, BT_DOMAIN_DENSE_SPAN, BalancedStore, LdmArming,
            MatchGeneratorDriver, balanced_store, fast_row_screen_pending,
        },
        pre_split, reach_probe, util,
    },
};

/// The single-threaded streaming pull size: the read encoder's staging
/// chunk and the owned feed's single-threaded demotion both pull at this
/// cadence, so the demotion's closing shape tracks the read encoder's
/// over the same source (the measured granularity — see the read
/// encoder's staging chunk).
pub(crate) const ST_PULL: usize = 16 * 1024;

/// Debug poison wall over a `Vec`'s spare capacity — the ASAN-blind zone
/// past a buffer's logical length but inside its allocation. [`vec_poison::fill`]
/// arms the first [`vec_poison::WALL`] spare bytes past the current length
/// at every public method's exit; [`vec_poison::assert`] checks them at the
/// next entry, before any mutation can legitimately overwrite the slack.
/// Both sides key the span off the *current* length, so the pair stays
/// consistent whatever growth or compaction happened between the re-arms.
/// Shared with the mt core (its `output` runs the same protocol).
#[cfg(debug_assertions)]
pub(crate) mod vec_poison {
    use alloc::vec::Vec;
    use core::mem::MaybeUninit;

    use crate::encoding::poison;

    /// Wall width past the logical length: wide enough that any scan
    /// family's overread (read4/read8/hash windows) crosses it, cheap
    /// enough to re-arm per streaming call in debug runs.
    const WALL: usize = 4 * 1024;

    /// Arm the wall over `v`'s spare capacity.
    pub(crate) fn fill<T: Copy>(v: &mut Vec<T>) {
        let n = span_len(v);
        if n == 0 {
            return;
        }
        // The pattern element: PATTERN in every byte of `T`'s layout, built
        // once and copied bitwise into the span by `fill`.
        // SAFETY: the pattern element is never read as a `T`; every byte of
        // its layout is initialized here.
        let mut pat = MaybeUninit::<T>::uninit();
        // SAFETY: the pattern element is never read as a `T`; every byte of
        // its layout is initialized here.
        unsafe {
            pat.as_mut_ptr()
                .cast::<u8>()
                .write_bytes(poison::PATTERN, size_of::<T>());
        }
        // The span lies inside the Vec's spare capacity; the pattern
        // initializes exactly those slots, which the Vec never reads below
        // its own length.
        v.spare_capacity_mut()[..n].fill(pat);
    }

    /// Assert the wall armed by [`fill`] is unchanged. `ctx` names the
    /// checkpoint so the panic localizes the offending path.
    pub(crate) fn assert<T>(v: &Vec<T>, ctx: &str) {
        let (n, len) = (span_len(v), v.len());
        if n == 0 {
            return;
        }
        let size = size_of::<T>();
        // SAFETY: every asserted byte was written by the [`fill`] at the
        // previous exit (the protocol keeps the span unmutated between the
        // re-arm and this checkpoint), so reading them back is initialized
        // memory.
        let bytes =
            unsafe { core::slice::from_raw_parts(v.as_ptr().add(len).cast::<u8>(), n * size) };
        poison::assert_intact(bytes, ctx);
    }

    /// Element count of the walled span at `v`'s current length (the byte
    /// span stays at or below [`WALL`]; a zero-sized `T` walls nothing).
    fn span_len<T>(v: &Vec<T>) -> usize {
        let size = size_of::<T>().max(1);
        (v.capacity() - v.len()).min(WALL / size)
    }
}

/// Checksum backend that can be switched off at runtime: the streaming API
/// exposes the checksum as an option, so unlike the one-shot paths (which fix
/// it per feature set) the no-op arm must exist even with `hash` enabled.
pub(crate) enum StreamChecksum {
    On(FrameHasher),
    Off,
}

impl BlockChecksum for StreamChecksum {
    #[inline]
    fn scan_block(&mut self, data: &[u8]) -> (bool, usize) {
        match self {
            Self::On(h) => h.scan_block(data),
            Self::Off => (util::is_uniform(data), 0),
        }
    }

    #[inline]
    fn hash_tail(&mut self, bytes: &[u8]) {
        if let Self::On(h) = self {
            h.hash_tail(bytes);
        }
    }

    #[inline]
    fn raw_out(&mut self, out: &mut Vec<u8>, bytes: &[u8], from: usize) {
        match self {
            Self::On(h) => h.raw_out(out, bytes, from),
            Self::Off => out.extend_from_slice(bytes),
        }
    }

    #[inline]
    fn finish32(&mut self) -> u32 {
        match self {
            Self::On(h) => h.finish32(),
            Self::Off => 0,
        }
    }
}

/// Where the block stream's tail sits, for [`FrameEncoderCoreSt::finish`]'s
/// closing shape: the newest block's last wire header stays patchable to the
/// last-block form until its bytes leave `output`, while a pledge closed
/// at `write` time already marked the final block last.
#[derive(Clone, Copy, Default)]
enum BlockTail {
    /// No block emitted yet.
    #[default]
    None,
    /// The newest block's final wire header (the splitter's last fragment
    /// when one input block became several wire blocks) sits at this
    /// `output` offset, still patchable in place to the last-block form.
    Open(usize),
    /// The final block already carries the last-block flag (a pledged
    /// grid-close at `write` time); `finish` appends the checksum only.
    Closed,
}

/// Pledged btlazy frame body-probe staging state: the head gate checks
/// the sparse wide branch at [`BT_DOMAIN_DENSE_SPAN`], then the body gate
/// holds the frame until the probe span is buffered.
#[derive(Clone, Copy)]
struct BodyGate {
    head_checked: bool,
    limit: usize,
}

// Five independent per-frame flags, each with its own write path; folding
// them into enums would obscure those paths for no checked invariant.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct FrameEncoderCoreSt {
    state: CompressState<MatchGeneratorDriver>,
    hasher: StreamChecksum,
    level: Level,
    checksum: bool,
    /// Block size in effect: the 128 KiB format maximum, capped by the
    /// declared window (a forced or downsized window below it shrinks
    /// blocks; RFC 8878 Block_Maximum_Size).
    block_size: usize,
    header: Vec<u8>,
    /// The pledged content size, verbatim from the options: enforced
    /// against [`FrameEncoderCoreSt::pos`] at [`FrameEncoderCoreSt::write`]
    /// (the first overrun) and [`FrameEncoderCoreSt::finish`] (any
    /// mismatch).
    pledged: Option<u64>,
    /// Total input bytes fed.
    pos: u64,
    /// Tail state of the emitted block stream (see [`BlockTail`]).
    tail: BlockTail,
    /// Input bytes of the block currently being assembled; always shorter
    /// than the block size outside [`FrameEncoderCoreSt::write`]. The
    /// [`Self::staged_start`] cursor holds the prefix already consumed by
    /// emitted blocks (compacted once per staging round, not per block —
    /// draining a multi-block staging window block-by-block would memmove
    /// the whole remaining span per block, ~2x the input volume at the
    /// screen's 4 MiB gate).
    staged: Vec<u8>,
    /// Consumed prefix of [`Self::staged`]: `staged[staged_start..]` is the
    /// un-emitted input.
    staged_start: usize,
    /// Whether blocks feed straight into the matcher window's tail instead
    /// of through `staged`: rows without a pre-split detector, once no head
    /// gate is pending (see [`FrameEncoderCoreSt::feed_blocks`]).
    window_feed: bool,
    /// Bytes fed into the open window tail. Zero between blocks.
    feed: usize,
    /// Whether the frame's reach probe (see [`reach_probe`]) is still
    /// pending: the first [`reach_probe::PROBE_SPAN`] bytes stage as one
    /// contiguous unit before the first block is matched.
    probe_pending: bool,
    /// Whether the fast rows' pre-header far-class screen (see
    /// [`far_screen`]) is still pending: like the probe, the first
    /// [`far_screen::SCREEN_SPAN`] bytes stage as one unit, and the
    /// screen's verdict re-derives the frame's arming (and header) before
    /// the first block emits.
    screen_pending: bool,
    /// Whether the balanced row's open-stream gate (see [`reach_probe`])
    /// is still pending: a hint-less stream holds its staged blocks until
    /// [`reach_probe::PROBE_MIN_FRAME`] bytes have streamed — the mt
    /// core's own holding rule — then resolves the row's head verdicts
    /// over the staged head and drains. A flush or finish below the gate
    /// cancels it back to the stock parse.
    open_probe_pending: bool,
    /// A pledged btlazy frame's body-probe staging gate (see [`BodyGate`]):
    /// holds the frame's staged prefix until the head class and the body
    /// span are known, then resolves the domain through
    /// [`MatchGeneratorDriver::adopt_body_domain`].
    body_gate: Option<BodyGate>,
    /// Encoded bytes not yet consumed by the enclosing encoder, starting
    /// with the frame header before the first block. `out_read` is the
    /// consumed prefix: serving reads advances the cursor instead of
    /// draining, which would shift every remaining byte left per call.
    output: Vec<u8>,
    out_read: usize,
    blocks: u64,
    finished: bool,
}

// Pooled single-threaded cores, one deep per thread (std only). A fresh
// encoder otherwise allocates and first-touch-faults the matcher's whole
// table set per stream — ~50 MiB at the best tier (DUBT heads + ring,
// owned window, LDM state), measured at ~16K page faults against a
// ~40 ms bulk encode of the same bytes on the bench machine; the mt
// streaming core pools the same class of buffers for the same reason
// (see the accumulate-buffer pool). Dictionary cores pool too: their
// re-seeding runs through the state's single-entry seed image cache
// (`dictionary::seed_with_cache`), so a same-key re-arm (dictionary,
// level, LDM mode and the shape's seeding projection) is an exact
// restore and any other key a full re-seed that retires the residue
// itself (the same machinery `FrameCompressor`'s reuse runs under).
#[cfg(feature = "std")]
std::thread_local! {
    static ST_CORE_POOL: core::cell::RefCell<Option<alloc::boxed::Box<FrameEncoderCoreSt>>> =
        const { core::cell::RefCell::new(None) };
}

#[cfg(feature = "std")]
fn take_pooled_st_core() -> Option<alloc::boxed::Box<FrameEncoderCoreSt>> {
    ST_CORE_POOL.with(|p| p.borrow_mut().take())
}

#[cfg(feature = "std")]
fn return_pooled_st_core(core: alloc::boxed::Box<FrameEncoderCoreSt>) {
    ST_CORE_POOL.with(|p| *p.borrow_mut() = Some(core));
}

/// The single-threaded core behind an owning handle that returns it to
/// [`ST_CORE_POOL`] on drop (std), so every stream end — finish, error,
/// abandonment — recycles the tables. `Deref` keeps the call sites
/// oblivious; the `Option` exists only so `Drop` can take the box.
pub(crate) struct StCore(Option<alloc::boxed::Box<FrameEncoderCoreSt>>);

impl StCore {
    fn new(core: FrameEncoderCoreSt) -> Self {
        Self(Some(alloc::boxed::Box::new(core)))
    }
}

impl core::ops::Deref for StCore {
    type Target = FrameEncoderCoreSt;

    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("live core")
    }
}

impl core::ops::DerefMut for StCore {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.as_mut().expect("live core")
    }
}

impl Drop for StCore {
    fn drop(&mut self) {
        #[cfg(feature = "std")]
        if let Some(core) = self.0.take() {
            return_pooled_st_core(core);
        }
    }
}

impl FrameEncoderCoreSt {
    pub(crate) fn new(options: &EncoderOptions) -> Self {
        Self::new_with_dictionary(options, None)
    }

    /// The dictionary variant seeds the state from an already-parsed
    /// dictionary.
    pub(crate) fn new_with_dictionary(
        options: &EncoderOptions,
        dict: Option<&alloc::sync::Arc<crate::encoding::dictionary::EncDictionary>>,
    ) -> Self {
        #[cfg(feature = "std")]
        if let Some(mut core) = take_pooled_st_core() {
            core.reinit(options, dict);
            return *core;
        }
        // Owned-window driver like FrameCompressor::new: the streaming core
        // feeds blocks through block_tail/commit_block, so unlike the slice
        // path (new_direct, borrowed window) the matcher must own its window.
        let mut core = Self {
            state: CompressState {
                dict_entropy: DictEntropy::default(),
                matcher: MatchGeneratorDriver::new(MAX_BLOCK_SIZE as usize),
                last_huff_table: None,
                fse_tables: FseTables::new(),
                scratch: BlockScratch::default(),
                split: pre_split::FrameSavings::new(),
                #[cfg(feature = "std")]
                seed_cache: None,
            },
            hasher: StreamChecksum::Off,
            level: options.level,
            checksum: false,
            block_size: 0,
            header: Vec::new(),
            pledged: None,
            pos: 0,
            tail: BlockTail::None,
            staged: Vec::with_capacity(MAX_BLOCK_SIZE as usize),
            staged_start: 0,
            window_feed: false,
            feed: 0,
            probe_pending: false,
            screen_pending: false,
            open_probe_pending: false,
            body_gate: None,
            output: Vec::with_capacity(MAX_BLOCK_SIZE as usize + 64),
            out_read: 0,
            blocks: 0,
            finished: false,
        };
        core.configure(options, dict);
        core
    }

    /// Reset a pooled core for a fresh frame: recycle the entropy tables
    /// exactly like the bulk slice pool (`reset_slice_state`), then
    /// reconfigure. The matcher's `reset` retires every table-residue
    /// carryover the pool could observe (newest-wins slots plus
    /// byte-verify arbitration, the DUBT deferred clear), the same
    /// contract the bulk pools run under.
    #[cfg(feature = "std")]
    fn reinit(
        &mut self,
        options: &EncoderOptions,
        dict: Option<&alloc::sync::Arc<crate::encoding::dictionary::EncDictionary>>,
    ) {
        self.state.dict_entropy = DictEntropy::default();
        if let Some(crate::encoding::frame_compressor::PrevEntropy::Owned(table)) =
            self.state.last_huff_table.take()
        {
            table.recycle_aligned(&mut self.state.scratch.huff);
        }
        // Retired tables return their transition buffers to the block
        // scratch (three statements for the same reason as
        // `reset_slice_state`: materializing an array would memcpy even
        // the empty slots).
        let fse = &mut self.state.scratch.fse;
        if let Some(crate::encoding::frame_compressor::PrevEntropy::Owned(table)) =
            self.state.fse_tables.ll_previous.take()
        {
            table.recycle(fse);
        }
        if let Some(crate::encoding::frame_compressor::PrevEntropy::Owned(table)) =
            self.state.fse_tables.ml_previous.take()
        {
            table.recycle(fse);
        }
        if let Some(crate::encoding::frame_compressor::PrevEntropy::Owned(table)) =
            self.state.fse_tables.of_previous.take()
        {
            table.recycle(fse);
        }
        self.configure(options, dict);
    }

    /// Resolve the frame's domain class from the owned source before the
    /// first block (see [`MatchGeneratorDriver::adopt_body_domain`]). The
    /// owned source replaces the pledged staging gate.
    pub(crate) fn adopt_body_domain(&mut self, src: &[u8]) {
        if self.body_gate.take().is_some() && self.state.matcher.pre_split_effort() == u8::MAX {
            self.window_feed = true;
        }
        self.state.matcher.adopt_body_domain(src, self.level);
    }

    /// Derive the frame-level state from the options, shared by fresh
    /// construction and pooled reinits: matcher strategy, header shape,
    /// checksum arm and the block grid. Beyond the matcher's strategy
    /// tables (`apply_level`) and the header bytes, nothing allocates.
    fn configure(
        &mut self,
        options: &EncoderOptions,
        dict: Option<&alloc::sync::Arc<crate::encoding::dictionary::EncDictionary>>,
    ) {
        // The arming context survives resets by contract (the pooled
        // matcher carries it across frames; `set_ldm_arming`'s doc), so
        // each frame re-declares the stock context before its reset — a
        // FrameScreened residue from a previous frame would arm this
        // one's header without a screen (the mid-band fast rows) and a
        // ProbeKeep residue would ride the wrong strip policy.
        self.state.matcher.set_ldm_arming(LdmArming::Frame);
        // The reach verdict survives resets by the same contract, and an
        // open stream never probes (the probe's size gate needs a declared
        // length), so a Shrink verdict left by an earlier pledged frame on
        // this pooled core would collapse the whole frame onto the 4 KiB
        // reach — the R87 dump gate caught text.stream.l9 at 4,662,041 B
        // against the stable 87,238 B (see pitfalls/encoding).
        self.state
            .matcher
            .set_reach_choice(reach_probe::ReachChoice::Keep);
        // `InputShape::len` is a non-binding size hint: it sizes the row
        // when no pledge exists (libzstd's `srcSizeHint`). The pledge
        // stays the only hard contract — header promise, finish check,
        // single-segment form are all pledged-keyed below.
        let len = options.pledged_size.or(options.input_shape.len);
        // The LDM switch's window interplay (see `EncoderOptions::
        // long_distance_matching`): an explicit enable with no forced
        // window raises it to 27 before the length clamp, as libzstd's
        // ZSTD_LDM_DEFAULT_WINDOW_LOG.
        let window_log = options.ldm_window_log();
        let ldm_mode = options.long_distance_matching;
        let dict_id = if let Some(dict) = dict {
            let mut shape = crate::InputShape { len, window_log };
            // libzstd clamps the window by src + dict — only for a known
            // content size; an open-ended stream keeps
            // CONTENTSIZE_UNKNOWN, so `ZSTD_adjustCParams_internal` skips
            // its window clamp and the frame keeps the row's full window
            // (the mt core folds the same way). Folding `unwrap_or(0)`
            // here clamped such streams to a dict-sized window. The hint
            // is caller data, so the fold saturates (u64::MAX stays
            // u64::MAX — the unknown/huge shape, like the no-dict hint).
            shape.len = len.map(|len| len.saturating_add(dict.content.len() as u64));
            #[cfg(feature = "std")]
            crate::encoding::dictionary::seed_with_cache(
                &mut self.state,
                dict,
                options.level,
                shape,
                ldm_mode,
            );
            #[cfg(not(feature = "std"))]
            crate::encoding::dictionary::reset_with_dictionary_mode(
                &mut self.state,
                dict,
                options.level,
                shape,
                ldm_mode,
            );
            // libzstd's dictIDFlag: the dictionary stays fully in effect,
            // only the header field is suppressed.
            options.include_dictid.then(|| dict.header_id()).flatten()
        } else {
            let shape = crate::InputShape { len, window_log };
            self.state.matcher.set_ldm_mode(ldm_mode);
            self.state.matcher.set_input_shape(shape);
            self.state.matcher.reset(options.level);
            self.state.dict_entropy.cost_mode =
                SeqCostMode::for_plain_level(options.level, shape.len);
            self.state.dict_entropy.lit_streams = LitStreams::for_frame(shape.len);
            None
        };
        let checksum = options.checksum && cfg!(feature = "hash");
        // Dictionary frames keep the stock reach (see reach_probe), so only
        // a plain frame stages the probe's head. The fast rows' mid-size
        // far-class screen stages the same way (see far_screen): the two
        // are mutually exclusive by row. A pledged mid-band frame and an
        // unpledged one (no length to band-check — the screen's verdict is
        // the evidence) both stage here; a stream ending or flushing below
        // the screen's span cancels it back to stock in write/finish.
        let probe_pending = dict.is_none()
            && reach_probe::eligible(options.level, crate::InputShape { len, window_log });
        let screen_pending = dict.is_none()
            && fast_row_screen_pending(options.level, crate::InputShape { len, window_log });
        // The open hint-less stream's own gate: no declared length exists
        // to clear the probe's size bar, so the frame holds its staged
        // blocks until [`reach_probe::PROBE_MIN_FRAME`] bytes have streamed
        // (the mt core's own rule) and the row's head verdicts resolve over
        // the staged head then, a stream ending or flushing below the gate
        // keeping the stock bytes. A hinted stream of the bar or above
        // arms through `eligible` above instead, and a smaller hint never
        // arms at all.
        let open_probe_pending = dict.is_none()
            && len.is_none()
            && MatchGeneratorDriver::reach_probe_eligible(options.level, crate::InputShape {
                len,
                window_log,
            });
        // libzstd's frame-header shape: a pledged size the window already
        // covers drops the window descriptor for the single-segment form
        // (ZSTD_writeFrameHeader's `contentSizeFlag && windowSize >=
        // pledgedSrcSize`), with no dictionary carve-out. The dictionary
        // widens the window through the shape fold, so a pledged dict
        // stream qualifies the same way a plain one does.
        let window = self.state.matcher.window_size();
        let single_segment = options.pledged_size.is_some_and(|n| n <= window);
        let header = FrameHeader {
            frame_content_size: options.pledged_size,
            single_segment,
            content_checksum: checksum,
            dictionary_id: dict_id,
            window_size: Some(window),
        };
        self.header.clear();
        header.serialize(&mut self.header);
        self.block_size = self.state.matcher.block_size();
        self.state.split = pre_split::FrameSavings::new();
        self.hasher = if checksum {
            StreamChecksum::On(FrameHasher::new())
        } else {
            StreamChecksum::Off
        };
        self.level = options.level;
        self.checksum = checksum;
        self.pledged = options.pledged_size;
        self.pos = 0;
        self.tail = BlockTail::None;
        self.staged.clear();
        self.staged_start = 0;
        // A pledged Best-tier frame stages a contiguous prefix for the
        // body probe; the head gate resolves whether the sparse wide branch
        // needs it before holding the larger span.
        let body_gate = (dict.is_none()
            && matches!(options.level.as_i32(), 13..=15)
            && options
                .pledged_size
                .is_some_and(|n| n >= far_screen::BODY_PROBE_MIN_FRAME as u64))
        .then_some(BodyGate {
            head_checked: false,
            limit: BT_DOMAIN_DENSE_SPAN,
        });
        // A row without a pre-split detector feeds the window tail directly;
        // a pending head gate defers that until it resolves.
        self.window_feed = body_gate.is_none()
            && !probe_pending
            && !screen_pending
            && !open_probe_pending
            && self.state.matcher.pre_split_effort() == u8::MAX;
        self.feed = 0;
        self.probe_pending = probe_pending;
        self.screen_pending = screen_pending;
        self.open_probe_pending = open_probe_pending;
        self.body_gate = body_gate;
        // A pending gate stages its whole span through `staged` before the
        // first block emits; reserving the span up front keeps the
        // amortized growth's realloc copies (about the span itself per
        // screened frame) off the staging path — the copy volume then
        // equals the stock per-block staging exactly. Pooled cores keep
        // the reservation across frames.
        if screen_pending {
            self.staged.reserve(far_screen::SCREEN_SPAN);
        } else if probe_pending {
            self.staged.reserve(reach_probe::PROBE_SPAN);
        } else if open_probe_pending {
            self.staged.reserve(reach_probe::PROBE_MIN_FRAME as usize);
        }
        self.output.clear();
        self.out_read = 0;
        self.blocks = 0;
        self.finished = false;
        #[cfg(debug_assertions)]
        {
            // Re-arm the staging/output walls: `clear`/`reserve` above moved
            // both lengths and capacities (a pooled core arrives with a
            // previous frame's poison at stale offsets).
            vec_poison::fill(&mut self.staged);
            vec_poison::fill(&mut self.output);
        }
    }

    /// Stage the contiguous prefix the body probe reads for a pledged
    /// btlazy frame: the head gate checks the sparse wide branch at
    /// [`BT_DOMAIN_DENSE_SPAN`], then the body gate holds the frame until
    /// the probe span is buffered and resolves the domain. Once resolved
    /// the staged prefix hands over to the window feed.
    #[allow(clippy::if_not_else)]
    fn stage_body_gate(&mut self, data: &mut &[u8]) {
        loop {
            let Some(gate) = self.body_gate else { return };
            let pending = self.staged.len() - self.staged_start;
            let space = gate.limit - pending;
            if space > 0 {
                let n = space.min(data.len());
                self.staged.extend_from_slice(&data[..n]);
                *data = &data[n..];
                if self.staged.len() - self.staged_start < gate.limit {
                    return;
                }
            }
            if !gate.head_checked {
                let head = &self.staged[self.staged_start..self.staged_start + gate.limit];
                if self.state.matcher.needs_body_domain(head, self.level) {
                    let limit = self
                        .pledged
                        .expect("pledged body gate")
                        .min(far_screen::BODY_PROBE_SPAN as u64)
                        as usize;
                    self.staged.reserve(limit - pending);
                    self.body_gate = Some(BodyGate {
                        head_checked: true,
                        limit,
                    });
                    if data.is_empty() {
                        return;
                    }
                    continue;
                }
            } else {
                self.state
                    .matcher
                    .adopt_body_domain(&self.staged[self.staged_start..], self.level);
            }
            self.body_gate = None;
            if self.state.matcher.pre_split_effort() == u8::MAX {
                self.window_feed = true;
                self.hand_over_staged_head(!data.is_empty());
                self.compact_staged();
            }
            return;
        }
    }

    /// Stage input for the frame. Fails with
    /// [`Error::PledgedSizeMismatch`] at the first write whose bytes push
    /// the fed total past the pledge (libzstd's srcSize_wrong at the first
    /// overrun), before anything is staged — the error surfaces from the
    /// offending write itself, not only at finish.
    pub(crate) fn write(&mut self, data: &[u8]) -> Result<()> {
        debug_assert!(!self.finished);
        #[cfg(debug_assertions)]
        {
            vec_poison::assert(&self.staged, "st core staged (write entry)");
            vec_poison::assert(&self.output, "st core output (write entry)");
        }
        if let Some(pledged) = self.pledged
            && self.pos + data.len() as u64 > pledged
        {
            return Err(Error::PledgedSizeMismatch {
                pledged,
                actual: self.pos + data.len() as u64,
            });
        }
        self.pos += data.len() as u64;
        let mut data = data;
        if self.body_gate.is_some() {
            self.stage_body_gate(&mut data);
        }
        while !data.is_empty() {
            if self.window_feed {
                self.hand_over_staged_head(!data.is_empty());
                self.feed_blocks(data);
                break;
            }
            // While a staging gate is pending (see reach_probe,
            // far_screen), the frame's bytes hold as one contiguous unit
            // past the block grid before any block is matched: the
            // probe's head span, the screen's span, or the open stream's
            // own gate at PROBE_MIN_FRAME streamed bytes.
            let limit = if self.probe_pending {
                reach_probe::PROBE_SPAN
            } else if self.open_probe_pending {
                reach_probe::PROBE_MIN_FRAME as usize
            } else if self.screen_pending {
                far_screen::SCREEN_SPAN
            } else {
                self.block_size
            };
            let space = limit - (self.staged.len() - self.staged_start);
            let n = space.min(data.len());
            self.staged.extend_from_slice(&data[..n]);
            data = &data[n..];
            if self.staged.len() - self.staged_start == limit {
                if self.probe_pending || self.open_probe_pending {
                    self.resolve_head_verdicts(self.open_probe_pending);
                    self.probe_pending = false;
                    self.open_probe_pending = false;
                }
                if self.screen_pending {
                    self.resolve_far_screen();
                }
                // When this staging round consumed the write's last bytes
                // and the pledge is met, the closing pass below owns the
                // emission: draining here first would emit the final block
                // non-last, and once a consumer drains eagerly (a write
                // per call, like the CLI) `finish` has no patchable
                // header left — the 3-byte empty closing block returns.
                if !(data.is_empty() && self.pledged == Some(self.pos)) {
                    self.drain_full_blocks();
                    self.compact_staged();
                }
                // The head is resolved: a row without a pre-split detector
                // feeds the window tail directly from here on, carrying the
                // drained head's partial block over (see `feed_blocks`).
                self.window_feed =
                    self.window_feed || self.state.matcher.pre_split_effort() == u8::MAX;
            }
            // The pledge is met and every fed byte is staged: the staging
            // loop's emissions cannot know a block is final while `data`
            // may still hold more of this write, so the final full block
            // (if any) closes here — 3 bytes shorter than the empty
            // closing block, and identical to the one-shot slice path
            // whatever the consumer drained. A staged tail below one
            // block stays for `finish`.
            if self.pledged == Some(self.pos) {
                while self.staged.len() - self.staged_start >= self.block_size {
                    // Final only when the decided block consumes everything
                    // staged (a split leaves the cut's remainder open).
                    let last = self.next_block_len() >= self.staged.len() - self.staged_start;
                    self.encode_block(last);
                    if last {
                        self.tail = BlockTail::Closed;
                        break;
                    }
                }
                self.compact_staged();
            }
        }
        #[cfg(debug_assertions)]
        {
            vec_poison::fill(&mut self.staged);
            vec_poison::fill(&mut self.output);
        }
        Ok(())
    }

    /// Un-emitted staged input (`staged[staged_start..]`).
    fn staged_pending(&self) -> &[u8] {
        &self.staged[self.staged_start..]
    }

    /// Drop the consumed staging prefix in one memmove of the remainder.
    /// Called once per staging round (write, flush, finish), never per
    /// block.
    fn compact_staged(&mut self) {
        if self.staged_start > 0 {
            self.staged.drain(..self.staged_start);
            self.staged_start = 0;
        }
    }

    /// The balanced row's staging gate fired (the frame's head sits
    /// staged whole at `staged`'s start): resolve the row's two head
    /// verdicts over it exactly as the bulk slice path does. The frame's
    /// first [`reach_probe::PROBE_SPAN`] bytes are the head both verdicts
    /// read — the declared-length gate stages exactly that span, and the
    /// open gate holds the streamed minimum whose first span it is.
    /// `streamed` marks the open gate, whose size bar is the streamed
    /// span itself rather than a declaration: the storage verdict's bar
    /// clears with it, and the probe runs the caller-size-gated entry
    /// because the frame's shape carries no length.
    fn resolve_head_verdicts(&mut self, streamed: bool) {
        debug_assert!(self.staged.len() - self.staged_start >= reach_probe::PROBE_SPAN);
        let head = &self.staged[self.staged_start..self.staged_start + reach_probe::PROBE_SPAN];
        // The probe's staging gate doubles as the storage verdict's
        // window: a wide level-9 head behind the probe's size bar takes
        // the row twin and skips the reach probe (a chain-row experiment)
        // outright.
        let span = head.len().min(BALANCED_STORE_HEAD_SPAN);
        let size_bar =
            streamed || matches!(self.pledged, Some(n) if n >= reach_probe::PROBE_MIN_FRAME);
        let bal_row = self.level.as_i32() == 9
            && size_bar
            && balanced_store(&head[..span]) != BalancedStore::Chain;
        if bal_row {
            // A substituted frame keeps the stock reach, and it must
            // re-declare it: the pooled core carries `reach_choice`
            // across frames (the probe's own contract), so skipping the
            // probe would hand the next chain frame whatever verdict an
            // earlier frame left (a json Shrink collapses a later skewed
            // frame's domain). The row twin ignores the choice in its own
            // apply, so the order is free.
            self.state
                .matcher
                .set_reach_choice(reach_probe::ReachChoice::Keep);
            self.state
                .matcher
                .consider_balanced_store(&head[..span], self.level);
        } else if streamed {
            self.state
                .matcher
                .consider_reach_probe_staged(head, self.level);
        } else {
            self.state.matcher.consider_reach_probe(head, self.level);
        }
    }

    /// The staged head sample has reached [`far_screen::SCREEN_SPAN`]:
    /// run the pre-header far-class screen and, when it accepts, re-derive
    /// the frame on the screened arming — the matcher re-resets (nothing
    /// has parsed: the first block emits only after this returns) and the
    /// header re-serializes with the widened window, exactly as
    /// `configure` would have (the header is flushed per first block, so
    /// no encoded byte has left). The sample equals the bulk path's head
    /// sample, so both entries reach the same verdict (determinism).
    fn resolve_far_screen(&mut self) {
        self.screen_pending = false;
        let arming = far_screen::frame_arming(self.staged_pending());
        if arming == LdmArming::Frame {
            return;
        }
        self.state.matcher.set_ldm_arming(arming);
        self.state.matcher.reset(self.level);
        let window = self.state.matcher.window_size();
        let single_segment = self.pledged.is_some_and(|n| n <= window);
        let header = FrameHeader {
            frame_content_size: self.pledged,
            single_segment,
            content_checksum: self.checksum,
            dictionary_id: None,
            window_size: Some(window),
        };
        self.header.clear();
        header.serialize(&mut self.header);
        self.block_size = self.state.matcher.block_size();
    }

    /// Encode every full staged block. Outside the probe's staging window
    /// this is the plain per-block encode; after it, the staged head drains
    /// in block-sized pieces.
    fn drain_full_blocks(&mut self) {
        while self.staged.len() - self.staged_start >= self.block_size {
            self.encode_block(false);
        }
    }

    /// Close the frame: the staged bytes (or an empty block) become the last
    /// block and the checksum, if enabled, is appended. A stream pledged a
    /// content size it did not meet fails here, before the closing block is
    /// emitted — the frame is never completed over wrong content. Earlier
    /// frame bytes may already sit in the enclosing writer: writes drain
    /// eagerly, so the mismatch surfaces as a truncated, unclosed frame
    /// there (the over-run direction is caught earlier, at the offending
    /// [`FrameEncoderCoreSt::write`]).
    pub(crate) fn finish(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        #[cfg(debug_assertions)]
        {
            vec_poison::assert(&self.staged, "st core staged (finish entry)");
            vec_poison::assert(&self.output, "st core output (finish entry)");
        }
        if let Some(pledged) = self.pledged
            && pledged != self.pos
        {
            return Err(Error::PledgedSizeMismatch {
                pledged,
                actual: self.pos,
            });
        }
        // A frame needs at least one block: empty input, and an input that
        // is an exact multiple of the block size, encode one empty raw last
        // block. When the last real block's final wire header (the tail's
        // offset — the splitter's last fragment when the block split) is
        // still pending in the output buffer — not yet handed to the
        // consumer (`off >= out_read`, so a partially drained output whose
        // undelivered tail starts past the header keeps the empty-block
        // form too) — set its last-block flag instead (libzstd's one-shot
        // shape, 3 bytes shorter); an eagerly drained consumer that already
        // took those bytes keeps the empty-block form.
        //
        // A still-pending staging gate means the frame never staged its
        // head (a short input or an early finish): the stock frame stays,
        // in the eagerly drained closing form too — the staging window
        // deferred this frame's emissions to finish, but the one-shot Vec
        // output an unpledged stream must match carries the empty closing
        // block on the exact grid multiple, so the in-place patch is not
        // taken (below the gate the stream is byte-identical to stock).
        let staged_head = self.probe_pending
            || self.open_probe_pending
            || self.screen_pending
            || self.body_gate.is_some();
        self.probe_pending = false;
        self.open_probe_pending = false;
        self.screen_pending = false;
        self.body_gate = None;
        self.drain_full_blocks();
        self.compact_staged();
        // A window-fed frame's un-emitted bytes sit in the open tail.
        let pending = if self.window_feed {
            self.feed
        } else {
            self.staged.len() - self.staged_start
        };
        match self.tail {
            // The pledged grid's final block already carries the last
            // flag.
            BlockTail::Closed => {},
            BlockTail::Open(off)
                if !staged_head
                    && pending == 0
                    && self.blocks > 0
                    && off < self.output.len()
                    && off >= self.out_read =>
            {
                self.output[off] |= 1;
            },
            BlockTail::None | BlockTail::Open(_) => {
                if self.window_feed {
                    let n = self.feed;
                    self.feed = 0;
                    self.close_tail_block(n, true);
                } else {
                    self.encode_block(true);
                }
            },
        }
        // The frame is closed: no open tail may outlive it.
        debug_assert_eq!(self.feed, 0);
        if self.checksum {
            let checksum = self.hasher.finish32();
            self.output.extend_from_slice(&checksum.to_le_bytes());
        }
        self.finished = true;
        #[cfg(debug_assertions)]
        {
            vec_poison::fill(&mut self.staged);
            vec_poison::fill(&mut self.output);
        }
        Ok(())
    }

    /// Emit the staged bytes early as a non-last block. A no-op when nothing
    /// is staged.
    pub(crate) fn flush_block(&mut self) {
        debug_assert!(!self.finished);
        #[cfg(debug_assertions)]
        {
            vec_poison::assert(&self.staged, "st core staged (flush entry)");
            vec_poison::assert(&self.output, "st core output (flush entry)");
        }
        // A flush inside a staging window cancels it (the stock
        // reach/frame stays) and emits the staged head block by block.
        self.probe_pending = false;
        self.open_probe_pending = false;
        self.screen_pending = false;
        if self.body_gate.take().is_some() && self.state.matcher.pre_split_effort() == u8::MAX {
            self.window_feed = true;
        }
        while self.staged_start < self.staged.len() {
            self.encode_block(false);
        }
        self.compact_staged();
        if self.feed > 0 {
            // A window-fed block's un-emitted bytes flush as a short
            // non-last block, like the staging path's partial tail.
            let n = self.feed;
            self.feed = 0;
            self.close_tail_block(n, false);
        }
        #[cfg(debug_assertions)]
        {
            vec_poison::fill(&mut self.staged);
            vec_poison::fill(&mut self.output);
        }
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.finished
    }

    /// Encoded bytes not yet consumed by the enclosing encoder.
    pub(crate) fn pending_output(&self) -> usize {
        self.output.len() - self.out_read
    }

    /// Hand the encoded bytes to `w`, keeping the output buffer's
    /// allocation. A failed write keeps the undelivered tail for the
    /// caller's retry (see [`write_pending_output`]).
    pub(crate) fn write_output_to(
        &mut self,
        w: &mut impl crate::io::Write,
    ) -> Result<(), crate::io::Error> {
        #[cfg(debug_assertions)]
        vec_poison::assert(&self.output, "st core output (drain entry)");
        let res = write_pending_output(&self.output, &mut self.out_read, w);
        if res.is_ok() {
            self.output.clear();
            self.out_read = 0;
        }
        #[cfg(debug_assertions)]
        vec_poison::fill(&mut self.output);
        res
    }

    /// Serve encoded bytes without deallocating the output buffer.
    pub(crate) fn split_output(&mut self, buf: &mut [u8]) -> usize {
        #[cfg(debug_assertions)]
        vec_poison::assert(&self.output, "st core output (split entry)");
        let pending = &self.output[self.out_read..];
        let n = buf.len().min(pending.len());
        buf[..n].copy_from_slice(&pending[..n]);
        self.out_read += n;
        if self.out_read == self.output.len() {
            self.output.clear();
            self.out_read = 0;
        }
        #[cfg(debug_assertions)]
        vec_poison::fill(&mut self.output);
        n
    }

    /// The next block's input size: the pre-split detector over the staged
    /// bytes when it can run (see `pre_split`), the whole staged tail
    /// otherwise. Sub-block-size staging and the raw-block level keep the
    /// fixed grid, so only proven full windows ever cut.
    fn next_block_len(&mut self) -> usize {
        let pending = self.staged_pending().len();
        if self.level == Level::Uncompressed || pending < self.block_size {
            return pending.min(self.block_size);
        }
        let level = self.state.matcher.pre_split_level();
        let window = &self.staged[self.staged_start..self.staged_start + self.block_size];
        self.state.split.block_size(window, level)
    }

    fn encode_block(&mut self, last: bool) {
        // At most one block's worth: outside the probe's staging window the
        // staged bytes are always shorter than the block size.
        let n = self
            .next_block_len()
            .min(self.staged.len() - self.staged_start);
        debug_assert!(n <= MAX_BLOCK_SIZE as usize);
        let tail = self.state.matcher.block_tail();
        tail[..n].copy_from_slice(&self.staged[self.staged_start..self.staged_start + n]);
        self.state.matcher.commit_block(n);
        self.staged_start += n;
        self.emit_block(n, last);
    }

    /// Feed `data` straight into the matcher window's block tail, closing
    /// blocks as they fill: the staging copy and the staging buffer's
    /// growth and compaction leave the per-block path.
    ///
    /// The two closers agree by construction: both take their block length
    /// from `next_block_len` over `block_size`-wide windows and both commit
    /// through `commit_block`, so the emitted block is identical and only
    /// the closing flag differs (the block that consumes the frame's last
    /// input bytes carries it). `feed` counts the open tail's bytes and
    /// `staged`/`staged_start` count the staging path's: a frame uses one
    /// of the two exclusively, never both.
    fn feed_blocks(&mut self, data: &[u8]) {
        debug_assert!(self.feed <= self.block_size);
        let mut data = data;
        while !data.is_empty() {
            if self.feed == 0 {
                let _ = self.state.matcher.block_tail();
            }
            let n = (self.block_size - self.feed).min(data.len());
            let fed = self.feed;
            {
                let tail = self.state.matcher.block_tail_open();
                tail[fed..fed + n].copy_from_slice(&data[..n]);
            }
            self.feed += n;
            data = &data[n..];
            if self.feed == self.block_size {
                // The last-block flag belongs to the block that completes
                // the pledged content, which is the one the frame ends on.
                let last = self.pledged == Some(self.pos) && data.is_empty();
                self.close_fed_block(last);
            }
        }
    }

    /// Move a resolved head gate's staged bytes into the window tail, then
    /// drop the staging buffer: the frame feeds directly from here on.
    /// `more` marks input the caller still holds, which keeps the closing
    /// flag off a block that is not the frame's last.
    fn hand_over_staged_head(&mut self, more: bool) {
        debug_assert!(self.feed <= self.block_size);
        while self.staged_start < self.staged.len() {
            let pending = self.staged.len() - self.staged_start;
            let n = self
                .next_block_len()
                .min(pending)
                .min(self.block_size - self.feed);
            if self.feed == 0 {
                let _ = self.state.matcher.block_tail();
            }
            let fed = self.feed;
            {
                let tail = self.state.matcher.block_tail_open();
                let staged = &self.staged[self.staged_start..self.staged_start + n];
                tail[fed..fed + n].copy_from_slice(staged);
            }
            self.staged_start += n;
            self.feed += n;
            if self.feed == self.block_size {
                let last = self.pledged == Some(self.pos)
                    && !more
                    && self.staged_start == self.staged.len();
                self.close_fed_block(last);
            }
        }
        self.compact_staged();
    }

    /// Close the window tail's full block: commit it and emit it, carrying
    /// the last-block flag when it completes the pledged content (the
    /// staging path's closing rule).
    fn close_fed_block(&mut self, last: bool) {
        let n = self.feed;
        self.feed = 0;
        self.close_tail_block(n, last);
        if last {
            self.tail = BlockTail::Closed;
        }
    }

    /// Commit `n` bytes written into the open window tail and emit the block.
    fn close_tail_block(&mut self, n: usize, last: bool) {
        if n == 0 {
            // A frame with no input still emits one empty raw block, which
            // reads the committed space: reserve it like any block's.
            let _ = self.state.matcher.block_tail();
        }
        self.state.matcher.commit_block(n);
        self.emit_block(n, last);
    }

    /// Emit the committed `n`-byte block: the whole tail of
    /// [`Self::encode_block`] past its commit.
    fn emit_block(&mut self, n: usize, last: bool) {
        if self.blocks == 0 {
            self.output.extend_from_slice(&self.header);
        }
        self.blocks += 1;
        // An empty block only occurs as the frame-closing block (empty
        // input or an exact block-size multiple) and is always raw; the
        // compressed path has never seen a zero-byte block.
        let before = self.output.len();
        let header_at = if self.level != Level::Uncompressed && n > 0 {
            let at = compress_fastest(&mut self.state, last, &mut self.output, &mut self.hasher);
            self.state.split.note_block(n, self.output.len() - before);
            at
        } else {
            let header = BlockHeader {
                last_block: last,
                block_type: BlockType::Raw,
                block_size: n as u32,
            };
            header.serialize(&mut self.output);
            self.hasher
                .raw_out(&mut self.output, self.state.matcher.get_last_space(), 0);
            before
        };
        // Record after the encode, at the LAST wire block's header: the opt
        // rows' post-parse splitter emits one input block as several wire
        // blocks and only the final fragment can take the last-block flag,
        // so `finish`'s in-place patch must target that header. Callers
        // that passed `last` overwrite this with `Closed` right after (the
        // flag is already on the wire); nothing else reads the tail before
        // the next emission overwrites it.
        self.tail = BlockTail::Open(header_at);
    }
}

/// Write the pending `output[*out_read..]` to `w` through incremental
/// `write` calls, advancing `out_read` by the accepted amount. On failure
/// the undelivered tail stays in place, so the caller's retry resumes where
/// this stopped: `write_all` cannot report how much a partial write
/// accepted, and clearing the buffer on its error would drop encoded bytes
/// the writer never received. Shared by both frame-encoder cores.
pub(crate) fn write_pending_output(
    output: &[u8],
    out_read: &mut usize,
    w: &mut impl crate::io::Write,
) -> Result<(), crate::io::Error> {
    while *out_read < output.len() {
        match w.write(&output[*out_read..]) {
            Ok(0) => {
                // No progress with bytes remaining: write_all's verdict.
                #[cfg(feature = "std")]
                return Err(crate::io::Error::from(crate::io::ErrorKind::WriteZero));
                #[cfg(not(feature = "std"))]
                return Err(crate::io::Error::from(crate::io::ErrorKind::WriteAllEof));
            },
            Ok(n) => *out_read += n,
            // write_all retries Interrupted; so does this loop.
            Err(e) if e.kind() == crate::io::ErrorKind::Interrupted => {},
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The incremental frame-encoding core shared by the stream encoders: the
/// single-threaded block loop, or the burst-parallel job core when more than
/// one worker is available (std builds, a compressing level, more than one
/// usable core). Both expose the same interface, so the enclosing encoders
/// are oblivious to the choice. The single-threaded core is boxed: its
/// inline buffers dominate the enum, and the indirection keeps encoder
/// moves cheap; the mt core is a handful of scalars and Vecs and stays
/// inline.
#[allow(clippy::large_enum_variant)]
pub(crate) enum FrameEncoderCore {
    Single(StCore),
    #[cfg(feature = "std")]
    Mt(super::encoder_mt::MtEncoderCore),
}

impl FrameEncoderCore {
    // Fallible for an invalid dictionary, and — without std — for any
    // worker count above one (no core can serve it there).
    pub(crate) fn new(options: &EncoderOptions) -> Result<Self> {
        Self::new_inner(options, None)
    }

    /// The zero-copy entry over a fully-resident source (see
    /// `stream::read::OwnedEncoder`): the multithreaded core holds the
    /// source's bytes and its jobs borrow them directly, deleting the read
    /// pump's serial input copy. Routing and the single-threaded demotions
    /// mirror `new` exactly — raw-block levels and single-core processes
    /// run the single-threaded core, which stages the source through one
    /// whole-source `write` (a chunking-independent shape).
    #[cfg(feature = "std")]
    pub(crate) fn new_owned(options: &EncoderOptions, src: &[u8]) -> Result<Self> {
        Self::new_inner(options, Some(src))
    }

    /// The shared routing body: dictionary resolution, the multithreaded
    /// engagement gates and the single-threaded arms. `owned` is the
    /// zero-copy feed's resident source, `None` for the Read/write feeds.
    fn new_inner(options: &EncoderOptions, owned: Option<&[u8]>) -> Result<Self> {
        // The dictionary resolves once (the parsed form shares, the raw
        // bytes parse fallibly here) and routes every arm below: the
        // multithreaded core seeds the frame's first job from it, the
        // single-threaded core the frame itself.
        let dict = match (&options.parsed_dictionary, &options.dictionary) {
            (parsed, _) if parsed.is_some() => parsed.clone(),
            (_, Some(raw)) => Some(alloc::sync::Arc::new(
                crate::encoding::dictionary::EncDictionary::parse(raw)?,
            )),
            (_, None) => None,
        };
        if options.workers > 1 {
            // Same engagement conditions as the bulk mt path: raw-block
            // levels and single-core processes run the single-threaded core
            // instead.
            #[cfg(feature = "std")]
            if options.level != Level::Uncompressed
                && std::thread::available_parallelism().is_ok_and(|n| n.get() >= 2)
            {
                return Ok(Self::Mt(match (dict, owned) {
                    (Some(dict), Some(src)) => super::encoder_mt::MtEncoderCore::new_owned_source(
                        options,
                        Some(dict),
                        super::encoder_mt::OwnedView::new(src),
                    ),
                    (Some(dict), None) => {
                        super::encoder_mt::MtEncoderCore::new_with_dictionary(options, Some(dict))
                    },
                    (None, Some(src)) => super::encoder_mt::MtEncoderCore::new_owned_source(
                        options,
                        None,
                        super::encoder_mt::OwnedView::new(src),
                    ),
                    (None, None) => super::encoder_mt::MtEncoderCore::new(options),
                }));
            }
            #[cfg(feature = "std")]
            {
                return Ok(Self::new_single(options, dict.as_ref(), owned));
            }
            #[cfg(not(feature = "std"))]
            {
                let _ = (dict, owned);
                return Err(Error::Unsupported {
                    feature: crate::Feature::Multithread,
                });
            }
        }
        Ok(Self::new_single(options, dict.as_ref(), owned))
    }

    /// Build the single-threaded core. An owned source resolves the frame's
    /// body-backed domain class before its first block.
    fn new_single(
        options: &EncoderOptions,
        dict: Option<&alloc::sync::Arc<crate::encoding::dictionary::EncDictionary>>,
        owned: Option<&[u8]>,
    ) -> Self {
        let mut core = match dict {
            Some(dict) => FrameEncoderCoreSt::new_with_dictionary(options, Some(dict)),
            None => FrameEncoderCoreSt::new(options),
        };
        if dict.is_none()
            && let Some(src) = owned
        {
            core.adopt_body_domain(src);
        }
        Self::Single(StCore::new(core))
    }

    /// Stage input for the frame. Fails with
    /// [`Error::PledgedSizeMismatch`] at the first write that pushes the
    /// fed total past a pledged content size, before anything is staged.
    pub(crate) fn write(&mut self, data: &[u8]) -> Result<()> {
        match self {
            Self::Single(core) => core.write(data),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.write(data),
        }
    }

    /// Close the frame: the staged bytes (or an empty block) become the last
    /// block and the checksum, if enabled, is appended. Fails when a pledged
    /// content size was not met; the closing block is not emitted then
    /// (earlier drained bytes may already have left for the sink).
    pub(crate) fn finish(&mut self) -> Result<()> {
        match self {
            Self::Single(core) => core.finish(),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.finish(),
        }
    }

    /// One finish slice with output handoff for the write path's stepped
    /// drain; the single-threaded core closes the frame in one call.
    pub(crate) fn finish_slice(&mut self, handoff: bool) -> Result<()> {
        let _ = handoff;
        match self {
            Self::Single(core) => core.finish(),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.finish_slice(handoff),
        }
    }

    /// Emit the staged bytes early as a non-last block. A no-op when nothing
    /// is staged.
    pub(crate) fn flush_block(&mut self) {
        match self {
            Self::Single(core) => core.flush_block(),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.flush_block(),
        }
    }

    pub(crate) fn is_finished(&self) -> bool {
        match self {
            Self::Single(core) => core.is_finished(),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.is_finished(),
        }
    }

    pub(crate) fn has_output(&self) -> bool {
        self.pending_output() != 0
    }

    /// Whether the caller may leave output pending in the core across
    /// calls without moving its frame bytes: the multithreaded queue arm
    /// holds partial deliveries natively. The single-threaded core's
    /// closing shape reads the delivery cadence (the in-place last-block
    /// patch keys on `out_read`), so a caller that finishes with output
    /// still pending takes the shorter lagging form; the FFI layer drains
    /// the core before its `e_end`.
    pub(crate) fn keeps_pending_output(&self) -> bool {
        match self {
            Self::Single(_) => false,
            #[cfg(feature = "std")]
            Self::Mt(_) => super::encoder_mt::MtEncoderCore::keeps_pending_output(),
        }
    }

    /// Encoded bytes not yet consumed by the enclosing encoder.
    pub(crate) fn pending_output(&self) -> usize {
        match self {
            Self::Single(core) => core.pending_output(),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.pending_output(),
        }
    }

    /// Pull once from `source` and feed the encoder: the Read-side pump.
    /// Under std the mt core reads straight into its accumulate buffer's
    /// initialized spare capacity — one serial copy per byte instead of the
    /// staging chunk's two (the read path's dominant cost on the fastest
    /// tiers, where the encode span no longer hides it); the
    /// single-threaded core keeps the staging chunk (its pump hides behind
    /// the encode span, and its block-staged buffer is small).
    pub(crate) fn pump(
        &mut self,
        source: &mut impl crate::io::Read,
        chunk: &mut [u8],
    ) -> Result<()> {
        // Both dispatch arms share the guard: a finished core would
        // otherwise re-enter `finish` (ST) or trip the MT core's entry
        // assert.
        if self.is_finished() {
            return Ok(());
        }
        #[cfg(feature = "std")]
        {
            if let Self::Mt(core) = self {
                return core.pump_direct(source);
            }
        }
        self.pump_from(source, chunk)
    }

    /// Pull once from `source` into `chunk` and feed the encoder: returns
    /// after every source read, so the caller's loop decides how eagerly to
    /// drain. The staging chunk is caller-owned so it is zeroed once per
    /// encoder, not once per pull.
    pub(crate) fn pump_from(
        &mut self,
        source: &mut impl crate::io::Read,
        chunk: &mut [u8],
    ) -> Result<()> {
        match source.read(chunk).map_err(Error::from) {
            Ok(0) => return self.finish(),
            Ok(n) => {
                self.write(&chunk[..n])?;
            },
            Err(e) => return Err(e),
        }
        Ok(())
    }

    /// The owned feed's pump. The multithreaded core holds the source's
    /// bytes since construction: the first call declares them fed whole and
    /// closes the frame at the source's end, and later calls step the
    /// finish drain like the Read pump past EOF. The single-threaded
    /// demotion mirrors the Read pump's cadence instead — one 16 KiB
    /// chunk per pull with the read loop draining between — because that
    /// core's closing shape depends on the consumer's drain cadence (the
    /// in-place last-block patch of `FrameEncoderCoreSt::finish`), so the
    /// chunks keep the entry's bytes identical to the Read encoder's.
    /// `src` is the same slice every call (the mt core pins it against
    /// its construction view); `fed` is the single-threaded arm's cursor.
    #[cfg(feature = "std")]
    pub(crate) fn pump_owned(&mut self, src: &[u8], fed: &mut usize) -> Result<()> {
        // The shared guard: a finished core re-enters nothing.
        if self.is_finished() {
            return Ok(());
        }
        match self {
            Self::Single(core) => {
                if *fed < src.len() {
                    let n = ST_PULL.min(src.len() - *fed);
                    core.write(&src[*fed..*fed + n])?;
                    *fed += n;
                    Ok(())
                } else {
                    core.finish()
                }
            },
            #[cfg(feature = "std")]
            Self::Mt(core) => core.pump_owned(src),
        }
    }

    /// Hand the encoded bytes to `w`, keeping the output buffer's allocation.
    pub(crate) fn write_output_to(
        &mut self,
        w: &mut impl crate::io::Write,
    ) -> Result<(), crate::io::Error> {
        match self {
            Self::Single(core) => core.write_output_to(w),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.write_output_to(w),
        }
    }

    /// Serve encoded bytes without deallocating the output buffer.
    pub(crate) fn split_output(&mut self, buf: &mut [u8]) -> usize {
        match self {
            Self::Single(core) => core.split_output(buf),
            #[cfg(feature = "std")]
            Self::Mt(core) => core.split_output(buf),
        }
    }
}

#[cfg(all(test, feature = "std"))]
mod reach_residue_tests {
    use super::*;
    use crate::EncoderOptions;

    /// A pooled core's next frame must start at the stock reach, not at
    /// whatever verdict the previous frame's probe left on the pooled
    /// matcher. An open stream never probes (the probe's size gate needs a
    /// declared length), so a leftover Shrink would collapse the whole
    /// frame onto the 4 KiB reach — the R87 dump gate caught exactly that
    /// as a one-off degenerate `text.raw.stream.l9` emission at
    /// 4,662,041 B against the stable 87,238 B.
    #[cfg(feature = "std")]
    #[test]
    fn pooled_reinit_redeclares_stock_reach() {
        let options = EncoderOptions::new(Level::Balanced);
        let mut core = FrameEncoderCoreSt::new(&options);
        core.state
            .matcher
            .set_reach_choice(reach_probe::ReachChoice::Shrink);
        return_pooled_st_core(alloc::boxed::Box::new(core));
        let reinit = FrameEncoderCoreSt::new(&options);
        assert_eq!(
            reinit.state.matcher.reach_choice(),
            reach_probe::ReachChoice::Keep,
            "pooled reinit carried the previous frame's reach verdict"
        );
    }
}

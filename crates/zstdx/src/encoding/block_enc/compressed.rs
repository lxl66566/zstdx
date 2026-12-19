use alloc::vec::Vec;

use crate::{
    bit_io::BitWriter,
    encoding::{
        Matcher,
        seq_codes::{LL_META, ML_META, SEQ_CODE_SPACE},
    },
    fse::fse_encoder::{
        FSETable, FseBuildScratch, approx_log2, build_normalized_table, flat_table,
        ncount_cost_bytes, rle_table,
    },
    huff0::huff0_encoder,
};

/// Debug poison wall over a staging Vec's spare capacity — the ASAN-blind
/// zone past the pooled buffers' logical length. The staging protocol:
/// [`vec_poison::fill`] arms the wall right after the matcher fills a
/// block's staging; [`vec_poison::assert`] checks it at the next block's
/// staging entry (before `clear`), catching any touch of the slack by the
/// whole encode/split pipeline in between. A local twin of the stream
/// core's helper (encoding must not reach into the stream layer); same
/// span rule: both sides key off the current length.
#[cfg(debug_assertions)]
pub(super) mod vec_poison {
    use alloc::vec::Vec;
    use core::mem::MaybeUninit;

    use crate::encoding::poison;

    /// Wall width past the logical length (byte-wise, element-granular).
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
        // SAFETY: the write initializes every byte of the `MaybeUninit`
        // layout, and the pattern is never read as a `T` here.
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
        // SAFETY: every asserted byte was written by the [`fill`] after the
        // matcher's staging (nothing moves the staging between blocks), so
        // reading them back is initialized memory.
        let bytes =
            unsafe { core::slice::from_raw_parts(v.as_ptr().add(len).cast::<u8>(), n * size) };
        poison::assert_intact(bytes, ctx);
    }

    /// Element count of the walled span at `v`'s current length.
    fn span_len<T>(v: &Vec<T>) -> usize {
        let size = size_of::<T>().max(1);
        (v.capacity() - v.len()).min(WALL / size)
    }
}

/// What one sequence table's block mode means for the caller's remembered
/// copy: a freshly written table to adopt, no change (the decoder's table
/// state is untouched — zero-sequence and raw-fallback blocks), or
/// invalidation (the block overwrote the decoder's table with a predefined
/// or RLE one, so an older custom table can no longer be repeated).
// Kept inline on purpose: the encoder state pools these tables to avoid a
// heap allocation per block.
#[allow(clippy::large_enum_variant)]
#[derive(Default)]
pub(crate) enum PrevTable {
    New(FSETable),
    #[default]
    Keep,
    Clear,
}

/// Entropy-table outcomes of encoding one compressed block.
///
/// `compress_block` never touches caller-owned state, so a raw-block
/// fallback just drops these instead of restoring snapshots.
#[derive(Default)]
pub(crate) struct BlockTables {
    pub(crate) huff: Option<huff0_encoder::HuffmanTable>,
    pub(crate) ll: PrevTable,
    pub(crate) ml: PrevTable,
    pub(crate) of: PrevTable,
}

/// Outcome of encoding one compressed block. `Encoded` carries the entropy
/// tables the caller should remember for later blocks; `Raw` means nothing
/// was written and the caller should emit the raw block it would have
/// fallen back to anyway (the encoder proved the block cannot shrink).
// BlockTables is returned by value into the pooled encoder state; boxing
// would add a per-block allocation.
#[allow(clippy::large_enum_variant)]
pub(crate) enum BlockOutcome {
    Encoded(BlockTables),
    Raw,
}

/// Reusable per-block scratch buffers, pooled in the compressor state: the
/// literals and the matcher-emitted packed code streams (codes, merged
/// add-bits payloads, payload widths) used to be fresh Vecs, paying an
/// allocate-and-double chain per block.
#[derive(Default)]
pub(crate) struct BlockScratch {
    pub(super) literals: Vec<u8>,
    pub(super) seqs: Vec<crate::encoding::SeqWord>,
    /// Sticky heuristic: the previous block's literals cleared the exact
    /// entropy bound, so the strided gate below is skipped until a block
    /// proves otherwise. Frame state — cleared by the entropy reset
    /// (`frame_compressor::reset_entropy_state`), so a pooled state's
    /// previous frame or job cannot steer this one's first block.
    pub(crate) literals_gate_hold: bool,
    /// Recycled FSE transition buffers (per-block table builds).
    pub(crate) fse: FseBuildScratch,
    /// Recycled Huffman build buffers (per-block table builds).
    pub(crate) huff: huff0_encoder::HuffScratch,
    /// Block-splitter driver scratch (partitions, table measuring).
    pub(crate) split: super::split::SplitScratch,
}

/// One block's staged contents: the literal buffer and packed sequence
/// words from [`Matcher::start_matching_codes`]. A zero-sequence block
/// stages no literals — its literals are the block itself, read from the
/// matcher's committed space (see [`StagedBlock::ZeroSeq`]).
#[derive(Clone, Copy)]
pub(crate) enum StagedBlock<'a> {
    Seqs {
        literals: &'a [u8],
        seqs: &'a [crate::encoding::SeqWord],
    },
    /// Zero-sequence block; `encode_staged_block` reads the literals from
    /// the matcher's last committed space.
    ZeroSeq,
}

/// A block of [`crate::common::BlockType::Compressed`]
/// Which reusable entropy tables still carry dictionary statistics. A
/// dictionary-seeded table competes for the block through libzstd's
/// cost-based selection (repeat/treeless judged against real bit costs)
/// instead of the tuned heuristics the between-block reuse path uses; the
/// flag clears per stream once the frame installs its own table.
// Four per-stream flags, not a state machine: each clears independently
// as the frame replaces that one stream's table.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Default)]
pub(crate) struct DictEntropy {
    pub huff: bool,
    pub ll: bool,
    pub ml: bool,
    pub of: bool,
    /// Which selection semantics the frame's sequence tables run: sticky
    /// per frame (a strategy property, unlike the per-stream seeding flags
    /// above), set by the dictionary load. `Stock` keeps every no-dict
    /// frame's output byte-identical.
    pub cost_mode: SeqCostMode,
    /// Literals stream layout policy for the frame (see [`LitStreams`]).
    pub lit_streams: LitStreams,
}

/// Sequence-table selection semantics for one frame, mirroring which arm
/// of libzstd's `ZSTD_selectEncodingType` the frame's strategy takes.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum SeqCostMode {
    /// The fast-strategy heuristic (dynamic-table threshold at mult 9)
    /// plus the repeat cost check — the stock behavior of every no-dict
    /// frame.
    #[default]
    Stock,
    /// libzstd's greedy variant of the same heuristic: the predefined
    /// bar tightens to mult 7 (`10 - ZSTD_greedy`), so small histograms
    /// build fresh tables sooner.
    Greedy,
    /// libzstd's lazy+ arm: the exact three-way predefined/repeat/fresh
    /// comparison on integer bit costs.
    Exact,
}

/// A known source at or below this size runs the exact selection arm:
/// such a frame is a single block (the 128 KiB format maximum), so the
/// arm's only divergence from the heuristic is the predefined/fresh
/// choice — where the heuristic's flat description estimate misprices
/// small alphabets. Multi-block frames keep the rebuild-leaning
/// heuristic: measured over the corpus, the exact arm's extra repeat
/// acceptances lose json +68..+4423 B from 1 MiB up (this encoder's
/// parses fit repeated tables worse than libzstd's own — the dict-side
/// finding's no-dict twin), so it stays gated to the small-frame band
/// the residue lives in.
const EXACT_ARM_MAX_LEN: u64 = 128 * 1024;

/// Largest frame that takes the one-stream literals layout (see
/// [`LitStreams`]): above it a frame's blocks routinely carry more
/// literals than the 3-byte header's 10-bit fields hold, so the stock
/// layout stays; below it the whole frame is one decode unit.
const SMALL_FRAME_LITERALS_MAX: u64 = 64 * 1024;

/// Literals stream layout for a frame's Huffman literals sections. The
/// four-stream form exists for decoder parallelism and costs a six-byte
/// jumptable plus three extra stream tails per section; `SmallFrame`
/// drops it for the one-stream form wherever the 3-byte header regime
/// holds (both size fields 10-bit) — the layout libzstd's superblock
/// gives its small blocks (`ZSTD_compressSubBlock_literal`'s
/// `lhSize == 3` arm). A frame this small decodes as one unit, so the
/// parallelism buys nothing there.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum LitStreams {
    #[default]
    Stock,
    SmallFrame,
}

impl LitStreams {
    /// The layout a frame with a known source length takes. Unpledged
    /// streams stay `Stock`: the layout must not depend on write
    /// chunking, and the pinned stream-equals-bulk fixtures (128 KiB
    /// shapes, unpledged) require the gate to stay off where an
    /// unpledged stream cannot know it would have qualified.
    pub(crate) fn for_frame(known_len: Option<u64>) -> Self {
        match known_len {
            Some(len) if len <= SMALL_FRAME_LITERALS_MAX => Self::SmallFrame,
            _ => Self::Stock,
        }
    }
}

impl SeqCostMode {
    /// The selection arm a no-dict frame's level takes, mirroring
    /// `ZSTD_selectEncodingType`'s strategy split: this ladder's rows 6+
    /// are the lazy family or above (libzstd's `ZSTD_lazy` boundary), so
    /// small known frames there run the exact comparison like every
    /// libzstd frame; rows below (and unknown-length or multi-block
    /// frames, see [`EXACT_ARM_MAX_LEN`]) keep the heuristic. Row 5 is
    /// greedy here as in libzstd's L5 and keeps the heuristic with it.
    pub(crate) fn for_plain_level(level: crate::Level, known_len: Option<u64>) -> Self {
        match (level.as_i32(), known_len) {
            (6..=22, Some(len)) if len <= EXACT_ARM_MAX_LEN => Self::Exact,
            _ => Self::Stock,
        }
    }
}

impl DictEntropy {
    /// Every stream seeded (a formatted dictionary with an id).
    pub const ALL: Self = Self {
        huff: true,
        ll: true,
        ml: true,
        of: true,
        cost_mode: SeqCostMode::Stock,
        lit_streams: LitStreams::Stock,
    };

    /// A plain (no-dict) frame's entropy state: nothing seeded, the
    /// sequence-selection arm taken from the level's strategy.
    pub(crate) fn plain(level: crate::Level, known_len: Option<u64>) -> Self {
        Self {
            cost_mode: SeqCostMode::for_plain_level(level, known_len),
            lit_streams: LitStreams::for_frame(known_len),
            ..Self::default()
        }
    }
}

pub(crate) fn compress_block<M: Matcher>(
    matcher: &mut M,
    last_huff_table: Option<&huff0_encoder::HuffmanTable>,
    default_tables: (&FSETable, &FSETable, &FSETable),
    previous_tables: (Option<&FSETable>, Option<&FSETable>, Option<&FSETable>),
    dict_entropy: DictEntropy,
    output: &mut Vec<u8>,
    scratch: &mut BlockScratch,
) -> BlockOutcome {
    // Typical block shape: a few KB of literals and a few thousand sequences;
    // the pooled buffers keep that capacity after the first blocks.
    let BlockScratch {
        literals: literals_vec,
        seqs,
        literals_gate_hold,
        fse,
        huff,
        ..
    } = scratch;
    // Staging checkpoint: the previous block's consumers (this whole
    // module and the splitter) must have left the armed walls intact.
    #[cfg(debug_assertions)]
    {
        vec_poison::assert(literals_vec, "block staging literals");
        vec_poison::assert(seqs, "block staging seqs");
    }
    literals_vec.clear();
    seqs.clear();
    #[cfg(feature = "job_trace")]
    let trace_match = std::time::Instant::now();
    matcher.start_matching_codes(literals_vec, seqs);
    #[cfg(feature = "job_trace")]
    crate::encoding::job_trace::add_match(trace_match);
    #[cfg(debug_assertions)]
    {
        vec_poison::fill(literals_vec);
        vec_poison::fill(seqs);
    }
    let staged = if seqs.is_empty() {
        StagedBlock::ZeroSeq
    } else {
        StagedBlock::Seqs {
            literals: literals_vec,
            seqs,
        }
    };
    encode_staged_block(
        matcher,
        staged,
        last_huff_table,
        default_tables,
        previous_tables,
        dict_entropy,
        output,
        literals_gate_hold,
        fse,
        huff,
    )
}

/// Encode one block from staged contents: the body of [`compress_block`]
/// for callers that stage the matcher's output themselves (the block
/// splitter — it re-slices one staging pass into several blocks). `output`
/// must end with the block's three reserved header bytes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_staged_block<M: Matcher>(
    matcher: &mut M,
    staged: StagedBlock<'_>,
    last_huff_table: Option<&huff0_encoder::HuffmanTable>,
    default_tables: (&FSETable, &FSETable, &FSETable),
    previous_tables: (Option<&FSETable>, Option<&FSETable>, Option<&FSETable>),
    dict_entropy: DictEntropy,
    output: &mut Vec<u8>,
    literals_gate_hold: &mut bool,
    fse: &mut FseBuildScratch,
    huff: &mut huff0_encoder::HuffScratch,
) -> BlockOutcome {
    let mut tables = BlockTables::default();
    let zero_seq = matches!(staged, StagedBlock::ZeroSeq);
    // A zero-sequence block stages no literals (the matcher skips the
    // whole-block copy); its literals are the block itself, read straight
    // from the window. Same bytes, so every entropy decision below — and
    // thus the output — matches the staged path.
    let (literals, seqs): (&[u8], &[crate::encoding::SeqWord]) = match staged {
        StagedBlock::Seqs { literals, seqs } => (literals, seqs),
        StagedBlock::ZeroSeq => (matcher.get_last_space(), &[]),
    };

    // Early raw exit: a zero-sequence block whose literals fail the strided
    // entropy sample encodes to raw literals plus an empty sequence section,
    // which is larger than the block itself — the caller's raw fallback is
    // the certain outcome. Signalling it here skips the encode-and-discard
    // writes (the block bytes are then copied and hashed exactly once, in
    // the raw writer).
    #[cfg(feature = "job_trace")]
    let trace_ent = std::time::Instant::now();
    if zero_seq
        && literals.len() > 1024
        && sampled_gate_rejects(literals, literals_gate_hold, dict_entropy.huff)
    {
        #[cfg(feature = "job_trace")]
        crate::encoding::job_trace::add_entropy(trace_ent);
        return BlockOutcome::Raw;
    }

    // literals section

    // A zero-sequence block's literals are the block itself, whose uniform
    // check already ran before the RLE block decision — never uniform here.
    let mut writer = BitWriter::from(output);
    // Section-size bookkeeping stays off `literals`: the `ZeroSeq` arm lends
    // the matcher's window, and a later read would keep that borrow live
    // across `note_literal_costs`.
    #[cfg(feature = "scan_census")]
    let (lit_section_start, lit_section_expected) = (writer.index(), !literals.is_empty());
    if !literals.is_empty() && !zero_seq && crate::encoding::util::is_uniform(literals) {
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitSecRle,
            1,
        );
        rle_literals(literals, &mut writer);
    } else if !literals.is_empty() {
        // Any size: small literal runs carry real huffman slope (json-4KiB
        // residual literals paid a flat ~35% block tax at the old >1024
        // raw cutoff), and compress_literals' entropy gate plus the
        // encoded-vs-raw comparison bound the cost of trying.
        match compress_literals(
            literals,
            last_huff_table,
            dict_entropy.huff,
            dict_entropy.lit_streams,
            &mut writer,
            literals_gate_hold,
            fse,
            huff,
        ) {
            LitOutcome::Raw => {},
            // Feed the encoding table's code lengths back to the matcher: the
            // chain strategy's store gate prices a match against the marginal
            // cost of the literals it displaces, and no flat constant
            // separates cheap-literal shapes from skewed ones — see
            // pays_for_offset_lit. Raw/RLE blocks keep the previous lengths,
            // mirroring last_huff_table's persistence.
            LitOutcome::Treeless => {
                if let Some(table) = last_huff_table {
                    matcher.note_literal_costs(&table.code_lengths());
                }
            },
            LitOutcome::NewTable(table) => {
                matcher.note_literal_costs(&table.code_lengths());
                tables.huff = Some(table);
            },
        }
    } else {
        raw_literals(literals, &mut writer);
    }

    #[cfg(feature = "scan_census")]
    {
        use crate::encoding::match_generator::census::{self, Ev};
        if lit_section_expected {
            census::add(
                Ev::LitSecBytes,
                ((writer.index() - lit_section_start) / 8) as u64,
            );
        }
    }

    // sequences section

    if seqs.is_empty() {
        writer.write_bits(0u8, 8);
    } else {
        #[cfg(feature = "scan_census")]
        let section_start = writer.index();
        encode_seqnum(seqs.len(), &mut writer);

        // Choose the tables with libzstd's fast-strategy heuristics: RLE
        // when one code covers everything, predefined when the block is too
        // small (or too skewed) to pay for a table description, otherwise a
        // normalized custom table. The matcher already emitted the packed
        // codes and pre-merged add-bit payloads, so the per-code metadata is
        // computed exactly once per sequence and every consumer (table
        // selection, table description, bitstream encoder) reads the streams.
        let (ll_mode, ml_mode, of_mode, max_add_nb) =
            choose_tables_fast(seqs, default_tables, previous_tables, dict_entropy, fse);
        #[cfg(feature = "scan_census")]
        let oracle_bits =
            table_oracle::run(seqs, default_tables, previous_tables, dict_entropy, fse);

        writer.write_bits(encode_fse_table_modes(&ll_mode, &ml_mode, &of_mode), 8);

        encode_table(&ll_mode, &mut writer);
        encode_table(&of_mode, &mut writer);
        encode_table(&ml_mode, &mut writer);

        encode_sequences_guarded(
            seqs.len(),
            seqs,
            &mut writer,
            ll_mode.as_ref(),
            ml_mode.as_ref(),
            of_mode.as_ref(),
            max_add_nb,
        );
        // The oracle's shipped-mode measurement is the production section's
        // own bit count: a mismatch means the candidate pricing is not the
        // real encoder and the census reading would be an estimate.
        #[cfg(feature = "scan_census")]
        assert_eq!(
            (writer.index() - section_start) as u64,
            oracle_bits,
            "the table oracle must measure the production sequence section"
        );

        for (slot, mode) in [
            (&mut tables.ll, ll_mode),
            (&mut tables.ml, ml_mode),
            (&mut tables.of, of_mode),
        ] {
            *slot = match mode {
                FseTableMode::Encoded(table) => PrevTable::New(table),
                FseTableMode::Repeat(_) => PrevTable::Keep,
                // The decoder's table for this stream is now the predefined
                // or RLE one; an older custom table can never be repeated.
                FseTableMode::Predefined(_) | FseTableMode::Rle { .. } => PrevTable::Clear,
            };
        }
    }
    writer.flush();
    #[cfg(feature = "job_trace")]
    crate::encoding::job_trace::add_entropy(trace_ent);
    BlockOutcome::Encoded(tables)
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub(super) enum FseTableMode<'a> {
    Predefined(&'a FSETable),
    Encoded(FSETable),
    /// Single-code RLE mode: `code` is the wire byte, `table` the degenerate
    /// one-state table the encoder runs on.
    Rle {
        code: u8,
        table: FSETable,
    },
    /// Repeat mode: the previous block's table verbatim, no description.
    Repeat(&'a FSETable),
}

impl FseTableMode<'_> {
    pub fn as_ref(&self) -> &FSETable {
        match self {
            Self::Predefined(t) | Self::Repeat(t) => t,
            Self::Encoded(t) => t,
            Self::Rle { table, .. } => table,
        }
    }
}

/// One pass over the packed codes fills all three histograms; each table's
/// mode is then decided from its own counts (three selection passes used to
/// scan the code stream separately).
///
/// Wire codes never reach 64 (LL ≤ 35, ML ≤ 52, OF ≤ 31; `pack_seq`
/// debug-asserts every packed code), so the merged histograms and every
/// downstream scan cover [`SEQ_CODE_SPACE`] entries. The lane arrays keep
/// 256 entries though: a u8 index is provably in range there, which keeps
/// the per-sequence increments bounds-check-free (a 64-wide lane array
/// reintroduces three compare-and-panic pairs per sequence — measured
/// +0.3% instructions). They live pooled in [`FseBuildScratch`] with only
/// the 64-entry prefix cleared per block: no increment touches and no
/// merge reads a lane entry >= 64, so the clear covers 3 KB, not 12 KB.
fn choose_tables_fast<'a>(
    seqs: &[crate::encoding::SeqWord],
    default_tables: (&'a FSETable, &'a FSETable, &'a FSETable),
    previous_tables: (
        Option<&'a FSETable>,
        Option<&'a FSETable>,
        Option<&'a FSETable>,
    ),
    dict_entropy: DictEntropy,
    fse_scratch: &mut FseBuildScratch,
) -> (FseTableMode<'a>, FseTableMode<'a>, FseTableMode<'a>, u8) {
    let nb_seq = seqs.len();
    let mut ll_counts = [0u32; SEQ_CODE_SPACE];
    let mut ml_counts = [0u32; SEQ_CODE_SPACE];
    let mut of_counts = [0u32; SEQ_CODE_SPACE];
    let mut max_codes = [0usize; 3];
    let mut most_codes = [0u32; 3];
    if nb_seq >= 128 && nb_seq <= u16::MAX as usize {
        // Four lane-split sub-histograms per channel: runs of one repeated
        // code (common in ll/ml) otherwise serialize on store-forward
        // latency. Small blocks keep the direct pass below — the lane
        // clear/merge overhead does not pay off there. The pooled buffer
        // arrives with only the touchable 64-entry prefix cleared.
        let lanes = fse_scratch.take_seq_lanes();
        let (chunks, remainder) = seqs.as_chunks::<4>();
        for chunk in chunks {
            for (l, w) in lanes.as_chunks_mut::<3>().0.iter_mut().zip(chunk) {
                // SAFETY: the SeqWord layout is const-asserted below; the
                // three code bytes lie inside the referenced word.
                let (ll, ml, of) = unsafe {
                    let b = core::ptr::from_ref(w).cast::<u8>();
                    (
                        *b.add(SEQ_CODES_OFF + SEQ_LL_CODE_BYTE) as usize,
                        *b.add(SEQ_CODES_OFF + SEQ_ML_CODE_BYTE) as usize,
                        *b.add(SEQ_CODES_OFF + SEQ_OF_CODE_BYTE) as usize,
                    )
                };
                l[0][ll] += 1;
                l[1][ml] += 1;
                l[2][of] += 1;
            }
        }
        for w in remainder {
            // SAFETY: same embedded-code-byte layout as the chunk loop.
            let (ll, ml, of) = unsafe {
                let b = core::ptr::from_ref(w).cast::<u8>();
                (
                    *b.add(SEQ_CODES_OFF + SEQ_LL_CODE_BYTE) as usize,
                    *b.add(SEQ_CODES_OFF + SEQ_ML_CODE_BYTE) as usize,
                    *b.add(SEQ_CODES_OFF + SEQ_OF_CODE_BYTE) as usize,
                )
            };
            lanes[0][ll] += 1;
            lanes[1][ml] += 1;
            lanes[2][of] += 1;
        }
        for i in 0..SEQ_CODE_SPACE {
            let ll =
                lanes[0][i] as u32 + lanes[3][i] as u32 + lanes[6][i] as u32 + lanes[9][i] as u32;
            let ml =
                lanes[1][i] as u32 + lanes[4][i] as u32 + lanes[7][i] as u32 + lanes[10][i] as u32;
            let of =
                lanes[2][i] as u32 + lanes[5][i] as u32 + lanes[8][i] as u32 + lanes[11][i] as u32;
            ll_counts[i] = ll;
            ml_counts[i] = ml;
            of_counts[i] = of;
            if ll != 0 {
                max_codes[0] = i;
            }
            if ml != 0 {
                max_codes[1] = i;
            }
            if of != 0 {
                max_codes[2] = i;
            }
            most_codes[0] = most_codes[0].max(ll);
            most_codes[1] = most_codes[1].max(ml);
            most_codes[2] = most_codes[2].max(of);
        }
    } else {
        // 0x3f masks make the u8 codes provably in range for the 64-wide
        // histograms (identity on real codes, which never reach 64).
        for word in seqs {
            // SAFETY: same embedded-code-byte layout as the chunk loop.
            let (ll, ml, of) = unsafe {
                let b = core::ptr::from_ref(word).cast::<u8>();
                (
                    *b.add(SEQ_CODES_OFF + SEQ_LL_CODE_BYTE) as usize & 0x3f,
                    *b.add(SEQ_CODES_OFF + SEQ_ML_CODE_BYTE) as usize & 0x3f,
                    *b.add(SEQ_CODES_OFF + SEQ_OF_CODE_BYTE) as usize & 0x3f,
                )
            };
            ll_counts[ll] += 1;
            ml_counts[ml] += 1;
            of_counts[of] += 1;
            max_codes[0] = max_codes[0].max(ll);
            max_codes[1] = max_codes[1].max(ml);
            max_codes[2] = max_codes[2].max(of);
        }
    }
    let max_add_nb = if nb_seq >= COMBINED_MIN_SEQ {
        block_max_add_nb(seqs)
    } else {
        0
    };
    let first = seqs[0].codes;
    let last = seqs[nb_seq - 1].codes;
    let direct = nb_seq < 128 || nb_seq > u16::MAX as usize;
    let ll_hint = if direct {
        (max_codes[0], most_frequent_of(&ll_counts, max_codes[0]))
    } else {
        (max_codes[0], most_codes[0])
    };
    let ml_hint = if direct {
        (max_codes[1], most_frequent_of(&ml_counts, max_codes[1]))
    } else {
        (max_codes[1], most_codes[1])
    };
    let of_hint = if direct {
        (max_codes[2], most_frequent_of(&of_counts, max_codes[2]))
    } else {
        (max_codes[2], most_codes[2])
    };
    (
        select_from_counts_known(
            &mut ll_counts,
            nb_seq,
            first as u8,
            last as u8,
            default_tables.0,
            previous_tables.0,
            dict_entropy.ll,
            dict_entropy.cost_mode,
            9,
            fse_scratch,
            ll_hint.0,
            ll_hint.1,
        ),
        select_from_counts_known(
            &mut ml_counts,
            nb_seq,
            (first >> 8) as u8,
            (last >> 8) as u8,
            default_tables.1,
            previous_tables.1,
            dict_entropy.ml,
            dict_entropy.cost_mode,
            9,
            fse_scratch,
            ml_hint.0,
            ml_hint.1,
        ),
        select_from_counts_known(
            &mut of_counts,
            nb_seq,
            (first >> 16) as u8,
            (last >> 16) as u8,
            default_tables.2,
            previous_tables.2,
            dict_entropy.of,
            dict_entropy.cost_mode,
            8,
            fse_scratch,
            of_hint.0,
            of_hint.1,
        ),
        max_add_nb,
    )
}

/// Per-block oracle for [`choose_tables_fast`] (`scan_census`): the exact bits
/// the heuristic's mode set writes against the exact bits of each channel's
/// cheapest legal alternative, one channel at a time. Each channel carries its
/// own description and transition bits, so one swap per measurement covers the
/// candidate space the format offers: predefined, RLE, repeat and a fresh
/// normalized table. The repeat candidate is priced against the previous table
/// the shipped frame installed, so the reading is the local block gap, not a
/// frame-level counterfactual.
#[cfg(feature = "scan_census")]
mod table_oracle {
    use alloc::vec::Vec;

    use super::{
        DictEntropy, FseTableMode, choose_tables_fast, encode_fse_table_modes, encode_seqnum,
        encode_sequences, encode_table, fse_bit_cost_bits,
    };
    use crate::{
        bit_io::BitWriter,
        encoding::{SeqWord, match_generator::census, seq_codes::SEQ_CODE_SPACE},
        fse::fse_encoder::{
            FSETable, FseBuildScratch, build_normalized_table, flat_table, rle_table,
        },
    };

    /// Print one block's table-choice gap into the census counters and return
    /// the shipped mode set's section bits.
    pub(super) fn run(
        seqs: &[SeqWord],
        default_tables: (&FSETable, &FSETable, &FSETable),
        previous_tables: (Option<&FSETable>, Option<&FSETable>, Option<&FSETable>),
        dict_entropy: DictEntropy,
        fse: &mut FseBuildScratch,
    ) -> u64 {
        // Channels in wire order: ll, of, ml.
        let defaults = [default_tables.0, default_tables.2, default_tables.1];
        let previous = [previous_tables.0, previous_tables.2, previous_tables.1];
        let max_logs = [9u8, 8u8, 9u8];
        let mut hist = [[0u32; SEQ_CODE_SPACE]; 3];
        for word in seqs {
            let packed = word.codes;
            hist[0][(packed & 0xff) as usize] += 1;
            hist[1][((packed >> 16) & 0xff) as usize] += 1;
            hist[2][((packed >> 8) & 0xff) as usize] += 1;
        }
        let first = seqs[0].codes;
        let last = seqs[seqs.len() - 1].codes;
        let firsts = [first as u8, (first >> 16) as u8, (first >> 8) as u8];
        let lasts = [last as u8, (last >> 16) as u8, (last >> 8) as u8];
        let (ll_mode, ml_mode, of_mode, _) =
            choose_tables_fast(seqs, default_tables, previous_tables, dict_entropy, fse);
        let shipped = [ll_mode, of_mode, ml_mode];
        let mut buf = Vec::with_capacity(seqs.len() * 12 + 64);
        let base = section_bits(seqs, &shipped, &mut buf);
        let mut saved = 0u64;
        for ch in 0..3 {
            let (max_symbol, most_frequent) = max_and_mode(&hist[ch]);
            let default_covers = max_symbol <= defaults[ch].max_symbol() as usize;
            let mut ch_best = base;
            if default_covers {
                ch_best = ch_best.min(candidate_bits(
                    seqs,
                    &shipped,
                    ch,
                    FseTableMode::Predefined(defaults[ch]),
                    &mut buf,
                ));
            }
            if most_frequent as usize == seqs.len() {
                ch_best = ch_best.min(candidate_bits(
                    seqs,
                    &shipped,
                    ch,
                    FseTableMode::Rle {
                        code: firsts[ch],
                        table: rle_table(firsts[ch], fse),
                    },
                    &mut buf,
                ));
            }
            if let Some(prev) = previous[ch]
                && fse_bit_cost_bits(prev, &hist[ch], max_symbol).is_some()
            {
                ch_best = ch_best.min(candidate_bits(
                    seqs,
                    &shipped,
                    ch,
                    FseTableMode::Repeat(prev),
                    &mut buf,
                ));
            }
            let mut counts = hist[ch];
            let fresh = build_normalized_table(
                &mut counts,
                seqs.len(),
                max_symbol,
                max_logs[ch],
                lasts[ch],
                fse,
            )
            .map(FseTableMode::Encoded)
            .unwrap_or_else(|| {
                if default_covers {
                    FseTableMode::Predefined(defaults[ch])
                } else {
                    FseTableMode::Encoded(flat_table(&hist[ch], max_symbol, fse))
                }
            });
            ch_best = ch_best.min(candidate_bits(seqs, &shipped, ch, fresh, &mut buf));
            saved += base - ch_best;
        }
        census::add(census::Ev::TabBlocks, 1);
        census::add(census::Ev::TabBaseBits, base);
        census::add(census::Ev::TabBestBits, base - saved);
        base
    }

    /// Highest live symbol and its count.
    fn max_and_mode(counts: &[u32; SEQ_CODE_SPACE]) -> (usize, u32) {
        let mut max_symbol = 0usize;
        let mut most_frequent = 0u32;
        for (i, &c) in counts.iter().enumerate() {
            if c > 0 {
                max_symbol = i;
                most_frequent = most_frequent.max(c);
            }
        }
        (max_symbol, most_frequent)
    }

    /// Bits of the whole sequences section (count byte, mode byte, table
    /// descriptions, transition and add bits, final states) with `ch` replaced
    /// by `cand`.
    fn candidate_bits(
        seqs: &[SeqWord],
        shipped: &[FseTableMode<'_>; 3],
        ch: usize,
        cand: FseTableMode<'_>,
        buf: &mut Vec<u8>,
    ) -> u64 {
        let mut modes = shipped.clone();
        modes[ch] = cand;
        section_bits(seqs, &modes, buf)
    }

    fn section_bits(seqs: &[SeqWord], modes: &[FseTableMode<'_>; 3], buf: &mut Vec<u8>) -> u64 {
        buf.clear();
        let mut writer = BitWriter::from(buf);
        encode_seqnum(seqs.len(), &mut writer);
        let (ll, of, ml) = (&modes[0], &modes[1], &modes[2]);
        writer.write_bits(encode_fse_table_modes(ll, ml, of), 8);
        encode_table(ll, &mut writer);
        encode_table(of, &mut writer);
        encode_table(ml, &mut writer);
        encode_sequences(
            seqs.len(),
            seqs,
            &mut writer,
            ll.as_ref(),
            ml.as_ref(),
            of.as_ref(),
        );
        writer.index() as u64
    }
}

/// Which selection semantics one table's mode decision runs (resolved from
/// the frame's [`SeqCostMode`] and the stream's dict seeding).
#[derive(PartialEq)]
enum SeqPolicy {
    /// The landed measured-cost compare for dict-seeded tables on heuristic
    /// rows.
    Seeded,
    /// The stock fast-row heuristic (mult 9).
    Stock,
    /// libzstd's greedy heuristic (mult 7).
    Greedy,
    /// libzstd's lazy+ exact three-way comparison.
    Exact,
}

/// Stand-in for libzstd's `ERROR(GENERIC)` in the cost comparison: any
/// real cost is far below it.
const ERROR_COST: u64 = u64::MAX / 2;

/// `-log2(x / 256) * 256` as libzstd's `kInverseProbabilityLog256` floor
/// table (0 for x = 0). The exact integer values decide the lazy+ selection
/// ties the same way C's do.
#[rustfmt::skip]
const INV_PROB_LOG256: [u16; 256] = [
    0, 2048, 1792, 1642, 1536, 1453, 1386, 1329, 1280, 1236, 1197, 1162,
    1130, 1100, 1073, 1047, 1024, 1001, 980, 960, 941, 923, 906, 889,
    874, 859, 844, 830, 817, 804, 791, 779, 768, 756, 745, 734,
    724, 714, 704, 694, 685, 676, 667, 658, 650, 642, 633, 626,
    618, 610, 603, 595, 588, 581, 574, 567, 561, 554, 548, 542,
    535, 529, 523, 517, 512, 506, 500, 495, 489, 484, 478, 473,
    468, 463, 458, 453, 448, 443, 438, 434, 429, 424, 420, 415,
    411, 407, 402, 398, 394, 390, 386, 382, 377, 373, 370, 366,
    362, 358, 354, 350, 347, 343, 339, 336, 332, 329, 325, 322,
    318, 315, 311, 308, 305, 302, 298, 295, 292, 289, 286, 283,
    280, 277, 274, 271, 268, 265, 262, 259, 256, 253, 250, 247,
    244, 241, 239, 236, 233, 230, 228, 225, 222, 220, 217, 215,
    212, 209, 207, 204, 202, 199, 197, 194, 192, 190, 187, 185,
    182, 180, 178, 175, 173, 171, 168, 166, 164, 162, 159, 157,
    155, 153, 151, 149, 146, 144, 142, 140, 138, 136, 134, 132,
    130, 128, 126, 123, 121, 119, 117, 115, 114, 112, 110, 108,
    106, 104, 102, 100, 98, 96, 94, 93, 91, 89, 87, 85,
    83, 82, 80, 78, 76, 74, 73, 71, 69, 67, 66, 64,
    62, 61, 59, 57, 55, 54, 52, 50, 49, 47, 46, 44,
    42, 41, 39, 37, 36, 34, 33, 31, 30, 28, 26, 25,
    23, 22, 20, 19, 17, 16, 14, 13, 11, 10, 8, 7,
    5, 4, 2, 1,
];

/// libzstd's `ZSTD_crossEntropyCost`: the histogram's cost in bits under
/// the predefined distribution (accuracy-log scaled through the integer
/// table).
fn cross_entropy_bits(
    default: &FSETable,
    counts: &[u32; SEQ_CODE_SPACE],
    max_symbol: usize,
) -> u64 {
    let shift = 8 - u32::from(default.acc_log());
    let probs = default.probs_slice();
    let mut cost = 0u64;
    for (s, &c) in counts.iter().enumerate().take(max_symbol + 1) {
        if c > 0 {
            // libzstd prices a `-1` norm (the low-probability wire form) at
            // the minimum probability 1: reading it raw wraps the index
            // past the table (a >=2051-byte literal run hits the LL
            // default distribution's `-1` tail on dict frames).
            let norm = if probs[s] == -1 {
                1
            } else {
                probs[s] as u32
            };
            let norm256 = norm << shift;
            cost += u64::from(c) * u64::from(INV_PROB_LOG256[norm256 as usize]);
        }
    }
    cost >> 8
}

/// libzstd's `ZSTD_entropyCost`: the histogram's Shannon-ish bound in bits
/// through the integer table (probability `256 * c / total`, floored at 1
/// for live symbols).
fn entropy_cost_bits(counts: &[u32; SEQ_CODE_SPACE], nb_seq: usize, max_symbol: usize) -> u64 {
    let mut cost = 0u64;
    for &c in &counts[..=max_symbol] {
        if c > 0 {
            let mut norm = ((256 * c as u64) / nb_seq as u64) as usize;
            if norm == 0 {
                norm = 1;
            }
            cost += c as u64 * u64::from(INV_PROB_LOG256[norm]);
        }
    }
    cost >> 8
}

/// libzstd's `ZSTD_fseBitCost`: the histogram's cost in bits through a real
/// table's arithmetic form — `FSE_bitCost`'s fixed-point interpolation of
/// the deltaNbBits fraction. `None` disqualifies the table (a live symbol
/// with no state, the cost hitting libzstd's `badCost`).
fn fse_bit_cost_bits(
    prev: &FSETable,
    counts: &[u32; SEQ_CODE_SPACE],
    max_symbol: usize,
) -> Option<u64> {
    let table_log = u32::from(prev.acc_log());
    let table_size = 1u32 << table_log;
    let bad_cost = (u64::from(table_log) + 1) << 8;
    let tt = prev.tab_parts().tt;
    let probs = prev.probs_slice();
    let mut cost = 0u64;
    for s in 0..=max_symbol {
        let c = counts[s];
        if c == 0 {
            continue;
        }
        // A symbol beyond the table's alphabet (stale pooled tails read as
        // garbage) or with no state in it: libzstd's badCost error.
        if s > prev.max_symbol() as usize || probs[s] == 0 {
            return None;
        }
        // SAFETY: s <= max_symbol <= SEQ_CODE_SPACE - 1 stays inside the
        // 256-entry tt array.
        let dnb = unsafe { *tt.get_unchecked(s) as u32 };
        let min_nb = dnb >> 16;
        let threshold = (min_nb + 1) << 16;
        let delta_from_threshold = threshold - (dnb + table_size);
        let normalized_delta = (delta_from_threshold << 8) >> table_log;
        let bit_cost = ((u64::from(min_nb) + 1) << 8) - u64::from(normalized_delta);
        if bit_cost >= bad_cost {
            return None;
        }
        cost += c as u64 * bit_cost;
    }
    Some(cost >> 8)
}

/// Widest add-bit payload over one block's sequences. The x86-64 path
/// loads only the `add_nb` byte lanes with an AVX-512 masked load; the
/// scalar walk is the portable fallback.
fn block_max_add_nb(seqs: &[crate::encoding::SeqWord]) -> u8 {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
        // SAFETY: avx512f and avx512bw were just detected at runtime.
        return unsafe { block_max_add_nb_avx512(seqs) };
    }
    let mut max_add_nb = 0u8;
    for word in seqs {
        max_add_nb = max_add_nb.max(word.add_nb);
    }
    max_add_nb
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
const ADD_NB_LANES: u64 = {
    const STRIDE: usize = size_of::<crate::encoding::SeqWord>();
    const OFF: usize = core::mem::offset_of!(crate::encoding::SeqWord, add_nb);
    assert!(STRIDE == 16 && OFF == 12);
    let mut mask = 0u64;
    let mut pos = OFF;
    while pos < 64 {
        mask |= 1u64 << pos;
        pos += STRIDE;
    }
    mask
};

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn block_max_add_nb_avx512(seqs: &[crate::encoding::SeqWord]) -> u8 {
    use core::arch::x86_64::{
        _mm512_maskz_loadu_epi8, _mm512_max_epu8, _mm512_setzero_si512, _mm512_storeu_si512,
    };
    // Fold one 32-word chunk's `add_nb` lanes into `acc`.
    macro_rules! fold32 {
        ($p:expr, $acc:expr) => {{
            let p = $p;
            let v0 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.cast::<i8>());
            let v1 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.add(4).cast::<i8>());
            let v2 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.add(8).cast::<i8>());
            let v3 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.add(12).cast::<i8>());
            let v4 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.add(16).cast::<i8>());
            let v5 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.add(20).cast::<i8>());
            let v6 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.add(24).cast::<i8>());
            let v7 = _mm512_maskz_loadu_epi8(ADD_NB_LANES, p.add(28).cast::<i8>());
            let chunk = _mm512_max_epu8(
                _mm512_max_epu8(_mm512_max_epu8(v0, v1), _mm512_max_epu8(v2, v3)),
                _mm512_max_epu8(_mm512_max_epu8(v4, v5), _mm512_max_epu8(v6, v7)),
            );
            _mm512_max_epu8($acc, chunk)
        }};
    }
    let n = seqs.len();
    let ptr = seqs.as_ptr();
    let bulk64 = n - (n & 63);
    let bulk32 = n - (n & 31);
    let mut acc = _mm512_setzero_si512();
    // SAFETY: each masked load addresses 64 bytes starting at a 4-word
    // aligned index inside its 32-word chunk, and selects only `add_nb`
    // lanes. The loop stops at `bulk64 <= n`, and the odd 32-word chunk
    // and scalar tail stay inside `seqs`.
    unsafe {
        let mut p = ptr;
        if bulk64 != 0 {
            let end64 = ptr.add(bulk64);
            while p < end64 {
                acc = fold32!(p, acc);
                acc = fold32!(p.add(32), acc);
                p = p.add(64);
            }
        }
        if bulk64 != bulk32 {
            acc = fold32!(p, acc);
        }
    }
    let mut lanes = [0u8; 64];
    // SAFETY: `lanes` holds 64 writable bytes.
    unsafe { _mm512_storeu_si512(lanes.as_mut_ptr().cast(), acc) };
    let mut max_add_nb = 0u8;
    for &lane in &lanes {
        max_add_nb = max_add_nb.max(lane);
    }
    for word in &seqs[bulk32..] {
        max_add_nb = max_add_nb.max(word.add_nb);
    }
    max_add_nb
}

/// Per-table mode selection from a filled histogram: RLE when a single code
/// covers all sequences, predefined below the dynamic-table break-even (or
/// when the predefined table cannot cover the codes), repeat when the
/// previous block's table codes this histogram no worse than a fresh table's
/// description plus entropy bound, custom normalized table otherwise. Port
/// of libzstd's ZSTD_selectEncodingType: the repeat comparison follows the
/// cost-based path the lazy+ strategies use (the fast-strategy shortcut only
/// engages with dictionary-provided tables, which this encoder never has).
#[inline]
fn most_frequent_of(counts: &[u32; SEQ_CODE_SPACE], max_symbol: usize) -> u32 {
    let mut most_frequent = 0u32;
    for &c in &counts[..=max_symbol] {
        if c > most_frequent {
            most_frequent = c;
        }
    }
    most_frequent
}

#[allow(clippy::too_many_arguments)]
fn select_from_counts_dispatch<'a>(
    counts: &mut [u32; SEQ_CODE_SPACE],
    nb_seq: usize,
    first_code: u8,
    last_code: u8,
    default_table: &'a FSETable,
    previous: Option<&'a FSETable>,
    dict_seeded: bool,
    cost_mode: SeqCostMode,
    max_log: u8,
    fse_scratch: &mut FseBuildScratch,
    hint: Option<(usize, u32)>,
) -> FseTableMode<'a> {
    let (max_symbol, most_frequent) = match hint {
        Some(pair) => pair,
        None => {
            let mut max_symbol = 0usize;
            let mut most_frequent = 0u32;
            for (i, &c) in counts.iter().enumerate() {
                if c > 0 {
                    max_symbol = i;
                    if c > most_frequent {
                        most_frequent = c;
                    }
                }
            }
            (max_symbol, most_frequent)
        },
    };
    select_from_counts_known(
        counts,
        nb_seq,
        first_code,
        last_code,
        default_table,
        previous,
        dict_seeded,
        cost_mode,
        max_log,
        fse_scratch,
        max_symbol,
        most_frequent,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn select_from_counts<'a>(
    counts: &mut [u32; SEQ_CODE_SPACE],
    nb_seq: usize,
    first_code: u8,
    last_code: u8,
    default_table: &'a FSETable,
    previous: Option<&'a FSETable>,
    dict_seeded: bool,
    cost_mode: SeqCostMode,
    max_log: u8,
    fse_scratch: &mut FseBuildScratch,
) -> FseTableMode<'a> {
    select_from_counts_dispatch(
        counts,
        nb_seq,
        first_code,
        last_code,
        default_table,
        previous,
        dict_seeded,
        cost_mode,
        max_log,
        fse_scratch,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn select_from_counts_known<'a>(
    counts: &mut [u32; SEQ_CODE_SPACE],
    nb_seq: usize,
    first_code: u8,
    last_code: u8,
    default_table: &'a FSETable,
    previous: Option<&'a FSETable>,
    dict_seeded: bool,
    cost_mode: SeqCostMode,
    max_log: u8,
    fse_scratch: &mut FseBuildScratch,
    max_symbol: usize,
    most_frequent: u32,
) -> FseTableMode<'a> {
    // The predefined table must cover every code that occurs; its
    // coverage bound rides the table itself (the distribution's last
    // symbol, pinned by the const asserts on the default dists): the
    // length streams' full code spaces (35/52), but 28 for offsets —
    // libzstd's DefaultMaxOff, since the OF default distribution has no
    // probability beyond code 28 while the wire space reaches 31.
    let default_covers = max_symbol <= default_table.max_symbol() as usize;
    let policy = match cost_mode {
        SeqCostMode::Exact => SeqPolicy::Exact,
        SeqCostMode::Greedy if !dict_seeded => SeqPolicy::Greedy,
        _ if dict_seeded => SeqPolicy::Seeded,
        SeqCostMode::Stock => SeqPolicy::Stock,
        SeqCostMode::Greedy => SeqPolicy::Greedy,
    };
    if most_frequent as usize == nb_seq {
        // With two or fewer sequences the predefined table's description is
        // cheaper than even the one RLE byte — but only when the default
        // table covers the single code (libzstd's isDefaultAllowed gate on
        // set_basic); otherwise RLE is the only encodable form.
        if nb_seq <= 2 && default_covers {
            return FseTableMode::Predefined(default_table);
        }
        return FseTableMode::Rle {
            code: first_code,
            table: rle_table(first_code, fse_scratch),
        };
    }
    match policy {
        SeqPolicy::Exact => {
            // libzstd's lazy+ arm, verbatim costs: `ZSTD_crossEntropyCost`
            // for the predefined table, `ZSTD_fseBitCost` through the real
            // previous table (the integer approximations are load-bearing
            // for tie-breaking), and the fresh candidate priced as the
            // exact serialized NCount bytes plus `ZSTD_entropyCost`. The
            // old flat description estimate overpriced small alphabets'
            // fresh tables (a 5-byte description charged as ~12) and the
            // heuristic thresholds below preempted the comparison entirely.
            let basic_bits =
                default_covers.then(|| cross_entropy_bits(default_table, counts, max_symbol));
            let repeat_bits = previous.and_then(|prev| fse_bit_cost_bits(prev, counts, max_symbol));
            let fresh_bits = ncount_cost_bytes(counts, nb_seq, max_symbol, max_log, fse_scratch)
                .map(|desc| entropy_cost_bits(counts, nb_seq, max_symbol) + 8 * desc as u64);
            if let Some(basic) = basic_bits
                && basic <= repeat_bits.unwrap_or(ERROR_COST)
                && basic <= fresh_bits.unwrap_or(ERROR_COST)
            {
                return FseTableMode::Predefined(default_table);
            }
            if let Some(r) = repeat_bits
                && r <= fresh_bits.unwrap_or(ERROR_COST)
                && let Some(prev) = previous
            {
                return FseTableMode::Repeat(prev);
            }
            // Fresh table: falls through to the build below (its
            // normalization takes the last-code decrement, exactly
            // libzstd's split between selection and `ZSTD_buildCTable`).
        },
        SeqPolicy::Seeded => {
            // libzstd's selection for dictionary-provided tables on the
            // heuristic rows, on measured costs: the small-block gates
            // below would preempt the repeat mode that carries the
            // dictionary's statistics. Measured against two alternatives on
            // the dict fixture (54-file holdout, fast rows): blind repeat
            // (C's fast-row shortcut, valid below 1000 sequences) loses
            // +8/+9 B per file — this encoder's parse distributions fit the
            // seeded tables worse than libzstd's own parses do — and pricing
            // the fresh table exactly (build, then cost through it) flipped
            // no decision the entropy-bound compare got wrong.
            let basic_bits = if default_covers {
                repeat_bit_cost(default_table, counts, max_symbol)
            } else {
                None
            };
            if let Some(prev) = previous
                && let Some(repeat_bits) = repeat_bit_cost(prev, counts, max_symbol)
            {
                let fresh_bits =
                    seeded_fresh_bits(counts, nb_seq, max_symbol, basic_bits, repeat_bits);
                if let Some(basic) = basic_bits
                    && basic <= repeat_bits
                    && basic <= fresh_bits
                {
                    return FseTableMode::Predefined(default_table);
                }
                if repeat_bits <= fresh_bits {
                    return FseTableMode::Repeat(prev);
                }
            } else if let Some(basic) = basic_bits
                && basic
                    <= entropy_bound_bits(counts, nb_seq, max_symbol) + description_bits(max_symbol)
            {
                return FseTableMode::Predefined(default_table);
            }
        },
        SeqPolicy::Stock | SeqPolicy::Greedy => {
            // libzstd's strategy < lazy heuristic: predefined below the
            // dynamic-table threshold (mult = 10 - strategy: 9 for the fast
            // row, 7 for greedy) or when the histogram is too skewed to pay
            // for one.
            let mult = if policy == SeqPolicy::Greedy {
                7
            } else {
                9
            };
            if default_covers {
                // The predefined distribution's accuracy log (6/6/5).
                let default_norm_log = u32::from(default_table.acc_log());
                let dynamic_min = ((1u32 << default_norm_log) * mult) >> 3;
                if (nb_seq as u32) < dynamic_min
                    || most_frequent < (nb_seq as u32) >> (default_norm_log - 1)
                {
                    return FseTableMode::Predefined(default_table);
                }
            }
            if let Some(prev) = previous
                && let Some(repeat_bits) = repeat_bit_cost(prev, counts, max_symbol)
            {
                // The bound understates a fresh table's bitstream and the
                // description term is under two percent of the comparison,
                // so the estimate leans toward rebuilding: ratio-safe.
                let fresh_bits =
                    entropy_bound_bits(counts, nb_seq, max_symbol) + description_bits(max_symbol);
                if repeat_bits <= fresh_bits {
                    return FseTableMode::Repeat(prev);
                }
            }
        },
    }
    match build_normalized_table(counts, nb_seq, max_symbol, max_log, last_code, fse_scratch) {
        Some(table) => FseTableMode::Encoded(table),
        // Normalization corner case (the M2 staircase's weight<1 round):
        // the predefined table only when it covers the histogram.
        None => normalization_fallback(
            default_table,
            default_covers,
            counts,
            max_symbol,
            fse_scratch,
        ),
    }
}

/// Mode for the normalization corner: the predefined table when it covers
/// the histogram (cheaper than any dynamic description), otherwise a flat
/// table over the live symbols — a predefined table past its coverage
/// would silently drop every uncovered code from the frame.
fn normalization_fallback<'a>(
    default_table: &'a FSETable,
    default_covers: bool,
    counts: &[u32; SEQ_CODE_SPACE],
    max_symbol: usize,
    fse_scratch: &mut FseBuildScratch,
) -> FseTableMode<'a> {
    if default_covers {
        FseTableMode::Predefined(default_table)
    } else {
        FseTableMode::Encoded(flat_table(counts, max_symbol, fse_scratch))
    }
}

/// Bits the previous table needs for this histogram: one occurrence costs
/// log2(table_size / prob). `None` when a live symbol has no state in the
/// table, which rules the table out entirely.
pub(super) fn repeat_bit_cost(
    prev: &FSETable,
    counts: &[u32; SEQ_CODE_SPACE],
    max_symbol: usize,
) -> Option<f64> {
    prev.repeat_cost_bits(counts, max_symbol)
}

/// Shannon bound of the histogram in bits — the floor a freshly normalized
/// table approaches but never reaches.
fn entropy_bound_bits(counts: &[u32; SEQ_CODE_SPACE], nb_seq: usize, max_symbol: usize) -> f64 {
    let mut bits = 0.0f64;
    for &c in &counts[..=max_symbol] {
        if c > 0 {
            bits -= c as f64 * entropy_log2(c as f64 / nb_seq as f64);
        }
    }
    bits
}

/// [`entropy_bound_bits`] through the identity `n log2 n - sum c log2 c`:
/// single-occurrence symbols drop out, and the `log2(n)` term is evaluated
/// once. Only the std builds use it (the no-std log2 approximation does not
/// preserve the identity); a comparison within the rounding margin falls
/// back to the direct sum (see [`seeded_fresh_bits`]).
#[cfg(feature = "std")]
fn entropy_bound_bits_identity(
    counts: &[u32; SEQ_CODE_SPACE],
    nb_seq: usize,
    max_symbol: usize,
) -> f64 {
    let mut sum = 0.0f64;
    for &c in &counts[..=max_symbol] {
        if c > 1 {
            sum += c as f64 * entropy_log2(c as f64);
        }
    }
    nb_seq as f64 * entropy_log2(nb_seq as f64) - sum
}

/// The fresh-table bound read by the seeded selection: the fast identity
/// form when its result sits clear of both comparison thresholds by a
/// conservative rounding margin, else the direct sum the original compare
/// used. The decision matches the direct-sum compare bit for bit.
fn seeded_fresh_bits(
    counts: &[u32; SEQ_CODE_SPACE],
    nb_seq: usize,
    max_symbol: usize,
    basic_bits: Option<f64>,
    repeat_bits: f64,
) -> f64 {
    let description = description_bits(max_symbol);
    #[cfg(feature = "std")]
    {
        let fresh = entropy_bound_bits_identity(counts, nb_seq, max_symbol) + description;
        // Upper bound on the f64 rounding gap between the two sums, with a
        // wide safety factor.
        let margin = 1.0e-3 + nb_seq as f64 * 1.0e-8;
        let near_repeat = (repeat_bits - fresh).abs() <= margin;
        let near_basic = basic_bits.is_some_and(|b| (b - fresh).abs() <= margin);
        if !near_repeat && !near_basic {
            return fresh;
        }
    }
    let _ = (basic_bits, repeat_bits);
    entropy_bound_bits(counts, nb_seq, max_symbol) + description
}

/// Fresh-table description size in bits. The NCount wire format spends
/// roughly six bits per live symbol plus a header and tail padding; the
/// estimate only shifts a comparison term that stays below two percent.
fn description_bits(max_symbol: usize) -> f64 {
    (max_symbol as f64 + 1.0) * 6.0 + 8.0
}

fn encode_table(mode: &FseTableMode<'_>, writer: &mut BitWriter<&mut Vec<u8>>) {
    match mode {
        FseTableMode::Predefined(_) | FseTableMode::Repeat(_) => {},
        FseTableMode::Rle { code, .. } => {
            // The RLE table description is a single byte: the code.
            writer.write_bits(*code as u64, 8);
        },
        FseTableMode::Encoded(table) => table.write_table(writer),
    }
}

fn encode_fse_table_modes(
    ll_mode: &FseTableMode<'_>,
    ml_mode: &FseTableMode<'_>,
    of_mode: &FseTableMode<'_>,
) -> u8 {
    fn mode_to_bits(mode: &FseTableMode<'_>) -> u8 {
        match mode {
            FseTableMode::Predefined(_) => 0,
            FseTableMode::Rle { .. } => 1,
            FseTableMode::Encoded(_) => 2,
            FseTableMode::Repeat(_) => 3,
        }
    }
    mode_to_bits(ll_mode) << 6 | mode_to_bits(of_mode) << 4 | mode_to_bits(ml_mode) << 2
}

fn encode_sequences(
    nb_seq: usize,
    seqs: &[crate::encoding::SeqWord],
    writer: &mut BitWriter<&mut Vec<u8>>,
    ll_table: &FSETable,
    ml_table: &FSETable,
    of_table: &FSETable,
) {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        if std::is_x86_feature_detected!("bmi2") {
            // SAFETY: bmi2 was just detected at runtime.
            unsafe {
                encode_sequences_bmi2(nb_seq, seqs, writer, ll_table, ml_table, of_table);
            }
            return;
        }
    }
    encode_sequences_impl::<false>(nb_seq, seqs, writer, ll_table, ml_table, of_table);
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "bmi2")]
unsafe fn encode_sequences_bmi2(
    nb_seq: usize,
    seqs: &[crate::encoding::SeqWord],
    writer: &mut BitWriter<&mut Vec<u8>>,
    ll_table: &FSETable,
    ml_table: &FSETable,
    of_table: &FSETable,
) {
    encode_sequences_impl::<true>(nb_seq, seqs, writer, ll_table, ml_table, of_table);
}

/// Minimum sequence count for the combined arena path. The arena copies
/// only the live prefix of each table (the 64-code transition span and the
/// state table) and builds 64 row pointers per table, so blocks from the
/// small-payload band up use it; shorter blocks keep the stock loop.
const COMBINED_MIN_SEQ: usize = 64;

/// Whether the combined arena writer handles a block: it needs
/// [`COMBINED_MIN_SEQ`] sequences, and the widest merged payload (the three
/// table accuracy logs plus the block's max add width) must fit
/// `hot_push_raw`'s 56-bit capacity.
fn combined_eligible(nb_seq: usize, max_add_nb: u8, table_bits: usize) -> bool {
    nb_seq >= COMBINED_MIN_SEQ && max_add_nb as usize + table_bits <= 56
}

/// Sequence-section writer entry: blocks that pass [`combined_eligible`] take
/// the branchless combined arena writer, blocks above the sequence threshold
/// whose widest payload overflows the 56-bit accumulator take the combined
/// writer with a per-sequence width guard, and shorter blocks keep
/// [`encode_sequences`].
#[allow(clippy::too_many_arguments)]
fn encode_sequences_guarded(
    nb_seq: usize,
    seqs: &[crate::encoding::SeqWord],
    writer: &mut BitWriter<&mut Vec<u8>>,
    ll_table: &FSETable,
    ml_table: &FSETable,
    of_table: &FSETable,
    max_add_nb: u8,
) {
    if nb_seq < COMBINED_MIN_SEQ {
        encode_sequences(nb_seq, seqs, writer, ll_table, ml_table, of_table);
        return;
    }
    let table_bits =
        ll_table.acc_log() as usize + ml_table.acc_log() as usize + of_table.acc_log() as usize;
    let branchless = combined_eligible(nb_seq, max_add_nb, table_bits);
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        if std::is_x86_feature_detected!("bmi2") {
            // SAFETY: bmi2 was just detected at runtime.
            unsafe {
                if branchless {
                    encode_sequences_combined_bmi2(
                        nb_seq, seqs, writer, ll_table, ml_table, of_table,
                    );
                } else {
                    encode_sequences_combined_wide_bmi2(
                        nb_seq, seqs, writer, ll_table, ml_table, of_table,
                    );
                }
            }
            return;
        }
    }
    if branchless {
        encode_sequences_combined_impl::<false, false>(
            nb_seq, seqs, writer, ll_table, ml_table, of_table,
        );
    } else {
        encode_sequences_combined_impl::<false, true>(
            nb_seq, seqs, writer, ll_table, ml_table, of_table,
        );
    }
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "bmi2")]
unsafe fn encode_sequences_combined_bmi2(
    nb_seq: usize,
    seqs: &[crate::encoding::SeqWord],
    writer: &mut BitWriter<&mut Vec<u8>>,
    ll_table: &FSETable,
    ml_table: &FSETable,
    of_table: &FSETable,
) {
    encode_sequences_combined_impl::<true, false>(
        nb_seq, seqs, writer, ll_table, ml_table, of_table,
    );
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "bmi2")]
unsafe fn encode_sequences_combined_wide_bmi2(
    nb_seq: usize,
    seqs: &[crate::encoding::SeqWord],
    writer: &mut BitWriter<&mut Vec<u8>>,
    ll_table: &FSETable,
    ml_table: &FSETable,
    of_table: &FSETable,
) {
    encode_sequences_combined_impl::<true, true>(
        nb_seq, seqs, writer, ll_table, ml_table, of_table,
    );
}

/// Stack arena for the combined sequence writer: only the 64-code
/// transition span is ever indexed (the wire code spaces cap at LL 35, ML
/// 52 and OF 31), so each channel's transition array stays 64 slots wide;
/// the state tables sit behind them at a fixed stride.
#[repr(C)]
struct SequenceArena {
    tt_of: [u64; SEQ_CODE_SPACE],
    tt_ml: [u64; SEQ_CODE_SPACE],
    tt_ll: [u64; SEQ_CODE_SPACE],
    ptr_of: [*const u16; SEQ_CODE_SPACE],
    ptr_ml: [*const u16; SEQ_CODE_SPACE],
    ptr_ll: [*const u16; SEQ_CODE_SPACE],
    st_of: [u16; SEQ_ST_STRIDE],
    st_ml: [u16; SEQ_ST_STRIDE],
    st_ll: [u16; SEQ_ST_STRIDE],
}

/// State-table stride of one channel in [`SequenceArena`]; the sequence
/// tables cap at accuracy log 9 (512 states).
const SEQ_ST_STRIDE: usize = 512;

/// Byte offsets of the `SeqWord` fields the combined writer reads, pinned
/// so the loop's code-byte loads stay layout-exact.
const SEQ_ADD_OFF: usize = core::mem::offset_of!(crate::encoding::SeqWord, add);
const SEQ_CODES_OFF: usize = core::mem::offset_of!(crate::encoding::SeqWord, codes);
const SEQ_ADD_NB_OFF: usize = core::mem::offset_of!(crate::encoding::SeqWord, add_nb);
#[cfg(target_endian = "little")]
const SEQ_LL_CODE_BYTE: usize = 0;
#[cfg(target_endian = "big")]
const SEQ_LL_CODE_BYTE: usize = 3;
#[cfg(target_endian = "little")]
const SEQ_ML_CODE_BYTE: usize = 1;
#[cfg(target_endian = "big")]
const SEQ_ML_CODE_BYTE: usize = 2;
#[cfg(target_endian = "little")]
const SEQ_OF_CODE_BYTE: usize = 2;
#[cfg(target_endian = "big")]
const SEQ_OF_CODE_BYTE: usize = 1;
const _: () = {
    assert!(size_of::<crate::encoding::SeqWord>() == 16);
    assert!(SEQ_ADD_OFF == 0 && SEQ_CODES_OFF == 8 && SEQ_ADD_NB_OFF == 12);
};

/// Low 32 bits (`deltaNbBits`) of a transition-table entry. The narrow load
/// is little-endian only; big-endian reads the full entry.
#[inline(always)]
unsafe fn tt_delta_nb(tt: *const u64, code: usize) -> u32 {
    #[cfg(target_endian = "little")]
    // SAFETY: the caller indexes the copied 64-entry transition span.
    unsafe {
        tt.cast::<u8>().add(code * 8).cast::<u32>().read_unaligned()
    }
    #[cfg(target_endian = "big")]
    // SAFETY: the caller indexes the copied 64-entry transition span.
    unsafe {
        *tt.add(code) as u32
    }
}

/// Combined-push sequence writer for blocks whose widest add payload plus
/// the three tables' accuracy logs stays within the 56-bit accumulator
/// budget. One stack arena holds each table's 64-code transition span, a
/// per-code pointer to that symbol's state-table row and the state-table
/// prefix, so the loop's state chain goes straight from the shifted state
/// into the row load instead of adding the delta-find-state offset first.
#[inline(always)]
fn encode_sequences_combined_impl<const BMI2: bool, const WIDE: bool>(
    nb_seq: usize,
    seqs: &[crate::encoding::SeqWord],
    writer: &mut BitWriter<&mut Vec<u8>>,
    ll_table: &FSETable,
    ml_table: &FSETable,
    of_table: &FSETable,
) {
    let ll = ll_table.tab_parts();
    let ml = ml_table.tab_parts();
    let of = of_table.tab_parts();
    assert!(
        ll.st.len() <= SEQ_ST_STRIDE
            && ml.st.len() <= SEQ_ST_STRIDE
            && of.st.len() <= SEQ_ST_STRIDE
    );
    let mut arena = core::mem::MaybeUninit::<SequenceArena>::uninit();
    let ar = arena.as_mut_ptr();
    // SAFETY: `ar` points at the uninitialized arena; every field written
    // below is fully initialized before the loop reads it. The transition
    // prefix covers every wire code (LL <= 35, ML <= 52, OF <= 31 < 64).
    let (tt_of, tt_ml, tt_ll, ptr_of, ptr_ml, ptr_ll) = unsafe {
        let tt_of = core::ptr::addr_of_mut!((*ar).tt_of).cast::<u64>();
        let tt_ml = core::ptr::addr_of_mut!((*ar).tt_ml).cast::<u64>();
        let tt_ll = core::ptr::addr_of_mut!((*ar).tt_ll).cast::<u64>();
        core::ptr::copy_nonoverlapping(of.tt.as_ptr(), tt_of, SEQ_CODE_SPACE);
        core::ptr::copy_nonoverlapping(ml.tt.as_ptr(), tt_ml, SEQ_CODE_SPACE);
        core::ptr::copy_nonoverlapping(ll.tt.as_ptr(), tt_ll, SEQ_CODE_SPACE);
        let st_of = core::ptr::addr_of_mut!((*ar).st_of).cast::<u16>();
        let st_ml = core::ptr::addr_of_mut!((*ar).st_ml).cast::<u16>();
        let st_ll = core::ptr::addr_of_mut!((*ar).st_ll).cast::<u16>();
        core::ptr::copy_nonoverlapping(of.st.as_ptr(), st_of, of.st.len());
        core::ptr::copy_nonoverlapping(ml.st.as_ptr(), st_ml, ml.st.len());
        core::ptr::copy_nonoverlapping(ll.st.as_ptr(), st_ll, ll.st.len());
        let ptr_of = core::ptr::addr_of_mut!((*ar).ptr_of).cast::<*const u16>();
        let ptr_ml = core::ptr::addr_of_mut!((*ar).ptr_ml).cast::<*const u16>();
        let ptr_ll = core::ptr::addr_of_mut!((*ar).ptr_ll).cast::<*const u16>();
        let mut c = 0usize;
        while c < SEQ_CODE_SPACE {
            let t_of = *tt_of.add(c);
            let t_ml = *tt_ml.add(c);
            let t_ll = *tt_ll.add(c);
            ptr_of
                .add(c)
                .write(st_of.wrapping_offset((t_of >> 32) as i32 as isize));
            ptr_ml
                .add(c)
                .write(st_ml.wrapping_offset((t_ml >> 32) as i32 as isize));
            ptr_ll
                .add(c)
                .write(st_ll.wrapping_offset((t_ll >> 32) as i32 as isize));
            c += 1;
        }
        (tt_of, tt_ml, tt_ll, ptr_of, ptr_ml, ptr_ll)
    };

    let li = nb_seq - 1;
    let packed = seqs[li].codes;
    let ll_code = packed as u8;
    let ml_code = (packed >> 8) as u8;
    let of_code = (packed >> 16) as u8;
    let mut ll_state = ll_table.start_index(ll_code);
    let mut ml_state = ml_table.start_index(ml_code);
    let mut of_state = of_table.start_index(of_code);

    let ml_log = ml_table.table_size.ilog2() as usize;
    let of_log = of_table.table_size.ilog2() as usize;
    let ll_log = ll_table.table_size.ilog2() as usize;

    let mut hot = writer.hot();
    let (mut acc, mut bits, pos) = hot.enter();
    {
        hot.reserve(pos, nb_seq * 11 + 32);
        let base = hot.base();
        let sp = seqs.as_ptr();
        // SAFETY: `enter` reports the buffer's length as `pos`, so
        // `base + pos` stays inside the Vec's buffer.
        let mut cur = unsafe { base.add(pos) };
        // SAFETY: the guard bounds every add width with the table accuracy
        // logs, so every push below stays within `hot_push_raw`'s 56 bits.
        // The wide variant's initial add rides `push_add` because its width
        // can pass 56 bits on its own.
        unsafe {
            let w = &*sp.add(li);
            if WIDE {
                push_add(
                    &mut cur,
                    &mut acc,
                    &mut bits,
                    w.add,
                    w.add_nb as usize,
                    w.codes,
                );
            } else {
                hot_push_raw(&mut cur, &mut acc, &mut bits, w.add, w.add_nb as usize);
            }
        }

        if nb_seq > 1 {
            // SAFETY: `li` is the last sequence index, inside `seqs`.
            let mut p = unsafe { sp.add(li) };
            loop {
                // SAFETY: the loop runs from the last sequence down to the
                // first; p stays inside seqs. `tt_*` and `st_*` cover every
                // wire code and state row of the copied table prefixes.
                unsafe {
                    p = p.sub(1);
                    let bytes = p.cast::<u8>();
                    let add = *p.cast::<u64>();
                    let add_nb = *bytes.add(SEQ_ADD_NB_OFF) as usize;
                    let ll_code = *bytes.add(SEQ_CODES_OFF + SEQ_LL_CODE_BYTE) as usize;
                    let ml_code = *bytes.add(SEQ_CODES_OFF + SEQ_ML_CODE_BYTE) as usize;
                    let of_code = *bytes.add(SEQ_CODES_OFF + SEQ_OF_CODE_BYTE) as usize;
                    debug_assert!(of_state < 2 * of_table.table_size as u32);
                    debug_assert!(ml_state < 2 * ml_table.table_size as u32);
                    debug_assert!(ll_state < 2 * ll_table.table_size as u32);

                    // OF transition.
                    let of_dnb = tt_delta_nb(tt_of, of_code);
                    let of_nb = of_state.wrapping_add(of_dnb) >> 16;
                    let of_diff = low_bits::<BMI2>(of_state, of_nb);
                    let row_of = *ptr_of.add(of_code);
                    of_state = *row_of.wrapping_add((of_state >> of_nb) as usize) as u32;
                    let mut trans = of_diff as u64;
                    let mut trans_nb = of_nb;

                    // ML transition.
                    let ml_dnb = tt_delta_nb(tt_ml, ml_code);
                    let ml_nb = ml_state.wrapping_add(ml_dnb) >> 16;
                    let ml_diff = low_bits::<BMI2>(ml_state, ml_nb);
                    let row_ml = *ptr_ml.add(ml_code);
                    ml_state = *row_ml.wrapping_add((ml_state >> ml_nb) as usize) as u32;
                    trans |= (ml_diff as u64) << trans_nb;
                    trans_nb += ml_nb;

                    // LL transition.
                    let ll_dnb = tt_delta_nb(tt_ll, ll_code);
                    let ll_nb = ll_state.wrapping_add(ll_dnb) >> 16;
                    let ll_diff = low_bits::<BMI2>(ll_state, ll_nb);
                    let row_ll = *ptr_ll.add(ll_code);
                    ll_state = *row_ll.wrapping_add((ll_state >> ll_nb) as usize) as u32;
                    trans |= (ll_diff as u64) << trans_nb;
                    trans_nb += ll_nb;

                    let trans_nb = trans_nb as usize;
                    if !WIDE || trans_nb + add_nb <= 56 {
                        hot_push_raw(
                            &mut cur,
                            &mut acc,
                            &mut bits,
                            trans | (add << trans_nb),
                            trans_nb + add_nb,
                        );
                    } else {
                        let packed =
                            ll_code as u32 | (ml_code as u32) << 8 | (of_code as u32) << 16;
                        hot_push_raw(&mut cur, &mut acc, &mut bits, trans, trans_nb);
                        push_add(&mut cur, &mut acc, &mut bits, add, add_nb, packed);
                    }
                }
                if p == sp {
                    break;
                }
            }
        }
        // SAFETY: cur advanced only over reserved bytes; the offset stays
        // in the buffer.
        let pos = unsafe { cur.offset_from(base) } as usize;
        hot.publish(acc, bits, pos);
    }

    writer.write_bits((ml_state & ((1 << ml_log) - 1)) as u64, ml_log);
    writer.write_bits((of_state & ((1 << of_log) - 1)) as u64, of_log);
    writer.write_bits((ll_state & ((1 << ll_log) - 1)) as u64, ll_log);

    let bits_to_fill = writer.misaligned();
    if bits_to_fill == 0 {
        writer.write_bits(1u32, 8);
    } else {
        writer.write_bits(1u32, bits_to_fill);
    }
}

/// `state & ((1 << nb) - 1)` in one instruction on the BMI2 instantiation.
#[inline(always)]
fn low_bits<const BMI2: bool>(state: u32, nb: u32) -> u32 {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    if BMI2 {
        // SAFETY: the BMI2 instantiation runs under the caller's detected
        // bmi2 target feature; nb <= 12 stays in the masked range.
        return unsafe { core::arch::x86_64::_bzhi_u32(state, nb) };
    }
    state & ((1 << nb) - 1)
}

#[inline(always)]
fn encode_sequences_impl<const BMI2: bool>(
    nb_seq: usize,
    seqs: &[crate::encoding::SeqWord],
    writer: &mut BitWriter<&mut Vec<u8>>,
    ll_table: &FSETable,
    ml_table: &FSETable,
    of_table: &FSETable,
) {
    // The codes and pre-merged add-bit payloads arrive precomputed. The
    // tANS transitions run in libzstd's arithmetic form (see `FSETable`'s
    // `tab`): per channel one u64 tt entry yields the emitted bit count and
    // the state-table index, the u16 state table holds the biased next
    // states (`table_size + index`), and the emitted value is the biased
    // state's low `nb` bits — no materialized transition matrix, no
    // per-block row-pointer setup, and both tables are L1-resident.
    let ll = ll_table.tab_parts();
    let ml = ml_table.tab_parts();
    let of = of_table.tab_parts();

    let li = nb_seq - 1;
    let packed = seqs[li].codes;
    let ll_code = packed as u8;
    let ml_code = (packed >> 8) as u8;
    let of_code = (packed >> 16) as u8;
    let mut ll_state = ll_table.start_index(ll_code);
    let mut ml_state = ml_table.start_index(ml_code);
    let mut of_state = of_table.start_index(of_code);

    let ml_log = ml_table.table_size.ilog2() as usize;
    let of_log = of_table.table_size.ilog2() as usize;
    let ll_log = ll_table.table_size.ilog2() as usize;

    // The accumulator stays in locals for the whole loop; routing the two
    // per-sequence writes through the writer used to reload and store its
    // fields each time. Flushes leave fewer than eight bits pending, so
    // neither push (≤36 transition bits, ≤58 add bits) can overflow.
    let mut hot = writer.hot();
    let (mut acc, mut bits, pos) = hot.enter();
    {
        // One reserve covers the whole loop: the last sequence adds ≤58
        // bits, every earlier one ≤94 (36 transition + 58 add), and each
        // flush stores eight bytes at the running position — the per-push
        // capacity probe (a Vec field load plus branch per sequence) goes
        // away. The seqs/table accesses move to raw pointers for the same
        // reason (the slice fields rode the stack through every iteration).
        // The per-sequence estimate stays 11 bytes: payloads past 88 bits
        // need ll + ml ≥ 16387 of block content (the width-26 literal/match
        // bases at 8192 + 8195), so at most seven land in one block and the
        // +32-byte slack covers their excess.
        hot.reserve(pos, nb_seq * 11 + 32);
        let base = hot.base();
        let sp = seqs.as_ptr();
        // The output cursor carries `base + pos` in ONE register: keeping
        // `pos` as an index forced the loop to reload `base` from its stack
        // slot every sequence (register pressure) and pay the add in the
        // store's addressing anyway. The loop below also terminates on the
        // SeqWord cursor instead of a counter, so no index stays live.
        // SAFETY: `enter` reports the buffer's length as `pos`, so
        // `base + pos` stays inside the Vec's buffer.
        let mut cur = unsafe { base.add(pos) };
        // SAFETY: the reserve above covers every flush store (≤ nb_seq*11+8
        // bytes past the entry position, with ≤16 bytes of store overshoot).
        // The seqs reads stay below nb_seq; the tt reads index a 256-entry
        // array with a u8, and the state-table reads stay inside each
        // table's row by construction (states cycle below 2*table_size and
        // deltaFindState lands the index in the code's own row).
        unsafe {
            let w = &*sp.add(li);
            push_add(
                &mut cur,
                &mut acc,
                &mut bits,
                w.add,
                w.add_nb as usize,
                w.codes,
            );
        }

        // encode backwards so the decoder reads the first sequence first
        if nb_seq > 1 {
            // SAFETY: `li` is the last sequence index, inside `seqs`.
            let mut p = unsafe { sp.add(li) };
            loop {
                // SAFETY: the loop runs from the last sequence down to the
                // first; p stays inside seqs.
                let (add, add_nb, packed, t_of, t_ml, t_ll) = unsafe {
                    p = p.sub(1);
                    let w = p.read();
                    let packed = w.codes;
                    (
                        w.add,
                        w.add_nb as usize,
                        packed,
                        *of.tt.get_unchecked((packed >> 16) as u8 as usize),
                        *ml.tt.get_unchecked((packed >> 8) as u8 as usize),
                        *ll.tt.get_unchecked(packed as u8 as usize),
                    )
                };
                debug_assert!(of_state < 2 * of_table.table_size as u32);
                debug_assert!(ml_state < 2 * ml_table.table_size as u32);
                debug_assert!(ll_state < 2 * ll_table.table_size as u32);

                // One arithmetic step per channel: the biased state's low
                // `nb` bits are the emitted value (the run baseline is a
                // multiple of the run width), and `(state >> nb) +
                // deltaFindState` indexes the symbol's state-table row.
                let of_nb = of_state.wrapping_add(t_of as u32) >> 16;
                let ml_nb = ml_state.wrapping_add(t_ml as u32) >> 16;
                let ll_nb = ll_state.wrapping_add(t_ll as u32) >> 16;
                let of_diff = low_bits::<BMI2>(of_state, of_nb);
                let ml_diff = low_bits::<BMI2>(ml_state, ml_nb);
                let ll_diff = low_bits::<BMI2>(ll_state, ll_nb);
                // SAFETY: the tt entries hold deltaFindState in their high
                // half; the index lands in the code's own state-table row.
                unsafe {
                    of_state = *of.st.get_unchecked(
                        (of_state >> of_nb).wrapping_add((t_of >> 32) as u32) as usize,
                    ) as u32;
                    ml_state = *ml.st.get_unchecked(
                        (ml_state >> ml_nb).wrapping_add((t_ml >> 32) as u32) as usize,
                    ) as u32;
                    ll_state = *ll.st.get_unchecked(
                        (ll_state >> ll_nb).wrapping_add((t_ll >> 32) as u32) as usize,
                    ) as u32;
                }

                // The three state-transition bit groups (max 12 bits each:
                // nb <= acc_log <= 12) fit a single u64 write; concatenating
                // them keeps the writer's hot path.
                let trans = of_diff as u64
                    | (ml_diff as u64) << of_nb
                    | (ll_diff as u64) << (of_nb + ml_nb);

                // Transition bits then add bits are adjacent in the stream;
                // one combined push keeps the writer's flush path once per
                // sequence whenever the payload fits the accumulator. The 56
                // cap keeps a post-flush (bits < 8) accumulator from dropping
                // payload; wider pairs fall back to two pushes of the same
                // bits, and an add past the cap itself splits per field
                // (see [`push_add`]).
                let trans_nb = (of_nb + ml_nb + ll_nb) as usize;
                // SAFETY: the upfront reserve covers the stores (see above).
                unsafe {
                    if trans_nb + add_nb <= 56 {
                        hot_push_raw(
                            &mut cur,
                            &mut acc,
                            &mut bits,
                            trans | (add << trans_nb),
                            trans_nb + add_nb,
                        );
                    } else {
                        hot_push_raw(&mut cur, &mut acc, &mut bits, trans, trans_nb);
                        push_add(&mut cur, &mut acc, &mut bits, add, add_nb, packed);
                    }
                }
                if p == sp {
                    break;
                }
            }
        }
        // SAFETY: cur advanced only over reserved bytes; the offset stays
        // in the buffer.
        let pos = unsafe { cur.offset_from(base) } as usize;
        hot.publish(acc, bits, pos);
    }

    // The final states are written unbiased (the low acc_log bits of the
    // biased values are exactly the indices).
    writer.write_bits((ml_state & ((1 << ml_log) - 1)) as u64, ml_log);
    writer.write_bits((of_state & ((1 << of_log) - 1)) as u64, of_log);
    writer.write_bits((ll_state & ((1 << ll_log) - 1)) as u64, ll_log);

    let bits_to_fill = writer.misaligned();
    if bits_to_fill == 0 {
        writer.write_bits(1u32, 8);
    } else {
        writer.write_bits(1u32, bits_to_fill);
    }
}

/// Append the low `nb` bits of `v` to a hot accumulator, unconditionally
/// flushing the whole pending bytes with one unaligned u64 store first —
/// libzstd's BIT_flushBits discipline. The conditional headroom check was
/// the single largest mispredicted branch of json.fastest (~18% of
/// misses); the unconditional flush trades it for a predictable
/// store-shift-or chain. The flush leaves `bits < 8`, so any `nb <= 56`
/// keeps the accumulator below 64 and the shift cannot drop payload. The
/// store may write stale bytes past the semantic end; later stores
/// overwrite them or `set_len` cuts them. The capacity for every store is
/// reserved once by the caller (see `encode_sequences`).
#[inline(always)]
unsafe fn hot_push_raw(cur: &mut *mut u8, acc: &mut u64, bits: &mut usize, v: u64, nb: usize) {
    debug_assert!(nb <= 56, "hot_push_raw payload over the 56-bit capacity");
    let k = *bits / 8;
    // SAFETY: the caller's reserve covers the store; bytes past the
    // semantic end are overwritten by later stores or cut by set_len.
    unsafe {
        (*cur).cast::<u64>().write_unaligned(acc.to_le());
        *cur = (*cur).add(k);
    }
    *acc >>= 8 * k;
    *bits -= 8 * k;
    *acc |= v << *bits;
    *bits += nb;
}

/// Push one sequence's merged add payload, splitting per field when the
/// merged width exceeds `hot_push_raw`'s 56-bit capacity. The payload
/// layout is `la | ma << ln | oa << (ln + mn)` (see `pack_seq`); the
/// per-field widths recover from the code bytes — LL and ML from
/// `LL_META`/`ML_META`, the offset's from the code itself (the wire
/// value's log2). The split pushes emit the same bits in the same order,
/// low field first, so every merged-width payload stays byte-identical.
#[inline(always)]
unsafe fn push_add(
    cur: &mut *mut u8,
    acc: &mut u64,
    bits: &mut usize,
    add: u64,
    add_nb: usize,
    codes: u32,
) {
    if add_nb <= 56 {
        // SAFETY: the caller's reserve covers the store; nb <= 56.
        unsafe { hot_push_raw(cur, acc, bits, add, add_nb) };
        return;
    }
    let ln = LL_META[codes as u8 as usize].1 as usize;
    let mn = ML_META[(codes >> 8) as u8 as usize].1 as usize;
    // The offset code is its own add-bit count.
    let on = (codes >> 16) as u8 as usize;
    // SAFETY: every field width is at most 27, and the caller's reserve
    // covers the stores (see `encode_sequences`).
    unsafe {
        hot_push_raw(cur, acc, bits, add & ((1 << ln) - 1), ln);
        hot_push_raw(cur, acc, bits, (add >> ln) & ((1 << mn) - 1), mn);
        hot_push_raw(cur, acc, bits, add >> (ln + mn), on);
    }
}

fn encode_seqnum(seqnum: usize, writer: &mut BitWriter<impl AsMut<Vec<u8>>>) {
    const UPPER_LIMIT: usize = 0xffff + 0x7f00;
    match seqnum {
        1..=127 => writer.write_bits(seqnum as u32, 8),
        // The two-byte form's high byte is `(n >> 8) | 0x80`, which reaches
        // 0xFF — the long-form marker — at n = 0x7F00, so those counts must
        // take the long form or every parser reframes the section.
        128..0x7f00 => {
            let upper = ((seqnum >> 8) | 0x80) as u8;
            let lower = seqnum as u8;
            writer.write_bits(upper, 8);
            writer.write_bits(lower, 8);
        },
        0x7f00..=UPPER_LIMIT => {
            // The 16-bit payload behind the 0xFF marker is little-endian
            // (`b1 + (b2 << 8)`, unlike the two-byte form's high-bits-first
            // layout), so the low byte goes out first.
            let encode = seqnum - 0x7f00;
            writer.write_bits(255u8, 8);
            writer.write_bits(encode as u8, 8);
            writer.write_bits((encode >> 8) as u8, 8);
        },
        _ => unreachable!(),
    }
}

/// Raw literals (`Literals_Block_Type 0`); the size-format ladder mirrors
/// libzstd's `ZSTD_noCompressLiterals` (`flSize = 1 + (size>31) + (size>4095)`)
/// — the smallest form spends a single size-format bit so the 5-bit size
/// fills out the first header byte.
fn raw_literals(literals: &[u8], writer: &mut BitWriter<&mut Vec<u8>>) {
    writer.write_bits(0u8, 2);
    match literals.len() {
        0..=31 => {
            writer.write_bits(0u8, 1);
            writer.write_bits(literals.len() as u32, 5);
        },
        32..=4095 => {
            writer.write_bits(0b01u8, 2);
            writer.write_bits(literals.len() as u32, 12);
        },
        _ => {
            writer.write_bits(0b11u8, 2);
            writer.write_bits(literals.len() as u32, 20);
        },
    }
    writer.append_bytes(literals);
}

/// Uniform literals encode as one header plus a single content byte
/// (Literals_Block_Type 1); the size formats mirror the raw literals ones
/// (the smallest form spends a single size-format bit so the 5-bit size
/// fills out the first header byte).
fn rle_literals(literals: &[u8], writer: &mut BitWriter<&mut Vec<u8>>) {
    writer.write_bits(1u8, 2);
    match literals.len() {
        0..=31 => {
            writer.write_bits(0u8, 1);
            writer.write_bits(literals.len() as u32, 5);
        },
        32..=4095 => {
            writer.write_bits(0b01u8, 2);
            writer.write_bits(literals.len() as u32, 12);
        },
        _ => {
            writer.write_bits(0b11u8, 2);
            writer.write_bits(literals.len() as u32, 20);
        },
    }
    writer.write_bits(literals[0], 8);
}

/// log2 for the entropy bound and repeat-table costs; shared approximation
/// (see [`approx_log2`]).
#[inline(always)]
pub(super) fn entropy_log2(x: f64) -> f64 {
    approx_log2(x)
}

/// Exact literal histogram. Blocks whose alphabet stays within sixteen
/// symbols run an AVX-512 kernel (sixteen per-slot mask compares plus
/// popcounts per 64 bytes, coverage-checked through a 256-entry membership
/// LUT); anything wider falls back to the four-lane scalar pass keyed by
/// position mod 4, whose sub-histograms keep concurrent increments in
/// different cache lines. Returns the highest symbol with a nonzero count.
pub(super) fn histogram_literals(literals: &[u8], counts: &mut [usize; 256]) -> usize {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        use crate::common::simd::{self, SimdTier};
        let wide_ok = simd::allows(SimdTier::Avx512)
            && std::is_x86_feature_detected!("avx512bw")
            && std::is_x86_feature_detected!("avx512vbmi")
            && std::is_x86_feature_detected!("popcnt");
        let avx2_ok = !wide_ok
            && simd::allows(SimdTier::Avx2)
            && std::is_x86_feature_detected!("avx2")
            && std::is_x86_feature_detected!("popcnt");
        // The small-alphabet kernel pays a fixed setup and slot-compare
        // pass per chunk; short literal runs are cheaper in the scalar
        // pass even when their alphabet fits.
        const AVX_HIST_MIN: usize = 512;
        if literals.len() >= AVX_HIST_MIN && wide_ok {
            // SAFETY: the features were just detected; every access stays
            // inside `literals` (the loop guards i + 64 <= len).
            if let Some(max) = unsafe { histogram_small_alpha_avx512(literals, counts) } {
                return max;
            }
        } else if literals.len() >= AVX_HIST_MIN && avx2_ok {
            // SAFETY: same bound discipline; the kernel leaves `counts`
            // untouched on a too-wide alphabet.
            if let Some(max) = unsafe { histogram_small_alpha_avx2(literals, counts) } {
                return max;
            }
        }
    }
    // Small literal runs fill the caller's zeroed histogram directly: the
    // four-lane sub-histograms cost 8 KB of zeroing plus the 256-entry merge,
    // which outweighs their store-forward relief below this cutoff.
    if literals.len() <= 4096 {
        for &b in literals {
            counts[b as usize] += 1;
        }
    } else {
        let mut c0 = [0usize; 256];
        let mut c1 = [0usize; 256];
        let mut c2 = [0usize; 256];
        let mut c3 = [0usize; 256];
        let (chunks, remainder) = literals.as_chunks::<4>();
        for chunk in chunks {
            c0[chunk[0] as usize] += 1;
            c1[chunk[1] as usize] += 1;
            c2[chunk[2] as usize] += 1;
            c3[chunk[3] as usize] += 1;
        }
        for &b in remainder {
            c0[b as usize] += 1;
        }
        for i in 0..256 {
            counts[i] = c0[i] + c1[i] + c2[i] + c3[i];
        }
    }
    let mut max_symbol = 255;
    while counts[max_symbol] == 0 {
        max_symbol -= 1;
    }
    max_symbol
}

/// AVX-512 histogram for at-most-16-symbol alphabets. The slot set grows
/// from uncovered bytes (cold scalar absorb); a seventeenth distinct symbol
/// aborts with `None` and leaves `counts` untouched for the scalar fallback.
/// Published counts are exact, so the block encode is byte-identical to the
/// scalar path.
// SIMD kernel: single-letter names track lane-parallel vectors (v0..v3 are
// four 64-byte loads); longer names would obscure the lane symmetry.
#[allow(clippy::many_single_char_names)]
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512bw,avx512vbmi,popcnt")]
unsafe fn histogram_small_alpha_avx512(
    literals: &[u8],
    counts: &mut [usize; 256],
) -> Option<usize> {
    // SAFETY: AVX-512 intrinsics only; the fn's `target_feature` attribute
    // guarantees the CPU support every call below needs.
    unsafe {
        use core::arch::x86_64::*;

        let mut slots = [0u8; 16];
        let mut nslots = 0usize;
        // 0 marks a byte not yet assigned a slot; `slot + 1` encodes the
        // slot, so the same table doubles as the vector membership LUT
        // (covered bytes are nonzero, uncovered zero).
        let mut slot_of = [0u8; 256];
        let mut acc = [0u32; 16];

        let mask7f = _mm512_set1_epi8(0x7f);
        let zero = _mm512_setzero_si512();
        let load_lut = |lut: &[u8; 256]| {
            (
                _mm512_loadu_si512(lut.as_ptr().cast()),
                _mm512_loadu_si512(lut.as_ptr().add(64).cast()),
                _mm512_loadu_si512(lut.as_ptr().add(128).cast()),
                _mm512_loadu_si512(lut.as_ptr().add(192).cast()),
            )
        };
        let (mut lut01, mut lut01b, mut lut23, mut lut23b) = load_lut(&slot_of);

        let mut i = 0usize;
        while i + 64 <= literals.len() {
            // Steady state: sixteen established slots. Fixed-bound slot loop in
            // four-chunk batches amortizes the symbol broadcasts, and full
            // coverage reduces to the popcount sum: every byte matches at most
            // one slot (the slots are distinct), so a sum below 256 means a
            // seventeenth symbol — bail for the scalar fallback.
            if nslots == 16 && i + 256 <= literals.len() {
                while i + 256 <= literals.len() {
                    // SAFETY: guarded by the loop condition.
                    let a = _mm512_loadu_si512(literals.as_ptr().add(i).cast());
                    let b = _mm512_loadu_si512(literals.as_ptr().add(i + 64).cast());
                    let c = _mm512_loadu_si512(literals.as_ptr().add(i + 128).cast());
                    let d = _mm512_loadu_si512(literals.as_ptr().add(i + 192).cast());
                    let mut covered = 0u32;
                    for s in 0..16 {
                        let sym = _mm512_set1_epi8(slots[s] as i8);
                        let n = _mm512_cmpeq_epi8_mask(a, sym).count_ones()
                            + _mm512_cmpeq_epi8_mask(b, sym).count_ones()
                            + _mm512_cmpeq_epi8_mask(c, sym).count_ones()
                            + _mm512_cmpeq_epi8_mask(d, sym).count_ones();
                        covered += n;
                        acc[s] += n;
                    }
                    if covered != 256 {
                        return None;
                    }
                    i += 256;
                }
                continue;
            }
            // SAFETY: the loop guard bounds this 64-byte load.
            let v = _mm512_loadu_si512(literals.as_ptr().add(i).cast());
            // 256-entry byte LUT through a permute pair: zero entries are
            // bytes not yet covered by a slot.
            let lo7 = _mm512_and_si512(v, mask7f);
            let lutv = _mm512_mask_blend_epi8(
                _mm512_movepi8_mask(v),
                _mm512_permutex2var_epi8(lut01, lo7, lut01b),
                _mm512_permutex2var_epi8(lut23, lo7, lut23b),
            );
            if _mm512_cmpeq_epi8_mask(lutv, zero) == 0 {
                for s in 0..nslots {
                    let m = _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(slots[s] as i8));
                    acc[s] += m.count_ones();
                }
            } else {
                // Absorb the chunk by hand, growing the slot set from its
                // novel bytes: the slot table indexes `acc` directly, so no
                // per-byte slot search runs.
                for j in 0..64 {
                    let b = literals[i + j];
                    let code = slot_of[b as usize];
                    if code == 0 {
                        if nslots == 16 {
                            return None;
                        }
                        slot_of[b as usize] = (nslots + 1) as u8;
                        slots[nslots] = b;
                        acc[nslots] = 1;
                        nslots += 1;
                    } else {
                        acc[(code - 1) as usize] += 1;
                    }
                }
                (lut01, lut01b, lut23, lut23b) = load_lut(&slot_of);
            }
            i += 64;
        }
        for &b in &literals[i..] {
            let code = slot_of[b as usize];
            if code == 0 {
                if nslots == 16 {
                    return None;
                }
                slot_of[b as usize] = (nslots + 1) as u8;
                slots[nslots] = b;
                acc[nslots] = 1;
                nslots += 1;
            } else {
                acc[(code - 1) as usize] += 1;
            }
        }
        let mut max_symbol = 0usize;
        for s in 0..nslots {
            counts[slots[s] as usize] = acc[s] as usize;
            max_symbol = max_symbol.max(slots[s] as usize);
        }
        Some(max_symbol)
    }
}

/// AVX2 histogram for at-most-16-symbol alphabets: the steady state runs
/// `nslots` per-slot `vpcmpeqb` + mask popcounts over two 32-byte vectors
/// per step; the per-slot counts commit only when their sum is exactly
/// 64 (slots are distinct, so each byte matches at most one — a
/// shortfall proves a byte no slot owns), otherwise the chunk absorbs
/// scalar and grows the slot set — the AVX-512 kernel's permute-LUT
/// novel-byte test replaced by the compare sum itself. Published counts
/// are exact, so the block encode is byte-identical to the scalar path.
// SAFETY: caller checks the features.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx2,popcnt")]
unsafe fn histogram_small_alpha_avx2(literals: &[u8], counts: &mut [usize; 256]) -> Option<usize> {
    use core::arch::x86_64::*;
    let mut slots = [0u8; 16];
    let mut nslots = 0usize;
    let mut acc = [0u32; 16];
    let mut i = 0usize;
    // SAFETY: AVX2 intrinsics only; the fn's `target_feature` attribute
    // guarantees the CPU support every call below needs.
    unsafe {
        while i + 64 <= literals.len() {
            // SAFETY: the loop guard bounds both 32-byte loads.
            let a = _mm256_loadu_si256(literals.as_ptr().add(i).cast());
            let b = _mm256_loadu_si256(literals.as_ptr().add(i + 32).cast());
            // Per-slot counts stage in `step` and commit only when the
            // coverage sum proves every byte owned: a failed check means
            // a novel byte, and the scalar absorb below recounts the
            // whole chunk — committing the vector counts too would
            // double them.
            let mut step = [0u32; 16];
            let mut covered = 0u32;
            for s in 0..nslots {
                let sym = _mm256_set1_epi8(slots[s] as i8);
                let n = _mm256_movemask_epi8(_mm256_cmpeq_epi8(a, sym)).count_ones()
                    + _mm256_movemask_epi8(_mm256_cmpeq_epi8(b, sym)).count_ones();
                step[s] = n;
                covered += n;
            }
            if covered == 64 {
                for s in 0..nslots {
                    acc[s] += step[s];
                }
            } else {
                // Absorb by hand, growing the slot set from novel bytes;
                // a seventeenth distinct symbol aborts with `None`.
                for j in 0..64 {
                    let byte = literals[i + j];
                    if let Some(slot) = slots[..nslots].iter().position(|&s| s == byte) {
                        acc[slot] += 1;
                    } else {
                        if nslots == 16 {
                            return None;
                        }
                        slots[nslots] = byte;
                        acc[nslots] = 1;
                        nslots += 1;
                    }
                }
            }
            i += 64;
        }
        for &byte in &literals[i..] {
            if let Some(slot) = slots[..nslots].iter().position(|&s| s == byte) {
                acc[slot] += 1;
            } else {
                if nslots == 16 {
                    return None;
                }
                slots[nslots] = byte;
                acc[nslots] = 1;
                nslots += 1;
            }
        }
        let mut max_symbol = 0usize;
        for s in 0..nslots {
            counts[slots[s] as usize] = acc[s] as usize;
            max_symbol = max_symbol.max(slots[s] as usize);
        }
        Some(max_symbol)
    }
}

/// Strided entropy gate before the exact histogram: one sampled count per
/// `stride` bytes decides incompressibility at a fraction of the full pass.
/// Blocks below the stride cutoff go straight to the exact path (sampling
/// them would be the same pass). The distinct-symbol prescreen skips the
/// estimate for small alphabets (an alphabet wider than 208 symbols is
/// necessary to reach the reject floor, and the prescreen only ever defers
/// to the exact path); the estimate itself carries the Miller-Madow bias
/// correction plus a noise margin, so only literals within ~2% of raw size
/// can encode larger than before. Passing sets `gate_hold` so the next
/// block skips the sample; rejecting leaves it, exactly like the inline
/// path did.
fn sampled_gate_rejects(literals: &[u8], gate_hold: &mut bool, dict_seeded: bool) -> bool {
    if !*gate_hold {
        let total = literals.len();
        if total >= 8192 {
            let stride = total >> 10;
            let mut sample = [0u32; 256];
            let mut distinct = 0usize;
            let mut n = 0usize;
            let mut i = 0;
            while i < total {
                let c = &mut sample[literals[i] as usize];
                if *c == 0 {
                    distinct += 1;
                }
                *c += 1;
                n += 1;
                i += stride;
            }
            if distinct > 208 {
                let total_f = n as f64;
                let mut entropy_bits = 0.0f64;
                for &c in &sample {
                    if c > 0 {
                        entropy_bits -= c as f64 * entropy_log2(c as f64 / total_f);
                    }
                }
                let bits_per_byte = entropy_bits / total_f
                    + (distinct as f64 - 1.0) * 0.7213_4752_0559_1157 / total_f;
                // Margins mirror the exact gate's: a ~160-byte worst-case
                // weight description plus ~2% stream overhead (the old
                // +256B/+8% wrongly raw-ed compressible small-literal
                // blocks; sub-4KiB json paid a constant ~35% size tax
                // against libzstd).
                // A dictionary-seeded stream's candidate is treeless: no
                // table description rides in front of it, so the flat
                // description weight drops out of the reject floor
                // (libzstd has no such pre-gate there — it compresses with
                // the old table and compares exact sizes).
                let description = if dict_seeded {
                    0.0
                } else {
                    160.0
                };
                if bits_per_byte + description / total as f64 + 0.02 + 0.12 >= 8.0 {
                    return true;
                }
            }
        }
    }
    // The exact bound below passed for this block's literals: keep skipping
    // the gate until a block fails it (or the frame resets the scratch).
    *gate_hold = true;
    false
}

/// How one block's literals went out. `Treeless` reuses the caller's
/// remembered Huffman table (nothing to adopt); `NewTable` carries the
/// freshly built table for the caller to remember; `Raw` means the raw
/// literals form won (the entropy-bound rejects or the size comparison).
// Returned by value into the pooled encoder state; boxing would add a
// per-block allocation.
#[allow(clippy::large_enum_variant)]
enum LitOutcome {
    Raw,
    Treeless,
    NewTable(huff0_encoder::HuffmanTable),
}

/// Lower bound on the serialized weight-description length for an `n`-symbol
/// alphabet. `write_weights_desc_scratch` writes `n - 1` weights: the raw
/// form spends a header byte plus the 4-bit pairs, and the FSE form spends
/// a length byte plus a non-empty stream.
fn literal_desc_min(n: usize) -> usize {
    let weights = n.saturating_sub(1);
    if weights < 4 {
        1 + weights.div_ceil(2)
    } else if weights <= 128 {
        3
    } else {
        1
    }
}
/// Whether the previous Huffman table provably wins this block's literals,
/// and the weight-stream description floor when one was computed (0 when the
/// cheap bound or the raw-form skip decided without it). Outlined from
/// [`compress_literals`] so the first-block and plain paths keep their shape.
#[cold]
#[inline(never)]
fn literal_reuse_decision(
    old_cost: usize,
    new_cost: usize,
    n: usize,
    lit_len: usize,
    huff: &mut huff0_encoder::HuffScratch,
) -> (bool, usize) {
    // The last symbol's weight is derived on the wire, so the serialized
    // stream carries `weights_len = n - 1` weights: the raw 4-bit form is
    // exactly `1 + ceil(weights_len / 2)` bytes, and the FSE form adds a
    // length byte to a stream of at least two bytes; past 128 weights only
    // the FSE form exists, where one byte is the safe floor.
    let weights_len = n - 1;
    let raw_desc_len = 1 + weights_len.div_ceil(2);
    let desc_min = literal_desc_min(n);
    if old_cost <= new_cost.saturating_add(desc_min) || lit_len <= desc_min + 12 {
        return (true, 0);
    }
    // The two cheap clauses only cover three bytes. Larger alphabets whose
    // previous table is close to the fresh cost get a weight-stream lower
    // bound: it charges the exact FSE table description and each stepped
    // symbol's minimum transition width, so it proves reuse without
    // serializing the description. Skipped when the previous table loses by
    // more than the raw form's length, where serialization runs anyway (the
    // fresh table wins and its description goes on the wire).
    if (64..=128).contains(&weights_len) {
        let diff = old_cost.saturating_sub(new_cost);
        if diff <= raw_desc_len || lit_len <= raw_desc_len + 12 {
            let floor = huff0_encoder::desc_length_floor(n, huff);
            if diff <= floor || lit_len <= floor + 12 {
                return (true, floor);
            }
            return (false, floor);
        }
    }
    (false, 0)
}

fn compress_literals(
    literals: &[u8],
    last_table: Option<&huff0_encoder::HuffmanTable>,
    dict_seeded: bool,
    lit_streams: LitStreams,
    writer: &mut BitWriter<&mut Vec<u8>>,
    gate_hold: &mut bool,
    fse: &mut FseBuildScratch,
    huff: &mut huff0_encoder::HuffScratch,
) -> LitOutcome {
    let reset_idx = writer.index();

    if sampled_gate_rejects(literals, gate_hold, dict_seeded) {
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitSecRaw,
            1,
        );
        raw_literals(literals, writer);
        return LitOutcome::Raw;
    }

    // One histogram feeds both the entropy-bound reject and the table build:
    // literals used to be scanned twice, once per consumer.
    let mut counts = [0usize; 256];
    #[cfg(feature = "scan_census")]
    crate::encoding::match_generator::census::add(
        crate::encoding::match_generator::census::Ev::LitHistBytes,
        literals.len() as u64,
    );
    let max_symbol = histogram_literals(literals, &mut counts);

    // Cheap reject for near-incompressible literals (libzstd's
    // suspectUncompressible idea): building the tree, describing it and
    // running the four streams costs most of the literals section, so when
    // even the entropy bound cannot beat the raw copy by a margin, emit raw
    // right away instead of encoding and throwing the result away.
    {
        let total = literals.len() as f64;
        // The flat description weight only prices a fresh table; with a
        // dictionary-seeded table the leading candidate is treeless (no
        // description on the wire), and the treeless-vs-fresh comparison
        // below plus the encoded-vs-raw size check bound the cost of
        // trying. Charging the description anyway rejected every small
        // literals block on dict frames (libzstd treeless-compressed them).
        let description = if dict_seeded {
            0.0
        } else {
            160.0
        };
        // Entropy over k distinct symbols never exceeds total * log2(k), so
        // when even that bound cannot reach the reject floor the exact
        // Shannon sum's verdict is already decided and its libm log2 loop
        // (a per-block fixed cost on every compressible-literals block) is
        // wasted work. Decision-exact: the exact sum is <= the bound in
        // real arithmetic, and the nearest integer-k bound clears or misses
        // the floor by >= ~1e-3 * total while f64 rounding moves either
        // side by <= ~1e-12 * total. The distinct-symbol scan starts from
        // the alphabet's possible maximum: a dictionary-seeded block with
        // at most 252 candidate symbols (log2(252) + 0.02 < 8) cannot reach
        // the floor at any distinct count, and the scan drops out.
        let max_distinct = max_symbol + 1;
        let bound_reaches = if dict_seeded && max_distinct <= 252 {
            false
        } else {
            total * entropy_log2(max_distinct as f64) + description + total * 0.02 >= total * 8.0
        };
        if bound_reaches {
            let distinct = counts[..=max_symbol].iter().filter(|&&c| c > 0).count();
            if total * entropy_log2(distinct as f64) + description + total * 0.02 >= total * 8.0 {
                let mut entropy_bits = 0.0f64;
                for &c in &counts[..=max_symbol] {
                    if c > 0 {
                        entropy_bits -= c as f64 * entropy_log2(c as f64 / total);
                    }
                }
                if entropy_bits + description + total * 0.02 >= total * 8.0 {
                    #[cfg(feature = "scan_census")]
                    crate::encoding::match_generator::census::add(
                        crate::encoding::match_generator::census::Ev::LitSecRaw,
                        1,
                    );
                    raw_literals(literals, writer);
                    return LitOutcome::Raw;
                }
            }
        }
    }

    // Build the code lengths and wire weights first; the canonical encoding
    // form is built only when this fresh table wins, so a treeless block
    // skips it. The plan also carries the fresh table's compressed size.
    let (n, new_cost, encodable) = huff0_encoder::build_lengths_weights_into(
        &counts[..=max_symbol],
        literals.len(),
        max_symbol,
        last_table,
        huff,
    );

    // The fresh table's description is needed on the wire when it wins and
    // for the reuse decision itself (libzstd compares exact coding costs —
    // the dictionary-seeded table enters through the same `last_table` slot).
    // Any serialized form is at least `desc_min` bytes; when that bound
    // already proves the previous table wins, the description is skipped.
    let old_cost = match last_table {
        Some(table) if encodable => Some(table.estimate_compressed_size(&counts[..=max_symbol])),
        _ => None,
    };
    // `floor_bound` is read by the debug assertions below only.
    #[cfg_attr(not(debug_assertions), allow(unused_variables))]
    let (reuse_proven, floor_bound) = match old_cost {
        Some(old_cost) => literal_reuse_decision(old_cost, new_cost, n, literals.len(), huff),
        None => (false, 0),
    };
    let (desc_len, full_decision) = if reuse_proven {
        #[cfg(debug_assertions)]
        if floor_bound != 0 {
            huff0_encoder::write_weights_desc_scratch(n, fse, huff);
            debug_assert!(huff.desc.len() >= floor_bound);
        }
        (0, false)
    } else {
        huff0_encoder::write_weights_desc_scratch(n, fse, huff);
        let desc_len = huff.desc.len();
        #[cfg(debug_assertions)]
        {
            debug_assert!(desc_len >= literal_desc_min(n));
            debug_assert!(floor_bound == 0 || desc_len >= floor_bound);
        }
        (desc_len, true)
    };

    let new_table = match (last_table, old_cost) {
        (Some(_), Some(old_cost)) if encodable => {
            // libzstd's decision in HUF_compress_internal: keep the previous
            // table when its exact cost beats the fresh table's cost plus the
            // description, or the description cannot pay for itself at this
            // literals size.
            full_decision && !(desc_len + 12 >= literals.len() || old_cost <= desc_len + new_cost)
        },
        _ => true,
    };
    let fresh_table = new_table.then(|| huff0_encoder::finish_table_from_scratch(n, huff));
    let (encoder_table, new_table) = match &fresh_table {
        Some(table) => (table, true),
        None => (
            last_table.expect("treeless candidate requires a previous table"),
            false,
        ),
    };

    if new_table {
        writer.write_bits(2u8, 2); // compressed literals type
    } else {
        writer.write_bits(3u8, 2); // treeless compressed literals type
    }

    // Stream layout, mirroring libzstd: `ZSTD_compressLiterals` takes one
    // stream below 256 literals (the jumptable never pays there) and below
    // 1 KiB while the frame still carries dictionary statistics
    // (`repeat_valid && lhSize == 3`); a small frame (see [`LitStreams`])
    // takes the one-stream form over the whole 3-byte-header regime —
    // libzstd's superblock literals layout. Both size fields are 10 bits
    // there, and the encoded-vs-raw compare below keeps only sections
    // smaller than the literals themselves, so the fields always hold.
    // The one-stream body is never larger than the four-stream one over
    // the same table (identical per-symbol codes; the quarters only add
    // jumptable and tails), so on an armed frame the choice is unconditional.
    let single_stream = match literals.len() {
        0..256 => true,
        256..1024 => dict_seeded || lit_streams == LitStreams::SmallFrame,
        _ => false,
    };
    let (size_format, size_bits) = if single_stream {
        (0b00u8, 10)
    } else {
        match literals.len() {
            256..1024 => (0b01, 10),
            1024..16384 => (0b10, 14),
            16384..262144 => (0b11, 18),
            _ => unimplemented!("too many literals"),
        }
    };

    writer.write_bits(size_format, 2);
    writer.write_bits(literals.len() as u32, size_bits);
    let size_index = writer.index();
    writer.write_bits(0u32, size_bits);
    let index_before = writer.index();
    if new_table {
        writer.append_bytes(&huff.desc);
    }
    let mut encoder = huff0_encoder::HuffmanEncoder::new(encoder_table, writer);
    #[cfg(feature = "scan_census")]
    crate::encoding::match_generator::census::add(
        crate::encoding::match_generator::census::Ev::LitEncBytes,
        literals.len() as u64,
    );
    if single_stream {
        encoder.encode_stream_only(literals);
    } else {
        encoder.encode4x_only(literals);
    }
    let encoded_len = (writer.index() - index_before) / 8;
    writer.change_bits(size_index, encoded_len as u64, size_bits);
    let total_len = (writer.index() - reset_idx) / 8;

    // The stock layout keeps four streams from 256 literals up, where both
    // 10-bit size fields still fit the one-stream form. That form is legal
    // here and drops the 6-byte jump table plus three stream tails; price it
    // on the sections that took the four-stream form.
    #[cfg(feature = "scan_census")]
    if !single_stream && literals.len() < 1024 && total_len < literals.len() {
        let mut alt_buf = Vec::new();
        let mut alt = BitWriter::from(&mut alt_buf);
        let alt_start = alt.index();
        huff0_encoder::HuffmanEncoder::new(encoder_table, &mut alt).encode_stream_only(literals);
        let one_body = (alt.index() - alt_start) / 8;
        let four_body = encoded_len
            - if new_table {
                desc_len
            } else {
                0
            };
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitBandSections,
            1,
        );
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitBandSavedBits,
            8 * four_body.saturating_sub(one_body) as u64,
        );
    }

    // If encoded len is bigger than the raw literals we are better off just writing the raw
    // literals here
    if total_len >= literals.len() {
        writer.reset_to(reset_idx);
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitSecRaw,
            1,
        );
        raw_literals(literals, writer);
        LitOutcome::Raw
    } else if new_table {
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitSecCompressed,
            1,
        );
        LitOutcome::NewTable(fresh_table.expect("fresh table chosen"))
    } else {
        #[cfg(feature = "scan_census")]
        crate::encoding::match_generator::census::add(
            crate::encoding::match_generator::census::Ev::LitSecTreeless,
            1,
        );
        LitOutcome::Treeless
    }
}

#[cfg(test)]
mod tests {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    use alloc::vec::Vec;

    /// The histogram dispatch floor picks between the small-alphabet SIMD
    /// kernels and the scalar pass; both must return the exact counts.
    #[test]
    fn histogram_literals_dispatch_matches_direct_count() {
        for &len in &[1usize, 63, 64, 149, 511, 512, 513, 590, 1000] {
            for &width in &[1usize, 10, 17, 64, 200] {
                let data: alloc::vec::Vec<u8> =
                    (0..len).map(|i| ((i * 37 + 11) % width) as u8).collect();
                let mut counts = [0usize; 256];
                let max = super::histogram_literals(&data, &mut counts);
                let mut want = [0usize; 256];
                for &b in &data {
                    want[b as usize] += 1;
                }
                let want_max = (0..256).rev().find(|&s| want[s] > 0).unwrap();
                assert_eq!(max, want_max, "len {len} width {width}");
                assert_eq!(counts, want, "len {len} width {width}");
            }
        }
    }

    /// AVX-512 small-alphabet histogram against the scalar pass, over
    /// narrow and too-wide alphabets (the latter must leave `counts`
    /// untouched for the fallback).
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    #[test]
    fn histogram_small_alpha_avx512_matches_scalar() {
        if std::is_x86_feature_detected!("avx512bw")
            && std::is_x86_feature_detected!("avx512vbmi")
            && std::is_x86_feature_detected!("popcnt")
        {
            let mut state = 0x51e7_32b9_4d2c_1f08u64;
            let mut rng = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            for round in 0..96 {
                let width = 1 + rng() as usize % 24;
                let len = match round % 4 {
                    0 => 64,
                    1 => 64 + (rng() as usize) % 64,
                    2 => 256,
                    _ => 512 + (rng() as usize) % 512,
                };
                let data: Vec<u8> = (0..len)
                    .map(|_| ((rng() as usize >> 9) % width) as u8)
                    .collect();
                let mut scalar = [0usize; 256];
                for &b in &data {
                    scalar[b as usize] += 1;
                }
                let mut simd = [0usize; 256];
                // SAFETY: features detected above.
                let max = unsafe { histogram_small_alpha_avx512(&data, &mut simd) };
                let distinct = {
                    let mut seen = [false; 256];
                    for &b in &data {
                        seen[b as usize] = true;
                    }
                    seen.iter().filter(|&&s| s).count()
                };
                if distinct <= 16 {
                    let max = max.expect("alphabet fits");
                    assert_eq!(simd, scalar, "len {len} width {width}");
                    let want_max = (0..256).rev().find(|&s| scalar[s] > 0).unwrap();
                    assert_eq!(max, want_max);
                } else {
                    assert_eq!(max, None);
                    assert!(simd.iter().all(|&c| c == 0));
                }
            }
        }
    }

    /// AVX2 small-alphabet histogram against the scalar 4-lane pass.
    #[test]
    fn histogram_small_alpha_avx2_matches_scalar() {
        #[cfg(all(target_arch = "x86_64", feature = "std"))]
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("popcnt") {
            let mut state = 0x00ff_1e2d_3c4b_5a69u64;
            let mut rng = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            for round in 0..64 {
                let width = 1 + rng() as usize % 24;
                let len = match round % 4 {
                    0 => 64,
                    1 => 64 + (rng() as usize) % 64,
                    2 => 256,
                    _ => 4096,
                };
                let data: Vec<u8> = (0..len)
                    .map(|_| ((rng() as usize >> 9) % width) as u8)
                    .collect();
                let mut scalar = [0usize; 256];
                let max_scalar = {
                    let mut m = histogram_literals_scalar(&data, &mut scalar);
                    while scalar[m] == 0 {
                        m -= 1;
                    }
                    m
                };
                let mut simd = [0usize; 256];
                // SAFETY: avx2 + popcnt detected above.
                let max = unsafe { histogram_small_alpha_avx2(&data, &mut simd) };
                // The bail predicate is the PRESENT distinct count, not the
                // generator width: a width>16 draw may still land <=16
                // distinct symbols, and then the kernel must answer Some.
                let distinct = {
                    let mut seen = [false; 256];
                    for &b in &data {
                        seen[b as usize] = true;
                    }
                    seen.iter().filter(|&&s| s).count()
                };
                if distinct <= 16 {
                    let max = max.expect("alphabet fits");
                    for (s, (&a, &b)) in simd.iter().zip(scalar.iter()).enumerate() {
                        assert_eq!(a, b, "count of symbol {s}");
                    }
                    assert_eq!(max, max_scalar);
                } else {
                    assert_eq!(max, None);
                    assert!(simd.iter().all(|&c| c == 0), "counts untouched on bail");
                }
            }
        }
    }

    /// The four-lane scalar body of `histogram_literals` as the reference.
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    fn histogram_literals_scalar(literals: &[u8], counts: &mut [usize; 256]) -> usize {
        let mut c0 = [0usize; 256];
        let mut c1 = [0usize; 256];
        let mut c2 = [0usize; 256];
        let mut c3 = [0usize; 256];
        let (chunks, remainder) = literals.as_chunks::<4>();
        for chunk in chunks {
            c0[chunk[0] as usize] += 1;
            c1[chunk[1] as usize] += 1;
            c2[chunk[2] as usize] += 1;
            c3[chunk[3] as usize] += 1;
        }
        for &b in remainder {
            c0[b as usize] += 1;
        }
        for i in 0..256 {
            counts[i] = c0[i] + c1[i] + c2[i] + c3[i];
        }
        255
    }
    use super::*;
    use crate::{
        blocks::sequence_section::SequencesHeader,
        encoding::seq_codes::{LL_META, ML_META, pack_seq},
        fse::fse_encoder::{
            build_table_from_probabilities, default_ll_table, default_ml_table, default_of_table,
        },
    };

    fn counts_from(symbols: &[u8]) -> [u32; SEQ_CODE_SPACE] {
        let mut counts = [0u32; SEQ_CODE_SPACE];
        for &s in symbols {
            counts[s as usize] += 1;
        }
        counts
    }

    /// `encode_sequences` through the plain `write_bits` path: the same
    /// field order and the same tANS steps via `FSETable::step`, with
    /// `entry` written first as the pending prefix. The hot loop must land
    /// exactly these bits for any packed sequence set.
    fn reference_sequence_bits(
        entry: (u64, usize),
        seqs: &[crate::encoding::SeqWord],
        ll_table: &FSETable,
        ml_table: &FSETable,
        of_table: &FSETable,
    ) -> Vec<u8> {
        let mut writer = BitWriter::new();
        writer.write_bits(entry.0, entry.1);
        let li = seqs.len() - 1;
        let packed = seqs[li].codes;
        let mut ll_state = ll_table.start_index(packed as u8);
        let mut ml_state = ml_table.start_index((packed >> 8) as u8);
        let mut of_state = of_table.start_index((packed >> 16) as u8);
        writer.write_bits(seqs[li].add, seqs[li].add_nb as usize);
        for w in seqs[..li].iter().rev() {
            let packed = w.codes;
            let (of_nb, of_diff, of_next) = of_table.step((packed >> 16) as u8, of_state);
            let (ml_nb, ml_diff, ml_next) = ml_table.step((packed >> 8) as u8, ml_state);
            let (ll_nb, ll_diff, ll_next) = ll_table.step(packed as u8, ll_state);
            (of_state, ml_state, ll_state) = (of_next, ml_next, ll_next);
            let trans =
                of_diff as u64 | (ml_diff as u64) << of_nb | (ll_diff as u64) << (of_nb + ml_nb);
            writer.write_bits(trans, (of_nb + ml_nb + ll_nb) as usize);
            writer.write_bits(w.add, w.add_nb as usize);
        }
        let ml_log = ml_table.acc_log() as usize;
        let of_log = of_table.acc_log() as usize;
        let ll_log = ll_table.acc_log() as usize;
        writer.write_bits((ml_state & ((1 << ml_log) - 1)) as u64, ml_log);
        writer.write_bits((of_state & ((1 << of_log) - 1)) as u64, of_log);
        writer.write_bits((ll_state & ((1 << ll_log) - 1)) as u64, ll_log);
        let fill = writer.misaligned();
        if fill == 0 {
            writer.write_bits(1u32, 8);
        } else {
            writer.write_bits(1u32, fill);
        }
        writer.dump()
    }

    /// Merged add payloads past `hot_push_raw`'s 56-bit capacity must land
    /// in the stream bit for bit, split per field. The 58-bit extreme is
    /// The two-byte nbSeq form ends at 0x7EFF: its high byte is
    /// `(n >> 8) | 0x80`, which hits the 0xFF long-form marker at 0x7F00.
    /// Every boundary count must parse back to itself.
    #[test]
    fn seqnum_header_boundary_roundtrip() {
        for n in [
            1usize,
            127,
            128,
            0x7eff,
            0x7f00,
            0x7f01,
            0x7fff,
            0x8000,
            0xffff + 0x7f00,
        ] {
            let mut out = Vec::new();
            {
                let mut writer = BitWriter::from(&mut out);
                encode_seqnum(n, &mut writer);
                writer.flush();
            }
            // The parser reads the modes byte behind the count, so pad.
            let mut padded = out;
            padded.extend_from_slice(&[0u8; 2]);
            let mut header = SequencesHeader::default();
            header.parse_from_header(&padded).expect("header parses");
            assert_eq!(header.num_sequences as usize, n, "nbSeq {n:#x}");
        }
    }

    /// Merged add payloads past `hot_push_raw`'s 56-bit capacity must land
    /// in the stream bit for bit, split per field. The 58-bit extreme is
    /// the w27-window ln 16 + mn 15 + on 27 shape (see
    /// `pack_seq_wide_add_payloads`); a 7-bit entry prefix pins the worst
    /// post-flush pending state. The wide word at the last index rides the
    /// standalone first push, at index 0 the loop's split branch
    /// (transition + add > 56).
    #[test]
    fn encode_sequences_wide_add_bitstream() {
        let ll_table = default_ll_table();
        let ml_table = default_ml_table();
        let of_table = default_of_table();
        let wide = pack_seq(65536, 32771, (1 << 27) + 1);
        assert_eq!(wide.add_nb, 58);
        let seqs = [wide, pack_seq(10, 8, 1234), wide];
        for entry in [(0u64, 0usize), (0b101_0101, 7)] {
            let mut out = Vec::new();
            {
                let mut writer = BitWriter::from(&mut out);
                writer.write_bits(entry.0, entry.1);
                encode_sequences(
                    seqs.len(),
                    &seqs,
                    &mut writer,
                    &ll_table,
                    &ml_table,
                    &of_table,
                );
                // The marker leaves the writer byte-aligned with whole
                // pending bytes still in `partial`; flush lands them.
                writer.flush();
            }
            assert_eq!(
                out,
                reference_sequence_bits(entry, &seqs, &ll_table, &ml_table, &of_table),
                "entry {entry:?}"
            );
        }
    }

    /// The combined writer's wide path must match the stock writer for add
    /// payloads past `hot_push_raw`'s 56-bit capacity, both at the initial
    /// last-sequence push and at the loop's per-sequence split, across entry
    /// alignments and sequence counts around the arena threshold.
    #[test]
    fn combined_sequence_writer_wide_add_matches_stock() {
        let tables = (default_ll_table(), default_ml_table(), default_of_table());
        let (ll_table, ml_table, of_table) = (&tables.0, &tables.1, &tables.2);
        let table_bits =
            ll_table.acc_log() as usize + ml_table.acc_log() as usize + of_table.acc_log() as usize;
        let narrow = pack_seq(10, 8, 1234);
        let other = pack_seq(1, 5, 77);
        for &(of_bits, want_add_nb) in &[(26u32, 57u8), (27, 58)] {
            let wide = pack_seq(65536, 32771, (1 << of_bits) + 1);
            assert_eq!(wide.add_nb, want_add_nb);
            for &len in &[COMBINED_MIN_SEQ, COMBINED_MIN_SEQ + 1, 100, 600] {
                for &wide_at in &[0usize, len / 2, len - 1] {
                    let mut seqs: alloc::vec::Vec<_> = (0..len)
                        .map(|i| {
                            if i % 3 == 0 {
                                narrow
                            } else {
                                other
                            }
                        })
                        .collect();
                    seqs[wide_at] = wide;
                    let max_add = block_max_add_nb(&seqs);
                    assert_eq!(max_add, want_add_nb);
                    assert!(!combined_eligible(len, max_add, table_bits));
                    for entry in [(0u64, 0usize), (0b101_0101, 7), (1, 63)] {
                        let mut got = alloc::vec::Vec::new();
                        {
                            let mut writer = BitWriter::from(&mut got);
                            writer.write_bits(entry.0, entry.1);
                            encode_sequences_guarded(
                                seqs.len(),
                                &seqs,
                                &mut writer,
                                ll_table,
                                ml_table,
                                of_table,
                                max_add,
                            );
                            writer.flush();
                        }
                        let mut want = alloc::vec::Vec::new();
                        {
                            let mut writer = BitWriter::from(&mut want);
                            writer.write_bits(entry.0, entry.1);
                            encode_sequences(
                                seqs.len(),
                                &seqs,
                                &mut writer,
                                ll_table,
                                ml_table,
                                of_table,
                            );
                            writer.flush();
                        }
                        assert_eq!(
                            got, want,
                            "add_nb {want_add_nb} len {len} wide_at {wide_at} entry {entry:?}"
                        );
                    }
                }
            }
        }
    }

    fn assert_guarded_matches_stock(
        seqs: &[crate::encoding::SeqWord],
        ll_table: &FSETable,
        ml_table: &FSETable,
        of_table: &FSETable,
        entry: (u64, usize),
        context: &str,
    ) {
        let max_add = block_max_add_nb(seqs);
        let mut got = alloc::vec::Vec::new();
        {
            let mut writer = BitWriter::from(&mut got);
            writer.write_bits(entry.0, entry.1);
            encode_sequences_guarded(
                seqs.len(),
                seqs,
                &mut writer,
                ll_table,
                ml_table,
                of_table,
                max_add,
            );
            writer.flush();
        }
        let mut want = alloc::vec::Vec::new();
        {
            let mut writer = BitWriter::from(&mut want);
            writer.write_bits(entry.0, entry.1);
            encode_sequences(seqs.len(), seqs, &mut writer, ll_table, ml_table, of_table);
            writer.flush();
        }
        assert_eq!(got, want, "{context}");
    }

    fn next_word(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    fn sequence_table(
        codes: core::ops::RangeInclusive<u8>,
        acc_log: u8,
        sparse: bool,
        state: &mut u64,
    ) -> (FSETable, alloc::vec::Vec<u8>) {
        let table_size = 1usize << acc_log;
        let first = *codes.start() as usize;
        let last = *codes.end() as usize;
        let mut live: alloc::vec::Vec<u8> = (first..=last).map(|c| c as u8).collect();
        if sparse {
            live.retain(|&c| c & 1 == 1);
        }
        for k in (1..live.len()).rev() {
            live.swap(k, next_word(state) as usize % (k + 1));
        }
        live.truncate(live.len().min(table_size));
        live.sort_unstable();
        let mut probs = alloc::vec![0i32; live.last().copied().unwrap() as usize + 1];
        for &c in &live {
            probs[c as usize] = 1;
        }
        let mut extra = table_size - live.len();
        while extra > 0 {
            let s = live[next_word(state) as usize % live.len()] as usize;
            probs[s] += 1;
            extra -= 1;
        }
        if sparse {
            for (i, &c) in live.iter().enumerate() {
                if i % 2 == 0 && probs[c as usize] == 1 {
                    probs[c as usize] = -1;
                }
            }
        }
        (build_table_from_probabilities(&probs, acc_log), live)
    }

    fn random_sequence(
        rng: &mut u64,
        ll_live: &[u8],
        ml_live: &[u8],
        of_live: &[u8],
    ) -> crate::encoding::SeqWord {
        let pick = |live: &[u8], rng: &mut u64| live[next_word(rng) as usize % live.len()];
        let ll_code = pick(ll_live, rng);
        let ml_code = pick(ml_live, rng);
        let of_code = pick(of_live, rng);
        let (ll_base, ll_bits) = LL_META[ll_code as usize];
        let (ml_base, ml_bits) = ML_META[ml_code as usize];
        let ll = ll_base + (next_word(rng) as u32 & ((1u32 << ll_bits) - 1));
        let ml = ml_base + (next_word(rng) as u32 & ((1u32 << ml_bits) - 1));
        let of_low = if of_code == 0 {
            0
        } else {
            next_word(rng) as u32 & ((1u32 << of_code) - 1)
        };
        pack_seq(ll, ml, (1u32 << of_code) + of_low)
    }

    /// Random normalized tables across every accuracy log must match the
    /// stock writer through the branchless and wide combined paths, for
    /// lengths around the arena threshold and two entry alignments.
    #[test]
    fn combined_sequence_writer_random_tables_match_stock() {
        let mut rng = 0x6a09_e667_f3bc_c908u64;
        let wide_word = pack_seq(65536, 32771, (1 << 27) + 1);
        assert_eq!(wide_word.add_nb, 58);
        let mut saw_branchless = false;
        let mut saw_wide = false;
        for round in 0..20usize {
            let branchless_round = round % 2 == 0;
            let (ll_range, ml_range, of_range) = if branchless_round {
                (0..=15, 0..=31, 0..=10)
            } else {
                (0..=35, 0..=52, 0..=27)
            };
            let sparse = (round / 2) % 2 == 1;
            let base = if branchless_round {
                5
            } else {
                6
            };
            let span = if branchless_round {
                5
            } else {
                4
            };
            let ll_log = base + ((round / 2) % span) as u8;
            let ml_log = base + (((round / 2) + 1) % span) as u8;
            let of_log = base + (((round / 2) + 2) % span) as u8;
            let (ll_table, ll_live) = sequence_table(ll_range, ll_log, sparse, &mut rng);
            let (ml_table, ml_live) = sequence_table(ml_range, ml_log, sparse, &mut rng);
            let (of_table, of_live) = sequence_table(of_range, of_log, sparse, &mut rng);
            let mut pool: alloc::vec::Vec<_> = (0..100)
                .map(|_| random_sequence(&mut rng, &ll_live, &ml_live, &of_live))
                .collect();
            if !branchless_round {
                pool[0] = wide_word;
            }
            let table_bits = ll_table.acc_log() as usize
                + ml_table.acc_log() as usize
                + of_table.acc_log() as usize;
            for &len in &[
                COMBINED_MIN_SEQ - 1,
                COMBINED_MIN_SEQ,
                COMBINED_MIN_SEQ + 1,
                100,
            ] {
                let seqs = &pool[..len];
                let max_add = block_max_add_nb(seqs);
                if len >= COMBINED_MIN_SEQ {
                    if combined_eligible(len, max_add, table_bits) {
                        saw_branchless = true;
                    } else {
                        saw_wide = true;
                    }
                }
                for entry in [(0u64, 0usize), (0b101_0101, 7)] {
                    assert_guarded_matches_stock(
                        seqs,
                        &ll_table,
                        &ml_table,
                        &of_table,
                        entry,
                        &alloc::format!(
                            "round {round} len {len} entry {entry:?} logs \
                             {ll_log}/{ml_log}/{of_log}"
                        ),
                    );
                }
            }
        }
        assert!(saw_branchless && saw_wide);
    }

    /// One-state RLE and flat tables exercise the arena's short state-table
    /// prefix and pointer rows, including the 58-bit wide add split.
    #[test]
    fn combined_sequence_writer_short_state_tables_match_stock() {
        let mut rng = 0xbb67_ae85_84ca_a73bu64;
        let mut scratch = FseBuildScratch::default();
        let narrow = pack_seq(7, 7, 9);
        assert_eq!(narrow.codes, u32::from_le_bytes([7, 4, 3, 0]));
        let rle_narrow = (
            rle_table(7, &mut scratch),
            rle_table(4, &mut scratch),
            rle_table(3, &mut scratch),
        );
        let seqs: alloc::vec::Vec<_> = (0..100)
            .map(|i| pack_seq(7, 7, 8 + (i & 7) as u32))
            .collect();
        for &len in &[COMBINED_MIN_SEQ, COMBINED_MIN_SEQ + 1, 100] {
            for entry in [(0u64, 0usize), (0b101_0101, 7)] {
                assert_guarded_matches_stock(
                    &seqs[..len],
                    &rle_narrow.0,
                    &rle_narrow.1,
                    &rle_narrow.2,
                    entry,
                    &alloc::format!("rle narrow len {len} entry {entry:?}"),
                );
            }
        }
        let rle_wide = (
            rle_table(35, &mut scratch),
            rle_table(51, &mut scratch),
            rle_table(27, &mut scratch),
        );
        let wide = pack_seq(65536, 32771, (1 << 27) + 1);
        assert_eq!(wide.add_nb, 58);
        assert_eq!(wide.codes, u32::from_le_bytes([35, 51, 27, 0]));
        let wide_seqs: alloc::vec::Vec<_> = (0..100)
            .map(|i| pack_seq(65536, 32771, (1 << 27) + 1 + (i & 7) as u32))
            .collect();
        for &len in &[COMBINED_MIN_SEQ, COMBINED_MIN_SEQ + 1, 100] {
            for entry in [(0u64, 0usize), (0b101_0101, 7)] {
                assert_guarded_matches_stock(
                    &wide_seqs[..len],
                    &rle_wide.0,
                    &rle_wide.1,
                    &rle_wide.2,
                    entry,
                    &alloc::format!("rle wide len {len} entry {entry:?}"),
                );
            }
        }
        let mut ll_counts = [0u32; SEQ_CODE_SPACE];
        ll_counts[0] = 5;
        ll_counts[17] = 3;
        ll_counts[35] = 2;
        let mut ml_counts = [0u32; SEQ_CODE_SPACE];
        ml_counts[0] = 2;
        ml_counts[30] = 3;
        ml_counts[52] = 4;
        let mut of_counts = [0u32; SEQ_CODE_SPACE];
        of_counts[0] = 4;
        of_counts[10] = 2;
        of_counts[27] = 1;
        let flat = (
            flat_table(&ll_counts, 35, &mut scratch),
            flat_table(&ml_counts, 52, &mut scratch),
            flat_table(&of_counts, 27, &mut scratch),
        );
        assert_eq!(flat.0.acc_log(), 5);
        let ll_live = [0u8, 17, 35];
        let ml_live = [0u8, 30, 52];
        let of_live = [0u8, 10, 27];
        let flat_seqs: alloc::vec::Vec<_> = (0..100)
            .map(|_| random_sequence(&mut rng, &ll_live, &ml_live, &of_live))
            .collect();
        for &len in &[COMBINED_MIN_SEQ, COMBINED_MIN_SEQ + 1, 100] {
            for entry in [(0u64, 0usize), (0b101_0101, 7)] {
                assert_guarded_matches_stock(
                    &flat_seqs[..len],
                    &flat.0,
                    &flat.1,
                    &flat.2,
                    entry,
                    &alloc::format!("flat len {len} entry {entry:?}"),
                );
            }
        }
    }

    /// `block_max_add_nb` must agree with the scalar field walk over every
    /// vector chunk boundary.
    #[test]
    fn block_max_add_nb_matches_scalar() {
        for &len in &[
            0usize, 1, 3, 31, 32, 33, 63, 64, 65, 95, 96, 127, 128, 129, 600,
        ] {
            let seqs: alloc::vec::Vec<_> = (0..len)
                .map(|i| {
                    let ll = ((i * 4093) % 131072) as u32;
                    let ml = 3 + ((i * 7919) % 131070) as u32;
                    let of = 1 + ((i * 257) % (1 << 20)) as u32;
                    pack_seq(ll, ml, of)
                })
                .collect();
            let want = seqs.iter().map(|w| w.add_nb).max().unwrap_or_default();
            assert_eq!(block_max_add_nb(&seqs), want, "len {len}");
        }
    }

    /// The combined writer gate keeps blocks below its sequence threshold on
    /// the stock loop and splits the branchless and wide variants at
    /// `hot_push_raw`'s 56-bit capacity.
    #[test]
    fn combined_writer_gate_bounds() {
        assert!(!combined_eligible(COMBINED_MIN_SEQ - 1, 0, 0));
        assert!(combined_eligible(COMBINED_MIN_SEQ, 39, 17));
        assert!(!combined_eligible(COMBINED_MIN_SEQ, 40, 17));
        assert!(combined_eligible(COMBINED_MIN_SEQ, 0, 56));
        assert!(!combined_eligible(COMBINED_MIN_SEQ, 1, 56));
    }

    /// The guarded combined writer must match the stock writer bit for bit
    /// across entry alignments and sequence counts straddling the arena
    /// threshold, including the widest branchless payload (39 add bits plus
    /// the predefined tables' 17 accuracy-log bits) and the first width where
    /// the wide variant's per-sequence split takes over.
    #[test]
    fn combined_sequence_writer_matches_stock() {
        let tables = (default_ll_table(), default_ml_table(), default_of_table());
        let (ll_table, ml_table, of_table) = (&tables.0, &tables.1, &tables.2);
        let at_limit = pack_seq(16383, 16385, (1 << 13) | ((1 << 13) - 1));
        assert_eq!(at_limit.add_nb, 39);
        let over_limit = pack_seq(16383, 16385, (1 << 14) | ((1 << 14) - 1));
        assert_eq!(over_limit.add_nb, 40);
        let narrow = pack_seq(10, 8, 1234);
        let other = pack_seq(1, 5, 77);
        for &(wide, want_combined) in &[(at_limit, true), (over_limit, false)] {
            let all: alloc::vec::Vec<_> = (0..600)
                .map(|i| match i % 3 {
                    0 => wide,
                    1 => narrow,
                    _ => other,
                })
                .collect();
            for &len in &[1usize, COMBINED_MIN_SEQ - 1, COMBINED_MIN_SEQ, 100, 600] {
                let seqs = &all[..len];
                let max_add = block_max_add_nb(seqs);
                assert_eq!(max_add, wide.add_nb);
                let table_bits = ll_table.acc_log() as usize
                    + ml_table.acc_log() as usize
                    + of_table.acc_log() as usize;
                assert_eq!(
                    combined_eligible(seqs.len(), max_add, table_bits),
                    want_combined && len >= COMBINED_MIN_SEQ
                );
                for entry in [(0u64, 0usize), (0b101_0101, 7)] {
                    let mut got = alloc::vec::Vec::new();
                    {
                        let mut writer = BitWriter::from(&mut got);
                        writer.write_bits(entry.0, entry.1);
                        encode_sequences_guarded(
                            seqs.len(),
                            seqs,
                            &mut writer,
                            ll_table,
                            ml_table,
                            of_table,
                            max_add,
                        );
                        writer.flush();
                    }
                    let mut want = alloc::vec::Vec::new();
                    {
                        let mut writer = BitWriter::from(&mut want);
                        writer.write_bits(entry.0, entry.1);
                        encode_sequences(
                            seqs.len(),
                            seqs,
                            &mut writer,
                            ll_table,
                            ml_table,
                            of_table,
                        );
                        writer.flush();
                    }
                    assert_eq!(got, want, "wide {} len {len} entry {entry:?}", wide.add_nb);
                }
            }
        }
    }

    #[test]
    fn repeat_selection_by_cost_and_coverage() {
        let default = default_ll_table();
        // Two near-identical distributions: reusing the table must beat
        // rebuilding it (description cost saved).
        let mut symbols = alloc::vec![];
        let mut state = 0x1234_5678u64;
        for _ in 0..4000 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            symbols.push(2 + (state >> 33) as u8 % 7);
        }
        let nb_seq = symbols.len();
        let first = symbols[0];
        let last = symbols[nb_seq - 1];
        let prev_counts = counts_from(&symbols);
        let prev = build_normalized_table(
            &mut prev_counts.clone(),
            nb_seq,
            8,
            9,
            last,
            &mut FseBuildScratch::default(),
        )
        .unwrap();

        let mut counts = counts_from(&symbols);
        let mode = select_from_counts(
            &mut counts,
            nb_seq,
            first,
            last,
            &default,
            Some(&prev),
            false,
            SeqCostMode::Stock,
            9,
            &mut FseBuildScratch::default(),
        );
        assert!(
            matches!(mode, FseTableMode::Repeat(_)),
            "stable distribution must repeat"
        );

        // A new symbol the previous table has no state for disqualifies
        // repeat entirely, whatever the cost.
        let mut shifted = alloc::vec![40u8; 2];
        shifted.extend_from_slice(&symbols[..nb_seq - 2]);
        let mut counts = counts_from(&shifted);
        let mode = select_from_counts(
            &mut counts,
            nb_seq,
            first,
            last,
            &default,
            Some(&prev),
            false,
            SeqCostMode::Stock,
            9,
            &mut FseBuildScratch::default(),
        );
        assert!(
            matches!(mode, FseTableMode::Encoded(_)),
            "uncovered symbol must rebuild"
        );

        // A wildly different distribution makes the old table too costly.
        let mut other = alloc::vec![];
        for i in 0..nb_seq {
            other.push(30 + (i % 5) as u8);
        }
        let mut counts = counts_from(&other);
        let mode = select_from_counts(
            &mut counts,
            nb_seq,
            first,
            30,
            &default,
            Some(&prev),
            false,
            SeqCostMode::Stock,
            9,
            &mut FseBuildScratch::default(),
        );
        assert!(
            matches!(mode, FseTableMode::Encoded(_)),
            "drifted distribution must rebuild"
        );
    }

    /// Both `nb_seq <= 2` fallback sites must honor the predefined table's
    /// coverage: an uncovered single code takes RLE (libzstd's set_rle when
    /// default is disallowed), never a predefined table that would drop it.
    #[test]
    fn rle_when_default_table_uncovered() {
        let of_default = default_of_table();
        for nb_seq in [1, 2] {
            let mut counts = counts_from(&[29u8; 2][..nb_seq]);
            let mode = select_from_counts(
                &mut counts,
                nb_seq,
                29,
                29,
                &of_default,
                None,
                false,
                SeqCostMode::Stock,
                8,
                &mut FseBuildScratch::default(),
            );
            assert!(
                matches!(mode, FseTableMode::Rle { code: 29, .. }),
                "uncovered OF code 29 at nb_seq={nb_seq} must RLE"
            );
        }
        // Covered codes keep the cheap predefined form (byte-identical to
        // libzstd's set_basic at nb_seq <= 2).
        let mut counts = counts_from(&[28u8; 2]);
        let mode = select_from_counts(
            &mut counts,
            2,
            28,
            28,
            &of_default,
            None,
            false,
            SeqCostMode::Stock,
            8,
            &mut FseBuildScratch::default(),
        );
        assert!(matches!(mode, FseTableMode::Predefined(_)));
    }

    /// A histogram past the default table's coverage must never select the
    /// predefined mode on the normalization path, whatever its shape.
    #[test]
    fn uncovered_histogram_never_selects_predefined() {
        // (default table, codes below/above the coverage bound, max_log)
        type Case = (fn() -> FSETable, u8, u8, u8);
        let cases: [Case; 3] = [
            (default_of_table, 28, 29, 8),
            (default_ll_table, 35, 36, 9),
            (default_ml_table, 52, 53, 9),
        ];
        for (table, covered, uncovered, max_log) in cases {
            let default = table();
            assert_eq!(default.max_symbol(), covered);
            let mut symbols = alloc::vec![];
            for i in 0..999 {
                symbols.push(if i % 3 == 0 {
                    uncovered
                } else {
                    covered
                });
            }
            let nb_seq = symbols.len();
            let mut counts = counts_from(&symbols);
            let mode = select_from_counts(
                &mut counts,
                nb_seq,
                symbols[0],
                symbols[nb_seq - 1],
                &default,
                None,
                false,
                SeqCostMode::Stock,
                max_log,
                &mut FseBuildScratch::default(),
            );
            match mode {
                FseTableMode::Encoded(t) => assert_eq!(t.max_symbol(), uncovered),
                _ => panic!("uncovered max symbol {uncovered} chose non-encoded mode"),
            }
        }
    }

    /// The description lower bound never exceeds the serialized weight
    /// description on any alphabet size, including the 2-4 symbol sizes
    /// whose last weight is omitted from the wire form.
    #[test]
    fn literal_desc_min_bounds_serialized_description() {
        assert_eq!(literal_desc_min(1), 1);
        assert_eq!(literal_desc_min(2), 2);
        assert_eq!(literal_desc_min(3), 2);
        assert_eq!(literal_desc_min(4), 3);
        let mut fse = FseBuildScratch::default();
        let mut huff = huff0_encoder::HuffScratch::default();
        for n in 2..=129 {
            let counts = alloc::vec![1usize; n];
            let (built_n, ..) =
                huff0_encoder::build_lengths_weights_into(&counts, n, n - 1, None, &mut huff);
            assert_eq!(built_n, n);
            huff0_encoder::write_weights_desc_scratch(n, &mut fse, &mut huff);
            assert!(
                huff.desc.len() >= literal_desc_min(n),
                "alphabet {n}: description {} below lower bound {}",
                huff.desc.len(),
                literal_desc_min(n)
            );
        }
    }

    /// [`literal_reuse_decision`] may only report reuse when the stock
    /// comparison (previous cost against fresh cost plus the serialized
    /// description, or the description's own size bar) keeps the previous
    /// table too, and the floor it reports never exceeds the serialization.
    /// Swept over alphabet sizes across the cheap-bound, weight-stream and
    /// wide-alphabet ranges, with cost gaps on every decision boundary.
    #[test]
    fn literal_reuse_proof_matches_the_stock_decision() {
        let mut fse = FseBuildScratch::default();
        let mut huff = huff0_encoder::HuffScratch::default();
        for n in [
            2usize, 3, 4, 5, 8, 16, 32, 63, 64, 65, 96, 100, 128, 129, 130, 200, 256,
        ] {
            for skew in 0..4u64 {
                let counts: Vec<usize> = (0..n)
                    .map(|i| match skew {
                        0 => 1,
                        1 => 1usize << (n - 1 - i).min(16),
                        2 => {
                            if i % 7 == 0 {
                                4096
                            } else {
                                1
                            }
                        },
                        _ => {
                            let mut x = (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                            x ^= x >> 29;
                            (x % 97 + 1) as usize
                        },
                    })
                    .collect();
                let total: usize = counts.iter().sum();
                let (built_n, new_cost, encodable) = huff0_encoder::build_lengths_weights_into(
                    &counts,
                    total,
                    n - 1,
                    None,
                    &mut huff,
                );
                assert!(encodable, "skew buckets always carry a table at n={n}");
                assert_eq!(built_n, n);
                huff0_encoder::write_weights_desc_scratch(built_n, &mut fse, &mut huff);
                let desc_len = huff.desc.len();
                let raw_len = 1 + (built_n - 1).div_ceil(2);
                let gaps = [
                    0usize,
                    1,
                    2,
                    3,
                    raw_len.saturating_sub(1),
                    raw_len,
                    raw_len + 1,
                    desc_len.saturating_sub(1),
                    desc_len,
                    desc_len + 1,
                    desc_len + 12,
                ];
                for &lit_len in &[1usize, 16, 32, 64, 128, 1024, 4096] {
                    for &gap in &gaps {
                        for old_cost in [
                            new_cost.saturating_sub(1),
                            new_cost + gap,
                            new_cost.saturating_add(desc_len + gap),
                        ] {
                            let (reuse, floor) = literal_reuse_decision(
                                old_cost, new_cost, built_n, lit_len, &mut huff,
                            );
                            let stock_reuses =
                                old_cost <= desc_len + new_cost || desc_len + 12 >= lit_len;
                            assert!(
                                floor <= desc_len,
                                "floor {floor} above description {desc_len} at n={built_n} \
                                 skew={skew}"
                            );
                            assert!(
                                !reuse || stock_reuses,
                                "reuse proven while stock builds a fresh table: n={built_n} \
                                 skew={skew} gap={gap} lit_len={lit_len} old_cost={old_cost} \
                                 new_cost={new_cost} desc_len={desc_len} floor={floor}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The normalization-corner fallback (`build_normalized_table`'s None,
    /// the M2 weight<1 round — unreachable through real histograms, so
    /// driven through the corner's own decision): covered keeps the
    /// predefined choice, uncovered still emits an encoding table that
    /// covers every live symbol.
    #[test]
    fn normalization_fallback_honors_coverage() {
        let of_default = default_of_table();
        let mut symbols = alloc::vec![29u8, 28];
        symbols.extend(core::iter::repeat_n(29, 4));
        let counts = counts_from(&symbols);
        let mode = normalization_fallback(
            &of_default,
            false,
            &counts,
            29,
            &mut FseBuildScratch::default(),
        );
        match mode {
            FseTableMode::Encoded(t) => {
                assert_eq!(t.max_symbol(), 29);
                assert!(t.acc_log() >= 5);
            },
            _ => panic!("uncovered corner must not go predefined"),
        }
        let mode = normalization_fallback(
            &of_default,
            true,
            &counts,
            29,
            &mut FseBuildScratch::default(),
        );
        assert!(matches!(mode, FseTableMode::Predefined(_)));
    }
}

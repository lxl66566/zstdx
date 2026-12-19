//! Structures and utilities used for compressing/encoding data into the Zstd format.
//!
//! Most users want the [`bulk`][crate::bulk] one-shot functions or the
//! [`stream`][crate::stream] encoders instead; the entry points here are the
//! low-level plumbing they are built on.

#[cfg(all(feature = "std", feature = "hash"))]
pub(crate) mod async_checksum;
pub(crate) mod block_enc;
pub(crate) mod block_header;
pub(crate) mod btlazy;
pub(crate) mod checksum;
pub(crate) mod dictionary;
pub(crate) mod dubt;
pub(crate) mod far_screen;
pub(crate) mod frame_header;
mod gear;
pub(crate) mod hugepage;
pub(crate) mod ldm;
pub(crate) mod match_generator;
#[cfg(feature = "std")]
pub(crate) mod mt;
pub(crate) mod opt;
#[cfg(debug_assertions)]
pub(crate) mod poison;
pub(crate) mod pre_split;
pub(crate) mod reach_probe;
pub(crate) mod seq_codes;
pub(crate) mod util;

#[cfg(feature = "cfg_dump")]
pub mod cfg_dump;
pub(crate) mod frame_compressor;
#[cfg(feature = "job_trace")]
pub mod job_trace;
mod levels;
use alloc::vec::Vec;

pub use dictionary::EncoderDictionary;
pub use frame_compressor::{
    FrameCompressor, compress_slice_opts, compress_slice_shaped, compress_slice_to_vec,
};
#[cfg(feature = "std")]
pub(crate) use frame_compressor::{compress_slice_shaped_declared, compress_slice_with_dictionary};
pub(crate) use frame_compressor::{compress_slice_shaped_ldm, compress_slice_with_dictionary_id};
pub(crate) use levels::compress_fastest;
pub use match_generator::MatchGeneratorDriver;

/// Print and reset the `scan_census` event counters (census builds only).
#[cfg(feature = "scan_census")]
pub fn census_report() {
    match_generator::census::report();
}
#[cfg(feature = "std")]
#[doc(hidden)]
pub use mt::{mt_frame_strip_for, mt_frame_window_for, mt_job_overlap_for, mt_job_size_for};
#[cfg(feature = "std")]
#[doc(hidden)]
pub use mt::{set_ldm_feed_for_tests, set_mt_ramp_depth_for_tests};
use seq_codes::pack_seq;

use crate::{
    Level,
    io::{Read, Write},
};

/// Convenience function to compress some source into a target without reusing any resources of the
/// compressor
///
/// Write errors from `target` panic; use [`stream::write::Encoder`][crate::stream::write::Encoder]
/// when the sink can fail.
/// ```rust
/// use zstdx::{Level, encoding::compress};
/// let data: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// let mut target = Vec::new();
/// compress(data, &mut target, Level::Fastest);
/// ```
pub fn compress<R: Read, W: Write>(source: R, target: W, level: Level) {
    let mut frame_enc = FrameCompressor::new(level);
    frame_enc.set_source(source);
    frame_enc.set_drain(target);
    frame_enc.compress();
}

/// Convenience function to compress some source into a Vec without reusing any resources of the
/// compressor
/// ```rust
/// use zstdx::{Level, encoding::compress_to_vec};
/// let data: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// let compressed = compress_to_vec(data, Level::Fastest);
/// ```
pub fn compress_to_vec<R: Read>(source: R, level: Level) -> Vec<u8> {
    let mut vec = Vec::new();
    compress(source, &mut vec, level);
    vec
}

/// [`compress_to_vec`] with a caller-declared input shape: the matcher
/// sizes its window and tables accordingly. The declared length is a
/// non-binding hint ([`InputShape::len`]): the frame ends at EOF, so the
/// output matches [`compress_slice_to_vec`] byte for byte except on a
/// grid-exact source, which closes with the empty last block where the
/// slice path flags the real final block.
pub fn compress_to_vec_shaped<R: Read>(
    source: R,
    level: Level,
    shape: crate::InputShape,
) -> Vec<u8> {
    let mut vec = Vec::new();
    let mut frame_enc = FrameCompressor::new(level);
    frame_enc.set_input_shape(shape);
    frame_enc.set_source(source);
    frame_enc.set_drain(&mut vec);
    frame_enc.compress();
    vec
}

/// A sequence as emitted into the encoder's collection buffers by
/// [`Matcher::start_matching_into`]: literal length, match length and the
/// wire-format offset (1..=3 select a repeated offset, larger values encode
/// a literal offset as `actual_offset + 3`).
#[derive(Clone, Copy, Debug)]
pub struct EncodedSequence {
    pub ll: u32,
    pub ml: u32,
    pub of: u32,
}

/// One matcher-emitted sequence in the exact representation the
/// sequence-section encoder consumes: the packed code triple
/// `ll | ml << 8 | of << 16`, the merged add-bits payload (ll add in the
/// low bits, then ml, then of) and its total width. One buffer of these
/// replaces three parallel streams, so the matcher's emit path pays a
/// single push per sequence.
#[derive(Clone, Copy)]
pub struct SeqWord {
    pub(crate) codes: u32,
    pub(crate) add: u64,
    pub(crate) add_nb: u8,
}

/// The repcode state the encoder's raw-block fallback rolls back: the
/// repeated-offset history plus the job-start gate's remaining
/// literal-offset count. Emissions inside a block that ends up raw never
/// reach the decoder, so both restore together — a gate counter drained by
/// the rolled-back parse would let a later repcode emission resolve
/// against history the decoder does not hold (the multithreaded job
/// boundary's corruption class).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepcodeState {
    /// The three repeated offsets the decoder's running history holds.
    pub rep: [u32; 3],
    /// The job-start gate's remaining literal-offset count (0 = the gate
    /// is open); matchers without a job-start gate stay at 0.
    pub gate_pending: u8,
}

/// Trait used by the encoder that users can use to extend the matching facilities with their own
/// algorithm making their own tradeoffs between runtime, memory usage and compression ratio
///
/// This trait operates on buffers that represent the chunks of data the matching algorithm wants to
/// work on. Each one of these buffers is referred to as a *space*. One or more of these buffers
/// represent the window the decoder will need to decode the data again.
///
/// This library asks the Matcher for the writable tail of its window using `block_tail`, reads the
/// next block of input into it and commits the filled byte count back with `commit_block`.
///
/// Then it will either call `start_matching` or, if the space is deemed not worth compressing,
/// `skip_matching` is called.
///
/// This is repeated until no more data is left to be compressed.
pub trait Matcher {
    /// Reserve the match-window tail for the next block and return it as a
    /// writable slice of the maximum block size. The caller fills in input
    /// data, then hands the filled byte count to [`Matcher::commit_block`].
    fn block_tail(&mut self) -> &mut [u8];
    /// The tail [`Matcher::block_tail`] reserved, without reserving it
    /// again: the streaming core fills one block across several calls.
    /// Owned-window drivers only; the default hands back nothing.
    fn block_tail_open(&mut self) -> &mut [u8] {
        &mut []
    }
    /// Get a reference to the last commited space
    fn get_last_space(&mut self) -> &[u8];
    /// Commit `read` bytes written into the tail from [`Matcher::block_tail`]
    /// as the block to match against.
    fn commit_block(&mut self, read: usize);
    /// Just process the data in the last commited space for future matching
    fn skip_matching(&mut self);
    /// The pre-split detector's effort row for the active strategy, as
    /// libzstd's numeric `splitLevel` (0-4); `u8::MAX` exempts the row
    /// (see `pre_split`). The default exempts.
    fn pre_split_effort(&self) -> u8 {
        u8::MAX
    }
    /// The staged tail region behind the last `block_tail` extension (the
    /// bytes the caller filled, ready for the pre-split decision);
    /// owned-window drivers only. The default hands back nothing.
    fn staged_tail(&self) -> &[u8] {
        &[]
    }
    /// Process the data in the last commited space for future matching AND generate matches for the
    /// data
    fn start_matching(&mut self, handle_sequence: impl for<'a> FnMut(Sequence<'a>));
    /// Buffer-based variant of [`Matcher::start_matching`]: the block's
    /// literals accumulate in `literals` and each match appends one
    /// [`EncodedSequence`] whose `ll` counts the literals emitted right
    /// before it (the interleaving is fully reconstructable). A block that
    /// produces no sequences may leave `literals` empty; its literals are
    /// then the whole block, available through [`Matcher::get_last_space`].
    /// The default implementation wraps [`Matcher::start_matching`]; the
    /// built-in matcher overrides it so its hot emit path appends to the
    /// buffers directly instead of routing through a closure capture, which
    /// spills matcher state to the stack around every call.
    fn start_matching_into(
        &mut self,
        literals: &mut Vec<u8>,
        sequences: &mut Vec<EncodedSequence>,
    ) {
        self.start_matching(|seq| match seq {
            Sequence::Literals { literals: lits } => literals.extend_from_slice(lits),
            Sequence::Triple {
                literals: lits,
                offset,
                match_len,
            } => {
                literals.extend_from_slice(lits);
                sequences.push(EncodedSequence {
                    ll: lits.len() as u32,
                    ml: match_len as u32,
                    of: offset as u32,
                });
            },
        });
    }
    /// Packed variant of [`Matcher::start_matching_into`] and the block
    /// encoder's hot path: literals accumulate in `literals` while each
    /// match appends one [`SeqWord`] to `seqs` — the exact representation
    /// the sequence-section encoder consumes, so the raw (ll, ml, of)
    /// triples never round-trip through a separate buffer. `seqs.len()` is
    /// the sequence count; a block that produces no sequences may leave
    /// `literals` empty (see [`Matcher::start_matching_into`]).
    fn start_matching_codes(&mut self, literals: &mut Vec<u8>, seqs: &mut Vec<SeqWord>) {
        let mut sequences = Vec::new();
        self.start_matching_into(literals, &mut sequences);
        for seq in sequences {
            seqs.push(pack_seq(seq.ll, seq.ml, seq.of));
        }
    }
    /// Reset this matcher so it can be used for the next new frame
    fn reset(&mut self, level: Level);
    /// Declare what the caller knows about the whole frame before
    /// [`Matcher::reset`]: its exact length (the built-in matcher downsizes
    /// window and tables to the source, libzstd's `ZSTD_adjustCParams`)
    /// and/or a forced window log overriding the level's row. Per frame —
    /// implementations must not carry it across resets.
    fn set_input_shape(&mut self, _shape: crate::InputShape) {}
    /// Declare the frame's explicit LDM switch before [`Matcher::reset`]
    /// (the reset's size gate reads it). Per frame; the default keeps the
    /// matcher's own arming policy.
    fn set_ldm_mode(&mut self, _mode: crate::LdmMode) {}
    /// Decide the balanced row's candidate storage from the frame's head
    /// (the built-in matcher's row-9 substitution, see
    /// `match_generator::params::BalancedStore`): called once per frame by
    /// the frame-continuous entry points that hold the head before the
    /// first block parses, on frames the verdict's size bar cleared. The
    /// default keeps the ladder's stock chain row.
    fn consider_balanced_store(&mut self, _head: &[u8], _level: Level) {}
    /// Decide the frame's chain reach from its first bytes (the built-in
    /// matcher's shape-adaptive row-9 probe, see
    /// `match_generator::reach_probe`): called once per frame, before the
    /// first block is matched, with at least the probe's span of head bytes
    /// staged. The default keeps the level's stock reach.
    fn consider_reach_probe(&mut self, _head: &[u8], _level: Level) {}
    /// [`Matcher::consider_reach_probe`] on a frame the caller already
    /// cleared through the probe's size gate (see
    /// `match_generator::reach_probe::probe_staged`): an open stream's
    /// core reaches the probe's span only after the frame's own minimum
    /// size has streamed, so no declared length exists to re-check. The
    /// default keeps the level's stock reach.
    fn consider_reach_probe_staged(&mut self, _head: &[u8], _level: Level) {}
    /// Donation-mode hooks for [`Matcher::consider_reach_probe`]'s frame
    /// (see `reach_probe`): `begin_probe_stats` arms a cost accumulation
    /// fed by the matcher's own parses, `take_probe_cost` returns the
    /// accumulated bits (a `None` return opts the matcher out of donation
    /// entirely — its staged blocks stand and the reach stays stock), and
    /// `restart_shrunk` rebuilds the matcher as a fresh shrunk-reach frame
    /// after a donated keep parse measured Shrink. The defaults are the
    /// undonated stock path.
    fn begin_probe_stats(&mut self) {}
    fn take_probe_cost(&mut self) -> Option<f64> {
        None
    }
    fn restart_shrunk(&mut self, _level: Level) {}
    /// Dictionary seed-image cache hooks (std only; see
    /// `dictionary::seed_with_cache`): the built-in driver captures and
    /// restores whole post-seed images so a repeated dictionary frame
    /// re-arms by restore; foreign matchers keep the plain per-frame
    /// re-seed (capture returns `None`, so no image is ever stored and
    /// the restore hook cannot fire).
    #[cfg(feature = "std")]
    fn force_dict_frame_inputs(&mut self) {}
    #[cfg(feature = "std")]
    fn canonicalize_for_seed_capture(&mut self) {}
    /// Eagerly fill the tree families' tables over the seeded dictionary
    /// ahead of [`Matcher::capture_seed_image`] (the R58 tree-hoist; see
    /// the driver's method for the byte-neutrality contract).
    #[cfg(feature = "std")]
    fn seed_fill_dictionary_tree(&mut self) {}
    #[cfg(feature = "std")]
    fn capture_seed_image(&mut self) -> Option<match_generator::DriverSeedImage> {
        None
    }
    #[cfg(feature = "std")]
    fn restore_seed_image(&mut self, _image: &match_generator::DriverSeedImage) {
        panic!("a matcher that captures no seed image holds none to restore");
    }
    /// Whether a just-run dictionary seeding's own resolutions equal the
    /// seed key derived for the same inputs (see
    /// `match_generator::dict_seed_key`): the drift gate
    /// `dictionary::seed_with_cache` debug-asserts at every capture. The
    /// default opts foreign matchers out -- they keep the plain re-seed and
    /// never populate the cache.
    #[cfg(feature = "std")]
    fn seed_key_mirror_ok(&self, _key: &match_generator::DictSeedKey) -> bool {
        true
    }
    /// Load dictionary content as the frame's match history after
    /// [`Matcher::reset`], before the first block (owned-window
    /// implementations only; the default drops it, and the encoder still
    /// declares the dictionary id and entropy tables — sequences simply
    /// never reference the content).
    fn load_dictionary(&mut self, _content: &[u8], _rep: [u32; 3], _level: Level) {}
    /// libzstd's `ZSTD_rescaleFreqs` dictionary branch: seed the opt
    /// family's first-block price statistics from a formatted dictionary's
    /// own entropy tables. Called right after `load_dictionary` when the
    /// dictionary carries entropy tables; the default does nothing.
    fn seed_opt_prices_from_dict(
        &mut self,
        _huff: &crate::huff0::huff0_encoder::HuffmanTable,
        _ll: &crate::fse::fse_encoder::FSETable,
        _ml: &crate::fse::fse_encoder::FSETable,
        _of: &crate::fse::fse_encoder::FSETable,
    ) {
    }
    /// The size of the window the decoder will need to execute all sequences produced by this
    /// matcher
    ///
    /// May change after a call to reset with a different compression level
    fn window_size(&self) -> u64;
    /// Largest block the matcher's frames may carry; the format caps blocks
    /// at the declared window (RFC 8878: Block_Maximum_Size =
    /// min(window, 128K)), so a window below 128 KiB must shrink blocks.
    /// The default keeps the format maximum.
    fn block_size(&self) -> usize {
        crate::common::MAX_BLOCK_SIZE as usize
    }
    /// Snapshot the repcode state maintained by the matcher: the
    /// repeated-offset history plus the job-start gate's remaining
    /// literal-offset count (see [`RepcodeState`]).
    ///
    /// A block whose generated sequences are ultimately not emitted (raw block
    /// fallback) must restore this snapshot: the decoder only updates its own
    /// history for sequences it actually decodes, and a gate counter drained
    /// by the rolled-back parse would open repcode references against history
    /// the decoder does not hold.
    fn repcode_snapshot(&self) -> RepcodeState;
    /// Restore a snapshot taken by [`Matcher::repcode_snapshot`]
    fn restore_repcode(&mut self, state: RepcodeState);
    /// Pre-match incompressibility gate: sample the last committed block and,
    /// when it is near-certainly raw (max-entropy bytes and no sampled
    /// repeat anywhere in the frame's history), skip matching it and return
    /// true — the caller then emits the block raw without paying the match
    /// search. Implementations may only override this when skipped positions
    /// stay available as match history for later blocks (the opt strategies'
    /// tree fill is lazy, so a skipped block is indexed on the next block's
    /// fill; the table strategies' next scan dense-fills the gap before its
    /// first probe — a skipped block could otherwise turn a later duplicate
    /// of it raw). The default never gates.
    fn skip_if_incompressible(&mut self) -> bool {
        false
    }
    /// Hint the per-symbol Huffman code lengths of the table that encoded
    /// the previous block's literals (0 = symbol not covered). Matchers may
    /// price a candidate match against the marginal cost of the literals it
    /// displaces. Called once per Huffman-coded block; blocks whose literals
    /// go raw/RLE (and fresh frames or jobs) leave the matcher's current
    /// lengths untouched.
    fn note_literal_costs(&mut self, _lengths: &[u8; 256]) {}
    /// Whether the current frame's row splits 128 KiB blocks at entropy
    /// shifts (libzstd's post-parse block splitter; see
    /// `block_enc::split`). The default keeps the stock
    /// one-block-per-128-KiB shape.
    fn block_splitting_enabled(&self) -> bool {
        false
    }
    /// Resolve the pending small-src row verdict (R27) if this frame
    /// carries one, then report whether it kept the level's stock row:
    /// the exact seq-selection arm's exemption condition (on the stock
    /// row the arm's measured size delta is ±1 B against ~5% wall, json
    /// l9 1K/4K). Calling this at the block encoder's per-block entry is
    /// verdict-identical to the first matching entry's own resolution —
    /// both sample the same window head — so the early resolution never
    /// changes parse bytes. The default carries no verdict and never
    /// exempts.
    fn kept_stock_small_src_row(&mut self) -> bool {
        false
    }
}

#[derive(PartialEq, Eq, Debug)]
/// Sequences that a [`Matcher`] can produce
pub enum Sequence<'data> {
    /// Is encoded as a sequence for the decoder sequence execution.
    ///
    /// First the literals will be copied to the decoded data,
    /// then `match_len` bytes are copied from `offset` bytes back in the decoded data.
    ///
    /// `offset` is the wire representation: 1..=3 select a repeated offset
    /// (as updated per sequence by the decoder), any larger value encodes a
    /// literal offset as `actual_offset + 3`.
    Triple {
        literals: &'data [u8],
        offset: usize,
        match_len: usize,
    },
    /// This is returned as the last sequence in a block
    ///
    /// These literals will just be copied at the end of the sequence execution by the decoder
    Literals { literals: &'data [u8] },
}

#[cfg(test)]
mod tests {
    use alloc::{string::ToString, vec, vec::Vec};

    use super::{compress_slice_to_vec, compress_to_vec};
    use crate::Level;

    /// Every numeric level 1-22 must roundtrip through its own parameter
    /// row, and the ladder's ends must order (level 22 well below level 1).
    /// Adjacent-level monotonicity is NOT asserted: the dfast→greedy
    /// transition is genuinely weaker on interleaved random fragments, and
    /// libzstd's own ladder inverts the same way on this input (its -1
    /// output is 10% smaller than its -5).
    #[test]
    fn full_ladder_roundtrip() {
        let mut pseudo_random = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            pseudo_random ^= pseudo_random << 13;
            pseudo_random ^= pseudo_random >> 7;
            pseudo_random ^= pseudo_random << 17;
            pseudo_random
        };
        let mut input: Vec<u8> = Vec::new();
        let mut fragment = alloc::string::String::new();
        for i in 0..2000u32 {
            use core::fmt::Write;
            fragment.clear();
            let _ = writeln!(fragment, "level-ladder row {i} alpha beta gamma");
            input.extend_from_slice(fragment.as_bytes());
            input.extend_from_slice(&rand().to_le_bytes());
        }
        input.extend((0..4096u32).map(|i| (i % 61) as u8));
        let bottom = compress_slice_to_vec(&input, Level::Fastest).len();
        let mut top = usize::MAX;
        for lvl in 1..=22 {
            let level = Level::from_zstd(lvl);
            let compressed = compress_slice_to_vec(&input, level);
            let decompressed = crate::bulk::decompress(&compressed, input.len()).unwrap();
            assert_eq!(decompressed, input, "roundtrip failed at level {lvl}");
            top = compressed.len();
        }
        assert!(
            top * 6 < bottom * 5,
            "level 22 ({top}) must beat level 1 ({bottom})"
        );
    }

    /// The pre-split detector must keep the slice and Read-stream paths
    /// byte-identical on heterogeneous content that actually triggers
    /// cuts (dll-shaped: interleaved byte-code, text-ish and structured
    /// binary phases), at levels from both detector families.
    #[test]
    fn pre_split_paths_stay_identical() {
        let mut pseudo_random = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            pseudo_random ^= pseudo_random << 13;
            pseudo_random ^= pseudo_random >> 7;
            pseudo_random ^= pseudo_random << 17;
            pseudo_random
        };
        let mut input: Vec<u8> = Vec::with_capacity(1600 * 1024);
        while input.len() < 1600 * 1024 {
            let phase = (input.len() / (128 * 1024)) % 3;
            match phase {
                // Byte-code-ish: wide alphabet over random u64s.
                0 => input.extend_from_slice(&rand().to_le_bytes()),
                // Text-ish: a fixed template plus drifting digits.
                1 => {
                    input.extend_from_slice(b"{\"k\":1234567890,\"v\":[1,2,3,4,5]}\n");
                    input.extend_from_slice((rand() % 100).to_string().as_bytes());
                },
                // Structured binary: length-prefixed random runs.
                _ => {
                    let n = 8 + (rand() % 24) as usize;
                    input.push(n as u8);
                    input.extend((0..n).map(|_| (rand() & 0xff) as u8));
                },
            }
        }
        for level in [Level::Fastest, Level::Fast, Level::Balanced] {
            let sliced = compress_slice_to_vec(&input, level);
            let read_streamed = super::compress_to_vec_shaped(
                input.as_slice(),
                level,
                crate::InputShape::default().with_len(input.len() as u64),
            );
            assert_eq!(
                sliced,
                read_streamed,
                "slice vs Read stream at {level:?} ({} bytes)",
                input.len()
            );
            let decoded = crate::bulk::decompress(&sliced, input.len()).unwrap();
            assert_eq!(decoded, input, "roundtrip at {level:?}");
        }
    }

    /// The slice path (borrowed matcher window, no staging) must produce the
    /// same bytes as the streaming path for every input shape: empty, tiny,
    /// block-boundary straddling, window-crossing, RLE and incompressible.
    #[test]
    fn slice_path_matches_stream_path() {
        let mut pseudo_random = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            pseudo_random ^= pseudo_random << 13;
            pseudo_random ^= pseudo_random >> 7;
            pseudo_random ^= pseudo_random << 17;
            pseudo_random
        };
        let mut inputs: Vec<Vec<u8>> = vec![
            vec![],
            vec![1],
            vec![7u8; 5],
            vec![b'x'; 300 * 1024],
            (0..130 * 1024).map(|_| (rand() & 0xff) as u8).collect(),
            (0..900 * 1024)
                .flat_map(|i| [(i % 251) as u8, 7u8, 7, 7, (i % 13) as u8, 9])
                .collect(),
        ];
        // Straddle block and window boundaries exactly.
        for len in [128 * 1024, 128 * 1024 + 1, 128 * 1024 - 1, 900 * 1024 + 7] {
            inputs.push((0..len).map(|i| (i % 61) as u8).collect());
        }
        for input in &inputs {
            // Both streaming legs close at EOF — the exact-length hint is
            // non-binding (`InputShape::len`) and never certifies the
            // final block — so a grid-exact length closes with the empty
            // last block (3 bytes) where the slice path marks the real
            // final block: identical content, one documented frame shape
            // apart.
            let grid_exact = !input.is_empty() && input.len().is_multiple_of(128 * 1024);
            let sliced = compress_slice_to_vec(input, Level::Fastest);
            let shaped = super::compress_to_vec_shaped(
                input.as_slice(),
                Level::Fastest,
                crate::InputShape::default().with_len(input.len() as u64),
            );
            if grid_exact {
                assert_eq!(shaped.len(), sliced.len() + 3, "shaped len {}", input.len());
                assert_eq!(
                    crate::bulk::decompress(&shaped, input.len()).unwrap(),
                    *input
                );
            } else {
                assert_eq!(shaped, sliced, "shaped mismatch at len {}", input.len());
            }
            let sliced = compress_slice_to_vec(input, Level::Uncompressed);
            let streamed = compress_to_vec(input.as_slice(), Level::Uncompressed);
            if grid_exact {
                assert_eq!(streamed.len(), sliced.len() + 3, "len {}", input.len());
                assert_eq!(
                    crate::bulk::decompress(&streamed, input.len()).unwrap(),
                    *input
                );
            } else {
                assert_eq!(
                    sliced,
                    streamed,
                    "uncompressed mismatch at len {}",
                    input.len()
                );
            }
        }
    }
}

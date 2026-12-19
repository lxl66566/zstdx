//! Utilities for decoding Huff0 encoded huffman data.

// The macro is used only by the test-gated reference fills below.
#[cfg(test)]
use alloc::vec;
use alloc::vec::Vec;

use crate::{
    bit_io::BitReaderReversed,
    decoding::{
        errors::HuffmanTableError,
        scratch::{cache_poison_assert, cache_poison_fill},
    },
    fse::{FSEDecoder, FSETable},
};

/// The Zstandard specification limits the maximum length of a code to 11 bits.
pub(crate) const MAX_MAX_NUM_BITS: u8 = 11;

pub struct HuffmanDecoder<'table> {
    table: &'table HuffmanTable,
    /// State is used to index into the table.
    pub state: u64,
}

impl<'t> HuffmanDecoder<'t> {
    /// Create a new decoder with the provided table
    pub fn new(table: &'t HuffmanTable) -> HuffmanDecoder<'t> {
        HuffmanDecoder { table, state: 0 }
    }

    /// Decode the symbol the internal state (cursor) is pointed at and return the
    /// decoded literal.
    pub fn decode_symbol(&mut self) -> u8 {
        (self.table.packed[self.state as usize] >> 8) as u8
    }

    /// Initialize internal state and prepare to decode data. Then, `decode_symbol` can be called
    /// to read the byte the internal cursor is pointing at, and `next_state` can be called to
    /// advance the cursor until the max number of bits has been read.
    pub fn init_state(&mut self, br: &mut BitReaderReversed<'_>) -> u8 {
        let num_bits = self.table.max_num_bits;
        let new_bits = br.get_bits(num_bits);
        self.state = new_bits;
        num_bits
    }

    /// Advance the internal cursor to the next symbol. After this, you can call `decode_symbol`
    /// to read from the new position.
    pub fn next_state(&mut self, br: &mut BitReaderReversed<'_>) -> u8 {
        // self.state stores a small section, or a window of the bit stream. The table can be
        // indexed via this state, telling you how many bits identify the current symbol.
        let num_bits = (self.table.packed[self.state as usize] & 0x3f) as u8;
        // New bits are read from the stream
        let new_bits = br.get_bits(num_bits);
        // Shift and mask out the bits that identify the current symbol
        self.state <<= num_bits;
        self.state &= self.table.packed.len() as u64 - 1;
        // The new bits are appended at the end of the current state.
        self.state |= new_bits;
        num_bits
    }

    /// Decode the symbol for the current state and advance to the next state in one step.
    ///
    /// Equivalent to `decode_symbol` followed by `next_state`, but loads the table entry
    /// only once per symbol. The packed table stores the symbol in the high 8 bits and
    /// the code length in the low 6 bits of a u16.
    pub fn decode_and_advance(&mut self, br: &mut BitReaderReversed<'_>) -> u8 {
        let entry = self.table.packed[self.state as usize];
        let num_bits = (entry & 0x3f) as u8;
        let new_bits = br.get_bits(num_bits);
        self.state <<= num_bits;
        self.state &= self.table.packed.len() as u64 - 1;
        self.state |= new_bits;
        (entry >> 8) as u8
    }
}

/// Snapshot of a built Huffman decode table for the description-keyed cache
/// in `decoding::scratch`; carries every field the decode paths and the lazy
/// X1 materialization read.
#[derive(Default)]
pub(crate) struct CachedHuffman {
    packed: Vec<u16>,
    weights: Vec<u8>,
    max_num_bits: u8,
    bits: Vec<u8>,
    bit_ranks: Vec<u32>,
    x2: Vec<u32>,
    flat_len: u8,
    flat_syms: Vec<u8>,
    flat_pairs: Vec<u16>,
}

/// A Huffman decoding table contains a list of Huffman prefix codes and their associated values
pub struct HuffmanTable {
    /// One entry per lookup slot, packed into a u16: high 8 bits = symbol,
    /// low 6 bits = code length. Enables a single load per decoded symbol.
    packed: Vec<u16>,
    /// The weight of a symbol is the number of occurences in a table.
    /// This value is used in constructing a binary tree referred to as
    /// a Huffman tree. Once this tree is constructed, it can be used to build
    /// the lookup table
    weights: Vec<u8>,
    /// The maximum size in bits a prefix code in the encoded data can be.
    /// This value is used so that the decoder knows how many bits
    /// to read from the bitstream before checking the table. This
    /// value must be 11 or lower.
    pub max_num_bits: u8,
    bits: Vec<u8>,
    bit_ranks: Vec<u32>,
    /// Double-symbol (X2) decoding table: 2^11 u32 entries, mirroring libzstd's
    /// HUF_DEltX2 packed layout: bits 0..16 = one or two output symbols
    /// (little-endian, first symbol in the low byte), bits 16..22 = total bits
    /// consumed for the entry, bit 24 = number of symbols (1 or 2).
    /// Empty unless `build_x2_table` ran after the regular table was built.
    x2: Vec<u32>,
    /// Uniform-code specialization: the common code length when every present
    /// symbol shares it and `2 * length <= 11`, otherwise 0. `flat_syms` maps
    /// a code value to its symbol; `flat_pairs` maps a `2 * flat_len`-bit
    /// field (first code in the high half) to the two decoded symbols, first
    /// in the low byte. Built with `bits`, so it survives every table
    /// selection.
    flat_len: u8,
    flat_syms: Vec<u8>,
    flat_pairs: Vec<u16>,
    /// In some cases, the list of weights is compressed using FSE compression.
    fse_table: FSETable,
}

impl HuffmanTable {
    /// Create a new, empty table.
    pub fn new() -> HuffmanTable {
        HuffmanTable {
            packed: Vec::new(),

            weights: Vec::with_capacity(256),
            max_num_bits: 0,
            bits: Vec::with_capacity(256),
            bit_ranks: Vec::with_capacity(11),
            x2: Vec::new(),
            flat_len: 0,
            flat_syms: Vec::new(),
            flat_pairs: Vec::new(),
            // The weight alphabet is 0..=11, not the u8 range: libzstd sizes
            // HUF_readStats' FSE workspace at
            // FSE_DECOMPRESS_WKSP_SIZE_U32(6, HUF_TABLELOG_MAX - 1), so a
            // weights NCount whose max symbol exceeds 11 fails its workspace
            // check (tableLog_tooLarge) before any weight is decoded — even
            // for a declared symbol the bitstream never emits. Capping here
            // rejects that class at the table read; every libzstd-accepted
            // weights header passes that check, so it declares at most
            // symbol 11 and nothing valid regresses.
            fse_table: FSETable::new(11),
        }
    }

    /// The per-symbol code-length weights the table was built from
    /// (0 = symbol absent). Feeds encoder-side table reconstruction
    /// (`huff0_encoder::HuffmanTable::build_from_weights`) when seeding
    /// from a dictionary.
    pub fn weights(&self) -> &[u8] {
        &self.weights
    }

    /// Per-symbol code lengths including the format's inferred last symbol
    /// (the wire omits it; `weights` above therefore lacks it). The full
    /// symbol range, zeros for absent symbols — feed to
    /// `huff0_encoder::HuffmanTable::build_from_code_lengths`.
    pub fn code_lengths(&self) -> &[u8] {
        &self.bits
    }

    /// Completely empty the table then repopulate as a replica
    /// of `other`. `bit_ranks` rides along with `bits` so the lazy X1
    /// materialization of an X2-built table stays correct on a clone.
    pub fn reinit_from(&mut self, other: &Self) {
        self.reset();
        self.packed.extend_from_slice(&other.packed);
        self.weights.extend_from_slice(&other.weights);
        self.max_num_bits = other.max_num_bits;
        self.bits.extend_from_slice(&other.bits);
        self.bit_ranks.extend_from_slice(&other.bit_ranks);
        self.x2.extend_from_slice(&other.x2);
        self.flat_len = other.flat_len;
        self.flat_syms.extend_from_slice(&other.flat_syms);
        self.flat_pairs.extend_from_slice(&other.flat_pairs);
        self.fse_table.reinit_from(&other.fse_table);
    }

    /// Copy the built table state into `out` for the description-keyed
    /// cache, arming the payload's debug poison walls.
    pub(crate) fn snapshot_cached(&self, out: &mut CachedHuffman, ctx: &str) {
        cache_poison_assert(&out.packed, ctx);
        out.packed.clear();
        out.packed.extend_from_slice(&self.packed);
        cache_poison_fill(&mut out.packed);
        cache_poison_assert(&out.weights, ctx);
        out.weights.clear();
        out.weights.extend_from_slice(&self.weights);
        cache_poison_fill(&mut out.weights);
        out.max_num_bits = self.max_num_bits;
        cache_poison_assert(&out.bits, ctx);
        out.bits.clear();
        out.bits.extend_from_slice(&self.bits);
        cache_poison_fill(&mut out.bits);
        cache_poison_assert(&out.bit_ranks, ctx);
        out.bit_ranks.clear();
        out.bit_ranks.extend_from_slice(&self.bit_ranks);
        cache_poison_fill(&mut out.bit_ranks);
        cache_poison_assert(&out.x2, ctx);
        out.x2.clear();
        out.x2.extend_from_slice(&self.x2);
        cache_poison_fill(&mut out.x2);
        out.flat_len = self.flat_len;
        cache_poison_assert(&out.flat_syms, ctx);
        out.flat_syms.clear();
        out.flat_syms.extend_from_slice(&self.flat_syms);
        cache_poison_fill(&mut out.flat_syms);
        cache_poison_assert(&out.flat_pairs, ctx);
        out.flat_pairs.clear();
        out.flat_pairs.extend_from_slice(&self.flat_pairs);
        cache_poison_fill(&mut out.flat_pairs);
    }

    /// Restore a table snapshot produced by [`Self::snapshot_cached`]. The
    /// weights-FSE scratch table stays as it was; `read_weights` rebuilds it
    /// before any read.
    pub(crate) fn restore_cached(&mut self, src: &CachedHuffman, ctx: &str) {
        cache_poison_assert(&src.packed, ctx);
        self.packed.clear();
        self.packed.extend_from_slice(&src.packed);
        cache_poison_assert(&src.weights, ctx);
        self.weights.clear();
        self.weights.extend_from_slice(&src.weights);
        self.max_num_bits = src.max_num_bits;
        cache_poison_assert(&src.bits, ctx);
        self.bits.clear();
        self.bits.extend_from_slice(&src.bits);
        cache_poison_assert(&src.bit_ranks, ctx);
        self.bit_ranks.clear();
        self.bit_ranks.extend_from_slice(&src.bit_ranks);
        cache_poison_assert(&src.x2, ctx);
        self.x2.clear();
        self.x2.extend_from_slice(&src.x2);
        self.flat_len = src.flat_len;
        cache_poison_assert(&src.flat_syms, ctx);
        self.flat_syms.clear();
        self.flat_syms.extend_from_slice(&src.flat_syms);
        cache_poison_assert(&src.flat_pairs, ctx);
        self.flat_pairs.clear();
        self.flat_pairs.extend_from_slice(&src.flat_pairs);
    }

    /// Completely empty the table of all data.
    pub fn reset(&mut self) {
        self.packed.clear();
        self.weights.clear();
        self.max_num_bits = 0;
        self.bits.clear();
        self.bit_ranks.clear();
        self.x2.clear();
        self.flat_len = 0;
        self.flat_syms.clear();
        self.flat_pairs.clear();
        self.fse_table.reset();
    }

    /// Read from `source` and decode the input, populating the huffman decoding table.
    ///
    /// Returns the number of bytes read.
    pub fn build_decoder(&mut self, source: &[u8]) -> Result<u32, HuffmanTableError> {
        self.packed.clear();

        let bytes_used = self.read_weights(source)?;
        self.build_table_from_weights()?;
        self.fill_decode_tables();
        Ok(bytes_used)
    }

    /// Read the tree description and build only the decode table the section
    /// will decode through: the double-symbol X2 table when `use_x2` selects
    /// it, otherwise the single-symbol X1 table. The X2 path skips the X1
    /// materialization, mirroring `HUF_readDTableX2_wksp`, which builds the
    /// double-symbol table straight off the weights; the decode paths that
    /// read the X1 table re-derive it lazily through `materialize_x1_table`.
    ///
    /// Returns the number of bytes read.
    pub(crate) fn build_decoder_selected(
        &mut self,
        source: &[u8],
        use_x2: bool,
    ) -> Result<u32, HuffmanTableError> {
        self.packed.clear();

        let bytes_used = self.read_weights(source)?;
        self.build_table_from_weights()?;
        if use_x2 {
            self.build_x2_table();
        }
        if !use_x2 {
            self.fill_decode_tables();
        }
        Ok(bytes_used)
    }

    /// Build the single-symbol X1 table when it is missing, as an X2
    /// build leaves it empty. Idempotent: an already-materialized table
    /// is left untouched.
    pub(crate) fn materialize_x1_table(&mut self) {
        if self.packed.is_empty() {
            self.fill_decode_tables();
        }
    }

    /// The decode table packed as u16 entries: `(symbol << 8) | num_bits`.
    /// Allows a single load per decoded symbol.
    pub(crate) fn packed_table(&self) -> &[u16] {
        &self.packed
    }

    /// Read weights from the provided source.
    ///
    /// The huffman table is represented in the input data as a list of weights.
    /// After the header, weights are read, then a Huffman decoding table
    /// can be constructed using that list of weights.
    ///
    /// Returns the number of bytes read.
    fn read_weights(&mut self, source: &[u8]) -> Result<u32, HuffmanTableError> {
        use HuffmanTableError as err;

        if source.is_empty() {
            return Err(err::SourceIsEmpty);
        }
        let header = source[0];
        let mut bits_read = 8;

        // If the header byte is less than 128, the series of weights is
        // compressed using two interleaved FSE streams that share a
        // distribution table.
        if let 0..=127 = header {
            let fse_stream = &source[1..];
            if header as usize > fse_stream.len() {
                return Err(err::NotEnoughBytesForWeights {
                    got_bytes: fse_stream.len(),
                    expected_bytes: header,
                });
            }
            // fse decompress weights
            let bytes_used_by_fse_header = self.fse_table.build_decoder(fse_stream, 6)?;

            if bytes_used_by_fse_header > header as usize {
                return Err(err::FSETableUsedTooManyBytes {
                    used: bytes_used_by_fse_header,
                    available_bytes: header,
                });
            }

            vprintln!(
                "Building fse table for huffman weights used: {}",
                bytes_used_by_fse_header
            );
            // Huffman headers are compressed using two interleaved
            // FSE bitstreams, where the first state (decoder) handles
            // even symbols, and the second handles odd symbols.
            let mut dec1 = FSEDecoder::new(&self.fse_table);
            let mut dec2 = FSEDecoder::new(&self.fse_table);

            let compressed_start = bytes_used_by_fse_header;
            let compressed_length = header as usize - bytes_used_by_fse_header;

            let compressed_weights = &fse_stream[compressed_start..];
            if compressed_weights.len() < compressed_length {
                return Err(err::NotEnoughBytesToDecompressWeights {
                    have: compressed_weights.len(),
                    need: compressed_length,
                });
            }
            let compressed_weights = &compressed_weights[..compressed_length];
            let mut br = BitReaderReversed::new(compressed_weights);

            bits_read += (bytes_used_by_fse_header + compressed_length) * 8;

            // The bitstream must end (in reading order: start) with padding
            // zeros and a single 1 marker; more than 7 zeros means the
            // stream is corrupt.
            if !br.skip_padding_marker() {
                return Err(err::ExtraPadding { skipped_bits: 9 });
            }

            dec1.init_state(&mut br)?;
            dec2.init_state(&mut br)?;

            self.weights.clear();

            // The two decoders take turns decoding a single symbol and updating their state.
            loop {
                let w = dec1.decode_symbol();
                self.weights.push(w);
                dec1.update_state(&mut br);

                if br.bits_remaining() <= -1 {
                    // collect final states
                    self.weights.push(dec2.decode_symbol());
                    break;
                }

                let w = dec2.decode_symbol();
                self.weights.push(w);
                dec2.update_state(&mut br);

                if br.bits_remaining() <= -1 {
                    // collect final states
                    self.weights.push(dec1.decode_symbol());
                    break;
                }
                // maximum number of weights is 255 because we use u8 symbols and the last
                // weight is inferred from the sum of all others
                if self.weights.len() > 255 {
                    return Err(err::TooManyWeights {
                        got: self.weights.len(),
                    });
                }
            }
            // The two exhaustion breaks above skip the in-loop bound, and the
            // inferred last weight would push a 257th symbol past the u8
            // alphabet (aliasing symbol 256 onto 0 in the table fill).
            if self.weights.len() > 255 {
                return Err(err::TooManyWeights {
                    got: self.weights.len(),
                });
            }
        } else {
            // If the header byte is greater than or equal to 128,
            // weights are directly represented, where each weight is
            // encoded directly as a 4 bit field. The weights will
            // always be encoded with full bytes, meaning if there's
            // an odd number of weights, the last weight will still
            // occupy a full byte.
            // weights are directly encoded
            let weights_raw = &source[1..];
            let num_weights = header - 127;
            self.weights.resize(num_weights as usize, 0);

            let bytes_needed = if num_weights.is_multiple_of(2) {
                num_weights as usize / 2
            } else {
                (num_weights as usize / 2) + 1
            };

            if weights_raw.len() < bytes_needed {
                return Err(err::NotEnoughBytesInSource {
                    got: weights_raw.len(),
                    need: bytes_needed,
                });
            }

            for idx in 0..num_weights {
                if idx % 2 == 0 {
                    self.weights[idx as usize] = weights_raw[idx as usize / 2] >> 4;
                } else {
                    self.weights[idx as usize] = weights_raw[idx as usize / 2] & 0xf;
                }
                bits_read += 4;
            }
        }

        let bytes_read = if bits_read % 8 == 0 {
            bits_read / 8
        } else {
            (bits_read / 8) + 1
        };
        Ok(bytes_read as u32)
    }

    /// Once the weights have been read from the data, you can decode the weights
    /// into a table, and use that table to decode the actual compressed data.
    ///
    /// This fills `bits`, `max_num_bits` and the `bit_ranks` rank counts the
    /// table fills build on; the decode tables themselves are the caller's
    /// to materialize (`build_decoder`, `build_decoder_selected`).
    fn build_table_from_weights(&mut self) -> Result<(), HuffmanTableError> {
        use HuffmanTableError as err;

        // invalidate the double-symbol table: it is only valid for the exact
        // weights this call rebuilds from, and is re-created on demand by
        // `build_x2_table` (treeless blocks reuse whatever was last built)
        self.x2.clear();
        self.flat_len = 0;
        self.flat_syms.clear();
        self.flat_pairs.clear();

        self.bits.clear();
        self.bits.resize(self.weights.len() + 1, 0);

        let mut weight_sum: u32 = 0;
        let mut weight_one_count = 0usize;
        for w in &self.weights {
            if *w > MAX_MAX_NUM_BITS {
                return Err(err::WeightBiggerThanMaxNumBits { got: *w });
            }
            weight_one_count += usize::from(*w == 1);
            weight_sum += if *w > 0 {
                1_u32 << (*w - 1)
            } else {
                0
            };
        }

        if weight_sum == 0 {
            return Err(err::MissingWeights);
        }

        let max_bits = highest_bit_set(weight_sum) as u8;
        // Enforce the format's 11-bit code cap before any table state is
        // published: the fast loops' `64 - tl` shifts and 7-byte reload
        // retreat (literals_section_decoder) and the X2 table's fixed 2^11
        // window are sound only for tl <= 11, and `max_num_bits` must not
        // outlive a failed build over stale (or cleared) arrays.
        if max_bits > MAX_MAX_NUM_BITS {
            return Err(err::MaxBitsTooHigh { got: max_bits });
        }
        let left_over = (1 << max_bits) - weight_sum;

        // left_over must be power of two
        if !left_over.is_power_of_two() {
            return Err(err::LeftoverIsNotAPowerOf2 { got: left_over });
        }

        let last_weight = highest_bit_set(left_over) as u8;

        // libzstd's tree-validity check (HUF_readStats): the maximum-weight
        // class (weight 1, inferred last weight included) must hold an even
        // count of at least two symbols. Complete-but-non-canonical weight
        // sets (e.g. raw [2, 2] with the inferred 3) parse Kraft-exact yet
        // cannot come from a real Huffman tree, so libzstd rejects them.
        // (The odd half is already implied by the leftover power-of-two
        // check; it stays for structural parity with the reference.)
        let rank_one = weight_one_count + usize::from(last_weight == 1);
        if rank_one < 2 || rank_one % 2 == 1 {
            return Err(err::InvalidWeightOneCount { got: rank_one });
        }

        let mut bit_ranks = [0u32; 13];
        for symbol in 0..self.weights.len() {
            let bits = if self.weights[symbol] > 0 {
                max_bits + 1 - self.weights[symbol]
            } else {
                0
            };
            self.bits[symbol] = bits;
            bit_ranks[bits as usize] += 1;
        }

        let last_bits = max_bits + 1 - last_weight;
        self.bits[self.weights.len()] = last_bits;
        bit_ranks[last_bits as usize] += 1;
        self.max_num_bits = max_bits;

        let rank_len = (max_bits + 1) as usize;
        self.bit_ranks.clear();
        self.bit_ranks.extend_from_slice(&bit_ranks[..rank_len]);
        self.build_flat_tables();
        Ok(())
    }

    /// Detect a uniform code (every present symbol at the same length `L`,
    /// Kraft-exact, so exactly `2^L` symbols) with `2L <= 11` and build its
    /// code-to-symbol and two-symbol tables. Code values follow the table
    /// fill: the single rank's symbols in ascending order.
    fn build_flat_tables(&mut self) {
        self.flat_len = 0;
        self.flat_syms.clear();
        self.flat_pairs.clear();
        let l = self.max_num_bits as usize;
        if l == 0 || 2 * l > 11 || self.bit_ranks[l] != (1 << l) {
            return;
        }
        for (sym, &b) in self.bits.iter().enumerate() {
            if b as usize == l {
                self.flat_syms.push(sym as u8);
            }
        }
        debug_assert_eq!(self.flat_syms.len(), 1 << l);
        let n = 1usize << (2 * l);
        self.flat_pairs.resize(n, 0);
        let mask = (1usize << l) - 1;
        for (idx, dst) in self.flat_pairs.iter_mut().enumerate() {
            let first = self.flat_syms[idx >> l];
            let second = self.flat_syms[idx & mask];
            *dst = u16::from_le_bytes([first, second]);
        }
        self.flat_len = l as u8;
    }

    /// Common code length of a uniform code with `2L <= 11`, else 0.
    pub(crate) fn flat_len(&self) -> u8 {
        self.flat_len
    }

    /// Symbol for each code value of the uniform code; exactly
    /// `1 << flat_len` entries when `flat_len != 0`.
    pub(crate) fn flat_syms(&self) -> &[u8] {
        &self.flat_syms
    }

    /// Two-symbol lookup for a uniform code: index is the `2*flat_len`-bit
    /// field with the first code in its high half, value is the pair of
    /// symbols with the first in the low byte. Exactly `1 << (2 * flat_len)`
    /// entries when `flat_len != 0`; `build_flat_tables` is the only builder
    /// and the cache snapshot copies `flat_len` with both tables.
    pub(crate) fn flat_pairs(&self) -> &[u16] {
        &self.flat_pairs
    }

    /// Fill `packed` from `bits` and `bit_ranks` rank by rank, the port of
    /// libzstd's `HUF_readDTableX1_wksp` fill: a counting sort groups the
    /// symbols by code length, then each rank's spans are written in symbol
    /// order. The layout is the rank offsets' sum: rank `bits` owns its
    /// symbols' spans in ascending symbol order. The previous scatter form
    /// interleaved span lengths 1 and 2^10 between adjacent symbols, and that
    /// interleaving was dll100's largest decode branch-miss lump.
    ///
    /// A span's width depends only on its rank, so its store shape is
    /// dispatched once per rank and not once per symbol: one 16-bit store at
    /// width one, one 32-bit store at width two, 64-bit chunks up to width
    /// eight and sixteen-entry chunks above it, the reference's own
    /// `switch (length)` shape.
    fn fill_decode_tables(&mut self) {
        let max_bits = self.max_num_bits as usize;

        // `sorted` buckets the symbols by code length; bucket 0 (absent
        // symbols) is sorted along so the placement pass needs no branch.
        let mut sorted = [0u8; 256];
        let mut rank_begin = [0u16; 12];
        let mut acc = 0usize;
        for (bits, &count) in self.bit_ranks.iter().enumerate() {
            rank_begin[bits] = acc as u16;
            acc += count as usize;
        }
        debug_assert_eq!(acc, self.bits.len());
        let mut rank_next = rank_begin;
        for (symbol, &bits) in self.bits.iter().enumerate() {
            let slot = &mut rank_next[bits as usize];
            sorted[*slot as usize] = symbol as u8;
            *slot += 1;
        }

        self.packed.clear();
        // Every slot is written by the rank spans below: their lengths sum to
        // 1 << max_bits by the Kraft equality, so the fill writes into spare
        // capacity and publishes the length once the spans have tiled it.
        self.packed.reserve(1 << max_bits);
        let dst = self.packed.spare_capacity_mut().as_mut_ptr().cast::<u16>();

        // SAFETY: `dst` addresses the `1 << max_bits` spare slots reserved
        // above, and the rank spans tile that window exactly (the Kraft
        // equality `debug_assert`ed below), so every store lands inside it.
        unsafe {
            // longest codes first: the regions grow from index 0 in this
            // order, so one running cursor covers the whole table
            let mut idx = 0usize;
            for bits in (1..=max_bits).rev() {
                let len = 1usize << (max_bits - bits);
                let num_bits = bits as u16;
                let begin = rank_begin[bits] as usize;
                let end = rank_next[bits] as usize;
                let symbols = &sorted[begin..end];
                match len {
                    1 => {
                        for &symbol in symbols {
                            // the decode loops' one-load view: (symbol << 8) | num_bits
                            dst.add(idx)
                                .write_unaligned(((symbol as u16) << 8) | num_bits);
                            idx += 1;
                        }
                    },
                    2 => {
                        for &symbol in symbols {
                            let entry = ((symbol as u16) << 8) | num_bits;
                            dst.add(idx)
                                .cast::<u32>()
                                .write_unaligned(fill_x1_pair(entry));
                            idx += 2;
                        }
                    },
                    4 => {
                        for &symbol in symbols {
                            let entry = ((symbol as u16) << 8) | num_bits;
                            dst.add(idx)
                                .cast::<u64>()
                                .write_unaligned(fill_x1_quad(entry));
                            idx += 4;
                        }
                    },
                    8 => {
                        for &symbol in symbols {
                            let entry = ((symbol as u16) << 8) | num_bits;
                            let quad = fill_x1_quad(entry);
                            // every store through `p` is unaligned
                            #[allow(clippy::cast_ptr_alignment)]
                            let p = dst.add(idx).cast::<u64>();
                            p.write_unaligned(quad);
                            p.add(1).write_unaligned(quad);
                            idx += 8;
                        }
                    },
                    _ => {
                        // lengths are powers of two, so a wide rank holds a
                        // whole number of sixteen-entry chunks
                        debug_assert!(len >= 16);
                        for &symbol in symbols {
                            let entry = ((symbol as u16) << 8) | num_bits;
                            let quad = fill_x1_quad(entry);
                            // every store through `base` is unaligned
                            #[allow(clippy::cast_ptr_alignment)]
                            let base = dst.add(idx).cast::<u64>();
                            for u in (0..len).step_by(16) {
                                let p = base.add(u / 4);
                                p.write_unaligned(quad);
                                p.add(1).write_unaligned(quad);
                                p.add(2).write_unaligned(quad);
                                p.add(3).write_unaligned(quad);
                            }
                            idx += len;
                        }
                    },
                }
            }
            // Kraft equality: the span lengths sum to the table size, which
            // is what makes the spare-capacity write below publish only
            // written slots. A malformed rank census fails here in debug
            // builds.
            debug_assert_eq!(idx, 1 << max_bits, "rank spans do not tile the table");
        }
        // SAFETY: the spans above tile `[0, 1 << max_bits)` exactly
        // (`debug_assert_eq`), and every slot was written through
        // `spare_capacity_mut`.
        unsafe { self.packed.set_len(1 << max_bits) };
    }

    /// The per-symbol scatter fill this table used before the rank-grouped
    /// port, kept as the equivalence reference for `fill_decode_tables`.
    /// Derives the region starts from `bit_ranks` itself, so it runs as a
    /// standalone rebuild over a cleared `packed`.
    #[cfg(test)]
    fn fill_decode_tables_scatter(&mut self) {
        let max_bits = self.max_num_bits as usize;
        let mut rank_indexes = [0usize; 12];
        rank_indexes[max_bits] = 0;
        for bits in (1..=max_bits).rev() {
            rank_indexes[bits - 1] =
                rank_indexes[bits] + self.bit_ranks[bits] as usize * (1 << (max_bits - bits));
        }

        self.packed.clear();
        self.packed.resize(1 << max_bits, 0);
        for symbol in 0..self.bits.len() {
            let bits_for_symbol = self.bits[symbol] as usize;
            if bits_for_symbol != 0 {
                // allocate code for the symbol and set in the table
                // a code ignores all max_bits - bits[symbol] bits, so it gets
                // a range that spans all of those in the decoding table
                let base_idx = rank_indexes[bits_for_symbol];
                let len = 1usize << (max_bits - bits_for_symbol);
                rank_indexes[bits_for_symbol] += len;
                for idx in 0..len {
                    self.packed[base_idx + idx] = ((symbol as u16) << 8) | bits_for_symbol as u16;
                }
            }
        }
    }

    /// Build the double-symbol (X2) decoding table from the current weights.
    ///
    /// Port of libzstd's `HUF_readDTableX2_wksp` / `HUF_fillDTableX2`. The table
    /// has a fixed size of 2^11 entries (HUF_DECODER_FAST_TABLELOG): each
    /// single-symbol code owns the slice of indices sharing its prefix, and
    /// whenever at least one more shortest code fits into the remaining window
    /// bits the entries of that slice are upgraded to decode two symbols per
    /// lookup (level 2), consuming the summed bit count.
    ///
    /// Must be called after `build_table_from_weights`: the rank statistics
    /// come off the `bit_ranks` that call filled.
    // The rank walks index by `n`, `w` and `s`, and the iterator forms
    // re-roll this per-block rebuild's codegen: the census feeds `n` and
    // `w` into the arithmetic beside the lookup.
    #[allow(clippy::needless_range_loop)]
    pub(crate) fn build_x2_table(&mut self) {
        /// X2 entries are indexed by the top 11 bits of the bit window.
        const TARGET_LOG: i32 = 11;

        let tl = self.max_num_bits as i32;
        debug_assert!((1..=11).contains(&tl));
        let nb_bits_baseline = tl + 1;

        // rank_stats[w] = number of symbols with huffman weight w (1..=tl),
        // read off `bit_ranks` without a pass over bits: bit_ranks[n] counts
        // the code length n incl. the inferred last symbol, and a weight-w
        // symbol has code length nb_bits_baseline - w.
        let mut rank_stats = [0u32; 13];
        let mut max_w = 0usize;
        for n in 1..=tl as usize {
            let count = self.bit_ranks[n];
            if count > 0 {
                let w = nb_bits_baseline as usize - n;
                rank_stats[w] = count;
                max_w = max_w.max(w);
            }
        }

        let min_bits = nb_bits_baseline - max_w as i32; // shortest code length
        let scale_log = nb_bits_baseline - TARGET_LOG; // ≤ 0
        let rescale = TARGET_LOG - tl - 1;

        // sort symbols by weight: starts[w]..ends[w] is the weight-w range.
        // bits.len() caps at 256 (at most 255 written weights plus the
        // inferred last symbol), so the sort lives on the stack instead of a
        // per-build heap vec.
        let mut starts = [0u32; 14];
        let mut next = 0u32;
        for w in 1..=max_w {
            starts[w] = next;
            next += rank_stats[w];
        }
        let mut sorted = [0u8; 256];
        let sorted_fill = &mut sorted[..next as usize];
        let mut ends = starts;
        for (sym, &b) in self.bits.iter().enumerate() {
            if b == 0 {
                continue;
            }
            let w = (nb_bits_baseline - b as i32) as usize;
            sorted_fill[ends[w] as usize] = sym as u8;
            ends[w] += 1;
        }

        // rank_val0[w] = start of the weight-w span inside the 2^11 table;
        // a weight-w symbol owns 2^(w + rescale) slots there.
        let mut rank_val0 = [0u32; 13];
        let mut acc = 0u32;
        for w in 1..=max_w {
            rank_val0[w] = acc;
            acc += rank_stats[w] << (w as i32 + rescale) as u32;
        }
        debug_assert_eq!(acc, 1 << TARGET_LOG);

        // rank_val[consumed][w] = offset of the weight-w second symbols inside
        // the span of a first symbol that consumed `consumed` bits.
        let mut rank_val = [[0u32; 13]; 12];
        for consumed in min_bits..=(TARGET_LOG - min_bits) {
            for w in 1..=max_w {
                rank_val[consumed as usize][w] = rank_val0[w] >> consumed;
            }
        }

        self.x2.clear();
        // The class spans below tile the 2^11 window by the Kraft equality,
        // so they write every entry: the fill runs over spare capacity and
        // publishes the length once the spans are laid.
        self.x2.reserve(1 << TARGET_LOG);
        let sorted_all = &sorted[..next as usize];

        // Fill through a raw cursor over the 2^11 window, the reference's own
        // shape: every span lands inside the window because the rank spans
        // sum to the table size by the Kraft equality asserted above, and the
        // span fills pair their stores per two entries.
        let dt = self.x2.spare_capacity_mut().as_mut_ptr().cast::<u32>();
        // Debug-only count of the slots the class spans actually write; the
        // Kraft equality is what lets `set_len` publish them unchecked.
        #[cfg(debug_assertions)]
        let mut written = 0usize;
        // SAFETY: `dt` points at the 2^11-entry spare capacity just reserved;
        // every `dt.add(start + off)` base stays inside it because each weight
        // class's runs tile its own 2^11 span (rank_val0 construction).
        unsafe {
            for w in 1..=max_w {
                let nb_bits = nb_bits_baseline - w as i32;
                let begin = starts[w] as usize;
                let end = ends[w] as usize;
                if begin == end {
                    continue;
                }
                if TARGET_LOG - nb_bits >= min_bits {
                    // Enough room after the code for at least the shortest
                    // second code: upgrade every entry of the span to
                    // two-symbol entries.
                    let length = 1usize << (TARGET_LOG - nb_bits);
                    let min_weight = (nb_bits + scale_log).max(1) as usize;
                    let rv = &rank_val[nb_bits as usize];
                    // The span width, continuation offset and packed bit
                    // fields of a second code depend only on the class pair
                    // (w, w2), so they are derived once per class pair.
                    let mut span2 = [0usize; 13];
                    let mut off2 = [0usize; 13];
                    let mut head2 = [0u32; 13];
                    for w2 in min_weight..=max_w {
                        let total_bits = nb_bits_baseline - w2 as i32 + nb_bits;
                        span2[w2] = 1usize << (TARGET_LOG - total_bits);
                        off2[w2] = rv[w2] as usize;
                        head2[w2] = ((total_bits as u32) << 16) | (2 << 24);
                    }
                    // continuations whose remaining bits are too few for any
                    // second code keep decoding a single symbol
                    let skip = off2[min_weight];
                    let single_head = ((nb_bits as u32) << 16) | (1 << 24);
                    let mut start = rank_val0[w] as usize;
                    for s in begin..end {
                        let seq = sorted_all[s] as u32;
                        let p = dt.add(start);
                        for i in 0..skip {
                            p.add(i).write_unaligned(seq | single_head);
                        }
                        for w2 in min_weight..=max_w {
                            let seconds = &sorted_all[starts[w2] as usize..ends[w2] as usize];
                            let target = dt.add(start + off2[w2]);
                            let head = head2[w2];
                            let span = span2[w2];
                            if span == 2 {
                                // The dominant width: one 64-bit pair store
                                // per second symbol, the span dispatch hoisted
                                // out of the symbol loop.
                                fill_x2_pair_span2(target, seq, head, seconds);
                            } else {
                                fill_x2_pair_span_dyn(target, span, seq, head, seconds);
                            }
                        }
                        start += length;
                    }
                    // one first symbol's runs plus its single-symbol head
                    // cover exactly this class's `length`
                    #[cfg(debug_assertions)]
                    {
                        written += length * (end - begin);
                    }
                } else {
                    // no room for a second symbol: single-symbol entries
                    let span = 1usize << (TARGET_LOG - nb_bits);
                    let single_head = ((nb_bits as u32) << 16) | (1 << 24);
                    let start = rank_val0[w] as usize;
                    let mut p = dt.add(start);
                    let symbols = &sorted_all[begin..end];
                    match span {
                        1 => {
                            for &sym in symbols {
                                p.write_unaligned((sym as u32) | single_head);
                                p = p.add(1);
                            }
                        },
                        2 => {
                            // The u32 slots stay 4-byte aligned; the pair
                            // writes go through unaligned stores.
                            #[allow(clippy::cast_ptr_alignment)]
                            let mut q = p.cast::<u64>();
                            for &sym in symbols {
                                let entry = (sym as u32) | single_head;
                                let pair = (u64::from(entry) << 32) | u64::from(entry);
                                q.write_unaligned(pair);
                                q = q.add(1);
                            }
                        },
                        _ => {
                            for &sym in symbols {
                                fill_x2_span(p, span, (sym as u32) | single_head);
                                p = p.add(span);
                            }
                        },
                    }
                    // one class's runs cover exactly this class's `length`
                    #[cfg(debug_assertions)]
                    {
                        written += span * (end - begin);
                    }
                }
            }
        }
        // Kraft equality: the class spans tile the whole 2^11 window, so every
        // slot `set_len` publishes below was written. A malformed rank census
        // fails here in debug builds instead of exposing spare capacity.
        #[cfg(debug_assertions)]
        debug_assert_eq!(written, 1 << TARGET_LOG, "rank spans do not tile the table");
        // SAFETY: the spans above write every entry of the reserved window
        // (`debug_assert_eq` above).
        unsafe { self.x2.set_len(1 << TARGET_LOG) };
    }

    /// The per-symbol-pair fill this table used before the class-hoisted form,
    /// kept as the equivalence reference for `build_x2_table`: it re-derives
    /// every slice bound and packed field per symbol pair, so the fast fill
    /// may never drift from the semantics it defines.
    #[cfg(test)]
    fn build_x2_table_reference(&mut self) {
        /// X2 entries are indexed by the top 11 bits of the bit window.
        const TARGET_LOG: i32 = 11;

        let tl = self.max_num_bits as i32;
        debug_assert!((1..=11).contains(&tl));
        let nb_bits_baseline = tl + 1;

        let mut rank_stats = [0u32; 13];
        let mut max_w = 0usize;
        for &b in &self.bits {
            if b == 0 {
                continue;
            }
            let w = (nb_bits_baseline - b as i32) as usize;
            rank_stats[w] += 1;
            max_w = max_w.max(w);
        }

        let min_bits = nb_bits_baseline - max_w as i32; // shortest code length
        let scale_log = nb_bits_baseline - TARGET_LOG; // ≤ 0
        let rescale = TARGET_LOG - tl - 1;

        let mut starts = [0u32; 14];
        let mut next = 0u32;
        for w in 1..=max_w {
            starts[w] = next;
            next += rank_stats[w];
        }
        let mut sorted = vec![0u8; next as usize];
        let mut ends = starts;
        for (sym, &b) in self.bits.iter().enumerate() {
            if b == 0 {
                continue;
            }
            let w = (nb_bits_baseline - b as i32) as usize;
            sorted[ends[w] as usize] = sym as u8;
            ends[w] += 1;
        }

        let mut rank_val0 = [0u32; 13];
        let mut acc = 0u32;
        for w in 1..=max_w {
            rank_val0[w] = acc;
            acc += rank_stats[w] << (w as i32 + rescale) as u32;
        }
        debug_assert_eq!(acc, 1 << TARGET_LOG);

        let mut rank_val = [[0u32; 13]; 12];
        for consumed in min_bits..=(TARGET_LOG - min_bits) {
            for w in 1..=max_w {
                rank_val[consumed as usize][w] = rank_val0[w] >> consumed;
            }
        }

        self.x2.clear();
        self.x2.resize(1 << TARGET_LOG, 0);
        let dt = &mut self.x2;

        let pack =
            |sequence: u32, nb_bits: u32, length: u32| sequence | (nb_bits << 16) | (length << 24);

        for w in 1..=max_w {
            let nb_bits = nb_bits_baseline - w as i32;
            let begin = starts[w] as usize;
            let end = ends[w] as usize;
            if TARGET_LOG - nb_bits >= min_bits {
                let length = 1usize << (TARGET_LOG - nb_bits);
                let min_weight = (nb_bits + scale_log).max(1) as usize;
                let rv = &rank_val[nb_bits as usize];
                let mut start = rank_val0[w] as usize;
                for s in begin..end {
                    let base_seq = sorted[s];
                    let skip = rv[min_weight] as usize;
                    dt[start..start + skip].fill(pack(base_seq as u32, nb_bits as u32, 1));
                    for w2 in min_weight..=max_w {
                        let total_bits = nb_bits_baseline - w2 as i32 + nb_bits;
                        let span = 1usize << (TARGET_LOG - total_bits);
                        let mut base = start + rv[w2] as usize;
                        for &second in &sorted[starts[w2] as usize..ends[w2] as usize] {
                            let double = pack(
                                base_seq as u32 | ((second as u32) << 8),
                                total_bits as u32,
                                2,
                            );
                            dt[base..base + span].fill(double);
                            base += span;
                        }
                    }
                    start += length;
                }
            } else {
                let span = 1usize << (TARGET_LOG - nb_bits);
                let mut start = rank_val0[w] as usize;
                for &sym in &sorted[begin..end] {
                    dt[start..start + span].fill(pack(sym as u32, nb_bits as u32, 1));
                    start += span;
                }
            }
        }
    }

    /// The double-symbol table, empty when it was not built for the current
    /// table description.
    pub(crate) fn x2_table(&self) -> &[u32] {
        &self.x2
    }
}

impl Default for HuffmanTable {
    fn default() -> Self {
        Self::new()
    }
}

/// One X1 entry replicated across a 32-bit store (two table slots).
#[inline]
fn fill_x1_pair(entry: u16) -> u32 {
    let b = entry.to_ne_bytes();
    u32::from_ne_bytes([b[0], b[1], b[0], b[1]])
}

/// One X1 entry replicated across a 64-bit store (four table slots).
#[inline]
fn fill_x1_quad(entry: u16) -> u64 {
    let b = fill_x1_pair(entry).to_ne_bytes();
    u64::from_ne_bytes([b[0], b[1], b[2], b[3], b[0], b[1], b[2], b[3]])
}

/// Fill `span` consecutive X2 entries with `entry`, the reference fill's own
/// shape (`HUF_fillDTableX2ForWeight`): spans are powers of two, every even
/// span rides one unaligned 64-bit store per entry pair, and wide spans write
/// eight entries per iteration.
///
/// # Safety
/// The caller must guarantee `[p, p + span)` stays inside the table.
#[inline(always)]
unsafe fn fill_x2_span(p: *mut u32, span: usize, entry: u32) {
    let pair = (u64::from(entry) << 32) | u64::from(entry);
    // SAFETY: the caller's `[p, p + span)` bound covers every store below.
    unsafe {
        match span {
            1 => p.write_unaligned(entry),
            2 => p.cast::<u64>().write_unaligned(pair),
            4 => {
                p.cast::<u64>().write_unaligned(pair);
                p.add(2).cast::<u64>().write_unaligned(pair);
            },
            8 => {
                p.cast::<u64>().write_unaligned(pair);
                p.add(2).cast::<u64>().write_unaligned(pair);
                p.add(4).cast::<u64>().write_unaligned(pair);
                p.add(6).cast::<u64>().write_unaligned(pair);
            },
            _ => {
                // spans above eight are powers of two, so the eight-entry
                // iteration tiles them exactly
                let end = p.add(span);
                let mut q = p;
                while q < end {
                    q.cast::<u64>().write_unaligned(pair);
                    q.add(2).cast::<u64>().write_unaligned(pair);
                    q.add(4).cast::<u64>().write_unaligned(pair);
                    q.add(6).cast::<u64>().write_unaligned(pair);
                    q = q.add(8);
                }
            },
        }
    }
}

/// Dominant class-pair width: `first | (second << 8) | head` written as one
/// 64-bit pair store per second symbol, the span dispatch hoisted out of the
/// symbol loop.
///
/// # Safety
/// The caller must guarantee `[p, p + 2 * seconds.len())` stays inside the
/// table.
#[inline(always)]
#[allow(clippy::cast_ptr_alignment)]
unsafe fn fill_x2_pair_span2(p: *mut u32, first: u32, head: u32, seconds: &[u8]) {
    let mut q = p.cast::<u64>();
    for &second in seconds {
        let entry = first | ((second as u32) << 8) | head;
        let pair = (u64::from(entry) << 32) | u64::from(entry);
        // SAFETY: the caller's bound covers this symbol's two slots.
        unsafe {
            q.write_unaligned(pair);
            q = q.add(1);
        }
    }
}

/// Span widths other than two keep the class-pair dispatch: the width's
/// store sequence is chosen once per (first, second) class pair instead of
/// once per second symbol.
///
/// # Safety
/// The caller must guarantee `[p, p + span * seconds.len())` stays inside the
/// table.
#[inline(always)]
#[allow(clippy::cast_ptr_alignment)]
unsafe fn fill_x2_pair_span_dyn(p: *mut u32, span: usize, first: u32, head: u32, seconds: &[u8]) {
    match span {
        1 => {
            let mut q = p;
            for &second in seconds {
                // SAFETY: the caller's bound covers this symbol's slot.
                unsafe { q.write_unaligned(first | ((second as u32) << 8) | head) };
                // SAFETY: one slot advances inside the caller's region.
                unsafe { q = q.add(1) };
            }
        },
        4 => {
            let mut q = p.cast::<u64>();
            for &second in seconds {
                let entry = first | ((second as u32) << 8) | head;
                let pair = (u64::from(entry) << 32) | u64::from(entry);
                // SAFETY: the caller's bound covers this symbol's four slots.
                unsafe {
                    q.write_unaligned(pair);
                    q.add(1).write_unaligned(pair);
                    q = q.add(2);
                }
            }
        },
        8 => {
            let mut q = p.cast::<u64>();
            for &second in seconds {
                let entry = first | ((second as u32) << 8) | head;
                let pair = (u64::from(entry) << 32) | u64::from(entry);
                // SAFETY: the caller's bound covers this symbol's eight slots.
                unsafe {
                    q.write_unaligned(pair);
                    q.add(1).write_unaligned(pair);
                    q.add(2).write_unaligned(pair);
                    q.add(3).write_unaligned(pair);
                    q = q.add(4);
                }
            }
        },
        _ => {
            let mut q = p;
            for &second in seconds {
                // SAFETY: the caller's bound covers this symbol's `span` slots.
                unsafe { fill_x2_span(q, span, first | ((second as u32) << 8) | head) };
                // SAFETY: one span stays inside the caller's region.
                unsafe { q = q.add(span) };
            }
        },
    }
}

/// Assert that the provided value is greater than zero, and returns the
/// 32 - the number of leading zeros
fn highest_bit_set(x: u32) -> u32 {
    assert!(x > 0);
    u32::BITS - x.leading_zeros()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Raw (4-bit) weight description: header 128 + count, then the nibbles
    /// (high first), the trailing low nibble of an odd count is padding.
    fn raw_table(weights: &[u8]) -> Vec<u8> {
        let mut out = vec![127 + weights.len() as u8];
        for pair in weights.chunks(2) {
            let lo = if pair.len() == 2 {
                pair[1]
            } else {
                0
            };
            out.push((pair[0] << 4) | lo);
        }
        out
    }

    #[test]
    fn rejects_weight_sets_without_rank_one_symbols() {
        // [2, 2] closes Kraft-exact with the inferred weight 3, but an empty
        // maximum-weight class cannot come from a real Huffman tree
        // (libzstd's rankStats[1] < 2 check).
        let mut t = HuffmanTable::new();
        match t.build_decoder(&raw_table(&[2, 2])) {
            Err(HuffmanTableError::InvalidWeightOneCount { got: 0 }) => {},
            other => panic!("expected InvalidWeightOneCount(0), got {other:?}"),
        }
        // [3] has the same shape one weight class up.
        let mut t = HuffmanTable::new();
        match t.build_decoder(&raw_table(&[3])) {
            Err(HuffmanTableError::InvalidWeightOneCount { got: 0 }) => {},
            other => panic!("expected InvalidWeightOneCount(0), got {other:?}"),
        }
    }

    #[test]
    fn accepts_canonical_weight_sets() {
        // [2, 1]: the inferred weight 1 closes an even weight-1 pair.
        let mut t = HuffmanTable::new();
        let src = raw_table(&[2, 1]);
        assert_eq!(t.build_decoder(&src).unwrap(), src.len() as u32);
        assert_eq!(t.max_num_bits, 2);
        // [1, 1, 1, 1]: four 3-bit codes plus the inferred 1-bit code.
        let mut t = HuffmanTable::new();
        let src = raw_table(&[1, 1, 1, 1]);
        assert_eq!(t.build_decoder(&src).unwrap(), src.len() as u32);
        assert_eq!(t.max_num_bits, 3);
        // A single written weight is the two-symbol minimum (header 128).
        let mut t = HuffmanTable::new();
        let src = raw_table(&[1]);
        assert_eq!(t.build_decoder(&src).unwrap(), src.len() as u32);
        assert_eq!(t.max_num_bits, 1);
    }

    /// Deterministic xorshift64 stream for the fill equivalence generator.
    fn rng_next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    /// A random valid weight list built in the slot domain: the inferred
    /// last symbol's span is reserved first, the remaining 2^max_bits slots
    /// are split into random aligned spans, and the set is rejected unless
    /// it satisfies the rank-one-even tree rule and the 255-symbol cap.
    /// `tail` biases the walk towards weight 1 to 3 for long-tail shapes.
    fn gen_weight_set(state: &mut u64, tail: bool) -> Option<Vec<u8>> {
        let r = |state: &mut u64, n: u64| rng_next(state) % n;
        let max_bits = 1 + r(state, 11);
        let last_weight = 1 + r(state, max_bits);
        let mut budget = (1u32 << max_bits) - (1u32 << (last_weight - 1));
        let mut weights = Vec::new();
        while budget > 0 {
            if weights.len() >= 248 {
                return None;
            }
            // 2^(hbs(budget)-1) <= budget, so any weight up to hbs(budget) fits
            let top = (32 - budget.leading_zeros()) as u64;
            let w = 1 + r(
                state,
                if tail {
                    top.min(3)
                } else {
                    top
                },
            );
            weights.push(w as u8);
            budget -= 1 << (w - 1);
        }
        let ones = weights.iter().fold(0usize, |n, &w| n + usize::from(w == 1))
            + usize::from(last_weight == 1);
        if ones < 2 || !ones.is_multiple_of(2) {
            return None;
        }
        // decorrelate symbol id from weight magnitude
        for i in (1..weights.len()).rev() {
            let j = (rng_next(state) as usize) % (i + 1);
            weights.swap(i, j);
        }
        Some(weights)
    }

    /// The class-hoisted X2 fill and the per-symbol-pair reference must
    /// produce identical `x2` tables for every valid weight distribution:
    /// the double-symbol table is a pure function of the weights, and the
    /// hoisted fill may never drift from the pair-by-pair semantics the
    /// reference defines.
    #[test]
    fn x2_fill_matches_reference() {
        let mut state = 0x0fed_cba9_8765_4321u64;
        let mut sets: Vec<Vec<u8>> = vec![vec![1], vec![1, 1, 1, 1]];
        for mb in 1..=7u32 {
            sets.push(vec![1; (1 << mb) - 1]);
        }
        let mut trials = 0;
        while trials < 400 {
            let tail = rng_next(&mut state) % 4 < 2;
            if let Some(weights) = gen_weight_set(&mut state, tail) {
                sets.push(weights);
                trials += 1;
            }
        }
        let mut eligible = 0;
        for (n, weights) in sets.iter().enumerate() {
            // raw 4-bit descriptions cap at 128 weights; FSE-encode the wide
            // ones and every sixteenth set to cover both weights-header paths
            let src = if weights.len() <= 128 && (n % 16 != 0 || weights.len() < 4) {
                raw_table(weights)
            } else {
                fse_table(weights)
            };
            let mut fast = HuffmanTable::new();
            assert_eq!(fast.build_decoder(&src).unwrap() as usize, src.len());
            fast.build_x2_table();
            let mut reference = HuffmanTable::new();
            reference.build_decoder(&src).unwrap();
            reference.build_x2_table_reference();
            assert_eq!(fast.x2, reference.x2, "x2 mismatch for {weights:?}");
            eligible += usize::from(!fast.x2.is_empty());
        }
        // Every valid distribution builds a table: the cost model, not a
        // per-table pairing gate, decides whether X2 runs.
        assert_eq!(
            eligible,
            sets.len(),
            "only {eligible} of {} sets built a table",
            sets.len()
        );
    }

    /// The selected build must yield the same tables the full build produces:
    /// an X2-selected description skips the X1 materialization, so `x2` must
    /// be bit-identical to the two-table build's, `packed` must stay empty
    /// while the X2 table is present, and the lazy materialization must
    /// re-derive the exact `packed` the full build wrote. X1-armed
    /// descriptions must materialize the single-symbol table right away, and
    /// a clone of an X2-built table must still be able to.
    #[test]
    fn selected_build_matches_full_build() {
        let mut state = 0x1357_9bdf_2468_ace0u64;
        let mut sets: Vec<Vec<u8>> = vec![vec![1], vec![1, 1, 1, 1]];
        for mb in 1..=7u32 {
            sets.push(vec![1; (1 << mb) - 1]);
        }
        let mut trials = 0;
        while trials < 400 {
            let tail = rng_next(&mut state) % 4 < 2;
            if let Some(weights) = gen_weight_set(&mut state, tail) {
                sets.push(weights);
                trials += 1;
            }
        }
        for (n, weights) in sets.iter().enumerate() {
            let src = if weights.len() <= 128 && (n % 16 != 0 || weights.len() < 4) {
                raw_table(weights)
            } else {
                fse_table(weights)
            };
            let mut full = HuffmanTable::new();
            assert_eq!(full.build_decoder(&src).unwrap() as usize, src.len());
            full.build_x2_table();

            let mut selected = HuffmanTable::new();
            assert_eq!(
                selected.build_decoder_selected(&src, true).unwrap() as usize,
                src.len()
            );
            assert_eq!(selected.x2, full.x2, "x2 mismatch for {weights:?}");

            // the clone of an X2-built table carries the rank counts, so its
            // lazy materialization stays correct without a rebuild
            let mut clone = HuffmanTable::new();
            clone.reinit_from(&selected);

            assert!(
                !selected.x2.is_empty(),
                "X2 table not built for {weights:?}"
            );
            assert!(
                selected.packed.is_empty(),
                "X2 build kept the X1 table for {weights:?}"
            );
            selected.materialize_x1_table();
            assert_eq!(
                selected.packed, full.packed,
                "materialized packed mismatch for {weights:?}"
            );
            // idempotent on an already-materialized table
            selected.materialize_x1_table();
            assert_eq!(selected.packed, full.packed);

            clone.materialize_x1_table();
            assert_eq!(
                clone.packed, full.packed,
                "clone materialized packed mismatch for {weights:?}"
            );

            let mut x1_armed = HuffmanTable::new();
            assert_eq!(
                x1_armed.build_decoder_selected(&src, false).unwrap() as usize,
                src.len()
            );
            assert!(x1_armed.x2.is_empty());
            assert_eq!(
                x1_armed.packed, full.packed,
                "packed mismatch for {weights:?}"
            );
        }
    }

    /// The rank-grouped fill and the scatter reference must produce identical
    /// `decode` and `packed` tables for every valid weight distribution: the
    /// table is a pure function of the weights, and the fast fill may never
    /// drift from the scatter semantics the format defines.
    #[test]
    fn rank_grouped_fill_matches_scatter() {
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut sets: Vec<Vec<u8>> = vec![
            vec![1],
            vec![1, 1, 1, 1],
            // one set per span class in one table: weights 7/6/5/4/3/1/1/1
            // tile 2^7 slots as spans 64/32/16/8/4 plus three single-slot
            // ranks, so every store shape of the rank dispatch runs
            vec![7, 6, 5, 4, 3, 1, 1, 1],
        ];
        for mb in 1..=7u32 {
            sets.push(vec![1; (1 << mb) - 1]);
        }
        let mut trials = 0;
        while trials < 400 {
            let tail = rng_next(&mut state) % 4 < 2;
            if let Some(weights) = gen_weight_set(&mut state, tail) {
                sets.push(weights);
                trials += 1;
            }
        }
        for (n, weights) in sets.iter().enumerate() {
            // raw 4-bit descriptions cap at 128 weights; FSE-encode the wide
            // ones and every sixteenth set to cover both weights-header paths
            let src = if weights.len() <= 128 && (n % 16 != 0 || weights.len() < 4) {
                raw_table(weights)
            } else {
                fse_table(weights)
            };
            let mut ranked = HuffmanTable::new();
            assert_eq!(ranked.build_decoder(&src).unwrap() as usize, src.len());
            let mut scattered = HuffmanTable::new();
            scattered.build_decoder(&src).unwrap();
            scattered.fill_decode_tables_scatter();
            assert_eq!(
                ranked.packed, scattered.packed,
                "packed mismatch for {weights:?}"
            );
        }
    }

    /// FSE-compressed weights description (the same pipeline
    /// `write_table_desc` produces) for hand-chosen weight lists.
    fn fse_table(weights: &[u8]) -> Vec<u8> {
        use crate::{bit_io::BitWriter, fse::fse_encoder};

        let mut counts = [0u32; 12];
        let mut max_w = 0usize;
        for &w in weights {
            counts[w as usize] += 1;
            max_w = max_w.max(w as usize);
        }
        let n = weights.len();
        let table_log = fse_encoder::optimal_table_log(6, n, max_w);
        let mut norm = [0i32; 12];
        assert!(fse_encoder::normalize_count(
            &mut norm, table_log, &counts, n, max_w, false
        ));
        let mut fse = fse_encoder::FseBuildScratch::default();
        let table =
            fse_encoder::build_table_from_probabilities_into(&norm[..=max_w], table_log, &mut fse);
        let mut body = Vec::new();
        {
            let mut bits = BitWriter::from(&mut body);
            let mut encoder = fse_encoder::FSEEncoder::new(table, &mut bits);
            encoder.encode_interleaved(weights);
            encoder.finish(&mut fse);
            bits.flush();
        }
        let mut out = Vec::with_capacity(body.len() + 1);
        out.push(body.len() as u8);
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn fse_weights_decode_count_bound() {
        // 251 ones + 2 twos: sum 255, leftover 1, rank-1 count 252 — the
        // maximum legal written-weight count (255 with the inferred one).
        let weights: Vec<u8> = core::iter::repeat_n(1, 251)
            .chain(core::iter::repeat_n(2, 2))
            .collect();
        let src = fse_table(&weights);
        let mut t = HuffmanTable::new();
        assert_eq!(t.build_decoder(&src).unwrap(), src.len() as u32);
        assert_eq!(t.weights(), &weights[..]);
        assert_eq!(t.max_num_bits, 8);

        // One more weight exceeds the u8 alphabet once the last symbol is
        // inferred; the count bound must reject it on every exit path of
        // the interleaved decode loop.
        let weights: Vec<u8> = core::iter::repeat_n(1, 252)
            .chain(core::iter::repeat_n(2, 4))
            .collect();
        let src = fse_table(&weights);
        let mut t = HuffmanTable::new();
        match t.build_decoder(&src) {
            Err(HuffmanTableError::TooManyWeights { got }) => assert_eq!(got, 256),
            other => panic!("expected TooManyWeights(256), got {other:?}"),
        }
    }

    /// Like [`fse_table`] but the NCount additionally declares the weight
    /// symbol `declared` (probability 1) that the encoded weight list never
    /// emits — the shape that probes the alphabet cap independent of the
    /// decoded weight set.
    fn fse_table_with_declared(weights: &[u8], declared: usize) -> Vec<u8> {
        use crate::{bit_io::BitWriter, fse::fse_encoder};

        // 64 slots at accuracy log 6: 40/20/3 for the emitted weights 0/1/2
        // plus 1 for the declared-but-never-emitted symbol.
        let mut norm = [0i32; 14];
        norm[0] = 40;
        norm[1] = 20;
        norm[2] = 3;
        norm[declared] = 1;
        let mut fse = fse_encoder::FseBuildScratch::default();
        let table = fse_encoder::build_table_from_probabilities_into(&norm, 6, &mut fse);
        let mut body = Vec::new();
        {
            let mut bits = BitWriter::from(&mut body);
            let mut encoder = fse_encoder::FSEEncoder::new(table, &mut bits);
            encoder.encode_interleaved(weights);
            encoder.finish(&mut fse);
            bits.flush();
        }
        let mut out = Vec::with_capacity(body.len() + 1);
        out.push(body.len() as u8);
        out.extend_from_slice(&body);
        out
    }

    /// The weight-alphabet NCount is capped at symbol 11 (HUF_TABLELOG_MAX-1):
    /// libzstd's FSE workspace sizing in HUF_readStats rejects anything above
    /// at the table read — even when the symbol is never emitted, a shape no
    /// Kraft/tablelog bound on the decoded weights can reject. Verified
    /// against libzstd v1.5.7: declared 11 parses, 12+ returns tableLog_tooLarge.
    #[test]
    fn weight_fse_alphabet_cap() {
        use crate::decoding::errors::FSETableError;

        let weights: Vec<u8> = core::iter::repeat_n(1, 251)
            .chain(core::iter::repeat_n(2, 2))
            .collect();
        // Boundary: symbol 11 declared but never emitted still parses.
        let src = fse_table_with_declared(&weights, 11);
        let mut t = HuffmanTable::new();
        assert_eq!(t.build_decoder(&src).unwrap(), src.len() as u32);
        assert_eq!(t.weights(), &weights[..]);
        // One past the cap: rejected at the NCount read.
        let src = fse_table_with_declared(&weights, 12);
        let mut t = HuffmanTable::new();
        match t.build_decoder(&src) {
            Err(HuffmanTableError::FSETableError(FSETableError::TooManySymbols { got })) => {
                assert_eq!(got, 13);
            },
            other => panic!("expected TooManySymbols(13), got {other:?}"),
        }
    }
}

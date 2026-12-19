use alloc::{boxed::Box, vec::Vec};

use crate::{bit_io::BitWriter, fse::fse_encoder};

pub(crate) struct HuffmanEncoder<'output, 'table, V: AsMut<Vec<u8>>> {
    table: &'table HuffmanTable,
    writer: &'output mut BitWriter<V>,
}

impl<V: AsMut<Vec<u8>>> HuffmanEncoder<'_, '_, V> {
    pub fn new<'o, 't>(
        table: &'t HuffmanTable,
        writer: &'o mut BitWriter<V>,
    ) -> HuffmanEncoder<'o, 't, V> {
        HuffmanEncoder { table, writer }
    }

    /// Encodes the data using the provided table
    /// Writes
    /// * Table description
    /// * Encoded data
    /// * Padding bits to fill up last byte
    #[cfg(any(test, feature = "fuzz_exports"))]
    pub fn encode(&mut self, data: &[u8], with_table: bool) {
        self.encode_with(
            data,
            with_table,
            &mut fse_encoder::FseBuildScratch::default(),
            &mut HuffScratch::default(),
        );
    }

    /// [`Self::encode`] with pooled build scratch: repeated small-block
    /// encodes recycle the package-merge and FSE weight-table buffers
    /// instead of allocating per call.
    #[cfg(any(test, feature = "fuzz_exports"))]
    pub fn encode_with(
        &mut self,
        data: &[u8],
        with_table: bool,
        fse: &mut fse_encoder::FseBuildScratch,
        huff: &mut HuffScratch,
    ) {
        if with_table {
            self.write_table_with(fse, huff);
        }
        Self::encode_stream(self.table, self.writer, data);
    }

    /// The four-stream form without a table description: the caller appended
    /// the description (byte-aligned) beforehand or chose the treeless form.
    pub(crate) fn encode4x_only(&mut self, data: &[u8]) {
        // The quarter split needs three non-degenerate segments plus at
        // least one byte for the fourth stream's end marker (the caller's
        // one-vs-four gate only ever passes >= 256, but the slicing below
        // panics below 6).
        assert!(data.len() >= 6);

        // Split data in 4 equally sized parts (the last one might be a bit smaller than the rest)
        let split_size = data.len().div_ceil(4);
        let src1 = &data[..split_size];
        let src2 = &data[split_size..split_size * 2];
        let src3 = &data[split_size * 2..split_size * 3];
        let src4 = &data[split_size * 3..];

        // Reserve space for the jump table, will be changed later
        let size_idx = self.writer.index();
        self.writer.write_bits(0u16, 16);
        self.writer.write_bits(0u16, 16);
        self.writer.write_bits(0u16, 16);

        // Write the 4 streams, noting the sizes of the encoded streams
        let index_before = self.writer.index();
        Self::encode_stream(self.table, self.writer, src1);
        let size1 = (self.writer.index() - index_before) / 8;

        let index_before = self.writer.index();
        Self::encode_stream(self.table, self.writer, src2);
        let size2 = (self.writer.index() - index_before) / 8;

        let index_before = self.writer.index();
        Self::encode_stream(self.table, self.writer, src3);
        let size3 = (self.writer.index() - index_before) / 8;

        Self::encode_stream(self.table, self.writer, src4);

        // Sanity check, if this doesn't hold we produce a broken stream
        assert!(u16::try_from(size1).is_ok());
        assert!(u16::try_from(size2).is_ok());
        assert!(u16::try_from(size3).is_ok());

        // Update the jumptable with the real sizes
        self.writer.change_bits(size_idx, size1 as u16, 16);
        self.writer.change_bits(size_idx + 16, size2 as u16, 16);
        self.writer.change_bits(size_idx + 32, size3 as u16, 16);
    }

    /// The one-stream form without a table description: the caller appended
    /// the description (byte-aligned) beforehand or chose the treeless form.
    pub(crate) fn encode_stream_only(&mut self, data: &[u8]) {
        Self::encode_stream(self.table, self.writer, data);
    }

    /// Encode one stream and pad it to fill the last byte
    fn encode_stream<VV: AsMut<Vec<u8>>>(
        table: &HuffmanTable,
        writer: &mut BitWriter<VV>,
        data: &[u8],
    ) {
        // The batched writer performs the same bit accumulation as one
        // write_bits call per symbol (data reversed, since the format reads
        // the stream back to front), so the output is bit-identical.
        writer.write_packed_codes_rev(
            &table.packed,
            &table.aligned,
            table.uniform_nb,
            table.max_nb_bits,
            data,
        );

        let bits_to_fill = writer.misaligned();
        if bits_to_fill == 0 {
            writer.write_bits(1u32, 8);
        } else {
            writer.write_bits(1u32, bits_to_fill);
        }
    }

    #[cfg(any(test, feature = "fuzz_exports"))]
    fn write_table_with(&mut self, fse: &mut fse_encoder::FseBuildScratch, huff: &mut HuffScratch) {
        write_table_desc(self.table, fse, huff);
        self.writer.append_bytes(&huff.desc);
    }
}

/// Serialize the table's weight description into `scratch.desc` (cleared
/// first), libzstd-exact (`HUF_writeCTable_wksp` + `HUF_compressWeights`):
/// FSE-compressed weights when they beat the raw 4-bit form under libzstd's
/// gate, raw 4-bit weights otherwise. The last symbol's weight is never
/// written (the decoder derives it from the Kraft sum).
pub(crate) fn write_table_desc(
    table: &HuffmanTable,
    fse: &mut fse_encoder::FseBuildScratch,
    scratch: &mut HuffScratch,
) {
    table.write_weights_into(&mut scratch.wire_weights);
    let n = scratch.wire_weights.len() - 1; // dont encode last weight
    write_weights_desc_from(
        &scratch.wire_weights[..n],
        fse,
        &mut scratch.desc,
        &mut scratch.desc_fse,
    );
}

/// [`write_table_desc`] over weights already in the caller's buffers
/// (`weights` excludes the last symbol's weight, which the decoder derives
/// from the Kraft sum).
fn write_weights_desc_from(
    weights: &[u8],
    fse: &mut fse_encoder::FseBuildScratch,
    desc: &mut Vec<u8>,
    desc_fse: &mut Vec<u8>,
) {
    desc.clear();
    let n = weights.len();
    if n >= 4 {
        // libzstd's HUF_compressWeights pre-checks: single-symbol and
        // all-distinct weight streams compress worse than the raw form.
        let mut counts = [0u32; MAX_CODE_LENGTH + 1];
        for &w in weights {
            // SAFETY: every weight comes from a HuffmanTable code length,
            // capped at MAX_CODE_LENGTH by the table builders.
            unsafe { *counts.get_unchecked_mut(w as usize) += 1 };
        }
        let mut max_w = 0usize;
        let mut max_count = 0u32;
        for (w, &c) in counts.iter().enumerate() {
            if c != 0 {
                max_w = w;
            }
            if c > max_count {
                max_count = c;
            }
        }
        let mut norm = [0i32; MAX_CODE_LENGTH + 1];
        let mut table_log = 5u8;
        let normalized = if max_count != n as u32 && max_count > 1 {
            table_log = fse_encoder::optimal_table_log(6, n, max_w);
            fse_encoder::normalize_count(&mut norm, table_log, &counts, n, max_w, false)
        } else {
            false
        };
        if normalized {
            let fse_table = fse_encoder::build_table_from_probabilities_into_no_low(
                &norm[..=max_w],
                table_log,
                fse,
            );
            if write_fse_weights(fse_table, weights, desc_fse, fse) {
                let fse_len = desc_fse.len();
                // libzstd's FSE-vs-raw gate in HUF_writeCTable_wksp. The raw
                // form's header cannot count past 128 weights, so wider
                // alphabets keep the FSE form unconditionally. fse_len < 128
                // keeps the header byte below the raw-form range (128): a
                // Kraft-valid table's weight stream tops out at ~1.9
                // bits/symbol plus the table description, so a longer form
                // means an invariant broke.
                if fse_len > 1 && fse_len < 128 && (fse_len < n / 2 || n > 128) {
                    desc.push(fse_len as u8);
                    desc.extend_from_slice(desc_fse);
                    return;
                }
            }
        } else if n > 128 {
            // Only reachable with a single distinct weight over more than
            // 128 symbols (a uniform code over a full 256-symbol alphabet;
            // the literals entropy gate keeps compressible blocks away from
            // it, direct table dumps do not): the raw form cannot address
            // the header and a one-symbol FSE table has only zero-bit
            // entries, which no stream can terminate. Park one state on an
            // unused weight value so the dominant symbol keeps >= 1-bit
            // entries.
            let phantom = if max_w == MAX_CODE_LENGTH {
                MAX_CODE_LENGTH - 1
            } else {
                max_w + 1
            };
            let mut norm = [0i32; MAX_CODE_LENGTH + 1];
            norm[max_w] = 31;
            norm[phantom] = 1;
            let fse_table = fse_encoder::build_table_from_probabilities_into_no_low(
                &norm[..=phantom.max(max_w)],
                5,
                fse,
            );
            if write_fse_weights(fse_table, weights, desc_fse, fse) {
                let fse_len = desc_fse.len();
                if fse_len < 128 {
                    desc.push(fse_len as u8);
                    desc.extend_from_slice(desc_fse);
                    return;
                }
            }
        }
    }
    // Raw 4-bit weights; the header counts the stored (non-last) weights.
    // Reaching here with n > 128 would wrap the header byte into the FSE
    // range and emit a corrupt description (unreachable per the entropy
    // bound above).
    assert!(n <= 128, "raw weight form cannot address {n} weights");
    desc.push(n as u8 + 127);
    let (pairs, remainder) = weights.as_chunks::<2>();
    for pair in pairs {
        desc.push((pair[0] << 4) | pair[1]);
    }
    if !remainder.is_empty() {
        desc.push(remainder[0] << 4);
    }
}

/// Build the Huffman table from counts without its canonical encoding form:
/// fills the scratch wire weights and returns the alphabet length
/// (`counts.len()`), the fresh table's compressed size in bytes
/// (`ceil(sum(count * length) / 8)`) and whether `cover` (when given) can
/// encode every live symbol of `counts`. Pair with
/// [`write_weights_desc_scratch`] + [`finish_table_from_scratch`] only when
/// the fresh table is actually adopted.
pub(crate) fn build_lengths_weights_into(
    counts: &[usize],
    total: usize,
    max_symbol: usize,
    cover: Option<&HuffmanTable>,
    scratch: &mut HuffScratch,
) -> (usize, usize, bool) {
    assert!(counts.len() <= 256);
    let n = counts.len();
    let cover_nsym = cover.map(|t| t.nsym as usize);
    let cover_packed = cover
        .filter(|t| n <= t.nsym as usize)
        .map(|t| &t.packed[..n]);
    let (cost_bits, cover_ok) = build_lengths_plan(
        counts,
        optimal_literal_log_for(total, max_symbol),
        cover_packed,
        scratch,
    );
    let encodable = cover_nsym.is_none_or(|nsym| n <= nsym) && cover_ok;
    (n, cost_bits.div_ceil(8), encodable)
}

/// Serialize the weight description of the plan left in `scratch` by
/// [`build_lengths_weights_into`] (the last symbol's weight is not written).
pub(crate) fn write_weights_desc_scratch(
    n: usize,
    fse: &mut fse_encoder::FseBuildScratch,
    scratch: &mut HuffScratch,
) {
    let weights = &scratch.weights[..n - 1];
    write_weights_desc_from(weights, fse, &mut scratch.desc, &mut scratch.desc_fse);
}

/// Lower bound on the serialized length [`write_weights_desc_scratch`]
/// produces for the plan in `scratch` (`n` counts, `n - 1` wire weights),
/// for 4 to 128 weights where both the raw and FSE forms are possible. The
/// raw form's length is exact when the FSE form is skipped; otherwise the
/// bound charges the exact serialized FSE table description and each stepped
/// symbol's minimum transition width (`acc_log` for a one-state symbol,
/// `acc_log - ceil(log2 prob))` otherwise) plus both final states and the
/// end marker. The last two weights seed the initial states and emit no
/// transition word. A hash-collision-free table never makes a symbol
/// cheaper than its normalized probability's ceil width, so the bound never
/// exceeds the real description length.
#[cold]
#[inline(never)]
pub(crate) fn desc_length_floor(n: usize, scratch: &mut HuffScratch) -> usize {
    let m = n - 1;
    debug_assert!((4..=128).contains(&m));
    let last_two = [scratch.weights[m - 2], scratch.weights[m - 1]];
    // Copy the wire weights out of the scratch borrow so the same call can
    // reuse `desc_fse` for the exact FSE table-description byte count.
    let mut weights = [0u8; 128];
    weights[..m].copy_from_slice(&scratch.weights[..m]);
    desc_len_floor_from_weights(&weights[..m], last_two, &mut scratch.desc_fse)
}

#[inline(always)]
fn desc_len_floor_from_weights(weights: &[u8], last_two: [u8; 2], desc_fse: &mut Vec<u8>) -> usize {
    let m = weights.len();
    let raw_len = 1 + m.div_ceil(2);
    let mut counts = [0u32; MAX_CODE_LENGTH + 1];
    for &w in weights {
        counts[w as usize] += 1;
    }
    let mut max_w = 0usize;
    let mut max_count = 0u32;
    for (w, &c) in counts.iter().enumerate() {
        if c != 0 {
            max_w = w;
        }
        if c > max_count {
            max_count = c;
        }
    }
    // Both pre-checks that send the serialized form to raw 4-bit weights.
    if max_count == m as u32 || max_count <= 1 {
        return raw_len;
    }
    let table_log = fse_encoder::optimal_table_log(6, m, max_w);
    let mut norm = [0i32; MAX_CODE_LENGTH + 1];
    if !fse_encoder::normalize_count(&mut norm, table_log, &counts, m, max_w, false) {
        return raw_len;
    }
    let acc_log = u32::from(table_log);
    let mut bits_lb = 0u64;
    for (w, &c) in counts[..=max_w].iter().enumerate() {
        if c != 0 {
            bits_lb += u64::from(c) * min_nb_bits(norm[w], acc_log);
        }
    }
    for w in last_two {
        bits_lb -= min_nb_bits(norm[w as usize], acc_log);
    }
    bits_lb += 2 * u64::from(acc_log) + 1;
    let stream_bytes = bits_lb.div_ceil(8) as usize;
    // Exact table-description bytes from the real serializer.
    desc_fse.clear();
    {
        let mut bits = BitWriter::from(&mut *desc_fse);
        fse_encoder::write_ncount(&norm[..=max_w], table_log, &mut bits);
        bits.flush();
    }
    let fse_floor = 1 + desc_fse.len() + stream_bytes;
    // A failing FSE gate falls back to the raw form; both outcomes bound the
    // real length from below.
    fse_floor.min(raw_len)
}

/// Minimum bits one transition of a symbol with normalized count `prob`
/// emits: one-state symbols (`prob == 1` with `use_low_prob == false`) always
/// emit `acc_log` bits, wider symbols emit either `acc_log - ceil(log2 prob)`
/// or one bit more.
#[inline(always)]
fn min_nb_bits(prob: i32, acc_log: u32) -> u64 {
    if prob <= 1 {
        return u64::from(acc_log);
    }
    let p = prob as u32;
    let prob_log = 32 - (p - 1).leading_zeros();
    u64::from(acc_log - prob_log)
}

/// Finish the candidate plan in `scratch` as an encoding table (its packed
/// and aligned boxes come from the scratch pool).
pub(crate) fn finish_table_from_scratch(n: usize, scratch: &mut HuffScratch) -> HuffmanTable {
    let aligned = scratch.take_aligned();
    let packed = scratch.take_packed();
    build_from_weights_slice(&scratch.weights[..n], aligned, packed)
}

/// FSE-encode `weights` with `table` into `out` (cleared first). Returns
/// false when the stream cannot be built (normalization corner cases).
fn write_fse_weights(
    table: fse_encoder::FSETable,
    weights: &[u8],
    out: &mut Vec<u8>,
    fse: &mut fse_encoder::FseBuildScratch,
) -> bool {
    out.clear();
    {
        let mut bits = BitWriter::from(&mut *out);
        let mut encoder = fse_encoder::FSEEncoder::new(table, &mut bits);
        encoder.encode_interleaved_weights(weights);
        encoder.finish(fse);
        // Materialize the stream's trailing byte: the writer keeps
        // unflushed bits in its accumulator, and this buffer would be
        // dropped right here.
        bits.flush();
    }
    true
}

#[derive(Clone)]
pub struct HuffmanTable {
    /// Alphabet prefix length: symbols at or beyond it are dead by
    /// construction (`nb` reads as 0).
    nsym: u16,
    /// Per-symbol codes packed as `(code << 4) | num_bits` so the encoding
    /// loop loads one u16 instead of an 8-byte tuple (the table stays fully
    /// L1-resident). Weight redistribution caps codes at 9 bits, so the
    /// packing cannot overflow. Boxed and pooled through the build scratch
    /// so moving a table between the block outcome and the encoder state
    /// stays a pointer move instead of half a kilobyte.
    packed: Box<[u16; 256]>,
    /// Left-aligned form for the dual-accumulator stream loop: the code in
    /// the top `nb` bits of a u64, `nb` in the low nibble. One load feeds
    /// the container shift, the OR and the bit counter. Pooled behind the
    /// build scratch: dead symbols are never read, so the box is recycled
    /// without clearing.
    aligned: Box<[u64; 256]>,
    /// The common code length when every symbol shares one length (flat
    /// alphabets such as 9..16 symbols), zero otherwise. Fixed-length codes
    /// let the stream encoder pack two symbols per byte without the
    /// variable-length accumulation chain.
    uniform_nb: u8,
    /// Upper bound on the table's longest code length (its table log),
    /// selecting the stream writer's container round geometry.
    max_nb_bits: u8,
}

impl HuffmanTable {
    // Only the round-trip helpers (huff0::round_trip*) need raw-count tables.
    #[cfg(any(test, feature = "fuzz_exports"))]
    pub fn build_from_data(data: &[u8]) -> Self {
        let mut counts = [0; 256];
        let mut max = 0;
        for x in data {
            counts[*x as usize] += 1;
            max = max.max(*x);
        }

        Self::build_from_counts(&counts[..=max as usize])
    }

    /// Build from the format's per-symbol code lengths (0 = symbol
    /// absent), e.g. a dictionary table's
    /// (`huff0_decoder::HuffmanTable::code_lengths`).
    pub fn build_from_code_lengths(lengths: &[u8]) -> Self {
        let max_len = lengths.iter().copied().max().unwrap_or(1) as usize;
        let weights: Vec<usize> = lengths
            .iter()
            .map(|&len| {
                if len == 0 {
                    0
                } else {
                    max_len - len as usize + 1
                }
            })
            .collect();
        Self::build_from_weights(&weights)
    }

    #[cfg(any(test, feature = "fuzz_exports"))]
    pub fn build_from_counts(counts: &[usize]) -> Self {
        assert!(counts.len() <= 256);
        let mut scratch = HuffScratch::default();
        Self::build_from_counts_into(counts, &mut scratch)
    }

    /// The pooled [`Self::build_from_counts`]: the tree-walk scratch and
    /// the aligned-form box are recycled through `scratch`.
    pub(crate) fn build_from_counts_into(counts: &[usize], scratch: &mut HuffScratch) -> Self {
        let mut total = 0usize;
        let mut max_symbol = 0usize;
        for (sym, &c) in counts.iter().enumerate() {
            total += c;
            if c > 0 {
                max_symbol = sym;
            }
        }
        let (n, ..) = build_lengths_weights_into(counts, total, max_symbol, None, scratch);
        finish_table_from_scratch(n, scratch)
    }

    /// Return the packed and aligned buffers to the build pool (see
    /// [`HuffScratch`]); the table must not be used afterwards.
    pub(crate) fn recycle_aligned(self, scratch: &mut HuffScratch) {
        scratch.recycle_aligned(self.aligned);
        scratch.recycle_packed(self.packed);
    }

    pub fn build_from_weights(weights: &[usize]) -> Self {
        assert!(weights.len() <= 256);
        assert!(weights.iter().all(|&w| w <= MAX_CODE_LENGTH));
        let mut narrow = [0u8; 256];
        for (dst, &w) in narrow.iter_mut().zip(weights.iter()) {
            *dst = w as u8;
        }
        build_from_weights_slice(
            &narrow[..weights.len()],
            Box::new([0; 256]),
            Box::new([0; 256]),
        )
    }

    /// Per-symbol code lengths (0 = symbol not covered by the table).
    /// Feeds the matcher's literal-cost pricing feedback (see
    /// `Matcher::note_literal_costs`).
    pub(crate) fn code_lengths(&self) -> [u8; 256] {
        let mut lens = [0u8; 256];
        for (i, &p) in self.packed.iter().enumerate() {
            lens[i] = (p & 0xf) as u8;
        }
        lens
    }

    /// libzstd's HUF_estimateCompressedSize: the exact cost of coding
    /// `counts` under this table, rounded up to bytes. `counts` may be
    /// shorter or longer than the table's alphabet (entries past it count
    /// zero bits either way).
    pub(crate) fn estimate_compressed_size(&self, counts: &[usize]) -> usize {
        counts
            .iter()
            .enumerate()
            .map(|(s, &c)| c * (self.packed[s] & 0xf) as usize)
            .sum::<usize>()
            .div_ceil(8)
    }

    /// A symbol's code length in bits, 0 for symbols the table does
    /// not carry.
    pub(crate) fn code_bits(&self, symbol: u8) -> u8 {
        (self.packed[symbol as usize] & 0xf) as u8
    }

    /// Per-symbol wire weights into a recycled buffer (the format's
    /// weight form; see [`write_table_desc`]).
    pub(crate) fn write_weights_into(&self, out: &mut Vec<u8>) {
        out.clear();
        let packed = &self.packed[..self.nsym as usize];
        let max = packed.iter().map(|p| (p & 0xf) as u8).max().unwrap();
        out.extend(packed.iter().map(|p| {
            let nb = (p & 0xf) as u8;
            if nb == 0 {
                0
            } else {
                max - nb + 1
            }
        }));
    }

    pub fn can_encode(&self, other: &Self) -> Option<usize> {
        if other.nsym > self.nsym {
            return None;
        }
        let mut sum = 0;
        for s in 0..other.nsym as usize {
            let (other_nb, self_nb) = ((other.packed[s] & 0xf) as u8, (self.packed[s] & 0xf) as u8);
            if other_nb != 0 && self_nb == 0 {
                return None;
            }
            sum += other_nb.abs_diff(self_nb) as usize;
        }
        Some(sum)
    }
}

/// Core of [`HuffmanTable::build_from_weights`] over u8 weights and
/// caller-owned packed and aligned-form buffers (pooled by the `scratch`
/// variants).
fn build_from_weights_slice(
    weights: &[u8],
    aligned: Box<[u64; 256]>,
    mut packed: Box<[u16; 256]>,
) -> HuffmanTable {
    debug_assert!(weights.iter().all(|&w| w <= MAX_CODE_LENGTH as u8));
    debug_assert!(weights.len() <= 256);
    let mut bucket_counts = [0u16; MAX_CODE_LENGTH + 1];
    for &weight in weights {
        // SAFETY: the public entry and every internal builder cap weights at
        // MAX_CODE_LENGTH; the slice length fits the 256-symbol table.
        unsafe { *bucket_counts.get_unchecked_mut(weight as usize) += 1 };
    }
    let mut bucket_start = [0u16; MAX_CODE_LENGTH + 1];
    let mut total = 0u16;
    // Uniform-code detection rides along: every live symbol shares one
    // code length exactly when only one weight bucket is non-empty. The
    // first non-empty bucket is also the minimum live weight.
    let mut min_weight = 0u8;
    let mut uniform = true;
    for weight in 1..=MAX_CODE_LENGTH {
        bucket_start[weight] = total;
        let count = bucket_counts[weight];
        if count != 0 {
            if min_weight == 0 {
                min_weight = weight as u8;
            } else {
                uniform = false;
            }
        }
        total += count;
    }

    let mut sorted = [0u8; 256];
    let mut cursor = bucket_start;
    for (symbol, &weight) in weights.iter().enumerate() {
        if weight != 0 {
            let w = weight as usize;
            // SAFETY: weights stay under MAX_CODE_LENGTH, live symbols tile
            // sorted[0..live_count] and live_count never exceeds 256.
            unsafe {
                let pos = *cursor.get_unchecked(w) as usize;
                *cursor.get_unchecked_mut(w) = (pos + 1) as u16;
                *sorted.get_unchecked_mut(pos) = symbol as u8;
            }
        }
    }

    // Prepare huffman table with placeholders (the pooled packed box may
    // carry the previous table's tail).
    packed.fill(0);
    let mut table = HuffmanTable {
        nsym: weights.len() as u16,
        packed,
        aligned,
        uniform_nb: 0,
        max_nb_bits: 0,
    };

    // Determine the number of bits needed for codes with the lowest weight
    let weight_sum = (1..=MAX_CODE_LENGTH)
        .map(|weight| (bucket_counts[weight] as usize) << (weight - 1))
        .sum::<usize>();
    assert!(weight_sum.is_power_of_two(), "This is an internal error");
    let max_num_bits = highest_bit_set(weight_sum) - 1; // this is a log_2 of a clean power of two
    let max_code_bits = max_num_bits + 1 - usize::from(min_weight);
    assert!(
        min_weight != 0 && max_code_bits <= MAX_CODE_LENGTH,
        "Huffman code length {max_code_bits} exceeds {MAX_CODE_LENGTH}"
    );
    table.max_nb_bits = max_code_bits as u8;

    // Starting at the symbols with the lowest weight we update the placeholders in the table
    let mut current_code = 0;
    let mut current_weight = 0;
    for weight in 1..=MAX_CODE_LENGTH {
        let start = bucket_start[weight] as usize;
        let end = start + bucket_counts[weight] as usize;
        if start == end {
            continue;
        }
        // The code shifts by the difference of the weights to allow for enough unique values
        current_code >>= weight - current_weight;
        // Encoding a symbol of this weight will take less bits than the previous weight
        let current_num_bits = max_num_bits + 1 - weight;
        // Run the next update when the weight changes again
        current_weight = weight;
        for &symbol in &sorted[start..end] {
            debug_assert!(current_num_bits <= 11 && current_code <= 0xfff);
            table.packed[symbol as usize] = ((current_code << 4) | current_num_bits) as u16;
            table.aligned[symbol as usize] = if current_num_bits == 0 {
                0
            } else {
                ((current_code as u64) << (64 - current_num_bits)) | current_num_bits as u64
            };
            current_code += 1;
        }
    }
    if uniform && total as usize >= 2 {
        table.uniform_nb = max_code_bits as u8;
    }

    table
}

/// Assert that the provided value is greater than zero, and returns index of the first set bit
fn highest_bit_set(x: usize) -> usize {
    assert!(x > 0);
    usize::BITS as usize - x.leading_zeros() as usize
}

impl HuffmanTable {
    /// `(code, num_bits)` of `symbol` (test-facing form of the packed
    /// entry).
    #[cfg(test)]
    fn code_of(&self, symbol: usize) -> (u32, u8) {
        let p = self.packed[symbol];
        ((p >> 4) as u32, (p & 0xf) as u8)
    }
}

#[test]
fn huffman() {
    let table = HuffmanTable::build_from_weights(&[2, 2, 2, 1, 1]);
    assert_eq!(table.code_of(0), (1, 2));
    assert_eq!(table.code_of(1), (2, 2));
    assert_eq!(table.code_of(2), (3, 2));
    assert_eq!(table.code_of(3), (0, 3));
    assert_eq!(table.code_of(4), (1, 3));

    let table = HuffmanTable::build_from_weights(&[4, 3, 2, 0, 1, 1]);
    assert_eq!(table.code_of(0), (1, 1));
    assert_eq!(table.code_of(1), (1, 2));
    assert_eq!(table.code_of(2), (1, 3));
    assert_eq!(table.code_of(3), (0, 0));
    assert_eq!(table.code_of(4), (0, 4));
    assert_eq!(table.code_of(5), (1, 4));
}

/// Pooled scratch for the per-block Huffman build (held in the compressor
/// state): the tree-walk node table, the rank-bucket sort positions, the
/// per-symbol weight scratch, the wire weight stream, and retired
/// aligned-form boxes.
pub(crate) struct HuffScratch {
    /// The two-queue builder's node table (see [`build_lengths_plan`]):
    /// index 0 is the count barrier, 1..=256 the sorted leaves, 257.. the
    /// created internal nodes (≤ one per leaf).
    nodes: Box<[NodeElt; NODES_CAP]>,
    /// Rank-bucket bases and cursors for the count sort (see [`huf_sort`]).
    rank_pos: Box<[(u16, u16); RANK_TABLE]>,
    /// Live symbols packed as `(rank << 8) | symbol` for the count sort's
    /// scatter pass.
    live: Box<[u16; 256]>,
    /// Weights per symbol (0 = symbol absent), valid for the build's
    /// alphabet prefix.
    weights: [u8; 256],
    /// The literals-section weight stream (one weight per symbol, last
    /// dropped on the wire).
    wire_weights: Vec<u8>,
    /// Serialized weight description (the bytes that follow the literals
    /// header for a fresh table; see [`write_table_desc`]).
    pub(crate) desc: Vec<u8>,
    /// FSE-compressed weight region while probing the description form.
    desc_fse: Vec<u8>,
    /// Retired aligned-form boxes (dead symbols are never read, so a box
    /// recycles without clearing; every byte stays initialized). Boxed because
    /// a table hands its box out by value (see `HuffmanTable::aligned`) and a
    /// 2 KiB inline array would copy on every take/recycle.
    #[allow(clippy::vec_box)]
    aligned: Vec<Box<[u64; 256]>>,
    /// Retired packed-code boxes (cleared before each build).
    #[allow(clippy::vec_box)]
    packed: Vec<Box<[u16; 256]>>,
}

/// Two live tables cover the adopt/replace flow per block.
const HUFF_ALIGNED_CAP: usize = 2;
const HUFF_PACKED_CAP: usize = 2;

impl Default for HuffScratch {
    fn default() -> Self {
        Self {
            nodes: Box::new([NodeElt::ZERO; NODES_CAP]),
            rank_pos: Box::new([(0, 0); RANK_TABLE]),
            live: Box::new([0; 256]),
            weights: [0; 256],
            wire_weights: Vec::new(),
            desc: Vec::new(),
            desc_fse: Vec::new(),
            aligned: Vec::new(),
            packed: Vec::new(),
        }
    }
}

impl HuffScratch {
    /// Take an aligned-form box (zero-initialized on first use only; the
    /// build overwrites every entry a later read can touch).
    fn take_aligned(&mut self) -> Box<[u64; 256]> {
        self.aligned.pop().unwrap_or_else(|| Box::new([0; 256]))
    }

    /// Keep a retired aligned-form box beyond the adopt/replace depth.
    fn recycle_aligned(&mut self, v: Box<[u64; 256]>) {
        if self.aligned.len() < HUFF_ALIGNED_CAP {
            self.aligned.push(v);
        }
    }

    /// Take a packed-code box (zeroed on first use only; each build clears
    /// it).
    fn take_packed(&mut self) -> Box<[u16; 256]> {
        self.packed.pop().unwrap_or_else(|| Box::new([0; 256]))
    }

    /// Keep a retired packed-code box beyond the adopt/replace depth.
    fn recycle_packed(&mut self, v: Box<[u16; 256]>) {
        if self.packed.len() < HUFF_PACKED_CAP {
            self.packed.push(v);
        }
    }
}

/// Maximum Huffman code length the literals section can carry.
const MAX_CODE_LENGTH: usize = 11;

/// One Huffman tree node (C's `nodeElt`): the same array doubles as the
/// count-sorted leaf list and the created-internal-node arena of the
/// two-queue builder.
#[derive(Clone, Copy)]
struct NodeElt {
    count: u32,
    parent: u16,
    byte: u8,
    nb_bits: u8,
}

impl NodeElt {
    const ZERO: NodeElt = NodeElt {
        count: 0,
        parent: 0,
        byte: 0,
        nb_bits: 0,
    };
}

/// Node-table geometry: barrier at 0, leaves 1..=256, internal nodes from
/// 257 up to one per leaf.
const START_NODE: usize = 257;
const NODES_CAP: usize = START_NODE + 256;

/// Rank-bucket sort geometry (C's `HUF_sort`): counts below the cutoff get
/// an exact bucket each, everything above folds into log2 buckets.
const RANK_TABLE: usize = 192;
const RANK_LOG_BEGIN: u32 = (RANK_TABLE as u32 - 1) - 32 - 1;
const RANK_DISTINCT_CUTOFF: u32 = RANK_LOG_BEGIN + RANK_LOG_BEGIN.ilog2();

/// The bucket a count lands in (C's `HUF_getIndex`).
#[inline]
fn rank_of(count: u32) -> usize {
    if count < RANK_DISTINCT_CUTOFF {
        count as usize
    } else {
        (count.ilog2() + RANK_LOG_BEGIN) as usize
    }
}

/// The literal tree's depth cap: libzstd's cheap `HUF_optimalTableLog`
/// path (`FSE_optimalTableLog_internal(11, srcSize, maxSymbolValue, 1)`):
/// `highbit(total - 1) - 1` bits of accuracy, raised to the minimum that
/// safely represents the observed alphabet
/// (`min(highbit(total) + 1, highbit(max_symbol) + 2)`), clamped to
/// 5..=11. A depth cap below 11 flattens the tree and shrinks the weight
/// description (json 4 KiB level 1: desc 34 -> 26 B, text 1 KiB level 19:
/// 45 -> 32 B).
#[cfg(test)]
pub(crate) fn optimal_literal_log(counts: &[usize]) -> u8 {
    let total: usize = counts.iter().sum();
    let max_symbol = counts.iter().rposition(|&c| c > 0).unwrap_or(0);
    optimal_literal_log_for(total, max_symbol)
}

#[inline(always)]
fn optimal_literal_log_for(total: usize, max_symbol: usize) -> u8 {
    debug_assert!(total > 1);
    let highbit = |x: u32| (u32::BITS - x.leading_zeros()) - 1;
    let max_bits_src = highbit(total as u32 - 1).saturating_sub(1);
    let min_bits = (highbit(total as u32) + 1).min(highbit(max_symbol as u32) + 2);
    11u32.min(max_bits_src).max(min_bits).clamp(5, 11) as u8
}

/// Fill `scratch.weights[..counts.len()]` with the wire weights of a
/// two-queue Huffman tree (optimal, unlimited depth) built over the
/// count-sorted leaves, then depth-limited to `max_nb_bits` by C's
/// `HUF_setMaxHeight` Kraft repayment. This is libzstd's
/// `HUF_buildCTable_wksp` structure — O(n) work per build where boundary
/// package-merge pays max_len levels of 2(n-1)-wide merges. Zero-count
/// symbols get weight 0; the result is Kraft-exact. Returns the fresh
/// table's coded size in bits and whether `cover_packed` covers every live
/// symbol. Requires at least two used symbols.
fn build_lengths_plan(
    counts: &[usize],
    max_nb_bits: u8,
    cover_packed: Option<&[u16]>,
    scratch: &mut HuffScratch,
) -> (usize, bool) {
    let HuffScratch {
        nodes,
        rank_pos,
        live,
        weights,
        ..
    } = scratch;
    let n_syms = counts.len();
    weights[..n_syms].fill(0);
    debug_assert!(
        counts.iter().all(|&c| c < (1 << 30)),
        "the two-queue barrier and uncreated-node markers live above 2^30"
    );
    let n = huf_sort(counts, &mut nodes[..], &mut rank_pos[..], live);
    debug_assert!(n >= 2, "single-symbol alphabets go through the RLE path");
    debug_assert!(
        usize::from(max_nb_bits) >= n.next_power_of_two().ilog2() as usize,
        "the limit cannot address every symbol"
    );
    build_tree(&mut nodes[..], n);
    let max_len = set_max_height(&mut nodes[1..], n - 1, max_nb_bits) as usize;
    let leaves = &nodes[1..=n];
    debug_assert_eq!(
        max_len,
        leaves
            .iter()
            .map(|node| node.nb_bits as usize)
            .max()
            .unwrap_or(0),
        "set_max_height must report the resulting maximum length"
    );
    let mut cost_bits = 0usize;
    let mut cover_ok = true;
    if let Some(packed) = cover_packed {
        for node in leaves {
            let len = node.nb_bits;
            let sym = node.byte as usize;
            // SAFETY: huf_sort scatters only indices of `counts`, and
            // `cover_packed` has length `counts.len()`.
            unsafe {
                *weights.get_unchecked_mut(sym) = (max_len + 1 - len as usize) as u8;
                cost_bits += *counts.get_unchecked(sym) * len as usize;
                #[allow(clippy::verbose_bit_mask)]
                if *packed.get_unchecked(sym) & 0xf == 0 {
                    cover_ok = false;
                }
            }
        }
    } else {
        for node in leaves {
            let len = node.nb_bits;
            let sym = node.byte as usize;
            // SAFETY: huf_sort scatters only indices of `counts`.
            unsafe {
                *weights.get_unchecked_mut(sym) = (max_len + 1 - len as usize) as u8;
                cost_bits += *counts.get_unchecked(sym) * len as usize;
            }
        }
    }
    debug_assert_eq!(
        weights[..n_syms]
            .iter()
            .map(|&w| if w == 0 {
                0u64
            } else {
                1u64 << (w - 1)
            })
            .sum::<u64>(),
        1u64 << max_len,
        "weights must describe a Kraft-exact table"
    );
    (cost_bits, cover_ok)
}

/// Scatter-sort symbols by count descending into `nodes[1..]` (C's
/// `HUF_sort`): exact-count buckets preserve the ascending-symbol scatter
/// order, log2 buckets get a descending count sort. Returns the table
/// index of the last used symbol.
fn huf_sort(
    counts: &[usize],
    nodes: &mut [NodeElt],
    rank_pos: &mut [(u16, u16)],
    live: &mut [u16; 256],
) -> usize {
    // build_lengths_plan debug-asserts the count bound this cast relies on.
    debug_assert!(counts.iter().all(|&c| c < (1 << 30)));
    // Clearing the whole rank table keeps the pass count-independent; the
    // live ranks below track their own high-water bucket.
    rank_pos.fill((0, 0));
    let mut used = 0usize;
    let mut max_rank = 0usize;
    for (sym, &c) in counts.iter().enumerate() {
        if c > 0 {
            let rank = rank_of(c as u32);
            if rank > max_rank {
                max_rank = rank;
            }
            // SAFETY: rank_of returns at most 187 for every live count and
            // `used` stays below 256 for a 256-entry histogram.
            unsafe {
                rank_pos.get_unchecked_mut(rank).0 += 1;
                *live.get_unchecked_mut(used) = ((rank as u16) << 8) | sym as u16;
            }
            used += 1;
        }
    }
    // Suffix-sum the live ranks in one descending pass, seeding each
    // finished slot's scatter cursor with its prefix sum. Bucket 1 (the
    // zero-count symbols' bucket) is skipped along with the symbols.
    for r in (2..=max_rank + 1).rev() {
        // SAFETY: r stays inside the cleared rank prefix.
        unsafe {
            let slot = rank_pos.get_unchecked_mut(r);
            slot.1 = slot.0;
            rank_pos.get_unchecked_mut(r - 1).0 += slot.0;
        }
    }
    for &entry in &live[..used] {
        let sym = (entry & 0xff) as usize;
        let r = (entry >> 8) as usize + 1;
        // SAFETY: `sym` is a live counts index, `r` stays in
        // 2..=max_rank+1 and the scatter cursor stays within the used
        // prefix of nodes[1..], never past 256.
        unsafe {
            let slot = rank_pos.get_unchecked_mut(r);
            let pos = slot.1 as usize;
            slot.1 += 1;
            *nodes.get_unchecked_mut(pos + 1) = NodeElt {
                count: *counts.get_unchecked(sym) as u32,
                parent: 0,
                byte: sym as u8,
                nb_bits: 0,
            };
        }
    }
    let sort_lo = RANK_DISTINCT_CUTOFF as usize;
    let sort_hi = (max_rank + 2).min(RANK_TABLE - 1);
    if sort_hi > sort_lo {
        for slot in &rank_pos[sort_lo..sort_hi] {
            let (base, curr) = (slot.0 as usize, slot.1 as usize);
            if curr - base > 1 {
                nodes[base + 1..=curr].sort_unstable_by_key(|n| core::cmp::Reverse(n.count));
            }
        }
    }
    used
}

/// Build the unlimited-depth Huffman tree over the sorted leaves (C's
/// `HUF_buildTree`): the two-queue merge takes each internal node's
/// children from the smaller of the remaining leaf tail and the created
/// nodes so far, writing parents and then code lengths in one array. Node
/// 0 acts as the count barrier that keeps the leaf index valid after the
/// tail is exhausted.
fn build_tree(nodes: &mut [NodeElt], last_leaf: usize) {
    // Counts stay under 2^30 (block and dictionary literal totals), so the
    // barrier at 0 and the not-yet-created markers can never be picked.
    #[inline(always)]
    fn take_lowest(nodes: &[NodeElt], low_s: &mut usize, low_n: &mut usize) -> usize {
        let leaf = *low_s;
        let internal = *low_n;
        // SAFETY: leaf stays in 0..=last_leaf, internal in
        // START_NODE..node_root, both inside the 513-entry node table.
        let take_leaf = unsafe { nodes.get_unchecked(leaf) }.count
            < unsafe { nodes.get_unchecked(internal) }.count;
        *low_s = leaf - take_leaf as usize;
        *low_n = internal + (!take_leaf) as usize;
        core::hint::select_unpredictable(take_leaf, leaf, internal)
    }
    // last_leaf leaves need last_leaf-1 internal nodes; the root lands at
    // START_NODE + (last_leaf-1) - 1.
    let node_root = START_NODE - 2 + last_leaf;
    let mut node_nb = START_NODE;
    let mut low_s = last_leaf;
    let mut low_n = START_NODE;
    nodes[node_nb].count = nodes[low_s].count + nodes[low_s - 1].count;
    nodes[low_s].parent = node_nb as u16;
    nodes[low_s - 1].parent = node_nb as u16;
    node_nb += 1;
    low_s -= 2;
    for node in &mut nodes[node_nb..=node_root] {
        node.count = 1 << 30;
    }
    nodes[0].count = u32::MAX;
    while node_nb <= node_root {
        let n1 = take_lowest(nodes, &mut low_s, &mut low_n);
        let n2 = take_lowest(nodes, &mut low_s, &mut low_n);
        // SAFETY: node_nb stays in START_NODE..=node_root <= 511 and
        // n1/n2 are earlier nodes in the same 513-entry table.
        unsafe {
            *nodes.get_unchecked_mut(node_nb) = NodeElt {
                count: nodes.get_unchecked(n1).count + nodes.get_unchecked(n2).count,
                parent: 0,
                byte: 0,
                nb_bits: 0,
            };
            nodes.get_unchecked_mut(n1).parent = node_nb as u16;
            nodes.get_unchecked_mut(n2).parent = node_nb as u16;
        }
        node_nb += 1;
    }
    nodes[node_root].nb_bits = 0;
    for n in (START_NODE..node_root).rev() {
        // SAFETY: parents of created nodes stay in START_NODE..=node_root and
        // nodes 1..=last_leaf point there, all inside the 513-entry table.
        unsafe {
            let parent = nodes.get_unchecked(n).parent as usize;
            let bits = nodes.get_unchecked(parent).nb_bits + 1;
            nodes.get_unchecked_mut(n).nb_bits = bits;
        }
    }
    for n in 1..=last_leaf {
        // SAFETY: same parent invariant for the leaf range.
        unsafe {
            let parent = nodes.get_unchecked(n).parent as usize;
            let bits = nodes.get_unchecked(parent).nb_bits + 1;
            nodes.get_unchecked_mut(n).nb_bits = bits;
        }
    }
}

/// Clamp the tree depth to `target` (C's `HUF_setMaxHeight`): every deeper
/// leaf moves up to `target` and the Kraft debt is repaid by demoting the
/// cheapest symbols rank by rank, keeping the code complete. `leaves` is
/// the sorted leaf list (node 0 of the table). Returns the resulting
/// maximum length.
fn set_max_height(leaves: &mut [NodeElt], last_non_null: usize, target: u8) -> u8 {
    /// The empty-rank sentinel for `rank_last`; real positions are >= 0.
    const NO_SYMBOL: i32 = -1;
    let largest_bits = leaves[last_non_null].nb_bits;
    if largest_bits <= target {
        return largest_bits;
    }

    let mut total_cost: i64 = 0;
    let base_cost: u64 = 1 << (largest_bits - target);
    let mut n = last_non_null as i32;

    // Lift every over-deep leaf to `target`, collecting the Kraft debt.
    while leaves[n as usize].nb_bits > target {
        total_cost += (base_cost - (1 << (largest_bits - leaves[n as usize].nb_bits))) as i64;
        leaves[n as usize].nb_bits = target;
        n -= 1;
    }
    // Stop on the deepest rank below the target: the repayment candidates.
    while leaves[n as usize].nb_bits == target {
        n -= 1;
    }
    total_cost >>= largest_bits - target;
    debug_assert!(total_cost > 0);

    // `rank_last[d]` = position of the smallest symbol whose length is
    // `target - d` (a demotion there shortens the rank-d gap); NO_SYMBOL
    // marks an empty rank. Positions are leaf indices; 0 is the most
    // frequent symbol and a valid position.
    let mut rank_last = [NO_SYMBOL; MAX_CODE_LENGTH + 2];
    let mut current_nb_bits = target;
    let mut pos = n;
    while pos >= 0 {
        if leaves[pos as usize].nb_bits < current_nb_bits {
            current_nb_bits = leaves[pos as usize].nb_bits;
            rank_last[(target - current_nb_bits) as usize] = pos;
        }
        pos -= 1;
    }

    while total_cost > 0 {
        // Demote at the shallowest rank whose cheapest symbol costs less
        // than two of the next-shallower rank's (each demotion halves the
        // remaining rank mass).
        let mut n_bits = (total_cost as u32).ilog2() + 1;
        while n_bits > 1 {
            let high_pos = rank_last[n_bits as usize];
            let low_pos = rank_last[n_bits as usize - 1];
            if high_pos == NO_SYMBOL {
                n_bits -= 1;
                continue;
            }
            if low_pos == NO_SYMBOL {
                break;
            }
            let high_total = leaves[high_pos as usize].count;
            let low_total = 2 * leaves[low_pos as usize].count;
            if high_total <= low_total {
                break;
            }
            n_bits -= 1;
        }
        // The next-nonempty-rank skip can only walk upward while a rank is
        // empty; rank 1 always holds a symbol (the smallest leaf).
        while n_bits <= MAX_CODE_LENGTH as u32 && rank_last[n_bits as usize] == NO_SYMBOL {
            n_bits += 1;
        }
        debug_assert!(rank_last[n_bits as usize] != NO_SYMBOL);
        total_cost -= 1 << (n_bits - 1);
        leaves[rank_last[n_bits as usize] as usize].nb_bits += 1;

        if rank_last[n_bits as usize - 1] == NO_SYMBOL {
            rank_last[n_bits as usize - 1] = rank_last[n_bits as usize];
        }
        if rank_last[n_bits as usize] == 0 {
            rank_last[n_bits as usize] = NO_SYMBOL;
        } else {
            rank_last[n_bits as usize] -= 1;
            if leaves[rank_last[n_bits as usize] as usize].nb_bits != target - n_bits as u8 {
                rank_last[n_bits as usize] = NO_SYMBOL;
            }
        }
    }

    // Overshot repayments come back by shortening the most frequent rank.
    while total_cost < 0 {
        if rank_last[1] == NO_SYMBOL {
            while leaves[n as usize].nb_bits == target {
                n -= 1;
            }
            leaves[n as usize + 1].nb_bits -= 1;
            debug_assert!(n >= 0);
            rank_last[1] = n + 1;
            total_cost += 1;
            continue;
        }
        leaves[rank_last[1] as usize + 1].nb_bits -= 1;
        rank_last[1] += 1;
        total_cost += 1;
    }
    target
}

#[cfg(test)]
mod reference {
    //! Boundary package-merge (Larmore-Hirschberg): the optimal
    //! length-limited code, kept as the production builder's optimality
    //! reference (the production path is the two-queue port above).

    use alloc::{vec, vec::Vec};

    fn merge_lengths(counts: &[usize], max_len: usize) -> Vec<usize> {
        #[derive(Clone, Copy)]
        struct Ent {
            weight: u32,
            node: u32,
        }
        #[derive(Clone, Copy)]
        enum Node {
            Leaf(u16),
            Pkg(u32, u32),
        }
        let mut lengths = vec![0usize; counts.len()];
        let mut leaves: Vec<Ent> = Vec::new();
        let mut arena: Vec<Node> = Vec::new();
        for (sym, &count) in counts.iter().enumerate() {
            if count > 0 {
                arena.push(Node::Leaf(sym as u16));
                leaves.push(Ent {
                    weight: count as u32,
                    node: arena.len() as u32 - 1,
                });
            }
        }
        assert!(leaves.len() >= 2);
        leaves.sort_by_key(|e| (e.weight, e.node));
        let n = leaves.len();
        let take = 2 * (n - 1);
        let mut prev: Vec<Ent> = leaves.clone();
        for _level in 1..max_len {
            let mut packages = Vec::with_capacity(n - 1);
            let mut i = 0;
            while i + 1 < prev.len() && packages.len() < n - 1 {
                let (a, b) = (prev[i], prev[i + 1]);
                arena.push(Node::Pkg(a.node, b.node));
                packages.push(Ent {
                    weight: a.weight + b.weight,
                    node: arena.len() as u32 - 1,
                });
                i += 2;
            }
            let mut merged: Vec<Ent> = Vec::with_capacity(take);
            let (mut li, mut pi) = (0, 0);
            while merged.len() < take && (li < n || pi < packages.len()) {
                let pick_leaf = pi >= packages.len()
                    || (li < n
                        && (leaves[li].weight, leaves[li].node)
                            <= (packages[pi].weight, packages[pi].node));
                merged.push(if pick_leaf {
                    li += 1;
                    leaves[li - 1]
                } else {
                    pi += 1;
                    packages[pi - 1]
                });
            }
            prev = merged;
        }
        let mut active: Vec<u32> = prev.iter().map(|e| e.node).collect();
        for _ in (0..max_len).rev() {
            let mut next = Vec::with_capacity(take);
            for id in active {
                match arena[id as usize] {
                    Node::Leaf(sym) => lengths[sym as usize] += 1,
                    Node::Pkg(a, b) => {
                        next.push(a);
                        next.push(b);
                    },
                }
            }
            active = next;
        }
        lengths
    }

    pub fn lengths(counts: &[usize], max_len: usize) -> Vec<usize> {
        merge_lengths(counts, max_len)
    }
}

#[test]
fn build_lengths_matches_optimal_and_is_kraft_exact() {
    let mut shapes: Vec<Vec<usize>> = Vec::new();
    for amount in 2..=256usize {
        shapes.push((0..amount).map(|i| amount - i).collect());
    }
    // Fibonacci counts drive the unlimited tree past the limit.
    let mut fib = alloc::vec![1usize, 1];
    while fib.len() < 40 {
        let next = fib[fib.len() - 1] + fib[fib.len() - 2];
        fib.push(next);
    }
    shapes.push(fib.clone());
    shapes.push(fib.iter().rev().copied().collect());
    // Mixed magnitudes over a full alphabet.
    shapes.push((0..256usize).map(|i| (i * 7919) % 1000 + 1).collect());
    shapes.push(
        (0..256usize)
            .map(|i| {
                if i % 3 == 0 {
                    1 << 20
                } else {
                    i % 17 + 1
                }
            })
            .collect(),
    );
    // Deterministic pseudo-random skews.
    let mut x = 0x12345678u32;
    for amount in [2usize, 3, 8, 40, 90, 200, 256] {
        shapes.push(
            (0..amount)
                .map(|i| {
                    x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                    (x >> 13) as usize % (1 << (i % 20)) + 1
                })
                .collect(),
        );
    }

    let mut worst = 0f64;
    for counts in &shapes {
        let mut scratch = HuffScratch::default();
        let table = HuffmanTable::build_from_counts_into(counts, &mut scratch);
        let lens = table.code_lengths();
        let max = lens[..counts.len()].iter().copied().max().unwrap();
        assert!(usize::from(max) <= MAX_CODE_LENGTH);
        let kraft: u64 = lens[..counts.len()]
            .iter()
            .map(|&l| {
                if l == 0 {
                    0
                } else {
                    1u64 << (max - l)
                }
            })
            .sum();
        assert_eq!(kraft, 1u64 << max, "counts = {counts:?}");
        let cost: usize = counts
            .iter()
            .zip(lens.iter())
            .map(|(&c, &l)| c * l as usize)
            .sum();
        let ref_lens = reference::lengths(counts, MAX_CODE_LENGTH);
        let ref_cost: usize = counts
            .iter()
            .zip(ref_lens.iter())
            .map(|(&c, &l)| c * l)
            .sum();
        assert!(cost >= ref_cost, "build claims a better-than-optimal code");
        worst = worst.max((cost - ref_cost) as f64 / ref_cost.max(1) as f64);
    }
    // The two-queue + repayment heuristic sits at package-merge's optimum
    // on all but the limit-clamped shapes, where it pays a bounded slack.
    // Fibonacci-tail histograms (the unlimited tree far past the limit)
    // pay ~2%; everything else sits at the optimum.
    assert!(worst <= 0.02, "worst excess over optimal = {worst}");
}

/// The folded build plan must expose the same per-symbol weights, coded cost
/// and coverage verdict the code-length plan carried, including recycle of a
/// scratch filled by a wider alphabet.
#[test]
fn build_lengths_weights_plan_matches_code_lengths_and_cover() {
    let cases: Vec<Vec<usize>> = alloc::vec![
        alloc::vec![5, 3],
        alloc::vec![0, 7, 0, 0, 4],
        alloc::vec![200, 0, 165, 0, 164, 1, 1, 0, 300],
        (0..64usize).map(|i| (i * 37) % 23 + 1).collect(),
        {
            let mut fib = alloc::vec![1usize, 1];
            while fib.len() < 24 {
                let next = fib[fib.len() - 1] + fib[fib.len() - 2];
                fib.push(next);
            }
            fib
        },
    ];
    let mut shared = HuffScratch::default();
    for counts in &cases {
        // A wider alphabet first leaves stale node, rank and weight entries.
        let wide = [3usize; 200];
        let (wide_n, ..) =
            build_lengths_weights_into(&wide, 600, wide.len() - 1, None, &mut shared);
        assert_eq!(wide_n, wide.len());
        let total: usize = counts.iter().sum();
        let max_symbol = counts.iter().rposition(|&c| c > 0).unwrap();
        let (n, new_cost, encodable) =
            build_lengths_weights_into(counts, total, max_symbol, None, &mut shared);
        assert_eq!(n, counts.len());
        assert!(encodable);
        let table = HuffmanTable::build_from_counts_into(counts, &mut HuffScratch::default());
        let lens = table.code_lengths();
        let max_len = lens[..counts.len()].iter().copied().max().unwrap() as usize;
        assert_eq!(table.max_nb_bits as usize, max_len);
        let mut ref_weights = alloc::vec![0u8; counts.len()];
        let mut ref_bits = 0usize;
        for s in 0..counts.len() {
            let len = lens[s] as usize;
            ref_bits += counts[s] * len;
            if len != 0 {
                ref_weights[s] = (max_len + 1 - len) as u8;
            }
        }
        assert_eq!(&shared.weights[..n], ref_weights.as_slice());
        assert_eq!(new_cost, ref_bits.div_ceil(8));
        assert_eq!(
            shared.weights[..n]
                .iter()
                .map(|&w| if w == 0 {
                    0u64
                } else {
                    1u64 << (w - 1)
                })
                .sum::<u64>(),
            1u64 << max_len,
            "Kraft sum for counts {counts:?}"
        );
        let mut fresh = HuffScratch::default();
        let _ = build_lengths_weights_into(counts, total, max_symbol, None, &mut fresh);
        assert_eq!(&fresh.weights[..n], &shared.weights[..n]);
    }

    // A live symbol with no code in the cover table (low nibble 0) and an
    // alphabet wider than the cover both reject; dead unaddressed symbols
    // keep the cover valid.
    let cover = HuffmanTable::build_from_counts(&[10, 3, 0, 2, 1]);
    assert_eq!(cover.code_bits(2), 0);
    let covered = [4usize, 1, 0, 2, 1];
    let total: usize = covered.iter().sum();
    let (_, _, encodable) =
        build_lengths_weights_into(&covered, total, 4, Some(&cover), &mut shared);
    assert!(encodable);
    let uncovered = [4usize, 1, 2, 2, 0];
    let total: usize = uncovered.iter().sum();
    let (_, _, encodable) =
        build_lengths_weights_into(&uncovered, total, 3, Some(&cover), &mut shared);
    assert!(!encodable);
    let wider = [4usize, 1, 2, 2, 0, 1];
    let total: usize = wider.iter().sum();
    let (_, _, encodable) = build_lengths_weights_into(&wider, total, 5, Some(&cover), &mut shared);
    assert!(!encodable);
}

#[test]
fn build_lengths_reference_optimality() {
    // {A:1, B:1, C:2} with limit 2: optimal lengths [2, 2, 1].
    let lengths = reference::lengths(&[1, 1, 2], 2);
    assert_eq!(lengths.as_slice(), &[2, 2, 1]);
    // Fibonacci counts produce consecutive lengths summing to the optimum.
    let counts = [1, 1, 2, 3, 5, 8];
    let lengths = reference::lengths(&counts, 11);
    let cost: usize = counts.iter().zip(&lengths).map(|(c, l)| c * l).sum();
    assert_eq!(
        cost,
        [1, 1, 2, 3, 5, 8]
            .iter()
            .zip([5, 5, 4, 3, 2, 1])
            .map(|(c, l)| c * l)
            .sum()
    );
}

#[test]
fn counts() {
    let counts = &[3, 0, 4, 1, 5];
    let table = HuffmanTable::build_from_counts(counts);

    assert_eq!(table.code_of(1).1, 0);
    // Optimal lengths: strictly larger counts never get longer codes.
    let mut sorted: Vec<(usize, u8)> = counts
        .iter()
        .zip(table.packed.iter())
        .filter(|(c, _)| **c > 0)
        .map(|(c, p)| (*c, (p & 0xf) as u8))
        .collect();
    sorted.sort_by_key(|(c, _)| *c);
    for pair in sorted.windows(2) {
        assert!(pair[1].1 <= pair[0].1, "sorted = {sorted:?}");
    }
    let counts = &[3, 0, 4, 0, 7, 2, 2, 2, 0, 2, 2, 1, 5];
    let table = HuffmanTable::build_from_counts(counts);

    assert_eq!(table.code_of(1).1, 0);
    assert_eq!(table.code_of(3).1, 0);
    assert_eq!(table.code_of(8).1, 0);
    let mut sorted: Vec<(usize, u8)> = counts
        .iter()
        .zip(table.packed.iter())
        .filter(|(c, _)| **c > 0)
        .map(|(c, p)| (*c, (p & 0xf) as u8))
        .collect();
    sorted.sort_by_key(|(c, _)| *c);
    for pair in sorted.windows(2) {
        assert!(pair[1].1 <= pair[0].1, "sorted = {sorted:?}");
    }
}

#[test]
fn sparse_alphabet_build_ignores_zero_gaps_and_reused_rank_state() {
    let cases: &[&[usize]] = &[
        &[200, 0, 165, 0, 164, 1, 1, 0, 300],
        &[5, 0, 0, 3, 0, 2],
        &[1, 0, 1],
        &[0, 7, 0, 0, 4],
    ];
    let mut shared = HuffScratch::default();
    for counts in cases {
        let reused = HuffmanTable::build_from_counts_into(counts, &mut shared);
        let fresh = HuffmanTable::build_from_counts_into(counts, &mut HuffScratch::default());
        assert_eq!(reused.packed, fresh.packed);
        let live: Vec<usize> = counts.iter().copied().filter(|&c| c > 0).collect();
        let dense = HuffmanTable::build_from_counts(&live);
        let mut k = 0usize;
        for (sym, &c) in counts.iter().enumerate() {
            if c == 0 {
                assert_eq!(reused.code_of(sym).1, 0);
                continue;
            }
            assert_eq!(reused.code_of(sym).1, dense.code_of(k).1);
            k += 1;
        }
        assert_eq!(k, live.len());
    }
}

#[test]
fn recycled_packed_table_box_clears_previous_codes() {
    let mut shared = HuffScratch::default();
    let wide = HuffmanTable::build_from_counts_into(&[8, 4, 2, 1], &mut shared);
    wide.recycle_aligned(&mut shared);
    let narrow = HuffmanTable::build_from_counts_into(&[5, 3], &mut shared);
    let fresh = HuffmanTable::build_from_counts(&[5, 3]);
    assert_eq!(narrow.packed, fresh.packed);
    assert_eq!(narrow.code_bits(2), 0);
    assert_eq!(narrow.uniform_nb, fresh.uniform_nb);
}

#[test]
fn from_data() {
    let data = &[0, 2, 4, 4, 0, 3, 2, 2, 0, 2];
    let mut counts = [0usize; 256];
    for &b in data {
        counts[b as usize] += 1;
    }
    let table = HuffmanTable::build_from_counts(&counts[..=4]);
    let table2 = HuffmanTable::build_from_data(data);

    assert_eq!(table.packed, table2.packed);
    assert_eq!(table.uniform_nb, table2.uniform_nb);
}

/// Every build path must set `max_nb_bits` at or above the longest code and
/// the writer must handle a single-symbol zero-bit table without a shift or
/// dispatch fault.
#[test]
fn max_nb_bits_bounds_every_build_path() {
    use alloc::vec;

    let mut shapes: Vec<Vec<usize>> = Vec::new();
    shapes.push(vec![1, 1]);
    shapes.push(vec![5, 3]);
    shapes.push(vec![8, 4, 2, 1]);
    shapes.push(vec![200, 0, 165, 0, 164, 1, 1, 0, 300]);
    shapes.push(
        (0..256)
            .map(|i| {
                if i % 11 == 0 {
                    1
                } else {
                    i + 1
                }
            })
            .collect(),
    );
    for n in 2..=32usize {
        shapes.push(vec![3; n]);
    }
    let mut shared = HuffScratch::default();
    for counts in &shapes {
        let fresh = HuffmanTable::build_from_counts(counts);
        let reused = HuffmanTable::build_from_counts_into(counts, &mut shared);
        assert_eq!(fresh.packed, reused.packed);
        assert_eq!(fresh.max_nb_bits, reused.max_nb_bits);
        let lengths = fresh.code_lengths();
        let max_len = lengths.iter().copied().max().unwrap();
        assert_eq!(fresh.max_nb_bits, max_len, "counts {counts:?}");
        assert_eq!(fresh.clone().max_nb_bits, fresh.max_nb_bits);
        let dict = HuffmanTable::build_from_code_lengths(&lengths);
        assert_eq!(dict.max_nb_bits, max_len, "dict lengths from {counts:?}");
        let dict_max = dict.code_lengths().iter().copied().max().unwrap();
        assert_eq!(dict_max, max_len);
        if counts.len().is_power_of_two()
            && counts.len() >= 2
            && counts.iter().all(|&c| c == counts[0])
        {
            assert_eq!(fresh.uniform_nb, max_len);
        }
        fresh.recycle_aligned(&mut shared);
        let rebuilt = HuffmanTable::build_from_counts_into(counts, &mut shared);
        assert_eq!(rebuilt.max_nb_bits, max_len);
    }
    for table in [
        HuffmanTable::build_from_weights(&[1]),
        HuffmanTable::build_from_code_lengths(&[1]),
    ] {
        assert_eq!(table.max_nb_bits, 0);
        assert_eq!(table.code_bits(0), 0);
        let mut out = Vec::new();
        {
            let mut writer = BitWriter::from(&mut out);
            {
                let mut encoder = HuffmanEncoder::new(&table, &mut writer);
                encoder.encode_stream_only(&[0u8; 64]);
            }
            writer.flush();
        }
        assert_eq!(out, vec![1u8]);
    }
    // Shifted uniform weights still describe the actual 8-bit code length.
    let shifted = HuffmanTable::build_from_weights(&[11usize; 256]);
    assert_eq!(shifted.max_nb_bits, 8);
    assert_eq!(shifted.uniform_nb, 8);
    assert_eq!(shifted.code_lengths().iter().copied().max().unwrap(), 8);
}

#[test]
#[should_panic(expected = "Huffman code length 12 exceeds 11")]
fn overlong_huffman_weights_rejected() {
    HuffmanTable::build_from_weights(&[11, 11, 11, 11, 11, 11, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 2]);
}

#[cfg(test)]
mod optimal_literal_log_tests {
    use super::optimal_literal_log;

    #[test]
    fn caps_by_total_and_alphabet() {
        let mut counts = [0usize; 256];
        counts[34] = 200;
        counts[44] = 90;
        counts[58] = 60;
        counts[125] = 40;
        counts[97] = 120;
        counts[101] = 110;
        counts[110] = 80;
        counts[116] = 50;
        counts[48] = 20;
        counts[49] = 11;
        // total 781: maxBitsSrc highbit(780)-1 = 8, minBits min(10, 8) = 8
        assert_eq!(optimal_literal_log(&counts), 8);
        counts[34] = 2000;
        // total 2781: maxBitsSrc 10, minBits 8
        assert_eq!(optimal_literal_log(&counts), 10);
    }
}

#[test]
fn wide_alphabet_table_desc_stays_fse_addressable() {
    // Near-maximum weight-stream entropy over a Kraft-exact multiset
    // (mass 2048 over 234 symbols: the class counts are the entropy
    // optimum up to rounding), shuffled deterministically so the stream
    // does not degenerate into runs. The raw form cannot address more
    // than 128 weights, so the description must take the FSE form and its
    // header byte must stay below 128.
    let class_counts = [42usize, 53, 47, 40, 31, 16, 4, 1];
    let mut weights: Vec<usize> = Vec::new();
    for (w_minus_1, &count) in class_counts.iter().enumerate() {
        weights.extend(core::iter::repeat_n(w_minus_1 + 1, count));
    }
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for k in (1..weights.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        weights.swap(k, (state as usize) % (k + 1));
    }

    let table = HuffmanTable::build_from_weights(&weights);
    let mut fse = fse_encoder::FseBuildScratch::default();
    let mut huff = HuffScratch::default();
    write_table_desc(&table, &mut fse, &mut huff);
    let desc = &huff.desc;
    assert!(
        desc[0] < 128 && desc.len() > 1,
        "wide alphabet must use the FSE form, got header {}",
        desc[0]
    );

    // The description must parse back into the same weights.
    let mut decoded = crate::huff0::HuffmanTable::new();
    assert_eq!(decoded.build_decoder(desc).unwrap(), desc.len() as u32);
    let mut wire = Vec::new();
    table.write_weights_into(&mut wire);
    wire.pop(); // the decoder's weights lack the inferred last symbol
    assert_eq!(decoded.weights(), &wire[..]);
}

#[cfg(test)]
mod desc_length_floor_tests {
    use alloc::{vec, vec::Vec};

    use super::*;

    fn check_floor(weights: &[u8]) {
        assert!((4..=128).contains(&weights.len()));
        let last_two = [weights[weights.len() - 2], weights[weights.len() - 1]];
        let mut floor_desc_fse = Vec::new();
        let floor = desc_len_floor_from_weights(weights, last_two, &mut floor_desc_fse);
        let mut desc = Vec::new();
        let mut desc_fse = Vec::new();
        write_weights_desc_from(
            weights,
            &mut fse_encoder::FseBuildScratch::default(),
            &mut desc,
            &mut desc_fse,
        );
        assert!(
            floor <= desc.len(),
            "floor {floor} exceeds serialized {} for m={} weights={weights:?}",
            desc.len(),
            weights.len()
        );
        assert!(floor >= 1);
    }

    #[test]
    fn floor_never_exceeds_serialized_description() {
        for m in [4usize, 5, 6, 7, 8, 12, 32, 57, 63, 64, 99, 125, 128] {
            // Uniform and single-value streams.
            check_floor(&vec![0u8; m]);
            check_floor(&vec![2u8; m]);
            check_floor(
                &(0..m as u8)
                    .map(|i| i % (MAX_CODE_LENGTH + 1) as u8)
                    .collect::<Vec<_>>(),
            );
            // Skewed zero-dominant streams like literal alphabets.
            let mut weights: Vec<u8> = vec![0; m * 9 / 10];
            let rest = m - weights.len();
            for k in 0..rest {
                weights.push((k % MAX_CODE_LENGTH + 1) as u8);
            }
            weights.rotate_left(3 % m);
            check_floor(&weights);
            // Deterministic pseudo-random weight streams.
            let mut state = 0x1234_5678_9abc_def0u64 ^ m as u64;
            for round in 0..24 {
                let mut weights = Vec::with_capacity(m);
                let span = (round % (MAX_CODE_LENGTH + 1)) as u64 + 1;
                for _ in 0..m {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    weights.push((state % span) as u8);
                }
                check_floor(&weights);
            }
        }
    }

    fn check_floor_with(
        weights: &[u8],
        fse: &mut fse_encoder::FseBuildScratch,
        desc: &mut Vec<u8>,
        desc_fse: &mut Vec<u8>,
        floor_desc_fse: &mut Vec<u8>,
    ) {
        assert!((4..=128).contains(&weights.len()));
        let last_two = [weights[weights.len() - 2], weights[weights.len() - 1]];
        let floor = desc_len_floor_from_weights(weights, last_two, floor_desc_fse);
        write_weights_desc_from(weights, fse, desc, desc_fse);
        assert!(
            floor <= desc.len(),
            "floor {floor} exceeds serialized {} for m={} weights={weights:?}",
            desc.len(),
            weights.len()
        );
        assert!(floor >= 1);
    }

    #[test]
    fn floor_keeps_raw_fallback_exact() {
        // All-equal and all-distinct streams skip the FSE form: the floor is
        // the raw 4-bit length.
        let mut raw = Vec::new();
        let mut fse = fse_encoder::FseBuildScratch::default();
        let mut desc = Vec::new();
        let mut desc_fse = Vec::new();
        write_weights_desc_from(&[1u8; 9], &mut fse, &mut desc, &mut desc_fse);
        raw.push(desc.len());
        let mut floor_desc_fse = Vec::new();
        assert_eq!(
            desc_len_floor_from_weights(&[1u8; 9], [1, 1], &mut floor_desc_fse),
            raw[0]
        );
        let distinct: Vec<u8> = (0..12).collect();
        write_weights_desc_from(&distinct, &mut fse, &mut desc, &mut desc_fse);
        let last_two = [distinct[10], distinct[11]];
        assert_eq!(
            desc_len_floor_from_weights(&distinct, last_two, &mut floor_desc_fse),
            desc.len()
        );
    }

    /// Every weight vector over a small value range, including the streams
    /// the FSE gate sends to the raw form and the high-weight alphabets:
    /// the floor stays under the serialized description on all of them.
    #[test]
    fn floor_bounds_exhaustive_weight_vectors() {
        let mut fse = fse_encoder::FseBuildScratch::default();
        let mut desc = Vec::new();
        let mut desc_fse = Vec::new();
        let mut floor_fse = Vec::new();
        // (length, alphabet size, alphabet base)
        let cases = [
            (4usize, 4u32, 0u32),
            (5, 4, 0),
            (6, 4, 0),
            (7, 3, 0),
            (8, 3, 0),
            (9, 2, 0),
            (10, 2, 0),
            (4, 4, 8),
            (5, 4, 8),
        ];
        for (m, alphabet, base) in cases {
            let mut weights = vec![0u8; m];
            for code in 0..alphabet.pow(m as u32) {
                let mut rest = code;
                for w in &mut weights {
                    *w = (base + rest % alphabet) as u8;
                    rest /= alphabet;
                }
                check_floor_with(&weights, &mut fse, &mut desc, &mut desc_fse, &mut floor_fse);
            }
        }
    }

    /// Random weight streams over every legal length from 4 to 128 weights:
    /// flat, skewed and bimodal alphabets plus both extremes in the last two
    /// slots the stream spends on the start states.
    #[test]
    fn floor_bounds_random_weight_streams() {
        let mut fse = fse_encoder::FseBuildScratch::default();
        let mut desc = Vec::new();
        let mut desc_fse = Vec::new();
        let mut floor_fse = Vec::new();
        let mut state = 0x0123_4567_89ab_cdefu64;
        let mut next = |modulus: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % modulus
        };
        for m in 4..=128usize {
            for round in 0..6 {
                let span = next(MAX_CODE_LENGTH as u64 + 1) + 1;
                let mut weights = Vec::with_capacity(m);
                for i in 0..m {
                    let w = match round {
                        1 => {
                            if next(10) == 0 {
                                next(MAX_CODE_LENGTH as u64 + 1)
                            } else {
                                0
                            }
                        },
                        2 => {
                            if i < 2 {
                                MAX_CODE_LENGTH as u64 - next(2)
                            } else {
                                next(2)
                            }
                        },
                        _ => next(span),
                    };
                    weights.push(w as u8);
                }
                check_floor_with(&weights, &mut fse, &mut desc, &mut desc_fse, &mut floor_fse);
            }
        }
    }

    /// One tANS step's emitted width is never below the bound the floor
    /// charges, checked over every reachable biased state of tables built
    /// from normalized weight streams at several table logs.
    #[test]
    fn min_nb_bits_bounds_every_real_transition() {
        let mut fse = fse_encoder::FseBuildScratch::default();
        let mut state = 0x7f4a_7c15_9e37_79b9u64;
        let mut next = |modulus: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % modulus
        };
        for m in [4usize, 5, 8, 16, 31, 64, 97, 128, 128, 100, 77, 52] {
            let span = next(MAX_CODE_LENGTH as u64) + 2;
            let mut weights = Vec::with_capacity(m);
            for _ in 0..m {
                weights.push(next(span) as u8);
            }
            let mut counts = [0u32; MAX_CODE_LENGTH + 1];
            for &w in &weights {
                counts[w as usize] += 1;
            }
            let mut max_w = 0usize;
            let mut max_count = 0u32;
            for (w, &c) in counts.iter().enumerate() {
                if c != 0 {
                    max_w = w;
                }
                if c > max_count {
                    max_count = c;
                }
            }
            // The serializer's raw-form pre-checks own these streams.
            if max_count == m as u32 || max_count <= 1 {
                continue;
            }
            let table_log = fse_encoder::optimal_table_log(6, m, max_w);
            let mut norm = [0i32; MAX_CODE_LENGTH + 1];
            if !fse_encoder::normalize_count(&mut norm, table_log, &counts, m, max_w, false) {
                continue;
            }
            let table = fse_encoder::build_table_from_probabilities_into(
                &norm[..=max_w],
                table_log,
                &mut fse,
            );
            let acc_log = u32::from(table_log);
            let table_size = 1usize << table_log;
            for (w, &c) in counts[..=max_w].iter().enumerate() {
                if c == 0 {
                    continue;
                }
                let bound = min_nb_bits(norm[w], acc_log);
                for biased in table_size..2 * table_size {
                    let (nb, ..) = table.step(w as u8, biased as u32);
                    assert!(
                        u64::from(nb) >= bound,
                        "symbol {w} prob {} emitted {nb} bits below bound {bound} at state \
                         {biased} (m={m} table_log={table_log})",
                        norm[w]
                    );
                }
            }
        }
    }
}

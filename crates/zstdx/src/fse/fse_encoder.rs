use alloc::{boxed::Box, vec::Vec};

use super::ACC_LOG_OFFSET;
use crate::{
    bit_io::BitWriter,
    blocks::sequence_section::{
        LL_DEFAULT_ACC_LOG, LL_DEFAULT_DISTRIBUTION, ML_DEFAULT_ACC_LOG, ML_DEFAULT_DISTRIBUTION,
        OF_DEFAULT_ACC_LOG, OF_DEFAULT_DISTRIBUTION,
    },
    encoding::seq_codes::SEQ_CODE_SPACE,
};

pub(crate) struct FSEEncoder<'output, V: AsMut<Vec<u8>>> {
    pub(super) table: FSETable,
    writer: &'output mut BitWriter<V>,
}

impl<V: AsMut<Vec<u8>>> FSEEncoder<'_, V> {
    pub fn new(table: FSETable, writer: &mut BitWriter<V>) -> FSEEncoder<'_, V> {
        FSEEncoder { table, writer }
    }

    #[cfg(any(test, feature = "fuzz_exports"))]
    pub fn into_table(self) -> FSETable {
        self.table
    }

    /// Consume the encoder, returning its table's transition buffer to a
    /// build pool (see [`FseBuildScratch`]).
    pub(crate) fn finish(self, scratch: &mut FseBuildScratch) {
        self.table.recycle(scratch);
    }

    /// Encodes the data using the provided table
    /// Writes
    /// * Table description
    /// * Encoded data
    /// * Last state index
    /// * Padding bits to fill up last byte
    #[cfg(any(test, feature = "fuzz_exports"))]
    pub fn encode(&mut self, data: &[u8]) {
        self.write_table();

        let acc_log = self.acc_log() as u32;
        let mut state = self.table.start_index(data[data.len() - 1]);
        for x in data[0..data.len() - 1].iter().rev().copied() {
            let (nb, emit, next) = self.table.step(x, state);
            self.writer.write_bits(emit as u64, nb as usize);
            state = next;
        }
        self.writer
            .write_bits((state & ((1 << acc_log) - 1)) as u64, acc_log as usize);

        let bits_to_fill = self.writer.misaligned();
        if bits_to_fill == 0 {
            self.writer.write_bits(1u32, 8);
        } else {
            self.writer.write_bits(1u32, bits_to_fill);
        }
    }

    /// Encodes the data using the provided table but with two interleaved streams
    /// Writes
    /// * Table description
    /// * Encoded data with two interleaved states
    /// * Both Last state indexes
    /// * Padding bits to fill up last byte
    ///
    /// Requires `data.len() >= 4`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn encode_interleaved(&mut self, data: &[u8]) {
        self.write_table();
        self.encode_interleaved_body_impl::<0, false>(data);
    }

    /// [`Self::encode_interleaved`] for Huffman weight streams: tables with at
    /// least five weights normalize to accuracy log 5, so the body carries a
    /// feature-compiled BMI2 copy at that constant log. Four-weight tables
    /// land at accuracy log 6 and take the runtime-log body. Requires the same
    /// `data.len() >= 4` as [`Self::encode_interleaved`].
    pub(crate) fn encode_interleaved_weights(&mut self, data: &[u8]) {
        self.write_table();
        #[cfg(all(target_arch = "x86_64", feature = "std"))]
        if self.acc_log() == 5 && std::is_x86_feature_detected!("bmi2") {
            // SAFETY: bmi2 was just detected at runtime.
            unsafe { self.encode_interleaved_body_bmi2::<5>(data) };
            return;
        }
        match self.acc_log() {
            5 => self.encode_interleaved_body_impl::<5, false>(data),
            _ => self.encode_interleaved_body_impl::<0, false>(data),
        }
    }

    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    #[target_feature(enable = "bmi2")]
    unsafe fn encode_interleaved_body_bmi2<const ACC_LOG: u8>(&mut self, data: &[u8]) {
        self.encode_interleaved_body_impl::<ACC_LOG, true>(data);
    }

    #[inline(always)]
    fn encode_interleaved_body_impl<const ACC_LOG: u8, const BMI2: bool>(&mut self, data: &[u8]) {
        debug_assert!(data.len() >= 4, "interleaved body needs four symbols");
        let acc_log = if ACC_LOG == 0 {
            self.acc_log() as usize
        } else {
            ACC_LOG as usize
        };
        let mask = (1u32 << acc_log) - 1;
        let parts = self.table.tab_parts();
        let (tt, st) = (parts.tt, parts.st);
        let mut state_1 = self.table.start_index(data[data.len() - 1]);
        let mut state_2 = self.table.start_index(data[data.len() - 2]);

        // Each pair of transitions emits at most `2 * acc_log` bits, so
        // flushing all full bytes when the pending width reaches
        // `64 - 2 * acc_log` keeps the accumulator below 64 bits with one
        // register-resident carry chain.
        let flush_at = 64 - 2 * acc_log;
        let max_bytes = (data.len() * acc_log) / 8 + 16;
        let mut hot = self.writer.hot();
        let (mut acc, mut bits, mut pos) = hot.enter();
        // Pending full bytes from the table description land before the
        // stream body: the writer stays byte aligned across `write_table`.
        let pending = bits / 8;
        if pending > 0 {
            hot.reserve(pos, max_bytes);
            // SAFETY: the reserve covers the store; the bytes past the
            // semantic prefix are rewritten by the body stores below or
            // snapped off by the final publish.
            unsafe { hot.store_u64(pos, acc) };
            pos += pending;
            acc >>= 8 * pending;
            bits -= 8 * pending;
        }
        hot.reserve(pos, max_bytes);
        let base = hot.base();
        // SAFETY: `pos` starts at the buffer length and the upfront
        // reserve covers every store below plus one store overshoot.
        let mut cur = unsafe { base.add(pos) };
        macro_rules! push {
            ($v:expr, $nb:expr) => {{
                let nb: usize = $nb;
                if bits >= flush_at {
                    let k = bits >> 3;
                    // SAFETY: `cur` advances only over reserved bytes.
                    unsafe {
                        cur.cast::<u64>().write_unaligned(acc.to_le());
                        cur = cur.add(k);
                    }
                    acc >>= 8 * k;
                    bits -= 8 * k;
                }
                acc |= ($v) << bits;
                bits += nb;
            }};
        }
        // One arithmetic step on the hoisted transition table, matching
        // [`FSETable::step`].
        macro_rules! step {
            ($sym:expr, $state:expr) => {{
                // SAFETY: `$sym` is a u8 indexing the 256-entry tt array;
                // the state arithmetic lands inside this table's state row
                // (the [`FSETable::step`] invariant).
                let t = unsafe { *tt.get_unchecked($sym as usize) };
                let nb = $state.wrapping_add(t as u32) >> 16;
                let emit = if BMI2 {
                    #[cfg(target_arch = "x86_64")]
                    {
                        // SAFETY: the caller's target-feature wrapper enables bmi2.
                        unsafe { core::arch::x86_64::_bzhi_u32($state, nb) }
                    }
                    #[cfg(not(target_arch = "x86_64"))]
                    {
                        $state & ((1u32 << nb) - 1)
                    }
                } else {
                    $state & ((1u32 << nb) - 1)
                };
                let idx = ($state >> nb).wrapping_add((t >> 32) as u32);
                // SAFETY: the biased state cycles below twice the table
                // size and delta finds the symbol's row inside the state
                // table (`FSETable::step`).
                $state = unsafe { *st.get_unchecked(idx as usize) } as u32;
                debug_assert!(nb as usize <= acc_log);
                (nb, emit)
            }};
        }

        // The first two symbols are represented by the start states
        // Then encode the state transitions for two symbols at a time
        let mut idx = data.len() - 4;
        loop {
            // SAFETY: `data.len() >= 4` (the encode contract above) and the
            // index starts at `len - 4` and steps down by two to 0 or 1, so
            // `idx` and `idx + 1` are inside `data`.
            let hi = unsafe { *data.get_unchecked(idx + 1) };
            // SAFETY: same bound argument as `hi`.
            let lo = unsafe { *data.get_unchecked(idx) };
            let (nb1, emit1) = step!(hi, state_1);
            let (nb2, emit2) = step!(lo, state_2);
            push!(
                (emit1 as u64) | ((emit2 as u64) << nb1),
                (nb1 + nb2) as usize
            );
            if idx < 2 {
                break;
            }
            idx -= 2;
        }

        // Determine if we have an even or odd number of symbols to encode
        // If odd we need to encode the last states transition and encode the final states in the
        // flipped order
        if idx == 1 {
            // SAFETY: `data.len() >= 4`.
            let odd_sym = unsafe { *data.get_unchecked(0) };
            let (nb, emit) = step!(odd_sym, state_1);
            push!(emit as u64, nb as usize);
            push!((state_2 & mask) as u64, acc_log);
            push!((state_1 & mask) as u64, acc_log);
        } else {
            push!((state_1 & mask) as u64, acc_log);
            push!((state_2 & mask) as u64, acc_log);
        }

        let bits_to_fill = if bits.is_multiple_of(8) {
            8
        } else {
            8 - (bits & 7)
        };
        push!(1u64, bits_to_fill);
        let full = bits >> 3;
        if full > 0 {
            // SAFETY: the reserve covers this store and the semantic prefix
            // ends at `cur + full`.
            unsafe {
                cur.cast::<u64>().write_unaligned(acc.to_le());
                cur = cur.add(full);
            }
            acc >>= 8 * full;
            bits -= 8 * full;
        }
        debug_assert_eq!(bits, 0);
        // SAFETY: `cur` advanced only over bytes covered by the reserve.
        let end = unsafe { cur.offset_from(base) } as usize;
        hot.publish(acc, bits, end);
    }

    fn write_table(&mut self) {
        self.table.write_table(self.writer);
    }

    pub(super) fn acc_log(&self) -> u8 {
        self.table.acc_log()
    }
}

/// log2 for entropy and table-cost estimates. `f64::log2` needs std; the
/// no-std fallback is a linear-mantissa approximation (error < 0.086),
/// which every consumer tolerates: the estimates only steer selections
/// between options whose costs differ by percent-level margins.
#[inline(always)]
pub(crate) fn approx_log2(x: f64) -> f64 {
    #[cfg(feature = "std")]
    {
        x.log2()
    }
    #[cfg(not(feature = "std"))]
    {
        let bits = x.to_bits();
        let exp = ((bits >> 52) & 0x7ff) as i32 - 1023;
        let frac = (bits & ((1u64 << 52) - 1)) as f64 / (1u64 << 52) as f64;
        exp as f64 + frac
    }
}

/// Recycled scratch for entropy-table builds, pooled in the compressor
/// state: table buffers only need capacity, because the tt entries and the
/// state table are fully overwritten by the build walk (dead symbols get
/// the dead fill, every state slot is written). A buffer zeroes its tail at
/// most once per size, not once per table.
pub(crate) struct FseBuildScratch {
    /// State-owner map. High-water buffer: every slot up to `table_size` is
    /// written by each build (the row-start pass debug-asserts the sum
    /// invariant that guarantees coverage), so no per-build clearing.
    owner: Vec<u8>,
    /// Contiguous symbol-run staging for the no-low-prob spread fast path
    /// (`table_size + 8` bytes; the u64 run writes may overrun the last run
    /// by up to 7 bytes). High-water buffer, same coverage argument.
    spread: Vec<u8>,
    /// Retired table buffers (their `len` is the initialized prefix).
    spare: Vec<Vec<u64>>,
    /// Lane-split sequence-code histograms for `choose_tables_fast` (four
    /// sub-histograms per LL/ML/OF channel). Pooled, and only the
    /// [`SEQ_CODE_SPACE`]-entry prefix of each lane is cleared per use:
    /// wire codes never reach 64, so no increment can touch and no merge
    /// can read the stale tail. A 128 KiB block holds fewer than 43,691
    /// sequences (each carries a match of at least three bytes), so a u16
    /// lane cannot overflow; the lane path is gated on that bound. The
    /// lanes stay 256-wide so the per-sequence increments with unmasked u8
    /// wire codes remain bounds-check-free.
    seq_lanes: Box<[[u16; 256]; 12]>,
    /// Serialization probe for [`ncount_cost_bytes`] (selection-side
    /// description measuring).
    ncount_probe: Vec<u8>,
}

/// Pool depth: the three sequence tables plus the Huffman weight table can
/// be in flight per block.
const FSE_SPARE_CAP: usize = 4;

impl Default for FseBuildScratch {
    fn default() -> Self {
        Self {
            owner: Vec::new(),
            spread: Vec::new(),
            spare: Vec::new(),
            seq_lanes: Box::new([[0; 256]; 12]),
            ncount_probe: Vec::new(),
        }
    }
}

impl FseBuildScratch {
    /// Borrow the lane histograms with every lane's touched prefix
    /// (the code space, < 64 entries) cleared; see [`Self::seq_lanes`].
    pub(crate) fn take_seq_lanes(&mut self) -> &mut [[u16; 256]; 12] {
        let lanes = self.seq_lanes.as_mut();
        for lane in lanes.iter_mut() {
            lane[..SEQ_CODE_SPACE].fill(0);
        }
        lanes
    }

    /// Take a buffer whose first `len` entries are initialized.
    fn take_tab(&mut self, len: usize) -> Vec<u64> {
        let mut v = match self.spare.iter().position(|v| v.capacity() >= len) {
            Some(i) => self.spare.swap_remove(i),
            None => Vec::with_capacity(len),
        };
        if v.len() < len {
            v.resize(len, 0);
        } else {
            v.truncate(len);
        }
        v
    }

    /// Keep a retired buffer: at capacity, the pool swaps out its smallest.
    fn recycle(&mut self, v: Vec<u64>) {
        if self.spare.len() < FSE_SPARE_CAP {
            self.spare.push(v);
        } else if self.spare.iter().all(|s| s.capacity() >= v.capacity()) {
            // Every pooled buffer is at least as large: drop the retiree.
        } else {
            let smallest = self
                .spare
                .iter_mut()
                .min_by_key(|s| s.capacity())
                .expect("pool is non-empty at capacity");
            *smallest = v;
        }
    }
}

#[derive(Debug, Clone)]
pub struct FSETable {
    /// Sum of all probabilities (2^acc_log).
    pub(crate) table_size: usize,
    /// Alphabet prefix length: symbols at or beyond it are dead. Bounds
    /// every per-symbol scan, so the probs region past it never needs
    /// clearing between pooled builds.
    nsym: u16,
    /// All per-table data in ONE pooled buffer, so moving the table (build
    /// return, mode enum, previous-table slot) moves one pointer instead of
    /// memcpy-ing the fat per-symbol arrays: an [`FseHead`] (tt, probs,
    /// start) with the state table (`table_size` u16 entries) trailing at
    /// the head's const-asserted size.
    ///
    /// `tt[code]` (libzstd's `FSE_CTable` arithmetic form) packs
    /// `delta_nb_bits` (low u32) and `delta_find_state` (high u32, two's
    /// complement); one step is `nb = (state + delta_nb_bits) >> 16`,
    /// `next = state_table[(state >> nb) + delta_find_state]`, and the
    /// emitted value is the biased state's low `nb` bits. `probs` holds the
    /// normalized probability per symbol (positive weight, -1 for the
    /// low-probability wire form, 0 for absent symbols, serialized by
    /// `write_table` in symbol order). `start` holds the biased encoding
    /// start state per symbol (`table_size + state index`): the symbol's
    /// lowest spread position, mirroring libzstd's `FSE_initCState2` ("the
    /// smallest state value possible" — its decode entry always consumes
    /// >= 1 bit).
    tab: Vec<u64>,
    /// Precomputed [`Self::symbol_bit_cost`] per symbol for tables built from
    /// fixed probabilities (dictionary tables and the predefined defaults),
    /// which serve as repeat candidates on every block; fresh per-block
    /// tables leave this `None` and compute the cost on demand. Symbols the
    /// table cannot code carry [`INVALID_REPEAT_COST`].
    bit_cost: Option<Box<[f64; 256]>>,
}

/// Cost sentinel for symbols a fixed-probability table cannot code: any
/// live occurrence adds at least this much to the repeat cost sum, far above
/// every valid cost (12 bits times a 128 KiB block's sequences), so the
/// post-loop check disqualifies the table.
pub(crate) const INVALID_REPEAT_COST: f64 = 1.0e30;

/// The fixed per-symbol regions of [`FSETable::tab`], in build order.
/// `#[repr(C)]` pins the field order, so the trailing state table starts at
/// the struct's size and the overlay carries no hand-computed offsets.
#[repr(C)]
struct FseHead {
    /// Transition entries (see [`FSETable::tab`]).
    tt: [u64; 256],
    /// Normalized probability per symbol (the NCount domain).
    probs: [i32; 256],
    /// Biased encode start state per symbol (see [`FSETable::start_index`]).
    start: [u16; 256],
}

const _: () = {
    // Pins the overlay the build walks and the encode addressing assume:
    // the state table starts at the head's size, on a u64 boundary (byte
    // 3584, where the previous hand-computed constants put it).
    assert!(size_of::<FseHead>() == 3584);
    assert!(size_of::<FseHead>().is_multiple_of(size_of::<u64>()));
};

/// u64 length of the [`FseHead`] region of a tab buffer.
const HEAD_U64_LEN: usize = size_of::<FseHead>() / size_of::<u64>();
/// u16 offset of the state table right behind [`FseHead`].
const HEAD_U16_OFF: usize = size_of::<FseHead>() / size_of::<u16>();

/// Hot-loop parts of one [`FSETable`] (see [`FSETable::tab_parts`]): the
/// transition array and the state table, derived once per table so the
/// encode loop's step stays at two indexed loads.
pub(crate) struct FseParts<'a> {
    /// Transition entries (`tt[code]`, libzstd's arithmetic form).
    pub(crate) tt: &'a [u64; 256],
    /// The state table (`table_size` u16 entries, symbol-major rows).
    pub(crate) st: &'a [u16],
}

impl FSETable {
    /// One tANS encode step: `(nb_bits, emitted value, next state)` for
    /// encoding `code` while in the biased running state `state`. The
    /// emitted value is already masked to `nb_bits`.
    #[cfg(any(test, feature = "fuzz_exports"))]
    #[inline(always)]
    pub(crate) fn step(&self, code: u8, state: u32) -> (u32, u32, u32) {
        let t = self.head().tt[code as usize];
        let nb = state.wrapping_add(t as u32) >> 16;
        let emit = state & ((1 << nb) - 1);
        let idx = (state >> nb).wrapping_add((t >> 32) as u32);
        let next = self.state_table()[idx as usize] as u32;
        (nb, emit, next)
    }

    /// The fixed head regions of the table buffer (see [`FseHead`]).
    fn head(&self) -> &FseHead {
        // SAFETY: the buffer's u64 length covers the head and its bytes are
        // initialized: fresh buffers are zeroed
        // ([`build_table_from_probabilities`]), pooled ones keep the prefix
        // written by earlier builds ([`FseBuildScratch::take_tab`]).
        unsafe { &*self.tab.as_ptr().cast::<FseHead>() }
    }

    /// Hot-loop parts of the table (see [`FseParts`]): one derivation per
    /// table serves a whole encode loop.
    pub(crate) fn tab_parts(&self) -> FseParts<'_> {
        FseParts {
            tt: &self.head().tt,
            st: self.state_table(),
        }
    }

    fn state_table(&self) -> &[u16] {
        // SAFETY: the state table is `table_size` u16 entries at the
        // const-asserted head-size offset inside the tab allocation (the
        // buffer's u64 length covers HEAD_U64_LEN + ceil(table_size / 2)).
        unsafe {
            core::slice::from_raw_parts(
                self.tab.as_ptr().cast::<u16>().add(HEAD_U16_OFF),
                self.table_size,
            )
        }
    }

    /// Normalized probabilities over the live alphabet prefix
    /// (`nsym` entries; see [`Self::nsym`]).
    /// The normalized probabilities (the NCount domain: `-1` marks the
    /// low-probability wire form), read by cross-entropy costing.
    pub(crate) fn probs_slice(&self) -> &[i32] {
        &self.head().probs
    }

    /// Index of the state encoding a block's last `symbol` starts from
    /// (biased: `table_size + index`).
    #[inline(always)]
    pub(crate) fn start_index(&self, symbol: u8) -> u32 {
        self.head().start[symbol as usize] as u32
    }

    pub fn acc_log(&self) -> u8 {
        self.table_size.ilog2() as u8
    }

    /// The highest symbol the table has a probability entry for
    /// (inclusive). For the predefined tables this is the coverage bound
    /// that rules the predefined mode out (see `select_from_counts`);
    /// for any table it bounds repeat-mode eligibility.
    pub(crate) fn max_symbol(&self) -> u8 {
        (self.nsym - 1) as u8
    }

    /// Per-occurrence bit cost of `symbol` for repeat-table selection:
    /// log2(table_size / prob). `None` when the symbol has no state, which
    /// disqualifies the table from being repeated for a histogram that uses
    /// it. The -1 low-probability wire form behaves like a single state.
    /// The `nsym` bound is what makes a recycled table's stale probs tail
    /// unobservable.
    pub(crate) fn symbol_bit_cost(&self, symbol: u8) -> Option<f64> {
        if symbol as usize >= self.nsym as usize {
            return None;
        }
        let p = self.head().probs[symbol as usize];
        if p == 0 {
            return None;
        }
        if let Some(costs) = &self.bit_cost {
            return Some(costs[symbol as usize]);
        }
        Some(approx_log2(
            self.table_size as f64 / p.unsigned_abs() as f64,
        ))
    }

    /// Fill [`Self::bit_cost`] with the exact per-symbol repeat costs (same
    /// expression as [`Self::symbol_bit_cost`]). Symbols the table cannot
    /// code keep [`INVALID_REPEAT_COST`], so the cost sum disqualifies the
    /// table without a per-symbol coverage branch.
    fn precompute_bit_cost(mut self) -> Self {
        let mut costs = Box::new([INVALID_REPEAT_COST; 256]);
        let probs = &self.head().probs;
        for s in 0..self.nsym as usize {
            let p = probs[s];
            if p != 0 {
                costs[s] = approx_log2(self.table_size as f64 / p.unsigned_abs() as f64);
            }
        }
        self.bit_cost = Some(costs);
        self
    }

    /// [`Self::symbol_bit_cost`] summed over `counts[..=max_symbol]`, using
    /// the fixed-probability tables' precomputed costs directly: the
    /// absent-symbol sentinel carries into the sum, so one branch after the
    /// loop rejects any uncovered live symbol. `None` when the table cannot
    /// code the histogram.
    pub(crate) fn repeat_cost_bits(&self, counts: &[u32], max_symbol: usize) -> Option<f64> {
        if let Some(costs) = &self.bit_cost {
            if max_symbol >= self.nsym as usize {
                return None;
            }
            let mut bits = 0.0f64;
            for s in 0..=max_symbol {
                // SAFETY: `max_symbol < nsym <= 256` bounds the counts slice.
                let c = unsafe { *counts.get_unchecked(s) };
                // SAFETY: `max_symbol < nsym <= 256` bounds the cost array.
                let cost = unsafe { *costs.get_unchecked(s) };
                bits += c as f64 * cost;
            }
            if bits >= INVALID_REPEAT_COST {
                None
            } else {
                Some(bits)
            }
        } else {
            let mut bits = 0.0f64;
            for (s, &c) in counts[..=max_symbol].iter().enumerate() {
                if c > 0 {
                    bits += c as f64 * self.symbol_bit_cost(s as u8)?;
                }
            }
            Some(bits)
        }
    }

    /// libzstd's `FSE_getMaxNbBits`: the widest bit draw decoding `symbol`
    /// can take, `(deltaNbBits + 2^16 - 1) >> 16` off the table's
    /// arithmetic form.
    pub(crate) fn max_nb_bits(&self, symbol: u8) -> u32 {
        (self.head().tt[symbol as usize] as u32 + 0xffff) >> 16
    }

    /// Return the table buffer to a build pool (see
    /// [`FseBuildScratch`]); the table must not be used afterwards.
    pub(crate) fn recycle(self, scratch: &mut FseBuildScratch) {
        scratch.recycle(self.tab);
    }

    pub(crate) fn write_table<V: AsMut<Vec<u8>>>(&self, writer: &mut BitWriter<V>) {
        write_ncount(
            &self.head().probs[..self.nsym as usize],
            self.acc_log(),
            writer,
        );
    }
}

/// Serialize one normalized distribution as the wire NCount stream
/// (`FSE_writeNCount`'s shape — see [`FSETable::write_table`]).
pub(crate) fn write_ncount<V: AsMut<Vec<u8>>>(
    probs: &[i32],
    acc_log: u8,
    writer: &mut BitWriter<V>,
) {
    // The serializable range: below ACC_LOG_OFFSET the nibble would
    // underflow (an RLE table's acc_log of 0 must take the raw-byte wire
    // mode, never this serializer), and the builder's transition packing
    // caps accuracy at 2^12 states.
    debug_assert!((ACC_LOG_OFFSET..=12).contains(&acc_log));
    let table_size = 1usize << acc_log;
    let nsym = probs.len();

    // libzstd's FSE_writeNCount shape, widened to a 64-bit local
    // accumulator over the writer's hot state: the description is
    // assembled in registers and flushed as unaligned u64 stores
    // instead of one BitWriter call per symbol, and `threshold`/
    // `nb_bits` track ilog2(remaining) incrementally instead of a
    // per-symbol lzcnt.
    let mut hot = writer.hot();
    let (mut acc, mut nb, mut pos) = hot.enter();
    // Upper bound: 4 header bits, acc_log+1 (<= 13) bits per symbol and
    // one 2-bit marker per zero symbol (zero runs cost less).
    hot.reserve(pos, (4 + 15 * nsym) / 8 + 16);

    // Push the full bytes of `acc` to the output; the u64 store's
    // overshoot past pos + nb/8 is overwritten by the next store or cut
    // off by the publish. Entering any add below, nb <= 47, so the
    // widest add (16 bits) never overflows the accumulator.
    macro_rules! flush {
        () => {
            if nb >= 48 {
                // SAFETY: the covering reserve above holds at every pos this
                // loop reaches (`common::overrun`).
                unsafe { hot.store_u64(pos, acc) };
                pos += nb >> 3;
                acc >>= (nb >> 3) * 8;
                nb &= 7;
            }
        };
    }

    // The writer may enter with up to 63 pending bits; one conditional
    // flush establishes the nb <= 47 invariant every add below relies on.
    flush!();
    acc |= u64::from(acc_log - ACC_LOG_OFFSET) << nb;
    nb += 4;
    // Re-establish the nb <= 47 invariant before the first symbol: the
    // header can push nb to 51, and a 13-bit first symbol (acc_log 12)
    // would reach 64, overflowing the flush's `acc >>` shift below.
    flush!();

    let mut remaining = table_size + 1;
    let mut threshold = table_size;
    let mut nb_bits = acc_log as usize + 1;
    let mut s = 0usize;
    while s < nsym && remaining > 1 {
        let prob = probs[s];
        s += 1;
        let max = 2 * threshold - 1 - remaining;
        let mut value = (prob + 1) as usize;
        remaining -= prob.unsigned_abs() as usize;
        if value >= threshold {
            value += max;
        }
        acc |= (value as u64) << nb;
        nb += nb_bits - (value < max) as usize;
        while remaining < threshold {
            nb_bits -= 1;
            threshold >>= 1;
        }
        flush!();
        if prob == 0 {
            // Zero-probability run: 2-bit markers, three zeros per
            // marker, eight markers as one 0xFFFF pair. A run reaching
            // the live alphabet's end needs no terminator: the outer
            // loop stops on the probability sum.
            let mut run = 0usize;
            while s < nsym && probs[s] == 0 {
                s += 1;
                run += 1;
            }
            while run >= 24 {
                acc |= 0xffff_u64 << nb;
                nb += 16;
                flush!();
                run -= 24;
            }
            while run >= 3 {
                acc |= 3_u64 << nb;
                nb += 2;
                run -= 3;
            }
            acc |= (run as u64) << nb;
            nb += 2;
        }
        flush!();
    }
    hot.publish(acc, nb, pos);
    let fill = writer.misaligned();
    writer.write_bits(0u8, fill);
}

/// libzstd's `ZSTD_NCountCost`: the exact serialized description size of a
/// fresh table for this histogram — normalization at the selection
/// semantics (no last-code decrement, total = `nb_seq`,
/// `useLowProbCount(nb_seq)`), then the real serializer into a probe
/// buffer. `None` when normalization fails (the caller treats the fresh
/// candidate as unavailable, like C's forwarded error).
pub(crate) fn ncount_cost_bytes(
    counts: &[u32; SEQ_CODE_SPACE],
    nb_seq: usize,
    max_symbol: usize,
    max_log: u8,
    scratch: &mut FseBuildScratch,
) -> Option<usize> {
    debug_assert!(nb_seq > 1);
    let table_log = optimal_table_log(max_log, nb_seq, max_symbol);
    let mut norm = [0i32; SEQ_CODE_SPACE];
    if !normalize_count(
        &mut norm,
        table_log,
        counts,
        nb_seq,
        max_symbol,
        nb_seq >= 2048,
    ) {
        return None;
    }
    let probe = &mut scratch.ncount_probe;
    probe.clear();
    let mut writer = BitWriter::from(&mut *probe);
    write_ncount(&norm[..=max_symbol], table_log, &mut writer);
    writer.flush();
    Some(probe.len())
}

/// Legacy histogram normalization, only used by the FSE round-trip test
/// helper (the literals weight table and sequence tables use the ported
/// libzstd builders).
#[cfg(any(test, feature = "fuzz_exports"))]
pub(crate) fn build_table_from_data_into(
    data: impl Iterator<Item = u8>,
    max_log: u8,
    avoid_0_numbit: bool,
    scratch: &mut FseBuildScratch,
) -> FSETable {
    let mut counts = [0; 256];
    let mut max_symbol = 0;
    for x in data {
        counts[x as usize] += 1;
    }
    for (idx, count) in counts.iter().copied().enumerate() {
        if count > 0 {
            max_symbol = idx;
        }
    }
    build_table_from_counts(&counts[..=max_symbol], max_log, avoid_0_numbit, scratch)
}

#[cfg(any(test, feature = "fuzz_exports"))]
pub fn build_table_from_data(
    data: impl Iterator<Item = u8>,
    max_log: u8,
    avoid_0_numbit: bool,
) -> FSETable {
    build_table_from_data_into(
        data,
        max_log,
        avoid_0_numbit,
        &mut FseBuildScratch::default(),
    )
}

/// libzstd's FSE_minTableLog: the smallest table size that can safely
/// represent `src_size` symbols over `max_symbol` distinct values.
fn min_table_log(src_size: usize, max_symbol: usize) -> u8 {
    let min_bits_src = usize::BITS - src_size.leading_zeros() + 1; // highbit + 1
    let min_bits_symbols = (usize::BITS - 1 - max_symbol.leading_zeros()) + 2;
    min_bits_src.min(min_bits_symbols) as u8
}

/// libzstd's FSE_optimalTableLog: pick the accuracy that pays for itself at
/// this number of symbols (fewer symbols don't justify a big table), still
/// respecting the minimum needed to represent every symbol value.
pub(crate) fn optimal_table_log(max_log: u8, src_size: usize, max_symbol: usize) -> u8 {
    debug_assert!(src_size > 1);
    let highbit = usize::BITS - (src_size - 1).leading_zeros() - 1;
    // libzstd computes this in U32 and lets it wrap: an underflowed cap (few
    // source symbols) simply never applies.
    let max_bits_src = highbit.wrapping_sub(2);
    let min_bits = min_table_log(src_size, max_symbol) as u32;
    let mut table_log = max_log as u32;
    if max_bits_src < table_log {
        table_log = max_bits_src;
    }
    if min_bits > table_log {
        table_log = min_bits;
    }
    table_log = table_log.clamp(5, 12);
    table_log as u8
}

/// A degenerate one-state table for the sequence-table RLE wire mode: the
/// table description is a single code byte and every transition costs zero
/// bits, so encoding routes through the normal path unchanged.
pub(crate) fn rle_table(code: u8, scratch: &mut FseBuildScratch) -> FSETable {
    let mut probs = [0i32; 256];
    probs[code as usize] = 1;
    build_table_from_probabilities_into_no_low(&probs[..=code as usize], 0, scratch)
}

/// libzstd's set_compressed table build for sequence code histograms: the
/// table log comes from the full sequence count, the last sequence's code
/// loses one count (its symbol is carried by the initial state), and the
/// remaining counts are normalized with the ported FSE_normalizeCount.
/// Returns None when normalization fails; the caller then falls back to the
/// predefined table. `counts` is sized to the sequence-code space (wire
/// codes never reach 64), which also caps the normalization scratch.
pub(crate) fn build_normalized_table(
    counts: &mut [u32; SEQ_CODE_SPACE],
    nb_seq: usize,
    max_symbol: usize,
    max_log: u8,
    last_code: u8,
    scratch: &mut FseBuildScratch,
) -> Option<FSETable> {
    debug_assert!(nb_seq > 2);
    let table_log = optimal_table_log(max_log, nb_seq, max_symbol);
    let total = if counts[last_code as usize] > 1 {
        counts[last_code as usize] -= 1;
        nb_seq - 1
    } else {
        nb_seq
    };
    let mut norm = [0i32; SEQ_CODE_SPACE];
    let use_low_prob = total >= 2048;
    if !normalize_count(
        &mut norm,
        table_log,
        counts,
        total,
        max_symbol,
        use_low_prob,
    ) {
        return None;
    }
    Some(if use_low_prob {
        build_table_from_probabilities_into(&norm[..=max_symbol], table_log, scratch)
    } else {
        build_table_from_probabilities_into_no_low(&norm[..=max_symbol], table_log, scratch)
    })
}

/// Rounding-threshold table from libzstd's FSE_normalizeCount: fractions of a
/// vStep that justify rounding a small probability up.
const RTB_TABLE: [u64; 8] = [0, 473195, 504333, 520860, 550000, 700000, 750000, 830000];

/// Termination-guaranteed table for the normalization corner
/// (`build_normalized_table`'s `None`): one state per live symbol, the
/// remainder to the most frequent symbol. Only reached when the predefined
/// table does not cover the histogram, so encoding quality is irrelevant —
/// validity of the coverage is the whole contract.
pub(crate) fn flat_table(
    counts: &[u32; SEQ_CODE_SPACE],
    max_symbol: usize,
    scratch: &mut FseBuildScratch,
) -> FSETable {
    let live = counts[..=max_symbol].iter().filter(|&&c| c > 0).count();
    // The site guarantees at least two live symbols (a single code took the
    // RLE mode before the normalizer runs).
    debug_assert!(live >= 2);
    // ceil_log2(live) keeps one state per symbol; the floor of 5 is the
    // format's minimum accuracy log. The sequence code spaces cap live at
    // 64 symbols, so the log never exceeds 6 and always fits the tab ranges.
    let table_log = (u32::BITS - (live as u32 - 1).leading_zeros()) as u8;
    let table_log = table_log.max(5);
    let mut norm = [0i32; SEQ_CODE_SPACE];
    let mut largest = 0usize;
    let mut largest_c = 0u32;
    for (s, &c) in counts.iter().enumerate().take(max_symbol + 1) {
        if c > 0 {
            norm[s] = 1;
            if c > largest_c {
                largest_c = c;
                largest = s;
            }
        }
    }
    norm[largest] += (1 << table_log) - live as i32;
    build_table_from_probabilities_into_no_low(&norm[..=max_symbol], table_log, scratch)
}

/// Port of libzstd's FSE_normalizeCount: scale `count` (total `total` over
/// symbols 0..=max_symbol) to probabilities summing to exactly
/// `1 << table_log`, using -1 (or 1 when `use_low_prob` is false) as the
/// minimum weight. Returns false when even the M2 fallback cannot find a
/// valid distribution (the caller should then avoid a custom table).
pub(crate) fn normalize_count(
    norm: &mut [i32],
    table_log: u8,
    count: &[u32],
    total: usize,
    max_symbol: usize,
    use_low_prob: bool,
) -> bool {
    debug_assert!(norm.len() > max_symbol && count.len() > max_symbol);
    // Reslice to the live alphabet once: the per-symbol loop then runs
    // bounds-check-free.
    let norm = &mut norm[..=max_symbol];
    let count = &count[..=max_symbol];
    let low_prob: i32 = if use_low_prob {
        -1
    } else {
        1
    };
    let scale = 62 - table_log as u32;
    let step = (1u64 << 62) / (total as u64).max(1);
    let v_step = 1u64 << (scale - 20);
    let mut still_to_distribute = 1i32 << table_log;
    let mut largest = 0usize;
    let mut largest_p = 0i32;
    let low_threshold = (total >> table_log) as u32;

    for s in 0..=max_symbol {
        // count/norm are resliced to the live alphabet above, so these
        // indexings are bounds-check-free.
        let c = count[s];
        if c == 0 {
            norm[s] = 0;
            continue;
        }
        if c <= low_threshold {
            norm[s] = low_prob;
            still_to_distribute -= 1;
        } else {
            let scaled = c as u64 * step;
            let mut proba = (scaled >> scale) as i32;
            if proba < 8 {
                // proba is a u64 shifted down by >= 50 bits, hence
                // non-negative; the guard bounds it to the table.
                let rest_to_beat = v_step * RTB_TABLE[proba as usize];
                proba += (scaled - ((proba as u64) << scale) > rest_to_beat) as i32;
            }
            if proba > largest_p {
                largest_p = proba;
                largest = s;
            }
            norm[s] = proba;
            still_to_distribute -= proba;
        }
    }
    if -still_to_distribute >= norm[largest] >> 1 {
        // Corner case: the largest symbol would need more than its fair
        // share added back; redistribute with the secondary method.
        normalize_m2(norm, table_log, count, total, max_symbol, low_prob)
    } else {
        norm[largest] += still_to_distribute;
        true
    }
}

/// Port of libzstd's FSE_normalizeM2 secondary normalization: assign 1 (or
/// the low-prob weight) to all small symbols, then distribute the rest
/// proportionally on a fixed-point staircase.
fn normalize_m2(
    norm: &mut [i32],
    table_log: u8,
    count: &[u32],
    mut total: usize,
    max_symbol: usize,
    low_prob: i32,
) -> bool {
    const NOT_YET_ASSIGNED: i32 = -2;
    let mut distributed: u32 = 0;

    let low_threshold = (total >> table_log) as u32;
    let mut low_one = ((total * 3) >> (table_log + 1)) as u32;

    for s in 0..=max_symbol {
        if count[s] == 0 {
            norm[s] = 0;
            continue;
        }
        if count[s] <= low_threshold {
            norm[s] = low_prob;
            distributed += 1;
            total -= count[s] as usize;
            continue;
        }
        if count[s] <= low_one {
            norm[s] = 1;
            distributed += 1;
            total -= count[s] as usize;
            continue;
        }
        norm[s] = NOT_YET_ASSIGNED;
    }
    let mut to_distribute = (1u32 << table_log) - distributed;
    if to_distribute == 0 {
        return true;
    }

    if total / to_distribute as usize > low_one as usize {
        // risk of rounding to zero
        low_one = ((total as u64 * 3) / (to_distribute as u64 * 2)) as u32;
        for s in 0..=max_symbol {
            if norm[s] == NOT_YET_ASSIGNED && count[s] <= low_one {
                norm[s] = 1;
                distributed += 1;
                total -= count[s] as usize;
            }
        }
        to_distribute = (1u32 << table_log) - distributed;
    }

    if distributed as usize == max_symbol + 1 {
        // All values are poor; give the remainder to the maximum.
        let mut max_v = 0usize;
        let mut max_c = 0u32;
        for (s, &c) in count.iter().enumerate().take(max_symbol + 1) {
            if c > max_c {
                max_c = c;
                max_v = s;
            }
        }
        norm[max_v] += to_distribute as i32;
        return true;
    }

    if total == 0 {
        // Everything was small; spread the remainder over positive entries.
        let mut s = 0usize;
        while to_distribute > 0 {
            if norm[s] > 0 {
                norm[s] += 1;
                to_distribute -= 1;
            }
            s = (s + 1) % (max_symbol + 1);
        }
        return true;
    }

    let v_step_log = 62 - table_log as u32;
    let mid = (1u64 << (v_step_log - 1)) - 1;
    let r_step = (((1u64 << v_step_log) * to_distribute as u64) + mid) / total as u64;
    let mut tmp_total = mid;
    for s in 0..=max_symbol {
        if norm[s] == NOT_YET_ASSIGNED {
            let end = tmp_total + (count[s] as u64 * r_step);
            let s_start = (tmp_total >> v_step_log) as u32;
            let s_end = (end >> v_step_log) as u32;
            let weight = s_end - s_start;
            if weight < 1 {
                return false;
            }
            norm[s] = weight as i32;
            tmp_total = end;
        }
    }
    true
}

#[cfg(any(test, feature = "fuzz_exports"))]
fn build_table_from_counts(
    counts: &[usize],
    max_log: u8,
    legacy_avoid_0_numbit: bool,
    scratch: &mut FseBuildScratch,
) -> FSETable {
    let mut probs = [0; 256];
    let probs = &mut probs[..counts.len()];
    let mut min_count = 0;
    for (idx, count) in counts.iter().copied().enumerate() {
        probs[idx] = count as i32;
        if count > 0 && (count < min_count || min_count == 0) {
            min_count = count;
        }
    }

    // shift all probabilities down so that the lowest are 1
    min_count -= 1;
    let mut max_prob = 0i32;
    for prob in probs.iter_mut() {
        if *prob > 0 {
            *prob -= min_count as i32;
        }
        max_prob = max_prob.max(*prob);
    }

    if max_prob > 0 && max_prob as usize > probs.len() {
        let divisor = max_prob / (probs.len() as i32);
        for prob in probs.iter_mut() {
            if *prob > 0 {
                *prob = (*prob / divisor).max(1);
            }
        }
    }

    // normalize probabilities to a 2^x
    let sum = probs.iter().sum::<i32>();
    assert!(sum > 0);
    let sum = sum as usize;
    let acc_log = (sum.ilog2() as u8 + 1).max(5);
    // The transition packing (and the format itself) caps accuracy at 2^12
    // states; wider inputs clamp here instead of truncating baselines.
    let acc_log = u8::min(acc_log, 12).min(max_log);

    if sum < 1 << acc_log {
        // just raise the maximum probability as much as possible
        // TODO is this optimal?
        let diff = (1 << acc_log) - sum;
        let max = probs.iter_mut().max().unwrap();
        *max += diff as i32;
    } else {
        // decrease the smallest ones to 1 first
        let mut diff = sum - (1 << acc_log);
        while diff > 0 {
            let min = probs.iter_mut().filter(|prob| **prob > 1).min().unwrap();
            let decrease = usize::min(*min as usize - 1, diff);
            diff -= decrease;
            *min -= decrease as i32;
        }
    }
    // A distribution with a single distinct symbol has no second maximum to
    // move weight to; it keeps the full table weight and encodes with zero
    // bits per symbol.
    let has_second = {
        let max = *probs.iter().max().unwrap();
        probs.iter().any(|x| *x != max)
    };
    let max = probs.iter_mut().max().unwrap();
    if legacy_avoid_0_numbit && has_second && *max > 1 << (acc_log - 1) {
        let redistribute = *max - (1 << (acc_log - 1));
        *max -= redistribute;
        let max = *max;

        // find first occurence of the second_max to avoid lifting the last zero
        let second_max = *probs.iter_mut().filter(|x| **x != max).max().unwrap();
        let second_max = probs.iter_mut().find(|x| **x == second_max).unwrap();
        *second_max += redistribute;
        assert!(*second_max <= max);
    }

    build_table_from_probabilities_into(probs, acc_log, scratch)
}

pub(crate) fn build_table_from_probabilities(probs: &[i32], acc_log: u8) -> FSETable {
    let table_size = 1usize << acc_log;
    let mut owner = alloc::vec![0u8; table_size];
    let mut spread = alloc::vec![0u8; table_size + 8];
    let mut tab = alloc::vec![0u64; tab_len(table_size)];
    build_table_body::<false>(probs, acc_log, &mut owner, &mut spread, &mut tab)
        .precompute_bit_cost()
}

/// u64 length of a tab buffer covering the [`FseHead`] regions plus the
/// state table for `table_size` states.
fn tab_len(table_size: usize) -> usize {
    HEAD_U64_LEN + table_size.div_ceil(2)
}

/// The pooled [`build_table_from_probabilities`]: recycles the table buffer
/// through `scratch` instead of allocating (and zeroing) per table.
pub(crate) fn build_table_from_probabilities_into(
    probs: &[i32],
    acc_log: u8,
    scratch: &mut FseBuildScratch,
) -> FSETable {
    build_table_from_probabilities_into_with::<false>(probs, acc_log, scratch)
}

/// [`build_table_from_probabilities_into`] for normalized distributions
/// without the -1 low-probability weight (every weight-table build and every
/// sequence table normalized with `use_low_prob == false`).
pub(crate) fn build_table_from_probabilities_into_no_low(
    probs: &[i32],
    acc_log: u8,
    scratch: &mut FseBuildScratch,
) -> FSETable {
    build_table_from_probabilities_into_with::<true>(probs, acc_log, scratch)
}

fn build_table_from_probabilities_into_with<const NO_LOW_PROB: bool>(
    probs: &[i32],
    acc_log: u8,
    scratch: &mut FseBuildScratch,
) -> FSETable {
    let table_size = 1usize << acc_log;
    let mut tab = scratch.take_tab(tab_len(table_size));
    // High-water growth only: the build overwrites every slot it reads.
    if scratch.owner.len() < table_size {
        scratch.owner.resize(table_size, 0);
    }
    if scratch.spread.len() < table_size + 8 {
        scratch.spread.resize(table_size + 8, 0);
    }
    build_table_body::<NO_LOW_PROB>(
        probs,
        acc_log,
        &mut scratch.owner,
        &mut scratch.spread,
        &mut tab,
    )
}

fn build_table_body<const NO_LOW_PROB: bool>(
    probs: &[i32],
    acc_log: u8,
    owner: &mut [u8],
    spread: &mut [u8],
    tab: &mut Vec<u64>,
) -> FSETable {
    debug_assert!(
        (0..=12).contains(&acc_log),
        "acc_log {acc_log} exceeds the supported range"
    );
    debug_assert!(owner.len() >= 1usize << acc_log);
    debug_assert!(spread.len() >= (1usize << acc_log) + 8);
    debug_assert!(probs.len() <= 256);
    let table_size = 1usize << acc_log;
    let owner = &mut owner[..table_size];
    let spread = &mut spread[..table_size + 8];
    // The head regions of the tab buffer, cast as one `#[repr(C)]` struct:
    // probs and start are written in place (no staging arrays to move out),
    // and `start` doubles as the state-table walk's cursor below, then
    // transforms into the biased encode start state. The state table is
    // derived from the same base pointer; it starts at the head's
    // const-asserted size, so the two stay disjoint.
    // SAFETY: the buffer's u64 length covers head plus state table (see
    // [`tab_len`]) and its bytes are initialized (fresh buffers are zeroed,
    // pooled ones keep their written prefix, see
    // [`FseBuildScratch::take_tab`]); the head and the state table occupy
    // disjoint, properly aligned regions.
    let (head, st) = unsafe {
        let base = tab.as_mut_ptr();
        let head = &mut *base.cast::<FseHead>();
        let st = core::slice::from_raw_parts_mut(base.cast::<u16>().add(HEAD_U16_OFF), table_size);
        (head, st)
    };
    let FseHead {
        tt,
        probs: probs_full,
        start,
    } = head;
    probs_full[..probs.len()].copy_from_slice(probs);
    // The tail past the live prefix is dead by construction: every reader
    // (`write_table`'s serialization, `symbol_bit_cost`'s coverage check)
    // scans only up to `nsym`.

    // Row starts + low-prob placement in one pass (libzstd's symbol start
    // positions). -1 weights take state indices from the top downward.
    // Without low-probability weights the row starts and the contiguous
    // spread runs share one pass: both are the running probability sum.
    let mut total = 0u32;
    let mut high_threshold = table_size as i32 - 1;
    let mut inv_step = 0usize;
    let mut fast_spread = false;
    if NO_LOW_PROB {
        debug_assert!(probs.iter().all(|&p| p >= 0));
        if table_size > 1 {
            fast_spread = true;
            let step = (table_size >> 1) + (table_size >> 3) + 3;
            let base = spread.as_mut_ptr();
            let mut sv = 0u64;
            let mut pos = 0usize;
            for (s, &prob) in probs.iter().enumerate() {
                let len = prob as usize;
                // SAFETY: `probs.len() <= 256` is enforced by the head copy
                // above; the runs tile [0, table_size) and each run's u64
                // writes cover ceil(n / 8) * 8 bytes, so the farthest write
                // stays under table_size + 8 (the slice's length). A zero
                // run's store lands where the next live run overwrites it.
                unsafe {
                    *start.get_unchecked_mut(s) = pos as u16;
                    base.add(pos).cast::<u64>().write_unaligned(sv);
                    let mut i = 8;
                    while i < len {
                        base.add(pos + i).cast::<u64>().write_unaligned(sv);
                        i += 8;
                    }
                }
                pos += len;
                sv = sv.wrapping_add(0x0101_0101_0101_0101);
            }
            total = pos as u32;
            if step & 1 == 1 {
                // Newton iteration for the inverse of an odd step modulo a
                // power of two covers the builder's 12-bit maximum table log.
                let mut inv = step;
                for _ in 0..4 {
                    inv = inv.wrapping_mul(2usize.wrapping_sub(step.wrapping_mul(inv)));
                }
                inv_step = inv;
            } else {
                let mask = table_size - 1;
                let mut position = 0usize;
                let mut k = 0usize;
                while k < table_size {
                    owner[position] = spread[k];
                    owner[(position + step) & mask] = spread[k + 1];
                    position = (position + 2 * step) & mask;
                    k += 2;
                }
                debug_assert_eq!(position, 0, "the spread walk must return to 0");
            }
        } else {
            for (s, &prob) in probs.iter().enumerate() {
                // SAFETY: `probs.len() <= 256` is enforced by the head copy
                // above and debug-asserted on entry.
                unsafe { *start.get_unchecked_mut(s) = total as u16 };
                total += prob as u32;
            }
        }
    } else {
        for (s, &prob) in probs.iter().enumerate() {
            if prob != 0 {
                start[s] = total as u16;
            }
            if prob == -1 {
                owner[high_threshold as usize] = s as u8;
                high_threshold -= 1;
                total += 1;
            } else {
                total += prob as u32;
            }
        }
        fast_spread = high_threshold == table_size as i32 - 1 && table_size > 1;
        if fast_spread {
            let step = (table_size >> 1) + (table_size >> 3) + 3;
            let base = spread.as_mut_ptr();
            let mut sv = 0u64;
            let mut pos = 0usize;
            for &prob in probs {
                if prob > 0 {
                    // SAFETY: the runs tile [0, table_size) and each run's u64
                    // writes cover ceil(n / 8) * 8 bytes, so the farthest write
                    // stays under table_size + 8 (the slice's length).
                    unsafe {
                        base.add(pos).cast::<u64>().write_unaligned(sv);
                        let mut i = 8;
                        while i < prob as usize {
                            base.add(pos + i).cast::<u64>().write_unaligned(sv);
                            i += 8;
                        }
                    }
                    pos += prob as usize;
                }
                sv = sv.wrapping_add(0x0101_0101_0101_0101);
            }
            if step & 1 == 1 {
                // Newton iteration for the inverse of an odd step modulo a
                // power of two covers the builder's 12-bit maximum table log.
                let mut inv = step;
                for _ in 0..4 {
                    inv = inv.wrapping_mul(2usize.wrapping_sub(step.wrapping_mul(inv)));
                }
                inv_step = inv;
            } else {
                let mask = table_size - 1;
                let mut position = 0usize;
                let mut k = 0usize;
                while k < table_size {
                    owner[position] = spread[k];
                    owner[(position + step) & mask] = spread[k + 1];
                    position = (position + 2 * step) & mask;
                    k += 2;
                }
                debug_assert_eq!(position, 0, "the spread walk must return to 0");
            }
        }
    }
    debug_assert_eq!(total, table_size as u32);
    if !fast_spread {
        // Classic per-occurrence walk: positive symbols spread through the
        // remaining space, skipping the low-probability area at the top.
        let mut idx = 0usize;
        for (symbol, prob) in probs.iter().copied().enumerate() {
            if prob <= 0 {
                continue;
            }
            for _ in 0..prob {
                owner[idx] = symbol as u8;
                idx = next_position(idx, table_size);
                if !NO_LOW_PROB {
                    while idx > high_threshold as usize {
                        idx = next_position(idx, table_size);
                    }
                }
            }
        }
    }

    // State table: positions ascending, symbol-major rows — `next` for the
    // k-th state of a symbol is its k-th smallest spread position. The walk
    // consumes `start` as its per-symbol cursor (libzstd mutates `cumul`
    // in place the same way).
    if inv_step != 0 {
        // The scatter owner[(j * step) & mask] = spread[j] is read back in
        // position order: owner[u] = spread[(u * inv_step) & mask].
        let mask = table_size - 1;
        let mut j = 0usize;
        let mut state = table_size as u16;
        for _ in 0..table_size {
            // SAFETY: `j` is masked with `mask == table_size - 1` and the
            // spread buffer is table_size + 8 bytes.
            let symbol = unsafe { *spread.get_unchecked(j) } as usize;
            // SAFETY: every symbol has probability < table_size and the
            // per-symbol cursors in `start` advance exactly through each
            // symbol's row inside `st` (rows tile 0..table_size).
            unsafe {
                let cursor = start.get_unchecked_mut(symbol);
                let slot = *cursor as usize;
                *st.get_unchecked_mut(slot) = state;
                *cursor = (slot + 1) as u16;
            }
            j = (j + inv_step) & mask;
            state = state.wrapping_add(1);
        }
    } else {
        let mut state = table_size as u16;
        for &symbol in owner.iter() {
            let s = symbol as usize;
            // SAFETY: same row-cursor invariant as the permuted path.
            unsafe {
                let cursor = start.get_unchecked_mut(s);
                let slot = *cursor as usize;
                *st.get_unchecked_mut(slot) = state;
                *cursor = (slot + 1) as u16;
            }
            state = state.wrapping_add(1);
        }
    }

    // Transform entries and start states (port of libzstd's "Build Symbol
    // Transformation Table"): deltaNbBits makes
    // `(state + deltaNbBits) >> 16` the emitted bit count, deltaFindState
    // lands the state-table index inside the symbol's row. The running
    // total re-derives each row's start (the walk above advanced `start`
    // past it) and transforms it into the biased encode start state — the
    // symbol's lowest spread position, the first entry of its state-table
    // row. The equivalence with the previous materialized run walk (double
    // states first in index order, baselines multiples of their run width)
    // is pinned by `soa_matches_reference`.
    let mut total = 0u32;
    if NO_LOW_PROB {
        for (s, &prob) in probs.iter().enumerate() {
            let (dnb, dfs) = match prob {
                // Dead-symbol fill (libzstd's), never encoded.
                0 => (
                    ((u32::from(acc_log) + 1) << 16).wrapping_sub(table_size as u32),
                    0,
                ),
                // Single-state symbols (weight 1): always acc_log bits.
                1 => (
                    (u32::from(acc_log) << 16).wrapping_sub(table_size as u32),
                    total.wrapping_sub(1),
                ),
                p => {
                    let p = p as u32;
                    let nb = u32::from(acc_log) - ((p - 1).ilog2() + 1);
                    (
                        ((nb + 1) << 16).wrapping_sub(p << (nb + 1)),
                        total.wrapping_sub(p),
                    )
                },
            };
            // SAFETY: `s < probs.len() <= 256` (head copy bounds) and
            // `total < table_size` while `prob != 0` (probabilities sum to
            // table_size).
            unsafe {
                *tt.get_unchecked_mut(s) = u64::from(dnb) | u64::from(dfs) << 32;
                if prob != 0 {
                    *start.get_unchecked_mut(s) = *st.get_unchecked(total as usize);
                }
            }
            total += prob as u32;
        }
    } else {
        for (s, &prob) in probs.iter().enumerate() {
            let (dnb, dfs) = match prob {
                // Dead-symbol fill (libzstd's), never encoded.
                0 => (
                    ((u32::from(acc_log) + 1) << 16).wrapping_sub(table_size as u32),
                    0,
                ),
                // Single-state symbols (-1 or weight 1): always acc_log bits.
                1 | -1 => (
                    (u32::from(acc_log) << 16).wrapping_sub(table_size as u32),
                    total.wrapping_sub(1),
                ),
                p => {
                    let p = p as u32;
                    let nb = u32::from(acc_log) - ((p - 1).ilog2() + 1);
                    (
                        ((nb + 1) << 16).wrapping_sub(p << (nb + 1)),
                        total.wrapping_sub(p),
                    )
                },
            };
            // SAFETY: `s < probs.len() <= 256` (head copy bounds) and
            // `total < table_size` while `prob != 0` (probabilities sum to
            // table_size).
            unsafe {
                *tt.get_unchecked_mut(s) = u64::from(dnb) | u64::from(dfs) << 32;
                if prob != 0 {
                    *start.get_unchecked_mut(s) = *st.get_unchecked(total as usize);
                }
            }
            total += if prob == -1 {
                1
            } else {
                prob as u32
            };
        }
    }

    FSETable {
        table_size,
        nsym: probs.len() as u16,
        tab: core::mem::take(tab),
        bit_cost: None,
    }
}

/// Calculate the position of the next entry of the table given the current
/// position and size of the table.
fn next_position(mut p: usize, table_size: usize) -> usize {
    p += (table_size >> 1) + (table_size >> 3) + 3;
    p &= table_size - 1;
    p
}

pub(crate) fn default_ml_table() -> FSETable {
    build_table_from_probabilities(&ML_DEFAULT_DISTRIBUTION, ML_DEFAULT_ACC_LOG)
}

pub(crate) fn default_ll_table() -> FSETable {
    build_table_from_probabilities(&LL_DEFAULT_DISTRIBUTION, LL_DEFAULT_ACC_LOG)
}

pub(crate) fn default_of_table() -> FSETable {
    build_table_from_probabilities(&OF_DEFAULT_DISTRIBUTION, OF_DEFAULT_ACC_LOG)
}

#[cfg(test)]
mod predefined_tests {
    use super::*;

    /// The predefined-mode coverage bound rides the tables themselves
    /// (`max_symbol`, see `select_from_counts`); pin the values the const
    /// asserts on the default distributions imply. OF stops at 28
    /// (libzstd's DefaultMaxOff) while its wire code space reaches 31.
    #[test]
    fn default_table_coverage() {
        assert_eq!(default_ll_table().max_symbol(), 35);
        assert_eq!(default_ml_table().max_symbol(), 52);
        assert_eq!(default_of_table().max_symbol(), 28);
        assert_eq!(default_ll_table().acc_log(), 6);
        assert_eq!(default_ml_table().acc_log(), 6);
        assert_eq!(default_of_table().acc_log(), 5);
    }

    #[test]
    fn repeat_cost_sentinel_covers_and_rejects() {
        let table = default_of_table();
        let mut counts = [0u32; SEQ_CODE_SPACE];
        counts[28] = 5;
        let expected = 5.0 * table.symbol_bit_cost(28).unwrap();
        assert_eq!(table.repeat_cost_bits(&counts, 28), Some(expected));
        // A live symbol past the coverage bound rejects the table; zero
        // counts at uncovered symbols do not.
        counts[29] = 1;
        assert_eq!(table.repeat_cost_bits(&counts, 29), None);
        let mut counts = [0u32; SEQ_CODE_SPACE];
        counts[0] = 3;
        assert_eq!(
            table.repeat_cost_bits(&counts, 28),
            Some(3.0 * table.symbol_bit_cost(0).unwrap())
        );
    }
}

#[cfg(test)]
mod soa_tests {
    use alloc::vec;

    use super::*;

    /// Flattened reference table: `(symbol, num_bits, baseline, index)` rows
    /// in per-symbol baseline order, per-symbol start indices, table size.
    type RefTable = (Vec<(u8, u8, usize, usize)>, Vec<usize>, usize);

    /// Reference: the pre-SoA construction with per-symbol state lists.
    fn build_reference(probs: &[i32], acc_log: u8) -> RefTable {
        #[derive(Clone)]
        struct RState {
            num_bits: u8,
            baseline: usize,
            last_index: usize,
            index: usize,
        }
        let table_size = 1usize << acc_log;
        let mut sym_states: Vec<Vec<RState>> = vec![Vec::new(); 256];
        let mut negative_idx = (table_size - 1) as i32;
        for (symbol, prob) in probs.iter().copied().enumerate() {
            if prob == -1 {
                sym_states[symbol].push(RState {
                    num_bits: acc_log,
                    baseline: 0,
                    last_index: table_size - 1,
                    index: negative_idx as usize,
                });
                negative_idx -= 1;
            }
        }
        let mut idx = 0usize;
        for (symbol, prob) in probs.iter().copied().enumerate() {
            if prob <= 0 {
                continue;
            }
            for _ in 0..prob {
                sym_states[symbol].push(RState {
                    num_bits: 0,
                    baseline: 0,
                    last_index: 0,
                    index: idx,
                });
                idx = next_position(idx, table_size);
                while idx > negative_idx as usize {
                    idx = next_position(idx, table_size);
                }
            }
        }
        for (symbol, prob) in probs.iter().copied().enumerate() {
            if prob <= 0 {
                continue;
            }
            let prob = prob as u32;
            let st = &mut sym_states[symbol];
            st.sort_by_key(|l| l.index);
            let prob_log = if prob.is_power_of_two() {
                prob.ilog2()
            } else {
                prob.ilog2() + 1
            };
            let rounded_up = 1u32 << prob_log;
            let double_states = rounded_up - prob;
            let single_states = prob - double_states;
            let num_bits = acc_log - prob_log as u8;
            let mut baseline = (single_states as usize * (1 << num_bits)) % table_size;
            for (k, state) in st.iter_mut().enumerate() {
                if (k as u32) < double_states {
                    let nb = num_bits + 1;
                    state.baseline = baseline;
                    state.num_bits = nb;
                    state.last_index = baseline + ((1 << nb) - 1);
                    baseline += 1 << nb;
                    baseline %= table_size;
                } else {
                    state.baseline = baseline;
                    state.num_bits = num_bits;
                    state.last_index = baseline + ((1 << num_bits) - 1);
                    baseline += 1 << num_bits;
                }
            }
            st.sort_by_key(|l| l.baseline);
        }
        // flatten: (symbol, nb, baseline, index) in baseline order per symbol
        let mut flat = Vec::new();
        let mut starts = vec![0usize; 256];
        for (symbol, st) in sym_states.iter().enumerate() {
            if st.is_empty() {
                continue;
            }
            // Lowest-index state of the symbol: the encode start (libzstd's
            // FSE_initCState2), whose decode entry always consumes >= 1 bit.
            starts[symbol] = st.iter().map(|s| s.index).min().unwrap();
            for s in st {
                flat.push((symbol as u8, s.num_bits, s.baseline, s.index));
            }
        }
        (flat, starts, table_size)
    }

    #[test]
    fn soa_matches_reference() {
        let mut seed = 0x12345678u64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for case in 0..600 {
            let acc_log = 5 + (rand() % 4) as u8;
            let table_size = 1usize << acc_log;
            let nsym = 1 + (rand() % 20) as usize;
            let mut probs = vec![0i32; nsym];
            // Every third case bans -1 weights, exercising the contiguous
            // run-buffer spread fast path against the reference's classic
            // per-occurrence walk.
            let allow_negative = case % 3 != 0;
            // -1 weights occupy one table slot each, so positives must sum to
            // table_size minus the number of -1 entries.
            let mut remaining = table_size as i32;
            for p in &mut probs {
                if remaining <= 1 {
                    if remaining == 1 {
                        *p = 1;
                        remaining -= 1;
                    }
                    continue;
                }
                let r = rand();
                if allow_negative && r % 7 == 0 {
                    *p = -1;
                    remaining -= 1;
                } else {
                    let max = remaining - 1;
                    let v = 1 + (r % max as u64) as i32;
                    *p = v;
                    remaining -= v;
                }
            }
            if remaining > 0 {
                probs[0] += remaining;
            }
            let sum: i32 = probs
                .iter()
                .map(|p| {
                    if *p == -1 {
                        1
                    } else {
                        *p
                    }
                })
                .sum();
            if sum != table_size as i32 {
                continue;
            }
            let table = build_table_from_probabilities(&probs, acc_log);
            let (ref_flat, ref_starts, ref_ts) = build_reference(&probs, acc_log);
            assert_eq!(table.table_size, ref_ts, "case {case} ts");
            for (s, &start) in ref_starts.iter().enumerate().take(nsym) {
                let expect = if probs[s] != 0 {
                    (ref_ts + start) as u16
                } else {
                    0
                };
                assert_eq!(
                    table.head().start[s],
                    expect,
                    "case {case} start {s} probs {probs:?} acc {acc_log}"
                );
            }
            // The arithmetic step must reproduce the reference run walk
            // bit-for-bit: every state of every live symbol steps to the
            // reference's next index, emits the run offset, and spends the
            // run's bit count. The reference runs tile [0, table_size), so
            // the loop covers each (symbol, state) pair exactly once.
            for (symbol, nb, baseline, index) in &ref_flat {
                for i in *baseline..*baseline + (1usize << *nb) {
                    let (step_nb, emit, next) = table.step(*symbol, (ref_ts + i) as u32);
                    assert_eq!(
                        step_nb as usize, *nb as usize,
                        "case {case} sym {symbol} state {i} nb probs {probs:?}"
                    );
                    assert_eq!(
                        emit as usize,
                        i - *baseline,
                        "case {case} sym {symbol} state {i} emit"
                    );
                    assert_eq!(
                        next as usize,
                        ref_ts + *index,
                        "case {case} sym {symbol} state {i} next"
                    );
                }
            }
        }
    }
    /// The specialized no-low-probability build must reproduce the generic
    /// build's live probabilities, start states and encode steps over a
    /// recycled scratch whose buffers carry a previous table's contents.
    #[test]
    fn no_low_build_matches_generic() {
        use alloc::vec;

        let mut seed = 0x243f_6a88_85a3_08d3u64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut scratch = FseBuildScratch::default();
        let dirty = vec![0i32, -1, 5, 0, 3, 20, 4, 0, 0, 0];
        let dirty_sum: i32 = dirty
            .iter()
            .map(|&p| {
                if p == -1 {
                    1
                } else {
                    p
                }
            })
            .sum();
        let mut dirty = dirty;
        dirty[0] += (1 << 9) - dirty_sum;
        build_table_from_probabilities_into(&dirty, 9, &mut scratch).recycle(&mut scratch);
        for case in 0..400 {
            // Every production table log is at least 4; the tiny even-step
            // logs below that predate the inverse-permutation spread path.
            let acc_log = 4 + (rand() % 6) as u8;
            let table_size = 1usize << acc_log;
            let nsym = 1 + (rand() % 20) as usize;
            let mut probs = vec![0i32; nsym];
            let mut remaining = table_size as i32;
            for p in &mut probs {
                if remaining <= 1 {
                    if remaining == 1 {
                        *p = 1;
                        remaining -= 1;
                    }
                    continue;
                }
                let max = remaining - 1;
                let v = 1 + (rand() % max as u64) as i32;
                *p = v;
                remaining -= v;
            }
            if remaining > 0 {
                probs[0] += remaining;
            }
            let generic = build_table_from_probabilities(&probs, acc_log);
            let no_low = build_table_from_probabilities_into_no_low(&probs, acc_log, &mut scratch);
            assert_eq!(generic.table_size, no_low.table_size);
            assert_eq!(generic.nsym, no_low.nsym);
            assert_eq!(
                &generic.probs_slice()[..nsym],
                &no_low.probs_slice()[..nsym]
            );
            for (s, &prob) in probs.iter().enumerate() {
                if prob == 0 {
                    continue;
                }
                assert_eq!(
                    generic.start_index(s as u8),
                    no_low.start_index(s as u8),
                    "case {case} start {s}"
                );
                for state in 0..table_size {
                    let biased = (table_size + state) as u32;
                    assert_eq!(
                        generic.step(s as u8, biased),
                        no_low.step(s as u8, biased),
                        "case {case} symbol {s} state {state} probs {probs:?}"
                    );
                }
            }
            no_low.recycle(&mut scratch);
        }
    }

    #[test]
    fn encode_interleaved_matches_scalar_writer() {
        use crate::bit_io::BitWriter;

        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for case in 0..200 {
            let acc_log = 5 + (rand() % 4) as u8;
            let table_size = 1usize << acc_log;
            let nsym = 2 + (rand() % 20) as usize;
            let mut probs = vec![0i32; nsym];
            let mut remaining = table_size as i32;
            for (s, prob) in probs.iter_mut().enumerate().take(nsym) {
                let left = (nsym - s - 1) as i32;
                *prob = if s + 1 == nsym {
                    remaining
                } else {
                    let max = remaining - left;
                    let v = 1 + (rand() % max.max(1) as u64) as i32;
                    remaining -= v;
                    v
                };
            }
            let table = build_table_from_probabilities(&probs, acc_log);
            let len = 4 + (rand() % 220) as usize;
            let mut data = vec![0u8; len];
            for b in &mut data {
                *b = (rand() % nsym as u64) as u8;
            }

            let mut got = Vec::new();
            {
                let mut bw = BitWriter::from(&mut got);
                let mut enc = FSEEncoder::new(table.clone(), &mut bw);
                enc.encode_interleaved(&data);
                let mut scratch = FseBuildScratch::default();
                enc.finish(&mut scratch);
                bw.flush();
            }

            let mut expect = Vec::new();
            {
                let mut bw = BitWriter::from(&mut expect);
                table.write_table(&mut bw);
                let acc_log = table.acc_log() as u32;
                let mask = (1u32 << acc_log) - 1;
                let mut state_1 = table.start_index(data[len - 1]);
                let mut state_2 = table.start_index(data[len - 2]);
                let mut idx = len - 4;
                loop {
                    let (nb, emit, next) = table.step(data[idx + 1], state_1);
                    bw.write_bits(emit as u64, nb as usize);
                    state_1 = next;
                    let (nb, emit, next) = table.step(data[idx], state_2);
                    bw.write_bits(emit as u64, nb as usize);
                    state_2 = next;
                    if idx < 2 {
                        break;
                    }
                    idx -= 2;
                }
                if idx == 1 {
                    let (nb, emit, next) = table.step(data[0], state_1);
                    bw.write_bits(emit as u64, nb as usize);
                    state_1 = next;
                    bw.write_bits((state_2 & mask) as u64, acc_log as usize);
                    bw.write_bits((state_1 & mask) as u64, acc_log as usize);
                } else {
                    bw.write_bits((state_1 & mask) as u64, acc_log as usize);
                    bw.write_bits((state_2 & mask) as u64, acc_log as usize);
                }
                let bits_to_fill = bw.misaligned();
                if bits_to_fill == 0 {
                    bw.write_bits(1u32, 8);
                } else {
                    bw.write_bits(1u32, bits_to_fill);
                }
                bw.flush();
            }
            assert_eq!(got, expect, "case {case} len {len} probs {probs:?}");
        }
    }

    /// The weight-stream entry point must emit the same table description and
    /// body as the generic interleaved writer across both weight-table logs,
    /// live and dead symbols, the -1 wire form and both paired-loop parities.
    #[test]
    fn encode_interleaved_weights_matches_generic() {
        use crate::bit_io::BitWriter;

        let mut seed = 0x51ed_270b_3c6e_f372u64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut scratch = FseBuildScratch::default();
        let mut cases: Vec<(u8, Vec<i32>, Vec<u8>)> = Vec::new();
        // Max-symbol edge: live weight values at symbols 0, 17 and 255.
        let mut edge = vec![0i32; 256];
        edge[0] = 1;
        edge[17] = 2;
        edge[255] = (1 << 5) - 3;
        for len in [4usize, 5, 6, 7, 8, 9, 16, 33, 64, 257] {
            let data: Vec<u8> = (0..len).map(|i| [0u8, 17, 255][(i + len) % 3]).collect();
            cases.push((5, edge.clone(), data));
        }
        for case in 0..120 {
            // 5 is the weight-table log for five or more weights; 6 is the
            // four-weight table log and the runtime-log fallback arm.
            let acc_log = if case % 3 == 2 {
                6
            } else {
                5
            };
            let table_size = 1i32 << acc_log;
            let nsym = 2 + (rand() % 30) as usize;
            let mut probs = vec![0i32; nsym];
            let mut remaining = table_size;
            for (s, p) in probs.iter_mut().enumerate() {
                if s <= 1 {
                    // Keep two live symbols so every case has a full table.
                    if remaining <= 1 {
                        if remaining == 1 {
                            *p = 1;
                            remaining = 0;
                        }
                    } else {
                        let v = 1 + (rand() % (remaining - 1) as u64) as i32;
                        *p = v;
                        remaining -= v;
                    }
                } else if remaining <= 1 {
                    if remaining == 1 {
                        *p = 1;
                        remaining = 0;
                    }
                } else {
                    let r = rand();
                    if r % 6 == 0 {
                        // Dead symbol inside the alphabet prefix.
                    } else if r % 7 == 0 {
                        *p = -1;
                        remaining -= 1;
                    } else {
                        let v = 1 + (rand() % (remaining - 1) as u64) as i32;
                        *p = v;
                        remaining -= v;
                    }
                }
            }
            probs[0] += remaining;
            let live: Vec<u8> = probs
                .iter()
                .enumerate()
                .filter(|(_, p)| **p != 0)
                .map(|(s, _)| s as u8)
                .collect();
            let len = 4 + (rand() % 260) as usize;
            let data: Vec<u8> = (0..len)
                .map(|_| live[(rand() % live.len() as u64) as usize])
                .collect();
            cases.push((acc_log, probs, data));
        }
        for (case, (acc_log, probs, data)) in cases.iter().enumerate() {
            let table = build_table_from_probabilities(probs, *acc_log);
            let mut got = Vec::new();
            {
                let mut bw = BitWriter::from(&mut got);
                let mut enc = FSEEncoder::new(table.clone(), &mut bw);
                enc.encode_interleaved_weights(data);
                enc.finish(&mut scratch);
                bw.flush();
            }
            let mut expect = Vec::new();
            {
                let mut bw = BitWriter::from(&mut expect);
                let mut enc = FSEEncoder::new(table, &mut bw);
                enc.encode_interleaved(data);
                enc.finish(&mut scratch);
                bw.flush();
            }
            assert_eq!(
                got, expect,
                "case {case} acc_log {acc_log} probs {probs:?} data {data:?}"
            );
        }
    }

    /// Builder edge shapes outside the random sweep: the zero-log RLE table,
    /// a full 256-symbol alphabet with a live top symbol and the 12-bit
    /// maximum table log.
    #[test]
    fn no_low_build_matches_generic_edges() {
        let mut scratch = FseBuildScratch::default();
        let mut wide = vec![0i32; 256];
        wide[0] = 1;
        wide[128] = 17;
        wide[255] = (1 << 12) - 18;
        let cases: Vec<(u8, Vec<i32>)> = vec![
            (0, vec![1]),
            (0, vec![0, 1]),
            (0, vec![0, 0, 1]),
            (5, vec![0, 0, 32]),
            (12, wide),
            (12, vec![(1 << 12) - 1, 1]),
            (12, vec![1 << 12]),
        ];
        for (case, (acc_log, probs)) in cases.iter().enumerate() {
            let nsym = probs.len();
            let table_size = 1usize << acc_log;
            let generic = build_table_from_probabilities(probs, *acc_log);
            let no_low = build_table_from_probabilities_into_no_low(probs, *acc_log, &mut scratch);
            assert_eq!(generic.table_size, no_low.table_size);
            assert_eq!(generic.nsym, no_low.nsym);
            assert_eq!(
                &generic.probs_slice()[..nsym],
                &no_low.probs_slice()[..nsym]
            );
            for (s, &prob) in probs.iter().enumerate() {
                if prob == 0 {
                    continue;
                }
                assert_eq!(
                    generic.start_index(s as u8),
                    no_low.start_index(s as u8),
                    "case {case} start {s}"
                );
                for state in 0..table_size {
                    let biased = (table_size + state) as u32;
                    assert_eq!(
                        generic.step(s as u8, biased),
                        no_low.step(s as u8, biased),
                        "case {case} symbol {s} state {state} probs {probs:?}"
                    );
                }
            }
            no_low.recycle(&mut scratch);
        }
    }
}

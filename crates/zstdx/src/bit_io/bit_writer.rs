//! Use [BitWriter] to write an arbitrary amount of bits into a buffer.
use alloc::vec::Vec;

use crate::common::overrun;

/// An interface for writing an arbitrary number of bits into a buffer. Write new bits into the
/// buffer with `write_bits`, and obtain the output using `dump`.
#[derive(Debug)]
pub(crate) struct BitWriter<V: AsMut<Vec<u8>>> {
    /// The buffer that's filled with bits
    output: V,
    /// holds a partially filled byte which gets put in outpu when it's fill with a write_bits call
    partial: u64,
    bits_in_partial: usize,
}

impl BitWriter<Vec<u8>> {
    /// Initialize a new writer.
    pub fn new() -> Self {
        Self {
            output: Vec::new(),
            partial: 0,
            bits_in_partial: 0,
        }
    }
}

/// A batched bit-emitting loop's view of its [`BitWriter`]: the covering reserve and the
/// published end behind one entry.
///
/// `Vec::reserve` counts from the buffer's published length, and a batched loop's stores run
/// ahead of it, so a reserve sized from the buffer alone under-covers as soon as the loop has
/// written past its entry position. [`Self::reserve`] therefore takes the loop's own position
/// and computes the shortfall in one place, and [`Self::publish`] lands the end in the length and
/// the accumulator together. The view owns the writer's only mutable handle, so no writer method
/// can move the length while the loop runs.
pub(crate) struct HotWriter<'a, V: AsMut<Vec<u8>>> {
    writer: &'a mut BitWriter<V>,
}

impl<V: AsMut<Vec<u8>>> BitWriter<V> {
    /// Initialize a new writer.
    pub fn from(output: V) -> BitWriter<V> {
        BitWriter {
            output,
            partial: 0,
            bits_in_partial: 0,
        }
    }

    /// Enter a batched bit-emitting loop (see [`HotWriter`]).
    pub(crate) fn hot(&mut self) -> HotWriter<'_, V> {
        HotWriter { writer: self }
    }

    /// Get the current index. Can be used to reset to this index or to later change the bits at
    /// this index
    ///
    /// Derived from the buffer's length plus the bits pending in `partial`: the writer never
    /// exposes uninitialized capacity, so the length is the whole written-byte prefix and one
    /// copy of it is all the writers keep.
    pub fn index(&mut self) -> usize {
        self.output.as_mut().len() * 8 + self.bits_in_partial
    }

    /// Reset to an index. Currently only supports resetting to a byte aligned index
    pub fn reset_to(&mut self, index: usize) {
        assert!(index.is_multiple_of(8));
        self.partial = 0;
        self.bits_in_partial = 0;
        self.output.as_mut().resize(index / 8, 0);
    }

    /// Change the bits at the index. `bits` contains the ǹum_bits` new bits that should be written
    /// Instead of the current content. `bits` *MUST* only contain zeroes in the upper bits outside
    /// of the `0..num_bits` range.
    pub fn change_bits(&mut self, idx: usize, bits: impl Into<u64>, num_bits: usize) {
        self.change_bits_64(idx, bits.into(), num_bits);
    }

    /// Monomorphized version of `change_bits`
    pub fn change_bits_64(&mut self, mut idx: usize, mut bits: u64, mut num_bits: usize) {
        self.flush();
        assert!(idx + num_bits < self.index());
        assert!(self.index() - (idx + num_bits) > self.bits_in_partial);

        // We might be changing bits unaligned to byte borders.
        // This means the lower bits of the first byte we are touching must stay the same
        if !idx.is_multiple_of(8) {
            // How many (upper) bits will change in the first byte?
            let bits_in_first_byte = 8 - (idx % 8);
            // We don't support only changing a few bits in the middle of a byte
            assert!(bits_in_first_byte <= num_bits);
            // Zero out the upper bits that will be changed while keeping the lower bits intact
            self.output.as_mut()[idx / 8] &= 0xffu8 >> bits_in_first_byte;
            // Shift the bits up and put them in the now zeroed out bits
            let new_bits = (bits << (8 - bits_in_first_byte)) as u8;
            self.output.as_mut()[idx / 8] |= new_bits;
            // Update the state. Note that we are now definitely working byte aligned
            num_bits -= bits_in_first_byte;
            bits >>= bits_in_first_byte;
            idx += bits_in_first_byte;
        }

        assert!(idx.is_multiple_of(8));
        // We are now byte aligned, change idx to byte resolution
        let mut idx = idx / 8;

        // Update full bytes by just shifting and extracting bytes from the bits
        while num_bits >= 8 {
            self.output.as_mut()[idx] = bits as u8;
            num_bits -= 8;
            bits >>= 8;
            idx += 1;
        }

        // Deal with leftover bits that wont fill a full byte, keeping the upper bits of the
        // original byte intact
        if num_bits > 0 {
            self.output.as_mut()[idx] &= 0xffu8 << num_bits;
            self.output.as_mut()[idx] |= bits as u8;
        }
    }

    /// Simply append bytes to the buffer. Only works if the buffer was already byte aligned
    pub fn append_bytes(&mut self, data: &[u8]) {
        assert!(
            self.misaligned() == 0,
            "Don't append bytes when writer is misaligned"
        );
        self.flush();
        self.output.as_mut().extend_from_slice(data);
    }

    /// Flush temporary internal buffers to the output buffer. Only works if this is currently byte
    /// aligned
    pub fn flush(&mut self) {
        assert!(self.bits_in_partial.is_multiple_of(8));
        let full_bytes = self.bits_in_partial / 8;
        self.output
            .as_mut()
            .extend_from_slice(&self.partial.to_le_bytes()[..full_bytes]);
        self.partial >>= full_bytes * 8;
        self.bits_in_partial -= full_bytes * 8;
    }

    /// Write the lower `num_bits` from `bits` into the writer. `bits` *MUST* only contain zeroes in
    /// the upper bits outside of the `0..num_bits` range.
    pub fn write_bits(&mut self, bits: impl Into<u64>, num_bits: usize) {
        self.write_bits_64(bits.into(), num_bits);
    }

    /// This is the special case where we need to flush the partial buffer to the output.
    /// Marked as cold and in a separate function so the optimizer has more information.
    #[cold]
    fn write_bits_64_cold(&mut self, bits: u64, num_bits: usize) {
        assert!(self.bits_in_partial + num_bits >= 64);
        // Fill the partial buffer so it contains 64 bits
        let bits_free_in_partial = 64 - self.bits_in_partial;
        let part = bits << (64 - bits_free_in_partial);
        let merged = self.partial | part;
        // One unaligned u64 store beats a memcpy call for 8 bytes; the extra
        // bytes past a vector's length get overwritten by later stores.
        let output = self.output.as_mut();
        output.reserve(8);
        let len = output.len();
        // SAFETY: the reserve covers the store and the overshoot publish
        // (`common::overrun`); the low bytes are the semantic output once
        // the length advances.
        unsafe {
            overrun::store_u64(output, len, merged);
            overrun::publish_len(output, len + 8);
        }
        self.partial = 0;
        self.bits_in_partial = 0;

        let mut num_bits = num_bits - bits_free_in_partial;
        let mut bits = bits >> bits_free_in_partial;

        // While we are at it push full bytes into the output buffer instead of polluting the
        // partial buffer
        while num_bits / 8 > 0 {
            let byte = bits as u8;
            self.output.as_mut().push(byte);
            num_bits -= 8;
            bits >>= 8;
        }

        // The last few bits belong into the partial buffer
        assert!(num_bits < 8);
        if num_bits > 0 {
            let mask = (1 << num_bits) - 1;
            self.partial = bits & mask;
            self.bits_in_partial = num_bits;
        }
    }

    /// Monomorphized version of `change_bits`
    pub fn write_bits_64(&mut self, bits: u64, num_bits: usize) {
        if num_bits == 0 {
            return;
        }

        if bits > 0 {
            debug_assert!(bits.ilog2() <= num_bits as u32);
        }

        // fill partial byte first
        if num_bits + self.bits_in_partial < 64 {
            let part = bits << self.bits_in_partial;
            let merged = self.partial | part;
            self.partial = merged;
            self.bits_in_partial += num_bits;
        } else {
            // If the partial buffer can't hold the num_bits we need to make space
            self.write_bits_64_cold(bits, num_bits);
        }
    }

    /// Append the huffman codes for `data` in reverse symbol order (the
    /// format reads the stream back to front). Produces the same bits as one
    /// `write_bits` call per symbol. `packed` holds `(code << 4) | num_bits`
    /// per symbol and `aligned` the left-aligned form the dual-accumulator
    /// loop consumes (see [`write_packed_codes_dual`]). `uniform_nb` is the
    /// common code length when the table is flat (zero otherwise); four-bit
    /// uniform codes take a dedicated bulk path that packs two symbols per
    /// output byte. `max_nb` bounds the table's longest code and selects the
    /// dual loop's container round.
    pub fn write_packed_codes_rev(
        &mut self,
        packed: &[u16; 256],
        aligned: &[u64; 256],
        uniform_nb: u8,
        max_nb: u8,
        data: &[u8],
    ) {
        let mut data = data;
        if uniform_nb == 4 && data.len() >= 16 && self.bits_in_partial.is_multiple_of(4) {
            data = self.write_uniform4_bulk(packed, data);
        }
        // BMI2 compiles the loop's variable shifts to single-uop shrx, which
        // also frees the shift count from the cl register; the impl is
        // `inline(always)` so this wrapper carries its own feature-compiled
        // copy (a plain delegation compiles nothing — the wrapper degenerates
        // to a tail jump and the shrx never materializes); the detection
        // cache amortizes the dispatch over a literals stream. The container
        // round follows the table's longest code: a round holds
        // `(64 - 7) / max_nb` symbols so a longer code buys fewer flushes.
        macro_rules! dispatch {
            ($round:literal) => {{
                #[cfg(all(target_arch = "x86_64", feature = "std"))]
                if std::is_x86_feature_detected!("bmi2") {
                    // SAFETY: bmi2 was just detected at runtime.
                    return unsafe { self.write_packed_codes_dual_bmi2::<$round>(aligned, data) };
                }
                return self.write_packed_codes_dual_impl::<$round>(aligned, data);
            }};
        }
        match max_nb {
            0..=5 => dispatch!(11),
            6 => dispatch!(9),
            7 => dispatch!(8),
            8 => dispatch!(7),
            9 => dispatch!(6),
            10..=11 => dispatch!(5),
            _ => unreachable!("Huffman code length above MAX_CODE_LENGTH"),
        }
    }

    /// Left-aligned dual-accumulator variable-length code writer (libzstd
    /// `HUF_CStream`'s design). `aligned[sym]` holds the code in the top
    /// `nb` bits of a u64 with `nb` in the low nibble, so a single load
    /// feeds the container shift, the OR and the bit counter — libzstd's
    /// whole-element discipline: the shift count IS the element (x86 masks
    /// it to six bits = nb, since element bits 4..7 are zero), the OR
    /// payload is the raw element, and the bit counter accumulates the
    /// WHOLE element (its low byte is exactly nb, and carries propagate
    /// only upward, so the counter's low byte — and a fortiori its low six
    /// bits — stay exact through garbage-high adds). One `add` per symbol,
    /// no nb extraction. The pending bits grow downward from the top of the
    /// container; a flush shifts the pending window into the low bytes,
    /// stores eight bytes and leaves the container untouched. The OR of the
    /// raw element dirties the four low bits, which a following `>>=`
    /// discards before it can reach the pending window — so only each
    /// round's last add needs a cleaned operand. Two containers alternate,
    /// giving two independent shift/OR chains instead of one serial
    /// dependency per symbol.
    ///
    /// Safety of the round structure: `ROUND` is selected so
    /// `ROUND * max_nb <= 56` for the table's longest code, so a container
    /// ends with at most `7 + ROUND * max_nb <= 63` pending bits. Each round
    /// ends with a cleaned add and `7 + (ROUND - 1) * max_nb <= 60`, so any
    /// dirty low nibble from an earlier add stays below the pending window.
    /// The merged container holds at most `7 + ROUND * max_nb` bits and both
    /// operands are clean below their pending windows (their last add was
    /// cleaned and `>>=` drops older dirt). The counter's exact low bits are
    /// only ever used as (b & 0xff) for the byte advance, (b & 0x3f) for the
    /// container shift (the round bound keeps the true value <= 63 < 64) and
    /// (b & 7) for the carried remainder.
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    #[target_feature(enable = "bmi2")]
    unsafe fn write_packed_codes_dual_bmi2<const ROUND: usize>(
        &mut self,
        aligned: &[u64; 256],
        data: &[u8],
    ) {
        self.write_packed_codes_dual_impl::<ROUND>(aligned, data);
    }

    #[inline(always)]
    fn write_packed_codes_dual_impl<const ROUND: usize>(
        &mut self,
        aligned: &[u64; 256],
        data: &[u8],
    ) {
        const MAX_NB: u32 = 11;
        let n = data.len();
        let mut hot = self.hot();
        let (entry_partial, entry_bits, mut pos) = hot.enter();
        // Entry state conversion: the writer's pending bits sit in the low
        // bits of `partial`; the containers keep them top-aligned.
        let mut c0 = if entry_bits == 0 {
            0
        } else {
            entry_partial << (64 - entry_bits)
        };
        // Bit counter as a whole-element accumulator: each element's low
        // BYTE is exactly its nb (codes start at bit 64-nb >= 53), and
        // addition carries only upward, so the counter's low byte (and
        // a fortiori its low six bits) stays exact through garbage-high
        // adds — one `add` per symbol replaces the nb extract + add pair.
        let mut b0 = entry_bits as u64;
        // One reserve covers the entry remainder (up to 63 bits), every
        // symbol's <= 11 bits and one 8-byte store overshoot.
        hot.reserve(pos, n * MAX_NB as usize / 8 + 16);
        let ptr = hot.base();
        // Flush the pending window (top b0 bits of the container) into the
        // output at pos. The container is left untouched: the leftover bits
        // keep their top-aligned positions for the next round.
        macro_rules! flush {
            () => {{
                // SAFETY: the reserve above covers the store; bytes past
                // the semantic end are overwritten by later stores or
                // snapped off by the final set_len. With fewer than eight
                // pending bits the byte advance is zero and the store at
                // `pos` is dead (overwritten before the length advances).
                unsafe {
                    let bc = (b0 & 0x3f) as u32;
                    let sh = 64u32.wrapping_sub(bc) & 63;
                    ptr.add(pos)
                        .cast::<u64>()
                        .write_unaligned((c0 >> sh).to_le());
                }
                pos += ((b0 & 0xff) as usize) >> 3;
                b0 &= 7;
            }};
        }
        // Add the code for data[i]; the last add of a round ORs a cleaned
        // element (low nibble masked off) so no dirt survives below the
        // pending window.
        macro_rules! add {
            ($c:expr, $b:expr, $i:expr, $clean:expr) => {{
                // SAFETY: every expansion keeps i inside 0..n (loop bounds
                // below hold i > index and the index is the loop variable's
                // own offset).
                let sym = unsafe { *data.get_unchecked($i) };
                let e = aligned[sym as usize];
                $c >>= (e & 63) as u32;
                $c |= if $clean {
                    e & !0xf
                } else {
                    e
                };
                $b = $b.wrapping_add(e);
            }};
        }
        let mut i = n;
        // The entry state may hold up to 63 pending bits; bring it below
        // eight so the round structure's bounds hold from the first add.
        flush!();
        let head = n % (ROUND * 2);
        while i >= head + ROUND * 2 {
            for k in 0..ROUND - 1 {
                add!(c0, b0, i - 1 - k, false);
            }
            add!(c0, b0, i - ROUND, true);
            flush!();
            let mut c1 = 0u64;
            let mut b1 = 0u64;
            for k in 0..ROUND - 1 {
                add!(c1, b1, i - 1 - ROUND - k, false);
            }
            add!(c1, b1, i - ROUND * 2, true);
            // Merge container 1 into container 0: its pending bits are
            // top-aligned, so one shift + OR appends them below container
            // 0's window.
            c0 >>= (b1 & 63) as u32;
            c0 |= c1;
            b0 = b0.wrapping_add(b1);
            flush!();
            i -= ROUND * 2;
        }
        // Head tail (fewer than two rounds, the stream's last-encoded ones)
        // in groups of at most ROUND.
        while i > 0 {
            let group = ROUND.min(i);
            for k in 0..group {
                add!(c0, b0, i - 1 - k, k + 1 == group);
            }
            flush!();
            i -= group;
        }
        // The publish lands the loop's end and the pending accumulator
        // together.
        let pending = (b0 & 7) as u32;
        let partial = if pending == 0 {
            0
        } else {
            c0 >> (64 - pending)
        };
        hot.publish(partial, pending as usize, pos);
    }

    /// Bulk tail of [`write_packed_codes_rev`] for flat four-bit tables:
    /// byte-aligns the pending bits, then packs whole 16-symbol groups as
    /// eight bytes each (two symbols per byte, first-encoded symbol in the
    /// low nibble) straight into the output. Returns the unconsumed prefix
    /// for the generic loop. Caller guarantees `bits_in_partial % 4 == 0`
    /// and `data.len() >= 16`.
    fn write_uniform4_bulk<'a>(&mut self, packed: &[u16; 256], data: &'a [u8]) -> &'a [u8] {
        let mut hot = self.hot();
        let (mut acc, mut bits, mut pos) = hot.enter();
        let mut n = data.len();
        // Peel trailing symbols until the pending bits hit a byte border so
        // the bulk groups start byte-aligned (at most two four-bit symbols).
        while !bits.is_multiple_of(8) {
            let t = packed[data[n - 1] as usize];
            acc |= ((t >> 4) as u64) << bits;
            bits += 4;
            n -= 1;
        }
        let k = bits / 8;
        if k > 0 {
            hot.reserve(pos, 16);
            // SAFETY: the covering reserve holds past `pos` (`common::overrun`);
            // only the low k bytes are semantic, the overshoot is overwritten
            // by the bulk stores or snapped off by the final publish.
            unsafe { hot.store_u64(pos, acc) };
            pos += k;
            acc >>= 8 * k;
            bits -= 8 * k;
        }
        debug_assert_eq!(bits, 0);

        let groups = n / 16;
        let bulk_end = n - groups * 16;
        if groups > 0 {
            let total = groups * 8;
            hot.reserve(pos, total + 16);
            // SAFETY: the reserve covers every store below; positions stay
            // within pos..pos+total. Four-bit codes cannot exceed the low
            // nibble, so two packed codes exactly form one output byte.
            unsafe {
                let mut p = hot.base().add(pos);
                let lut = |b: u8| (packed[b as usize] >> 4) as u8;
                let mut i = n;
                // AVX-512 packs whole 64-symbol chunks (four groups) with
                // byte-permutes instead of per-symbol LUT loads.
                #[cfg(all(target_arch = "x86_64", feature = "std"))]
                {
                    use crate::common::simd::{self, SimdTier};
                    const CHUNK: usize = 64;
                    let full = groups / 4;
                    let simd_stop = n - full * CHUNK;
                    // `!wide_ok` below keeps the corner the AVX-512 kernel
                    // cannot take (groups 2-3, under its 64-symbol chunk) on
                    // the scalar tail of wide hardware: the AVX2 kernel's
                    // fixed 256-entry slot scan costs more than those few
                    // groups pack scalar (skewed default-path +0.19% Ir
                    // measured without the gate).
                    let wide_ok = simd::allows(SimdTier::Avx512)
                        && std::is_x86_feature_detected!("avx512bw")
                        && std::is_x86_feature_detected!("avx512vbmi");
                    if full > 0 && wide_ok {
                        let mut tab = [0u8; 256];
                        for (b, t) in tab.iter_mut().enumerate() {
                            *t = lut(b as u8);
                        }
                        // SAFETY: the feature was just detected; the reserve
                        // covers all stores; i >= simd_stop + 63 keeps the
                        // 64-byte loads inside data.
                        p = uniform4_pack_avx512(data, simd_stop, n, p, &tab);
                        i = simd_stop;
                    } else if groups >= 2
                        && !wide_ok
                        && simd::allows(SimdTier::Avx2)
                        && std::is_x86_feature_detected!("avx2")
                    {
                        // A uniform 4-bit code table admits at most sixteen
                        // live symbols (Kraft: one codeword per present
                        // symbol, 2^4 codewords), and `packed` is zero
                        // exactly on the absent ones — so the slot list a
                        // 256-entry byte LUT cannot be permuted through on
                        // AVX2 is derivable by one scan of it.
                        let mut slots = [(0u8, 0u8); 16];
                        let mut nslots = 0usize;
                        for (b, &e) in packed.iter().enumerate() {
                            if e != 0 {
                                if nslots == 16 {
                                    nslots += 1;
                                    break;
                                }
                                slots[nslots] = (b as u8, lut(b as u8));
                                nslots += 1;
                            }
                        }
                        let full = groups / 2;
                        let simd_stop = n - full * 32;
                        if nslots <= 16 {
                            // SAFETY: the feature was just detected; the
                            // reserve covers all stores; i >= simd_stop + 31
                            // keeps the 32-byte loads inside data.
                            p = uniform4_pack_avx2(data, simd_stop, n, p, &slots, nslots);
                            i = simd_stop;
                        }
                    }
                }
                while i > bulk_end {
                    // Encoding order runs back to front: data[i-1] is the
                    // next symbol and lands in the low nibble of byte 0.
                    *p = lut(data[i - 1]) | lut(data[i - 2]) << 4;
                    *p.add(1) = lut(data[i - 3]) | lut(data[i - 4]) << 4;
                    *p.add(2) = lut(data[i - 5]) | lut(data[i - 6]) << 4;
                    *p.add(3) = lut(data[i - 7]) | lut(data[i - 8]) << 4;
                    *p.add(4) = lut(data[i - 9]) | lut(data[i - 10]) << 4;
                    *p.add(5) = lut(data[i - 11]) | lut(data[i - 12]) << 4;
                    *p.add(6) = lut(data[i - 13]) | lut(data[i - 14]) << 4;
                    *p.add(7) = lut(data[i - 15]) | lut(data[i - 16]) << 4;
                    p = p.add(8);
                    i -= 16;
                }
            }
            pos += total;
        }
        hot.publish(acc, bits, pos);
        &data[..bulk_end]
    }

    /// Returns the populated buffer that you've been writing bits into.
    ///
    /// This function consumes the writer, so it cannot be used after
    /// dumping
    pub fn dump(mut self) -> V {
        assert!(
            self.misaligned() == 0,
            "`dump` was called on a bit writer but an even number of bytes weren't written into \
             the buffer. Was: {}",
            self.index()
        );
        self.flush();
        debug_assert_eq!(self.partial, 0);
        self.output
    }

    /// Returns how many bits are missing for an even byte
    pub fn misaligned(&mut self) -> usize {
        let idx = self.index();
        if idx.is_multiple_of(8) {
            0
        } else {
            8 - (idx % 8)
        }
    }
}

impl<V: AsMut<Vec<u8>>> HotWriter<'_, V> {
    /// The loop's entry state as `(partial, bits_in_partial, byte_position)`,
    /// so the loop keeps the accumulator in registers instead of
    /// round-tripping it through the writer's fields on every push. The byte
    /// position is the published length.
    pub(crate) fn enter(&mut self) -> (u64, usize, usize) {
        let pos = self.writer.output.as_mut().len();
        (self.writer.partial, self.writer.bits_in_partial, pos)
    }

    /// Cover `bound` bytes of capacity past `pos`, the loop's own in-flight
    /// position.
    ///
    /// Every later store below `pos + bound` is covered. The published length
    /// lags `pos`, and `Vec::reserve` counts from it, so the shortfall is
    /// computed here and nowhere else.
    pub(crate) fn reserve(&mut self, pos: usize, bound: usize) {
        let output = self.writer.output.as_mut();
        debug_assert!(pos >= output.len(), "a loop position behind the length");
        if pos + bound > output.capacity() {
            output.reserve(pos + bound - output.len());
        }
        debug_assert!(pos + bound <= output.capacity());
    }

    /// The buffer's base pointer for the loop's unaligned stores.
    pub(crate) fn base(&mut self) -> *mut u8 {
        self.writer.output.as_mut().as_mut_ptr()
    }

    /// Store `val` unaligned at byte `pos`, the loop's in-span store.
    ///
    /// # Safety
    /// [`Self::reserve`] must cover `pos + 8`.
    pub(crate) unsafe fn store_u64(&mut self, pos: usize, val: u64) {
        // SAFETY: the caller's covering reserve holds at `pos`.
        unsafe { overrun::store_u64(self.writer.output.as_mut(), pos, val) }
    }

    /// Publish the loop's end: `pos` becomes the buffer's length, with `bits`
    /// pending bits left in `partial`. The length and the accumulator move
    /// together here, so the writer's index and the buffer's length agree
    /// again.
    pub(crate) fn publish(&mut self, partial: u64, bits: usize, pos: usize) {
        let output = self.writer.output.as_mut();
        debug_assert!(pos <= output.capacity());
        // SAFETY: the loop advanced `pos` only over bytes it stored, each of
        // them inside the covering reserve (`Self::reserve`).
        unsafe { overrun::publish_len(output, pos) };
        self.writer.partial = partial;
        self.writer.bits_in_partial = bits;
    }
}

/// Pack 4-bit huffman codes for `data[stop..end]` (a multiple of 64 bytes)
/// into `dst`, walking the data back to front: output byte `j` of each
/// 64-symbol chunk holds `code(data[i-1-2j]) | code(data[i-2-2j]) << 4`,
/// exactly like the scalar tail of [`BitWriter::write_packed_codes_rev`].
/// `tab` is the per-symbol 4-bit code table. Returns the advanced dst.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512bw,avx512vbmi")]
unsafe fn uniform4_pack_avx512(
    data: &[u8],
    stop: usize,
    end: usize,
    mut dst: *mut u8,
    tab: &[u8; 256],
) -> *mut u8 {
    // SAFETY: AVX-512 intrinsics only; the fn's `target_feature` attribute
    // guarantees the CPU support, and every load reads a local array, the
    // 256-entry `tab`, or a chunk of `data`.
    unsafe {
        use core::arch::x86_64::*;

        let lut01 = _mm512_loadu_si512(tab.as_ptr().cast());
        let lut01b = _mm512_loadu_si512(tab.as_ptr().add(64).cast());
        let lut23 = _mm512_loadu_si512(tab.as_ptr().add(128).cast());
        let lut23b = _mm512_loadu_si512(tab.as_ptr().add(192).cast());
        // Within a 64-symbol chunk (local 0..63, chunk base i): the low nibble of
        // output byte j reads local 63-2j, the high nibble local 62-2j; the upper
        // half of the permute indices is unused (only the low 32 bytes store).
        let mut idx_lo = [0u8; 64];
        let mut idx_hi = [0u8; 64];
        for j in 0..32 {
            idx_lo[j] = (63 - 2 * j) as u8;
            idx_hi[j] = (63 - 2 * j - 1) as u8;
        }
        let idx_lo = _mm512_loadu_si512(idx_lo.as_ptr().cast());
        let idx_hi = _mm512_loadu_si512(idx_hi.as_ptr().cast());
        let mask7f = _mm512_set1_epi8(0x7f);
        let mask_f0 = _mm512_set1_epi8(0xf0u8 as i8);

        let mut i = end;
        while i > stop {
            i -= 64;
            let v = _mm512_loadu_si512(data.as_ptr().add(i).cast());
            // 256-entry byte LUT: bits 0..6 select within a 128-byte permute
            // pair, bit 7 blends between the pairs.
            let lo7 = _mm512_and_si512(v, mask7f);
            let codes = _mm512_mask_blend_epi8(
                _mm512_movepi8_mask(v),
                _mm512_permutex2var_epi8(lut01, lo7, lut01b),
                _mm512_permutex2var_epi8(lut23, lo7, lut23b),
            );
            let lo = _mm512_permutexvar_epi8(idx_lo, codes);
            let hi = _mm512_and_si512(
                _mm512_slli_epi16(_mm512_permutexvar_epi8(idx_hi, codes), 4),
                mask_f0,
            );
            _mm256_storeu_si256(dst.cast(), _mm512_castsi512_si256(_mm512_or_si512(lo, hi)));
            dst = dst.add(32);
        }
        dst
    }
}

/// AVX2 form of [`uniform4_pack_avx512`]: 32-symbol chunks. `slots` is the
/// live `(symbol, 4-bit code)` list (`packed`'s nonzero entries, at most
/// sixteen — see the dispatch site). The per-byte LUT runs as one
/// equality-select pass per slot (`vpcmpeqb` + `vblendvb`) — a 256-entry
/// byte LUT has no AVX2 permute counterpart. One lane swap of the loaded
/// codes puts chunk bytes 16..31 (the first group's source) in lane 0
/// and bytes 0..15 in lane 1; lane-local shuffles then fold the codes
/// into reversed nibble pairs — output byte `j` of 16 holds
/// `code(data[i + 31 - 2j]) | code(data[i + 30 - 2j]) << 4`, exactly the
/// scalar tail's order — leaving each lane's low qword in output
/// order, so one unpack folds the lane pair into the 16 stored bytes.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx2")]
unsafe fn uniform4_pack_avx2(
    data: &[u8],
    stop: usize,
    end: usize,
    mut dst: *mut u8,
    slots: &[(u8, u8); 16],
    nslots: usize,
) -> *mut u8 {
    // SAFETY: AVX2 intrinsics only; the fn's `target_feature` attribute
    // guarantees the CPU support, and every load reads a local array, the
    // 16-slot list, or a chunk of `data`.
    unsafe {
        use core::arch::x86_64::*;
        // Per-lane shuffle indices taking every other code byte in
        // descending chunk order; the zeroed upper halves of each lane are
        // placeholders whose shuffle results are never stored (the unpack
        // keeps only each lane's low qword). SAFETY: construction reads
        // only the local arrays.
        let odd = {
            let mut idx = [0u8; 32];
            for half in 0..2 {
                for j in 0..8 {
                    idx[half * 16 + j] = (15 - 2 * j) as u8;
                }
            }
            _mm256_loadu_si256(idx.as_ptr().cast())
        };
        let even = {
            let mut idx = [0u8; 32];
            for half in 0..2 {
                for j in 0..8 {
                    idx[half * 16 + j] = (14 - 2 * j) as u8;
                }
            }
            _mm256_loadu_si256(idx.as_ptr().cast())
        };
        let mut i = end;
        while i > stop {
            i -= 32;
            // SAFETY: i >= stop keeps this 32-byte load inside data.
            let v = _mm256_loadu_si256(data.as_ptr().add(i).cast());
            // The load's lane 0 carries chunk bytes 0..15 but must feed
            // output bytes 8..16, and vice versa; the shuffles below are
            // lane-local and cannot cross, so swap the load once here.
            // SAFETY: immediate lane selector.
            let v = _mm256_permute2x128_si256(v, v, 0x01);
            let mut acc = _mm256_setzero_si256();
            for &(sym, code) in &slots[..nslots] {
                let eq = _mm256_cmpeq_epi8(v, _mm256_set1_epi8(sym as i8));
                acc = _mm256_blendv_epi8(acc, _mm256_set1_epi8(code as i8), eq);
            }
            // SAFETY: vpshufb indices are < 16 in both lanes; the unset
            // upper halves shuffle byte 0 of each lane and are never
            // stored.
            let lo = _mm256_shuffle_epi8(acc, odd);
            let hi = _mm256_shuffle_epi8(acc, even);
            // Four-bit codes stay inside the low nibble, so the 16-bit
            // shifts cannot bleed between neighboring byte pairs.
            let pairs = _mm256_or_si256(lo, _mm256_slli_epi16(hi, 4));
            // SAFETY: the dispatch site reserved pos + total + 16 bytes;
            // the unpack stores exactly the 16 semantic output bytes
            // (each lane's shuffled low qword).
            _mm_storeu_si128(
                dst.cast(),
                _mm_unpacklo_epi64(
                    _mm256_castsi256_si128(pairs),
                    _mm256_extracti128_si256(pairs, 1),
                ),
            );
            dst = dst.add(16);
        }
        dst
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::BitWriter;

    fn build_aligned(packed: &[u16; 256]) -> [u64; 256] {
        let mut aligned = [0u64; 256];
        for (a, &p) in aligned.iter_mut().zip(packed.iter()) {
            let nb = (p & 15) as u32;
            *a = if nb == 0 {
                0
            } else {
                ((p as u64 >> 4) << (64 - nb)) | nb as u64
            };
        }
        aligned
    }

    fn reference_packed_stream(
        packed: &[u16; 256],
        data: &[u8],
        entry: (u64, usize),
    ) -> vec::Vec<u8> {
        let mut reference = BitWriter::new();
        reference.write_bits(entry.0, entry.1);
        for symbol in data.iter().rev() {
            let t = packed[*symbol as usize];
            reference.write_bits((t >> 4) as u64, (t & 15) as usize);
        }
        let fill = reference.misaligned();
        reference.write_bits(
            1u32,
            if fill == 0 {
                8
            } else {
                fill
            },
        );
        reference.dump()
    }

    fn batched_packed_stream(
        packed: &[u16; 256],
        aligned: &[u64; 256],
        max_nb: u8,
        data: &[u8],
        entry: (u64, usize),
    ) -> vec::Vec<u8> {
        let mut batched = BitWriter::new();
        batched.write_bits(entry.0, entry.1);
        batched.write_packed_codes_rev(packed, aligned, 0, max_nb, data);
        let fill = batched.misaligned();
        batched.write_bits(
            1u32,
            if fill == 0 {
                8
            } else {
                fill
            },
        );
        batched.dump()
    }

    /// The AVX2 uniform-4 pack against the scalar group loop over
    /// randomized data and slot sets (both are also exercised end-to-end
    /// by the tier-forced dump differential gate).
    #[test]
    fn uniform4_pack_avx2_matches_scalar() {
        #[cfg(all(target_arch = "x86_64", feature = "std"))]
        if std::is_x86_feature_detected!("avx2") {
            let mut state = 0x1234_5678_9abc_def0u64;
            let mut rng = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            for round in 0..64 {
                let nslots = 1 + (rng() % 16) as usize;
                let mut syms: vec::Vec<u8> = (0..=255u8).collect();
                for k in (0..nslots).rev() {
                    let j = (rng() as usize) % (k + 1);
                    syms.swap(k, j);
                }
                let mut packed = [0u16; 256];
                let mut slots = [(0u8, 0u8); 16];
                for k in 0..nslots {
                    let code = if round % 3 == 0 {
                        k as u8
                    } else {
                        (rng() % 16) as u8
                    };
                    packed[syms[k] as usize] = ((code as u16) << 4) | 4;
                    slots[k] = (syms[k], code);
                }
                let lut = |b: u8| (packed[b as usize] >> 4) as u8;
                let len = 32 * (1 + (rng() as usize) % 9) + (rng() as usize) % 32;
                let data: vec::Vec<u8> = (0..len)
                    .map(|_| syms[(rng() as usize >> 8) % nslots])
                    .collect();
                // Scalar reference: the write_uniform4_bulk group loop.
                let groups = len / 16;
                let bulk_end = len - groups * 16;
                let mut scalar = vec![0u8; groups * 8 + 16];
                let mut o = 0usize;
                let mut i = len;
                while i > bulk_end {
                    for k in 0..8 {
                        scalar[o + k] = lut(data[i - 1 - 2 * k]) | lut(data[i - 2 - 2 * k]) << 4;
                    }
                    o += 8;
                    i -= 16;
                }
                // Both pack the topmost full*32 symbols; the SIMD writes
                // its chunks in the same top-down byte order as the scalar
                // groups, so the prefixes must match exactly.
                let full = groups / 2;
                let simd_stop = len - full * 32;
                let mut simd = vec![0u8; groups * 8 + 16];
                // SAFETY: avx2 detected above; the buffer covers every
                // store (groups * 8 bytes of output plus slack).
                let q = unsafe {
                    super::uniform4_pack_avx2(
                        &data,
                        simd_stop,
                        len,
                        simd.as_mut_ptr(),
                        &slots,
                        nslots,
                    )
                };
                assert_eq!(q as usize - simd.as_ptr() as usize, full * 16);
                assert_eq!(&simd[..full * 16], &scalar[..full * 16]);
            }
        }
    }

    #[test]
    fn from_existing() {
        // Define an existing vec, write some bits into it
        let mut existing_vec = vec![255_u8];
        let mut bw = BitWriter::from(&mut existing_vec);
        bw.write_bits(0u8, 8);
        bw.flush();
        assert_eq!(vec![255, 0], existing_vec);
    }

    /// The index and the published length are one value: the scalar path,
    /// the cold path's eight-byte publish and the partial container all move
    /// them together.
    #[test]
    fn index_reports_the_published_length() {
        let mut writer = BitWriter::new();
        writer.write_bits(0xabcu32, 12);
        assert_eq!((writer.index(), writer.output.len()), (12, 0));
        writer.write_bits(0u8, 4);
        assert_eq!((writer.index(), writer.output.len()), (16, 0));
        // 60 pending bits followed by 8 more cross the container: the cold
        // path publishes eight bytes and re-stages the leftover four bits.
        writer.write_bits(u64::MAX >> 4, 60);
        assert_eq!((writer.index(), writer.output.len()), (76, 9));
        writer.write_bits(0xffu64, 8);
        assert_eq!((writer.index(), writer.output.len()), (84, 9));
        writer.write_bits(0u8, 4);
        writer.flush();
        assert_eq!((writer.index(), writer.output.len()), (88, 11));
    }

    /// A batched loop's covering reserve is absolute: it holds at the loop's
    /// own position whatever the buffer's published length and spare capacity
    /// are, so the stores it licenses stay inside the allocation.
    ///
    /// In-process sequence over one writer, because the class needs an entry
    /// state whose capacity already satisfies a fixed reserve while the loop's
    /// position runs ahead of the published length.
    #[test]
    fn hot_reserve_covers_the_loop_position() {
        let mut writer = BitWriter::new();
        let mut state = 0x5dee_ce66_d000_0001u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _round in 0..64 {
            // Entry residue: pending bits and the published length carry over
            // from the previous round.
            let entry_bits = (next() % 8) as usize;
            writer.write_bits(next() & ((1 << entry_bits) - 1), entry_bits);
            let mut hot = writer.hot();
            let (_, _, pos) = hot.enter();
            // One reserve covers a span the loop then stores across, stepping
            // eight bytes at a time like the flush stores.
            let bound = 16 + (next() % 2048) as usize;
            hot.reserve(pos, bound);
            let steps = bound / 8;
            for k in 0..steps {
                // SAFETY: `reserve` covered `pos + bound >= pos + 8 * (k + 1)`.
                unsafe { hot.store_u64(pos + 8 * k, k as u64) };
            }
            hot.publish(0, 0, pos + steps * 8);
            let end = pos + steps * 8;
            assert_eq!(writer.output.len(), end);
            assert!(writer.output.capacity() >= end);
            assert_eq!(writer.index(), end * 8);
        }
        let fill = writer.misaligned();
        writer.write_bits(0u8, fill);
        writer.dump();
    }

    #[test]
    fn change_bits() {
        let mut writer = BitWriter::new();
        writer.write_bits(0u32, 24);
        writer.change_bits(8, 0xffu8, 8);
        assert_eq!(vec![0, 0xff, 0], writer.dump());

        let mut writer = BitWriter::new();
        writer.write_bits(0u32, 24);
        writer.change_bits(6, 0x0fffu16, 12);
        assert_eq!(vec![0b11000000, 0xff, 0b00000011], writer.dump());
    }

    #[test]
    fn single_byte_written_4_4() {
        // Write the first 4 bits as 1s and the last 4 bits as 0s
        // 1010 is used where values should never be read from.
        let mut bw = BitWriter::new();
        bw.write_bits(0b1111u8, 4);
        bw.write_bits(0b0000u8, 4);
        let output = bw.dump();
        assert!(
            output.len() == 1,
            "Single byte written into writer returned a vec that wasn't one byte, vec was {} \
             elements long",
            output.len()
        );
        assert_eq!(
            0b0000_1111, output[0],
            "4 bits and 4 bits written into buffer"
        );
    }

    #[test]
    fn single_byte_written_3_5() {
        // Write the first 3 bits as 1s and the last 5 bits as 0s
        let mut bw = BitWriter::new();
        bw.write_bits(0b111u8, 3);
        bw.write_bits(0b0_0000u8, 5);
        let output = bw.dump();
        assert!(
            output.len() == 1,
            "Single byte written into writer return a vec that wasn't one byte, vec was {} \
             elements long",
            output.len()
        );
        assert_eq!(0b0000_0111, output[0], "3 and 5 bits written into buffer");
    }

    #[test]
    fn single_byte_written_1_7() {
        // Write the first bit as a 1 and the last 7 bits as 0s
        let mut bw = BitWriter::new();
        bw.write_bits(0b1u8, 1);
        bw.write_bits(0u8, 7);
        let output = bw.dump();
        assert!(
            output.len() == 1,
            "Single byte written into writer return a vec that wasn't one byte, vec was {} \
             elements long",
            output.len()
        );
        assert_eq!(0b0000_0001, output[0], "1 and 7 bits written into buffer");
    }

    #[test]
    fn single_byte_written_8() {
        // Write an entire byte
        let mut bw = BitWriter::new();
        bw.write_bits(1u8, 8);
        let output = bw.dump();
        assert!(
            output.len() == 1,
            "Single byte written into writer return a vec that wasn't one byte, vec was {} \
             elements long",
            output.len()
        );
        assert_eq!(1, output[0], "1 and 7 bits written into buffer");
    }

    #[test]
    fn multi_byte_clean_boundary_4_4_4_4() {
        // Writing 4 bits at a time for 2 bytes
        let mut bw = BitWriter::new();
        bw.write_bits(0u8, 4);
        bw.write_bits(0b1111u8, 4);
        bw.write_bits(0b1111u8, 4);
        bw.write_bits(0u8, 4);
        assert_eq!(vec![0b1111_0000, 0b0000_1111], bw.dump());
    }

    #[test]
    fn multi_byte_clean_boundary_16_8() {
        // Writing 16 bits at once
        let mut bw = BitWriter::new();
        bw.write_bits(0x0100u16, 16);
        bw.write_bits(69u8, 8);
        assert_eq!(vec![0, 1, 69], bw.dump());
    }

    #[test]
    fn multi_byte_boundary_crossed_4_12() {
        // Writing 4 1s and then 12 zeros
        let mut bw = BitWriter::new();
        bw.write_bits(0b1111u8, 4);
        bw.write_bits(0b0000_0011_0100_0010u16, 12);
        assert_eq!(vec![0b0010_1111, 0b0011_0100], bw.dump());
    }

    #[test]
    fn multi_byte_boundary_crossed_4_5_7() {
        // Writing 4 1s and then 5 zeros then 7 1s
        let mut bw = BitWriter::new();
        bw.write_bits(0b1111u8, 4);
        bw.write_bits(0b0_0000u8, 5);
        bw.write_bits(0b111_1111u8, 7);
        assert_eq!(vec![0b0000_1111, 0b1111_1110], bw.dump());
    }

    #[test]
    fn multi_byte_boundary_crossed_1_9_6() {
        // Writing 1 1 and then 9 zeros then 6 1s
        let mut bw = BitWriter::new();
        bw.write_bits(0b1u8, 1);
        bw.write_bits(0b0_0000_0000u16, 9);
        bw.write_bits(0b11_1111u8, 6);
        assert_eq!(vec![0b0000_0001, 0b1111_1100], bw.dump());
    }

    #[test]
    #[should_panic(expected = "`dump` was called on a bit writer")]
    fn catches_unaligned_dump() {
        // Write a single bit in then dump it, making sure
        // the correct error is returned
        let mut bw = BitWriter::new();
        bw.write_bits(0u8, 1);
        bw.dump();
    }

    // Relies on a debug_assert inside write_bits_64, so it can only panic on
    // debug builds; gate it to keep `cargo test --release` green.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "bits.ilog2() <= num_bits as u32")]
    fn catches_dirty_upper_bits() {
        let mut bw = BitWriter::new();
        bw.write_bits(10u8, 1);
    }

    #[test]
    fn add_multiple_aligned() {
        let mut bw = BitWriter::new();
        bw.write_bits(0x00_0f_f0_ffu32, 32);
        assert_eq!(vec![0xff, 0xf0, 0x0f, 0x00], bw.dump());
    }

    // #[test]
    // fn catches_more_than_in_buf() {
    //     todo!();
    // }

    #[test]
    fn packed_codes_rev_matches_write_bits() {
        // deterministic skewed symbols, codes up to 9 bits
        let mut packed = [0u16; 256];
        let mut state = 0x0123_4567_89ab_cdefu64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for p in &mut packed {
            let nb = 1 + (next() as usize % 11);
            let code = next() as usize & ((1 << nb) - 1);
            *p = ((code << 4) | nb) as u16;
        }
        // Left-aligned twin of `packed`, exactly as HuffmanTable builds it.
        let aligned_from = |packed: &[u16; 256]| {
            let mut aligned = [0u64; 256];
            for (a, &p) in aligned.iter_mut().zip(packed.iter()) {
                let nb = (p & 15) as u32;
                *a = ((p as u64 >> 4) << (64 - nb)) | nb as u64;
            }
            aligned
        };
        let aligned = aligned_from(&packed);
        // Flat table variant: every symbol shares a four-bit code, which is
        // what uniform alphabets (9..16 symbols) produce; the bulk path must
        // reproduce the generic bit accumulation for every entry alignment.
        let mut packed_uniform = [0u16; 256];
        for (sym, p) in packed_uniform.iter_mut().enumerate() {
            let code = (sym * 7 + 3) & 0xf;
            *p = ((code << 4) | 4) as u16;
        }
        for size in [0usize, 1, 2, 3, 4, 5, 8, 31, 1025, 4096, 16384] {
            let mut data = vec![0u8; size];
            for b in &mut data {
                *b = (next() % 256) as u8;
            }
            // Entry states the encoder really produces: fresh writer, and
            // writers with a partial container left by preceding headers.
            for entry_bits in [0usize, 3, 4, 8, 12, 17, 20, 48, 63] {
                for (packed, aligned, uniform_nb) in [
                    (packed, &aligned, 0u8),
                    (packed_uniform, &aligned_from(&packed_uniform), 4u8),
                ] {
                    let mut reference = BitWriter::new();
                    let mut batched = BitWriter::new();
                    if entry_bits > 0 {
                        let entry = next() & ((1u64 << entry_bits.min(63)) - 1);
                        reference.write_bits(entry, entry_bits.min(63));
                        batched.write_bits(entry, entry_bits.min(63));
                    }
                    for symbol in data.iter().rev() {
                        let t = packed[*symbol as usize];
                        reference.write_bits((t >> 4) as u64, (t & 15) as usize);
                    }
                    let fill = reference.misaligned();
                    if fill == 0 {
                        reference.write_bits(1u32, 8);
                    } else {
                        reference.write_bits(1u32, fill);
                    }
                    let max_nb = packed.iter().map(|p| (p & 15) as u8).max().unwrap();
                    batched.write_packed_codes_rev(&packed, aligned, uniform_nb, max_nb, &data);
                    let fill = batched.misaligned();
                    if fill == 0 {
                        batched.write_bits(1u32, 8);
                    } else {
                        batched.write_bits(1u32, fill);
                    }
                    assert_eq!(
                        reference.dump(),
                        batched.dump(),
                        "stream mismatch at size {size} entry_bits {entry_bits} uniform \
                         {uniform_nb}"
                    );
                }
            }
        }
    }

    /// Every container round class must reproduce the reference bit stream
    /// across entry alignments and stream lengths.
    #[test]
    fn packed_codes_rev_round_classes_match_write_bits() {
        let mut state = 0x9e37_79b9u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for max_nb in 1..=11u8 {
            let mut packed = [0u16; 256];
            for p in &mut packed {
                let nb = 1 + (next() as usize % max_nb as usize);
                let code = next() as usize & ((1 << nb) - 1);
                *p = ((code << 4) | nb) as u16;
            }
            let mut aligned = [0u64; 256];
            for (a, &p) in aligned.iter_mut().zip(packed.iter()) {
                let nb = (p & 15) as u32;
                *a = ((p as u64 >> 4) << (64 - nb)) | nb as u64;
            }
            for size in [0usize, 1, 5, 16, 37, 100, 1025] {
                let data: vec::Vec<u8> = (0..size).map(|_| (next() % 256) as u8).collect();
                for entry_bits in [0usize, 3, 8, 17, 48] {
                    let mut reference = BitWriter::new();
                    let mut batched = BitWriter::new();
                    if entry_bits > 0 {
                        let entry = next() & ((1u64 << entry_bits) - 1);
                        reference.write_bits(entry, entry_bits);
                        batched.write_bits(entry, entry_bits);
                    }
                    for symbol in data.iter().rev() {
                        let t = packed[*symbol as usize];
                        reference.write_bits((t >> 4) as u64, (t & 15) as usize);
                    }
                    let fill = reference.misaligned();
                    if fill == 0 {
                        reference.write_bits(1u32, 8);
                    } else {
                        reference.write_bits(1u32, fill);
                    }
                    batched.write_packed_codes_rev(&packed, &aligned, 0, max_nb, &data);
                    let fill = batched.misaligned();
                    if fill == 0 {
                        batched.write_bits(1u32, 8);
                    } else {
                        batched.write_bits(1u32, fill);
                    }
                    assert_eq!(
                        reference.dump(),
                        batched.dump(),
                        "stream mismatch at max_nb {max_nb} size {size} entry_bits {entry_bits}"
                    );
                }
            }
        }
    }

    /// Every ROUND class must reproduce the one-code-per-symbol reference
    /// for all entry bit alignments, lengths through two rounds and the
    /// worst-case all-long and mixed-length code tables.
    #[test]
    fn packed_codes_rev_round_boundaries_match_write_bits() {
        let mut state = 0x243f_6a88_85a3_08d3u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for max_nb in 0..=11u8 {
            let round = match max_nb {
                0..=5 => 11,
                6 => 9,
                7 => 8,
                8 => 7,
                9 => 6,
                _ => 5,
            };
            let mut random_packed = [0u16; 256];
            let mut max_packed = [0u16; 256];
            let mut mixed_packed = [0u16; 256];
            if max_nb > 0 {
                for p in &mut random_packed {
                    let nb = 1 + (next() as usize % max_nb as usize);
                    let code = next() as usize & ((1 << nb) - 1);
                    *p = ((code << 4) | nb) as u16;
                }
                let max_code = ((1u32 << max_nb) - 1) as u16;
                for p in &mut max_packed {
                    *p = (max_code << 4) | u16::from(max_nb);
                }
                for (sym, p) in mixed_packed.iter_mut().enumerate() {
                    let nb = if sym % 2 == 0 {
                        max_nb
                    } else {
                        1
                    };
                    let code = ((sym as u32 * 37) & ((1 << nb) - 1)) as u16;
                    *p = (code << 4) | u16::from(nb);
                }
            }
            let shapes = [random_packed, max_packed, mixed_packed];
            let aligned_shapes = [
                build_aligned(&shapes[0]),
                build_aligned(&shapes[1]),
                build_aligned(&shapes[2]),
            ];
            for (shape, packed) in shapes.iter().enumerate() {
                let aligned = &aligned_shapes[shape];
                let boundary: vec::Vec<u8> =
                    (0..2 * round + 3).map(|_| (next() % 256) as u8).collect();
                for entry_bits in 0..=63usize {
                    let entry_val = if entry_bits == 0 {
                        0
                    } else {
                        next() & ((1u64 << entry_bits) - 1)
                    };
                    let entry = (entry_val, entry_bits);
                    assert_eq!(
                        batched_packed_stream(packed, aligned, max_nb, &boundary, entry),
                        reference_packed_stream(packed, &boundary, entry),
                        "max_nb {max_nb} shape {shape} len {} entry_bits {entry_bits}",
                        boundary.len()
                    );
                }
                let mut lengths: vec::Vec<usize> = (0..=2 * round + 3).collect();
                lengths.extend([
                    4 * round - 1,
                    4 * round,
                    4 * round + 1,
                    20 * round - 1,
                    20 * round,
                    20 * round + 1,
                    1025,
                    4097,
                ]);
                for &size in &lengths {
                    let data: vec::Vec<u8> = (0..size).map(|_| (next() % 256) as u8).collect();
                    for &entry_bits in &[0usize, 1, 3, 7, 8, 15, 31, 48, 62, 63] {
                        let entry_val = if entry_bits == 0 {
                            0
                        } else {
                            next() & ((1u64 << entry_bits) - 1)
                        };
                        let entry = (entry_val, entry_bits);
                        assert_eq!(
                            batched_packed_stream(packed, aligned, max_nb, &data, entry),
                            reference_packed_stream(packed, &data, entry),
                            "max_nb {max_nb} shape {shape} size {size} entry_bits {entry_bits}"
                        );
                    }
                }
            }
        }
    }

    /// The batched writer must leave the writer's pending bits and output
    /// length exact for later `write_bits` appends and `reset_to` trims.
    #[test]
    fn packed_codes_rev_leaves_state_for_append_and_reset() {
        let mut state = 0x1319_8a2e_0370_7344u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut packed = [0u16; 256];
        for p in &mut packed {
            let nb = 1 + (next() as usize % 11);
            let code = next() as usize & ((1 << nb) - 1);
            *p = ((code << 4) | nb) as u16;
        }
        let aligned = build_aligned(&packed);
        let max_nb = packed.iter().map(|p| (p & 15) as u8).max().unwrap();
        let data: vec::Vec<u8> = (0..157).map(|_| (next() % 256) as u8).collect();
        let prefix = vec![0xaau8, 0xbb, 0xcc, 0xdd, 0xee];

        let mut got = BitWriter::from(prefix.clone());
        got.write_bits(0b1011u32, 4);
        got.write_packed_codes_rev(&packed, &aligned, 0, max_nb, &data);
        got.write_bits(0x2du32, 8);
        let fill = got.misaligned();
        got.write_bits(
            1u32,
            if fill == 0 {
                8
            } else {
                fill
            },
        );
        let got_bytes = got.dump();

        let mut want = BitWriter::from(prefix.clone());
        want.write_bits(0b1011u32, 4);
        for symbol in data.iter().rev() {
            let t = packed[*symbol as usize];
            want.write_bits((t >> 4) as u64, (t & 15) as usize);
        }
        want.write_bits(0x2du32, 8);
        let fill = want.misaligned();
        want.write_bits(
            1u32,
            if fill == 0 {
                8
            } else {
                fill
            },
        );
        assert_eq!(got_bytes, want.dump());

        let mut trimmed = BitWriter::from(prefix.clone());
        trimmed.write_bits(0x5u32, 3);
        trimmed.write_packed_codes_rev(&packed, &aligned, 0, max_nb, &data);
        let fill = trimmed.misaligned();
        if fill > 0 {
            trimmed.write_bits(0u32, fill);
        }
        trimmed.flush();
        let byte_end = trimmed.index();
        trimmed.write_bits(0xffffu32, 16);
        trimmed.reset_to(byte_end);
        trimmed.write_bits(0x1234u32, 16);
        let trimmed_bytes = trimmed.dump();

        let mut want = BitWriter::from(prefix);
        want.write_bits(0x5u32, 3);
        for symbol in data.iter().rev() {
            let t = packed[*symbol as usize];
            want.write_bits((t >> 4) as u64, (t & 15) as usize);
        }
        let fill = want.misaligned();
        if fill > 0 {
            want.write_bits(0u32, fill);
        }
        want.flush();
        assert_eq!(want.index(), byte_end);
        let mut want_bytes = want.dump();
        want_bytes.extend_from_slice(&[0x34, 0x12]);
        assert_eq!(trimmed_bytes, want_bytes);
    }
}

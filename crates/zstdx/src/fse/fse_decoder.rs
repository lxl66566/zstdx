use alloc::vec::Vec;

use super::ACC_LOG_OFFSET;
use crate::{
    bit_io::{BitReaderReversed, GetBitsError},
    decoding::errors::{FSEDecoderError, FSETableError},
};

pub struct FSEDecoder<'table> {
    /// An FSE state value represents an index in the FSE table.
    pub state: Entry,
    /// A reference to the table used for decoding.
    table: &'table FSETable,
}

impl<'t> FSEDecoder<'t> {
    /// Initialize a new Finite State Entropy decoder.
    pub fn new(table: &'t FSETable) -> FSEDecoder<'t> {
        FSEDecoder {
            state: table.decode.first().copied().unwrap_or(Entry {
                base_line: 0,
                num_bits: 0,
                symbol: 0,
            }),
            table,
        }
    }

    /// Returns the byte associated with the symbol the internal cursor is pointing at.
    pub fn decode_symbol(&self) -> u8 {
        self.state.symbol
    }

    /// Initialize internal state and prepare for decoding. After this, `decode_symbol` can be
    /// called to read the first symbol and `update_state` can be called to prepare to read the
    /// next symbol.
    pub fn init_state(&mut self, bits: &mut BitReaderReversed<'_>) -> Result<(), FSEDecoderError> {
        if self.table.accuracy_log == 0 {
            return Err(FSEDecoderError::TableIsUninitialized);
        }
        let new_state = bits.get_bits(self.table.accuracy_log);
        self.state = self.table.decode[new_state as usize];

        Ok(())
    }

    /// Advance the internal state to decode the next symbol in the bitstream.
    pub fn update_state(&mut self, bits: &mut BitReaderReversed<'_>) {
        let num_bits = self.state.num_bits;
        let add = bits.get_bits(num_bits);
        let base_line = self.state.base_line;
        let new_state = base_line + add as u32;
        self.state = self.table.decode[new_state as usize];
    }
}

/// FSE decoding involves a decoding table that describes the probabilities of
/// all literals from 0 to the highest present one
///
/// <https://github.com/facebook/zstd/blob/dev/doc/zstd_compression_format.md#fse-table-description>
#[derive(Debug, Clone)]
pub struct FSETable {
    /// The maximum symbol in the table (inclusive). Limits the probabilities length to max_symbol
    /// + 1.
    max_symbol: u8,
    /// The actual table containing the decoded symbol and the compression data
    /// connected to that symbol. Built by `build_decoding_table` for the symbol
    /// decoders; the sequence streams build their packed slots straight from
    /// the distribution instead (see
    /// `sequence_section_decoder::build_packed_table`).
    pub decode: Vec<Entry>, // used to decode symbols, and calculate the next state
    /// The size of the table is stored in logarithm base 2 format,
    /// with the **size of the table** being equal to `(1 << accuracy_log)`.
    /// This value is used so that the decoder knows how many bits to read from the bitstream.
    pub accuracy_log: u8,
    /// In this context, probability refers to the likelihood that a symbol occurs in the given
    /// data. Given this info, the encoder can assign shorter codes to symbols that appear more
    /// often, and longer codes that appear less often, then the decoder can use the
    /// probability to determine what code was assigned to what symbol.
    ///
    /// The probability of a single symbol is a value representing the proportion of times the
    /// symbol would fall within the data.
    ///
    /// If a symbol probability is set to `-1`, it means that the probability of a symbol
    /// occurring in the data is less than one.
    pub symbol_probabilities: Vec<i32>, // used while building the decode Vector
    /// The number of times each symbol occurs (The first entry being 0x0, the second being 0x1)
    /// and so on up until the highest possible symbol (255).
    symbol_counter: Vec<u32>,
    /// Per-symbol spread constants for the `Entry` view's fill pass
    /// (`build_decoding_table`), parallel to `symbol_probabilities`. Only
    /// indices with a positive probability are ever consulted; the rest stay
    /// at `SymbolSpreadInfo::DEFAULT`. The packed sequence-table build derives
    /// its baselines straight from the distribution
    /// (`occurrence_from_state`) and never reads this array.
    symbol_info: [SymbolSpreadInfo; 256],
}

impl FSETable {
    /// Initialize a new empty Finite State Entropy decoding table.
    pub fn new(max_symbol: u8) -> FSETable {
        FSETable {
            max_symbol,
            symbol_probabilities: Vec::with_capacity(256), /* will never be more than 256 symbols
                                                            * because u8 */
            symbol_counter: Vec::with_capacity(256), /* will never be more than 256 symbols
                                                      * because u8 */
            decode: Vec::new(), // depending on acc_log.
            accuracy_log: 0,
            symbol_info: [SymbolSpreadInfo::DEFAULT; 256],
        }
    }

    /// Reset `self` and update `self`'s state to mirror the provided table.
    pub fn reinit_from(&mut self, other: &Self) {
        self.reset();
        self.symbol_counter.extend_from_slice(&other.symbol_counter);
        self.symbol_probabilities
            .extend_from_slice(&other.symbol_probabilities);
        self.decode.extend_from_slice(&other.decode);
        self.accuracy_log = other.accuracy_log;
        self.symbol_info = other.symbol_info;
    }

    /// Empty the table and clear all internal state. `symbol_info` is
    /// left as-is on purpose: it is fill scratch whose live symbol range
    /// (zero-probability slots back to `DEFAULT`) is rewritten by every
    /// `build_decoding_table` before any read, so a stale tail is never
    /// observed and clearing 256 slots here would tax the per-block
    /// rebuild.
    pub fn reset(&mut self) {
        self.symbol_counter.clear();
        self.symbol_probabilities.clear();
        self.decode.clear();
        self.accuracy_log = 0;
    }

    /// returns how many BYTEs (not bits) were read while building the decoder
    pub fn build_decoder(&mut self, source: &[u8], max_log: u8) -> Result<usize, FSETableError> {
        self.accuracy_log = 0;

        let bytes_read = self.read_probabilities(source, max_log)?;
        self.build_decoding_table()?;

        Ok(bytes_read)
    }

    /// Given the provided accuracy log, build a decoding table from that log.
    pub fn build_from_probabilities(
        &mut self,
        acc_log: u8,
        probs: &[i32],
    ) -> Result<(), FSETableError> {
        if acc_log == 0 {
            return Err(FSETableError::AccLogIsZero);
        }
        self.symbol_probabilities.clear();
        self.symbol_probabilities.extend_from_slice(probs);
        self.accuracy_log = acc_log;
        self.build_decoding_table()
    }

    /// Read a table description without materialising the `Entry` view. The
    /// packed sequence-table build derives everything it needs from the
    /// distribution this leaves behind. Returns the number of bytes the
    /// description consumed.
    pub fn read_description(&mut self, source: &[u8], max_log: u8) -> Result<usize, FSETableError> {
        self.read_probabilities(source, max_log)
    }

    /// Install one already-normalized distribution (a predefined table) for the
    /// packed sequence-table build; `build_from_probabilities` is the same for
    /// the `Entry` view.
    pub fn set_distribution(&mut self, acc_log: u8, probs: &[i32]) -> Result<(), FSETableError> {
        if acc_log == 0 {
            return Err(FSETableError::AccLogIsZero);
        }
        if probs.len() > self.max_symbol as usize + 1 {
            return Err(FSETableError::TooManySymbols { got: probs.len() });
        }
        self.symbol_probabilities.clear();
        self.symbol_probabilities.extend_from_slice(probs);
        self.accuracy_log = acc_log;
        Ok(())
    }

    /// `(base_line, num_bits)` of the `count`-th state spread to `symbol`, from
    /// the constants `hoist_spread_info` derived. Only the `Entry` view's fill
    /// pass goes through here; the packed sequence-table build reads
    /// [`occurrence_from_state`] instead.
    pub(crate) fn occurrence(&self, symbol: u8, count: u32) -> (u32, u8) {
        let info = self.symbol_info[symbol as usize];
        if count < info.num_double {
            (info.base_d + count * info.stride_d, info.nb_d)
        } else {
            // base_s wraps so the single path is also a plain multiply-add;
            // count >= num_double here so the true baseline is non-negative.
            (info.base_s.wrapping_add(count * info.stride_s), info.nb_s)
        }
    }

    /// Hoist the per-symbol slice math (highest_bit_set + division) out of the
    /// `Entry` view's fill loop: every entry baseline is a counter plus a
    /// multiply-add on `symbol_info`. Only indices up to the distribution's
    /// length are live; the tail keeps its previous content and is never
    /// consulted.
    fn hoist_spread_info(&mut self) {
        let table_size = 1u32 << self.accuracy_log;
        let low_prob = SymbolSpreadInfo::low_prob(self.accuracy_log);
        for (idx, &prob) in self.symbol_probabilities.iter().enumerate() {
            self.symbol_info[idx] = if prob > 0 {
                let info = calc_symbol_spread_info(table_size, prob as u32);
                // nb_d is only reachable through double-width slices; a power-of-two
                // probability can leave nb_d = acc + 1 with num_double == 0 (unused).
                assert!(info.num_double == 0 || info.nb_d <= self.accuracy_log);
                assert!(info.nb_s <= self.accuracy_log);
                info
            } else if prob == -1 {
                low_prob
            } else {
                SymbolSpreadInfo::DEFAULT
            };
        }
    }

    /// Build the actual decoding table after probabilities have been read into the table.
    /// After this function is called, the decoding process can begin.
    fn build_decoding_table(&mut self) -> Result<(), FSETableError> {
        if self.symbol_probabilities.len() > self.max_symbol as usize + 1 {
            return Err(FSETableError::TooManySymbols {
                got: self.symbol_probabilities.len(),
            });
        }

        self.decode.clear();

        let table_size = 1 << self.accuracy_log;
        if self.decode.len() < table_size {
            self.decode.reserve(table_size - self.decode.len());
        }
        // fill with dummy entries
        self.decode.resize(table_size, Entry {
            base_line: 0,
            num_bits: 0,
            symbol: 0,
        });

        let mut negative_idx = table_size; //will point to the highest index with is already occupied by a negative-probability-symbol

        // first scan for all -1 probabilities and place them at the top of the table
        for symbol in 0..self.symbol_probabilities.len() {
            if self.symbol_probabilities[symbol] == -1 {
                negative_idx -= 1;
                let entry = &mut self.decode[negative_idx];
                entry.symbol = symbol as u8;
                entry.base_line = 0;
                entry.num_bits = self.accuracy_log;
            }
        }

        // then place in a semi-random order all of the other symbols
        let mut position = 0;
        for idx in 0..self.symbol_probabilities.len() {
            let symbol = idx as u8;
            if self.symbol_probabilities[idx] <= 0 {
                continue;
            }

            // for each probability point the symbol gets on slot
            let prob = self.symbol_probabilities[idx];
            for _ in 0..prob {
                let entry = &mut self.decode[position];
                entry.symbol = symbol;

                position = next_position(position, table_size);
                while position >= negative_idx {
                    position = next_position(position, table_size);
                    // everything above negative_idx is already taken
                }
            }
        }

        // baselines and num_bits can only be calculated when all symbols have been spread.
        // The per-entry loop below is left with counter + cmp + multiply-add.
        self.hoist_spread_info();

        self.symbol_counter.clear();
        self.symbol_counter
            .resize(self.symbol_probabilities.len(), 0);
        for idx in 0..negative_idx {
            let symbol = self.decode[idx].symbol;
            let count = self.symbol_counter[symbol as usize];
            self.symbol_counter[symbol as usize] = count + 1;
            let (bl, nb) = self.occurrence(symbol, count);

            let entry = &mut self.decode[idx];
            entry.base_line = bl;
            entry.num_bits = nb;
        }

        // Factory proof over the finished table: every transition stays
        // inside it (`base_line + (1 << num_bits) <= 1 << accuracy_log`),
        // the theorem the spread-info math above derives and every
        // raw-index consumer loads against (FSEDecoder::update_state, the
        // packed sequence tables' `*tbl.add(state)` reads). A builder
        // regression here is a heap overread at decode time otherwise.
        #[cfg(debug_assertions)]
        for (idx, e) in self.decode.iter().enumerate() {
            debug_assert!(
                u64::from(e.base_line) + (1u64 << e.num_bits) <= table_size as u64,
                "FSE table entry {idx} transitions past the table: base {} + 2^{} > {table_size}",
                e.base_line,
                e.num_bits,
            );
        }
        Ok(())
    }

    /// Read the accuracy log and the probability table from the source and return the number of
    /// bytes read. If the size of the table is larger than the provided `max_log`, return an
    /// error.
    fn read_probabilities(&mut self, source: &[u8], max_log: u8) -> Result<usize, FSETableError> {
        self.symbol_probabilities.clear(); //just clear, we will fill a probability for each entry anyways. No need to force new allocs here

        let bits_available = source.len() * 8;
        if bits_available < 4 {
            return Err(FSETableError::GetBitsError(
                GetBitsError::NotEnoughRemainingBits {
                    requested: 4,
                    remaining: bits_available,
                },
            ));
        }
        let mut win = NCountWindow::new(source);
        self.accuracy_log = ACC_LOG_OFFSET + (win.peek(4) as u8);
        win.advance(4);
        if self.accuracy_log > max_log {
            return Err(FSETableError::AccLogTooBig {
                got: self.accuracy_log,
                max: max_log,
            });
        }
        if self.accuracy_log == 0 {
            return Err(FSETableError::AccLogIsZero);
        }

        let probability_sum = 1 << self.accuracy_log;
        let mut probability_counter = 0;

        while probability_counter < probability_sum {
            let max_remaining_value = probability_sum - probability_counter + 1;
            let bits_to_read = highest_bit_set(max_remaining_value) as usize;

            // The final symbol may legally be serialized in the short form,
            // its read looking one bit past the end of the stream before the
            // branch below unreads that bit (the window zero-pads that bit the
            // same way libzstd's reader does), so tolerate a one-bit shortfall.
            if win.bits_read() + bits_to_read > bits_available + 1 {
                return Err(FSETableError::GetBitsError(
                    GetBitsError::NotEnoughRemainingBits {
                        requested: bits_to_read,
                        remaining: bits_to_read - 1,
                    },
                ));
            }
            let unchecked_value = win.peek(bits_to_read);

            let low_threshold = ((1u32 << bits_to_read) - 1) - max_remaining_value;
            let mask = (1u32 << (bits_to_read - 1)) - 1;
            let small_value = unchecked_value & mask;

            let (value, consumed) = if small_value < low_threshold {
                (small_value, bits_to_read - 1)
            } else if unchecked_value > mask {
                (unchecked_value - low_threshold, bits_to_read)
            } else {
                (unchecked_value, bits_to_read)
            };
            win.advance(consumed);

            // Only the short form's returned lookahead may touch the zero
            // padding; if the cursor is still past the end here, a long-form
            // or mid-form read consumed padding bits: a truncated stream.
            if win.bits_read() > bits_available {
                return Err(FSETableError::GetBitsError(
                    GetBitsError::NotEnoughRemainingBits {
                        requested: bits_to_read,
                        remaining: bits_to_read - 1,
                    },
                ));
            }

            let prob = (value as i32) - 1;

            self.symbol_probabilities.push(prob);
            if prob != 0 {
                if prob > 0 {
                    probability_counter += prob as u32;
                } else {
                    // probability -1 counts as 1
                    assert_eq!(prob, -1);
                    probability_counter += 1;
                }
            } else {
                // fast skip further zero probabilities
                loop {
                    let left = bits_available - win.bits_read();
                    if left < 2 {
                        return Err(FSETableError::GetBitsError(
                            GetBitsError::NotEnoughRemainingBits {
                                requested: 2,
                                remaining: left,
                            },
                        ));
                    }
                    let skip_amount = win.peek(2) as usize;
                    win.advance(2);

                    self.symbol_probabilities
                        .resize(self.symbol_probabilities.len() + skip_amount, 0);
                    if skip_amount != 3 {
                        break;
                    }
                }
            }
        }

        // Unreachable in practice: the loop above only exits once the
        // counter reaches the sum (every read value is bounded by the
        // remaining mass), so this only fires if that bound regresses. It
        // mirrors libzstd's post-loop `remaining != 1` corruption check,
        // which is reachable in C because its loop breaks on the symbol
        // cap while this port keeps reading instead.
        if probability_counter != probability_sum {
            return Err(FSETableError::ProbabilityCounterMismatch {
                got: probability_counter,
                expected_sum: probability_sum,
                symbol_probabilities: self.symbol_probabilities.clone(),
            });
        }
        if self.symbol_probabilities.len() > self.max_symbol as usize + 1 {
            return Err(FSETableError::TooManySymbols {
                got: self.symbol_probabilities.len(),
            });
        }

        let bytes_read = if win.bits_read().is_multiple_of(8) {
            win.bits_read() / 8
        } else {
            (win.bits_read() / 8) + 1
        };

        Ok(bytes_read)
    }
}

/// Forward window over one NCount description, the shape of libzstd's
/// `FSE_readNCount_body` reader: the next bits always start at the window's
/// low bit, crossing a byte boundary refills it, and bits past the end of the
/// description read as zeros (see `read_probabilities` on the one-bit
/// tolerance that relies on).
struct NCountWindow<'s> {
    source: &'s [u8],
    /// Byte offset the window was loaded from.
    ip: usize,
    /// Bits already consumed inside `ip`.
    bit: usize,
    win: u64,
}

impl<'s> NCountWindow<'s> {
    fn new(source: &'s [u8]) -> Self {
        Self {
            source,
            ip: 0,
            bit: 0,
            win: load_window(source, 0),
        }
    }

    /// The next `n` bits, zero padded past the end of the description.
    #[inline]
    fn peek(&self, n: usize) -> u32 {
        (self.win & ((1u64 << n) - 1)) as u32
    }

    #[inline]
    fn advance(&mut self, n: usize) {
        self.win >>= n;
        self.bit += n;
        if self.bit >= 8 {
            self.ip += self.bit / 8;
            self.bit %= 8;
            self.win = load_window(self.source, self.ip) >> self.bit;
        }
    }

    fn bits_read(&self) -> usize {
        self.ip * 8 + self.bit
    }
}

/// Little-endian 8-byte window at `byte`, zero padded past the end.
#[inline]
fn load_window(source: &[u8], byte: usize) -> u64 {
    let mut buf = [0u8; 8];
    let len = source.len().saturating_sub(byte).min(8);
    buf[..len].copy_from_slice(&source[byte..byte + len]);
    u64::from_le_bytes(buf)
}

/// A single entry in an FSE table.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// This value is used as an offset value, and it is added
    /// to a value read from the stream to determine the next state value.
    pub base_line: u32,
    /// How many bits should be read from the stream when decoding this entry.
    pub num_bits: u8,
    /// The byte that should be put in the decode output when encountering this state.
    pub symbol: u8,
}

fn highest_bit_set(x: u32) -> u32 {
    assert!(x > 0);
    u32::BITS - x.leading_zeros()
}

// utility functions for building the decoding table from probabilities
/// Calculate the position of the next entry of the table given the current
/// position and size of the table.
pub(crate) fn next_position(mut p: usize, table_size: usize) -> usize {
    p += (table_size >> 1) + (table_size >> 3) + 3;
    p &= table_size - 1;
    p
}

/// Per-symbol constants to map an occurrence count (the n-th slot the symbol was
/// spread to) to its (baseline, num_bits) pair:
/// `count < num_double` → `base_d + count * stride_d` reading `nb_d` bits,
/// otherwise → `base_s + count * stride_s` reading `nb_s` bits.
/// `base_s` is stored wrapping-negated so both paths are a plain multiply-add.
#[derive(Clone, Copy, Debug)]
struct SymbolSpreadInfo {
    num_double: u32,
    base_d: u32,
    stride_d: u32,
    base_s: u32,
    stride_s: u32,
    nb_d: u8,
    nb_s: u8,
}

impl SymbolSpreadInfo {
    const DEFAULT: SymbolSpreadInfo = SymbolSpreadInfo {
        num_double: 0,
        base_d: 0,
        stride_d: 0,
        base_s: 0,
        stride_s: 0,
        nb_d: 0,
        nb_s: 0,
    };

    /// A `-1` symbol owns exactly one state, in the table's top slice, and reads
    /// the whole accuracy log: the baseline pair the spread places for it,
    /// expressed so the single-occurrence counter path yields it.
    const fn low_prob(accuracy_log: u8) -> SymbolSpreadInfo {
        SymbolSpreadInfo {
            nb_d: accuracy_log,
            nb_s: accuracy_log,
            ..SymbolSpreadInfo::DEFAULT
        }
    }
}

/// Precompute the spread constants for one symbol with `num_states_symbol > 0`
/// occurrences in a table of `num_states_total` states.
fn calc_symbol_spread_info(num_states_total: u32, num_states_symbol: u32) -> SymbolSpreadInfo {
    debug_assert!(num_states_symbol > 0);
    let num_state_slices = if 1 << (highest_bit_set(num_states_symbol) - 1) == num_states_symbol {
        num_states_symbol
    } else {
        1 << (highest_bit_set(num_states_symbol))
    }; //always power of two

    let num_double_width_state_slices = num_state_slices - num_states_symbol; //leftovers to the power of two need to be distributed
    let num_single_width_state_slices = num_states_symbol - num_double_width_state_slices; //these will not receive a double width slice of states
    // num_state_slices is a power of two by construction (a pow2 symbol
    // count rounds to itself, any other rounds up), so the slice width is a
    // shift; the division held 7.8% of the FSE table build's samples in the
    // dll100 decode attribution.
    let slice_width = num_states_total >> num_state_slices.trailing_zeros(); //size of a single width slice of states
    let nb_s = (highest_bit_set(slice_width) - 1) as u8; //number of bits needed to read for one slice

    SymbolSpreadInfo {
        num_double: num_double_width_state_slices,
        base_d: num_single_width_state_slices * slice_width,
        stride_d: slice_width * 2,
        base_s: (num_double_width_state_slices * slice_width).wrapping_neg(),
        stride_s: slice_width,
        nb_d: nb_s + 1,
        nb_s,
    }
}

/// `(base_line, num_bits)` of the occurrence behind a symbol's running FSE
/// state in a table of `1 << accuracy_log` states, the reference's per-slot
/// form (`ZSTD_buildFSETable`): the running state `prob + count` fixes both
/// fields through one `highest_bit_set`, with no per-symbol constants to
/// hoist. A `-1` probability owns one state, running state 1. Equivalent to
/// the `calc_symbol_spread_info` constants `occurrence` reads, pinned by
/// test.
pub(crate) fn occurrence_from_state(state: u32, accuracy_log: u8) -> (u32, u8) {
    debug_assert!(state > 0);
    // The running state stays inside prob..2*prob, so at most one bit above
    // the accuracy log is set and both fields fall inside the table.
    let nb_bits = accuracy_log + 1 - highest_bit_set(state) as u8;
    let base_line = (state << nb_bits) - (1u32 << accuracy_log);
    (base_line, nb_bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slice width is derived as a shift over the power-of-two slice
    /// count; pin every spread constant against a plain-division reference
    /// for all (table size, probability) pairs the decoder can meet.
    #[test]
    fn spread_info_matches_division_reference() {
        for &total in &[16u32, 32, 64, 128, 256, 512] {
            for prob in 1..=total {
                let info = calc_symbol_spread_info(total, prob);
                let slices = if 1 << (highest_bit_set(prob) - 1) == prob {
                    prob
                } else {
                    1 << highest_bit_set(prob)
                };
                let slice_width = total / slices;
                let num_double = slices - prob;
                let num_single = prob - num_double;
                assert_eq!(info.num_double, num_double, "{total}/{prob}");
                assert_eq!(info.base_d, num_single * slice_width, "{total}/{prob}");
                assert_eq!(info.stride_d, slice_width * 2, "{total}/{prob}");
                assert_eq!(info.base_s, (num_double * slice_width).wrapping_neg());
                assert_eq!(info.stride_s, slice_width, "{total}/{prob}");
                assert_eq!(info.nb_s as u32, highest_bit_set(slice_width) - 1);
                assert_eq!(info.nb_d, info.nb_s + 1);
            }
        }
    }

    /// `reset` leaves `symbol_info` (fill scratch) behind on purpose: every
    /// rebuild rewrites the live symbol range before any read. Pin that
    /// promise — a table reused across shrinking and growing distributions
    /// through `build_from_probabilities` must produce exactly the entries of
    /// a fresh build. The wire `read_description` path carries no fill scratch
    /// anymore (the packed build derives from the distribution); its reuse
    /// safety is pinned by `packed_table_survives_table_reuse`.
    #[test]
    fn reused_table_matches_fresh_builds_across_distributions() {
        // All sum to 64 (accuracy log 6); zero-probability gaps keep the
        // live range shorter than the previous table's.
        let long = [0i32, 0, -1, 3, 2, 2, 0, 0, 10, 15, 0, 31];
        let short = [0, 33, 0, 31];
        let other = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 9];

        let mut reused = FSETable::new(255);
        for probs in [&long[..], &short[..], &other[..], &short[..]] {
            reused.reset();
            reused.build_from_probabilities(6, probs).unwrap();
            let mut fresh = FSETable::new(255);
            fresh.build_from_probabilities(6, probs).unwrap();
            assert_eq!(reused.decode, fresh.decode);
            assert_eq!(reused.occurrence(0, 0), fresh.occurrence(0, 0));
        }

        // Same reuse through the serialized wire form: the packed sequence
        // tables read descriptions into pooled tables frame after frame, and
        // the distribution this leaves behind is the whole state that side
        // keeps.
        let wire = |probs: &[i32]| {
            let mut writer = crate::bit_io::BitWriter::new();
            crate::fse::fse_encoder::write_ncount(probs, 6, &mut writer);
            writer.dump()
        };
        for probs in [&long[..], &short[..]] {
            let bytes = wire(probs);
            let mut fresh = FSETable::new(255);
            fresh.read_description(&bytes, 9).unwrap();
            reused.reset();
            reused.read_description(&bytes, 9).unwrap();
            assert_eq!(reused.accuracy_log, fresh.accuracy_log);
            assert_eq!(reused.symbol_probabilities, fresh.symbol_probabilities);
        }
    }

    /// `occurrence_from_state` and the `calc_symbol_spread_info` constants
    /// `occurrence` reads are two derivations of the same (baseline, num_bits)
    /// pair — the packed sequence tables use the former, the `Entry` view the
    /// latter. Pin them equal over every (table size, probability, count)
    /// triple the decoder can meet, `-1` probabilities included.
    #[test]
    fn occurrence_from_state_matches_constants() {
        for &log in &[5u8, 6, 7, 8, 9] {
            let total = 1u32 << log;
            for prob in 1..=total {
                let info = calc_symbol_spread_info(total, prob);
                for count in 0..prob {
                    let want = if count < info.num_double {
                        (info.base_d + count * info.stride_d, info.nb_d)
                    } else {
                        (info.base_s.wrapping_add(count * info.stride_s), info.nb_s)
                    };
                    assert_eq!(
                        occurrence_from_state(prob + count, log),
                        want,
                        "log {log} prob {prob} count {count}"
                    );
                }
            }
            // A `-1` symbol owns one state reading the whole accuracy log.
            assert_eq!(occurrence_from_state(1, log), (0, log));
        }
    }

    /// Bit-at-a-time reference for the NCount description read: the format's
    /// rules (table-log nibble, then per-symbol `nb_bits` reads with the
    /// short-form lookahead) against a cursor that serves one bit per step and
    /// zero pads past the end. Independent of the window reader the decoder
    /// runs, so `ncount_parse_matches_bit_reference` pins the fast form.
    fn read_ncount_reference(source: &[u8], max_log: u8) -> Result<(u8, Vec<i32>), ()> {
        struct Cursor<'s> {
            src: &'s [u8],
            pos: usize,
        }

        impl Cursor<'_> {
            fn peek(&self, n: usize) -> u32 {
                let mut v = 0u32;
                for i in 0..n {
                    let p = self.pos + i;
                    if p < self.src.len() * 8 {
                        v |= u32::from((self.src[p / 8] >> (p % 8)) & 1) << i;
                    }
                }
                v
            }
        }

        if source.len() * 8 < 4 {
            return Err(());
        }
        let mut cur = Cursor {
            src: source,
            pos: 0,
        };
        let acc_log = ACC_LOG_OFFSET + cur.peek(4) as u8;
        cur.pos += 4;
        if acc_log > max_log || acc_log == 0 {
            return Err(());
        }
        let probability_sum = 1u32 << acc_log;
        let mut counter = 0u32;
        let mut probs = Vec::new();
        while counter < probability_sum {
            let max_remaining = probability_sum - counter + 1;
            let n = highest_bit_set(max_remaining) as usize;
            if cur.pos + n > source.len() * 8 + 1 {
                return Err(());
            }
            let low_threshold = ((1u32 << n) - 1) - max_remaining;
            let mask = (1u32 << (n - 1)) - 1;
            let unchecked = cur.peek(n);
            let small = unchecked & mask;
            let (value, consumed) = if small < low_threshold {
                (small, n - 1)
            } else if unchecked > mask {
                (unchecked - low_threshold, n)
            } else {
                (unchecked, n)
            };
            cur.pos += consumed;
            if cur.pos > source.len() * 8 {
                return Err(());
            }
            let prob = value as i32 - 1;
            probs.push(prob);
            if prob > 0 {
                counter += prob as u32;
            } else if prob == -1 {
                counter += 1;
            } else {
                loop {
                    if source.len() * 8 - cur.pos < 2 {
                        return Err(());
                    }
                    let skip = cur.peek(2) as usize;
                    cur.pos += 2;
                    probs.resize(probs.len() + skip, 0);
                    if skip != 3 {
                        break;
                    }
                }
            }
        }
        Ok((acc_log, probs))
    }

    /// The window reader must reproduce the reference form's outcome on every
    /// description the encoder emits and on every truncation of it: equality
    /// of the distribution and table log when the parse succeeds, and the same
    /// rejection when it fails.
    #[test]
    fn ncount_parse_matches_bit_reference() {
        let distributions: [&[i32]; 5] = [
            &[0, 0, -1, 3, 2, 2, 0, 0, 10, 15, 0, 31],
            &[0, 33, 0, 31],
            &[1, 1, 30],
            &[0, 0, 0, 0, 0, 0, 0, 0, 1, 31],
            &[0, -1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 31],
        ];
        for log in 5u8..=9 {
            let mut scaled: Vec<Vec<i32>> = Vec::new();
            for probs in distributions {
                let total: i32 = probs
                    .iter()
                    .map(|&p| {
                        if p == -1 {
                            1
                        } else {
                            p.max(0)
                        }
                    })
                    .sum();
                if total == 1 << log {
                    scaled.push(probs.to_vec());
                }
            }
            for probs in scaled {
                let mut writer = crate::bit_io::BitWriter::new();
                crate::fse::fse_encoder::write_ncount(&probs, log, &mut writer);
                let bytes = writer.dump();
                let want = read_ncount_reference(&bytes, 9).expect("reference parse");
                let mut table = FSETable::new(255);
                table.read_description(&bytes, 9).expect("window parse");
                assert_eq!(
                    (table.accuracy_log, table.symbol_probabilities.clone()),
                    want
                );

                // Every truncation, one byte in: the reader's one-bit tail
                // tolerance and its rejection point must match the reference.
                for cut in 0..bytes.len() {
                    let got = {
                        let mut t = FSETable::new(255);
                        t.read_description(&bytes[..cut], 9)
                            .map(|_| (t.accuracy_log, t.symbol_probabilities.clone()))
                    };
                    let reference = read_ncount_reference(&bytes[..cut], 9);
                    match (got, reference) {
                        (Ok(g), Ok(r)) => assert_eq!(g, r, "log {log} cut {cut}"),
                        (Ok(_), Err(())) => {
                            panic!("log {log} cut {cut}: window accepts a truncated description")
                        },
                        (Err(_), Ok(_)) => {
                            panic!("log {log} cut {cut}: window rejects a parseable description")
                        },
                        (Err(_), Err(())) => {},
                    }
                }
            }
        }
    }
}

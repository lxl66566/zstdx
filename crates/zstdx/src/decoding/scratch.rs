//! Structures that wrap around various decoders to make decoding easier.

use alloc::vec::Vec;

use super::{super::blocks::sequence_section::Sequence, decode_buffer::DecodeBuffer};
use crate::{
    blocks::sequence_section::{MAX_LITERAL_LENGTH_CODE, MAX_MATCH_LENGTH_CODE, MAX_OFFSET_CODE},
    decoding::dictionary::{Dictionary, EntropyProvenance},
    fse::FSETable,
    huff0::{CachedHuffman, HuffmanTable},
};

/// A block level decoding buffer.
pub struct DecoderScratch {
    /// The decoder used for Huffman blocks.
    pub huf: HuffmanScratch,
    /// The decoder used for FSE blocks.
    pub fse: FSEScratch,

    pub buffer: DecodeBuffer,
    pub offset_hist: [u32; 3],

    pub literals_buffer: Vec<u8>,
    pub sequences: Vec<Sequence>,
    pub block_content_buffer: Vec<u8>,
}

impl DecoderScratch {
    pub fn new(window_size: usize) -> DecoderScratch {
        DecoderScratch {
            huf: HuffmanScratch::new(),
            fse: FSEScratch::new(),
            buffer: DecodeBuffer::new(window_size),
            offset_hist: [1, 4, 8],

            block_content_buffer: Vec::new(),
            literals_buffer: Vec::new(),
            sequences: Vec::new(),
        }
    }

    pub fn reset(&mut self, window_size: usize) {
        self.offset_hist = [1, 4, 8];
        self.literals_buffer.clear();
        self.sequences.clear();
        self.block_content_buffer.clear();

        self.buffer.reset(window_size);

        self.fse.literal_lengths.reset();
        self.fse.match_lengths.reset();
        self.fse.offsets.reset();
        self.fse.ll_rle = None;
        self.fse.ml_rle = None;
        self.fse.of_rle = None;
        self.fse.ll_predefined = false;
        self.fse.ml_predefined = false;
        self.fse.of_predefined = false;
        self.fse.ll_seq_valid = false;
        self.fse.ml_seq_valid = false;
        self.fse.of_seq_valid = false;
        self.fse.ll_ready = false;
        self.fse.of_ready = false;
        self.fse.ml_ready = false;

        self.huf.table.reset();
        self.fse.ll_cache.reset_frame_state();
        self.fse.ml_cache.reset_frame_state();
        self.fse.of_cache.reset_frame_state();
    }

    pub fn init_from_dict(&mut self, dict: &Dictionary) {
        self.fse.reinit_from(&dict.fse, dict.provenance);
        self.huf.table.reinit_from(&dict.huf.table);
        self.offset_hist = dict.offset_hist;
        self.buffer.dict_content.clear();
        self.buffer
            .dict_content
            .extend_from_slice(&dict.dict_content);
    }

    #[cfg(feature = "hash")]
    pub fn set_checksum_enabled(&mut self, on: bool) {
        self.buffer.set_checksum_enabled(on);
    }
}

pub struct HuffmanScratch {
    pub table: HuffmanTable,
    /// Description-keyed cache of built Huffman decode tables, persisting
    /// across frames decoded through the same scratch.
    pub(crate) cache: HuffmanTableCache,
}

impl HuffmanScratch {
    pub fn new() -> HuffmanScratch {
        HuffmanScratch {
            table: HuffmanTable::new(),
            cache: HuffmanTableCache::new(),
        }
    }
}

impl Default for HuffmanScratch {
    fn default() -> Self {
        Self::new()
    }
}

// Deliberate design: the three FSE tables each track their own
// predefined/RLE/ready/seq-valid state as plain flags.
#[allow(clippy::struct_excessive_bools)]
pub struct FSEScratch {
    pub offsets: FSETable,
    pub of_rle: Option<u8>,
    /// True while `offsets` holds the predefined distribution, so consecutive
    /// Predefined-mode blocks can skip rebuilding it.
    pub of_predefined: bool,
    pub literal_lengths: FSETable,
    pub ll_rle: Option<u8>,
    pub ll_predefined: bool,
    pub match_lengths: FSETable,
    pub ml_rle: Option<u8>,
    pub ml_predefined: bool,
    /// Whether each stream's decoding table is established (FSE table built,
    /// RLE fake entry written, or predefined installed) — Repeat mode with
    /// none of these ever happening is rejected as uninitialized.
    pub ll_ready: bool,
    pub of_ready: bool,
    pub ml_ready: bool,
    /// Packed sequence-decoding tables for the three streams in fixed slots
    /// (LL, then ML, then OF; see `sequence_section_decoder`), so the decode
    /// loop addresses all three through one base pointer with constant
    /// offsets. The per-slot valid flags track which slots need repacking
    /// after the underlying table changed.
    pub seq_packed: Vec<u64>,
    pub ll_seq_valid: bool,
    pub ml_seq_valid: bool,
    pub of_seq_valid: bool,
    /// Per-stream description-keyed caches of packed sequence tables and
    /// the distributions their builds consumed, persisting across frames
    /// decoded through the same scratch.
    pub(crate) ll_cache: SeqTableCache,
    pub(crate) ml_cache: SeqTableCache,
    pub(crate) of_cache: SeqTableCache,
}

impl FSEScratch {
    pub fn new() -> FSEScratch {
        FSEScratch {
            offsets: FSETable::new(MAX_OFFSET_CODE),
            of_rle: None,
            of_predefined: false,
            literal_lengths: FSETable::new(MAX_LITERAL_LENGTH_CODE),
            ll_rle: None,
            ll_predefined: false,
            match_lengths: FSETable::new(MAX_MATCH_LENGTH_CODE),
            ml_rle: None,
            ml_predefined: false,
            seq_packed: alloc::vec![
                0;
                crate::decoding::sequence_section_decoder::SEQ_TABLE_SLOTS
            ],
            ll_seq_valid: false,
            ml_seq_valid: false,
            of_seq_valid: false,
            ll_ready: false,
            of_ready: false,
            ml_ready: false,
            ll_cache: SeqTableCache::new(),
            ml_cache: SeqTableCache::new(),
            of_cache: SeqTableCache::new(),
        }
    }

    pub fn reinit_from(&mut self, other: &Self, provenance: EntropyProvenance) {
        self.offsets.reinit_from(&other.offsets);
        self.literal_lengths.reinit_from(&other.literal_lengths);
        self.match_lengths.reinit_from(&other.match_lengths);
        self.of_rle = other.of_rle;
        self.ll_rle = other.ll_rle;
        self.ml_rle = other.ml_rle;
        self.of_predefined = false;
        self.ll_predefined = false;
        self.ml_predefined = false;
        self.ll_seq_valid = false;
        self.ml_seq_valid = false;
        self.of_seq_valid = false;
        // Only a formatted dictionary's parsed tables are established; a
        // raw-content dictionary leaves every stream not ready, so a first
        // block's Repeat mode is rejected instead of decoding pooled
        // residue through a one-slot pseudo table.
        let ready = provenance == EntropyProvenance::Formatted;
        self.ll_ready = ready;
        self.of_ready = ready;
        self.ml_ready = ready;
    }
}

impl Default for FSEScratch {
    fn default() -> Self {
        Self::new()
    }
}

/// Maximum description bytes a cache key holds. Every sequence and Huffman
/// description the decoder accepts fits well inside this cap; a longer
/// candidate stays on the parse path.
const CACHE_KEY_MAX: usize = 256;
/// Probe hash window. Every admitted key is at least this long, so the
/// hash covers key bytes only and the same description maps to the same
/// probe start wherever it occurs; exact stored bytes resolve collisions.
const CACHE_PROBE_PREFIX: usize = 4;
/// Shortest description key the cache admits, so the probe window fits
/// inside every stored key.
const CACHE_MIN_KEY: usize = CACHE_PROBE_PREFIX;
/// Promoted-table open-addressing slot count per table kind, and the
/// starting allocation that grows by doubling while the promoted count
/// stays above half load. A fresh frame with one or two in-frame repeats
/// pays only the small start; a full `dll100` working set reaches the cap.
const CACHE_INITIAL_SLOTS: usize = 64;
const CACHE_SLOTS: usize = 4096;
/// Promoted tables retained per kind. Covers the jsonreal and textreal
/// streams (at most 343 distinct descriptions per kind) and `dll100`'s
/// working set at every level (up to 1775 distinct descriptions per
/// kind). Promotions past the cap are dropped, so the cache stays bounded
/// and a larger stream caches only its first admitted entries.
const CACHE_MAX_LIVE: usize = 2048;
/// Seen-hash state starts at this slot count and grows to `SEEN_MAX_LIVE`
/// entries before clearing; a decoder reused over many distinct frames
/// stays bounded.
const SEEN_INITIAL_SLOTS: usize = 64;
const SEEN_MAX_LIVE: usize = 2048;

#[inline]
pub(crate) fn cache_poison_fill<T: Copy>(v: &mut Vec<T>) {
    #[cfg(debug_assertions)]
    crate::stream::encoder_core::vec_poison::fill(v);
    #[cfg(not(debug_assertions))]
    let _ = v;
}

#[inline]
pub(crate) fn cache_poison_assert<T: Copy>(v: &Vec<T>, ctx: &str) {
    #[cfg(debug_assertions)]
    crate::stream::encoder_core::vec_poison::assert(v, ctx);
    #[cfg(not(debug_assertions))]
    let _ = (v, ctx);
}

const CACHE_HASH_P1: u64 = 0x9e37_79b1_85eb_ca87;
const CACHE_HASH_P2: u64 = 0xc2b2_ae3d_27d4_eb4f;

#[inline]
fn cache_hash_word(mut h: u64, w: u64) -> u64 {
    h ^= w.wrapping_mul(CACHE_HASH_P2);
    h
}

#[inline]
fn cache_avalanche(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(CACHE_HASH_P2);
    h ^= h >> 29;
    h = h.wrapping_mul(CACHE_HASH_P1);
    h ^= h >> 32;
    if h == 0 {
        CACHE_HASH_P1
    } else {
        h
    }
}

/// Word-wise key hash: u64 words, with the tail assembled little-endian and
/// the length mixed in, then a final avalanche. Low bits drive the
/// open-addressing probe start.
#[inline(never)]
fn cache_hash(bytes: &[u8]) -> u64 {
    let mut h = 0x9e37_79b9_7f4a_7c15u64 ^ (bytes.len() as u64);
    let mut i = 0;
    while i + 8 <= bytes.len() {
        let w = u64::from_le_bytes([
            bytes[i],
            bytes[i + 1],
            bytes[i + 2],
            bytes[i + 3],
            bytes[i + 4],
            bytes[i + 5],
            bytes[i + 6],
            bytes[i + 7],
        ]);
        h = cache_hash_word(h, w)
            .rotate_left(31)
            .wrapping_mul(CACHE_HASH_P1);
        i += 8;
    }
    if i < bytes.len() {
        let rem = &bytes[i..];
        let mut w = 0u64;
        let mut shift = 0;
        for &b in rem {
            w |= u64::from(b) << shift;
            shift += 8;
        }
        h = cache_hash_word(h, w | ((rem.len() as u64) << 56))
            .rotate_left(31)
            .wrapping_mul(CACHE_HASH_P1);
    }
    cache_avalanche(h)
}

/// Probe hash over the four-byte description prefix. Admitted keys are at
/// least four bytes, so the probe input is key bytes wherever the key sits.
#[inline(never)]
fn cache_probe_hash(source: &[u8]) -> u64 {
    if source.len() < CACHE_PROBE_PREFIX {
        return cache_hash(source);
    }
    let w = u32::from_le_bytes([source[0], source[1], source[2], source[3]]) as u64;
    let h = 0x9e37_79b9_7f4a_7c15u64 ^ (CACHE_PROBE_PREFIX as u64);
    let h = cache_hash_word(h, w | ((CACHE_PROBE_PREFIX as u64) << 56))
        .rotate_left(31)
        .wrapping_mul(CACHE_HASH_P1);
    cache_avalanche(h)
}

/// Open-addressed set of description-key hashes, holding no key bytes; a
/// repeat promotes the table the current description just built. A hash
/// collision only promotes an extra table whose slot is keyed on the exact
/// description bytes, so decode semantics stay exact while single-use
/// descriptions pay no key copy.
struct SeenHashes {
    slots: Vec<u64>,
    live: usize,
}

impl SeenHashes {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            live: 0,
        }
    }

    fn alloc_slots(n: usize) -> Vec<u64> {
        alloc::vec![0u64; n]
    }

    fn grow(&mut self, new_len: usize) {
        let mut new_slots = Self::alloc_slots(new_len);
        let mask = new_len - 1;
        for &hash in &self.slots {
            if hash == 0 {
                continue;
            }
            let mut idx = hash as usize & mask;
            while new_slots[idx] != 0 {
                idx = (idx + 1) & mask;
            }
            new_slots[idx] = hash;
        }
        self.slots = new_slots;
    }

    fn clear(&mut self) {
        self.slots.fill(0);
        self.live = 0;
    }

    /// Returns true when `hash` was already recorded, false after inserting it.
    fn contains_or_insert(&mut self, hash: u64) -> bool {
        if self.slots.is_empty() {
            self.slots = Self::alloc_slots(SEEN_INITIAL_SLOTS);
        }
        let mask = self.slots.len() - 1;
        let mut idx = hash as usize & mask;
        loop {
            let cur = self.slots[idx];
            if cur == 0 {
                break;
            }
            if cur == hash {
                return true;
            }
            idx = (idx + 1) & mask;
        }
        if self.live >= SEEN_MAX_LIVE {
            self.clear();
            self.slots = Self::alloc_slots(SEEN_INITIAL_SLOTS);
            self.slots[hash as usize & (SEEN_INITIAL_SLOTS - 1)] = hash;
            self.live = 1;
            return false;
        }
        if (self.live + 1) * 10 >= self.slots.len() * 7 {
            let new_len = self.slots.len() * 2;
            self.grow(new_len);
            let mask = new_len - 1;
            idx = hash as usize & mask;
            while self.slots[idx] != 0 {
                if self.slots[idx] == hash {
                    return true;
                }
                idx = (idx + 1) & mask;
            }
        }
        self.slots[idx] = hash;
        self.live += 1;
        false
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SeqCacheHit {
    slot: usize,
    bytes_read: u32,
}

#[derive(Default)]
struct SeqCacheSlot {
    hash: u64,
    live: bool,
    key_len: u16,
    key: Vec<u8>,
    packed: Vec<u64>,
    probabilities: Vec<i32>,
    accuracy_log: u8,
}

/// Two-stage description cache for one sequence stream kind. The first sight
/// of a description records only its hash; the second builds the table and
/// promotes it; later sights restore the packed slots and distribution
/// without parsing or spreading.
pub(crate) struct SeqTableCache {
    seen: SeenHashes,
    pending_key: Vec<u8>,
    pending_hash: u64,
    pending: bool,
    slots: Vec<SeqCacheSlot>,
    live: usize,
}

impl SeqTableCache {
    pub(crate) fn new() -> Self {
        Self {
            seen: SeenHashes::new(),
            pending_key: Vec::new(),
            pending_hash: 0,
            pending: false,
            slots: Vec::new(),
            live: 0,
        }
    }

    pub(crate) fn clear_pending(&mut self) {
        self.pending = false;
    }

    /// Clear the promotion marker at a frame boundary; the seen hashes and
    /// promoted tables persist across frames.
    pub(crate) fn reset_frame_state(&mut self) {
        self.pending = false;
    }

    #[inline(never)]
    pub(crate) fn lookup(&mut self, source: &[u8]) -> Option<SeqCacheHit> {
        self.pending = false;
        if self.slots.is_empty() {
            return None;
        }
        let hash = cache_probe_hash(source);
        let mask = self.slots.len() - 1;
        let mut idx = hash as usize & mask;
        for _ in 0..self.slots.len() {
            let slot = &self.slots[idx];
            if !slot.live {
                return None;
            }
            if slot.hash == hash {
                let n = slot.key_len as usize;
                if source.len() >= n && slot.key.as_slice() == &source[..n] {
                    return Some(SeqCacheHit {
                        slot: idx,
                        bytes_read: n as u32,
                    });
                }
            }
            idx = (idx + 1) & mask;
        }
        None
    }

    /// Restore the cached distribution and packed slot region; returns the
    /// description bytes consumed.
    #[inline(never)]
    pub(crate) fn restore(
        &self,
        hit: SeqCacheHit,
        table: &mut FSETable,
        packed_slot: &mut [u64],
    ) -> u32 {
        let slot = &self.slots[hit.slot];
        debug_assert!(slot.live);
        cache_poison_assert(&slot.key, "seq table cache key");
        cache_poison_assert(&slot.packed, "seq table cache packed");
        cache_poison_assert(&slot.probabilities, "seq table cache probabilities");
        let table_size = 1usize << slot.accuracy_log;
        debug_assert_eq!(slot.packed.len(), table_size);
        debug_assert!(table_size <= packed_slot.len());
        packed_slot[..table_size].copy_from_slice(&slot.packed);
        table.symbol_probabilities.clear();
        table
            .symbol_probabilities
            .extend_from_slice(&slot.probabilities);
        table.accuracy_log = slot.accuracy_log;
        hit.bytes_read
    }

    /// Record a successfully parsed description; a repeated key marks the
    /// table for promotion once `pack_tables` has built its packed slots.
    #[inline(never)]
    pub(crate) fn record(&mut self, source: &[u8], bytes_read: usize) {
        self.pending = false;
        if !(CACHE_MIN_KEY..=CACHE_KEY_MAX).contains(&bytes_read) || bytes_read > source.len() {
            return;
        }
        let key = &source[..bytes_read];
        if !self.seen.contains_or_insert(cache_hash(key)) {
            return;
        }
        cache_poison_assert(&self.pending_key, "seq table cache pending key");
        self.pending_key.clear();
        self.pending_key.extend_from_slice(key);
        cache_poison_fill(&mut self.pending_key);
        self.pending_hash = cache_probe_hash(source);
        self.pending = true;
    }

    #[inline(never)]
    fn grow_slots(&mut self, new_len: usize) {
        let mut new_slots = Vec::with_capacity(new_len);
        for _ in 0..new_len {
            new_slots.push(SeqCacheSlot::default());
        }
        let mask = new_len - 1;
        for slot in core::mem::take(&mut self.slots) {
            if !slot.live {
                continue;
            }
            let mut idx = slot.hash as usize & mask;
            while new_slots[idx].live {
                idx = (idx + 1) & mask;
            }
            new_slots[idx] = slot;
        }
        self.slots = new_slots;
    }

    #[inline(never)]
    pub(crate) fn promote(&mut self, table: &FSETable, packed_slot: &[u64]) {
        if !self.pending {
            return;
        }
        self.pending = false;
        cache_poison_assert(&self.pending_key, "seq table cache pending key");
        if self.live >= CACHE_MAX_LIVE {
            return;
        }
        let table_size = 1usize << table.accuracy_log;
        debug_assert!(table_size <= packed_slot.len());
        let target_slots = if self.slots.is_empty() {
            CACHE_INITIAL_SLOTS
        } else if (self.live + 1) * 2 > self.slots.len() {
            self.slots.len() * 2
        } else {
            self.slots.len()
        };
        if target_slots != self.slots.len() {
            self.grow_slots(target_slots);
        }
        let hash = self.pending_hash;
        let mask = self.slots.len() - 1;
        let key = &self.pending_key;
        let slots = &mut self.slots;
        let mut idx = hash as usize & mask;
        loop {
            let slot = &mut slots[idx];
            if !slot.live {
                slot.hash = hash;
                slot.key_len = key.len() as u16;
                slot.key.clear();
                slot.key.extend_from_slice(key);
                cache_poison_fill(&mut slot.key);
                slot.packed.clear();
                slot.packed.extend_from_slice(&packed_slot[..table_size]);
                cache_poison_fill(&mut slot.packed);
                slot.probabilities.clear();
                slot.probabilities
                    .extend_from_slice(&table.symbol_probabilities);
                cache_poison_fill(&mut slot.probabilities);
                slot.accuracy_log = table.accuracy_log;
                slot.live = true;
                self.live += 1;
                return;
            }
            if slot.hash == hash && slot.key.as_slice() == key {
                return;
            }
            idx = (idx + 1) & mask;
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct HuffmanCacheHit {
    slot: usize,
    bytes_read: u32,
}

#[derive(Default)]
struct HuffmanCacheSlot {
    hash: u64,
    live: bool,
    use_x2: bool,
    key_len: u16,
    key: Vec<u8>,
    payload: CachedHuffman,
}

/// Two-stage description cache for Huffman decode tables, keyed by the exact
/// description bytes plus the cost model's X1/X2 selection.
pub(crate) struct HuffmanTableCache {
    seen: SeenHashes,
    slots: Vec<HuffmanCacheSlot>,
    live: usize,
}

impl HuffmanTableCache {
    pub(crate) fn new() -> Self {
        Self {
            seen: SeenHashes::new(),
            slots: Vec::new(),
            live: 0,
        }
    }

    #[inline(never)]
    pub(crate) fn lookup(&self, source: &[u8], use_x2: bool) -> Option<HuffmanCacheHit> {
        if self.slots.is_empty() {
            return None;
        }
        let hash = cache_probe_hash(source);
        let mask = self.slots.len() - 1;
        let mut idx = hash as usize & mask;
        for _ in 0..self.slots.len() {
            let slot = &self.slots[idx];
            if !slot.live {
                return None;
            }
            if slot.hash == hash && slot.use_x2 == use_x2 {
                let n = slot.key_len as usize;
                if source.len() >= n && slot.key.as_slice() == &source[..n] {
                    return Some(HuffmanCacheHit {
                        slot: idx,
                        bytes_read: n as u32,
                    });
                }
            }
            idx = (idx + 1) & mask;
        }
        None
    }

    #[inline(never)]
    pub(crate) fn restore(&self, hit: HuffmanCacheHit, table: &mut HuffmanTable) -> u32 {
        let slot = &self.slots[hit.slot];
        debug_assert!(slot.live);
        cache_poison_assert(&slot.key, "huffman table cache key");
        table.restore_cached(&slot.payload, "huffman table cache payload");
        hit.bytes_read
    }

    #[inline(never)]
    fn grow_slots(&mut self, new_len: usize) {
        let mut new_slots = Vec::with_capacity(new_len);
        for _ in 0..new_len {
            new_slots.push(HuffmanCacheSlot::default());
        }
        let mask = new_len - 1;
        for slot in core::mem::take(&mut self.slots) {
            if !slot.live {
                continue;
            }
            let mut idx = slot.hash as usize & mask;
            while new_slots[idx].live {
                idx = (idx + 1) & mask;
            }
            new_slots[idx] = slot;
        }
        self.slots = new_slots;
    }

    /// Record a built table: first sight only stores the key, a repeated key
    /// promotes the built table into the cache.
    #[inline(never)]
    pub(crate) fn record_and_promote(
        &mut self,
        source: &[u8],
        bytes_read: usize,
        use_x2: bool,
        table: &HuffmanTable,
    ) {
        if !(CACHE_MIN_KEY..=CACHE_KEY_MAX).contains(&bytes_read) || bytes_read > source.len() {
            return;
        }
        let key = &source[..bytes_read];
        if !self.seen.contains_or_insert(cache_hash(key)) {
            return;
        }
        if self.live >= CACHE_MAX_LIVE {
            return;
        }
        let target_slots = if self.slots.is_empty() {
            CACHE_INITIAL_SLOTS
        } else if (self.live + 1) * 2 > self.slots.len() {
            self.slots.len() * 2
        } else {
            self.slots.len()
        };
        if target_slots != self.slots.len() {
            self.grow_slots(target_slots);
        }
        let hash = cache_probe_hash(source);
        let mask = self.slots.len() - 1;
        let slots = &mut self.slots;
        let mut idx = hash as usize & mask;
        loop {
            let slot = &mut slots[idx];
            if !slot.live {
                slot.hash = hash;
                slot.use_x2 = use_x2;
                slot.key_len = key.len() as u16;
                slot.key.clear();
                slot.key.extend_from_slice(key);
                cache_poison_fill(&mut slot.key);
                table.snapshot_cached(&mut slot.payload, "huffman table cache payload");
                slot.live = true;
                self.live += 1;
                return;
            }
            if slot.hash == hash && slot.use_x2 == use_x2 && slot.key.as_slice() == key {
                return;
            }
            idx = (idx + 1) & mask;
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::{bit_io::BitWriter, fse::fse_encoder::write_ncount, huff0::HuffmanTable};

    fn ncount(probs: &[i32], acc_log: u8) -> Vec<u8> {
        let mut writer = BitWriter::new();
        write_ncount(probs, acc_log, &mut writer);
        writer.dump()
    }

    #[test]
    fn seq_cache_promotes_then_serves_exact_keys() {
        let bytes = ncount(&[1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 28], 6);
        let mut cache = SeqTableCache::new();
        let mut table = FSETable::new(255);
        assert!(cache.lookup(&bytes).is_none());
        let used = table.read_description(&bytes, 12).unwrap();
        assert_eq!(used, bytes.len());
        cache.record(&bytes, used);
        // First sight only records the key; the second sight promotes.
        assert!(cache.lookup(&bytes).is_none());
        cache.record(&bytes, used);
        let packed: Vec<u64> = (0..512).collect();
        cache.promote(&table, &packed);
        let hit = cache.lookup(&bytes).expect("promoted key hits");
        let mut restored_table = FSETable::new(255);
        let mut restored_packed = vec![u64::MAX; 512];
        let consumed = cache.restore(hit, &mut restored_table, &mut restored_packed);
        assert_eq!(consumed as usize, used);
        let table_size = 1 << table.accuracy_log;
        assert_eq!(&restored_packed[..table_size], &packed[..table_size]);
        // Entries past the table size are unreachable; restore leaves them.
        assert!(restored_packed[table_size..].iter().all(|&v| v == u64::MAX));
        assert_eq!(restored_table.accuracy_log, table.accuracy_log);
        assert_eq!(
            restored_table.symbol_probabilities,
            table.symbol_probabilities
        );
        assert!(cache.lookup(&bytes[..bytes.len() - 1]).is_none());
        let mut different = bytes.clone();
        different[1] ^= 0xff;
        assert!(cache.lookup(&different).is_none());
        cache.clear_pending();
    }

    #[test]
    fn huffman_cache_promotes_then_restores_by_selection() {
        // Direct weights [2, 2, 1, 1, 1] with the inferred last weight 1:
        // a complete six-symbol tree whose key is four bytes.
        let bytes = [0x84u8, 0x22, 0x11, 0x10];
        let mut cache = HuffmanTableCache::new();
        let mut table = HuffmanTable::new();
        assert!(cache.lookup(&bytes, false).is_none());
        let used = table.build_decoder_selected(&bytes, false).unwrap();
        cache.record_and_promote(&bytes, used as usize, false, &table);
        // First sight only records the key; repeat it to promote.
        assert!(cache.lookup(&bytes, false).is_none());
        cache.record_and_promote(&bytes, used as usize, false, &table);
        let hit = cache.lookup(&bytes, false).expect("promoted key hits");
        let mut restored = HuffmanTable::new();
        let consumed = cache.restore(hit, &mut restored);
        assert_eq!(consumed, used);
        assert_eq!(restored.packed_table(), table.packed_table());
        assert_eq!(restored.x2_table(), table.x2_table());
        assert_eq!(restored.weights(), table.weights());
        assert_eq!(restored.code_lengths(), table.code_lengths());
        assert_eq!(restored.flat_len(), table.flat_len());
        assert!(cache.lookup(&bytes, true).is_none());
        assert!(cache.lookup(&bytes[..1], false).is_none());
    }

    #[test]
    fn repeated_frame_decode_hits_cached_tables_byte_identical() {
        use crate::{Level, decoding::FrameDecoder};

        let raw: Vec<u8> = (0..320usize * 1024)
            .map(|i| ((i * 31 + i / 7) % 251) as u8)
            .collect();
        let comp = crate::bulk::compress(&raw, Level::Fast);
        let mut dec = FrameDecoder::new();
        let mut out = vec![0u8; raw.len()];
        for _ in 0..4 {
            let n = dec.decode_all(&comp, &mut out).unwrap();
            assert_eq!(n, raw.len());
            assert_eq!(out, raw);
        }
        // A different frame through the same decoder must not alias any
        // cached key.
        let other: Vec<u8> = raw.iter().map(|b| b.wrapping_mul(3)).collect();
        let other_comp = crate::bulk::compress(&other, Level::Fast);
        let mut other_out = vec![0u8; other.len()];
        let n = dec.decode_all(&other_comp, &mut other_out).unwrap();
        assert_eq!(n, other.len());
        assert_eq!(other_out, other);
    }

    #[test]
    fn seen_hashes_grow_and_reset_under_load() {
        let mut seen = SeenHashes::new();
        for i in 0..(SEEN_MAX_LIVE + 128) {
            let hash = cache_hash(&i.to_le_bytes());
            assert!(!seen.contains_or_insert(hash));
            assert!(seen.contains_or_insert(hash));
        }
        assert!(seen.live <= SEEN_MAX_LIVE);
        assert!(seen.slots.len() <= 2 * SEEN_MAX_LIVE);
        // A fresh hash stays findable after the reset boundary.
        let fresh = cache_hash(&u32::MAX.to_le_bytes());
        assert!(!seen.contains_or_insert(fresh));
        assert!(seen.contains_or_insert(fresh));
    }
}

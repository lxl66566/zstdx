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
        self.huf.cache.reset_frame_state();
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
/// Prefix window hashed before the description length is known. A cache
/// slot only indexes with this hint; every candidate is checked against the
/// exact stored description bytes.
const CACHE_HASH_PREFIX: usize = 64;
/// Promoted-table open-addressing slot count per table kind.
const CACHE_SLOTS: usize = 1024;
/// Promoted tables retained per kind. Covers every jsonreal and textreal
/// stream (at most 343 distinct descriptions per kind); a frame with more
/// distinct descriptions per kind is marked oversized for the frame and
/// stays uncached, so larger streams never promote a partial set.
const CACHE_MAX_LIVE: usize = 384;
/// Seen-key state starts at this slot count and grows to `SEEN_MAX_LIVE`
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

fn cache_hash(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn cache_prefix_hash(source: &[u8]) -> u64 {
    cache_hash(&source[..source.len().min(CACHE_HASH_PREFIX)])
}

/// Open-addressed set of description keys seen once, storing only the key
/// bytes; a second sight promotes the built table into the cache proper.
/// Keyed on the exact description bytes, so a collision falls through to the
/// byte comparison and never changes decode semantics.
struct SeenKeys {
    slots: Vec<SeenSlot>,
    live: usize,
    arena: Vec<u8>,
}

#[derive(Clone, Copy, Default)]
struct SeenSlot {
    hash: u64,
    off: u32,
    len: u16,
}

impl SeenKeys {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            live: 0,
            arena: Vec::new(),
        }
    }

    fn alloc_slots(n: usize) -> Vec<SeenSlot> {
        let mut slots = Vec::with_capacity(n);
        slots.resize(n, SeenSlot::default());
        slots
    }

    fn grow_or_reset(&mut self) {
        if self.live >= SEEN_MAX_LIVE || self.slots.len() >= 2 * SEEN_MAX_LIVE {
            self.clear();
            self.slots = Self::alloc_slots(SEEN_INITIAL_SLOTS);
            return;
        }
        let new_len = if self.slots.is_empty() {
            SEEN_INITIAL_SLOTS
        } else {
            self.slots.len() * 2
        };
        let mut new_slots = Self::alloc_slots(new_len);
        let mask = new_len - 1;
        for slot in &self.slots {
            if slot.len == 0 {
                continue;
            }
            let mut idx = slot.hash as usize & mask;
            while new_slots[idx].len != 0 {
                idx = (idx + 1) & mask;
            }
            new_slots[idx] = *slot;
        }
        self.slots = new_slots;
    }

    fn clear(&mut self) {
        for slot in &mut self.slots {
            *slot = SeenSlot::default();
        }
        self.live = 0;
        cache_poison_assert(&self.arena, "table cache seen arena (clear)");
        self.arena.clear();
        cache_poison_fill(&mut self.arena);
    }

    /// Returns true when `key` was already recorded, false after inserting it.
    fn contains_or_insert(&mut self, key: &[u8]) -> bool {
        if key.is_empty() || key.len() > CACHE_KEY_MAX {
            return false;
        }
        cache_poison_assert(&self.arena, "table cache seen arena");
        if self.slots.is_empty() {
            self.slots = Self::alloc_slots(SEEN_INITIAL_SLOTS);
        }
        let hash = cache_hash(key);
        let mask = self.slots.len() - 1;
        let mut idx = hash as usize & mask;
        loop {
            let slot = self.slots[idx];
            if slot.len == 0 {
                break;
            }
            if slot.hash == hash {
                let start = slot.off as usize;
                let end = start + slot.len as usize;
                if self.arena.get(start..end) == Some(key) {
                    return true;
                }
            }
            idx = (idx + 1) & mask;
        }
        if (self.live + 1) * 10 >= self.slots.len() * 7 {
            self.grow_or_reset();
        }
        let mask = self.slots.len() - 1;
        let mut idx = hash as usize & mask;
        loop {
            if self.slots[idx].len == 0 {
                break;
            }
            idx = (idx + 1) & mask;
        }
        let off = self.arena.len() as u32;
        self.arena.extend_from_slice(key);
        cache_poison_fill(&mut self.arena);
        self.slots[idx] = SeenSlot {
            hash,
            off,
            len: key.len() as u16,
        };
        self.live += 1;
        false
    }
}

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
/// of a description records only its bytes; the second builds the table and
/// promotes it; later sights restore the packed slots and distribution
/// without parsing or spreading.
pub(crate) struct SeqTableCache {
    seen: SeenKeys,
    pending_key: Vec<u8>,
    pending_hash: u64,
    pending: bool,
    slots: Vec<SeqCacheSlot>,
    live: usize,
    /// Set when this frame's distinct descriptions exceed the cache's
    /// admitted working set; a kind that size stays uncached for the frame
    /// instead of promoting a partial set and faulting its payload pages.
    oversized: bool,
}

impl SeqTableCache {
    pub(crate) fn new() -> Self {
        Self {
            seen: SeenKeys::new(),
            pending_key: Vec::new(),
            pending_hash: 0,
            pending: false,
            slots: Vec::new(),
            live: 0,
            oversized: false,
        }
    }

    pub(crate) fn clear_pending(&mut self) {
        self.pending = false;
    }

    /// Clear the per-frame admission state at a frame boundary; the seen
    /// keys and promoted tables persist across frames.
    pub(crate) fn reset_frame_state(&mut self) {
        self.pending = false;
        self.oversized = false;
    }

    pub(crate) fn lookup(&mut self, source: &[u8]) -> Option<SeqCacheHit> {
        self.pending = false;
        if self.oversized || self.slots.is_empty() {
            return None;
        }
        let hash = cache_prefix_hash(source);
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
        debug_assert_eq!(slot.packed.len(), packed_slot.len());
        packed_slot.copy_from_slice(&slot.packed);
        table.symbol_probabilities.clear();
        table
            .symbol_probabilities
            .extend_from_slice(&slot.probabilities);
        table.accuracy_log = slot.accuracy_log;
        hit.bytes_read
    }

    /// Record a successfully parsed description; a repeated key marks the
    /// table for promotion once `pack_tables` has built its packed slots.
    pub(crate) fn record(&mut self, source: &[u8], bytes_read: usize) {
        self.pending = false;
        if self.oversized
            || bytes_read == 0
            || bytes_read > CACHE_KEY_MAX
            || bytes_read > source.len()
        {
            return;
        }
        let key = &source[..bytes_read];
        if !self.seen.contains_or_insert(key) {
            if self.seen.live > CACHE_MAX_LIVE {
                self.oversized = true;
                self.seen.clear();
            }
            return;
        }
        cache_poison_assert(&self.pending_key, "seq table cache pending key");
        self.pending_key.clear();
        self.pending_key.extend_from_slice(key);
        cache_poison_fill(&mut self.pending_key);
        self.pending_hash = cache_prefix_hash(source);
        self.pending = true;
    }

    pub(crate) fn promote(&mut self, table: &FSETable, packed_slot: &[u64]) {
        if !self.pending {
            return;
        }
        self.pending = false;
        cache_poison_assert(&self.pending_key, "seq table cache pending key");
        if self.slots.is_empty() {
            let mut slots = Vec::with_capacity(CACHE_SLOTS);
            for _ in 0..CACHE_SLOTS {
                slots.push(SeqCacheSlot::default());
            }
            self.slots = slots;
        }
        if self.live >= CACHE_MAX_LIVE {
            return;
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
                slot.packed.extend_from_slice(packed_slot);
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
    seen: SeenKeys,
    slots: Vec<HuffmanCacheSlot>,
    live: usize,
    oversized: bool,
}

impl HuffmanTableCache {
    pub(crate) fn new() -> Self {
        Self {
            seen: SeenKeys::new(),
            slots: Vec::new(),
            live: 0,
            oversized: false,
        }
    }

    pub(crate) fn reset_frame_state(&mut self) {
        self.oversized = false;
    }

    pub(crate) fn lookup(&self, source: &[u8], use_x2: bool) -> Option<HuffmanCacheHit> {
        if self.oversized || self.slots.is_empty() {
            return None;
        }
        let hash = cache_prefix_hash(source);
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

    pub(crate) fn restore(&self, hit: HuffmanCacheHit, table: &mut HuffmanTable) -> u32 {
        let slot = &self.slots[hit.slot];
        debug_assert!(slot.live);
        cache_poison_assert(&slot.key, "huffman table cache key");
        table.restore_cached(&slot.payload, "huffman table cache payload");
        hit.bytes_read
    }

    /// Record a built table: first sight only stores the key, a repeated key
    /// promotes the built table into the cache.
    pub(crate) fn record_and_promote(
        &mut self,
        source: &[u8],
        bytes_read: usize,
        use_x2: bool,
        table: &HuffmanTable,
    ) {
        if self.oversized
            || bytes_read == 0
            || bytes_read > CACHE_KEY_MAX
            || bytes_read > source.len()
        {
            return;
        }
        let key = &source[..bytes_read];
        if !self.seen.contains_or_insert(key) {
            if self.seen.live > CACHE_MAX_LIVE {
                self.oversized = true;
                self.seen.clear();
            }
            return;
        }
        if self.slots.is_empty() {
            let mut slots = Vec::with_capacity(CACHE_SLOTS);
            for _ in 0..CACHE_SLOTS {
                slots.push(HuffmanCacheSlot::default());
            }
            self.slots = slots;
        }
        if self.live >= CACHE_MAX_LIVE {
            return;
        }
        let hash = cache_prefix_hash(source);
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
        let mut restored_packed = vec![0u64; 512];
        let consumed = cache.restore(hit, &mut restored_table, &mut restored_packed);
        assert_eq!(consumed as usize, used);
        assert_eq!(restored_packed, packed);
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
        // Direct weights [0x81, 0x21]: one 1-bit code and the inferred
        // second symbol.
        let bytes = [0x81u8, 0x21];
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
    fn seen_keys_grow_and_reset_under_load() {
        let mut seen = SeenKeys::new();
        for i in 0..(SEEN_MAX_LIVE + 128) {
            let key = i.to_le_bytes();
            assert!(!seen.contains_or_insert(&key));
            assert!(seen.contains_or_insert(&key));
        }
        assert!(seen.slots.len() <= 2 * SEEN_MAX_LIVE);
        // A fresh key stays findable after the reset boundary.
        let fresh = u32::MAX.to_le_bytes();
        assert!(!seen.contains_or_insert(&fresh));
        assert!(seen.contains_or_insert(&fresh));
    }
}

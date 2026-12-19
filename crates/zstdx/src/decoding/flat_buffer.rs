//! Flat output buffer for streaming decode, mirroring libzstd's `outBuff`
//! generation model: blocks are decoded straight into a linear buffer and
//! handed out from it; handed-out bytes stay physically in place as match
//! history. A generation wraps when it is fully handed out and cannot fit
//! one more block (`end + blockMax > cap`, the cap being libzstd's
//! `ZSTD_decodingBufferSize_internal`); writing restarts at the generation
//! start, the virtual origin advances, and the wrapped-away previous
//! generation keeps serving as the match window until the next wrap
//! overwrites it — exactly libzstd's ring, where
//! `ZSTD_checkContinuity` rebases `virtualStart` to the previous
//! contiguous run. The per-sequence acceptance rule is thereby libzstd's
//! `offset > oLitEnd - virtualStart` corruption check: an offset is legal
//! iff it stays within the previous generation's length plus the position
//! in the current one. A declared Frame_Content_Size caps the buffer
//! (`min(fcs, window + 2*blockMax + 64)`) and disables wrapping entirely
//! while it covers the frame (`outBuffSize < frameContentSize`).
//!
//! Dictionary frames decode through this buffer too: the raw dict content
//! is prefilled as generation 0's physical prefix, so the never-wrapped
//! (first) generation reaches `dictLen + produced` — libzstd's
//! `virtualStart = dst - dictSize` — and the first wrap drops the dict
//! from the window exactly when libzstd's ring discards it as extDict.
//! The wrap threshold ignores the prefill (libzstd's ring never holds the
//! dict), so generation lengths match the C byte for byte.
//!
//! On Linux the wrapping output lives in a periodically mapped ring
//! (`mirror_ring`): the physical pages are mapped four times back to back,
//! so logical output positions advance monotonically across the ring
//! boundary and every match source at `cursor - offset` stays one plain
//! pointer subtraction. This removes the wrapped-generation branch and
//! fold from the streaming executor, which then runs the same never-wrapped
//! instantiation as bulk decode. The generation bookkeeping above is kept
//! on logical offsets, so the acceptance rule still matches libzstd's
//! generation pair exactly. One-shot decoding (strategy `All` with nothing
//! handed out mid-frame) disables wrapping and grows the plain `Vec`;
//! never-wrapping frames, windows over the ring period cap, non-Linux
//! targets and mapping failures keep the `Vec` storage with the historical
//! two-generation physical layout.

use alloc::vec::Vec;

#[cfg(target_os = "linux")]
use super::mirror_ring::{self, MirrorRing};
use crate::common::{max_block_output, streaming_buffer_cap};

/// Wildcopy overshoot the block target must absorb beyond a full block
/// (two 16-byte chunks copying past the sequence end).
pub(crate) const WILDCOPY_SLACK: usize = 32;

/// Read-only window mapping handed to the sequence executor: virtual
/// addresses are global frame positions (the dict prefill occupies
/// `[0, dictLen)`). The active generation maps `v >= origin` to the
/// physical offset `v - origin`, the wrapped-away previous generation maps
/// `prev_origin <= v < origin` to `prev_phys_base + (v - prev_origin)`
/// (bounded by its physical end). Anything below `prev_origin` is out of
/// window.
#[derive(Clone, Copy)]
pub(crate) struct FlatView {
    pub origin: usize,
    pub prev_origin: usize,
    /// Physical offset of the previous generation's first byte (0 except
    /// right after the dict-prefilled first generation, whose output sits
    /// above the prefill at physical `dictLen`).
    pub prev_phys_base: usize,
    /// Run length of the previous generation (`origin - prev_origin`); its
    /// bytes sit at `[prev_phys_base, prev_phys_base + seg_a_end)` and its
    /// virtual span is `[prev_origin, origin)`. Its low bytes may already
    /// be overwritten by the active generation's writes.
    pub seg_a_end: usize,
    pub out_len: usize,
}

impl FlatView {
    /// One-shot mapping: the whole decode target is one contiguous
    /// generation and the full history is addressable.
    pub fn one_shot(out_len: usize) -> Self {
        FlatView {
            origin: 0,
            prev_origin: 0,
            prev_phys_base: 0,
            seg_a_end: out_len,
            out_len,
        }
    }
}

enum Storage {
    /// Linux mirrored ring: logical positions are addressed through the
    /// periodic mapping; `origin` and `end` stay logical generation
    /// offsets.
    #[cfg(target_os = "linux")]
    Ring(MirrorRing),
    /// Portable linear buffer with the historical two-generation physical
    /// layout. Used for never-wrapping frames and as the mapping fallback.
    Vec(Vec<u8>),
}

pub(crate) struct FlatOut {
    storage: Storage,
    /// Virtual origin of the active generation (== total bytes produced at
    /// the last wrap, dict prefill included). Virtual addresses stay
    /// globally monotonic because sequence offsets are global distances.
    origin: usize,
    /// Virtual origin of the previous generation, i.e. of the history that
    /// still serves as the match window after a wrap.
    prev_origin: usize,
    /// Physical offset of that previous generation (`dict_total` for the
    /// first wrap, 0 afterwards).
    prev_phys_base: usize,
    /// Run length of that previous generation (`origin - prev_origin`,
    /// the dict prefill excluded).
    seg_a_end: usize,
    /// Flush cursor: `[start, end)` within the active generation is
    /// decoded but not yet handed out.
    start: usize,
    /// Decode cursor, in the active generation's offsets (the first
    /// generation includes the dict prefill).
    end: usize,
    /// Streaming buffer cap (libzstd's outBuff size) and the frame's block
    /// maximum.
    cap: usize,
    block_max: usize,
    /// libzstd never wraps when the buffer already covers a declared
    /// Frame_Content_Size (`outBuffSize < frameContentSize` guard); such a
    /// frame decodes as one generation with the whole output as history.
    wrap_enabled: bool,
    /// Raw dict content prefilled at logical `[0, dict_prefill)`; part of
    /// the first generation's window. Cleared at the first wrap (libzstd's
    /// ring discards the dict extDict there).
    dict_prefill: usize,
    /// Total frame output produced so far (dict prefill excluded), tracked
    /// directly because migrating a ring to `Vec` rebases the cursors.
    produced: usize,
}

impl FlatOut {
    pub fn new() -> Self {
        FlatOut {
            storage: Storage::Vec(Vec::new()),
            origin: 0,
            prev_origin: 0,
            prev_phys_base: 0,
            seg_a_end: 0,
            start: 0,
            end: 0,
            cap: 0,
            block_max: 0,
            wrap_enabled: true,
            dict_prefill: 0,
            produced: 0,
        }
    }

    pub fn reset(&mut self, window: usize, fcs: Option<u64>) {
        self.reset_with_dict(window, fcs, &[]);
    }

    /// Reset for a frame whose history starts with `dict`'s raw content
    /// (libzstd's `ZSTD_refDictContent`; empty for dictionary-free frames).
    pub fn reset_with_dict(&mut self, window: usize, fcs: Option<u64>, dict: &[u8]) {
        self.recycle_storage();
        self.set_generation_chain(0, 0, 0, 0);
        self.cap = streaming_buffer_cap(window, fcs);
        self.block_max = max_block_output(window);
        self.wrap_enabled = fcs.is_none_or(|f| f > self.cap as u64);
        self.dict_prefill = dict.len();
        self.start = dict.len();
        self.end = dict.len();
        self.produced = 0;

        #[cfg(target_os = "linux")]
        if self.wrap_enabled {
            let min_period = self
                .cap
                .max(self.block_max)
                .saturating_add(dict.len())
                .saturating_add(WILDCOPY_SLACK);
            if let Some(mut ring) = MirrorRing::acquire(min_period) {
                if !dict.is_empty() {
                    ring.slice_mut(0, dict.len()).copy_from_slice(dict);
                }
                self.storage = Storage::Ring(ring);
                #[cfg(debug_assertions)]
                self.assert_invariants();
                return;
            }
        }

        match &mut self.storage {
            Storage::Vec(buf) => {
                if buf.len() < dict.len() {
                    buf.resize(dict.len(), 0);
                }
                buf[..dict.len()].copy_from_slice(dict);
            },
            #[cfg(target_os = "linux")]
            Storage::Ring(_) => unreachable!("recycle_storage leaves Vec storage"),
        }
        #[cfg(debug_assertions)]
        self.assert_invariants();
    }

    /// Return the ring mapping (if any) to the reuse slot and leave the
    /// storage as the empty `Vec` placeholder.
    fn recycle_storage(&mut self) {
        #[cfg(target_os = "linux")]
        if matches!(self.storage, Storage::Ring(_))
            && let Storage::Ring(ring) =
                core::mem::replace(&mut self.storage, Storage::Vec(Vec::new()))
        {
            let _ = mirror_ring::pool_ring(ring);
        }
    }

    /// The generation chain's single write point: the active generation's
    /// virtual origin together with the retained previous generation
    /// (`prev_origin`, `prev_phys_base`, run length). The chain identity
    /// `origin == prev_origin + seg_a_end` is checked at every transition
    /// instead of living in comments.
    #[inline]
    fn set_generation_chain(
        &mut self,
        origin: usize,
        prev_origin: usize,
        prev_phys_base: usize,
        seg_a_end: usize,
    ) {
        debug_assert_eq!(
            origin,
            prev_origin.wrapping_add(seg_a_end),
            "generation chain identity"
        );
        self.origin = origin;
        self.prev_origin = prev_origin;
        self.prev_phys_base = prev_phys_base;
        self.seg_a_end = seg_a_end;
    }

    /// Debug check of the cursor and generation invariants, run at the
    /// mutation entries (per block or per flush, never per byte): the
    /// chain identity, ordered cursors inside the buffer, and the prefill
    /// never handed out.
    #[cfg(debug_assertions)]
    fn assert_invariants(&self) {
        debug_assert_eq!(
            self.origin,
            self.prev_origin.wrapping_add(self.seg_a_end),
            "generation chain identity"
        );
        debug_assert!(self.start <= self.end);
        debug_assert!(self.start >= self.dict_prefill || self.start == 0);
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(ring) => {
                debug_assert!(self.end <= self.cap + self.dict_prefill);
                debug_assert!(ring.period() > self.cap);
            },
            Storage::Vec(buf) => {
                debug_assert!(self.end <= buf.len());
            },
        }
    }

    /// Snapshot of the virtual window mapping for the sequence executor.
    pub fn view(&self) -> FlatView {
        #[cfg(debug_assertions)]
        self.assert_invariants();
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(ring) => FlatView {
                // Logical origin zero selects the never-wrapped executor
                // instantiation; the raw ring addresses already make every
                // in-window source a linear subtraction. `prev_origin` is
                // kept for the seq_dump absolute-position offset.
                origin: 0,
                prev_origin: self.prev_origin,
                prev_phys_base: 0,
                seg_a_end: 0,
                out_len: ring.period(),
            },
            Storage::Vec(buf) => FlatView {
                origin: self.origin,
                prev_origin: self.prev_origin,
                prev_phys_base: self.prev_phys_base,
                seg_a_end: self.seg_a_end,
                out_len: buf.len(),
            },
        }
    }

    /// Virtual base the executor subtracts from its output pointer to get
    /// the reach floor: the generation-pair reach is this base plus the
    /// block offset. Ring storage uses `seg_a_end + end` (previous
    /// generation length plus active offset); the two-generation `Vec`
    /// storage uses `origin + end`, the absolute virtual block start the
    /// wrapped instantiation expects.
    pub fn exec_base(&self) -> usize {
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(_) => (self.origin.wrapping_sub(self.prev_origin)).wrapping_add(self.end),
            Storage::Vec(_) => self.origin.wrapping_add(self.end),
        }
    }

    /// Total bytes produced in the frame so far.
    pub fn produced(&self) -> usize {
        self.produced
    }

    /// Make room for one more block (checked entry; the room logic is
    /// [`Self::ensure_block_space_inner`]). On a `true` return the block
    /// target holds at least `block_max + WILDCOPY_SLACK` bytes beyond the
    /// cursor — the HEADROOM chain's producer promise, asserted here so a
    /// regression fails at the boundary instead of surfacing as an
    /// executor overread.
    #[inline]
    pub fn ensure_block_space(&mut self, force: bool) -> bool {
        let ok = self.ensure_block_space_inner(force);
        #[cfg(debug_assertions)]
        if ok {
            match &self.storage {
                #[cfg(target_os = "linux")]
                Storage::Ring(_) => {
                    debug_assert!(self.end + self.block_max <= self.cap + self.dict_prefill);
                },
                Storage::Vec(buf) => {
                    debug_assert!(
                        buf.len() >= self.end + self.block_max + WILDCOPY_SLACK,
                        "true return must guarantee the block target plus wildcopy slack"
                    );
                },
            }
            self.assert_invariants();
        }
        ok
    }

    /// Make room for one more block. Returns false when the caller must
    /// first hand out the pending bytes (`start < end`); in that case no
    /// header should have been consumed from the source yet.
    ///
    /// The wrap fires at libzstd's exact threshold: a fully handed-out
    /// generation plus one block max over the cap. With `force`, used by
    /// the All strategy (which decodes every block before the caller
    /// reads), the buffer grows past the steady-state size instead of
    /// wrapping; a ring-backed buffer first migrates to linear storage.
    fn ensure_block_space_inner(&mut self, force: bool) -> bool {
        #[cfg(debug_assertions)]
        self.assert_invariants();
        #[cfg(target_os = "linux")]
        {
            if force && matches!(self.storage, Storage::Ring(_)) {
                self.switch_to_vec();
            }
            if matches!(self.storage, Storage::Ring(_)) {
                if self.start == self.end
                    && self.wrap_enabled
                    && self.end + self.block_max > self.cap + self.dict_prefill
                {
                    self.wrap_generation();
                    return true;
                }
                // The mirrored ring always has a block of target room. A
                // pending generation still pauses at the wrap threshold so
                // the caller drains before the next generation starts.
                return self.end + self.block_max <= self.cap + self.dict_prefill;
            }
        }

        // Vector storage (never-wrapping frames, All strategy growth, and
        // the non-Linux fallback): the original two-generation layout.
        // The All strategy keeps the whole frame as one generation on every
        // target, matching the ring migration path's disabled wrapping.
        if force {
            self.wrap_enabled = false;
        }
        if self.start == self.end
            && self.wrap_enabled
            && self.end + self.block_max > self.cap + self.dict_prefill
        {
            self.wrap_generation();
        }
        let buf_len = match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(_) => unreachable!("ring handled above"),
            Storage::Vec(buf) => buf.len(),
        };
        if self.end + self.block_max + WILDCOPY_SLACK <= buf_len {
            return true;
        }
        let needed = self.cap + WILDCOPY_SLACK + self.dict_prefill;
        if buf_len < needed || force || self.start == self.end {
            let target = (2 * buf_len)
                .max(needed)
                .max(self.dict_prefill + self.block_max + WILDCOPY_SLACK);
            let buf = match &mut self.storage {
                #[cfg(target_os = "linux")]
                Storage::Ring(_) => unreachable!("ring handled above"),
                Storage::Vec(buf) => buf,
            };
            buf.resize(target, 0);
            return self.end + self.block_max + WILDCOPY_SLACK <= buf.len();
        }
        false
    }

    /// Start the next generation at the cap threshold. The previous
    /// generation's intact bytes remain the match window; the executor
    /// rejects sources below the new `prev_origin` and libzstd drops the
    /// dict extDict here.
    fn wrap_generation(&mut self) {
        debug_assert!(self.end >= self.dict_prefill);
        let origin = self.origin + self.end;
        self.set_generation_chain(
            origin,
            self.origin + self.dict_prefill,
            self.dict_prefill,
            self.end - self.dict_prefill,
        );
        self.dict_prefill = 0;
        self.start = 0;
        self.end = 0;
    }

    /// Migrate a ring-backed buffer to linear `Vec` storage at a block
    /// boundary. Used when the All strategy asks for unbounded growth.
    /// Copies the retained history (`min(reach, period)` bytes ending at
    /// the write cursor) and rebases the cursors so the executor's
    /// never-wrapped path addresses it directly.
    #[cfg(target_os = "linux")]
    fn switch_to_vec(&mut self) {
        let (pending, keep, data) = {
            let Storage::Ring(ring) = &self.storage else {
                return;
            };
            let reach = (self.origin.wrapping_sub(self.prev_origin)).wrapping_add(self.end);
            let abs_end = self.origin.wrapping_add(self.end);
            let pending = self.end - self.start;
            let keep = reach.min(ring.period());
            let abs_start = abs_end.wrapping_sub(keep);
            let mut data = alloc::vec![0u8; keep];
            ring.copy_span(abs_start, &mut data);
            (pending, keep, data)
        };
        let old = core::mem::replace(&mut self.storage, Storage::Vec(data));
        if let Storage::Ring(ring) = old {
            let _ = mirror_ring::pool_ring(ring);
        }
        self.start = keep - pending;
        self.end = keep;
        self.set_generation_chain(0, 0, 0, 0);
        self.dict_prefill = 0;
        self.wrap_enabled = false;
    }

    /// How many bytes can currently be handed out (all pending bytes; they
    /// remain in the buffer until overwritten by a later generation).
    pub fn can_flush(&self) -> usize {
        self.end - self.start
    }

    /// Copy pending bytes out. Returns the number of bytes written.
    pub fn flush_to(&mut self, target: &mut [u8]) -> usize {
        let amount = target.len().min(self.end - self.start);
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(ring) => {
                ring.copy_span(self.origin + self.start, &mut target[..amount]);
            },
            Storage::Vec(buf) => {
                target[..amount].copy_from_slice(&buf[self.start..self.start + amount]);
            },
        }
        self.start += amount;
        amount
    }

    /// Take all pending bytes into a fresh Vec, advancing the flush cursor.
    pub fn take_pending(&mut self) -> Vec<u8> {
        let pending = self.end - self.start;
        let mut out = Vec::with_capacity(pending);
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(ring) => {
                out.extend_from_slice(ring.slice(self.origin + self.start, pending));
            },
            Storage::Vec(buf) => {
                out.extend_from_slice(&buf[self.start..self.end]);
            },
        }
        self.start = self.end;
        out
    }

    /// Write all pending bytes to `sink`, advancing the flush cursor.
    pub fn flush_to_writer(
        &mut self,
        mut sink: impl crate::io::Write,
    ) -> Result<usize, crate::io::Error> {
        let mut written = 0usize;
        while written < self.end - self.start {
            let start = self.start + written;
            let res = match &self.storage {
                #[cfg(target_os = "linux")]
                Storage::Ring(ring) => {
                    let remaining = self.end - start;
                    sink.write(ring.slice(self.origin + start, remaining))
                },
                Storage::Vec(buf) => sink.write(&buf[start..self.end]),
            };
            match res {
                Ok(0) => break,
                Ok(n) => written += n,
                Err(e) => {
                    self.start += written;
                    return Err(e);
                },
            }
        }
        self.start += written;
        Ok(written)
    }

    /// The slice a block may write into, starting at the decode cursor.
    pub fn block_target(&mut self) -> &mut [u8] {
        let end = self.end;
        match &mut self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(ring) => {
                let logical = self.origin + end;
                let target_len = self.block_max + WILDCOPY_SLACK;
                ring.slice_mut(logical, target_len)
            },
            Storage::Vec(buf) => &mut buf[end..],
        }
    }

    /// Advance the decode cursor after a block wrote `n` bytes. The block
    /// never straddles a logical wrap (wraps only fire in
    /// [`Self::ensure_block_space_inner`] on a fully handed-out buffer, and
    /// blocks decode into `block_target` within one generation), so `end`
    /// stays a same-generation cursor.
    pub fn advance(&mut self, n: usize) {
        self.end += n;
        self.produced += n;
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(_) => {
                debug_assert!(self.end <= self.cap + self.dict_prefill);
            },
            Storage::Vec(buf) => {
                debug_assert!(self.end <= buf.len());
            },
        }
    }

    /// The decode cursor position used for checksum spans: absolute logical
    /// position on the ring (monotonic across generations), active
    /// generation offset on the two-generation `Vec` layout.
    #[cfg(feature = "hash")]
    pub fn end_abs(&self) -> usize {
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(_) => self.origin + self.end,
            Storage::Vec(_) => self.end,
        }
    }

    /// Absolute slice for checksumming freshly decoded bytes. Both offsets
    /// must lie in the same generation (blocks never straddle a wrap).
    #[cfg(feature = "hash")]
    pub fn abs_slice(&self, a: usize, b: usize) -> &[u8] {
        debug_assert!(a <= b, "reversed checksum span");
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(ring) => ring.slice(a, b - a),
            Storage::Vec(buf) => {
                debug_assert!(b <= self.end, "range leaves the decoded cursor");
                &buf[a..b]
            },
        }
    }

    #[cfg(test)]
    pub fn origin_for_test(&self) -> usize {
        self.origin
    }

    #[cfg(test)]
    pub fn cap_for_test(&self) -> usize {
        self.cap
    }

    #[cfg(test)]
    pub fn prev_segment_for_test(&self) -> (usize, usize, usize) {
        (self.prev_origin, self.prev_phys_base, self.seg_a_end)
    }

    #[cfg(test)]
    pub fn buf_len_for_test(&self) -> usize {
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(ring) => ring.period(),
            Storage::Vec(buf) => buf.len(),
        }
    }

    #[cfg(test)]
    pub fn is_ring_for_test(&self) -> bool {
        match &self.storage {
            #[cfg(target_os = "linux")]
            Storage::Ring(_) => true,
            Storage::Vec(_) => false,
        }
    }
}

impl Drop for FlatOut {
    fn drop(&mut self) {
        self.recycle_storage();
    }
}

/// Whether the Linux ring mapping for `min_period` can be acquired on this
/// thread; test-only path selector for the alias frame's storage pin.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn ring_mapping_available(min_period: usize) -> bool {
    MirrorRing::acquire(min_period).is_some()
}

/// Drop this thread's retained ring mappings (test memory-gate release).
#[cfg(all(test, feature = "std"))]
pub(crate) fn release_window_pool_for_tests() {
    #[cfg(target_os = "linux")]
    mirror_ring::release_pool_for_tests();
}

#[cfg(test)]
mod tests {
    use super::FlatOut;
    use crate::common::{MAX_BLOCK_SIZE, max_block_output, streaming_buffer_cap};

    #[test]
    fn grows_then_wraps_without_stalling() {
        // Tiny window so wraps happen quickly (cap = 1024 + 2*1024 + 64).
        let window = 1024;
        let mut f = FlatOut::new();
        f.reset(window, None);
        let mut sink = [0u8; 4096];
        let mut total = 0usize;
        let mut given_out = 0usize;
        for i in 0..2000 {
            // Hand out fully first, as the streaming layer would.
            loop {
                let n = f.flush_to(&mut sink);
                given_out += n;
                if n == 0 {
                    break;
                }
            }
            assert!(f.ensure_block_space(false), "stuck at iteration {i}");
            let fill = (i % 7 + 1) * 100;
            f.block_target()[..fill].fill((i % 251) as u8); // i: usize
            f.advance(fill);
            total += fill;
            assert_eq!(f.produced(), total);
            assert!(given_out + f.can_flush() <= total);
        }
    }

    #[test]
    fn wrap_advances_origin_at_libzstd_threshold() {
        // The wrap fires when a fully handed-out generation cannot fit one
        // more block: end + block_max > cap, so every generation is longer
        // than cap - block_max and the first one starts at the buffer
        // bottom (cap - block_max = window + block_max + 64 minimum).
        let window = MAX_BLOCK_SIZE as usize;
        let mut f = FlatOut::new();
        f.reset(window, None);
        let cap = f.cap_for_test();
        let block = max_block_output(window);
        let mut sink = alloc::vec![0u8; 8 * window];
        for i in 0..64u8 {
            loop {
                if f.flush_to(&mut sink) == 0 {
                    break;
                }
            }
            assert!(f.ensure_block_space(false));
            let n = window / 2;
            f.block_target()[..n].fill(i);
            f.advance(n);
            if f.origin_for_test() != 0 {
                // Origin == the produced count at the wrap; the threshold
                // guarantees the generation exceeded cap - block_max, and
                // the current generation holds exactly this fill.
                assert!(f.origin_for_test() + block > cap);
                assert_eq!(f.produced(), f.origin_for_test() + n);
                return;
            }
        }
        panic!("a wrap should have happened");
    }

    #[test]
    fn wrap_fires_independent_of_buffer_size() {
        // A force-grown (oversized) buffer must wrap at the cap threshold,
        // not when the block stops fitting — libzstd's ring is always
        // exactly cap bytes, so generations delimit identically.
        let window = 1024;
        let mut f = FlatOut::new();
        f.reset(window, None);
        let cap = f.cap_for_test();
        // Decode four 1000-byte blocks without ever handing them out
        // (strategy All): force growth makes the buffer oversized.
        for _ in 0..4 {
            assert!(f.ensure_block_space(true));
            f.block_target()[..1000].fill(0x5a);
            f.advance(1000);
        }
        assert!(
            !f.is_ring_for_test() && f.buf_len_for_test() > cap + 16,
            "force growth leaves the ring for an oversized linear buffer"
        );
        assert_eq!(f.origin_for_test(), 0);
        // Hand everything out; the linear buffer keeps the whole history
        // instead of wrapping (the ring's logical generations are gone).
        let mut sink = [0u8; 8192];
        while f.flush_to(&mut sink) != 0 {}
        assert!(f.ensure_block_space(false));
        assert_eq!(f.origin_for_test(), 0);
    }

    #[test]
    fn wrap_frees_a_full_block_of_room() {
        // After a wrap the cursor resets and a maximal block plus wildcopy
        // slack must fit immediately (the HEADROOM contract).
        let window = 4096;
        let mut f = FlatOut::new();
        f.reset(window, None);
        let block = max_block_output(window);
        let mut sink = alloc::vec![0u8; 64 * window];
        let mut filled;
        loop {
            loop {
                if f.flush_to(&mut sink) == 0 {
                    break;
                }
            }
            assert!(f.ensure_block_space(false));
            filled = 0;
            while filled + block <= f.block_target().len() {
                f.block_target()[filled..filled + block].fill(0xab);
                filled += block;
                f.advance(block);
            }
            if f.origin_for_test() != 0 {
                break;
            }
        }
        assert!(f.block_target().len() >= block + 16);
        assert!(f.ensure_block_space(false));
    }

    #[test]
    fn pledged_frame_covered_by_cap_never_wraps() {
        // libzstd: outBuff = min(fcs, needed), and no wrap ever happens
        // when it already covers the pledged content — the whole frame is
        // one generation with full history (envelope lifted to one-shot).
        let window = 1024;
        let fcs = 3000u64; // below cap 3136
        let mut f = FlatOut::new();
        f.reset(window, Some(fcs));
        assert_eq!(f.cap_for_test(), fcs as usize);
        let mut sink = [0u8; 8192];
        let mut total = 0usize;
        for i in 0..40 {
            loop {
                if f.flush_to(&mut sink) == 0 {
                    break;
                }
            }
            assert!(f.ensure_block_space(false), "stalled at {total}");
            let fill = 1000.min(fcs as usize - total.min(fcs as usize));
            f.block_target()[..fill].fill((i % 251) as u8);
            f.advance(fill);
            total += fill;
            assert_eq!(f.origin_for_test(), 0, "pledged frame must not wrap");
        }
    }

    #[test]
    fn dict_prefill_extends_then_expires() {
        // Generation 0's window includes the dict prefill; the first wrap
        // drops it and rebases the previous generation's physical base.
        let window = 1024;
        let dict: alloc::vec::Vec<u8> = (0..4096u32).map(|i| i as u8).collect();
        let mut f = FlatOut::new();
        f.reset_with_dict(window, None, &dict);
        assert_eq!(f.produced(), 0, "prefill is not frame output");
        assert_eq!(f.can_flush(), 0, "prefill is never handed out");
        let mut sink = [0u8; 8192];
        let mut total = 0usize;
        for i in 0..16 {
            loop {
                if f.flush_to(&mut sink) == 0 {
                    break;
                }
            }
            assert!(f.ensure_block_space(false));
            if f.origin_for_test() != 0 {
                // The first wrap retains exactly the dict-topped first
                // generation: output-only window starting at the dict top.
                let (prev_origin, prev_phys_base, seg_a_end) = f.prev_segment_for_test();
                assert_eq!(prev_origin, dict.len());
                assert_eq!(prev_phys_base, dict.len());
                assert_eq!(seg_a_end, total);
                return;
            }
            f.block_target()[..1000].fill(i);
            f.advance(1000);
            total += 1000;
            assert_eq!(f.produced(), total);
        }
        panic!("a wrap should have happened");
    }

    /// Force growth on a ring-backed buffer migrates to linear storage
    /// without losing pending or already-flushed output, and the migrated
    /// cursors keep producing the same byte stream.
    #[test]
    fn force_migration_preserves_the_stream() {
        let window = 1024;
        let mut f = FlatOut::new();
        f.reset(window, None);
        let mut pattern: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
        let mut flushed: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
        let mut sink = [0u8; 4096];
        let mut flush_all = |f: &mut FlatOut, flushed: &mut alloc::vec::Vec<u8>| {
            loop {
                let n = f.flush_to(&mut sink);
                if n == 0 {
                    break;
                }
                flushed.extend_from_slice(&sink[..n]);
            }
        };
        for step in 0..40 {
            if step % 3 == 0 {
                flush_all(&mut f, &mut flushed);
            }
            let force = step == 20;
            if !f.ensure_block_space(force) {
                flush_all(&mut f, &mut flushed);
                assert!(f.ensure_block_space(force));
            }
            let fill = 600;
            let value = (f.produced() % 251) as u8;
            f.block_target()[..fill].fill(value);
            pattern.resize(f.produced() + fill, value);
            f.advance(fill);
        }
        flush_all(&mut f, &mut flushed);
        assert_eq!(flushed, pattern);
        assert_eq!(flushed.len(), f.produced());
    }

    /// A non-ring `Vec` buffer keeps its grown allocation across a frame
    /// reset instead of dropping it.
    #[test]
    fn vec_storage_keeps_its_buffer_across_resets() {
        let window = 1024;
        let fcs = Some(3000u64);
        let mut f = FlatOut::new();
        f.reset(window, fcs);
        assert!(!f.is_ring_for_test());
        assert!(f.ensure_block_space(false));
        let fill = 1000;
        f.block_target()[..fill].fill(7);
        f.advance(fill);
        let mut sink = [0u8; 4096];
        while f.flush_to(&mut sink) != 0 {}
        let grown = f.buf_len_for_test();
        assert!(grown >= f.cap_for_test());
        f.reset(window, fcs);
        assert_eq!(
            f.buf_len_for_test(),
            grown,
            "Vec storage reuses its grown buffer across resets"
        );
        assert_eq!(f.produced(), 0);
    }

    /// An 8 MiB-window frame's period exceeds the ring ceiling and keeps
    /// the two-generation `Vec` storage.
    #[test]
    fn large_window_uses_vec_storage() {
        let window = 8 << 20;
        let mut f = FlatOut::new();
        f.reset(window, None);
        assert_eq!(f.cap_for_test(), streaming_buffer_cap(window, None));
        assert!(!f.is_ring_for_test());
        assert_eq!(f.buf_len_for_test(), 0);
    }

    #[test]
    fn cap_follows_libzstd_formula() {
        use crate::common::MIN_WINDOW_SIZE;
        // unpledged: max(window, 1KiB) + 2*min(window,128K) + 64
        assert_eq!(streaming_buffer_cap(4096, None), 4096 + 2 * 4096 + 64);
        assert_eq!(
            streaming_buffer_cap(MIN_WINDOW_SIZE as usize / 2, None),
            1024 + 2 * 512 + 64
        );
        // pledged below the needed size: the buffer stops at the pledge
        assert_eq!(streaming_buffer_cap(1 << 20, Some(999)), 999);
        // pledged above it: unchanged
        assert_eq!(
            streaming_buffer_cap(1 << 20, Some(1 << 40)),
            (1 << 20) + 2 * (1 << 17) + 64
        );
    }
}

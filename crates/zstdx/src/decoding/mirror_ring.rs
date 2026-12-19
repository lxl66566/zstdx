//! Periodically mapped ring buffer for the streaming flat output window.
//!
//! The buffer's physical pages are mapped four times consecutively, so any
//! virtual address inside the mapping aliases the same ring of `period`
//! bytes. The decoder writes at increasing logical positions (the mirror
//! supplies continuity across the ring boundary), and every source at a
//! distance `offset` is addressed by plain pointer subtraction: no
//! generation fold and no wrapped-source branch.
//!
//! `period` exceeds the streaming output cap plus the dictionary prefill
//! and wildcopy slack, so an in-window source (offset <= window) is still
//! physically intact when read. Linux-only; other targets keep the `Vec`
//! storage.

use core::{
    ptr::NonNull,
    slice,
    sync::atomic::{AtomicUsize, Ordering},
};

/// One mapping owns `4 * period` virtual bytes backed by `period` physical
/// pages. Every copy maps the same `memfd` range at the same file offset.
const COPIES: usize = 4;

/// Virtual copies kept below the active cursor for previous-generation
/// sources; the generation pair's reach stays under `2 * period`.
const FLOOR_COPIES: usize = 2;

/// Largest period the mirrored ring serves. Two virtual copies of a larger
/// window exceed the core's L2 TLB reach (for example the 8 MiB-window
/// skewed.zst19 stream), so larger frames keep the two-generation `Vec`
/// layout.
const MIRROR_MAX_PERIOD: usize = 6 << 20;

/// Mappings above this period are released on drop instead of being kept
/// in the thread-local reuse pool.
#[cfg(feature = "std")]
const MAX_POOLED_PERIOD: usize = MIRROR_MAX_PERIOD;

/// Period total the per-thread reuse pool may retain across its entries.
#[cfg(feature = "std")]
const MAX_POOLED_BYTES: usize = 32 << 20;

/// Entries the per-thread reuse pool may retain.
#[cfg(feature = "std")]
const MAX_POOLED_ENTRIES: usize = 4;

/// Place mappings in a dedicated high virtual range instead of the kernel's
/// top-down mmap area, so a retained ring does not move later anonymous
/// mappings (the reference decoder's workspace and the caller's buffers).
#[cfg(target_pointer_width = "64")]
const HINT_BASE: usize = 0x0000_1000_0000_0000;

#[cfg(target_pointer_width = "64")]
const HINT_STEP: usize = 1 << 30;

#[cfg(target_pointer_width = "64")]
static HINT: AtomicUsize = AtomicUsize::new(HINT_BASE);

static PAGE_SIZE: AtomicUsize = AtomicUsize::new(0);

fn page_size() -> usize {
    let cached = PAGE_SIZE.load(Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    // SAFETY: sysconf is a pure query; an invalid return falls back to the
    // conventional page size.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let size = if size > 0 {
        size as usize
    } else {
        4096
    };
    PAGE_SIZE.store(size, Ordering::Relaxed);
    size
}

pub(crate) struct MirrorRing {
    base: Option<NonNull<u8>>,
    period: usize,
    map_len: usize,
}

// SAFETY: the mapping is exclusively owned by `MirrorRing`; moving it to
// another thread transfers ownership, and shared references expose no
// interior mutation (all writers take `&mut self`).
unsafe impl Send for MirrorRing {}
// SAFETY: as `Send`; `&MirrorRing` only reads mapping metadata and slices.
unsafe impl Sync for MirrorRing {}

impl MirrorRing {
    /// Period of the mapping in bytes (page aligned). Zero for an empty
    /// placeholder.
    pub(crate) fn period(&self) -> usize {
        self.period
    }

    /// Take a cached mapping with this exact period, or map a new one.
    /// Returns `None` when the OS refuses the mapping (the caller then
    /// keeps its Vec storage).
    pub(crate) fn acquire(min_period: usize) -> Option<Self> {
        let page = page_size();
        let period = min_period.checked_add(page - 1)? / page * page;
        if period == 0 || period > MIRROR_MAX_PERIOD {
            return None;
        }
        #[cfg(feature = "std")]
        if let Some(ring) = recycle::take(period) {
            return Some(ring);
        }
        Self::map_period(period)
    }

    fn map_period(period: usize) -> Option<Self> {
        let map_len = period.checked_mul(COPIES)?;
        if map_len > isize::MAX as usize {
            return None;
        }
        // SAFETY: all calls below operate on the temporary memfd and the
        // reservation this function creates and owns; every failure path
        // releases what was created.
        unsafe {
            let fd = libc::syscall(
                libc::SYS_memfd_create,
                c"zstdx-ring".as_ptr().cast::<libc::c_char>(),
                libc::MFD_CLOEXEC,
            );
            if fd < 0 {
                return None;
            }
            let fd = libc::c_int::try_from(fd).ok()?;
            if libc::ftruncate(fd, period as libc::off_t) != 0 {
                libc::close(fd);
                return None;
            }
            let Some(reserved) = reserve_region(map_len) else {
                libc::close(fd);
                return None;
            };
            for copy in 0..COPIES {
                let addr = reserved.cast::<u8>().add(copy * period);
                let mapped = libc::mmap(
                    addr.cast(),
                    period,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED | libc::MAP_FIXED,
                    fd,
                    0,
                );
                if mapped == libc::MAP_FAILED {
                    libc::munmap(reserved, map_len);
                    libc::close(fd);
                    return None;
                }
            }
            libc::close(fd);
            Some(MirrorRing {
                base: NonNull::new(reserved.cast::<u8>()),
                period,
                map_len,
            })
        }
    }

    /// Base pointer of the mapping.
    fn ptr(&self) -> *mut u8 {
        // `base` is only `None` after `Drop` unmaps it.
        debug_assert!(self.base.is_some());
        self.base.map_or(core::ptr::null_mut(), NonNull::as_ptr)
    }

    /// Virtual offset of logical position `logical` inside the mapping: the
    /// middle copy plus the ring phase. Two positions differ by their
    /// logical distance in raw addresses while both stay inside the
    /// mapping; the mirrored copies alias the same physical bytes.
    fn offset_for(&self, logical: usize) -> usize {
        debug_assert!(self.period != 0);
        FLOOR_COPIES * self.period + logical % self.period
    }

    fn assert_span(&self, logical: usize, len: usize) {
        let off = self.offset_for(logical);
        debug_assert!(
            len <= self.period,
            "ring span {len} exceeds period {}",
            self.period
        );
        debug_assert!(
            off.checked_add(len).is_some_and(|end| end <= self.map_len),
            "ring span leaves mapping: off {off}, len {len}, map {}",
            self.map_len
        );
    }

    /// Readable slice for a logical span of at most one period.
    pub(crate) fn slice(&self, logical: usize, len: usize) -> &[u8] {
        self.assert_span(logical, len);
        // SAFETY: the mapping covers the span; the caller's logical range
        // was written before (or is the zero-initialized mapping) and is not
        // overwritten while borrowed.
        unsafe { slice::from_raw_parts(self.ptr().add(self.offset_for(logical)), len) }
    }

    /// Writable slice for a logical span of at most one period.
    pub(crate) fn slice_mut(&mut self, logical: usize, len: usize) -> &mut [u8] {
        self.assert_span(logical, len);
        // SAFETY: the mapping covers the span; `&mut self` excludes aliasing
        // slice borrows.
        unsafe { slice::from_raw_parts_mut(self.ptr().add(self.offset_for(logical)), len) }
    }

    /// Copy a logical span out into `dst`.
    pub(crate) fn copy_span(&self, logical: usize, dst: &mut [u8]) {
        debug_assert!(dst.len() <= self.period, "copy exceeds ring period");
        let src = self.slice(logical, dst.len());
        dst.copy_from_slice(src);
    }
}

impl Drop for MirrorRing {
    fn drop(&mut self) {
        if let Some(base) = self.base.take() {
            // SAFETY: base/map_len are the reservation this mapping created.
            unsafe { libc::munmap(base.as_ptr().cast(), self.map_len) };
        }
        self.period = 0;
        self.map_len = 0;
    }
}

/// Per-thread reuse pool. The decoder output buffer is constructed once per
/// `StreamingDecoder`; without reuse every decode would rebuild the page
/// tables and refault the physical pages, which costs more than the decode
/// work this layout removes. Entries are keyed by exact period: a larger
/// period would sweep unnecessary physical pages on a smaller frame.
#[cfg(feature = "std")]
mod recycle {
    use std::{cell::RefCell, thread_local};

    use super::{MAX_POOLED_BYTES, MAX_POOLED_ENTRIES, MAX_POOLED_PERIOD, MirrorRing};

    thread_local! {
        static POOL: RefCell<alloc::vec::Vec<MirrorRing>> =
            const { RefCell::new(alloc::vec::Vec::new()) };
    }

    pub(super) fn take(period: usize) -> Option<MirrorRing> {
        POOL.try_with(|cell| {
            let mut pool = cell.borrow_mut();
            pool.iter()
                .position(|ring| ring.period() == period)
                .map(|index| pool.swap_remove(index))
        })
        .ok()
        .flatten()
    }

    /// Drop every pooled mapping on this thread (test memory-gate release).
    #[cfg(test)]
    pub(super) fn clear() {
        POOL.with(|cell| {
            cell.borrow_mut().clear();
        });
    }

    /// Store `ring` in the thread's pool when it fits the entry and byte
    /// bounds; returns false when the caller must drop and unmap it instead.
    pub(super) fn put(ring: MirrorRing) -> bool {
        let period = ring.period();
        if period == 0 || period > MAX_POOLED_PERIOD {
            return false;
        }
        POOL.try_with(|cell| {
            let mut pool = cell.borrow_mut();
            if let Some(existing) = pool.iter_mut().find(|held| held.period() == period) {
                *existing = ring;
                return true;
            }
            let total: usize = pool.iter().map(MirrorRing::period).sum();
            if pool.len() < MAX_POOLED_ENTRIES && total + period <= MAX_POOLED_BYTES {
                pool.push(ring);
                return true;
            }
            let Some((largest, held)) = pool
                .iter()
                .enumerate()
                .max_by_key(|(_, held)| held.period())
            else {
                return false;
            };
            if period < held.period() && total - held.period() + period <= MAX_POOLED_BYTES {
                pool[largest] = ring;
                return true;
            }
            false
        })
        .unwrap_or(false)
    }
}

/// Reserve the `4 * period` mapping span, preferring a fixed slot in the
/// dedicated hint range and falling back to the kernel's placement.
unsafe fn reserve_region(map_len: usize) -> Option<*mut core::ffi::c_void> {
    #[cfg(target_pointer_width = "64")]
    {
        let step = map_len.max(HINT_STEP).checked_add(HINT_STEP - 1)? / HINT_STEP * HINT_STEP;
        for _ in 0..4 {
            let hint = HINT.fetch_add(step, Ordering::Relaxed) as *mut core::ffi::c_void;
            // SAFETY: the hint is a page-aligned candidate address inside
            // the dedicated range; MAP_FIXED_NOREPLACE leaves any occupied
            // slot untouched on failure.
            let p = unsafe {
                libc::mmap(
                    hint,
                    map_len,
                    libc::PROT_NONE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
                    -1,
                    0,
                )
            };
            if p != libc::MAP_FAILED {
                return Some(p);
            }
        }
    }
    // SAFETY: plain anonymous reservation from the kernel; the caller owns
    // the returned mapping.
    let p = unsafe {
        libc::mmap(
            core::ptr::null_mut(),
            map_len,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    (p != libc::MAP_FAILED).then_some(p)
}

/// Drop every pooled ring mapping on this thread (test memory-gate release).
#[cfg(all(test, feature = "std"))]
pub(crate) fn release_pool_for_tests() {
    recycle::clear();
}

/// Hand a finished mapping back to the thread-local reuse slot. Returns
/// false when the caller must drop it (unmapping the pages).
pub(crate) fn pool_ring(ring: MirrorRing) -> bool {
    #[cfg(feature = "std")]
    {
        recycle::put(ring)
    }
    #[cfg(not(feature = "std"))]
    {
        drop(ring);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::MirrorRing;

    /// A span crossing the physical ring boundary reads from the next
    /// virtual copy, and both copies alias the same physical bytes.
    #[test]
    fn aliases_across_the_period_boundary() {
        let mut ring = MirrorRing::acquire(4096).expect("mirror mapping");
        let period = ring.period();
        assert!(period >= 4096);
        let pattern: alloc::vec::Vec<u8> = (0..20u8)
            .map(|i| i.wrapping_mul(7).wrapping_add(3))
            .collect();
        let start = period - 10;
        ring.slice_mut(start, pattern.len())
            .copy_from_slice(&pattern);
        assert_eq!(ring.slice(start, pattern.len()), &pattern[..]);
        // The wrapped tail sits at logical position 0 through the alias.
        assert_eq!(ring.slice(0, 10), &pattern[10..]);
        assert_eq!(ring.slice(period, 10), &pattern[10..]);
    }

    /// Periods above the served ceiling stay on the `Vec` layout.
    #[test]
    fn refuses_periods_above_the_ceiling() {
        assert!(MirrorRing::acquire(super::MIRROR_MAX_PERIOD + 1).is_none());
    }

    /// Acquiring after release reuses the matching-period mapping and a
    /// different period is mapped separately.
    #[cfg(feature = "std")]
    #[test]
    fn pool_returns_the_mapping() {
        let ring = MirrorRing::acquire(8192).expect("mirror mapping");
        let period = ring.period();
        assert!(super::pool_ring(ring));
        let reused = MirrorRing::acquire(8192).expect("reused mapping");
        assert_eq!(reused.period(), period);
        let other = MirrorRing::acquire(4096).expect("other mapping");
        assert!(other.period() < period);
    }
}

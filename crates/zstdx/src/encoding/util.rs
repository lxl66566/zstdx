use alloc::vec::Vec;
use core::convert::TryInto;

/// Exact uniform-run detection, the whole-frame and per-block RLE gate: every
/// encode of a redundant block and every strategy-grid strip scan runs it,
/// and it exits at the first differing block on non-uniform data.
///
/// Out-of-line on purpose: inlining it into the (large) block-encoding
/// callers cost the loop its data pointer, which then reloaded from the
/// stack every 32 bytes and halved the scan throughput.
#[inline(never)]
pub(crate) fn is_uniform(data: &[u8]) -> bool {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        use crate::common::simd::{self, SimdTier};
        if data.len() >= 64
            && simd::allows(SimdTier::Avx512)
            && std::is_x86_feature_detected!("avx512bw")
        {
            // SAFETY: the feature was just detected; every load reads a full
            // 64-byte block inside `data`.
            return unsafe { is_uniform_avx512(data) };
        }
    }
    is_uniform_portable(data)
}

/// AVX-512 form: one broadcast byte against one 64-byte load per block,
/// exiting at the first mismatch. `avx512bw` is required for the byte
/// compare mask; without it the intrinsic stays a call and spills the
/// broadcast every block.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512bw")]
unsafe fn is_uniform_avx512(data: &[u8]) -> bool {
    // SAFETY: AVX-512 intrinsics only; the fn's `target_feature` attribute
    // guarantees the CPU support, and every load reads a full block of `data`.
    unsafe {
        use core::arch::x86_64::*;
        let pat = _mm512_set1_epi8(data[0] as i8);
        let (blocks, tail) = data.as_chunks::<64>();
        // Four blocks per iteration: one branch per 256 bytes and four
        // independent loads issued before it. AND-ing the masks keeps the
        // verdict exact; the early exit resolves one 256-byte group late.
        let (groups, rest) = blocks.as_chunks::<4>();
        for g in groups {
            // SAFETY: every `g[i]` is a 64-byte slice of `data`.
            let m0 = _mm512_cmpeq_epi8_mask(_mm512_loadu_si512(g[0].as_ptr().cast()), pat);
            let m1 = _mm512_cmpeq_epi8_mask(_mm512_loadu_si512(g[1].as_ptr().cast()), pat);
            let m2 = _mm512_cmpeq_epi8_mask(_mm512_loadu_si512(g[2].as_ptr().cast()), pat);
            let m3 = _mm512_cmpeq_epi8_mask(_mm512_loadu_si512(g[3].as_ptr().cast()), pat);
            let m = _kand_mask64(_kand_mask64(m0, m1), _kand_mask64(m2, m3));
            if m != 0xffff_ffff_ffff_ffff {
                return false;
            }
        }
        for b in rest {
            // SAFETY: `b` is a 64-byte slice of `data`.
            let v = _mm512_loadu_si512(b.as_ptr().cast());
            if _mm512_cmpeq_epi8_mask(v, pat) != 0xffff_ffff_ffff_ffff {
                return false;
            }
        }
        let v0 = data[0];
        tail.iter().all(|&b| b == v0)
    }
}

/// Portable form, word-at-a-time like libzstd's `ZSTD_isRLE`. Batches of
/// four u64 comparisons keep the common non-uniform exit cheap (one batch)
/// while the independent xor/or chains pipeline: a plain early-exit loop
/// spends one branchy compare per 8 bytes.
#[inline(never)]
fn is_uniform_portable(data: &[u8]) -> bool {
    let Some(&first) = data.first() else {
        return true;
    };
    let broadcast = u64::from(first) * 0x0101_0101_0101_0101;
    let (batches, tail) = data.as_chunks::<32>();
    let all_eq = batches.iter().all(|c| {
        let diff = u64::from_le_bytes(c[0..8].try_into().unwrap()) ^ broadcast
            | u64::from_le_bytes(c[8..16].try_into().unwrap()) ^ broadcast
            | u64::from_le_bytes(c[16..24].try_into().unwrap()) ^ broadcast
            | u64::from_le_bytes(c[24..32].try_into().unwrap()) ^ broadcast;
        diff == 0
    });
    if !all_eq {
        return false;
    }
    let (words, rem) = tail.as_chunks::<8>();
    let tail_eq = words.iter().all(|w| u64::from_le_bytes(*w) == broadcast);
    if !tail_eq {
        return false;
    }
    rem.iter().all(|&b| b == first)
}

/// Index of the first differing byte in `xor`, the xor of two native word
/// loads: on little-endian byte 0 sits in the lowest byte, on big-endian in
/// the highest, so the scan direction follows the load.
#[inline(always)]
pub(crate) fn first_diff_byte(xor: u64) -> usize {
    #[cfg(target_endian = "little")]
    {
        (xor.trailing_zeros() >> 3) as usize
    }
    #[cfg(target_endian = "big")]
    {
        (xor.leading_zeros() >> 3) as usize
    }
}

/// Number of equal bytes at the high-address end of two little-endian
/// word loads (`read8`/`load_le64`): the load puts the high-address byte
/// in the word's high bits on every target, so the scan direction needs
/// no endianness arm. Unlike [`first_diff_byte`], which pairs with native
/// loads, this helper pairs with the LE loads the matcher reads.
#[inline(always)]
pub(crate) fn equal_tail_bytes(xor: u64) -> usize {
    (xor.leading_zeros() >> 3) as usize
}

/// Returns the minimum number of bytes needed to represent this value, as
/// either 1, 2, 4, or 8 bytes. A value of 0 will still return one byte.
///
/// Used for variable length fields like `Dictionary_ID` or `Frame_Content_Size`.
pub fn find_min_size(val: u64) -> usize {
    if val == 0 {
        return 1;
    }
    if val >> 8 == 0 {
        return 1;
    }
    if val >> 16 == 0 {
        return 2;
    }
    if val >> 32 == 0 {
        return 4;
    }
    8
}

/// Returns the same value, but represented using the smallest number of bytes needed.
/// Returned vector will be 1, 2, 4, or 8 bytes in length. Zero is represented as 1 byte.
///
/// Operates in **little-endian**.
pub fn minify_val(val: u64) -> Vec<u8> {
    let new_size = find_min_size(val);
    val.to_le_bytes()[0..new_size].to_vec()
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::{find_min_size, minify_val};

    #[test]
    fn min_size_detection() {
        assert_eq!(find_min_size(0), 1);
        assert_eq!(find_min_size(0xff), 1);
        assert_eq!(find_min_size(0xff_ff), 2);
        assert_eq!(find_min_size(0x00_ff_ff_ff), 4);
        assert_eq!(find_min_size(0xff_ff_ff_ff), 4);
        assert_eq!(find_min_size(0x00ff_ffff_ffff_ffff), 8);
        assert_eq!(find_min_size(0xffff_ffff_ffff_ffff), 8);
    }

    /// The vector kernel reduces four blocks per iteration and the portable
    /// body is the semantic reference: every planted mismatch must flip the
    /// verdict at every length across the group and 64-byte boundaries.
    #[test]
    fn uniform_gate_matches_portable_reference() {
        use super::{is_uniform, is_uniform_portable};
        for len in [
            0usize, 1, 2, 63, 64, 65, 127, 128, 191, 192, 255, 256, 257, 320, 513,
        ] {
            let mut buf = vec![0xa5u8; len];
            assert_eq!(
                is_uniform(&buf),
                is_uniform_portable(&buf),
                "uniform at len {len}"
            );
            for at in (0..len).filter(|i| *i < 8 || *i % 64 < 4 || len - *i < 4) {
                buf[at] ^= 1;
                assert_eq!(
                    is_uniform(&buf),
                    is_uniform_portable(&buf),
                    "len {len} at {at}"
                );
                buf[at] ^= 1;
            }
        }
    }

    #[test]
    fn bytes_minified() {
        assert_eq!(minify_val(0), vec![0]);
        assert_eq!(minify_val(0xff), vec![0xff]);
        assert_eq!(minify_val(0xff_ff), vec![0xff, 0xff]);
        assert_eq!(minify_val(0xff_ff_ff_ff), vec![0xff, 0xff, 0xff, 0xff]);
        assert_eq!(minify_val(0xffff_ffff_ffff_ffff), vec![
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff
        ]);
    }
}

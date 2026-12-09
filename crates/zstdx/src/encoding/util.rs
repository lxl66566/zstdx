use alloc::vec::Vec;
use core::convert::TryInto;

/// Exact uniform-run detection, word-at-a-time like libzstd's `ZSTD_isRLE`.
/// Batches of four u64 comparisons keep the common non-uniform exit cheap
/// (one batch) while the independent xor/or chains pipeline: a plain
/// early-exit loop spends one branchy compare per 8 bytes, which dominated
/// fully-uniform blocks (zero-filled corpora tails).
///
/// Out-of-line on purpose: inlining it into the (large) block-encoding
/// callers cost the loop its data pointer, which then reloaded from the
/// stack every 32 bytes and halved the scan throughput.
#[inline(never)]
pub(crate) fn is_uniform(data: &[u8]) -> bool {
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

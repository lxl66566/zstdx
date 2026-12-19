//! Gear-hash long-distance matcher (port of libzstd's `zstd_ldm.c`): a
//! sparse candidate source for distance classes the dense search tables
//! lose to pressure. A rolling gear hash samples the input at ~one split
//! per `2^HASH_RATE_LOG` bytes; each split's 64-byte window is bucketed by
//! a fingerprint into a small round-robin table (16 entries per bucket).
//! The table holds exactly one window of splits, so a far twin of the
//! window's content survives where a per-position hash table buries it
//! under near recurrences.
//!
//! Deviations from C, all behavior-preserving:
//! - entries are `pack_pos`-biased u32 positions (the chain-table idiom) instead of raw u32
//!   offsets, so an unwritten slot resolves as a distance one past the current split instead of
//!   aliasing position 0; `generate` drops it on the split-side bound (`checked_sub`), since the
//!   reach check alone passes for splits below the window size;
//! - the rolling state is carried across blocks (C re-arms per 1 MiB chunk, leaving a 64-byte blind
//!   spot each time); the arm position is tracked as an entry floor so no split window reaches
//!   before it;
//! - the window fingerprint is an 8-lane multiply-xor fold instead of a fresh XXH64 (see
//!   [`split_fp`]); measured at parity on dll-class data at a fraction of the cost;
//! - a match's backward extension is not measured here: sequences carry only (split, offset) and
//!   the consumer recomputes length live against its own anchor — the same bytes under a tighter
//!   bound.

#[cfg(feature = "std")]
use alloc::boxed::Box;
use alloc::vec::Vec;
#[cfg(feature = "std")]
use core::cell::Cell;
use core::num::NonZero;
#[cfg(feature = "std")]
use core::sync::atomic::{AtomicUsize, Ordering};

// The portable scan runs in `gear4` groups; x86-64 runs the batch asm below.
#[cfg(not(target_arch = "x86_64"))]
use super::gear::gear4;
use super::{
    hugepage::HugeBuf,
    match_generator::{extend_match, pack_pos},
};

/// Shortest split-window match that can become a candidate (C's
/// `LDM_MIN_MATCH_LENGTH` for the lazy strategies).
pub(super) const MIN_MATCH_LENGTH: usize = 64;
/// Average bytes between split points (C's lazy2-family `hashRateLog`).
const HASH_RATE_LOG: u32 = 6;
/// The split trigger mask: the top [`HASH_RATE_LOG`] bits of the 64-byte
/// gear state, constant because both parameters are.
const GEAR_STOP_MASK: u64 =
    ((1u64 << HASH_RATE_LOG) - 1) << (MIN_MATCH_LENGTH as u32 - HASH_RATE_LOG);
/// Entries per bucket (C's `LDM_BUCKET_SIZE_LOG`).
const BUCKET_SIZE_LOG: u32 = 4;
const ENTS_PER_BUCKET: usize = 1 << BUCKET_SIZE_LOG;
/// Splits staged per gear-feed call (C's `LDM_BATCH_SIZE`).
const BATCH_SIZE: usize = 64;

/// Debug poison margins over the split staging batches: `[count, len)` is
/// dead slack inside a stack array, invisible to ASAN — an overread past a
/// batch's count picks up the pattern as a split position (a wild index,
/// loud downstream) and a write past `record_split`'s bound disturbs the
/// wall at the next assert. The pattern is the byte twin of
/// `crate::encoding::poison::PATTERN`.
#[cfg(debug_assertions)]
mod batch_poison {
    const PATTERN: u64 = u64::from_ne_bytes([crate::encoding::poison::PATTERN; 8]);

    /// Poison `[count, buf.len())`.
    pub(super) fn fill(buf: &mut [u64], count: usize) {
        for v in &mut buf[count..] {
            *v = PATTERN;
        }
    }

    /// Assert the span poisoned by [`fill`] is unchanged. `ctx` names the
    /// checkpoint so the panic localizes the offending path.
    pub(super) fn assert(buf: &[u64], count: usize, ctx: &str) {
        if let Some(i) = buf[count..].iter().position(|v| *v != PATTERN) {
            panic!("ldm split-batch poison disturbed at slot {i} past {count} (checkpoint: {ctx})");
        }
    }
}

/// libzstd's `ZSTD_ldm_gearTab`: one random u64 per byte; bit n of the
/// rolling hash depends on the last n bytes, so the split mask reads the
/// highest-weight bits of the 64-byte window. The 128-byte alignment keeps
/// the 2 KiB table on 16 whole 128-byte line pairs.
#[repr(align(128))]
struct GearTable([u64; 256]);

static GEAR_TAB: GearTable = GearTable([
    0xf5b8f72c5f77775c,
    0x84935f266b7ac412,
    0xb647ada9ca730ccc,
    0xb065bb4b114fb1de,
    0x34584e7e8c3a9fd0,
    0x4e97e17c6ae26b05,
    0x3a03d743bc99a604,
    0xcecd042422c4044f,
    0x76de76c58524259e,
    0x9c8528f65badeaca,
    0x86563706e2097529,
    0x2902475fa375d889,
    0xafb32a9739a5ebe6,
    0xce2714da3883e639,
    0x21eaf821722e69e,
    0x37b628620b628,
    0x49a8d455d88caf5,
    0x8556d711e6958140,
    0x4f7ae74fc605c1f,
    0x829f0c3468bd3a20,
    0x4ffdc885c625179e,
    0x8473de048a3daf1b,
    0x51008822b05646b2,
    0x69d75d12b2d1cc5f,
    0x8c9d4a19159154bc,
    0xc3cc10f4abbd4003,
    0xd06ddc1cecb97391,
    0xbe48e6e7ed80302e,
    0x3481db31cee03547,
    0xacc3f67cdaa1d210,
    0x65cb771d7c9f96cc,
    0x8eb27177055723dd,
    0xc789950d44cd94be,
    0x934feadc3705b12b,
    0x5e485f11edbdf182,
    0x1e2e2a46fd64767a,
    0x2969ca71d82efa7c,
    0x9d46e9935ebbba2e,
    0xe056b67e05e6822b,
    0x94d73f55739d03a0,
    0xcd7010bdb69b5a03,
    0x455ef9fcd79b82f4,
    0x869cb54a8749c161,
    0x38d1a4fa6185d225,
    0xb475166f94bbe9bb,
    0xa4143548720959f1,
    0x7aed4780ba6b26ba,
    0xd0ce264439e02312,
    0x84366d746078d508,
    0xa8ce973c72ed17be,
    0x21c323a29a430b01,
    0x9962d617e3a80ee,
    0xab0ce91d9c8cf75b,
    0x530e8ee6d19a4dbc,
    0x2ef68c0cf53f5d72,
    0xc03a681640a85506,
    0x496e4e9f9c310967,
    0x78580472b59b14a0,
    0x273824c23b388577,
    0x66bf923ad45cb553,
    0x47ae1a5a2492ba86,
    0x35e3045622919659,
    0x4765182a46870b6f,
    0x6cbab625e9099412,
    0xddac9a2e598522c1,
    0x7172086e666624f2,
    0xdf5003ca503b7837,
    0x88c0c1db78563d09,
    0x58d51865acfc289d,
    0x177671aec65224f1,
    0xfb79d8a241e967d7,
    0x2be1e101cad9a49a,
    0x6625682f6e29186b,
    0x399553457ac06e50,
    0x35dffb4c23abb74,
    0x429db2591f54aade,
    0xc52802a8037d1009,
    0x6acb27381f0b25f3,
    0xf45e2551ee4f823b,
    0x8b0ea2d99580c2f7,
    0x3bed519cbcb4e1e1,
    0xff452823dbb010a,
    0x9d42ed6143fdd267,
    0x5b9313c06257c57b,
    0xa114b8008b5e1442,
    0xc1fe311c11c13d4b,
    0x66e8763ea34c5568,
    0x8b982af1c262f05d,
    0xee8876faaa75fbb7,
    0x8a62a4d0d172bb2a,
    0xc13d94a3b7449a97,
    0x6dbbba9dc15d037c,
    0xc786101f1d92e0f1,
    0xd78681a907a0b79b,
    0xf61aaf2962c9abb9,
    0x2cfd16fcd3cb7ad9,
    0x868c5b6744624d21,
    0x25e650899c74ddd7,
    0xba042af4a7c37463,
    0x4eb1a539465a3eca,
    0xbe09dbf03b05d5ca,
    0x774e5a362b5472ba,
    0x47a1221229d183cd,
    0x504b0ca18ef5a2df,
    0xdffbdfbde2456eb9,
    0x46cd2b2fbee34634,
    0xf2aef8fe819d98c3,
    0x357f5276d4599d61,
    0x24a5483879c453e3,
    0x88026889192c24b9,
    0x28da96671782dbec,
    0x4ef37c40588e9aaa,
    0x8837b90651bc9fb3,
    0xc164f741d3f0e5d6,
    0xbc135a0a704b70ba,
    0x69cd868f7622ada,
    0xbc37ba89e0b9c0ab,
    0x47c14a01323552f6,
    0x4f00794bacee98bb,
    0x7107de7d637a69d5,
    0x88af793bb6f2255e,
    0xf3c6466b8799b598,
    0xc288c616aa7f3b59,
    0x81ca63cf42fca3fd,
    0x88d85ace36a2674b,
    0xd056bd3779238e97,
    0xe55c396c4e9dd32d,
    0xbefb504571e6c0a6,
    0x96ab32115e91e8cc,
    0xbf8acb18de8f38d1,
    0x66dae58801672606,
    0x833b6017872317fb,
    0xb87c16f2d1c92864,
    0xdb766a74e58b669c,
    0x89659f85c61417be,
    0xc8daad856011ea0c,
    0x76a4b565b6fe7eae,
    0xa469d085f6237312,
    0xaaf0365683a3e96c,
    0x4dbb746f8424f7b8,
    0x638755af4e4acc1,
    0x3d7807f5bde64486,
    0x17be6d8f5bbb7639,
    0x903f0cd44dc35dc,
    0x67b672eafdf1196c,
    0xa676ff93ed4c82f1,
    0x521d1004c5053d9d,
    0x37ba9ad09ccc9202,
    0x84e54d297aacfb51,
    0xa0b4b776a143445,
    0x820d471e20b348e,
    0x1874383cb83d46dc,
    0x97edeec7a1efe11c,
    0xb330e50b1bdc42aa,
    0x1dd91955ce70e032,
    0xa514cdb88f2939d5,
    0x2791233fd90db9d3,
    0x7b670a4cc50f7a9b,
    0x77c07d2a05c6dfa5,
    0xe3778b6646d0a6fa,
    0xb39c8eda47b56749,
    0x933ed448addbef28,
    0xaf846af6ab7d0bf4,
    0xe5af208eb666e49,
    0x5e6622f73534cd6a,
    0x297daeca42ef5b6e,
    0x862daef3d35539a6,
    0xe68722498f8e1ea9,
    0x981c53093dc0d572,
    0xfa09b0bfbf86fbf5,
    0x30b1e96166219f15,
    0x70e7d466bdc4fb83,
    0x5a66736e35f2a8e9,
    0xcddb59d2b7c1baef,
    0xd6c7d247d26d8996,
    0xea4e39eac8de1ba3,
    0x539c8bb19fa3aff2,
    0x9f90e4c5fd508d8,
    0xa34e5956fbaf3385,
    0x2e2f8e151d3ef375,
    0x173691e9b83faec1,
    0xb85a8d56bf016379,
    0x8382381267408ae3,
    0xb90f901bbdc0096d,
    0x7c6ad32933bcec65,
    0x76bb5e2f2c8ad595,
    0x390f851a6cf46d28,
    0xc3e6064da1c2da72,
    0xc52a0c101cfa5389,
    0xd78eaf84a3fbc530,
    0x3781b9e2288b997e,
    0x73c2f6dea83d05c4,
    0x4228e364c5b5ed7,
    0x9d7a3edf0da43911,
    0x8edcfeda24686756,
    0x5e7667a7b7a9b3a1,
    0x4c4f389fa143791d,
    0xb08bc1023da7cddc,
    0x7ab4be3ae529b1cc,
    0x754e6132dbe74ff9,
    0x71635442a839df45,
    0x2f6fb1643fbe52de,
    0x961e0a42cf7a8177,
    0xf3b45d83d89ef2ea,
    0xee3de4cf4a6e3e9b,
    0xcd6848542c3295e7,
    0xe4cee1664c78662f,
    0x9947548b474c68c4,
    0x25d73777a5ed8b0b,
    0xc915b1d636b7fc,
    0x21c2ba75d9b0d2da,
    0x5f6b5dcf608a64a1,
    0xdcf333255ff9570c,
    0x633b922418ced4ee,
    0xc136dde0b004b34a,
    0x58cc83b05d4b2f5a,
    0x5eb424dda28e42d2,
    0x62df47369739cd98,
    0xb4e0b42485e4ce17,
    0x16e1f0c1f9a8d1e7,
    0x8ec3916707560ebf,
    0x62ba2e2df2cc9db3,
    0xcbf9f4ff77d83a16,
    0x78d9d7d07d2bbcc4,
    0xef554ce1e02c41f4,
    0x8d7581127eccf94d,
    0xa9b53336cb3c8a05,
    0x38c42c0bf45c4f91,
    0x640893cdf4488863,
    0x80ec34bc575ea568,
    0x39f324f5b48eaa40,
    0xe9d9ed1f8eff527f,
    0x9224fc058cc5a214,
    0xbaba00b04cfe7741,
    0x309a9f120fcf52af,
    0xa558f3ec65626212,
    0x424bec8b7adabe2f,
    0x41622513a6aea433,
    0xb88da2d5324ca798,
    0xd287733b245528a4,
    0x9a44697e6d68aec3,
    0x7b1093be2f49bb28,
    0x50bbec632e3d8aad,
    0x6cd90723e1ea8283,
    0x897b9e7431b02bf3,
    0x219efdcb338a7047,
    0x3b0311f0a27c0656,
    0xdb17bf91c0db96e7,
    0x8cd4fd6b4e85a5b2,
    0xfab071056ba6409d,
    0x40d6fe831fa9dfd9,
    0xaf358debad7d791e,
    0xeb8d0e25a65e3e58,
    0xbbcbd3df14e08580,
    0xcf751f27ecdab2c,
    0x2b4da14f2613d8f4,
]);

/// x86-64 gear scan (`gear_scan`): one assembly loop feeds eight-byte
/// groups from `h` until [`BATCH_SIZE`] splits are staged or fewer than
/// eight bytes remain, staging every trigger at or past `floor` inline.
///
/// Each group checkpoint is the sequential state `h = 2h + GEAR_TAB[b]`.
/// All byte checkpoints are tested in the same order whatever the group
/// boundaries, and a full batch returns the state at its last trigger, so
/// the split sequence and exit state match the byte-wise loop. Staging
/// inline drops the per-split call and re-grouping overhead.
///
/// `floor_ptr` is the first window pointer whose checkpoint passes the
/// floor gate, and `bias` maps a window pointer to its split position
/// (`p + bias = base + (p - start) - MIN_MATCH_LENGTH`). Returns
/// `(next pointer, state, count)`.
#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn gear_scan_groups(
    start: *const u8,
    limit: *const u8,
    mut h: u64,
    mask: u64,
    floor_ptr: *const u8,
    bias: u64,
    splits: *mut u64,
) -> (*const u8, u64, u64) {
    let mut p = start;
    let mut count: u64 = 0;
    // SAFETY: `p < limit <= end - 7` bounds every eight-byte load, the
    // table pointer names `GEAR_TAB`, `floor_ptr` and `bias` are derived
    // from the caller's span, and `count < 64` bounds every staged write.
    unsafe {
        core::arch::asm!(
            "2:",
            "cmp {limit}, {p}",
            "jae 9f",
            "movzbl 0({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 11f",
            "21:",
            "movzbl 1({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 12f",
            "22:",
            "movzbl 2({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 13f",
            "23:",
            "movzbl 3({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 14f",
            "24:",
            "movzbl 4({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 15f",
            "25:",
            "movzbl 5({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 16f",
            "26:",
            "movzbl 6({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 17f",
            "27:",
            "movzbl 7({p}), {t:e}",
            "mov ({tab}, {t}, 8), {t}",
            "lea ({t}, {h}, 2), {h}",
            "test {mask}, {h}",
            "jz 18f",
            "28:",
            "add $8, {p}",
            "jmp 2b",
            "11:",
            "lea 1({p}), {t}",
            "cmp {flp}, {t}",
            "jb 21b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 21b",
            "lea 1({p}), {p}",
            "jmp 9f",
            "12:",
            "lea 2({p}), {t}",
            "cmp {flp}, {t}",
            "jb 22b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 22b",
            "lea 2({p}), {p}",
            "jmp 9f",
            "13:",
            "lea 3({p}), {t}",
            "cmp {flp}, {t}",
            "jb 23b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 23b",
            "lea 3({p}), {p}",
            "jmp 9f",
            "14:",
            "lea 4({p}), {t}",
            "cmp {flp}, {t}",
            "jb 24b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 24b",
            "lea 4({p}), {p}",
            "jmp 9f",
            "15:",
            "lea 5({p}), {t}",
            "cmp {flp}, {t}",
            "jb 25b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 25b",
            "lea 5({p}), {p}",
            "jmp 9f",
            "16:",
            "lea 6({p}), {t}",
            "cmp {flp}, {t}",
            "jb 26b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 26b",
            "lea 6({p}), {p}",
            "jmp 9f",
            "17:",
            "lea 7({p}), {t}",
            "cmp {flp}, {t}",
            "jb 27b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 27b",
            "lea 7({p}), {p}",
            "jmp 9f",
            "18:",
            "lea 8({p}), {t}",
            "cmp {flp}, {t}",
            "jb 28b",
            "add {bias}, {t}",
            "mov {t}, ({sp}, {cnt}, 8)",
            "inc {cnt}",
            "cmp $64, {cnt}",
            "jne 28b",
            "lea 8({p}), {p}",
            "9:",
            p = inout(reg) p,
            h = inout(reg) h,
            cnt = inout(reg) count,
            limit = in(reg) limit,
            mask = in(reg) mask,
            flp = in(reg) floor_ptr,
            bias = in(reg) bias,
            sp = in(reg) splits,
            tab = in(reg) GEAR_TAB.0.as_ptr(),
            t = out(reg) _,
            options(nostack, att_syntax)
        );
    }
    (p, h, count)
}

/// Portable [`gear_scan`]: groups of four through [`gear4`].
#[cfg(not(target_arch = "x86_64"))]
fn gear_run(win: &[u8], mut h: u64, mask: u64) -> (usize, u64, bool) {
    let mut n = 0;
    while n + 4 <= win.len() {
        let (c1, c2, c3, c4) = gear4(&GEAR_TAB.0, &win[n..], h);
        for (m, c) in [(1usize, c1), (2, c2), (3, c3), (4, c4)] {
            if c & mask == 0 {
                return (n + m, c, true);
            }
        }
        h = c4;
        n += 4;
    }
    (n, h, false)
}

/// Checksum-hit mask over one bucket: bit `i` set when entry `i`'s checksum
/// equals `checksum`. Pure filter — callers iterate hits in ascending order
/// so the replacement of a linear scan changes no match selection.
///
/// The dispatch decision is the caller's ([`avx512_mask_ok`]), resolved once
/// per batch rather than once per split.
#[inline(always)]
fn checksum_mask_scalar(entries: &[u64; ENTS_PER_BUCKET], checksum: u32) -> u16 {
    let mut m = 0u16;
    for (i, &e) in entries.iter().enumerate() {
        m |= (((e >> 32) as u32 == checksum) as u16) << i;
    }
    m
}

/// Whether this CPU takes the AVX-512 bucket-mask and fingerprint kernels
/// (under the runtime tier clamp). Called once per split batch.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[inline]
fn avx512_mask_ok() -> bool {
    use crate::common::simd::{self, SimdTier};
    simd::allows(SimdTier::Avx512) && std::is_x86_feature_detected!("avx512f")
}

/// Whether this CPU takes the AVX-512 8-lane fingerprint (`vpmullq`).
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[inline]
fn avx512_fp_ok() -> bool {
    use crate::common::simd::{self, SimdTier};
    simd::allows(SimdTier::Avx512)
        && std::is_x86_feature_detected!("avx512f")
        && std::is_x86_feature_detected!("avx512dq")
        && std::is_x86_feature_detected!("avx2")
}

/// [`LdmState::split_fp`] over one 64-byte window: the same eight 64-bit
/// lane multiplies in one `vpmullq`, then the xor fold and avalanche.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f,avx512dq,avx2,sse4.1")]
unsafe fn split_fp_avx512(win: &[u8], idx: usize) -> u64 {
    use core::arch::x86_64::*;
    // The eight lane multipliers of `split_fp`, broadcast once per call.
    #[repr(align(64))]
    struct Muls([u64; 8]);
    static MULS: Muls = Muls([
        0xa076_1d64_78bd_642f,
        0xe703_7ed1_a0b4_28db,
        0x8ebc_6af0_9c88_c6e3,
        0x5899_65cc_7587_4f13,
        0x1d8e_4e27_c47d_124f,
        0xeb44_acca_b455_d165,
        0xc685_6960_5a92_1e65,
        0x7394_4f5b_82d3_8245,
    ]);
    // SAFETY: `idx + 64 <= win.len()` (the caller's split window) and the
    // intrinsics only read the 64 window bytes plus `MULS`.
    unsafe {
        let v = _mm512_loadu_si512(win.as_ptr().add(idx).cast());
        let m = _mm512_load_si512(MULS.0.as_ptr().cast());
        let p = _mm512_mullo_epi64(v, m);
        let lo = _mm512_castsi512_si256(p);
        let hi = _mm512_extracti64x4_epi64::<1>(p);
        let x = _mm256_xor_si256(lo, hi);
        let x = _mm_xor_si128(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x));
        let acc = _mm_cvtsi128_si64(x) as u64 ^ _mm_extract_epi64::<1>(x) as u64;
        let y = (acc ^ (acc >> 31)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        y ^ (y >> 29)
    }
}

/// Fingerprint a batch of splits into `(bucket, checksum)` pairs under one
/// ISA decision. Position-pure, so the whole batch is hashed before the
/// caller's sequential table probes and inserts.
fn hash_splits(
    win: &[u8],
    win_base: u64,
    hash_mask: usize,
    splits: &[u64],
    out: &mut [(u32, u32)],
) {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    if avx512_fp_ok() {
        // SAFETY: the caller checked the AVX-512/DQ/AVX2 features.
        unsafe { hash_splits_avx512(win, win_base, hash_mask, splits, out) };
        return;
    }
    for (o, &s) in out.iter_mut().zip(splits) {
        let fp = LdmState::split_fp(win, (s - win_base) as usize);
        *o = ((fp as usize & hash_mask) as u32, (fp >> 32) as u32);
    }
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f,avx512dq,avx2,sse4.1")]
unsafe fn hash_splits_avx512(
    win: &[u8],
    win_base: u64,
    hash_mask: usize,
    splits: &[u64],
    out: &mut [(u32, u32)],
) {
    for (o, &s) in out.iter_mut().zip(splits) {
        // SAFETY: the caller checked the target features.
        let fp = unsafe { split_fp_avx512(win, (s - win_base) as usize) };
        *o = ((fp as usize & hash_mask) as u32, (fp >> 32) as u32);
    }
}

/// Pull a bucket's two cache lines toward L1 before its probe or insert.
#[inline(always)]
fn prefetch_bucket(table: *const u64, hash: usize) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: the pointer is inside the table allocation and prefetch never
    // faults; nonzero `hash` values are already masked by the caller's table
    // geometry.
    unsafe {
        use core::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        let p = table.add(hash * ENTS_PER_BUCKET).cast::<i8>();
        _mm_prefetch::<_MM_HINT_T0>(p);
        _mm_prefetch::<_MM_HINT_T0>(p.add(64));
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (table, hash);
}

/// Pull the bucket's round-robin cursor line toward L1 before its insert.
#[inline(always)]
fn prefetch_offset(offsets: *const u8, hash: usize) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: `hash` indexes the bucket array and prefetch never faults.
    unsafe {
        use core::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        _mm_prefetch::<_MM_HINT_T0>(offsets.add(hash).cast::<i8>());
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (offsets, hash);
}

/// AVX-512 `checksum_mask`: two shifted 8-lane compares replace sixteen
/// load-shift-compare-branch steps; the common no-hit case leaves only the
/// two loads on the critical path.
// SAFETY: caller checks the feature.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f")]
unsafe fn checksum_mask_avx512(entries: &[u64; ENTS_PER_BUCKET], checksum: u32) -> u16 {
    use core::arch::x86_64::*;
    // SAFETY: AVX-512 intrinsics only; the fn's `target_feature` attribute
    // guarantees the CPU support, and the two loads read exactly the bucket.
    unsafe {
        let cks = _mm512_set1_epi64(checksum as i64);
        let lo = _mm512_loadu_si512(entries.as_ptr().cast());
        let hi = _mm512_loadu_si512(entries.as_ptr().add(8).cast());
        let mlo = _mm512_cmp_epu64_mask(_mm512_srli_epi64(lo, 32), cks, _CMP_EQ_OQ);
        let mhi = _mm512_cmp_epu64_mask(_mm512_srli_epi64(hi, 32), cks, _CMP_EQ_OQ);
        mlo as u16 | ((mhi as u16) << 8)
    }
}

/// A generated candidate: the split position (where its 64-byte window
/// starts, the injection point), the match offset, and the forward match
/// length measured at generation (block-bounded). Consumers that price
/// candidates mid-span (the optimal parser) use the length as the span's
/// extent; the lazy strategies re-derive it live against their own anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LdmSeq {
    pub split: u64,
    /// The candidate distance, in `[1, window]` at the admission
    /// compare: nonzero by construction, kept unrepresentable here so a
    /// zero distance cannot re-enter the consumers candidate arithmetic
    /// (their 4-byte guard self-compares and would admit it).
    pub offset: NonZero<u32>,
    pub len: u32,
}

/// Captured fill state of an [`LdmState`] (see its `snapshot`/`restore`):
/// the tables plus the rolling-hash scalars a prefix-fill continuation
/// needs. Shared with the streaming core's shared prefix fill.
#[cfg(feature = "std")]
pub(super) struct LdmSnapshot {
    table: HugeBuf<u64>,
    bucket_offsets: Vec<u8>,
    rolling: u64,
    fed: u64,
    arm: u64,
}

#[cfg(feature = "std")]
impl LdmSnapshot {
    /// Whether two snapshots carry identical content (the shared prefix
    /// fill's exactness gate).
    #[cfg(test)]
    pub(super) fn same_as(&self, other: &LdmSnapshot) -> bool {
        self.table == other.table
            && self.bucket_offsets == other.bucket_offsets
            && self.rolling == other.rolling
            && self.fed == other.fed
            && self.arm == other.arm
    }
}

/// Bucketed split table plus the rolling hash state. The state is carried
/// across `fill`/`generate` calls of one frame or job; [`Self::restart`]
/// is the frame/job boundary.
pub(super) struct LdmState {
    /// Packed bucket entries: low 32 bits the biased position, high 32 the
    /// checksum. `ENTS_PER_BUCKET` entries per bucket, round-robin.
    table: HugeBuf<u64>,
    /// Insert cursor per bucket.
    bucket_offsets: Vec<u8>,
    /// Gear rolling hash, valid exactly up to `fed`.
    rolling: u64,
    /// Split trigger; the mask's bits sit at the top of the 64-byte window.
    stop_mask: u64,
    /// Bucket index mask (`hash_log - BUCKET_SIZE_LOG` bits).
    hash_mask: usize,
    /// Maximum candidate offset (the row's window).
    window: u64,
    /// Absolute position up to which the rolling hash has been fed.
    fed: u64,
    /// Entry floor: the last gear (re)arm's window start, below which no
    /// split may index.
    arm: u64,
    /// The tables carry a previous frame's/job's entries and must be
    /// zeroed before this span's first table touch (`restart` defers the
    /// clear here: RLE-class spans never touch the tables and never pay).
    stale: bool,
}

/// Frame-level cache of position-pure LDM splits for the stock per-job
/// strip prefill. A split's gear trigger and its 64-byte fingerprint depend
/// only on the window below it, so every job whose window covers those
/// bytes scans the same splits; overlapping windows of one frame would
/// re-scan and re-fingerprint them per job. Each cached chunk holds one
/// 64 KiB slice of absolute frame split positions with the fingerprint
/// computed while the scan bytes are hot, packed as
/// `offset:16 | fp_low:16 | checksum:32`. A job still runs its own restart,
/// deferred clear and ascending inserts over its own window, so its table,
/// `rolling`, `fed` and `arm` match the uncached fill exactly.
#[cfg(feature = "std")]
pub(crate) struct LdmSplitCache {
    chunks: Box<[SplitChunk]>,
    ready: (std::sync::Mutex<()>, std::sync::Condvar),
}

#[cfg(feature = "std")]
const SPLIT_EMPTY: u8 = 0;
#[cfg(feature = "std")]
const SPLIT_BUILDING: u8 = 1;
#[cfg(feature = "std")]
const SPLIT_READY: u8 = 2;

/// One cached chunk's publication cell: `splits` is written only by the
/// thread that wins the `SPLIT_EMPTY -> SPLIT_BUILDING` claim and only
/// before the `SPLIT_READY` Release store; readers load `SPLIT_READY`
/// with Acquire before touching it, and it is immutable afterwards.
#[cfg(feature = "std")]
struct SplitChunk {
    state: core::sync::atomic::AtomicU8,
    splits: core::cell::UnsafeCell<Option<Box<[u64]>>>,
}

// SAFETY: the publication protocol above is the only mutation; an aborted
// claim resets the state to `SPLIT_EMPTY` without publishing.
#[cfg(feature = "std")]
unsafe impl Sync for LdmSplitCache {}

#[cfg(feature = "std")]
impl LdmSplitCache {
    /// Absolute frame bytes covered by one cached split chunk. The 64 KiB
    /// width keeps a split's in-chunk offset in 16 bits, so the packed
    /// entry holds the fingerprint and checksum in one `u64`.
    pub(crate) const CHUNK: usize = 1 << 16;
    /// Frame extent cached before longer frames fall back to the stock
    /// scan past the cap (512 MiB of frame, about 52 MiB of packed splits
    /// at the gear split rate).
    const MAX_CHUNKS: usize = 512 * 1024 * 1024 / Self::CHUNK;

    /// Chunks allocated for a frame whose length hint names an extent; a
    /// frame that streams past its hint fills past the cap by stock scan.
    pub(crate) fn new(frame_len_hint: Option<u64>) -> Self {
        let cap = frame_len_hint
            .map_or(Self::MAX_CHUNKS, |len| {
                usize::try_from(len.div_ceil(Self::CHUNK as u64))
                    .unwrap_or(Self::MAX_CHUNKS)
                    .min(Self::MAX_CHUNKS)
            })
            .max(1);
        Self::with_chunks(cap)
    }

    fn with_chunks(cap: usize) -> Self {
        let chunks = (0..cap)
            .map(|_| SplitChunk {
                state: core::sync::atomic::AtomicU8::new(SPLIT_EMPTY),
                splits: core::cell::UnsafeCell::new(None),
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            chunks,
            ready: (std::sync::Mutex::new(()), std::sync::Condvar::new()),
        }
    }

    #[inline]
    fn state(&self, index: usize) -> u8 {
        self.chunks[index].state.load(Ordering::Acquire)
    }

    #[inline]
    fn try_claim(&self, index: usize) -> bool {
        self.chunks[index]
            .state
            .compare_exchange(
                SPLIT_EMPTY,
                SPLIT_BUILDING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    fn publish(&self, index: usize, splits: Box<[u64]>) {
        // SAFETY: the caller won the Empty -> Building claim, so no reader
        // observes the box until the Release store below.
        unsafe { *self.chunks[index].splits.get() = Some(splits) };
        self.chunks[index]
            .state
            .store(SPLIT_READY, Ordering::Release);
        let _guard = self.ready.0.lock().unwrap();
        self.ready.1.notify_all();
    }

    fn abort_claim(&self, index: usize) {
        self.chunks[index]
            .state
            .store(SPLIT_EMPTY, Ordering::Release);
        let _guard = self.ready.0.lock().unwrap();
        self.ready.1.notify_all();
    }

    fn wait_ready(&self, index: usize) {
        loop {
            if self.state(index) != SPLIT_BUILDING {
                return;
            }
            let mut guard = self.ready.0.lock().unwrap();
            if self.state(index) != SPLIT_BUILDING {
                return;
            }
            guard = self.ready.1.wait(guard).unwrap();
            drop(guard);
        }
    }

    #[inline]
    fn splits(&self, index: usize) -> &[u64] {
        debug_assert_eq!(self.state(index), SPLIT_READY);
        // SAFETY: the Ready load (Acquire) pairs with the publisher's
        // Release store; the box is never written again.
        unsafe { (*self.chunks[index].splits.get()).as_deref().unwrap_or(&[]) }
    }
}

/// A chunk build claim, reset to empty if the build unwinds before
/// publishing (a stuck `SPLIT_BUILDING` would park every waiter).
#[cfg(feature = "std")]
struct SplitClaim<'a> {
    cache: &'a LdmSplitCache,
    index: usize,
    cstart: u64,
    committed: bool,
}

#[cfg(feature = "std")]
impl Drop for SplitClaim<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.cache.abort_claim(self.index);
        }
    }
}

/// Build and publish a batch of claimed chunks; an unwinding build drops
/// its claim, which resets the chunk to empty and wakes waiters.
#[cfg(feature = "std")]
fn build_claims(claims: &mut [SplitClaim<'_>], win: &[u8], abs_base: u64, stop_mask: u64) {
    for claim in claims {
        if !claim.committed {
            let splits = build_split_chunk(win, abs_base, claim.cstart, stop_mask);
            claim.cache.publish(claim.index, splits);
            claim.committed = true;
        }
    }
}

/// Pack a split's in-chunk offset and fingerprint into one cache entry.
/// `fp`'s low 16 bits cover every LDM bucket mask (`hash_log <= 20` gives
/// at most 16 bucket bits); `hash_splits`' checksum is the high 32.
#[cfg(feature = "std")]
#[inline(always)]
fn pack_split(offset: u16, fp: u64) -> u64 {
    u64::from(offset) | ((fp & 0xffff) << 16) | ((fp >> 32) << 32)
}

/// Fingerprint dispatch over one split window.
#[cfg(feature = "std")]
#[inline]
fn split_fp_any(win: &[u8], idx: usize) -> u64 {
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    if avx512_fp_ok() {
        // SAFETY: the caller bounds `idx + 64 <= win.len()`.
        return unsafe { split_fp_avx512(win, idx) };
    }
    LdmState::split_fp(win, idx)
}

/// Test the fill's reachable `u64` header: the cached format packs the
/// fingerprint's bucket bits into 16 bits.
#[cfg(feature = "std")]
const SPLIT_CACHE_MAX_MASK: usize = 0xffff;

/// Scan the splits of absolute frame range `[split_lo, split_hi)` from a
/// window view whose byte 0 sits at absolute frame offset `abs_base`,
/// emitting each split's view position and fingerprint. Starts with a
/// neutral rolling state: the first 64 fed bytes shift that state out
/// before the first split can trigger, so every emitted split equals the
/// stock strip scan's position-pure trigger.
#[cfg(feature = "std")]
fn scan_split_range(
    win: &[u8],
    abs_base: u64,
    split_lo: u64,
    split_hi: u64,
    stop_mask: u64,
    mut emit: impl FnMut(u64, u64),
) {
    if split_hi <= split_lo {
        return;
    }
    let base = split_lo - abs_base;
    let end = base + (split_hi - split_lo) + (MIN_MATCH_LENGTH as u64 - 1);
    debug_assert!(end as usize <= win.len());
    let mut rolling = 0u64;
    let mut batch = [0u64; BATCH_SIZE];
    let mut pos = base;
    while pos < end {
        let (n, count) = gear_scan(win, 0, pos, end, base, stop_mask, &mut rolling, &mut batch);
        for &split in &batch[..count] {
            emit(split, split_fp_any(win, split as usize));
        }
        pos += n as u64;
    }
}

/// Build one cached chunk's packed splits for the absolute split range
/// `[chunk_abs, chunk_abs + CHUNK)` from the builder's view, fingerprinting
/// each split while the scan bytes are hot. The caller guarantees the view
/// holds bytes through `chunk_abs + CHUNK + MIN_MATCH_LENGTH - 1`.
#[cfg(feature = "std")]
fn build_split_chunk(win: &[u8], abs_base: u64, chunk_abs: u64, stop_mask: u64) -> Box<[u64]> {
    let base = chunk_abs - abs_base;
    let end = base + LdmSplitCache::CHUNK as u64 + (MIN_MATCH_LENGTH as u64 - 1);
    debug_assert!(end as usize <= win.len());
    let mut out: Vec<u64> = Vec::with_capacity(LdmSplitCache::CHUNK / 64 + 256);
    let mut rolling = 0u64;
    let mut batch = [0u64; BATCH_SIZE];
    let mut pos = base;
    while pos < end {
        let (n, count) = gear_scan(win, 0, pos, end, base, stop_mask, &mut rolling, &mut batch);
        for &split in &batch[..count] {
            let fp = split_fp_any(win, split as usize);
            out.push(pack_split((split - base) as u16, fp));
        }
        pos += n as u64;
    }
    out.into_boxed_slice()
}

/// The cached fill's insert loop: every split's bucket and cursor are
/// prefetched as it enters a 32-entry ring and inserted when it leaves,
/// keeping the prefetch-to-use distance at 32 inserts instead of a burst
/// of 64 prefetches that overflows the fill buffers. Insert order stays
/// ascending, so the round-robin table state matches the stock fill's.
#[cfg(feature = "std")]
struct SplitInserts<'a> {
    ldm: &'a mut LdmState,
    splits: [u64; LOOKAHEAD],
    pairs: [(u32, u32); LOOKAHEAD],
    head: usize,
    len: usize,
}

#[cfg(feature = "std")]
const LOOKAHEAD: usize = 32;

#[cfg(feature = "std")]
impl SplitInserts<'_> {
    #[inline(always)]
    fn push(&mut self, split: u64, hash: u32, checksum: u32) {
        prefetch_bucket(self.ldm.table.as_ptr(), hash as usize);
        prefetch_offset(self.ldm.bucket_offsets.as_ptr(), hash as usize);
        if self.len == LOOKAHEAD {
            let head = self.head;
            let (old_hash, old_cks) = self.pairs[head];
            // SAFETY: `old_hash` was masked with `self.ldm.hash_mask`.
            unsafe {
                self.ldm
                    .insert_masked(old_hash as usize, self.splits[head], old_cks)
            };
            self.splits[head] = split;
            self.pairs[head] = (hash, checksum);
            self.head = (head + 1) & (LOOKAHEAD - 1);
        } else {
            let slot = (self.head + self.len) & (LOOKAHEAD - 1);
            self.splits[slot] = split;
            self.pairs[slot] = (hash, checksum);
            self.len += 1;
        }
    }

    #[inline(always)]
    fn flush(&mut self) {
        while self.len != 0 {
            let head = self.head;
            let (hash, checksum) = self.pairs[head];
            // SAFETY: `hash` was masked with `self.ldm.hash_mask`.
            unsafe {
                self.ldm
                    .insert_masked(hash as usize, self.splits[head], checksum)
            };
            self.head = (head + 1) & (LOOKAHEAD - 1);
            self.len -= 1;
        }
    }
}

/// Copy one LDM bucket table into an adopter through the non-temporal
/// store kernel: the table streams to the worker's own DRAM copy, so the
/// destination's read-for-ownership half is dead traffic beside the read
/// pump and the concurrent parses.
#[cfg(feature = "std")]
fn copy_table(dst: &mut [u64], src: &[u64]) {
    debug_assert_eq!(dst.len(), src.len());
    let len = size_of_val(src);
    // SAFETY: both spans are initialized `u64` tables of equal length,
    // reinterpreted as bytes for the copy kernel; the caller's borrows
    // make the two spans disjoint.
    let (s, d) = unsafe {
        let s = core::slice::from_raw_parts(src.as_ptr().cast::<u8>(), len);
        let d = core::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), len);
        (s, d)
    };
    crate::common::nt_copy::copy(s, d);
}

/// The position shift of one packed LDM entry: a zero low word stays
/// untouched (the empty-slot and bias-wrap encoding, see
/// [`LdmState::copy_from_shifted`]).
#[cfg(feature = "std")]
#[inline(always)]
fn shift_entry(s: u64, shift: u32) -> u64 {
    if s as u32 == 0 {
        s
    } else {
        (s & 0xffff_ffff_0000_0000) | ((s as u32).wrapping_sub(shift) as u64)
    }
}

/// Whether this CPU takes the AVX2 shift-copy kernel (under the runtime
/// tier clamp).
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[inline]
fn avx2_ok() -> bool {
    use crate::common::simd::{self, SimdTier};
    simd::allows(SimdTier::Avx2) && std::is_x86_feature_detected!("avx2")
}

/// Fused copy and position shift for a shifted LDM adoption: one NT-store
/// pass over the table with the wrapping low-word subtract in registers,
/// replacing the temporal copy plus the destination rewrite pass.
#[cfg(feature = "std")]
fn copy_shift_table(dst: &mut [u64], src: &[u64], shift: u32) {
    debug_assert_eq!(dst.len(), src.len());
    if shift == 0 {
        copy_table(dst, src);
        return;
    }
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        if avx512_mask_ok() {
            // SAFETY: both spans are initialized tables of equal length;
            // the kernel reads `src` and writes only `dst`.
            unsafe { shift_copy_avx512(src.as_ptr(), dst.as_mut_ptr(), src.len(), shift) };
            return;
        }
        if avx2_ok() {
            // SAFETY: same contract as the AVX-512 kernel.
            unsafe { shift_copy_avx2(src.as_ptr(), dst.as_mut_ptr(), src.len(), shift) };
            return;
        }
    }
    for (d, &s) in dst.iter_mut().zip(src) {
        *d = shift_entry(s, shift);
    }
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx512f")]
unsafe fn shift_copy_avx512(src: *const u64, dst: *mut u64, len: usize, shift: u32) {
    use core::arch::x86_64::*;
    let head = (((64 - ((dst as usize) & 63)) & 63) / 8).min(len);
    let mut i = 0usize;
    // SAFETY: `i < head <= len` bounds both tables.
    while i < head {
        unsafe { *dst.add(i) = shift_entry(*src.add(i), shift) };
        i += 1;
    }
    // SAFETY: `dst.add(i)` is 64-byte aligned by the head, and `i + 8 <= len`
    // bounds both tables for each 64-byte load/store.
    unsafe {
        let vshift = _mm512_set1_epi64(shift as i64);
        let zero = _mm512_setzero_si512();
        while i + 8 <= len {
            let v = _mm512_loadu_si512(src.add(i).cast());
            let sub = _mm512_sub_epi32(v, vshift);
            let eq = _mm512_cmpeq_epi32_mask(v, zero);
            let out = _mm512_mask_mov_epi32(sub, eq, v);
            _mm512_stream_si512(dst.add(i).cast(), out);
            i += 8;
        }
        while i < len {
            *dst.add(i) = shift_entry(*src.add(i), shift);
            i += 1;
        }
        _mm_sfence();
    }
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx2")]
unsafe fn shift_copy_avx2(src: *const u64, dst: *mut u64, len: usize, shift: u32) {
    use core::arch::x86_64::*;
    let head = (((32 - ((dst as usize) & 31)) & 31) / 8).min(len);
    let mut i = 0usize;
    // SAFETY: `i < head <= len` bounds both tables.
    while i < head {
        unsafe { *dst.add(i) = shift_entry(*src.add(i), shift) };
        i += 1;
    }
    // SAFETY: `dst.add(i)` is 32-byte aligned by the head, and `i + 4 <= len`
    // bounds both tables for each 32-byte load/store.
    unsafe {
        let vshift = _mm256_set1_epi64x(shift as i64);
        let zero = _mm256_setzero_si256();
        while i + 4 <= len {
            let v = _mm256_loadu_si256(src.add(i).cast());
            let sub = _mm256_sub_epi32(v, vshift);
            let eq = _mm256_cmpeq_epi32(v, zero);
            let out = _mm256_blendv_epi8(sub, v, eq);
            _mm256_stream_si256(dst.add(i).cast(), out);
            i += 4;
        }
        while i < len {
            *dst.add(i) = shift_entry(*src.add(i), shift);
            i += 1;
        }
        _mm_sfence();
    }
}

impl LdmState {
    /// Build a state holding one window of splits: `hash_log` entries at
    /// one split per `2^HASH_RATE_LOG` bytes covers `window` exactly
    /// (C's `ZSTD_ldm_adjustParameters` for the lazy family).
    pub fn new(window_log: u32, window: u64) -> Self {
        let hash_log = window_log
            .saturating_sub(HASH_RATE_LOG)
            .clamp(BUCKET_SIZE_LOG + 3, 20);
        let buckets = 1usize << (hash_log - BUCKET_SIZE_LOG);
        Self {
            table: HugeBuf::zeroed(buckets * ENTS_PER_BUCKET),
            bucket_offsets: alloc::vec![0u8; buckets],
            rolling: !(u32::MAX as u64),
            stop_mask: GEAR_STOP_MASK,
            hash_mask: (1usize << (hash_log - BUCKET_SIZE_LOG)) - 1,
            window,
            fed: 0,
            arm: 0,
            stale: false,
        }
    }

    /// Frame or job boundary: drop every table entry (a pooled matcher's
    /// output must not depend on earlier jobs — the clear itself is
    /// deferred to the first table touch, see `stale`) and re-arm the
    /// hash fresh at `pos`, the base the next `fill`/`generate` starts
    /// from (a 64-byte blind spot per boundary, C's per-chunk reset).
    pub fn restart(&mut self, pos: u64) {
        self.rolling = !(u32::MAX as u64);
        self.fed = pos;
        self.arm = pos;
        self.stale = true;
    }

    /// The deferred restart clear, ahead of this span's first table touch.
    fn ensure_fresh(&mut self) {
        if self.stale {
            self.table.fill(0);
            self.bucket_offsets.fill(0);
            self.stale = false;
        }
    }

    /// The configured reach (the row window; table sizing key).
    pub fn window(&self) -> u64 {
        self.window
    }

    /// Whether the deferred restart clear is still pending (table content
    /// dead until the first touch); the seed-image cache captures the
    /// distinction.
    #[cfg(feature = "std")]
    pub(super) fn is_stale(&self) -> bool {
        self.stale
    }

    /// The bucket layout and fill state as a plain record for the
    /// `cfg_dump` probe.
    #[cfg(feature = "cfg_dump")]
    pub(super) fn cfg_snapshot(&self) -> super::cfg_dump::LdmCfg {
        super::cfg_dump::LdmCfg {
            buckets: self.hash_mask + 1,
            ents_per_bucket: ENTS_PER_BUCKET,
            window: self.window,
            fed: self.fed,
            arm: self.arm,
            stale: self.stale,
        }
    }

    #[cfg(feature = "std")]
    /// Capture the fill state for [`Self::restore`]: exactly the parts a
    /// prefix-fill continuation needs (`window`/`stop_mask`/`hash_mask`
    /// derive from the row params both sides share). The state must not
    /// be `stale` (an unfilled restart carries no content to share).
    pub(super) fn snapshot(&self) -> LdmSnapshot {
        debug_assert!(!self.stale);
        LdmSnapshot {
            table: self.table.clone(),
            bucket_offsets: self.bucket_offsets.clone(),
            rolling: self.rolling,
            fed: self.fed,
            arm: self.arm,
        }
    }

    #[cfg(feature = "std")]
    /// Adopt a snapshot: the tables and rolling state of a fill that ran
    /// `[0, fed)`, replacing this state's content wholesale. The next
    /// `fill` continues seamlessly from `fed`: the fill is a pure
    /// function of the bytes and the insert order, so an incremental
    /// fill equals a from-scratch one over the union span.
    pub(super) fn restore(&mut self, snap: &LdmSnapshot) {
        debug_assert_eq!(self.table.len(), snap.table.len());
        self.table.clone_from(&snap.table);
        self.bucket_offsets.clone_from(&snap.bucket_offsets);
        self.rolling = snap.rolling;
        self.fed = snap.fed;
        self.arm = snap.arm;
        self.stale = false;
    }

    #[cfg(feature = "std")]
    /// Adopt another state's fill content in place (the stream core's
    /// shared prefix walk, see `MtEncoderCore::fast_prefix`): the same
    /// exact copy as [`Self::restore`] without taking an
    /// [`LdmSnapshot`]. The table streams through the non-temporal copy
    /// kernel (see [`copy_table`]).
    pub(super) fn copy_from(&mut self, other: &LdmState) {
        debug_assert_eq!(self.table.len(), other.table.len());
        debug_assert_eq!(self.window, other.window);
        debug_assert_eq!(self.stop_mask, other.stop_mask);
        debug_assert_eq!(self.hash_mask, other.hash_mask);
        copy_table(&mut self.table, &other.table);
        self.bucket_offsets.clone_from(&other.bucket_offsets);
        self.rolling = other.rolling;
        self.fed = other.fed;
        self.arm = other.arm;
        self.stale = other.stale;
    }

    #[cfg(feature = "std")]
    /// [`Self::copy_from`] with every stored position shifted by `-origin`
    /// into a job view's coordinates (the same wrapping shift as
    /// [`Self::restore_shifted`], applied in place).
    pub(super) fn copy_from_shifted(&mut self, other: &LdmState, origin: u64) {
        if origin == 0 {
            self.copy_from(other);
            return;
        }
        debug_assert_eq!(self.table.len(), other.table.len());
        debug_assert_eq!(self.window, other.window);
        debug_assert_eq!(self.stop_mask, other.stop_mask);
        debug_assert_eq!(self.hash_mask, other.hash_mask);
        copy_shift_table(&mut self.table, &other.table, origin as u32);
        self.bucket_offsets.clone_from(&other.bucket_offsets);
        self.rolling = other.rolling;
        self.fed = other.fed.saturating_sub(origin);
        self.arm = other.arm.saturating_sub(origin);
        self.stale = other.stale;
    }

    #[cfg(feature = "std")]
    /// Adopt a snapshot shifted into view coordinates (the pledged
    /// stream's windowed-band adopter, see `windowed_ldm_prefill`): the
    /// stream's job views are strip-based — src's index 0 is the job's
    /// strip base — while the publisher's snapshots are absolute, so
    /// the adopter shifts every stored position by `-origin` on the way
    /// in. The table is content-hash keyed and the stored positions
    /// live only in offset differences, so the uniform wrapping shift
    /// is exact; an entry below the view's base wraps far beyond the
    /// window reach and dies on the distance filter there — exactly the
    /// dead band the window would have filtered anyway — while a packed
    /// `0` (the empty slot, or the bias wrap a dead entry already is)
    /// stays zero. A below-base snapshot's shifted `fed` is negative and
    /// saturates to zero; `fill`'s `fed < base` rearm then derives the
    /// rolling hash from the bytes exactly like the unshifted
    /// below-base rearm.
    pub(super) fn restore_shifted(&mut self, snap: &LdmSnapshot, origin: u64) {
        debug_assert_eq!(self.table.len(), snap.table.len());
        self.table.clone_from(&snap.table);
        let shift = origin as u32;
        if shift != 0 {
            for slot in self.table.iter_mut() {
                if *slot as u32 != 0 {
                    *slot = (*slot & 0xffff_ffff_0000_0000)
                        | ((*slot as u32).wrapping_sub(shift)) as u64;
                }
            }
        }
        self.bucket_offsets.clone_from(&snap.bucket_offsets);
        self.rolling = snap.rolling;
        self.fed = snap.fed.saturating_sub(origin);
        self.arm = snap.arm.saturating_sub(origin);
        self.stale = false;
    }

    /// Absolute position up to which the rolling hash has been fed (the
    /// resume point of a continuation fill).
    pub(super) fn fed(&self) -> u64 {
        self.fed
    }

    /// The bucket's 16 entries for a masked bucket index.
    #[inline(always)]
    unsafe fn bucket_masked(&self, hash: usize) -> &[u64; ENTS_PER_BUCKET] {
        debug_assert!(hash <= self.hash_mask);
        // SAFETY: `hash <= hash_mask`, and the table holds
        // `(hash_mask + 1) * ENTS_PER_BUCKET` entries.
        unsafe {
            &*(self.table.as_ptr().add(hash * ENTS_PER_BUCKET) as *const [u64; ENTS_PER_BUCKET])
        }
    }

    /// Round-robin insert (C's `ZSTD_ldm_insertEntry`) for a masked bucket
    /// index.
    #[inline(always)]
    unsafe fn insert_masked(&mut self, hash: usize, pos: u64, checksum: u32) {
        debug_assert!(hash <= self.hash_mask);
        // SAFETY: `hash <= hash_mask`; both arrays hold one slot per
        // bucket, and the cursor is masked to `[0, ENTS_PER_BUCKET)`.
        unsafe {
            let cur = *self.bucket_offsets.get_unchecked(hash) as usize;
            *self.table.get_unchecked_mut(hash * ENTS_PER_BUCKET + cur) =
                (checksum as u64) << 32 | pack_pos(pos) as u64;
            *self.bucket_offsets.get_unchecked_mut(hash) =
                ((cur + 1) & (ENTS_PER_BUCKET - 1)) as u8;
        }
    }

    /// Feed the rolling hash over the 64 bytes ending at `pos` without
    /// registering splits (C's `ZSTD_ldm_gear_reset`); the window start
    /// becomes the entry floor.
    fn gear_rearm(&mut self, win: &[u8], win_base: u64, pos: u64) {
        let mut hash = self.rolling;
        let idx = (pos - MIN_MATCH_LENGTH as u64 - win_base) as usize;
        for k in 0..MIN_MATCH_LENGTH {
            hash = (hash << 1).wrapping_add(GEAR_TAB.0[win[idx + k] as usize]);
        }
        self.rolling = hash;
        self.fed = pos;
        self.arm = pos - MIN_MATCH_LENGTH as u64;
    }

    /// Feed `[base, end)` (absolute positions into `win`), collecting up
    /// to [`BATCH_SIZE`] split entry positions ≥ `floor`. Returns the fed
    /// byte count; a full batch stops early so its splits are inserted
    /// before the state runs ahead (C's `ZSTD_ldm_gear_feed`).
    ///
    /// Outlined on purpose: inlined into `generate` the per-byte loop
    /// spilled its base pointers to the stack (two loads per byte plus a
    /// table-base LEA inside the loop); standalone the register file holds
    /// the whole loop state. Called once per batch (~4 KiB), so the call
    /// overhead is noise.
    #[inline(never)]
    fn gear_feed(
        &mut self,
        win: &[u8],
        win_base: u64,
        base: u64,
        end: u64,
        floor: u64,
        splits: &mut [u64; BATCH_SIZE],
    ) -> (usize, usize) {
        debug_assert_eq!(self.fed, base);
        let mut hash = self.rolling;
        let (n, count) = gear_scan(
            win,
            win_base,
            base,
            end,
            floor,
            self.stop_mask,
            &mut hash,
            splits,
        );
        // Re-arm the batch margin past the staged count (see `batch_poison`).
        #[cfg(debug_assertions)]
        batch_poison::fill(splits, count);
        self.rolling = hash;
        self.fed = base + n as u64;
        (n, count)
    }

    /// Fingerprint a split's 64-byte window: eight multiply-xor lanes,
    /// one per 8-byte tile, so the fold covers the whole window, plus
    /// one avalanche step. A checksum hit becomes a candidate only
    /// through `extend_match`'s byte-level verification, and a true
    /// 64-byte match checksums equal. The tile lanes make the
    /// fingerprint a function of all 64 bytes, so structured records
    /// sharing a short prefix stay distinct and the table keeps real
    /// twins. Independent of the gear state (a fingerprint correlated
    /// with the trigger condition shifts with the split placement —
    /// the fold-derived candidate measured a dll100 no-latch size
    /// regression while this form tracks a fresh XXH64 of the window
    /// to within noise, at a fraction of its serial-multiply latency).
    /// Quality on dll-class data: false checksum matches read 0.02
    /// per kilo-split on dll32 and 0.17 on dll100, twin retention
    /// equal or better.
    #[inline(always)]
    fn split_fp(win: &[u8], idx: usize) -> u64 {
        let w = &win[idx..idx + MIN_MATCH_LENGTH];
        let lane = |k: usize| u64::from_le_bytes(w[k * 8..k * 8 + 8].try_into().unwrap());
        let acc = lane(0).wrapping_mul(0xa076_1d64_78bd_642f)
            ^ lane(1).wrapping_mul(0xe703_7ed1_a0b4_28db)
            ^ lane(2).wrapping_mul(0x8ebc_6af0_9c88_c6e3)
            ^ lane(3).wrapping_mul(0x5899_65cc_7587_4f13)
            ^ lane(4).wrapping_mul(0x1d8e_4e27_c47d_124f)
            ^ lane(5).wrapping_mul(0xeb44_acca_b455_d165)
            ^ lane(6).wrapping_mul(0xc685_6960_5a92_1e65)
            ^ lane(7).wrapping_mul(0x7394_4f5b_82d3_8245);
        let x = (acc ^ (acc >> 31)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x ^ (x >> 29)
    }

    /// (bucket, checksum) of a split whose window starts at `win[idx]`.
    #[cfg(test)]
    #[inline(always)]
    fn window_hash(&self, win: &[u8], idx: usize) -> (usize, u32) {
        let fp = Self::split_fp(win, idx);
        (fp as usize & self.hash_mask, (fp >> 32) as u32)
    }

    /// Index every split of `[base, end)` without matching — the
    /// prefill/dictionary path (C's `ZSTD_ldm_fillHashTable`). `end` must
    /// sit at the window buffer's end (the block model), like generate.
    /// A fed gap below `base` (gated blocks the driver skipped filling)
    /// re-arms at `base` — the same reset `generate` applies — so the
    /// rolling hash never runs stale; the gap's bytes stay unindexed.
    pub fn fill(&mut self, win: &[u8], win_base: u64, base: u64, end: u64) {
        self.ensure_fresh();
        if self.fed < base {
            if base >= win_base + MIN_MATCH_LENGTH as u64 {
                self.gear_rearm(win, win_base, base);
            } else {
                self.fed = base;
                self.arm = base;
            }
        }
        #[cfg(feature = "std")]
        if end - base >= PARALLEL_FILL_MIN {
            // The registration spans the whole dispatch, both arms: a fill
            // starting concurrently reads it and sizes its lanes from the same
            // core budget. Released on every exit, panic included.
            with_fill_in_flight(|| {
                let lanes = parallel_fill_lanes();
                if lanes > 1 {
                    self.fill_parallel(win, win_base, base, end, lanes);
                } else {
                    self.fill_serial(win, win_base, base, end);
                }
            });
            return;
        }
        self.fill_serial(win, win_base, base, end);
    }

    /// Cached fill of `[base, end)` from a view whose index 0 sits at absolute
    /// frame offset `abs_base` (the caller holds the view through `end`):
    /// [`Self::fill`]'s geometry with the position-pure split scan shared
    /// through `cache` (see [`LdmSplitCache`]). The view-relative position of
    /// every split is its absolute offset minus `abs_base`. Chunks whose
    /// trailing window this view does not hold, or that lie past the cache's
    /// extent, run the stock scan over their clipped split range; every split
    /// is inserted in ascending position order with this state's own restart
    /// clear, so the table, `rolling`, `fed` and `arm` equal the stock fill's.
    /// A `base` past 0 continues a seeded state (the windowed snapshot
    /// adopters), whose rolling hash is already exact at `base`.
    #[cfg(feature = "std")]
    pub(super) fn fill_cached(
        &mut self,
        win: &[u8],
        base: u64,
        end: u64,
        cache: &LdmSplitCache,
        abs_base: u64,
    ) {
        debug_assert_eq!(end as usize, win.len());
        debug_assert!(base <= end);
        if self.hash_mask > SPLIT_CACHE_MAX_MASK || end < MIN_MATCH_LENGTH as u64 {
            // A bucket mask wider than the packed fingerprint field, or a
            // span too short for the exit fold: stock fill.
            return self.fill(win, 0, base, end);
        }
        self.ensure_fresh();
        if self.fed < base {
            if base >= MIN_MATCH_LENGTH as u64 {
                self.gear_rearm(win, 0, base);
            } else {
                self.fed = base;
                self.arm = base;
            }
        }
        if base >= end {
            return;
        }
        let floor = self.arm;
        let split_lo = abs_base + floor.max(base.saturating_sub(MIN_MATCH_LENGTH as u64 - 1));
        let split_hi = abs_base + (end - MIN_MATCH_LENGTH as u64) + 1;
        let stop_mask = self.stop_mask;
        let hash_mask = self.hash_mask;
        if split_lo >= split_hi {
            // No split can fire in this span: keep the stock rolling fold
            // (a short or re-armed span is not the position-pure last-64
            // fold).
            return self.fill(win, 0, base, end);
        }
        // Count this fill against the concurrent-fill budget so its build
        // lanes divide the free cores with every other running fill.
        let _inflight = FillInFlight::new();
        let inflight = FILLS_IN_FLIGHT.load(Ordering::Relaxed).max(1);
        let lanes = (machine_cores() / inflight).clamp(1, 4);
        let view_end_abs = abs_base + end;
        let chunk = LdmSplitCache::CHUNK as u64;
        let first_chunk = split_lo / chunk;
        let last_chunk = split_hi.div_ceil(chunk).saturating_sub(1);
        let chunk_count = cache.chunks.len() as u64;
        let buildable = |cstart: u64| {
            cstart >= abs_base && cstart + chunk + (MIN_MATCH_LENGTH as u64 - 1) <= view_end_abs
        };
        // Pass 1: claim and build every needed chunk this view can build.
        // Claims come in small batches so concurrent jobs interleave over
        // the frame instead of one job taking its whole window, and each
        // batch builds across the free-core lane budget before pass 2.
        let batch_target = (lanes * 48).max(16);
        let mut ci = first_chunk;
        while ci <= last_chunk {
            let mut claims: Vec<SplitClaim<'_>> = Vec::with_capacity(batch_target);
            while ci <= last_chunk && claims.len() < batch_target {
                if ci < chunk_count {
                    let idx = ci as usize;
                    let cstart = ci * chunk;
                    if buildable(cstart) && cache.state(idx) == SPLIT_EMPTY && cache.try_claim(idx)
                    {
                        claims.push(SplitClaim {
                            cache,
                            index: idx,
                            cstart,
                            committed: false,
                        });
                    }
                }
                ci += 1;
            }
            if claims.is_empty() {
                continue;
            }
            if lanes > 1 && claims.len() >= lanes * 4 {
                let per = claims.len().div_ceil(lanes);
                std::thread::scope(|scope| {
                    for (lane, slice) in claims.chunks_mut(per).enumerate() {
                        if lane == 0 {
                            build_claims(slice, win, abs_base, stop_mask);
                        } else {
                            scope.spawn(move || build_claims(slice, win, abs_base, stop_mask));
                        }
                    }
                });
            } else {
                build_claims(&mut claims, win, abs_base, stop_mask);
            }
        }
        // Pass 2: insert this job's window splits in ascending order.
        {
            let mut sink = SplitInserts {
                ldm: self,
                splits: [0u64; LOOKAHEAD],
                pairs: [(0u32, 0u32); LOOKAHEAD],
                head: 0,
                len: 0,
            };
            let mut ci = first_chunk;
            while ci <= last_chunk {
                let cstart = ci * chunk;
                let need_lo = split_lo.max(cstart);
                let need_hi = split_hi.min(cstart + chunk);
                let idx = ci as usize;
                let mut cached = false;
                if ci < chunk_count {
                    loop {
                        match cache.state(idx) {
                            SPLIT_READY => {
                                cached = true;
                                break;
                            },
                            SPLIT_BUILDING => cache.wait_ready(idx),
                            _ => {
                                if buildable(cstart) && cache.try_claim(idx) {
                                    let mut claim = SplitClaim {
                                        cache,
                                        index: idx,
                                        cstart,
                                        committed: false,
                                    };
                                    let splits =
                                        build_split_chunk(win, abs_base, cstart, stop_mask);
                                    cache.publish(idx, splits);
                                    claim.committed = true;
                                    cached = true;
                                }
                                break;
                            },
                        }
                    }
                }
                if cached {
                    let splits = cache.splits(idx);
                    let off_lo = need_lo - cstart;
                    let off_hi = need_hi - cstart;
                    let lo = splits.partition_point(|&v| u64::from(v & 0xffff) < off_lo);
                    let hi = splits.partition_point(|&v| u64::from(v & 0xffff) < off_hi);
                    for &v in &splits[lo..hi] {
                        let off = v & 0xffff;
                        let fp_low = ((v >> 16) & 0xffff) as usize;
                        let checksum = (v >> 32) as u32;
                        sink.push(
                            cstart + off - abs_base,
                            (fp_low & hash_mask) as u32,
                            checksum,
                        );
                    }
                } else {
                    scan_split_range(win, abs_base, need_lo, need_hi, stop_mask, |split, fp| {
                        sink.push(split, ((fp as usize) & hash_mask) as u32, (fp >> 32) as u32);
                    });
                }
                ci += 1;
            }
            sink.flush();
        }
        self.rolling = gear_entry(win, 0, end);
        self.fed = end;
    }

    /// The shared prefix walk's fill entry (see `encoder_mt`'s
    /// `LdmPrefixWalk`): like [`Self::fill`] with the walk's lane override
    /// honored down to [`WALK_PARALLEL_MIN`], so a 4 MiB capture-band gap
    /// spreads its gear scan across the walk's idle-core budget. The split
    /// set is position-pure (same contract as [`Self::fill_parallel`]); the
    /// stock [`Self::fill`] dispatch stays untouched for every other
    /// caller, and spans below the threshold keep its path.
    #[cfg(feature = "std")]
    pub(crate) fn fill_walk(&mut self, win: &[u8], win_base: u64, base: u64, end: u64) {
        let lanes = prefix_fill_lanes();
        if lanes > 1 && end - base >= WALK_PARALLEL_MIN {
            self.ensure_fresh();
            if self.fed < base {
                if base >= win_base + MIN_MATCH_LENGTH as u64 {
                    self.gear_rearm(win, win_base, base);
                } else {
                    self.fed = base;
                    self.arm = base;
                }
            }
            if end - base >= PARALLEL_FILL_MIN {
                with_fill_in_flight(|| self.fill_parallel(win, win_base, base, end, lanes));
            } else {
                // The walk serializes its own fills, so a sub-threshold walk
                // gap has no concurrent fill to size lanes against and skips
                // the registration.
                self.fill_parallel(win, win_base, base, end, lanes);
            }
            return;
        }
        self.fill(win, win_base, base, end);
    }

    /// [`Self::fill`]'s stock one-lane scan-and-insert loop.
    fn fill_serial(&mut self, win: &[u8], win_base: u64, base: u64, end: u64) {
        #[cfg(feature = "std")]
        debug_assert!(
            end - base < PARALLEL_FILL_MIN || FILLS_IN_FLIGHT.load(Ordering::Relaxed) > 0,
            "a gated fill runs under its in-flight registration"
        );
        self.ensure_fresh();
        let mut splits = [0u64; BATCH_SIZE];
        let mut pairs = [(0u32, 0u32); BATCH_SIZE];
        let mut pos = base;
        while pos < end {
            let floor = self.arm.max(win_base);
            let (n, count) = self.gear_feed(win, win_base, pos, end, floor, &mut splits);
            hash_splits(
                win,
                win_base,
                self.hash_mask,
                &splits[..count],
                &mut pairs[..count],
            );
            for &(hash, _) in &pairs[..count] {
                prefetch_bucket(self.table.as_ptr(), hash as usize);
                prefetch_offset(self.bucket_offsets.as_ptr(), hash as usize);
            }
            for (&split, &(hash, checksum)) in splits[..count].iter().zip(pairs[..count].iter()) {
                // SAFETY: `hash` was masked with `self.hash_mask`.
                unsafe { self.insert_masked(hash as usize, split, checksum) };
            }
            #[cfg(debug_assertions)]
            batch_poison::assert(&splits, count, "ldm fill batch");
            pos += n as u64;
        }
    }

    /// The parallel large-span fill (spans of [`PARALLEL_FILL_MIN`] and
    /// up — the windowed capture's job-start spans). The gear trigger
    /// tests the state's top [`HASH_RATE_LOG`] bits, so the state at any
    /// position is a function of exactly the last
    /// [`MIN_MATCH_LENGTH`] bytes: every checkpoint value is
    /// position-pure, and the split set of `[base, end)` is independent
    /// of how the scan is partitioned. Each lane therefore scans its own
    /// chunk — entering at the fold of the 64 bytes below its start,
    /// which equals the serial state there exactly (any earlier
    /// contribution has shifted out; lane zero keeps the true re-armed
    /// state) — staging its splits with their fingerprints; the joiner
    /// then inserts the concatenation in position order, which is the
    /// stock loop's insert order, so the table contents, `rolling` and
    /// `fed` are bit-identical to [`Self::fill_serial`]'s. Deterministic
    /// in the input alone: no lane interleaving reaches the table.
    /// `lanes` is the caller's scheduling choice (the lane count cannot
    /// move the output); the lane count comes from
    /// [`parallel_fill_lanes`].
    #[cfg(feature = "std")]
    fn fill_parallel(&mut self, win: &[u8], win_base: u64, base: u64, end: u64, lanes: usize) {
        debug_assert!(end - base >= MIN_MATCH_LENGTH as u64);
        debug_assert!(
            end - base < PARALLEL_FILL_MIN || FILLS_IN_FLIGHT.load(Ordering::Relaxed) > 0,
            "a gated fill runs under its in-flight registration"
        );
        self.ensure_fresh();
        debug_assert!(lanes > 1);
        let floor = self.arm.max(win_base);
        let mask = self.stop_mask;
        let hash_mask = self.hash_mask;
        // Lane zero carries the first insert run on top of its scan, so it
        // takes half a helper's share (1 part to their 2, of `2*lanes-1`).
        let part = ((end - base) as usize).div_ceil(2 * lanes - 1) as u64;
        let chunk = 2 * part;
        let est = chunk as usize / MIN_MATCH_LENGTH + MIN_MATCH_LENGTH;
        let entry0 = self.rolling;
        std::thread::scope(|scope| {
            // Interior lanes on helper threads; lane zero stays inline
            // (and takes half a share below, carrying the first inserts).
            let mut handles = Vec::with_capacity(lanes - 1);
            for lane in 1..lanes {
                let start = base + part + (lane as u64 - 1) * chunk;
                let stop = (start + chunk).min(end);
                handles.push(scope.spawn(move || {
                    scan_lane(
                        win,
                        win_base,
                        start,
                        stop,
                        floor,
                        mask,
                        hash_mask,
                        gear_entry(win, win_base, start),
                        est,
                    )
                }));
            }
            let stop = (base + part).min(end);
            let first = scan_lane(
                win, win_base, base, stop, floor, mask, hash_mask, entry0, est,
            );
            // Lane zero's hits are the span's lowest positions, so they
            // can insert while the helper lanes still scan — order is
            // preserved whatever the helpers' progress (they never touch
            // the table).
            self.insert_hits(&first);
            for handle in handles {
                let hits = handle.join().unwrap();
                self.insert_hits(&hits);
            }
        });
        // The exit state is position-pure like every checkpoint: the fold
        // of the final 64 fed bytes (the span is far past any re-arm).
        self.rolling = gear_entry(win, win_base, end);
        self.fed = end;
    }

    /// The joiner's insert run over one lane's hits: position order
    /// inside the lane, and the lanes insert in chunk order — the stock
    /// loop's exact insert sequence. The stock loop interleaved these
    /// round-robin inserts with the next gear batch, hiding each miss
    /// under scanning compute; standing alone the run's misses overlap
    /// themselves well enough that software prefetching only added work:
    /// the retired two-line DIST-16 T0 prefetch nearly doubled the run's
    /// L3 fill traffic (1.62M against 0.86M fills per 1.04M-insert run)
    /// for +8M instructions, reading -51.6 percent of the run
    /// single-thread and -7.5 to -8.0 percent under 16-instance pressure
    /// (the R115 probe, `docs/src/dev/bench/probe-r115.md`); the earlier
    /// retunes (DIST 32/64, a one-line form) sat in the noise band
    /// around a form that was already a pessimization.
    #[cfg(feature = "std")]
    fn insert_hits(&mut self, hits: &[SplitHit]) {
        #[cfg(feature = "job_trace")]
        let trace = std::time::Instant::now();
        const LOOKAHEAD: usize = 16;
        for (i, hit) in hits.iter().enumerate() {
            if let Some(next) = hits.get(i + LOOKAHEAD) {
                prefetch_bucket(self.table.as_ptr(), next.hash as usize);
            }
            // SAFETY: `scan_lane` masks `hash` with `hash_mask`.
            unsafe { self.insert_masked(hit.hash as usize, hit.split, hit.cks) };
        }
        #[cfg(feature = "job_trace")]
        super::job_trace::add_ldm_insert(trace);
    }

    /// The shared prefix fill's segmented fill (see `encoder_mt`): like
    /// [`Self::fill`], but it stops early at the first full-batch freeze
    /// at or beyond `soft` and reports where. A freeze point is the one
    /// call-boundary kind that is exactly invisible to a stock one-call
    /// fill: the batch count is zero there by construction, and the gear
    /// group grid restarts at the freeze position inside the stock fill
    /// too (a batch-full early return re-enters `gear_feed` at the
    /// triggering checkpoint), so a fill resumed from the freeze point
    /// produces the same splits and table state as the unsegmented fill
    /// of the union span. `None` when `end` is reached without a
    /// qualifying freeze — the caller falls back to the stock path.
    // the only caller (`strip_fill_segment`) is std-gated with the MT paths
    #[cfg(feature = "std")]
    pub fn fill_to_freeze(
        &mut self,
        win: &[u8],
        win_base: u64,
        base: u64,
        end: u64,
        soft: u64,
    ) -> Option<u64> {
        self.ensure_fresh();
        let mut splits = [0u64; BATCH_SIZE];
        let mut pairs = [(0u32, 0u32); BATCH_SIZE];
        let mut pos = base;
        while pos < end {
            let floor = self.arm.max(win_base);
            let (n, count) = self.gear_feed(win, win_base, pos, end, floor, &mut splits);
            hash_splits(
                win,
                win_base,
                self.hash_mask,
                &splits[..count],
                &mut pairs[..count],
            );
            for &(hash, _) in &pairs[..count] {
                prefetch_bucket(self.table.as_ptr(), hash as usize);
                prefetch_offset(self.bucket_offsets.as_ptr(), hash as usize);
            }
            for (&split, &(hash, checksum)) in splits[..count].iter().zip(pairs[..count].iter()) {
                // SAFETY: `hash` was masked with `self.hash_mask`.
                unsafe { self.insert_masked(hash as usize, split, checksum) };
            }
            #[cfg(debug_assertions)]
            batch_poison::assert(&splits, count, "ldm fill_to_freeze batch");
            pos += n as u64;
            if count == BATCH_SIZE && pos >= soft {
                return Some(pos);
            }
        }
        None
    }

    /// [`Self::fill_to_freeze`] split by phase: this scan stages the split
    /// positions the inserted fill would consume and reports the freeze it
    /// lands on, leaving the state untouched when no freeze lies before
    /// `end` (the parked class: nothing consumed, no rewind).
    /// [`Self::insert_splits`] then runs the same inserts on the same
    /// splits, so the pair is [`Self::fill_to_freeze`] at one scan instead
    /// of two: the split set is position-pure (see [`Self::fill_parallel`]),
    /// and a segment resumes only at a freeze point, the one boundary kind
    /// a fill resumes exactly.
    // the only caller (`MatchGeneratorDriver::ldm_seek_freeze`) is
    // std-gated with the stream publisher
    #[cfg(feature = "std")]
    pub(super) fn seek_freeze(
        &mut self,
        staged: &mut Vec<u64>,
        win: &[u8],
        win_base: u64,
        base: u64,
        end: u64,
        soft: u64,
    ) -> Option<u64> {
        self.ensure_fresh();
        debug_assert_eq!(self.fed, base);
        let floor = self.arm.max(win_base);
        let mut splits = [0u64; BATCH_SIZE];
        let rolling = self.rolling;
        let mut hash = self.rolling;
        let mut pos = base;
        staged.clear();
        while pos < end {
            let (n, count) = gear_scan(
                win,
                win_base,
                pos,
                end,
                floor,
                self.stop_mask,
                &mut hash,
                &mut splits,
            );
            pos += n as u64;
            // Re-arm the batch pattern past the staged count (see
            // `gear_feed`): the array is reused per batch, so a count that
            // outruns the scan's writes lands the pattern in `staged`
            // instead of a stale split, loud at the insert run.
            #[cfg(debug_assertions)]
            batch_poison::fill(&mut splits, count);
            staged.extend_from_slice(&splits[..count]);
            if count == BATCH_SIZE && pos >= soft {
                self.rolling = hash;
                self.fed = pos;
                return Some(pos);
            }
        }
        // A scan that found no freeze leaves the fill state exactly where it
        // was: the walk parks and re-runs it from the same `base` once the
        // buffer grew, so a consumed position or an advanced rolling hash
        // here would misalign the segment that later commits.
        debug_assert_eq!(self.fed, base);
        debug_assert_eq!(self.rolling, rolling);
        staged.clear();
        None
    }

    /// [`Self::seek_freeze`]'s insert run: the splits and the order
    /// [`Self::fill_to_freeze`] inserts as it scans, once the state sits at
    /// the segment's freeze.
    #[cfg(feature = "std")]
    pub(super) fn insert_splits(&mut self, win: &[u8], win_base: u64, staged: &[u64]) {
        let mut pairs = [(0u32, 0u32); BATCH_SIZE];
        for chunk in staged.chunks(BATCH_SIZE) {
            hash_splits(
                win,
                win_base,
                self.hash_mask,
                chunk,
                &mut pairs[..chunk.len()],
            );
            for &(hash, _) in &pairs[..chunk.len()] {
                prefetch_bucket(self.table.as_ptr(), hash as usize);
                prefetch_offset(self.bucket_offsets.as_ptr(), hash as usize);
            }
            for (&split, &(hash, checksum)) in chunk.iter().zip(pairs[..chunk.len()].iter()) {
                // SAFETY: `hash` was masked with `self.hash_mask`.
                unsafe { self.insert_masked(hash as usize, split, checksum) };
            }
        }
    }

    /// Generate candidates over `[base, end)`: every split is inserted,
    /// and a split whose bucket holds a ≥ [`MIN_MATCH_LENGTH`] forward
    /// match inside `window` and above `win_base` appends an [`LdmSeq`].
    /// Splits behind the generation anchor (covered by an emitted
    /// candidate) are still inserted but never matched (C's `split <
    /// anchor` rule); a candidate running past the fed range re-arms the
    /// hash at its end (C's overlapping-pattern skip). `end` must sit at
    /// the window buffer's end so forward counts stay block-bounded.
    pub fn generate(
        &mut self,
        out: &mut Vec<LdmSeq>,
        win: &[u8],
        win_base: u64,
        base: u64,
        end: u64,
    ) {
        self.ensure_fresh();
        debug_assert_eq!(end, win_base + win.len() as u64);
        // A shutoff gap (the driver's canary blocks feed nothing while the
        // latch is dead, see `ldm_generate`): the rolling hash is stale, so
        // splits found from it land misaligned. Re-arm at the block start —
        // the same reset a frame or job boundary does — so the canary
        // samples the far class faithfully.
        if self.fed < base {
            if base >= win_base + MIN_MATCH_LENGTH as u64 {
                self.gear_rearm(win, win_base, base);
            } else {
                self.fed = base;
                self.arm = base;
            }
        }
        let mut splits = [0u64; BATCH_SIZE];
        let mut pairs = [(0u32, 0u32); BATCH_SIZE];
        #[cfg(all(target_arch = "x86_64", feature = "std"))]
        let avx512_mask = avx512_mask_ok();
        let mut pos = base;
        let mut anchor = base;
        'outer: while pos < end {
            let floor = self.arm.max(win_base);
            let (n, count) = self.gear_feed(win, win_base, pos, end, floor, &mut splits);
            let fed_end = pos + n as u64;
            hash_splits(
                win,
                win_base,
                self.hash_mask,
                &splits[..count],
                &mut pairs[..count],
            );
            for &(hash, _) in &pairs[..count] {
                prefetch_bucket(self.table.as_ptr(), hash as usize);
                prefetch_offset(self.bucket_offsets.as_ptr(), hash as usize);
            }
            for (&split, &(hash, checksum)) in splits[..count].iter().zip(pairs[..count].iter()) {
                // (offset, forward match end); the longest forward run
                // wins — the consumer re-prices the offset itself. The
                // offset is NonZero from its admission to the stored seq.
                let mut best: Option<(NonZero<u64>, u64)> = None;
                if split >= anchor {
                    // SAFETY: `hash` was masked with `self.hash_mask`.
                    let entries = unsafe { self.bucket_masked(hash as usize) };
                    // Ascending hit order keeps the first-longest tie-break
                    // of the entry scan it replaces.
                    #[cfg(all(target_arch = "x86_64", feature = "std"))]
                    let mut hits = if avx512_mask {
                        // SAFETY: `avx512_mask` checked `avx512f` above.
                        unsafe { checksum_mask_avx512(entries, checksum) }
                    } else {
                        checksum_mask_scalar(entries, checksum)
                    };
                    #[cfg(not(all(target_arch = "x86_64", feature = "std")))]
                    let mut hits = checksum_mask_scalar(entries, checksum);
                    while hits != 0 {
                        let i = hits.trailing_zeros() as usize;
                        hits &= hits - 1;
                        let e = entries[i];
                        let dist = split.wrapping_sub(e as u32 as u64).wrapping_add(1);
                        if dist == 0 || dist > self.window {
                            continue;
                        }
                        // The rejection leaves the distance in [1, window].
                        debug_assert!(dist != 0);
                        // SAFETY: the compare above rejected distance 0, so
                        // the value is nonzero.
                        let dist = unsafe { NonZero::new_unchecked(dist) };
                        // A distance past the split itself is the dead entry
                        // encoding: an unwritten slot, or the one position
                        // whose pack_pos bias wraps to zero. There is no
                        // source to extend against, and a wrapped `cand_abs`
                        // would reach far outside the window buffer.
                        let Some(cand_abs) = split.checked_sub(dist.get()) else {
                            continue;
                        };
                        if cand_abs < win_base {
                            continue;
                        }
                        let si = (split - win_base) as usize;
                        let ci = (cand_abs - win_base) as usize;
                        let fwd = extend_match(win, si, ci);
                        if fwd < MIN_MATCH_LENGTH {
                            continue;
                        }
                        let match_end = split + fwd as u64;
                        if best.is_none_or(|(_, prev_end)| match_end > prev_end) {
                            best = Some((dist, match_end));
                        }
                    }
                }
                // SAFETY: `hash` was masked with `self.hash_mask`.
                unsafe { self.insert_masked(hash as usize, split, checksum) };
                if let Some((dist, match_end)) = best {
                    // The admission compare left the distance in
                    // [1, window] and the row window log clamps at
                    // 27, so the u32 narrowing is lossless.
                    debug_assert!(u32::try_from(dist.get()).is_ok());
                    out.push(LdmSeq {
                        split,
                        // SAFETY: nonzero by the admission compare and
                        // lossless by the window clamp asserted above.
                        offset: unsafe { NonZero::new_unchecked(dist.get() as u32) },
                        len: (match_end - split) as u32,
                    });
                    anchor = match_end;
                    if anchor > fed_end {
                        #[cfg(debug_assertions)]
                        batch_poison::assert(&splits, count, "ldm generate batch");
                        // The match overran the fed range (repeating
                        // overlap): index one repetition, skip the rest.
                        self.gear_rearm(win, win_base, anchor);
                        pos = anchor;
                        continue 'outer;
                    }
                }
            }
            #[cfg(debug_assertions)]
            batch_poison::assert(&splits, count, "ldm generate batch");
            pos = fed_end;
        }
    }
}

/// The gear scan proper ([`LdmState::gear_feed`]'s body): feeds
/// `[base, end)` from `*rolling`, staging up to [`BATCH_SIZE`] splits and
/// leaving `*rolling` at the exit checkpoint (the mid-batch freeze
/// included). Free so the parallel fill's lanes can scan their own chunk
/// of a span without a whole [`LdmState`].
#[cfg(target_arch = "x86_64")]
fn gear_scan(
    win: &[u8],
    win_base: u64,
    base: u64,
    end: u64,
    floor: u64,
    mask: u64,
    rolling: &mut u64,
    splits: &mut [u64; BATCH_SIZE],
) -> (usize, usize) {
    let start_off = (base - win_base) as usize;
    let end_off = (end - win_base) as usize;
    let len = end_off - start_off;
    let start = win.as_ptr().wrapping_add(start_off);
    let mut h = *rolling;
    let mut n = 0usize;
    let mut count = 0usize;
    if len >= 8 {
        let endp = win.as_ptr().wrapping_add(end_off);
        let limit = endp.wrapping_sub(7);
        let nmin = (floor + MIN_MATCH_LENGTH as u64).saturating_sub(base) as usize;
        let floor_ptr = start.wrapping_add(nmin);
        let bias = base
            .wrapping_sub(MIN_MATCH_LENGTH as u64)
            .wrapping_sub(start as u64);
        // SAFETY: `start..end` lies inside `win`, `limit` bounds the
        // eight-byte groups, and `floor_ptr` is at or before `end`.
        let (p, h2, c) = unsafe {
            gear_scan_groups(start, limit, h, mask, floor_ptr, bias, splits.as_mut_ptr())
        };
        h = h2;
        n = p as usize - start as usize;
        count = c as usize;
        if count == BATCH_SIZE {
            *rolling = h;
            return (n, count);
        }
    }
    let floor_trigger = floor + MIN_MATCH_LENGTH as u64;
    let bytes = &win[start_off..end_off];
    while n < len {
        let g = GEAR_TAB.0[bytes[n] as usize];
        h = g.wrapping_add(h << 1);
        n += 1;
        if h & mask == 0
            && base + n as u64 >= floor_trigger
            && record_split(
                splits,
                &mut count,
                base + n as u64 - MIN_MATCH_LENGTH as u64,
            )
        {
            break;
        }
    }
    *rolling = h;
    (n, count)
}

/// Portable gear scan: [`gear_run`] group returns plus a byte tail.
#[cfg(not(target_arch = "x86_64"))]
fn gear_scan(
    win: &[u8],
    win_base: u64,
    base: u64,
    end: u64,
    floor: u64,
    mask: u64,
    rolling: &mut u64,
    splits: &mut [u64; BATCH_SIZE],
) -> (usize, usize) {
    let mut hash = *rolling;
    let win = &win[(base - win_base) as usize..(end - win_base) as usize];
    let floor_trigger = floor + MIN_MATCH_LENGTH as u64;
    let len = win.len();
    let mut n = 0usize;
    let mut count = 0usize;
    while n + 4 <= len {
        let (fed, h2, fired) = gear_run(&win[n..], hash, mask);
        hash = h2;
        n += fed;
        if !fired {
            break;
        }
        if base + n as u64 >= floor_trigger
            && record_split(
                splits,
                &mut count,
                base + n as u64 - MIN_MATCH_LENGTH as u64,
            )
        {
            *rolling = hash;
            return (n, count);
        }
    }
    while n < len {
        let g = GEAR_TAB.0[win[n] as usize];
        hash = g.wrapping_add(hash << 1);
        n += 1;
        if hash & mask == 0
            && base + n as u64 >= floor_trigger
            && record_split(
                splits,
                &mut count,
                base + n as u64 - MIN_MATCH_LENGTH as u64,
            )
        {
            break;
        }
    }
    *rolling = hash;
    (n, count)
}

/// Cold half of a gear trigger: stage one split and report a full batch.
#[cold]
#[inline(never)]
fn record_split(splits: &mut [u64; BATCH_SIZE], count: &mut usize, split: u64) -> bool {
    splits[*count] = split;
    *count += 1;
    *count == BATCH_SIZE
}

/// The gear state at `pos` (absolute): the fold of the 64 input bytes
/// below it. Exact wherever at least 64 bytes have been fed since the
/// last (re)arm — the state's dependence on anything older shifts out —
/// which is every interior position of a parallel fill's span.
#[cfg(feature = "std")]
fn gear_entry(win: &[u8], win_base: u64, pos: u64) -> u64 {
    let bytes =
        &win[(pos - MIN_MATCH_LENGTH as u64 - win_base) as usize..(pos - win_base) as usize];
    let mut hash = 0u64;
    for &b in bytes {
        hash = GEAR_TAB.0[b as usize].wrapping_add(hash << 1);
    }
    hash
}

/// One staged insert of a parallel fill's lane: the split position plus
/// its bucket and checksum (the fingerprint the lane computes over its
/// own — cache-warm — chunk, so the joiner touches nothing but the
/// table).
#[cfg(feature = "std")]
#[derive(Clone, Copy)]
struct SplitHit {
    split: u64,
    hash: u32,
    cks: u32,
}

/// One lane of a parallel fill ([`LdmState::fill_parallel`]): scan
/// `[start, stop)` from `entry`, returning the lane's splits with their
/// fingerprints, in position order. `start == stop` (a rounding-exact
/// lane) returns empty.
// Scan-loop arguments stay flat: they feed the register-passed hot path.
#[cfg(feature = "std")]
#[allow(clippy::too_many_arguments)]
fn scan_lane(
    win: &[u8],
    win_base: u64,
    start: u64,
    stop: u64,
    floor: u64,
    mask: u64,
    hash_mask: usize,
    entry: u64,
    est: usize,
) -> Vec<SplitHit> {
    let mut hits = Vec::with_capacity(est);
    if start >= stop {
        return hits;
    }
    let mut batch = [0u64; BATCH_SIZE];
    let mut rolling = entry;
    let mut pos = start;
    while pos < stop {
        let (n, count) = gear_scan(
            win,
            win_base,
            pos,
            stop,
            floor,
            mask,
            &mut rolling,
            &mut batch,
        );
        #[cfg(debug_assertions)]
        batch_poison::fill(&mut batch, count);
        let mut pairs = [(0u32, 0u32); BATCH_SIZE];
        hash_splits(
            win,
            win_base,
            hash_mask,
            &batch[..count],
            &mut pairs[..count],
        );
        for (&split, &(hash, cks)) in batch[..count].iter().zip(pairs[..count].iter()) {
            hits.push(SplitHit { split, hash, cks });
        }
        #[cfg(debug_assertions)]
        batch_poison::assert(&batch, count, "ldm scan_lane batch");
        pos += n as u64;
    }
    hits
}

/// Fills in flight: [`parallel_fill_lanes`] divides the machine's cores
/// over them, so a job-start burst's scan lanes stay near the core count.
/// Relaxed both ways: the counter publishes no memory, it only shapes the
/// lane decision.
#[cfg(feature = "std")]
static FILLS_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// One fill's in-flight registration: the count spans the whole fill, so
/// it must be bound for as long as `f` runs (see [`with_fill_in_flight`]).
#[cfg(feature = "std")]
#[must_use]
struct FillInFlight;

/// Run one fill's dispatch under its in-flight registration: the count spans
/// the scan (both the split and the serial arm), so a fill starting
/// concurrently divides the cores over the fills that are really running.
#[cfg(feature = "std")]
fn with_fill_in_flight<T>(f: impl FnOnce() -> T) -> T {
    let _inflight = FillInFlight::new();
    f()
}

#[cfg(feature = "std")]
impl FillInFlight {
    fn new() -> Self {
        FILLS_IN_FLIGHT.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

#[cfg(feature = "std")]
impl Drop for FillInFlight {
    fn drop(&mut self) {
        FILLS_IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Lanes one fill spreads its scan over: the machine's cores over the fills
/// running concurrently, minus the inline lane, clamped to
/// [`PARALLEL_FILL_LANES`]. The streaming steady state refills a whole-window
/// strip per job with every pool worker filling at once, so a flat lane count
/// scales the burst's scan threads with the pool width (w16 on this box: 16
/// joiners spawning 2 helpers each is 48 scanners on 32 cores) and displaces
/// the other jobs' own fills. Keyed on the concurrent fill count instead, the
/// burst stays at the core count: one lone fill (a dictionary load) keeps
/// [`PARALLEL_FILL_LANES`], a w16 burst reads one lane each. Purely a
/// scheduling choice: the split set is position-pure, so the lane count
/// cannot move the output.
#[cfg(feature = "std")]
fn machine_cores() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, NonZero::get))
}

#[cfg(feature = "std")]
fn parallel_fill_lanes() -> usize {
    let forced = prefix_fill_lanes();
    if forced > 1 {
        return forced;
    }
    let form = fill_lane_form();
    if let FillLaneForm::Fixed(lanes) = form {
        return lanes;
    }
    let cores = machine_cores();
    if cores < 6 {
        return 1;
    }
    let inflight = FILLS_IN_FLIGHT.load(Ordering::Relaxed).max(1);
    let shared = cores / inflight;
    match form {
        FillLaneForm::Headroom => shared.saturating_sub(1),
        FillLaneForm::Full => shared,
        FillLaneForm::Fixed(_) => unreachable!(),
    }
    .clamp(1, PARALLEL_FILL_LANES)
}

// Thread-local lane override for the shared prefix walk's fills (see
// `with_prefix_fill_lanes`). Zero leaves the stock concurrent-fill budget.
#[cfg(feature = "std")]
std::thread_local! {
    static PREFIX_FILL_LANES: Cell<usize> = const { Cell::new(0) };
}

#[cfg(feature = "std")]
fn prefix_fill_lanes() -> usize {
    PREFIX_FILL_LANES.with(Cell::get)
}

#[cfg(feature = "std")]
struct PrefixLaneGuard(usize);

#[cfg(feature = "std")]
impl Drop for PrefixLaneGuard {
    fn drop(&mut self) {
        PREFIX_FILL_LANES.with(|cell| cell.set(self.0));
    }
}

/// Run one shared prefix walk fill with `lanes` scan lanes instead of the
/// concurrent-fill budget. Position-pure like the stock lane count: the
/// split set cannot move.
#[cfg(feature = "std")]
pub(crate) fn with_prefix_fill_lanes<T>(lanes: usize, f: impl FnOnce() -> T) -> T {
    let lanes = if lanes > 1 {
        lanes.min(MAX_FILL_LANES)
    } else {
        0
    };
    let prev = PREFIX_FILL_LANES.with(|cell| cell.replace(lanes));
    let _guard = PrefixLaneGuard(prev);
    f()
}

/// Scan lanes for one shared prefix walk fill: the walk runs beside
/// `workers` parsing threads and no other fill, so it takes the idle cores
/// (`cores - workers`), keeping at least the stock lone-fill lanes and
/// stopping at [`MAX_FILL_LANES`] (the joiner's insert run stays serial).
#[cfg(feature = "std")]
pub(crate) fn prefix_walk_lanes(workers: usize) -> usize {
    let form = fill_lane_form();
    if let FillLaneForm::Fixed(lanes) = form {
        return lanes;
    }
    let cores = machine_cores();
    if cores < 6 {
        return 1;
    }
    let stock = match form {
        FillLaneForm::Headroom => cores - 1,
        FillLaneForm::Full => cores,
        FillLaneForm::Fixed(_) => unreachable!(),
    }
    .clamp(1, PARALLEL_FILL_LANES);
    cores
        .saturating_sub(workers)
        .max(stock)
        .clamp(1, MAX_FILL_LANES)
}

/// Lanes a lone fill spreads its scan over: three (a captured frame's
/// workers fill at job start, leaving the encode idle — the scan lanes take
/// the idle half). Capped: the joiner's insert run stays serial, so a wider
/// split only shortens the scan it divides.
#[cfg(feature = "std")]
const PARALLEL_FILL_LANES: usize = 3;

/// How [`parallel_fill_lanes`] spends the core budget. `Headroom` reserves
/// one thread per fill for its inline worker, the thread that carries the
/// serial insert run; `Full` hands every core to the burst's scans.
#[cfg(feature = "std")]
#[derive(Clone, Copy)]
enum FillLaneForm {
    Headroom,
    Full,
    /// A fixed lane count for lane sweeps, outside the core budget.
    Fixed(usize),
}

/// Dev override of the budget form (`ZSTDX_FILL_LANES`): `full` drops the
/// inline-lane headroom, a lane count forces that split for sweeps, and
/// anything else keeps the stock form. Parsed once; the lane count is
/// position-pure, so the output cannot move.
#[cfg(feature = "std")]
fn fill_lane_form() -> FillLaneForm {
    static FORM: std::sync::OnceLock<FillLaneForm> = std::sync::OnceLock::new();
    *FORM.get_or_init(|| match std::env::var("ZSTDX_FILL_LANES").as_deref() {
        Ok("full") => FillLaneForm::Full,
        Ok(v) => v
            .trim()
            .parse::<usize>()
            .map_or(FillLaneForm::Headroom, |lanes| {
                FillLaneForm::Fixed(lanes.clamp(1, MAX_FILL_LANES))
            }),
        Err(_) => FillLaneForm::Headroom,
    })
}

/// Widest split a lane sweep or the prefix walk can force: the arm the
/// lane-ceiling sweep tops out at.
#[cfg(feature = "std")]
const MAX_FILL_LANES: usize = 8;

/// Span floor at which [`LdmState::fill`] takes the parallel scan (see
/// [`LdmState::fill_parallel`]): the windowed capture's job-start spans
/// are tens of MiB, while every other fill class (reach tails,
/// dictionaries, block-model segments) stays an order below, where a
/// thread spawn costs more than the scan it would share.
#[cfg(feature = "std")]
const PARALLEL_FILL_MIN: u64 = 8 << 20;

/// Smallest span [`LdmState::fill_walk`] splits across the prefix walk's
/// lanes below [`PARALLEL_FILL_MIN`]: the fastest open capture's 4 MiB
/// band gaps, whose serial fill sits on the ticket chain's critical path.
#[cfg(feature = "std")]
const WALK_PARALLEL_MIN: u64 = 4 << 20;

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;

    /// Deterministic random bytes (xorshift64*).
    fn rand_bytes(n: usize, seed: u64) -> Vec<u8> {
        let mut s = seed | 1;
        (0..n)
            .map(|_| {
                s ^= s >> 12;
                s ^= s << 25;
                s ^= s >> 27;
                (s.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u8
            })
            .collect()
    }

    /// Generate over `data` in `block`-sized chunks through one state and
    /// verify the roundtrip contract of every candidate: offset ≥ 1,
    /// within the window, source above zero, and ≥ MIN_MATCH_LENGTH
    /// agreeing bytes.
    fn collect_and_verify(data: &[u8], block: usize, window_log: u32) -> Vec<LdmSeq> {
        let mut st = LdmState::new(window_log, 1 << window_log);
        let mut seqs = Vec::new();
        let mut off = 0usize;
        while off < data.len() {
            let end = (off + block).min(data.len());
            st.generate(&mut seqs, &data[..end], 0, off as u64, end as u64);
            off = end;
        }
        for s in &seqs {
            assert!(s.split >= s.offset.get() as u64, "source below zero");
            assert!(
                s.offset.get() as u64 <= 1 << window_log,
                "offset {} beyond window",
                s.offset
            );
            let fwd = extend_match(
                data,
                s.split as usize,
                s.split as usize - s.offset.get() as usize,
            );
            assert!(
                fwd >= MIN_MATCH_LENGTH,
                "candidate at {} offset {} verifies only {}",
                s.split,
                s.offset,
                fwd
            );
            // The stored span is the block-bounded forward count; a
            // re-derivation over the whole buffer can only meet or exceed it.
            assert!(
                fwd as u32 >= s.len,
                "candidate at {} offset {} stores len {} but verifies {}",
                s.split,
                s.offset,
                s.len,
                fwd
            );
        }
        seqs
    }

    #[test]
    fn random_data_yields_no_candidates() {
        let data = rand_bytes(1 << 20, 7);
        assert!(collect_and_verify(&data, 128 * 1024, 21).is_empty());
    }

    #[test]
    fn zero_checksum_window_skips_empty_slots() {
        // A 64-byte window from the encode_stream fuzzer (artifact
        // crash-899d2f24) whose fingerprint's checksum half is zero: the
        // bucket scan then selects unwritten slots — the empty encoding
        // also carries checksum zero — whose biased distance is split + 1,
        // dead yet inside the reach while split < window. The gear
        // checkpoint after these bytes is G(W) (prior state shifts out),
        // so the window heads a split in any buffer it starts.
        let magic: [u8; 64] = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x3f, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3,
            0xd3, 0xd3, 0xd2, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xd3, 0xd3, 0xd3,
            0xd3, 0xd3, 0xd3, 0xd4, 0xd4, 0xd4, 0xd4, 0xd4, 0xd4, 0xd3, 0xd3, 0xd3, 0xd3, 0xd3,
            0xd3, 0xd3, 0xd3, 0xbb, 0xbb, 0xbb, 0xbb, 0xbb,
        ];
        let mut data = magic.to_vec();
        data.extend(rand_bytes(256, 0xc0ff_ee00));
        collect_and_verify(&data, 320, 17);
    }

    #[test]
    fn far_repeat_yields_candidate() {
        // The table must retain one block's splits across a megabyte of
        // random data and emit a candidate at the far copy.
        let block = rand_bytes(8192, 0xfeed);
        let mut data = block.clone();
        data.extend(rand_bytes(1 << 20, 11));
        data.extend_from_slice(&block);
        let seqs = collect_and_verify(&data, 128 * 1024, 21);
        assert!(
            seqs.iter()
                .any(|s| s.split >= (1 << 20) && s.offset.get() >= (1 << 20) - 8192),
            "no far candidate in {} seqs",
            seqs.len()
        );
    }

    #[test]
    fn window_bounds_candidates() {
        // A repeat beyond the 128 KiB window must not emit an offset
        // outside it, whether rejected by the reach check or eviction.
        let block = rand_bytes(8192, 0xbeef);
        let mut data = rand_bytes(64 * 1024, 22);
        data.extend_from_slice(&block);
        data.extend(rand_bytes(64 * 1024, 23));
        data.extend_from_slice(&block);
        let seqs = collect_and_verify(&data, 128 * 1024, 17);
        assert!(
            seqs.iter().all(|s| s.offset.get() as u64 <= 1 << 17),
            "candidate beyond the window leaked"
        );
    }

    #[test]
    fn covered_splits_never_match() {
        // One full duplicate region: the first candidate's anchor covers
        // the interior splits; candidates cannot overlap.
        let half = rand_bytes(1 << 17, 0x9999);
        let mut data = half.clone();
        data.extend_from_slice(&half);
        let seqs = collect_and_verify(&data, 1 << 20, 21);
        let mut last_end = 0u64;
        for s in &seqs {
            assert!(
                s.split >= last_end,
                "candidate at {} overlaps the previous match ending at {}",
                s.split,
                last_end
            );
            last_end = last_end.max(s.split + MIN_MATCH_LENGTH as u64);
        }
    }

    #[test]
    fn fill_then_generate_finds_strip_repeat() {
        // The fill path (prefill/dictionary) indexes history no generate
        // ever fed; a repeat of that history must produce a candidate.
        let strip = rand_bytes(64 * 1024, 0x5aa5);
        let mut all = strip.clone();
        all.extend(rand_bytes(256 * 1024, 33));
        all.extend_from_slice(&strip[..4096]);
        let mut st = LdmState::new(21, 1 << 21);
        st.fill(&all, 0, 0, strip.len() as u64);
        let mut seqs = Vec::new();
        st.generate(&mut seqs, &all, 0, strip.len() as u64, all.len() as u64);
        assert!(
            seqs.iter()
                .any(|s| s.split >= (strip.len() + 256 * 1024) as u64
                    && s.offset.get() as u64 >= 256 * 1024),
            "no candidate into the filled strip"
        );
    }

    #[test]
    fn job_restart_fills_from_strip() {
        // A pooled matcher restarts at the strip end: entries from the
        // strip survive, a repeat of it emits a candidate, and the state
        // is usable without any prior feed.
        let strip = rand_bytes(128 * 1024, 0xd1ce);
        let mut all = strip.clone();
        all.extend(rand_bytes(64 * 1024, 44));
        all.extend_from_slice(&strip[..8192]);
        let mut st = LdmState::new(21, 1 << 21);
        st.restart(0);
        st.fill(&all, 0, 0, strip.len() as u64);
        let mut seqs = Vec::new();
        st.generate(&mut seqs, &all, 0, strip.len() as u64, all.len() as u64);
        assert!(
            seqs.iter()
                .any(|s| s.split >= (strip.len() + 64 * 1024) as u64
                    && s.offset.get() as u64 >= 64 * 1024),
            "no candidate after restart"
        );
    }

    #[test]
    fn generation_is_deterministic() {
        let block = rand_bytes(1 << 16, 0xc0de);
        let mut data = rand_bytes(300 * 1024, 5);
        data.extend_from_slice(&block);
        data.extend_from_slice(&block);
        let a = collect_and_verify(&data, 128 * 1024, 21);
        let b = collect_and_verify(&data, 128 * 1024, 21);
        assert_eq!(a, b);
    }

    #[test]
    fn tiny_inputs_are_inert() {
        let data = rand_bytes(63, 1);
        let mut st = LdmState::new(10, 1 << 10);
        let mut seqs = Vec::new();
        st.generate(&mut seqs, &data, 0, 0, data.len() as u64);
        assert!(seqs.is_empty());
        // The carried state continues seamlessly into the next block.
        let mut all = data;
        all.extend(rand_bytes(4096, 2));
        st.generate(&mut seqs, &all, 0, 63, all.len() as u64);
        assert!(seqs.is_empty());
    }

    #[test]
    fn split_window_at_region_tail_stays_in_bounds() {
        // Splits triggered by the final bytes of the fed region: their
        // 64-byte window reads must stay inside the buffer.
        let block = rand_bytes(4096, 0x77);
        let mut data = rand_bytes(1 << 16, 9);
        data.extend_from_slice(&block);
        data.extend_from_slice(&block);
        assert!(!collect_and_verify(&data, data.len(), 17).is_empty());
    }

    #[test]
    fn gear_feed_records_serial_splits() {
        // The asm `gear4` is only bit-identical to the serial recurrence
        // when no output register aliases `h` (a lateout may share an
        // input's register); this locks the actual inlined instance to the
        // serial split set.
        let data = rand_bytes(2048, 0x5151);
        let mut st = LdmState::new(17, 1 << 17);
        let mut splits = [0u64; BATCH_SIZE];
        let (_, count) = st.gear_feed(&data, 0, 0, data.len() as u64, 0, &mut splits);
        let mut serial = Vec::new();
        let mut h = !(u32::MAX as u64);
        for (t, &b) in data.iter().enumerate() {
            h = GEAR_TAB.0[b as usize].wrapping_add(h << 1);
            if h & st.stop_mask == 0 && t as u64 + 1 >= MIN_MATCH_LENGTH as u64 {
                serial.push(t as u64 + 1 - MIN_MATCH_LENGTH as u64);
            }
        }
        assert_eq!(
            splits[..count],
            serial[..],
            "asm checkpoints diverged from the serial gear"
        );
    }

    /// A fill split at arbitrary interior bases leaves the union fill's
    /// exact table state: the deferred gated-run fill rides this (the run's
    /// per-block fills are skipped, so nothing inserts between the split
    /// fills, and the continuation entry carries the rolling state).
    #[cfg(feature = "std")]
    #[test]
    fn union_fill_matches_split_fills() {
        for seed in [0x00dd_ba11, 0x5eed_5eed, 0x1234_5678] {
            let data = rand_bytes(1 << 19, seed);
            let win = &data[..];
            let cut_sets: [&[u64]; 3] = [&[1 << 14], &[1 << 14, (1 << 17) + 123], &[
                4096, 8192, 65536,
            ]];
            for cuts in cut_sets {
                let end = 1u64 << 19;
                let mut whole = LdmState::new(20, 1 << 20);
                whole.restart(0);
                whole.fill(win, 0, 0, end);
                let mut split = LdmState::new(20, 1 << 20);
                split.restart(0);
                let mut base = 0u64;
                for &cut in cuts {
                    split.fill(win, 0, base, cut);
                    base = cut;
                }
                split.fill(win, 0, base, end);
                assert!(
                    whole.snapshot().same_as(&split.snapshot()),
                    "table diverged: seed {seed:x} cuts {cuts:?}"
                );
                assert_eq!(whole.fed, split.fed);
                assert_eq!(whole.rolling, split.rolling);
            }
        }
    }

    /// The cached strip fill equals the stock serial fill on every window
    /// shape the stream core hands it: views at aligned and unaligned
    /// absolute bases, windows whose trailing chunk extends past the strip
    /// end, chunks already cached by an earlier job, and windows past the
    /// cache's chunk cap.
    #[cfg(feature = "std")]
    #[test]
    fn cached_fill_matches_stock_fill() {
        let data = rand_bytes(3 << 20, 0xca11_ab1e);
        let view = |base: usize, len: usize| &data[base..base + len];
        let stock = |base: usize, len: usize| {
            let mut st = LdmState::new(20, 1 << 20);
            st.restart(0);
            st.fill(view(base, len), 0, 0, len as u64);
            st
        };
        let cached = |st: &mut LdmState, base: usize, len: usize, cache: &LdmSplitCache| {
            st.restart(0);
            st.fill_cached(view(base, len), 0, len as u64, cache, base as u64);
        };
        let assert_same = |a: &LdmState, b: &LdmState, ctx: &str| {
            assert!(a.snapshot().same_as(&b.snapshot()), "table diverged: {ctx}");
            assert_eq!(a.fed, b.fed, "fed diverged: {ctx}");
            assert_eq!(a.arm, b.arm, "arm diverged: {ctx}");
            assert_eq!(a.rolling, b.rolling, "rolling diverged: {ctx}");
        };
        let cases = [
            (0usize, 64usize),
            (0, 300),
            (0, 1 << 20),
            (0, (2 << 20) + 123),
            (12345, 1 << 20),
            (LdmSplitCache::CHUNK + 7, (1 << 20) + 1),
            (1 << 20, (1 << 20) + 4096),
            ((2 << 20) + 999, (1 << 20) - 999),
        ];
        // A shared cache populated in job order, with an aligned and an
        // unaligned view over the same bytes.
        let cache = LdmSplitCache::new(None);
        for &(base, len) in &cases {
            let mut cand = LdmState::new(20, 1 << 20);
            cached(&mut cand, base, len, &cache);
            assert_same(&cand, &stock(base, len), &format!("base {base} len {len}"));
        }
        // Cap fallback: a cache too short for the view still matches.
        let short = LdmSplitCache::with_chunks(2);
        for &(base, len) in &cases {
            let mut cand = LdmState::new(20, 1 << 20);
            cached(&mut cand, base, len, &short);
            assert_same(
                &cand,
                &stock(base, len),
                &format!("cap base {base} len {len}"),
            );
        }
    }

    /// Chunk-boundary straddles, pooled state reuse, full-width bucket
    /// masks and virtual absolute offsets (including past the cache cap)
    /// match the stock fill. The unaligned view builds an interior chunk
    /// before an aligned view builds the chunk below it, verifying that
    /// chunks built from different absolute bases compose into one cache.
    #[cfg(feature = "std")]
    #[test]
    fn cached_fill_matches_stock_fill_edges_and_large_offsets() {
        let chunk = LdmSplitCache::CHUNK;
        let mut data = rand_bytes((2 * chunk) + 4096, 0x0e0d_5eed);
        // Skewed triggers near both chunk boundaries so the boundary tails
        // carry splits in both chunks.
        for i in [chunk - 72, chunk - 8, chunk, chunk + 56] {
            for b in &mut data[i..i + 64] {
                *b ^= 0x40;
            }
        }
        let view = |base: usize, len: usize| &data[base..base + len];
        let run = |state: &mut LdmState, base: usize, len: usize, cache: &LdmSplitCache| {
            state.restart(0);
            state.fill_cached(view(base, len), 0, len as u64, cache, base as u64);
        };
        let stock_for = |state: &mut LdmState, base: usize, len: usize| {
            state.restart(0);
            state.fill(view(base, len), 0, 0, len as u64);
        };
        let assert_same = |cand: &LdmState, stock: &LdmState, ctx: &str| {
            assert!(
                cand.snapshot().same_as(&stock.snapshot()),
                "table diverged: {ctx}"
            );
            assert_eq!(cand.fed, stock.fed, "fed diverged: {ctx}");
            assert_eq!(cand.arm, stock.arm, "arm diverged: {ctx}");
            assert_eq!(cand.rolling, stock.rolling, "rolling diverged: {ctx}");
        };
        let cases = [
            (0usize, 64usize),
            (0, chunk - 64),
            (0, chunk),
            (0, chunk + 62),
            (0, chunk + 63),
            (0, chunk + 64),
            (0, 2 * chunk),
            (1, chunk),
            (2, chunk + 63 + 2),
            (chunk - 7, 64),
            (chunk - 7, chunk + 63),
            (chunk - 100, chunk + 163 + 100),
            (chunk, chunk),
            (2 * chunk - 1000, 64),
        ];
        for &(base, len) in &cases {
            assert!(base + len <= data.len(), "case out of data: {base} {len}");
        }
        // Fresh cache, unaligned first: chunk 1 builds before chunk 0.
        let cache = LdmSplitCache::new(None);
        let mut pooled = LdmState::new(20, 1 << 20);
        for &(base, len) in &cases {
            run(&mut pooled, base, len, &cache);
            let mut stock = LdmState::new(20, 1 << 20);
            stock_for(&mut stock, base, len);
            assert_same(&pooled, &stock, &format!("edge base {base} len {len}"));
        }
        // Same cache, aligned view consuming the earlier interior build and
        // building the chunk below it; pooled state reused across both.
        for &(base, len) in &[(0usize, chunk + 63), (0, 2 * chunk), (12_345, 120_000)] {
            run(&mut pooled, base, len, &cache);
            let mut stock = LdmState::new(20, 1 << 20);
            stock_for(&mut stock, base, len);
            assert_same(&pooled, &stock, &format!("aligned base {base} len {len}"));
        }
        // The full 16-bit bucket mask must survive the packed low half; a
        // 64 MiB row window resolves to hash_log 20.
        for &(base, len) in &cases {
            let mut cand = LdmState::new(26, 1 << 26);
            let mut stock = LdmState::new(26, 1 << 26);
            run(&mut cand, base, len, &cache);
            stock_for(&mut stock, base, len);
            assert_same(&cand, &stock, &format!("full mask base {base} len {len}"));
        }
        // Virtual absolute bases past 2^24 and past the 512 MiB cache cap:
        // the chunk index math and local offset packing stay exact. The first
        // aligned high-base view builds high-index chunks and the next view
        // consumes the cached interior chunk over the same frame bytes.
        let virt = [
            (1u64 << 24, 0usize, data.len()),
            (1u64 << 24, chunk, chunk + 63),
            (1u64 << 24, 1000, chunk + 63),
            (1u64 << 26, 500, chunk + 63),
            (600u64 << 20, 0, chunk + 63),
        ];
        for &(origin, start, len) in &virt {
            let abs_base = origin + start as u64;
            let mut cand = LdmState::new(26, 1 << 26);
            let mut stock = LdmState::new(26, 1 << 26);
            cand.restart(0);
            cand.fill_cached(&data[start..start + len], 0, len as u64, &cache, abs_base);
            stock.restart(0);
            stock.fill(&data[start..start + len], 0, 0, len as u64);
            assert_same(&cand, &stock, &format!("virtual abs_base {abs_base}"));
        }
        // Hint extent smaller than the window: chunks past the allocation
        // fall back to the stock scan.
        let hinted = LdmSplitCache::new(Some(chunk as u64));
        let len = chunk + 63;
        let mut cand = LdmState::new(26, 1 << 26);
        let mut stock = LdmState::new(26, 1 << 26);
        cand.restart(0);
        cand.fill_cached(
            &data[chunk..chunk + len],
            0,
            len as u64,
            &hinted,
            chunk as u64,
        );
        stock.restart(0);
        stock.fill(&data[chunk..chunk + len], 0, 0, len as u64);
        assert_same(&cand, &stock, "hint past allocation");
    }

    /// A cached fill continuing a seeded state from a non-zero fill start
    /// equals the stock fill: a windowed snapshot adopter restores a
    /// frame-absolute snapshot shifted into its view, then fills the
    /// remainder from the snapshot's freeze point. Covers covering,
    /// exactly-at-base and below-base snapshots, aligned and unaligned view
    /// bases, short tails and a shared cache built by different views.
    #[cfg(feature = "std")]
    #[test]
    fn cached_fill_continuation_matches_stock_fill() {
        let chunk = LdmSplitCache::CHUNK;
        let data = rand_bytes(3 << 20, 0x571c_e5a5);
        let cache = LdmSplitCache::new(None);
        let fresh = || {
            let mut s = LdmState::new(20, 1 << 20);
            s.restart(0);
            s
        };
        let cases = [
            (0usize, 1usize << 19, 2usize << 20),
            (12_345, (1 << 19) + 12_345, (2 << 20) + 999),
            (chunk + 7, (1 << 19) + chunk + 7, (2 << 20) + chunk + 19),
            (chunk - 100, (1 << 20) + chunk - 100, (2 << 20) + chunk + 63),
            (chunk, chunk, (1 << 20) + chunk),
            (1 << 20, 1 << 19, (2 << 20) + 17),
            (0, (1 << 20) - 20, 1 << 20),
            (2 * chunk + 3, (2 * chunk) + (1 << 18), (3 << 20) - 5),
        ];
        for &(origin, snap_fed, job_end) in &cases {
            assert!(job_end > origin && job_end <= data.len());
            let view = &data[origin..job_end];
            let end = (job_end - origin) as u64;
            let mut frame = fresh();
            frame.fill(&data[..snap_fed], 0, 0, snap_fed as u64);
            let snap = frame.snapshot();
            let mut stock = fresh();
            stock.restore_shifted(&snap, origin as u64);
            let from = stock.fed();
            stock.fill(view, 0, from, end);
            let mut cand = fresh();
            cand.restore_shifted(&snap, origin as u64);
            let from_c = cand.fed();
            cand.fill_cached(view, from_c, end, &cache, origin as u64);
            assert!(
                cand.snapshot().same_as(&stock.snapshot()),
                "table diverged: origin {origin} snap_fed {snap_fed} job_end {job_end}"
            );
            assert_eq!(cand.fed, stock.fed, "fed: origin {origin}");
            assert_eq!(cand.arm, stock.arm, "arm: origin {origin}");
            assert_eq!(cand.rolling, stock.rolling, "rolling: origin {origin}");
            // Cold restart with the same view base and abs base.
            let mut stock_cold = fresh();
            stock_cold.fill(view, 0, 0, end);
            let mut cand_cold = fresh();
            cand_cold.fill_cached(view, 0, end, &cache, origin as u64);
            assert!(
                cand_cold.snapshot().same_as(&stock_cold.snapshot()),
                "cold table diverged: origin {origin} job_end {job_end}"
            );
            assert_eq!(cand_cold.rolling, stock_cold.rolling);
            assert_eq!(cand_cold.fed, stock_cold.fed);
        }
    }

    /// Concurrent jobs over one shared cache, with overlapping aligned and
    /// unaligned views, still produce the stock table on every job.
    #[cfg(feature = "std")]
    #[test]
    fn cached_fill_parallel_views_match_stock() {
        let chunk = LdmSplitCache::CHUNK;
        let data = rand_bytes(4 << 20, 0x5ee0_c0de);
        let cache = LdmSplitCache::new(None);
        let cases = [
            (0usize, 3 << 20),
            (1, chunk + 63),
            (12_345, 2 << 20),
            (chunk - 7, (2 * chunk) + 64),
            (chunk + 5, chunk + 57),
            (2 * chunk, (1 << 20) + 123),
        ];
        std::thread::scope(|scope| {
            for tid in 0..8usize {
                let cache = &cache;
                let data = &data;
                scope.spawn(move || {
                    for round in 0..2usize {
                        let &(base, len) = &cases[(tid + round * 3) % cases.len()];
                        let win = &data[base..base + len];
                        let mut cand = LdmState::new(20, 1 << 20);
                        cand.restart(0);
                        cand.fill_cached(win, 0, len as u64, cache, base as u64);
                        let mut stock = LdmState::new(20, 1 << 20);
                        stock.restart(0);
                        stock.fill(win, 0, 0, len as u64);
                        assert!(
                            cand.snapshot().same_as(&stock.snapshot()),
                            "table diverged: base {base} len {len} tid {tid}"
                        );
                        assert_eq!(cand.fed, stock.fed);
                        assert_eq!(cand.arm, stock.arm);
                        assert_eq!(cand.rolling, stock.rolling);
                    }
                });
            }
        });
    }

    /// An abandoned build claim resets the chunk to empty and wakes a
    /// waiter; a committed claim leaves its published state untouched.
    #[cfg(feature = "std")]
    #[test]
    fn split_claim_abort_wakes_waiters() {
        let chunk = LdmSplitCache::CHUNK;
        let cache = LdmSplitCache::with_chunks(2);
        assert!(cache.try_claim(0));
        let observed = std::thread::scope(|scope| {
            let wait = scope.spawn(|| {
                cache.wait_ready(0);
                cache.state(0)
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            let claim = SplitClaim {
                cache: &cache,
                index: 0,
                cstart: 0,
                committed: false,
            };
            drop(claim);
            wait.join().unwrap()
        });
        assert_eq!(observed, SPLIT_EMPTY);
        // A committed claim's Drop leaves the publication standing.
        assert!(cache.try_claim(1));
        let claim = SplitClaim {
            cache: &cache,
            index: 1,
            cstart: LdmSplitCache::CHUNK as u64,
            committed: true,
        };
        drop(claim);
        assert_eq!(cache.state(1), SPLIT_BUILDING);
        cache.abort_claim(1);
        let len = 2 * chunk + 63;
        let data = rand_bytes(len, 0x5c1a_1a01);
        let mut cand = LdmState::new(20, 1 << 20);
        cand.restart(0);
        cand.fill_cached(&data, 0, len as u64, &cache, 0);
        let mut stock = LdmState::new(20, 1 << 20);
        stock.restart(0);
        stock.fill(&data, 0, 0, len as u64);
        assert!(cand.snapshot().same_as(&stock.snapshot()));
        assert_eq!(cand.rolling, stock.rolling);
    }

    /// The parallel fill is bit-identical to the stock serial loop on
    /// every lane-partition shape: position-pure checkpoints give the
    /// same splits, the joiner inserts in position order, and the exit
    /// fold equals the serial loop's final state. The lane count is
    /// passed explicitly — the production threshold is a machine
    /// property, and the scan's helpers only need threads, not idle
    /// cores, so a small box exercises the full lane layout.
    #[cfg(feature = "std")]
    #[test]
    fn parallel_fill_matches_serial() {
        for seed in [0x00dd_ba11, 0x5eed_5eed] {
            let mut data = rand_bytes(1 << 19, seed);
            // Data-dependent trigger density straddling the lane cuts: a
            // low-entropy stripe every 64 bytes plus the random body.
            for (i, b) in data.iter_mut().enumerate() {
                if i % 64 < 4 {
                    *b ^= ((i >> 6) & 0xff) as u8;
                }
            }
            // (win_base, base): a mid-stream window exercises the
            // lane-entry and exit folds against a non-zero window base.
            for (win_base, base) in [(0u64, 0u64), (0, 4096), (32768, 65536)] {
                let win = &data[win_base as usize..];
                let max_span = win.len() - (base - win_base) as usize - 4096;
                for span in [1 << 14, (1 << 17) + 123, 1 << 19].map(|sp| sp.min(max_span)) {
                    let end = base + span as u64;
                    let mut ser = LdmState::new(20, 1 << 20);
                    ser.restart(base);
                    let mut par = LdmState::new(20, 1 << 20);
                    par.restart(base);
                    ser.fill_serial(win, win_base, base, end);
                    par.fill_parallel(win, win_base, base, end, 3);
                    assert!(
                        ser.snapshot().same_as(&par.snapshot()),
                        "table diverged: seed {seed:x} base {base} span {span}"
                    );
                    assert_eq!(ser.fed, par.fed);
                    assert_eq!(ser.rolling, par.rolling);
                    // A continuation fill (fed == base) exercises the
                    // non-restart entry: the serial state carries forward,
                    // lane zero adopts it directly.
                    let end2 = end + 4096;
                    ser.fill_serial(win, win_base, end, end2);
                    par.fill_parallel(win, win_base, end, end2, 3);
                    assert!(
                        ser.snapshot().same_as(&par.snapshot()),
                        "continuation diverged: seed {seed:x} base {end}"
                    );
                }
            }
        }
    }

    /// The staged fill pair equals the inline fill on the span it commits:
    /// [`LdmState::seek_freeze`] stages the splits and reports the freeze
    /// [`LdmState::fill_to_freeze`] lands on, and [`LdmState::insert_splits`]
    /// inserts them into the same table state. The parked shape (no freeze
    /// before the end) stages nothing and leaves the fill state at the base
    /// the walk re-scans from.
    #[cfg(feature = "std")]
    #[test]
    fn seek_freeze_stages_the_inline_fills_segment() {
        for seed in [0x00dd_ba11, 0x5eed_5eed] {
            let data = rand_bytes(1 << 18, seed);
            for (win_base, base) in [(0u64, 0u64), (0, 4096), (32768, 65536)] {
                let win = &data[win_base as usize..];
                let max_span = win.len() - (base - win_base) as usize - 4096;
                for span in [1 << 14, (1 << 17) + 123].map(|sp| sp.min(max_span)) {
                    let end = base + span as u64;
                    let soft = base + span as u64 / 2;
                    let mut inline = LdmState::new(20, 1 << 20);
                    inline.restart(base);
                    let mut staged = LdmState::new(20, 1 << 20);
                    staged.restart(base);
                    let mut splits = Vec::new();
                    let want = inline.fill_to_freeze(win, win_base, base, end, soft);
                    let got = staged.seek_freeze(&mut splits, win, win_base, base, end, soft);
                    assert_eq!(want, got, "freeze diverged: seed {seed:x} base {base}");
                    assert!(got.is_some(), "no freeze in {span} bytes");
                    staged.insert_splits(win, win_base, &splits);
                    assert!(
                        inline.snapshot().same_as(&staged.snapshot()),
                        "staged fill diverged: seed {seed:x} base {base} span {span}"
                    );
                    assert_eq!(inline.fed, staged.fed);
                    assert_eq!(inline.rolling, staged.rolling);
                    // Parked: a span short of one full batch.
                    let mut parked = LdmState::new(20, 1 << 20);
                    parked.restart(base);
                    let short = base + 256;
                    assert_eq!(
                        parked.seek_freeze(&mut splits, win, win_base, base, short, short),
                        None
                    );
                    let before = parked.snapshot();
                    assert_eq!(
                        parked.seek_freeze(&mut splits, win, win_base, base, short, short),
                        None
                    );
                    assert!(
                        parked.snapshot().same_as(&before),
                        "the parked scan consumed: seed {seed:x} base {base}"
                    );
                    assert_eq!(parked.fed, base);
                    assert!(splits.is_empty(), "the parked scan staged splits");
                }
            }
        }
    }

    /// The dispatch's registration spans the whole fill, not only the lane
    /// decision: a serial-arm fill holds the count for its scan too, so a
    /// fill starting concurrently divides the cores over the fills that are
    /// really running. A registration that ended with the decision would make
    /// the burst read an empty counter and re-open the oversubscription the
    /// key exists to hold.
    ///
    /// The concurrent half holds the counter topped up to the core budget's
    /// serial arm, so the observed fill resolves one lane: the registration it
    /// keeps must still cover its scan. The sampling is a tight loop of
    /// consecutive elevated reads, which the scan's millisecond-long span
    /// satisfies and a decision-only registration (nanoseconds) cannot.
    ///
    /// The counter is process-global and `cargo test` shares it across test
    /// threads, so both quiescence checks wait for it to come down instead of
    /// asserting one instantaneous equality; a registration that never
    /// releases still fails on the deadline.
    #[cfg(feature = "std")]
    fn await_fills_at_most(limit: usize, what: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let now = FILLS_IN_FLIGHT.load(Ordering::Relaxed);
            if now <= limit {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{what}: {now} registrations held against {limit}"
            );
            std::thread::yield_now();
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn the_fill_registration_spans_the_scan() {
        let before = FILLS_IN_FLIGHT.load(Ordering::Relaxed);
        let inside = with_fill_in_flight(|| FILLS_IN_FLIGHT.load(Ordering::Relaxed));
        assert!(
            inside > before,
            "the registration must cover the fill's body"
        );
        await_fills_at_most(before, "the registration leaked past the fill");

        let data = rand_bytes(2 * PARALLEL_FILL_MIN as usize, 0x2f6c_1b93);
        let end = PARALLEL_FILL_MIN * 2;
        let mut state = LdmState::new(20, 1 << 20);
        state.restart(0);
        let go = std::sync::atomic::AtomicBool::new(false);
        let done = std::sync::atomic::AtomicBool::new(false);
        let mut held = Vec::new();
        while parallel_fill_lanes() > 1 {
            held.push(FillInFlight::new());
        }
        let baseline = FILLS_IN_FLIGHT.load(Ordering::Relaxed);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !go.load(Ordering::Acquire) {
                    std::hint::spin_loop();
                }
                state.fill(&data, 0, 0, end);
                done.store(true, Ordering::Release);
            });
            go.store(true, Ordering::Release);
            // One elevated sample before the fill completes is the property:
            // `cargo test` runs this binary's tests on every core, so the
            // sampler can be descheduled for the whole scan (a few ms) and a
            // consecutive-run rule turns that into a false failure.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let mut saw = false;
            while !done.load(Ordering::Acquire) {
                saw |= FILLS_IN_FLIGHT.load(Ordering::Relaxed) > baseline;
                assert!(
                    std::time::Instant::now() < deadline,
                    "the fill never finished"
                );
                std::hint::spin_loop();
            }
            saw |= FILLS_IN_FLIGHT.load(Ordering::Relaxed) > baseline;
            assert!(saw, "the fill finished without holding its registration");
        });
        await_fills_at_most(baseline, "the fill's registration leaked past its scan");
        drop(held);
    }

    /// A prefix-walk override lands the exact serial table, rolling state
    /// and arm for every lane count; the guard restores the previous
    /// override.
    #[cfg(feature = "std")]
    #[test]
    fn prefix_walk_fill_matches_serial_whatever_the_lane_count() {
        let span = PARALLEL_FILL_MIN;
        let win_base = 32768u64;
        let base = 65536u64;
        let mut data = rand_bytes(
            win_base as usize + base as usize + span as usize + 123,
            0x5eed_1a7e,
        );
        for (i, b) in data.iter_mut().enumerate() {
            if i % 64 < 4 {
                *b ^= ((i >> 6) & 0xff) as u8;
            }
        }
        let win = &data[win_base as usize..];
        let end = base + span;
        let mut reference = LdmState::new(20, 1 << 20);
        reference.restart(base);
        reference.fill(win, win_base, base, end);
        for lanes in [2, 3, 5, 8] {
            let mut state = LdmState::new(20, 1 << 20);
            state.restart(base);
            let inside = with_prefix_fill_lanes(lanes, || {
                state.fill(win, win_base, base, end);
                prefix_fill_lanes()
            });
            assert_eq!(inside, lanes);
            assert_eq!(prefix_fill_lanes(), 0);
            assert!(state.snapshot().same_as(&reference.snapshot()));
        }
    }

    /// [`LdmState::fill_walk`] splits a 4 MiB gap across the walk's lanes
    /// (below [`PARALLEL_FILL_MIN`]) and still lands the exact serial
    /// table, rolling state and arm; lanes restore their override.
    #[cfg(feature = "std")]
    #[test]
    fn walk_fill_matches_serial_below_parallel_min() {
        let span = WALK_PARALLEL_MIN;
        let win_base = 32768u64;
        let base = 65536u64;
        let mut data = rand_bytes(
            win_base as usize + base as usize + span as usize + 123,
            0x5eed_1a7e,
        );
        for (i, b) in data.iter_mut().enumerate() {
            if i % 64 < 4 {
                *b ^= ((i >> 6) & 0xff) as u8;
            }
        }
        let win = &data[win_base as usize..];
        let end = base + span;
        let mut reference = LdmState::new(20, 1 << 20);
        reference.restart(base);
        reference.fill(win, win_base, base, end);
        for lanes in [2, 3] {
            let mut state = LdmState::new(20, 1 << 20);
            state.restart(base);
            let inside = with_prefix_fill_lanes(lanes, || {
                state.fill_walk(win, win_base, base, end);
                prefix_fill_lanes()
            });
            assert_eq!(inside, lanes);
            assert_eq!(prefix_fill_lanes(), 0);
            assert!(state.snapshot().same_as(&reference.snapshot()));
        }
    }

    /// The lane-keyed dispatch of [`LdmState::fill`] (the streaming jobs'
    /// entry) leaves bit-identical tables whatever lane count it resolves:
    /// the split arm (several lanes) and the serial arm (one, the burst
    /// holding the core budget) both equal a [`LdmState::fill_serial`]
    /// reference. Both the restart entry and the continuation entry span
    /// past [`PARALLEL_FILL_MIN`], so the count is resolved at each; the
    /// continuation is a call boundary the segmentation falsification
    /// already bounds, and both sides take the same boundary, so the
    /// comparison is like-for-like. The in-flight count is moved only
    /// through [`FillInFlight`]'s registration and Drop — a raw counter
    /// write could erase or wrap a concurrently-running test's fills — and
    /// nothing asserts the counter's value, which those tests move freely.
    #[cfg(feature = "std")]
    #[test]
    fn gated_fill_matches_serial_whatever_the_lane_split() {
        // Two gate-passing fills plus the window margins below `base`
        // and an unaligned tail.
        let mut data = rand_bytes(2 * PARALLEL_FILL_MIN as usize + 256 * 1024, 0x1a7e_5eed);
        for (i, b) in data.iter_mut().enumerate() {
            if i % 64 < 4 {
                *b ^= ((i >> 6) & 0xff) as u8;
            }
        }
        let (win_base, base) = (32768u64, 65536u64);
        let win = &data[win_base as usize..];
        let end = base + PARALLEL_FILL_MIN;
        let end2 = end + PARALLEL_FILL_MIN + 123;
        for serial in [true, false] {
            let mut gated = LdmState::new(20, 1 << 20);
            gated.restart(base);
            let mut ser = LdmState::new(20, 1 << 20);
            ser.restart(base);
            // Top the in-flight count up to the core budget's serial arm:
            // the loop's terminal one-lane resolution is the proof the
            // budget is spent, and every registration below releases
            // exactly what it took.
            let mut held = Vec::new();
            if serial {
                while parallel_fill_lanes() > 1 {
                    held.push(FillInFlight::new());
                }
            }
            gated.fill(win, win_base, base, end);
            drop(held);
            // The reference runs the same entry's serial arm, so it carries
            // that arm's registration.
            let _ref_inflight = FillInFlight::new();
            ser.fill_serial(win, win_base, base, end);
            assert!(
                gated.snapshot().same_as(&ser.snapshot()),
                "restart entry diverged (serial arm: {serial})"
            );
            // Continuation entry: `fed == end`, the non-restart path a
            // mid-stream job's second fill takes, spanning past the
            // gate as well. Both states take the same call boundary
            // before the compare.
            let mut held = Vec::new();
            if serial {
                while parallel_fill_lanes() > 1 {
                    held.push(FillInFlight::new());
                }
            }
            gated.fill(win, win_base, end, end2);
            drop(held);
            let _ref_inflight = FillInFlight::new();
            ser.fill_serial(win, win_base, end, end2);
            assert!(
                gated.snapshot().same_as(&ser.snapshot()),
                "continuation diverged (serial arm: {serial})"
            );
            assert_eq!(gated.fed, ser.fed);
            assert_eq!(gated.rolling, ser.rolling);
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn adopt_copy_matches_restore_over_nt_span() {
        let mut data = rand_bytes(256 * 1024, 0x1234_5678);
        for (i, b) in data.iter_mut().enumerate() {
            if i % 64 < 4 {
                *b ^= ((i >> 6) & 0xff) as u8;
            }
        }
        // Window 64 MiB sizes the bucket table at 8 MiB, above the
        // non-temporal kernel's span floor.
        let mut state = LdmState::new(26, 1 << 26);
        state.restart(0);
        state.fill(&data, 0, 0, data.len() as u64);
        let snap = state.snapshot();
        let mut adopted = LdmState::new(26, 1 << 26);
        adopted.restart(0);
        adopted.copy_from(&state);
        assert!(adopted.snapshot().same_as(&snap));
        // A dirty destination is fully overwritten, not merged.
        let mut dirty = LdmState::new(26, 1 << 26);
        dirty.restart(0);
        dirty.fill(&[0xa5u8; 4096], 0, 0, 4096);
        dirty.copy_from(&state);
        assert!(dirty.snapshot().same_as(&snap));
    }

    #[cfg(feature = "std")]
    #[test]
    fn shifted_adopt_copy_matches_restore_over_nt_span() {
        let mut data = rand_bytes(256 * 1024, 0x2468_acdf);
        for (i, b) in data.iter_mut().enumerate() {
            if i % 64 < 4 {
                *b ^= ((i >> 6) & 0xff) as u8;
            }
        }
        let mut state = LdmState::new(26, 1 << 26);
        state.restart(0);
        state.fill(&data, 0, 0, data.len() as u64);
        let snap = state.snapshot();
        for origin in [777u64, 4 << 20] {
            let mut restored = LdmState::new(26, 1 << 26);
            restored.restart(origin);
            restored.restore_shifted(&snap, origin);
            let mut adopted = LdmState::new(26, 1 << 26);
            adopted.restart(origin);
            adopted.copy_from_shifted(&state, origin);
            assert!(adopted.snapshot().same_as(&restored.snapshot()));
            let mut dirty = LdmState::new(26, 1 << 26);
            dirty.restart(0);
            dirty.fill(&[0xa5u8; 4096], 0, 0, 4096);
            dirty.copy_from_shifted(&state, origin);
            assert!(dirty.snapshot().same_as(&restored.snapshot()));
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn shifted_copy_matches_restore_and_continuation() {
        let data = rand_bytes(8192, 0x5eed_c0de);
        let mut walk = LdmState::new(12, 1 << 12);
        walk.restart(0);
        walk.fill(&data, 0, 0, 3000);
        let snap = walk.snapshot();
        for origin in [0u64, 777] {
            let mut adopted = LdmState::new(12, 1 << 12);
            adopted.restart(origin);
            adopted.copy_from_shifted(&walk, origin);
            let mut restored = LdmState::new(12, 1 << 12);
            restored.restart(origin);
            restored.restore_shifted(&snap, origin);
            assert!(adopted.snapshot().same_as(&restored.snapshot()));
            let view = &data[origin as usize..];
            let from = walk.fed - origin;
            adopted.fill(view, origin, from, 5000);
            restored.fill(view, origin, from, 5000);
            assert!(adopted.snapshot().same_as(&restored.snapshot()));
        }
    }

    #[test]
    fn fingerprint_separates_oldest_byte_difference() {
        // The gear fold is blind to an oldest-byte difference whose table
        // entries share parity (the difference shifts out at bit 63, which
        // the trigger mask forces to zero anyway) — the fingerprint must
        // not inherit that blindness, whatever its implementation.
        let (a, b) = (0u64..256)
            .flat_map(|a| (0u64..256).map(move |b| (a, b)))
            .find(|&(a, b)| a != b && GEAR_TAB.0[a as usize] & 1 == GEAR_TAB.0[b as usize] & 1)
            .expect("gear table has a parity pair");
        let mut w1 = rand_bytes(MIN_MATCH_LENGTH, 0x5a5a);
        let mut w2 = w1.clone();
        w1[0] = a as u8;
        w2[0] = b as u8;
        let st = LdmState::new(10, 1 << 10);
        assert_ne!(
            st.window_hash(&w1, 0),
            st.window_hash(&w2, 0),
            "fingerprint collided on an oldest-byte difference"
        );
        // Content addressing: the same window at another position hashes
        // identically.
        let mut data = rand_bytes(3 * MIN_MATCH_LENGTH, 0x1337);
        data.extend_from_slice(&w1);
        let idx = data.len() - MIN_MATCH_LENGTH;
        assert_eq!(st.window_hash(&w1, 0), st.window_hash(&data, idx));
    }

    /// Two windows sharing their first 15 bytes but differing past them
    /// checksum apart, and a whole-window twin keeps its checksum
    /// wherever it sits. The tuple feeds bucket selection and the
    /// checksum scan, so this is what keeps skeleton payloads out of
    /// each other's verification and eviction.
    #[test]
    fn skeleton_sharing_windows_checksum_apart() {
        let a = rand_bytes(MIN_MATCH_LENGTH, 0x5a5a);
        let mut b = a.clone();
        for byte in &mut b[15..MIN_MATCH_LENGTH] {
            *byte = byte.wrapping_add(1);
        }
        let st = LdmState::new(10, 1 << 10);
        assert_ne!(st.window_hash(&a, 0), st.window_hash(&b, 0));
        for i in 0..MIN_MATCH_LENGTH {
            let mut c = a.clone();
            c[i] ^= 0x5a;
            assert_ne!(
                st.window_hash(&a, 0),
                st.window_hash(&c, 0),
                "single-byte difference at {i} checksums equal"
            );
        }
        let data = rand_bytes(3 * MIN_MATCH_LENGTH, 0x1337);
        let twin = data[MIN_MATCH_LENGTH..2 * MIN_MATCH_LENGTH].to_vec();
        assert_eq!(
            st.window_hash(&twin, 0),
            st.window_hash(&data, MIN_MATCH_LENGTH)
        );
    }
}

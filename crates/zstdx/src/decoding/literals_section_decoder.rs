//! This module contains the decompress_literals function, used to take a
//! parsed literals header and a source and decompress it.

use alloc::vec::Vec;
use core::convert::TryInto;

use super::{
    super::blocks::literals_section::{LiteralsSection, LiteralsSectionType},
    scratch::HuffmanScratch,
};
use crate::{
    bit_io::BitReaderReversed,
    decoding::errors::DecompressLiteralsError,
    huff0::{HuffmanDecoder, HuffmanTable},
};

/// Decode and decompress the provided literals section into `target`, returning the number of bytes
/// read.
pub fn decode_literals(
    section: &LiteralsSection,
    scratch: &mut HuffmanScratch,
    source: &[u8],
    target: &mut Vec<u8>,
) -> Result<u32, DecompressLiteralsError> {
    match section.ls_type {
        LiteralsSectionType::Raw => {
            target.extend(&source[0..section.regenerated_size as usize]);
            Ok(section.regenerated_size)
        },
        LiteralsSectionType::RLE => {
            target.resize(target.len() + section.regenerated_size as usize, source[0]);
            Ok(1)
        },
        LiteralsSectionType::Compressed | LiteralsSectionType::Treeless => {
            let bytes_read = decompress_literals(section, scratch, source, target)?;

            // return sum of used bytes
            Ok(bytes_read)
        },
    }
}

/// Decode a literals section straight into `out`, which must be exactly
/// `section.regenerated_size` bytes long. This serves blocks whose sequence
/// section declares zero sequences: the literals are the block's whole
/// output, so the interleaved loops write the caller's target directly and
/// the staging buffer with its copy disappear. Returns `Ok(false)` when the
/// section must take the staging path instead (a single stream, or the
/// interleaved fast path's gate rejected it); the caller then decodes into
/// its staging buffer, with error behavior identical to the pure-staging
/// decoder because every check up to the gate ran in the same order here.
pub fn decode_literals_direct(
    section: &LiteralsSection,
    scratch: &mut HuffmanScratch,
    source: &[u8],
    out: &mut [u8],
) -> Result<bool, DecompressLiteralsError> {
    use DecompressLiteralsError as err;

    match section.ls_type {
        LiteralsSectionType::Raw => {
            out.copy_from_slice(&source[..section.regenerated_size as usize]);
            Ok(true)
        },
        LiteralsSectionType::RLE => {
            out.fill(source[0]);
            Ok(true)
        },
        LiteralsSectionType::Compressed | LiteralsSectionType::Treeless => {
            let compressed_size =
                section.compressed_size.ok_or(err::MissingCompressedSize)? as usize;
            let num_streams = section.num_streams.ok_or(err::MissingNumStreams)?;
            if num_streams != 4 {
                return Ok(false);
            }
            let source = &source[..compressed_size];
            let bytes_read = prepare_section_table(
                section.ls_type,
                section.regenerated_size as usize,
                scratch,
                source,
            )?;
            let source = &source[bytes_read as usize..];
            let stream_bounds = parse_stream_bounds(section.regenerated_size as usize, source)?;
            let total_out = section.regenerated_size as usize;
            let segment = total_out.div_ceil(4);
            if total_out <= 3 * segment
                || !stream_bounds.iter().all(|&(s, e)| e - s >= 8)
                || scratch.table.max_num_bits < 1
            {
                return Ok(false);
            }
            let res = if scratch.table.x2_table().is_empty() {
                decompress_4streams_interleaved(&scratch.table, source, &stream_bounds, out)
            } else {
                decompress_4streams_interleaved_x2(&scratch.table, source, &stream_bounds, out)
            };
            res.map(|()| true)
        },
    }
}

/// Huffman table work shared by the staging and direct decode paths: builds
/// the decode tables for a Compressed section (plus the X2 shape the cost
/// model picks) and rejects a Treeless section with no table carried over
/// from a previous block. `source` is the section body bounded to the
/// declared compressed size. Returns the bytes the tree description
/// consumed. Also serves the MT pre-scan, which re-establishes the table a
/// mid-epoch segment start carries without decoding the section's streams.
pub(crate) fn prepare_section_table(
    ls_type: LiteralsSectionType,
    regenerated_size: usize,
    scratch: &mut HuffmanScratch,
    source: &[u8],
) -> Result<u32, DecompressLiteralsError> {
    match ls_type {
        LiteralsSectionType::Compressed => {
            // read Huffman tree description, building only the decode table
            // this section will decode through: the X2 path skips the X1
            // materialization (`build_decoder_selected`)
            let use_x2 = select_x2_table(regenerated_size, source.len());
            let HuffmanScratch { table, cache } = scratch;
            if let Some(hit) = cache.lookup(source, use_x2) {
                let bytes_read = cache.restore(hit, table);
                vprintln!("Restored huffman table using {bytes_read} bytes");
                return Ok(bytes_read);
            }
            let bytes_read = table.build_decoder_selected(source, use_x2)?;
            cache.record_and_promote(source, bytes_read as usize, use_x2, table);

            vprintln!("Built huffman table using {bytes_read} bytes");
            Ok(bytes_read)
        },
        LiteralsSectionType::Treeless if scratch.table.max_num_bits == 0 => {
            Err(DecompressLiteralsError::UninitializedHuffmanTable)
        },

        _ => Ok(0),
    }
}

/// Jump-table parse and per-stream bounds shared by the staging and direct
/// 4-stream paths. `source` is the section body with the tree description
/// already skipped. The returned bounds index into `source`, jump-table
/// offset included: the interleaved fast loops' tail reader floors at the
/// jump table start (the reference's `ilowest`).
fn parse_stream_bounds(
    regenerated_size: usize,
    source: &[u8],
) -> Result<[(usize, usize); 4], DecompressLiteralsError> {
    use DecompressLiteralsError as err;
    // The quarter split needs a non-degenerate fourth segment (libzstd's
    // MIN_LITERALS_FOR_4_STREAMS).
    if regenerated_size < 6 {
        return Err(err::LiteralsTooSmallFor4Streams {
            got: regenerated_size,
        });
    }
    // build jumptable
    if source.len() < 6 {
        return Err(err::MissingBytesForJumpHeader { got: source.len() });
    }
    let jump1 = source[0] as usize + ((source[1] as usize) << 8);
    let jump2 = jump1 + source[2] as usize + ((source[3] as usize) << 8);
    let jump3 = jump2 + source[4] as usize + ((source[5] as usize) << 8);
    let streams_len = source.len() - 6;
    if streams_len < jump3 {
        return Err(err::MissingBytesForLiterals {
            got: streams_len,
            needed: jump3,
        });
    }
    Ok([
        (6, 6 + jump1),
        (6 + jump1, 6 + jump2),
        (6 + jump2, 6 + jump3),
        (6 + jump3, source.len()),
    ])
}

/// Decompress the provided literals section and source into the provided `target`.
/// This function is used when the literals section is `Compressed` or `Treeless`
///
/// Returns the number of bytes read.
fn decompress_literals(
    section: &LiteralsSection,
    scratch: &mut HuffmanScratch,
    source: &[u8],
    target: &mut Vec<u8>,
) -> Result<u32, DecompressLiteralsError> {
    use DecompressLiteralsError as err;

    let start_len = target.len();
    let compressed_size = section.compressed_size.ok_or(err::MissingCompressedSize)? as usize;
    let num_streams = section.num_streams.ok_or(err::MissingNumStreams)?;

    target.reserve(section.regenerated_size as usize);
    let source = &source[0..compressed_size];
    let mut bytes_read = prepare_section_table(
        section.ls_type,
        section.regenerated_size as usize,
        scratch,
        source,
    )?;

    let source = &source[bytes_read as usize..];

    if num_streams == 4 {
        let stream_bounds = parse_stream_bounds(section.regenerated_size as usize, source)?;

        // decode 4 streams. The format splits the literals into four equal
        // parts (the fourth may be smaller), so stream k decodes exactly
        // `segment` bytes (the last stream the remainder).
        let total_out = section.regenerated_size as usize;
        let segment = total_out.div_ceil(4);
        let seg_end = [segment, 2 * segment, 3 * segment, total_out];

        // Fast interleaved path: needs one 8 byte window per stream and enough output
        // for the 4-way interleave to make progress (stream 4 must start before the end)
        if total_out > 3 * segment
            && stream_bounds.iter().all(|&(s, e)| e - s >= 8)
            && scratch.table.max_num_bits >= 1
        {
            // The interleave plus `finish_streams` write every byte of the
            // output region before anything can read it, and the literals
            // buffer is per-block scratch (cleared before the next section
            // is decoded into it; truncated back below on error), so the
            // region is published uninitialized: `resize(.., 0)` would
            // memset a full literals section on every block for nothing.
            let out_start = target.len();
            target.reserve(total_out);
            #[cfg(debug_assertions)]
            {
                // Poison wall over the region `set_len` is about to publish
                // plus the margin behind it (the encoding::poison contract,
                // mirrored on the decode side): a byte the interleave never
                // writes reads back as the pattern — defined behavior where
                // the raw uninitialized read would be UB — and any write
                // past the published region disturbs the margin, which the
                // exit check below reports with this checkpoint. The extra
                // reserve grows the allocation only in debug builds.
                use crate::encoding::poison;
                target.reserve(total_out + poison::MARGIN);
                for b in &mut target.spare_capacity_mut()[..total_out + poison::MARGIN] {
                    b.write(poison::PATTERN);
                }
            }
            // SAFETY: the spare capacity was reserved above; the whole
            // region is written on success and the length is restored on
            // the error paths. clippy::uninit_vec flags exactly the pattern
            // chosen here: the interleave plus `finish_streams` fully
            // overwrite the region before anything can read it, so the
            // memset a zeroing `resize` would pay is pure waste.
            #[allow(clippy::uninit_vec)]
            unsafe {
                target.set_len(out_start + total_out);
            };
            let out = &mut target[out_start..];
            let res = if scratch.table.x2_table().is_empty() {
                decompress_4streams_interleaved(&scratch.table, source, &stream_bounds, out)
            } else {
                decompress_4streams_interleaved_x2(&scratch.table, source, &stream_bounds, out)
            };
            #[cfg(debug_assertions)]
            {
                // Margin check before the error path restores the length:
                // the loops hand their op[] offsets back bounded by the
                // segment ends (finish_streams rejects anything past them),
                // so nothing legitimately touches the margin on either
                // outcome. Runs here, before the caller's 16-byte literal
                // wildcopy zeroing may legitimately overwrite the first
                // slack bytes.
                use crate::encoding::poison;
                let end = out_start + total_out;
                let span = (target.capacity() - end).min(poison::MARGIN);
                if span > 0 {
                    // SAFETY: `end + span` stays inside the margin the poison
                    // fill initialized above, so the bytes read are defined.
                    let bytes =
                        unsafe { core::slice::from_raw_parts(target.as_ptr().add(end), span) };
                    poison::assert_intact(bytes, "literals staging (4-stream interleave exit)");
                }
            }
            if let Err(e) = res {
                target.truncate(out_start);
                return Err(e);
            }
        } else {
            // Slow path: same per-stream segment contract as the fast path
            // (and libzstd's op/olimit + endOfDStream checks). A stream that
            // encodes past its quarter would shift every later segment's
            // output position, so it is corruption even when the totals
            // still add up. Decodes through `HuffmanDecoder`, so an X2-built
            // table needs its single-symbol table re-derived.
            scratch.table.materialize_x1_table();
            let tl = scratch.table.max_num_bits as isize;
            let mut seg_start = 0;
            for (&(start, end), &seg_end) in stream_bounds.iter().zip(seg_end.iter()) {
                let seg_len = seg_end - seg_start;
                // stream_bounds carry the +6 jump-table offset of the fast
                // region; this source still holds the jump table.
                let stream = &source[start..end];
                let mut decoder = HuffmanDecoder::new(&scratch.table);
                let mut br = BitReaderReversed::new(stream);
                if !br.skip_padding_marker() {
                    return Err(DecompressLiteralsError::ExtraPadding { skipped_bits: 9 });
                }
                decoder.init_state(&mut br);

                let mut produced = 0;
                while produced < seg_len && br.bits_remaining() > -tl {
                    target.push(decoder.decode_symbol());
                    decoder.next_state(&mut br);
                    produced += 1;
                }
                if produced != seg_len {
                    return Err(DecompressLiteralsError::DecodedLiteralCountMismatch {
                        decoded: produced,
                        expected: seg_len,
                    });
                }
                if br.bits_remaining() != -tl {
                    return Err(DecompressLiteralsError::BitstreamReadMismatch {
                        read_til: br.bits_remaining(),
                        expected: -tl,
                    });
                }
                seg_start = seg_end;
            }
        }

        bytes_read += source.len() as u32;
    } else {
        // just decode the one stream: through `HuffmanDecoder`, so an
        // X2-built table needs its single-symbol table re-derived
        assert_eq!(num_streams, 1);
        scratch.table.materialize_x1_table();
        let mut decoder = HuffmanDecoder::new(&scratch.table);
        let mut br = BitReaderReversed::new(source);
        if !br.skip_padding_marker() {
            return Err(DecompressLiteralsError::ExtraPadding { skipped_bits: 9 });
        }
        decoder.init_state(&mut br);
        // Count-driven like the reference's 1X body (`HUF_decodeStreamX1`
        // fills to dstEnd, the zero-padding reader making overshoots
        // defined), then the exact-consumption gate that is
        // `BIT_endOfDStream`.
        let tl = scratch.table.max_num_bits as isize;
        for _ in 0..section.regenerated_size {
            target.push(decoder.decode_and_advance(&mut br));
        }
        if br.bits_remaining() != -tl {
            return Err(DecompressLiteralsError::BitstreamReadMismatch {
                read_til: br.bits_remaining(),
                expected: -tl,
            });
        }
        bytes_read += source.len() as u32;
    }

    if target.len() - start_len != section.regenerated_size as usize {
        return Err(DecompressLiteralsError::DecodedLiteralCountMismatch {
            decoded: target.len() - start_len,
            expected: section.regenerated_size as usize,
        });
    }

    Ok(bytes_read)
}

/// Decode four interleaved Huffman streams in parallel (port of the official zstd
/// `HUF_decompress4X1_usingDTable_internal_fast_c_loop`).
///
/// Each stream keeps its bitstream MSB-aligned in a u64 with a 1 marker below the
/// unconsumed bits (`trailing_zeros` then yields the bits consumed since the last
/// reload - no separate counter needed), all four streams advance together with
/// five decoded symbols per iteration, and bounds checks are amortized: the loop
/// bound is precomputed from the minimum of output/5 and input/7 iterations.
///
/// `region` holds the four streams back to back; `stream_bounds` are the (start, end)
/// offsets into `region`. The output is written into `out` (exactly the section's
/// regenerated size; every byte is written on success). Every stream must decode
/// exactly its quarter of the output, as guaranteed by the format.
/// Read `n` (1..=11) little-endian bits starting at bit `lo` of `s`. The
/// caller keeps `lo + n` inside `s`.
#[inline(always)]
fn flat_read_field(s: &[u8], lo: usize, n: u32) -> usize {
    let byte = lo >> 3;
    let off = (lo & 7) as u32;
    let mut v = (s[byte] as u32) >> off;
    let mut got = 8 - off;
    let mut j = 1usize;
    while got < n {
        v |= (s[byte + j] as u32) << got;
        got += 8;
        j += 1;
    }
    (v & ((1u32 << n) - 1)) as usize
}

/// Decode one lane of a 4-stream literals section whose Huffman code is
/// uniform: every present symbol is `L` bits, so the lane's `n * L` data bits
/// sit at the low end of `stream` and each symbol has a fixed bit offset.
/// The lane is decoded from its top data bit down, `K` two-symbol lookups per
/// 64-bit window (the window advances a whole number of bytes) and a scalar
/// tail under 64 bits. `K` is the largest count with `K * 2L <= 64` and
/// `8 | K * 2L`.
#[inline(always)]
fn decode_flat_lane<const L: u32, const K: usize>(
    stream: &[u8],
    out: &mut [u8],
    syms: &[u8],
    pairs: &[u16],
) {
    const {
        assert!(K * 2 * L as usize <= 64 && (K * 2 * L as usize) % 8 == 0);
    }
    let code_bits = L as usize;
    let lane_len = out.len();
    let total_bits = lane_len * code_bits;
    // Head symbols up to the byte boundary of the remaining data bits.
    let mut head = 0usize;
    while ((lane_len - head) * code_bits) % 8 != 0 {
        head += 1;
    }
    for (i, slot) in out[..head].iter_mut().enumerate() {
        let code = flat_read_field(stream, total_bits - (i + 1) * code_bits, L);
        *slot = syms[code];
    }
    let rem = lane_len - head;
    debug_assert_eq!(rem % 2, 0);
    let pair_bits = 2 * code_bits;
    let step = K * pair_bits / 8;
    let mut ip = rem * code_bits / 8;
    let mut o = head;
    let mut left = rem / 2;
    debug_assert_eq!(pairs.len(), 1usize << pair_bits);
    let stream_ptr = stream.as_ptr();
    let pairs_ptr = pairs.as_ptr();
    let out_ptr = out.as_mut_ptr();
    let window_pairs = 64usize.div_ceil(pair_bits);
    while left >= window_pairs {
        debug_assert!(left >= K);
        // SAFETY: `ip == left * pair_bits / 8`, so the loop condition gives
        // `ip >= 8`; the lane geometry keeps `ip <= stream.len() - 1` because
        // the stream holds `floor(total_bits / 8) + 1` bytes and the head
        // consumed the unaligned prefix. The u64 load is unaligned and read
        // little-endian.
        let mut win = unsafe {
            stream_ptr
                .add(ip - 8)
                .cast::<u64>()
                .read_unaligned()
                .to_le()
        };
        for _ in 0..K {
            let idx = (win >> (64 - pair_bits)) as usize;
            win <<= pair_bits;
            // SAFETY: `idx < 1 << pair_bits == pairs.len()` because the shift
            // leaves only the low `pair_bits` bits; `o + 2 <= lane_len`
            // because every lookup writes two symbols of a zone whose
            // remaining symbol count is even, and `K <= window_pairs` keeps
            // `left >= K` inside the loop. The u16 store is unaligned and
            // little-endian so the pair's low byte lands at `out[o]`.
            unsafe {
                let pair = *pairs_ptr.add(idx);
                out_ptr.add(o).cast::<u16>().write_unaligned(pair.to_le());
            }
            o += 2;
        }
        left -= K;
        ip -= step;
    }
    for t in 0..left {
        let lo = (left - 1 - t) * pair_bits;
        let first = flat_read_field(stream, lo + code_bits, L);
        let second = flat_read_field(stream, lo, L);
        out[o + 2 * t] = syms[first];
        out[o + 2 * t + 1] = syms[second];
    }
    debug_assert_eq!(o + 2 * left, lane_len);
}

/// Length-4 flat lane through AVX2: a 16-byte load is reversed, split into
/// low and high nibbles, both nibbles look up their symbol through
/// `pshufb`, and the two streams interleave into 32 output bytes. Lane
/// geometry (head symbol, descending byte order, tail pairs) matches
/// [`decode_flat_lane::<4, 8>`] byte for byte; the head and the sub-16-byte
/// tail stay scalar.
///
/// # Safety
///
/// AVX2 must be available. `syms.len()` must be 16 and `stream.len()` must be
/// the lane geometry `(out.len() * 4 >> 3) + 1`.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "avx2")]
unsafe fn decode_flat_lane4_avx2(stream: &[u8], out: &mut [u8], syms: &[u8]) {
    use core::arch::x86_64::*;

    let lane_len = out.len();
    debug_assert_eq!(syms.len(), 16);
    debug_assert_eq!(stream.len(), ((lane_len * 4) >> 3) + 1);
    let head = lane_len & 1;
    let mut ip = (lane_len - head) / 2;
    let mut o = head;
    let stream_ptr = stream.as_ptr();
    let syms_ptr = syms.as_ptr();
    let out_ptr = out.as_mut_ptr();
    if head != 0 {
        // SAFETY: an odd lane leaves its head code in the low nibble of byte
        // `ip`, below the stop bit; `byte & 0x0f < 16 == syms.len()`.
        unsafe {
            let byte = *stream_ptr.add(ip);
            *out_ptr = *syms_ptr.add((byte & 0x0f) as usize);
        }
    }
    // SAFETY: `syms.len() == 16`, so the 16-byte table load stays inside it.
    let table = unsafe { _mm_loadu_si128(syms_ptr.cast()) };
    let table256 = _mm256_broadcastsi128_si256(table);
    let rev16 = _mm_setr_epi8(15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0);
    let rev32 = _mm256_broadcastsi128_si256(rev16);
    let mask0f = _mm_set1_epi8(0x0f);
    let mask0f256 = _mm256_set1_epi8(0x0f);
    while ip >= 32 {
        // SAFETY: `ip` never exceeds the lane's data bytes, so the 32-byte
        // load at `ip - 32` stays inside `stream`. Each input byte carries
        // two output symbols, so a 64-symbol store stays inside `out`: `o`
        // starts at `head` and advances by 64 while `ip` drops by 32 pairs.
        unsafe {
            let v = _mm256_loadu_si256(stream_ptr.add(ip - 32).cast());
            let vr = _mm256_shuffle_epi8(v, rev32);
            let lo = _mm256_and_si256(vr, mask0f256);
            let hi = _mm256_and_si256(_mm256_srli_epi16(vr, 4), mask0f256);
            let sym_lo = _mm256_shuffle_epi8(table256, lo);
            let sym_hi = _mm256_shuffle_epi8(table256, hi);
            let even = _mm256_unpacklo_epi8(sym_hi, sym_lo);
            let odd = _mm256_unpackhi_epi8(sym_hi, sym_lo);
            // The lower addressed input bytes sit in the upper 128-bit lane
            // after the per-lane reversal, so the later outputs come from it.
            let first = _mm256_permute2x128_si256(even, odd, 0x31);
            let second = _mm256_permute2x128_si256(even, odd, 0x20);
            _mm256_storeu_si256(out_ptr.add(o).cast(), first);
            _mm256_storeu_si256(out_ptr.add(o + 32).cast(), second);
        }
        ip -= 32;
        o += 64;
    }
    while ip >= 16 {
        // SAFETY: same geometry as the 32-byte loop with 16 input bytes and
        // 32 output symbols.
        unsafe {
            let v = _mm_loadu_si128(stream_ptr.add(ip - 16).cast());
            let vr = _mm_shuffle_epi8(v, rev16);
            let lo = _mm_and_si128(vr, mask0f);
            let hi = _mm_and_si128(_mm_srli_epi16(vr, 4), mask0f);
            let sym_lo = _mm_shuffle_epi8(table, lo);
            let sym_hi = _mm_shuffle_epi8(table, hi);
            _mm_storeu_si128(out_ptr.add(o).cast(), _mm_unpacklo_epi8(sym_hi, sym_lo));
            _mm_storeu_si128(
                out_ptr.add(o + 16).cast(),
                _mm_unpackhi_epi8(sym_hi, sym_lo),
            );
        }
        ip -= 16;
        o += 32;
    }
    while ip > 0 {
        // SAFETY: `ip > 0` keeps the byte load inside the data bytes, the
        // nibble values stay below `syms.len() == 16`, and one input byte
        // writes its two output symbols before `o` reaches `lane_len`.
        unsafe {
            let byte = *stream_ptr.add(ip - 1);
            *out_ptr.add(o) = *syms_ptr.add((byte >> 4) as usize);
            *out_ptr.add(o + 1) = *syms_ptr.add((byte & 0x0f) as usize);
        }
        ip -= 1;
        o += 2;
    }
    debug_assert_eq!(o, lane_len);
}

/// Fast path for either 4-stream interleaved decode when the Huffman code is
/// uniform (`2L <= 11`). Returns `None` unless all four lanes carry the exact
/// valid-frame geometry: `lane_len == (n * L) / 8 + 1` with the stop bit
/// directly above the `n * L` data bits, so every corrupt or unusual section
/// keeps the generic loops' verdict.
#[inline(never)]
fn try_decompress_4streams_flat(
    table: &HuffmanTable,
    region: &[u8],
    stream_bounds: &[(usize, usize); 4],
    out: &mut [u8],
) -> Option<()> {
    let l = table.flat_len() as u32;
    if l == 0 {
        return None;
    }
    let total_out = out.len();
    let segment = total_out.div_ceil(4);
    let seg_end = [segment, 2 * segment, 3 * segment, total_out];
    let mut seg_start = 0usize;
    for (s, &(b0, b1)) in stream_bounds.iter().enumerate() {
        let n = seg_end[s] - seg_start;
        if n == 0 {
            return None;
        }
        let lane = region.get(b0..b1)?;
        let total_bits = n * l as usize;
        if lane.len() != (total_bits >> 3) + 1 {
            return None;
        }
        if (lane[total_bits >> 3] >> (total_bits & 7)) != 1 {
            return None;
        }
        seg_start = seg_end[s];
    }
    let syms = table.flat_syms();
    let pairs = table.flat_pairs();
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    let simd4 = l == 4 && super::simd_tier::avx2();
    let mut seg_start = 0usize;
    for (s, &(b0, b1)) in stream_bounds.iter().enumerate() {
        let dst = &mut out[seg_start..seg_end[s]];
        let lane = &region[b0..b1];
        match l {
            1 => decode_flat_lane::<1, 32>(lane, dst, syms, pairs),
            2 => decode_flat_lane::<2, 16>(lane, dst, syms, pairs),
            3 => decode_flat_lane::<3, 8>(lane, dst, syms, pairs),
            #[cfg(all(target_arch = "x86_64", feature = "std"))]
            4 if simd4 && dst.len() >= 32 => {
                // SAFETY: `avx2()` checked the runtime feature, the geometry
                // gate above pinned `lane.len()` to `(n * 4 >> 3) + 1`, and
                // `flat_syms` holds `1 << flat_len == 16` entries for a
                // length-4 uniform table. Shorter lanes have no full 16-byte
                // chunk and keep the scalar pair loop.
                unsafe { decode_flat_lane4_avx2(lane, dst, syms) };
            },
            4 => decode_flat_lane::<4, 8>(lane, dst, syms, pairs),
            _ => decode_flat_lane::<5, 4>(lane, dst, syms, pairs),
        }
        seg_start = seg_end[s];
    }
    Some(())
}

#[allow(clippy::too_many_lines)]
fn decompress_4streams_interleaved(
    table: &HuffmanTable,
    region: &[u8],
    stream_bounds: &[(usize, usize); 4],
    out: &mut [u8],
) -> Result<(), DecompressLiteralsError> {
    let tl = table.max_num_bits;
    // Checked input, not an assumption: the table builder rejects
    // `MaxBitsTooHigh` (huff0 `build_table_from_weights`) before a table
    // with tl > 11 is ever published. The reload retreat below reads up to
    // 7 bytes per iteration, which stays in bounds only while 5 symbols
    // cost at most 55 bits, i.e. tl <= 11.
    debug_assert!((1..=11).contains(&tl));
    if table.flat_len() != 0
        && try_decompress_4streams_flat(table, region, stream_bounds, out).is_some()
    {
        return Ok(());
    }
    let shift = 64 - tl as u32;
    let packed = table.packed_table();
    debug_assert_eq!(packed.len(), 1 << tl);

    // per-stream output segments: stream k ends at (k+1) * segment, stream 4 at total_out
    let total_out = out.len();
    let segment = total_out.div_ceil(4);
    let seg_end = [segment, 2 * segment, 3 * segment, total_out];

    // Stream state runs on raw pointers (see the X2 loop): folding the
    // region/out bases into ip[]/op[] keeps the fast loop's live values down
    // at 14 so the reload section stays spill-free.

    // initialize the four bit windows. Reading is backwards from the stream end;
    // the padding and final 1 marker of the last byte are shifted out.
    let base = region.as_ptr();
    let mut ip = [base; 4];
    let mut bits = [0u64; 4];
    for s in 0..4 {
        let p = stream_bounds[s].1 - 8;
        let last_byte = region[p + 7];
        let skip = if last_byte != 0 {
            1 + last_byte.leading_zeros()
        } else {
            0
        };
        // SAFETY: `p` is a stream end minus 8; the caller keeps every stream
        // end inside `region`, so the offset stays in bounds.
        ip[s] = unsafe { base.add(p) };
        bits[s] = (u64::from_le_bytes(region[p..][..8].try_into().unwrap()) | 1) << skip;
    }

    // stream k starts writing at k * segment (stream 4 takes the remainder)
    let out_base = out.as_mut_ptr();
    // SAFETY: the caller's fast-path gate `total_out > 3 * segment` keeps
    // every stream offset below `out.len()`.
    let mut op = [
        out_base,
        unsafe { out_base.add(segment) },
        unsafe { out_base.add(2 * segment) },
        unsafe { out_base.add(3 * segment) },
    ];
    // SAFETY: one past the end of `out`.
    let out_end = unsafe { out_base.add(total_out) };

    macro_rules! decode_sym {
        ($s:literal, $k:literal) => {{
            // SAFETY: `bits >> shift` is below 2^tl == packed.len() by
            // construction, and the write lands below the iteration bound
            // precomputed from the output size.
            let entry = unsafe { *packed.get_unchecked((bits[$s] >> shift) as usize) };
            // SAFETY: each stream advances 5 bytes per inner iteration and
            // the `iters` bound keeps even op[3] (the highest cursor) below
            // `out_end`, so the write at +$k lands inside `out`.
            unsafe { *op[$s].add($k) = (entry >> 8) as u8 };
            bits[$s] <<= entry & 0x3f;
        }};
    }
    macro_rules! reload {
        ($s:literal) => {{
            let ctz = bits[$s].trailing_zeros() as usize;
            // SAFETY: each reload consumes at most 7 bytes and the iteration
            // count is bounded by ip[0]'s distance to the region start, so
            // the 8 byte read never crosses below `region` (streams sit
            // back to back inside it).
            unsafe {
                ip[$s] = ip[$s].sub(ctz >> 3);
                bits[$s] = (crate::bit_io::load_le64(ip[$s]) | 1) << (ctz & 7);
                op[$s] = op[$s].add(5);
            }
        }};
    }

    loop {
        // Each iteration produces 5 output symbols per stream and consumes at most
        // 7 bytes (11 bits * 5 = 55 bits) per stream. Run only as many iterations as
        // both bounds safely allow, then re-check.
        let iters =
            ((ip[0] as usize - base as usize) / 7).min((out_end as usize - op[3] as usize) / 5);
        if iters == 0 {
            break;
        }
        // A stream crossing below its predecessor ends the interleaved
        // loop (`goto _out` in the reference): the per-stream window
        // bound in `finish_streams` is the corruption gate, not this.
        if ip[1] < ip[0] || ip[2] < ip[1] || ip[3] < ip[2] {
            break;
        }
        // SAFETY: `iters` is capped by `(out_end - op[3]) / 5` above, so the
        // offset stays at or before `out_end`.
        let olimit = unsafe { op[3].add(iters * 5) };

        loop {
            // Decode 5 symbols in each of the 4 streams, fully unrolled so the
            // four streams stay in registers and their independent loads overlap.
            decode_sym!(0, 0);
            decode_sym!(1, 0);
            decode_sym!(2, 0);
            decode_sym!(3, 0);
            decode_sym!(0, 1);
            decode_sym!(1, 1);
            decode_sym!(2, 1);
            decode_sym!(3, 1);
            decode_sym!(0, 2);
            decode_sym!(1, 2);
            decode_sym!(2, 2);
            decode_sym!(3, 2);
            decode_sym!(0, 3);
            decode_sym!(1, 3);
            decode_sym!(2, 3);
            decode_sym!(3, 3);
            decode_sym!(0, 4);
            decode_sym!(1, 4);
            decode_sym!(2, 4);
            decode_sym!(3, 4);

            reload!(0);
            reload!(1);
            reload!(2);
            reload!(3);

            if op[3] >= olimit {
                break;
            }
        }
    }

    // hand the pointer state back to the scalar tail as region/out offsets
    let ip = ip.map(|p| p as usize - base as usize);
    let op = op.map(|p| p as usize - out_base as usize);

    // Finish each stream with the scalar decoder, bounded by its segment end.
    finish_streams(table, region, stream_bounds, &seg_end, &ip, &bits, &op, out)?;

    Ok(())
}

/// Per-stream tail of the X1 interleaved loop: hands the u64 window state
/// (bit position `ip[s]`, marker at `bits[s].trailing_zeros()`) back to a
/// regular bit reader and decodes the remaining symbols of the stream's
/// segment one at a time through the single-symbol table. The X2 loop has
/// its own double-symbol tail (`finish_streams_x2`); the two must not be
/// merged: on an exhausted stream the frozen window rotates, and a
/// double-symbol lookup picks a different pair from those rotations than
/// two single-symbol lookups, so the tails emit different garbage.
#[allow(clippy::too_many_arguments)]
fn finish_streams(
    table: &HuffmanTable,
    region: &[u8],
    stream_bounds: &[(usize, usize); 4],
    seg_end: &[usize; 4],
    ip: &[usize; 4],
    bits: &[u64; 4],
    op: &[usize; 4],
    out: &mut [u8],
) -> Result<(), DecompressLiteralsError> {
    use DecompressLiteralsError as err;

    let tl = table.max_num_bits as isize;
    let packed = table.packed_table();
    let shift = 64 - table.max_num_bits as u32;
    debug_assert_eq!(packed.len(), 1 << table.max_num_bits);
    for s in 0..4 {
        let start = stream_bounds[s].0;
        // The handoff bounds (the reference's `HUF_initRemainingDStream`
        // gates): the window may sit at most 8 bytes below the stream
        // start, and the loop may not have written past its segment.
        if ip[s] + 8 < start {
            return Err(err::BitstreamReadMismatch {
                read_til: 0,
                expected: -tl,
            });
        }
        if op[s] > seg_end[s] {
            return Err(err::DecodedLiteralCountMismatch {
                decoded: op[s],
                expected: seg_end[s],
            });
        }

        // Scalar tail as an exact mirror of the reference's
        // `HUF_decodeStreamX1` on a `BIT_DStream` over the whole region
        // (`start` = the jump table, the reference's `ilowest` floor).
        // Verdict parity alone is not enough: an exhausted tail decodes
        // rotations of the frozen floor window and the reference ACCEPTS
        // that output, so the garbage bytes themselves must match.
        let read64 = |p: usize| u64::from_le_bytes(region[p..][..8].try_into().unwrap());
        let mut ptr = ip[s];
        let mut consumed = bits[s].trailing_zeros();
        let mut window = read64(ptr);
        let mut o = op[s];

        // Four-symbol batches under reload protection:
        // `while ((BIT_reloadDStream() == unfinished) & (p < pEnd-3))`.
        // The reload sits in the loop CONDITION in the reference, so it
        // also runs on the iteration that exits — and the short-tail
        // `else` branch reloads once too. Entering the unguarded phase
        // without that final refresh could leave `consumed >= 64`, and
        // the rotation mask below would read the wrong bits.
        loop {
            let want = (consumed >> 3) as usize;
            let unfinished = if consumed > 64 {
                false // overflow
            } else if ptr >= 8 {
                ptr -= want;
                consumed &= 7;
                window = read64(ptr);
                true
            } else if ptr > 0 {
                let clamped = want > ptr;
                let nb = want.min(ptr);
                ptr -= nb;
                consumed -= 8 * nb as u32;
                window = read64(ptr);
                !clamped
            } else {
                false // endOfBuffer at the floor
            };
            if !unfinished || o + 3 >= seg_end[s] {
                break;
            }
            for _ in 0..4 {
                // `BIT_lookBitsFast` in release mode masks the shift at
                // 63 bits, so past-64 consumption keeps rotating the
                // (possibly frozen) window exactly like the reference.
                let entry = packed[((window << (consumed & 63)) >> shift) as usize];
                out[o] = (entry >> 8) as u8;
                o += 1;
                consumed += u32::from(entry & 0x3f);
            }
        }
        // Unguarded tail: the window is frozen at the reload floor and
        // every remaining symbol is a rotation lookup (`while (p < pEnd)`
        // with no reload in the reference).
        while o < seg_end[s] {
            let entry = packed[((window << (consumed & 63)) >> shift) as usize];
            out[o] = (entry >> 8) as u8;
            o += 1;
            consumed += u32::from(entry & 0x3f);
        }
    }

    Ok(())
}

/// Per-stream tail of the X2 interleaved loop, the double-symbol
/// counterpart of `finish_streams`: same handoff bounds (the reference's
/// `HUF_initRemainingDStream` gates), then an exact mirror of the
/// reference's `HUF_decodeStreamX2` on a `BIT_DStream` over the whole
/// region (`start` = the jump table, the reference's `ilowest` floor).
/// Verdict parity alone is not enough here either: an exhausted tail
/// decodes rotations of the frozen floor window and the reference ACCEPTS
/// that output, and a pair lookup consumes both symbols' bits in one
/// step, so the garbage bytes match only under this phase structure.
#[allow(clippy::too_many_arguments)]
fn finish_streams_x2(
    table: &HuffmanTable,
    region: &[u8],
    stream_bounds: &[(usize, usize); 4],
    seg_end: &[usize; 4],
    ip: &[usize; 4],
    bits: &[u64; 4],
    op: &[usize; 4],
    out: &mut [u8],
) -> Result<(), DecompressLiteralsError> {
    use DecompressLiteralsError as err;

    let tl = table.max_num_bits as isize;
    let dt = table.x2_table();
    // The X2 table is always a full 2^11 grid (the fast loop's `dt.len()`
    // contract), so every index below masks into it exactly like the
    // reference's fixed-`dtLog` lookups.
    debug_assert_eq!(dt.len(), 1 << 11);

    for s in 0..4 {
        let start = stream_bounds[s].0;
        // The same handoff bounds as `finish_streams`.
        if ip[s] + 8 < start {
            return Err(err::BitstreamReadMismatch {
                read_til: 0,
                expected: -tl,
            });
        }
        if op[s] > seg_end[s] {
            return Err(err::DecodedLiteralCountMismatch {
                decoded: op[s],
                expected: seg_end[s],
            });
        }

        let read64 = |p: usize| u64::from_le_bytes(region[p..][..8].try_into().unwrap());
        let mut ptr = ip[s];
        let mut consumed = bits[s].trailing_zeros();
        let mut window = read64(ptr);
        let mut o = op[s];
        let end = seg_end[s];

        // `BIT_reloadDStream` with `limitPtr` floored at the region start
        // plus 8: the same condition-in-loop model `finish_streams` uses,
        // shared by all three guarded phases below.
        macro_rules! reload {
            () => {{
                let want = (consumed >> 3) as usize;
                if consumed > 64 {
                    false // overflow
                } else if ptr >= 8 {
                    ptr -= want;
                    consumed &= 7;
                    window = read64(ptr);
                    true
                } else if ptr > 0 {
                    let clamped = want > ptr;
                    let nb = want.min(ptr);
                    ptr -= nb;
                    consumed -= 8 * nb as u32;
                    window = read64(ptr);
                    !clamped
                } else {
                    // endOfBuffer (or completed) at the floor
                    false
                }
            }};
        }
        // One `HUF_decodeSymbolX2`: an 11-bit index into the pair table,
        // the two sequence bytes written together, then the summed bit
        // count. `BIT_lookBitsFast` masks the shift at 63 bits, so
        // past-64 consumption keeps rotating the (possibly frozen)
        // window exactly like the reference.
        macro_rules! decode_pair {
            () => {{
                let entry = dt[((window << (consumed & 63)) >> 53) as usize];
                out[o..o + 2].copy_from_slice(&(entry as u16).to_le_bytes());
                o += (entry >> 24) as usize;
                consumed += (entry >> 16) & 0x3f;
            }};
        }

        // Five pair lookups per round while ten bytes remain
        // (`while ((reload == unfinished) & (p < pEnd-9))`); fewer than
        // eight bytes left skips the phase but still refreshes once.
        if end - o >= 8 {
            loop {
                let unfinished = reload!();
                if !unfinished || o + 9 >= end {
                    break;
                }
                for _ in 0..5 {
                    decode_pair!();
                }
            }
        } else {
            reload!();
        }
        // Guarded single lookups while two bytes remain, then the same
        // loop without the reload (the window stays frozen).
        if end - o >= 2 {
            loop {
                let unfinished = reload!();
                if !unfinished || o + 2 > end {
                    break;
                }
                decode_pair!();
            }
            while o + 2 <= end {
                decode_pair!();
            }
        }
        // The last symbol: one byte written, and a pair entry's
        // consumption clamps at the container width
        // (`HUF_decodeLastSymbolX2`'s bitsConsumed hack).
        if o < end {
            let entry = dt[((window << (consumed & 63)) >> 53) as usize];
            out[o] = entry as u8;
            let nb = (entry >> 16) & 0x3f;
            if entry >> 24 == 1 {
                consumed += nb;
            } else if consumed < 64 {
                consumed += nb;
                if consumed > 64 {
                    consumed = 64;
                }
            }
        }
    }

    Ok(())
}

/// Decide between the single-symbol (X1) and double-symbol (X2) huffman
/// decoding table from the literals section sizes. Port of libzstd's
/// `HUF_selectDecoder` / `algoTime`: Q quantizes the compression ratio of the
/// literals, and the two cost models trade the (higher) X2 table build time
/// against its (lower) per-256-bytes decode time; X2 additionally gets a
/// slight penalty for its larger memory footprint.
fn select_x2_table(dst_size: usize, c_src_size: usize) -> bool {
    /// (table_time, decode_time_per_256_bytes) for [X1, X2] per ratio quant Q.
    #[rustfmt::skip]
    const ALGO_TIME: [[(u32, u32); 2]; 16] = [
        [(0, 0), (1, 1)], [(0, 0), (1, 1)],
        [(150, 216), (381, 119)], [(170, 205), (514, 112)],
        [(177, 199), (539, 110)], [(197, 194), (644, 107)],
        [(221, 192), (735, 107)], [(256, 189), (881, 106)],
        [(359, 188), (1167, 109)], [(582, 187), (1570, 114)],
        [(688, 187), (1712, 122)], [(825, 186), (1965, 136)],
        [(976, 185), (2131, 150)], [(1180, 186), (2070, 175)],
        [(1377, 185), (1731, 202)], [(1412, 185), (1695, 202)],
    ];

    let q = if c_src_size >= dst_size {
        15
    } else {
        (c_src_size * 16 / dst_size).min(15)
    };
    let d256 = (dst_size >> 8) as u32;
    let t0 = ALGO_TIME[q][0].0 + ALGO_TIME[q][0].1 * d256;
    let t1 = ALGO_TIME[q][1].0 + ALGO_TIME[q][1].1 * d256;
    let t1 = t1 + (t1 >> 5);
    t1 < t0
}

/// Double-symbol variant of the interleaved 4-stream decoder, port of libzstd's
/// `HUF_decompress4X2_usingDTable_internal_fast_c_loop`.
///
/// Each lookup produces one or two literal bytes (written as a single unaligned
/// u16) and consumes the summed bit count, roughly halving the
/// load→shift→load dependency chain per decoded byte on skewed distributions.
/// The iteration bound takes the minimum over all four output segments
/// (each iteration writes at most 10 bytes per stream), which also keeps every
/// u16 write at least one byte away from the segment end: the four writes
/// preceding a lookup advance by at most 8, so a lookup starting within an
/// iteration never starts at `seg_end - 1` and cannot spill into the next
/// stream's territory. The final byte of each stream is written by the scalar
/// finish loop. `out` holds exactly the section's regenerated size; every byte
/// is written on success.
/// BMI2 dispatch for the X2 interleaved loop. The tier gate is shared with
/// the sequence executor (see `simd_tier`); under BMI2 the hot stretch runs
/// as the inline-asm block below, and the scalar tier keeps the pure-Rust
/// body this file defines, where the per-lookup `bits` shift compiles to
/// `shl %cl` with its staging `mov`.
fn decompress_4streams_interleaved_x2(
    table: &HuffmanTable,
    region: &[u8],
    stream_bounds: &[(usize, usize); 4],
    out: &mut [u8],
) -> Result<(), DecompressLiteralsError> {
    if table.flat_len() != 0
        && try_decompress_4streams_flat(table, region, stream_bounds, out).is_some()
    {
        return Ok(());
    }
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    {
        if super::simd_tier::bmi2() {
            // SAFETY: simd_tier::bmi2() ran the runtime detection (or a
            // forced tier asserted it), so the BMI2 instantiation is
            // executable.
            return unsafe {
                decompress_4streams_interleaved_x2_bmi2(table, region, stream_bounds, out)
            };
        }
    }
    decompress_4streams_interleaved_x2_impl(table, region, stream_bounds, out)
}

#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "bmi2")]
unsafe fn decompress_4streams_interleaved_x2_bmi2(
    table: &HuffmanTable,
    region: &[u8],
    stream_bounds: &[(usize, usize); 4],
    out: &mut [u8],
) -> Result<(), DecompressLiteralsError> {
    decompress_4streams_interleaved_x2_impl(table, region, stream_bounds, out)
}

/// One stretch of the X2 interleaved fast loop as inline assembly, in the
/// shape of libzstd's amd64
/// `HUF_decompress4X2_usingDTable_internal_fast_asm_loop`. Each lookup loads
/// the entry's three fields as their own loads like the asm loop, so the
/// count byte feeds `shlx` straight off its load with no extract shift on
/// the load-to-shift chain, and the stretch carries no spill traffic: the
/// twelve window/cursor values stay in registers, with the `ip[]` pointers
/// in xmm slots that only their per-iteration reloads touch. The Rust loop
/// LLVM emits for the same body runs 243 instructions per iteration against
/// this block's 202, at equal per-lookup chain length, and the loop is
/// issue-bound, so the instruction count is the lever.
///
/// The template is the loop unrolled by hand, because `concat!` cannot
/// expand chunk macros. Per lookup: `a` holds the old window, then the
/// 11-bit index, then the length byte; `b` carries the u16 sequence to its
/// store; `c` carries the count byte into the window shift. Per reload: the
/// consumed-bit count comes from `bsf` on the marked window, then the
/// retreat, the 8-byte refill and the marker-preserving shift, with the
/// stream's ip moved in from its xmm slot first and stored back after.
/// The loop bottom is the reference's `olimit` compare, not a round
/// counter: op[3] advances by at least 5 per round (five lookups, entry
/// lengths >= 1), so `olimit` bounds the rounds and the stretch ends on
/// the same op[3] crossing the scalar stretch and the reference end on.
///
/// # Safety
///
/// `dt` must hold 2^11 u32 entries, and `ip`/`op`/`bits` must carry the
/// per-stream window state bounded by the caller's stream bounds and
/// segment ends. `olimit` must be `op[3] + 5 * iters` with `iters` the
/// value the caller derived from the `(ip[0] - base) / 7` and
/// `(oend[s] - op[s]) / 10` bounds: every load, store and pointer retreat
/// in the block stays inside that envelope, the same one the Rust stretch
/// below relies on. BMI2 must be available, because the window shifts are
/// `shlx`.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[target_feature(enable = "bmi2")]
#[allow(clippy::too_many_lines)]
unsafe fn x2_inner_asm(
    dt: *const u32,
    ip: &mut [*const u8; 4],
    op: &mut [*mut u8; 4],
    bits: &mut [u64; 4],
    olimit: *mut u8,
) {
    let (mut op0, mut op1, mut op2, mut op3) = (
        op[0] as usize,
        op[1] as usize,
        op[2] as usize,
        op[3] as usize,
    );
    let (mut bits0, mut bits1, mut bits2, mut bits3) = (bits[0], bits[1], bits[2], bits[3]);
    // The ip[] pointers ride xmm slots; inout operands need assignable
    // places. The inner loop touches an ip only in its reload, so the
    // per-reload movq pair is the whole xmm cost.
    let (mut ip0x, mut ip1x, mut ip2x, mut ip3x) =
        (ip[0] as u64, ip[1] as u64, ip[2] as u64, ip[3] as u64);
    // Scratch values exist to type the out slots: a wildcard `out(reg) _`
    // operand defaults to i8, which shrinks the template's width modifiers.
    let (mut a, mut b, mut c) = (0u64, 0u64, 0u64);

    // SAFETY: see the function-level SAFETY contract.
    unsafe {
        core::arch::asm!(
            concat!(
                "2:\n",
                "mov {a}, {bits0}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits0}, {bits0}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op0}], {b:x}
add {op0}, {a}
",
                "mov {a}, {bits1}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits1}, {bits1}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op1}], {b:x}
add {op1}, {a}
",
                "mov {a}, {bits2}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits2}, {bits2}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op2}], {b:x}
add {op2}, {a}
",
                "mov {a}, {bits3}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits3}, {bits3}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op3}], {b:x}
add {op3}, {a}
",
                "mov {a}, {bits0}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits0}, {bits0}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op0}], {b:x}
add {op0}, {a}
",
                "mov {a}, {bits1}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits1}, {bits1}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op1}], {b:x}
add {op1}, {a}
",
                "mov {a}, {bits2}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits2}, {bits2}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op2}], {b:x}
add {op2}, {a}
",
                "mov {a}, {bits3}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits3}, {bits3}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op3}], {b:x}
add {op3}, {a}
",
                "mov {a}, {bits0}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits0}, {bits0}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op0}], {b:x}
add {op0}, {a}
",
                "mov {a}, {bits1}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits1}, {bits1}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op1}], {b:x}
add {op1}, {a}
",
                "mov {a}, {bits2}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits2}, {bits2}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op2}], {b:x}
add {op2}, {a}
",
                "mov {a}, {bits3}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits3}, {bits3}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op3}], {b:x}
add {op3}, {a}
",
                "mov {a}, {bits0}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits0}, {bits0}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op0}], {b:x}
add {op0}, {a}
",
                "mov {a}, {bits1}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits1}, {bits1}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op1}], {b:x}
add {op1}, {a}
",
                "mov {a}, {bits2}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits2}, {bits2}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op2}], {b:x}
add {op2}, {a}
",
                "mov {a}, {bits3}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits3}, {bits3}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op3}], {b:x}
add {op3}, {a}
",
                "mov {a}, {bits0}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits0}, {bits0}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op0}], {b:x}
add {op0}, {a}
",
                "mov {a}, {bits1}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits1}, {bits1}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op1}], {b:x}
add {op1}, {a}
",
                "mov {a}, {bits2}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits2}, {bits2}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op2}], {b:x}
add {op2}, {a}
",
                "mov {a}, {bits3}
shr {a}, 53
movzx {b:e}, word ptr [{dt} + {a}*4]
movzx {c:e}, byte ptr [{dt} + {a}*4 + 2]
shlx {bits3}, {bits3}, {c}
movzx {a:e}, byte ptr [{dt} + {a}*4 + 3]
mov [{op3}], {b:x}
add {op3}, {a}
",
                "movq {a}, {ip0x}
bsf {bits0}, {bits0}
mov {c}, {bits0}
shr {bits0}, 3
and {c}, 7
sub {a}, {bits0}
mov {bits0}, qword ptr [{a}]
or {bits0}, 1
shlx {bits0}, {bits0}, {c}
movq {ip0x}, {a}
",
                "movq {a}, {ip1x}
bsf {bits1}, {bits1}
mov {c}, {bits1}
shr {bits1}, 3
and {c}, 7
sub {a}, {bits1}
mov {bits1}, qword ptr [{a}]
or {bits1}, 1
shlx {bits1}, {bits1}, {c}
movq {ip1x}, {a}
",
                "movq {a}, {ip2x}
bsf {bits2}, {bits2}
mov {c}, {bits2}
shr {bits2}, 3
and {c}, 7
sub {a}, {bits2}
mov {bits2}, qword ptr [{a}]
or {bits2}, 1
shlx {bits2}, {bits2}, {c}
movq {ip2x}, {a}
",
                "movq {a}, {ip3x}
bsf {bits3}, {bits3}
mov {c}, {bits3}
shr {bits3}, 3
and {c}, 7
sub {a}, {bits3}
mov {bits3}, qword ptr [{a}]
or {bits3}, 1
shlx {bits3}, {bits3}, {c}
movq {ip3x}, {a}
",
                "cmp {op3}, {olimit}\n",
                "jb 2b\n",
            ),
            dt = in(reg) dt as usize,
            olimit = in(reg) olimit as usize,
            ip0x = inout(xmm_reg) ip0x,
            ip1x = inout(xmm_reg) ip1x,
            ip2x = inout(xmm_reg) ip2x,
            ip3x = inout(xmm_reg) ip3x,
            op0 = inout(reg) op0,
            op1 = inout(reg) op1,
            op2 = inout(reg) op2,
            op3 = inout(reg) op3,
            bits0 = inout(reg) bits0,
            bits1 = inout(reg) bits1,
            bits2 = inout(reg) bits2,
            bits3 = inout(reg) bits3,
            a = out(reg) a,
            b = out(reg) b,
            c = out(reg) c,
            options(nostack),
        );
    }

    *ip = [
        ip0x as usize as *const u8,
        ip1x as usize as *const u8,
        ip2x as usize as *const u8,
        ip3x as usize as *const u8,
    ];
    *op = [
        op0 as *mut u8,
        op1 as *mut u8,
        op2 as *mut u8,
        op3 as *mut u8,
    ];
    *bits = [bits0, bits1, bits2, bits3];
    let _ = (a, b, c);
}

#[inline(always)]
#[allow(clippy::too_many_lines)]
fn decompress_4streams_interleaved_x2_impl(
    table: &HuffmanTable,
    region: &[u8],
    stream_bounds: &[(usize, usize); 4],
    out: &mut [u8],
) -> Result<(), DecompressLiteralsError> {
    let dt = table.x2_table();
    debug_assert_eq!(dt.len(), 1 << 11);

    // per-stream output segments: stream k ends at (k+1) * segment, stream 4 at total_out
    let total_out = out.len();
    let segment = total_out.div_ceil(4);
    let seg_end = [segment, 2 * segment, 3 * segment, total_out];

    // Stream state is kept as raw pointers instead of offsets: folding the
    // region/out bases into ip[]/op[] leaves 14 live values in the fast loop
    // (bits x4, ip x4, op x4, dt), which fits the GPR file and keeps the
    // reload section spill-free.

    // initialize the four bit windows (same layout as the X1 loop)
    let base = region.as_ptr();
    let mut ip = [base; 4];
    let mut bits = [0u64; 4];
    for s in 0..4 {
        let p = stream_bounds[s].1 - 8;
        let last_byte = region[p + 7];
        let skip = if last_byte != 0 {
            1 + last_byte.leading_zeros()
        } else {
            0
        };
        // SAFETY: `p` is a stream end minus 8; the caller keeps every stream
        // end inside `region`, so the offset stays in bounds.
        ip[s] = unsafe { base.add(p) };
        bits[s] = (u64::from_le_bytes(region[p..][..8].try_into().unwrap()) | 1) << skip;
    }

    let out_base = out.as_mut_ptr();
    // SAFETY: the caller's fast-path gate `total_out > 3 * segment` keeps
    // every stream offset below `out.len()`.
    let mut op = [
        out_base,
        unsafe { out_base.add(segment) },
        unsafe { out_base.add(2 * segment) },
        unsafe { out_base.add(3 * segment) },
    ];
    // SAFETY: the segment ends sit below `out.len()` (same gate), and
    // `seg_end[3]` is exactly one past the end.
    let oend = [
        unsafe { out_base.add(seg_end[0]) },
        unsafe { out_base.add(seg_end[1]) },
        unsafe { out_base.add(seg_end[2]) },
        unsafe { out_base.add(seg_end[3]) },
    ];

    macro_rules! decode_sym_x2 {
        ($s:literal) => {{
            // SAFETY: `bits >> 53` is below 2^11 == dt.len() by construction.
            // The write stays inside the stream's segment: see the function
            // level comment, and `op[s]` is advanced by the entry length so it
            // never passes `seg_end[s]`.
            let entry = unsafe { *dt.get_unchecked((bits[$s] >> 53) as usize) };
            // SAFETY: one inner iteration advances op[$s] by at most 10
            // bytes and the `iters` bound reserves 10 per iteration from
            // oend[$s], so the 2-byte write and the advance stay inside
            // the segment.
            unsafe {
                crate::bit_io::store_le16(op[$s], entry as u16);
                op[$s] = op[$s].add((entry >> 24) as usize);
            }
            bits[$s] <<= (entry >> 16) & 0x3f;
        }};
    }
    macro_rules! reload_x2 {
        ($s:literal) => {{
            let ctz = bits[$s].trailing_zeros() as usize;
            // SAFETY: same reload discipline as the X1 loop - each reload
            // consumes at most 7 bytes and the iteration count is bounded by
            // ip[0]'s distance to the region start, so the 8 byte read stays
            // inside `region` (streams sit back to back).
            unsafe {
                ip[$s] = ip[$s].sub(ctz >> 3);
                bits[$s] = (crate::bit_io::load_le64(ip[$s]) | 1) << (ctz & 7);
            }
        }};
    }

    loop {
        // Each iteration performs 5 lookups per stream: at most 55 input bits
        // (7 bytes) and at most 10 output bytes per stream. Bound iterations by
        // the input left in the first stream and by EVERY stream's remaining
        // output segment.
        let iters = ((ip[0] as usize - base as usize) / 7)
            .min((oend[0] as usize - op[0] as usize) / 10)
            .min((oend[1] as usize - op[1] as usize) / 10)
            .min((oend[2] as usize - op[2] as usize) / 10)
            .min((oend[3] as usize - op[3] as usize) / 10);
        if iters == 0 {
            break;
        }
        // A stream crossing below its predecessor ends the interleaved
        // loop (`goto _out` in the reference): the per-stream window
        // bound in `finish_streams_x2` is the corruption gate, not this.
        if ip[1] < ip[0] || ip[2] < ip[1] || ip[3] < ip[2] {
            break;
        }
        // each iteration advances op[3] by at least 5 bytes
        // SAFETY: `iters` is capped by every stream's `(oend[s] - op[s]) / 10`,
        // so the offset stays inside `out`.
        let olimit = unsafe { op[3].add(iters * 5) };

        // BMI2 tier: run the stretch as the inline-asm loop (the amd64 asm
        // loop's shape), which exits when op[3] crosses `olimit` — the
        // reference asm loop's bottom compare. The scalar stretch below
        // checks the same bound; both consume the same `iters` safety
        // envelope.
        #[cfg(all(target_arch = "x86_64", feature = "std"))]
        if super::simd_tier::bmi2() {
            // SAFETY: bmi2() ran the runtime detection (or a forced tier
            // asserted it), and `olimit` derives from the same `iters`
            // bounds the scalar stretch uses, so every access in the block
            // stays inside the envelope the SAFETY comments below document.
            unsafe { x2_inner_asm(dt.as_ptr(), &mut ip, &mut op, &mut bits, olimit) };
            continue;
        }

        loop {
            // Decode 5 lookups in each of the 4 streams, column-major so the
            // four dependency chains interleave.
            decode_sym_x2!(0);
            decode_sym_x2!(1);
            decode_sym_x2!(2);
            decode_sym_x2!(3);
            decode_sym_x2!(0);
            decode_sym_x2!(1);
            decode_sym_x2!(2);
            decode_sym_x2!(3);
            decode_sym_x2!(0);
            decode_sym_x2!(1);
            decode_sym_x2!(2);
            decode_sym_x2!(3);
            decode_sym_x2!(0);
            decode_sym_x2!(1);
            decode_sym_x2!(2);
            decode_sym_x2!(3);
            decode_sym_x2!(0);
            decode_sym_x2!(1);
            decode_sym_x2!(2);
            decode_sym_x2!(3);

            reload_x2!(0);
            reload_x2!(1);
            reload_x2!(2);
            reload_x2!(3);

            if op[3] >= olimit {
                break;
            }
        }
    }

    // hand the pointer state back to the scalar tail as region/out offsets
    let ip = ip.map(|p| p as usize - base as usize);
    let op = op.map(|p| p as usize - out_base as usize);
    finish_streams_x2(table, region, stream_bounds, &seg_end, &ip, &bits, &op, out)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::decode_literals;
    use crate::{
        blocks::literals_section::{LiteralsSection, LiteralsSectionType},
        decoding::{errors::DecompressLiteralsError, scratch::HuffmanScratch},
    };

    // Minimal huffman table description: direct weights [2, 1]. Sum 3 ->
    // max_num_bits 2, the implicit last weight closes the table. Symbol 0
    // owns a 1-bit code, so a stream of 1-bits decodes to symbol 0 at one
    // bit per symbol.
    const TABLE: [u8; 2] = [0x81, 0x21];

    /// A 1-byte stream that decodes `symbols` copies of symbol 0 and then
    /// exhausts exactly: `7 - symbols` padding zeros, the end marker, then
    /// `symbols` one-bits, read MSB-first.
    fn stream_byte(symbols: usize) -> u8 {
        assert!((1..=6).contains(&symbols));
        ((1usize << (symbols + 1)) - 1) as u8
    }

    /// A 4-stream literals section whose streams are 1 byte each (below the
    /// interleaved fast path's 8-byte minimum, so the slow path runs).
    fn four_stream_section(regenerated: u32, streams: [u8; 4]) -> (LiteralsSection, Vec<u8>) {
        let mut source = Vec::new();
        source.extend_from_slice(&TABLE);
        source.extend_from_slice(&[1, 0, 1, 0, 1, 0]); // jumptable: 3 streams of 1 byte
        source.extend_from_slice(&streams);
        let section = LiteralsSection {
            regenerated_size: regenerated,
            compressed_size: Some(source.len() as u32),
            num_streams: Some(4),
            ls_type: LiteralsSectionType::Compressed,
        };
        (section, source)
    }

    fn decode(
        scratch: &mut HuffmanScratch,
        section: &LiteralsSection,
        source: &[u8],
    ) -> Result<Vec<u8>, DecompressLiteralsError> {
        let mut target = Vec::new();
        decode_literals(section, scratch, source, &mut target)?;
        Ok(target)
    }

    /// Table description for `2^l` present symbols of uniform code length
    /// `l` plus two absent symbols at indices 1 and 2. Returns the table
    /// bytes and the present symbols in code order.
    fn uniform_table(l: u32) -> (Vec<u8>, Vec<u8>) {
        let present_count = 1usize << l;
        let absent = [1usize, 2usize];
        let num = present_count + absent.len();
        let mut present = Vec::new();
        let mut weights = Vec::new();
        for idx in 0..num - 1 {
            if absent.contains(&idx) {
                weights.push(0u8);
            } else {
                weights.push(1u8);
                present.push(idx as u8);
            }
        }
        if !absent.contains(&(num - 1)) {
            present.push((num - 1) as u8);
        }
        assert_eq!(present.len(), present_count);
        let mut table = Vec::new();
        table.push(127 + weights.len() as u8);
        for chunk in weights.chunks(2) {
            let hi = chunk[0] << 4;
            let lo = if chunk.len() == 2 {
                chunk[1]
            } else {
                0
            };
            table.push(hi | lo);
        }
        (table, present)
    }

    /// Pack one stream: symbols in output order occupy the top data bits
    /// down, with a single stop bit directly above them and zero padding to
    /// the byte boundary.
    fn pack_lane(codes: &[u8], l: u32) -> Vec<u8> {
        let bits = codes.len() * l as usize + 1;
        let mut bytes = alloc::vec![0u8; bits.div_ceil(8)];
        let mut pos = 0usize;
        for &c in codes.iter().rev() {
            for b in 0..l as usize {
                if (c >> b) & 1 == 1 {
                    let p = pos + b;
                    bytes[p / 8] |= 1 << (p % 8);
                }
            }
            pos += l as usize;
        }
        bytes[pos / 8] |= 1 << (pos % 8);
        bytes
    }

    /// Build a 4-stream uniform-code section whose lanes hold
    /// `lane_symbols[s]` symbols, returning the section body and the
    /// expected literal bytes.
    fn uniform_payload(l: u32, lane_symbols: [usize; 4]) -> (Vec<u8>, Vec<u8>) {
        let (table, present) = uniform_table(l);
        let present_count = present.len();
        let mut source = table;
        let mut lanes = Vec::new();
        let mut expected = Vec::new();
        for (s, &lane_len) in lane_symbols.iter().enumerate() {
            let mut codes = Vec::new();
            for i in 0..lane_len {
                let code = (i * (s + 1) + s) % present_count;
                codes.push(code as u8);
                expected.push(present[code]);
            }
            lanes.push(pack_lane(&codes, l));
        }
        for lane in &lanes[..3] {
            source.extend_from_slice(&(lane.len() as u16).to_le_bytes());
        }
        for lane in &lanes {
            source.extend_from_slice(lane);
        }
        (source, expected)
    }

    /// Build a 4-stream uniform-code section whose lanes hold `lane_symbols`
    /// symbols each, and decode it through `decode_literals`.
    fn decode_uniform(l: u32, lane_symbols: usize) {
        let (source, expected) = uniform_payload(l, [lane_symbols; 4]);
        let section = LiteralsSection {
            regenerated_size: expected.len() as u32,
            compressed_size: Some(source.len() as u32),
            num_streams: Some(4),
            ls_type: LiteralsSectionType::Compressed,
        };
        let mut scratch = HuffmanScratch::new();
        let out = decode(&mut scratch, &section, &source).unwrap();
        assert_eq!(scratch.table.flat_len(), l as u8, "l={l}");
        assert_eq!(out, expected, "l={l} lane_symbols={lane_symbols}");
    }

    /// Wrap a four-stream literals payload in a one-block frame with no
    /// sequences, so the zero-sequence direct path runs.
    fn frame_with_literals_payload(payload: &[u8], regenerated: usize) -> Vec<u8> {
        let compressed = payload.len();
        assert!(regenerated < 1 << 10 && compressed < 1 << 10);
        let mut body = Vec::new();
        body.push(0x06 | (((regenerated & 0x0f) as u8) << 4));
        body.push(((regenerated >> 4) & 0x3f) as u8 | (((compressed & 3) as u8) << 6));
        body.push((compressed >> 2) as u8);
        body.extend_from_slice(payload);
        body.push(0x00); // nbSeq = 0
        let mut frame = Vec::new();
        frame.extend_from_slice(&0xfd2f_b528u32.to_le_bytes());
        frame.extend_from_slice(&[0x00, 0x00]); // no FCS, 1 KiB window
        let hdr = (body.len() as u32) << 3 | (2 << 1) | 1; // last, Compressed
        frame.extend_from_slice(&hdr.to_le_bytes()[..3]);
        frame.extend_from_slice(&body);
        frame
    }

    #[test]
    fn flat_uniform_code_decodes_every_stream_length() {
        for l in 1..=5u32 {
            // Byte-aligned lane data bits: no head symbol.
            decode_uniform(l, 72);
            // Non-aligned lane data bits: head symbols plus a sub-64-bit tail.
            decode_uniform(l, 75);
        }
    }

    #[test]
    fn flat_uniform_code_decodes_lane_length_range() {
        for l in 1..=5u32 {
            for lane_symbols in [
                16usize, 17, 30, 31, 32, 33, 34, 46, 47, 48, 49, 50, 62, 63, 64, 65, 66, 67, 95,
                96, 97, 127, 128, 129, 160, 161, 191, 192, 193, 255, 256, 257,
            ] {
                decode_uniform(l, lane_symbols);
            }
        }
    }

    #[test]
    fn skewed_small_frame_decodes_uniform_literals() {
        // Skewed's alphabet is 16 uniform 4-bit codes. The four equal-width
        // segments span odd lengths (head symbol and sub-16-byte tail) and
        // both vector chunk boundaries.
        let (payload, expected) = uniform_payload(4, [113, 113, 113, 112]);
        let frame = frame_with_literals_payload(&payload, expected.len());
        let mut out = alloc::vec![0u8; expected.len()];
        let written = crate::decoding::FrameDecoder::new()
            .decode_all(&frame, &mut out)
            .unwrap();
        assert_eq!(written, expected.len());
        assert_eq!(out, expected);
    }

    #[test]
    fn skewed_small_frame_mixes_short_and_vector_lanes() {
        // Segment sizes are ceil(total / 4): the first three lanes clear the
        // vector threshold and the last stays below it.
        let (payload, expected) = uniform_payload(4, [32, 32, 32, 30]);
        let frame = frame_with_literals_payload(&payload, expected.len());
        let mut out = alloc::vec![0u8; expected.len()];
        let written = crate::decoding::FrameDecoder::new()
            .decode_all(&frame, &mut out)
            .unwrap();
        assert_eq!(written, expected.len());
        assert_eq!(out, expected);
    }

    #[test]
    fn small_skewed_uniform_frame_roundtrip() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut raw = Vec::with_capacity(4096);
        while raw.len() < 4096 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            raw.push((state & 0x0f) as u8);
            raw.push(((state >> 8) & 0x0f) as u8);
            raw.push(((state >> 16) & 0x0f) as u8);
            raw.push(((state >> 24) & 0x0f) as u8);
        }
        raw.truncate(4096);
        let frame = crate::bulk::compress(&raw, crate::Level::Balanced);
        let mut out = alloc::vec![0u8; raw.len()];
        let written = crate::decoding::FrameDecoder::new()
            .decode_all(&frame, &mut out)
            .unwrap();
        assert_eq!(written, raw.len());
        assert_eq!(out, raw);
        assert_eq!(crate::bulk::decompress(&frame, raw.len()).unwrap(), raw);
    }

    /// Two-symbol lookup table for a length-4 uniform code, mirroring
    /// `build_flat_tables`.
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    fn flat4_pairs(syms: &[u8]) -> Vec<u16> {
        let mut pairs = alloc::vec![0u16; 256];
        for (idx, dst) in pairs.iter_mut().enumerate() {
            *dst = u16::from_le_bytes([syms[idx >> 4], syms[idx & 15]]);
        }
        pairs
    }

    /// Deterministic length-4 lane bytes for `symbols` symbols with the stop
    /// bit set at `symbols * 4`.
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    fn flat4_lane_bytes(symbols: usize) -> Vec<u8> {
        let total_bits = symbols * 4;
        let mut bytes = Vec::with_capacity((total_bits >> 3) + 1);
        for i in 0..=(total_bits >> 3) {
            let low = (i.wrapping_mul(73).wrapping_add(41) & 0x0f) as u8;
            let high = ((i.wrapping_mul(37) & 0x0f) as u8) << 4;
            bytes.push(low | high);
        }
        bytes[total_bits >> 3] |= 1 << (total_bits & 7);
        bytes
    }

    /// Random length-4 lane bytes with the stop marker directly above the
    /// `symbols * 4` data bits, including an odd lane's head nibble.
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    fn flat4_random_lane(symbols: usize, next: &mut impl FnMut() -> u8) -> Vec<u8> {
        let total_bits = symbols * 4;
        let mut bytes = Vec::with_capacity((total_bits >> 3) + 1);
        for _ in 0..=(total_bits >> 3) {
            bytes.push(next());
        }
        let stop = total_bits >> 3;
        let shift = total_bits & 7;
        bytes[stop] &= ((1u16 << shift) - 1) as u8;
        bytes[stop] |= 1 << shift;
        bytes
    }

    /// Expected length-4 lane output: optional head symbol, then pairs in
    /// descending input byte order with the high nibble first.
    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    fn flat4_expected(lane: &[u8], symbols: usize, syms: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(symbols);
        if symbols & 1 != 0 {
            out.push(syms[(lane[(symbols - 1) / 2] & 0x0f) as usize]);
        }
        for i in (0..symbols / 2).rev() {
            let byte = lane[i];
            out.push(syms[(byte >> 4) as usize]);
            out.push(syms[(byte & 0x0f) as usize]);
        }
        out
    }

    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    #[test]
    fn flat_lane4_avx2_matches_scalar() {
        use super::{decode_flat_lane, decode_flat_lane4_avx2};
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        let syms: Vec<u8> = (0..16u8).map(|i| 0x80 | ((i * 7 + 3) & 0x0f)).collect();
        let pairs = flat4_pairs(&syms);
        let mut lengths: Vec<usize> = (1..=140).collect();
        lengths.extend([
            159, 160, 161, 191, 192, 193, 255, 256, 257, 511, 512, 513, 1023, 1024, 1025, 2047,
            2048, 2049,
        ]);
        let alignments = [0usize, 1, 3, 7, 8, 15, 16, 17, 31, 32];
        for &n in &lengths {
            let lane_bytes = ((n * 4) >> 3) + 1;
            let lane = flat4_lane_bytes(n);
            assert_eq!(lane.len(), lane_bytes);
            for &align in &alignments {
                let mut stream_buf = alloc::vec![0xa5u8; lane_bytes + align];
                stream_buf[align..].copy_from_slice(&lane);
                let stream = &stream_buf[align..align + lane_bytes];
                let mut scalar_buf = alloc::vec![0xccu8; n + align + 1];
                let mut simd_buf = alloc::vec![0xccu8; n + align + 1];
                let scalar = &mut scalar_buf[align..align + n];
                let simd = &mut simd_buf[align..align + n];
                decode_flat_lane::<4, 8>(stream, scalar, &syms, &pairs);
                // SAFETY: AVX2 was detected above, `syms` has 16 entries and
                // `stream` carries the length-4 lane geometry.
                unsafe { decode_flat_lane4_avx2(stream, simd, &syms) };
                assert_eq!(simd, scalar, "n={n} align={align}");
            }
        }
    }

    #[cfg(all(target_arch = "x86_64", feature = "std"))]
    #[test]
    fn flat_lane4_avx2_random_tables_match_scalar() {
        use super::{decode_flat_lane, decode_flat_lane4_avx2};
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        let lengths = [
            1usize, 2, 3, 4, 7, 8, 9, 15, 16, 17, 30, 31, 32, 33, 34, 46, 47, 48, 49, 50, 62, 63,
            64, 65, 66, 78, 80, 81, 94, 95, 96, 97, 98, 126, 127, 128, 129, 130, 142, 143, 144,
            145, 160, 161, 191, 192, 193, 255, 256, 257, 511, 512, 513, 1023, 1024, 1025, 2047,
            2048, 2049,
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        };
        let mut tables: Vec<Vec<u8>> = (0..16u8)
            .map(|shift| (0..16u8).map(|code| (code + shift) & 0x0f).collect())
            .collect();
        tables.push((0..16u8).rev().collect());
        tables.push((0..16u8).map(|i| 0x80 | ((i * 7 + 3) & 0x0f)).collect());
        tables.push(alloc::vec![0u8; 16]);
        tables.push((0..16u8).map(|i| i.wrapping_mul(17)).collect());
        for _ in 0..16 {
            let mut table: Vec<u8> = (0..16u8).collect();
            for i in (1..16).rev() {
                table.swap(i, (next() as usize) % (i + 1));
            }
            tables.push(table);
        }
        for (ti, syms) in tables.iter().enumerate() {
            let pairs = flat4_pairs(syms);
            for &n in &lengths {
                let lane_bytes = ((n * 4) >> 3) + 1;
                let lane = flat4_random_lane(n, &mut next);
                assert_eq!(lane.len(), lane_bytes);
                let expected = flat4_expected(&lane, n, syms);
                for align in 0..=32usize {
                    let mut stream_buf = alloc::vec![0xa5u8; lane_bytes + align];
                    stream_buf[align..].copy_from_slice(&lane);
                    let stream = &stream_buf[align..align + lane_bytes];
                    let out_align = (align * 7 + ti) % 33;
                    let mut scalar_buf = alloc::vec![0xccu8; n + out_align + 32];
                    let mut simd_buf = alloc::vec![0xccu8; n + out_align + 32];
                    let scalar = &mut scalar_buf[out_align..out_align + n];
                    let simd = &mut simd_buf[out_align..out_align + n];
                    decode_flat_lane::<4, 8>(stream, scalar, syms, &pairs);
                    // SAFETY: AVX2 was detected above, `syms` has 16 entries
                    // and `stream` carries the length-4 lane geometry.
                    unsafe { decode_flat_lane4_avx2(stream, simd, syms) };
                    assert_eq!(scalar, expected.as_slice(), "n={n} align={align} ti={ti}");
                    assert_eq!(simd, expected.as_slice(), "n={n} align={align} ti={ti}");
                    assert!(simd_buf[..out_align].iter().all(|&b| b == 0xcc));
                    assert!(simd_buf[out_align + n..].iter().all(|&b| b == 0xcc));
                }
            }
        }
    }

    #[test]
    fn slow_path_accepts_well_formed_streams() {
        let (section, source) = four_stream_section(8, [stream_byte(2); 4]);
        let mut scratch = HuffmanScratch::new();
        let out = decode(&mut scratch, &section, &source).unwrap();
        assert_eq!(out.len(), 8);
        assert!(out.iter().all(|&b| b == 0), "every symbol is 0");
    }

    #[test]
    fn slow_path_rejects_stream_decoding_past_its_quarter() {
        // Stream 1 encodes 3 symbols, stream 3 only 1: totals still add up to
        // the regenerated size, but the per-segment layout is broken (the old
        // total-only check accepted this).
        let (section, source) = four_stream_section(8, [
            stream_byte(3),
            stream_byte(2),
            stream_byte(1),
            stream_byte(2),
        ]);
        let mut scratch = HuffmanScratch::new();
        match decode(&mut scratch, &section, &source) {
            Err(DecompressLiteralsError::BitstreamReadMismatch { .. }) => {},
            other => panic!("expected BitstreamReadMismatch, got {other:?}"),
        }
    }

    #[test]
    fn slow_path_rejects_stream_decoding_short_of_its_quarter() {
        let (section, source) = four_stream_section(8, [
            stream_byte(1),
            stream_byte(2),
            stream_byte(3),
            stream_byte(2),
        ]);
        let mut scratch = HuffmanScratch::new();
        match decode(&mut scratch, &section, &source) {
            Err(DecompressLiteralsError::DecodedLiteralCountMismatch {
                decoded: 1,
                expected: 2,
            }) => {},
            other => panic!("expected DecodedLiteralCountMismatch(1, 2), got {other:?}"),
        }
    }

    #[test]
    fn four_streams_reject_regenerated_size_below_six() {
        // The quarter split is degenerate below 6 bytes (libzstd's
        // MIN_LITERALS_FOR_4_STREAMS); reject before touching the streams.
        let (section, source) = four_stream_section(4, [stream_byte(1); 4]);
        let mut scratch = HuffmanScratch::new();
        match decode(&mut scratch, &section, &source) {
            Err(DecompressLiteralsError::LiteralsTooSmallFor4Streams { got: 4 }) => {},
            other => panic!("expected LiteralsTooSmallFor4Streams, got {other:?}"),
        }
    }
}

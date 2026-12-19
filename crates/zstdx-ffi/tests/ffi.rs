//! Integration tests: exercise the exported C ABI from Rust, covering the
//! semantics real consumers rely on (buffer-advance contracts, flush
//! returns, error codes, frame metadata).
//!
//! The unsafe blocks are thin one-call wrappers around the exports; the src
//! side carries the contracts.
#![allow(clippy::undocumented_unsafe_blocks)]

use core::ffi::{c_char, c_int};

use zstd::compress_bound;

fn compress(dst: &mut [u8], src: &[u8], level: c_int) -> usize {
    unsafe {
        zstd::ZSTD_compress(
            dst.as_mut_ptr().cast(),
            dst.len(),
            src.as_ptr().cast(),
            src.len(),
            level,
        )
    }
}

fn decompress(dst: &mut [u8], src: &[u8]) -> usize {
    unsafe {
        zstd::ZSTD_decompress(
            dst.as_mut_ptr().cast(),
            dst.len(),
            src.as_ptr().cast(),
            src.len(),
        )
    }
}

fn is_error(code: usize) -> bool {
    zstd::ZSTD_isError(code) != 0
}

fn error_code(code: usize) -> u32 {
    zstd::ZSTD_getErrorCode(code)
}

fn error_name(code: usize) -> String {
    let name = zstd::ZSTD_getErrorName(code);
    unsafe { core::ffi::CStr::from_ptr(name.cast::<c_char>()) }
        .to_string_lossy()
        .into_owned()
}

fn shapes() -> Vec<Vec<u8>> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    vec![
        b"".to_vec(),
        b"a".to_vec(),
        b"abcabcabcabcabcabc".to_vec(),
        vec![b'x'; 300 * 1024],
        (0..130 * 1024).map(|_| (rand() & 0xff) as u8).collect(),
        (0..900 * 1024).map(|i| (i % 61) as u8).collect(),
    ]
}

/// setParameter returns the applied value on success (the reference
/// contract); 0 means "the value cannot be represented" (negative levels).
fn set_param(cctx: *mut zstd::ZSTD_CCtx, param: c_int, value: c_int) -> usize {
    let r = unsafe { zstd::ZSTD_CCtx_setParameter(cctx, param, value) };
    assert!(!is_error(r));
    r
}

fn cctx_with(level: c_int, checksum: c_int) -> *mut zstd::ZSTD_CCtx {
    let cctx = zstd::ZSTD_createCCtx();
    assert!(!cctx.is_null());
    if level != 0 {
        assert_eq!(level as usize, set_param(cctx, 100, level));
    }
    if checksum != 0 {
        assert_eq!(1, set_param(cctx, 201, checksum));
    }
    cctx
}

fn dctx_with(window_log_max: c_int) -> *mut zstd::ZSTD_DCtx {
    let dctx = zstd::ZSTD_createDCtx();
    assert!(!dctx.is_null());
    if window_log_max != 0 {
        assert_eq!(0, unsafe {
            zstd::ZSTD_DCtx_setParameter(dctx, 100, window_log_max)
        });
    }
    dctx
}

/// Stream `input` through `ZSTD_compressStream2` with the given buffer
/// sizes, ending with e_end, and return the whole frame.
fn stream_compress(input: &[u8], level: c_int, in_size: usize, out_size: usize) -> Vec<u8> {
    let cctx = cctx_with(level, 0);
    let mut in_buf = vec![0u8; in_size.max(1)];
    let mut out_buf = vec![0u8; out_size.max(1)];
    let mut produced = Vec::new();
    let mut in_pos = 0usize;
    loop {
        let take = (input.len() - in_pos).min(in_size);
        in_buf[..take].copy_from_slice(&input[in_pos..in_pos + take]);
        let mut zin = zstd::ZSTD_inBuffer {
            src: in_buf.as_ptr().cast(),
            size: take,
            pos: 0,
        };
        let end = if in_pos + take == input.len() {
            2
        } else {
            0
        };
        loop {
            let mut zout = zstd::ZSTD_outBuffer {
                dst: out_buf.as_mut_ptr().cast(),
                size: out_buf.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, end) };
            assert!(!is_error(r), "compressStream2 failed");
            produced.extend_from_slice(&out_buf[..zout.pos]);
            if zin.pos == zin.size && (end == 0 || r == 0) {
                break;
            }
            assert!(
                zout.pos > 0 || zin.pos < zin.size,
                "no forward progress (in {}/{}, out {})",
                zin.pos,
                zin.size,
                zout.pos
            );
        }
        in_pos += take;
        if in_pos == input.len() {
            break;
        }
    }
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    produced
}

/// `stream_compress` over a caller-owned context: several chunked
/// e_continue rounds then e_end, so session state (a pledge, a loaded
/// dictionary) applies to the frame.
fn stream_compress_ctx(cctx: *mut zstd::ZSTD_CCtx, input: &[u8], chunk: usize) -> Vec<u8> {
    let mut produced = Vec::new();
    let mut out_buf = vec![0u8; 128 * 1024];
    let mut in_pos = 0usize;
    if input.is_empty() {
        let mut zib = zstd::ZSTD_inBuffer {
            src: core::ptr::null(),
            size: 0,
            pos: 0,
        };
        loop {
            let mut zob = zstd::ZSTD_outBuffer {
                dst: out_buf.as_mut_ptr().cast(),
                size: out_buf.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zob, &raw mut zib, 2) };
            assert!(!is_error(r));
            produced.extend_from_slice(&out_buf[..zob.pos]);
            if r == 0 {
                break;
            }
        }
        return produced;
    }
    while in_pos < input.len() {
        let take = (input.len() - in_pos).min(chunk);
        let mut zib = zstd::ZSTD_inBuffer {
            src: input[in_pos..].as_ptr().cast(),
            size: take,
            pos: 0,
        };
        in_pos += take;
        let end = if in_pos == input.len() {
            2
        } else {
            0
        };
        loop {
            let mut zob = zstd::ZSTD_outBuffer {
                dst: out_buf.as_mut_ptr().cast(),
                size: out_buf.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zob, &raw mut zib, end) };
            assert!(!is_error(r));
            produced.extend_from_slice(&out_buf[..zob.pos]);
            if zib.pos == zib.size && (end == 0 || r == 0) {
                break;
            }
        }
    }
    produced
}

#[test]
fn version_surface() {
    assert_eq!(zstd::ZSTD_versionNumber(), 10_600);
    assert_eq!(error_name_or_empty(), "1.6.0");
    assert_eq!(zstd::ZSTD_versionMajor(), 1);
    assert_eq!(zstd::ZSTD_versionMinor(), 6);
    assert_eq!(zstd::ZSTD_versionRelease(), 0);
    assert_eq!(zstd::ZSTD_maxCLevel(), 22);
    assert_eq!(zstd::ZSTD_minCLevel(), -131_072);
    assert_eq!(zstd::ZSTD_defaultCLevel(), 3);
    assert_eq!(zstd::ZSTD_compressBound(0), 64);
    assert_eq!(zstd::ZSTD_compressBound(1), 64);
    assert_eq!(zstd::ZSTD_compressBound(131_072), 131_584);
}

fn error_name_or_empty() -> String {
    let v = zstd::ZSTD_versionString();
    unsafe { core::ffi::CStr::from_ptr(v.cast::<c_char>()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn one_shot_roundtrip_all_levels() {
    let mut compressed = Vec::new();
    let mut plain = Vec::new();
    for input in shapes() {
        for level in [0, -3, 1, 3, 9, 19, 22, 99] {
            compressed.clear();
            compressed.resize(compress_bound(input.len()).max(64), 0);
            let n = compress(&mut compressed, &input, level);
            assert!(!is_error(n), "compress failed at level {level}");
            // The frame header declares the content size, as libzstd does.
            let fcs = unsafe { zstd::ZSTD_getFrameContentSize(compressed.as_ptr().cast(), n) };
            assert_eq!(fcs, input.len() as u64, "level {level}");

            plain.clear();
            plain.resize(input.len() + 1, 0);
            let m = decompress(&mut plain, &compressed[..n]);
            assert_eq!(m, input.len(), "level {level}");
            assert_eq!(&plain[..m], &input[..]);
        }
    }
}

#[test]
fn one_shot_walks_its_own_frame() {
    let input = b"data data data data";
    let mut dst = vec![0u8; compress_bound(input.len())];
    let n = compress(&mut dst, input, 3);
    let walked = unsafe { zstd::ZSTD_findFrameCompressedSize(dst.as_ptr().cast(), n) };
    assert_eq!(walked, n);
}

#[test]
fn one_shot_error_paths() {
    let input = b"some payload that compresses";
    let mut dst = vec![0u8; compress_bound(input.len())];
    let n = compress(&mut dst, input, 3);
    let frame = dst[..n].to_vec();

    // Truncated input.
    let code = decompress(&mut dst, &frame[..n - 2]);
    assert!(is_error(code));
    assert_eq!(error_code(code), zstd::ErrorCode::SrcSizeWrong as u32);

    // Bad magic: prefix_unknown (the reference's srcSize_wrong remap needs
    // a completed frame in front of the garbage).
    let mut garbage = frame.clone();
    garbage[0] ^= 0xff;
    let code = decompress(&mut dst, &garbage);
    assert!(is_error(code));
    assert_eq!(error_code(code), zstd::ErrorCode::PrefixUnknown as u32);

    // Tiny destination.
    let mut tiny = [0u8; 3];
    let code = decompress(&mut tiny, &frame);
    assert!(is_error(code));
    assert_eq!(error_code(code), zstd::ErrorCode::DstSizeTooSmall as u32);

    // The exact-size boundary decodes fine.
    let mut exact = vec![0u8; input.len()];
    let m = decompress(&mut exact, &frame);
    assert_eq!(m, input.len());
    assert_eq!(&exact, input);

    // Empty input: libzstd's multi-frame loop treats it as no frames.
    assert_eq!(decompress(&mut dst, &[]), 0);
}

#[test]
fn error_names_round_trip() {
    // NULL destination with positive capacity.
    let code = unsafe { zstd::ZSTD_compress(core::ptr::null_mut(), 4, b"x".as_ptr().cast(), 1, 3) };
    assert!(is_error(code));
    assert_eq!(error_code(code), zstd::ErrorCode::DstBufferNull as u32);
    assert_eq!(error_name(code), "Operation on NULL destination buffer");
    // A plain value names as "no error", as libzstd does for 0.
    assert_eq!(error_name(0), "No error detected");
}

#[test]
fn metadata_entries() {
    let input: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let mut dst = vec![0u8; compress_bound(input.len())];
    let n = compress(&mut dst, &input, 9);

    assert_eq!(unsafe { zstd::ZSTD_isFrame(dst.as_ptr().cast(), n) }, 1);
    // libzstd needs the four magic bytes before it answers.
    assert_eq!(unsafe { zstd::ZSTD_isFrame(dst.as_ptr().cast(), 3) }, 0);
    assert_eq!(unsafe { zstd::ZSTD_isFrame(dst.as_ptr().cast(), 4) }, 1);
    assert_eq!(
        unsafe { zstd::ZSTD_isFrame(b"\x1f\x8b\x08\x00garbage".as_ptr().cast(), 9) },
        0
    );
    assert_eq!(unsafe { zstd::ZSTD_isFrame(dst.as_ptr().cast(), 0) }, 0);

    let fcs = unsafe { zstd::ZSTD_getFrameContentSize(dst.as_ptr().cast(), n) };
    assert_eq!(fcs, input.len() as u64);
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(dst.as_ptr().cast(), 3) },
        zstd::CONTENTSIZE_ERROR
    );

    let size = unsafe { zstd::ZSTD_findFrameCompressedSize(dst.as_ptr().cast(), n) };
    assert_eq!(size, n);
    let truncated = unsafe { zstd::ZSTD_findFrameCompressedSize(dst.as_ptr().cast(), n - 1) };
    assert!(is_error(truncated));

    // A frame whose opening call is a single-round e_end pledges the input
    // size (libzstd's auto-override); a chunked stream still carries none.
    let single_round = stream_compress(&input, 9, 128 * 1024, 128 * 1024);
    let fcs =
        unsafe { zstd::ZSTD_getFrameContentSize(single_round.as_ptr().cast(), single_round.len()) };
    assert_eq!(fcs, input.len() as u64);
    let chunked = stream_compress(&input, 9, 32 * 1024, 128 * 1024);
    let fcs = unsafe { zstd::ZSTD_getFrameContentSize(chunked.as_ptr().cast(), chunked.len()) };
    assert_eq!(fcs, zstd::CONTENTSIZE_UNKNOWN);
}

/// `ZSTD_getFrameHeader` writes `headerSize` at its size gate, before the
/// descriptor checks: the reserved-bit and window-ceiling error paths still
/// expose the measured header length (the rest of the struct stays zeroed).
#[test]
fn frame_header_error_paths_expose_header_size() {
    let reserved = [0x28u8, 0xb5, 0x2f, 0xfd, 0x08, 0x00];
    let window = [0x28u8, 0xb5, 0x2f, 0xfd, 0x00, 0xff];
    for (src, want_code, want_header) in [
        (reserved, zstd::ErrorCode::FrameParameterUnsupported, 6u32),
        (window, zstd::ErrorCode::FrameParameterWindowTooLarge, 6),
    ] {
        let mut zfh = dirty_frame_header();
        let r = unsafe { zstd::ZSTD_getFrameHeader(&raw mut zfh, src.as_ptr().cast(), src.len()) };
        assert_eq!(error_code(r), want_code as u32);
        assert_eq!(zfh.header_size, want_header, "error path keeps headerSize");
        // Only the size gate's field is written; the rest stays zeroed.
        assert_eq!(zfh.frame_type, 0);
        assert_eq!(zfh.window_size, 0);
    }
}

/// The header struct prefilled with sentinels, so a test proves which
/// fields the entry actually wrote.
fn dirty_frame_header() -> zstd::ZSTD_FrameHeader {
    zstd::ZSTD_FrameHeader {
        frame_content_size: u64::MAX,
        window_size: u64::MAX,
        block_size_max: 0xab,
        frame_type: -1,
        header_size: 0xab,
        dict_id: 0xab,
        checksum_flag: 0xab,
        reserved1: 0xab,
        reserved2: 0xab,
    }
}

/// `ZSTD_findFrameCompressedSize` on short inputs: the reference validates
/// the visible magic prefix through `getFrameHeader` and answers
/// prefix_unknown for mismatching bytes, srcSize_wrong for every valid
/// prefix (its wanted-size answer folded into the walk's error).
#[test]
fn find_frame_compressed_size_short_input_error_codes() {
    for n in 1..=3usize {
        let src = &[0xaau8, 0xbb, 0xcc][..n];
        let r = unsafe { zstd::ZSTD_findFrameCompressedSize(src.as_ptr().cast(), src.len()) };
        assert_eq!(error_code(r), 10, "n={n} garbage is prefix_unknown");
    }
    // Valid prefixes of either magic family want their header, which the
    // walk reports as srcSize_wrong - including a complete 4-byte skippable
    // magic, which wants 5 (not 8) below the prefix size.
    for (src, code) in [
        (&[0x28u8, 0xb5][..], 72u32),
        (&[0x28u8, 0xb5, 0x2f, 0xfd][..], 72),
        (&[0x50u8, 0x2a][..], 72),
        (&[0x50u8, 0x2a, 0x4d, 0x18][..], 72),
        (&[0x50u8, 0x2a, 0x4d, 0x18, 1, 2][..], 72),
    ] {
        let r = unsafe { zstd::ZSTD_findFrameCompressedSize(src.as_ptr().cast(), src.len()) };
        assert_eq!(error_code(r), code, "{} bytes", src.len());
    }
}

/// The frame walk takes block-header sizes at face value: the 128 KiB
/// ceiling is a decode-time check, so a malformed-but-walkable frame with
/// an oversized raw block still measures its serialized size.
#[test]
fn frame_walk_accepts_block_over_128k() {
    let mut big = vec![0x41u8; 6 + 3 + 200_000];
    big[..6].copy_from_slice(&[0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x00]);
    let hdr: u32 = 1 | (200_000u32 << 3);
    big[6..9].copy_from_slice(&hdr.to_le_bytes()[..3]);
    let r = unsafe { zstd::ZSTD_findFrameCompressedSize(big.as_ptr().cast(), big.len()) };
    assert_eq!(r, big.len());
    // The single-segment header declares FCS 0, so the series sums to 0.
    let fds = unsafe { zstd::ZSTD_findDecompressedSize(big.as_ptr().cast(), big.len()) };
    assert_eq!(fds, 0);
}

/// A skippable frame whose 32-bit size field wraps past itself: the walk
/// entries forward `readSkippableFrameSize`'s frameParameter_unsupported,
/// while `ZSTD_readSkippableFrame` - which never checks that helper's error
/// return and re-judges its wrapped value as a size_t - answers
/// srcSize_wrong.
#[test]
fn skippable_size_wrap_error_codes() {
    let src = [0x50u8, 0x2a, 0x4d, 0x18, 0xff, 0xff, 0xff, 0xff];
    let ffcs = unsafe { zstd::ZSTD_findFrameCompressedSize(src.as_ptr().cast(), src.len()) };
    assert_eq!(error_code(ffcs), 14);
    // The other walk entries fold the failure into their own error shape.
    assert_eq!(
        unsafe { zstd::ZSTD_findDecompressedSize(src.as_ptr().cast(), src.len()) },
        zstd::CONTENTSIZE_ERROR
    );
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(src.as_ptr().cast(), src.len()) },
        0
    );
    let mut payload = [0u8; 64];
    let mut variant = 0xdead_beefu32;
    let r = unsafe {
        zstd::ZSTD_readSkippableFrame(
            payload.as_mut_ptr().cast(),
            payload.len(),
            &raw mut variant,
            src.as_ptr().cast(),
            src.len(),
        )
    };
    assert_eq!(error_code(r), 72);
}

/// One-shot `ZSTD_decompress` on a skippable frame whose size field leaves
/// the input (or wraps past 32 bits): the reference loop forwards
/// `readSkippableFrameSize` - srcSize_wrong for the overrun,
/// frameParameter_unsupported for the wrap - also behind a decoded frame.
#[test]
fn decompress_skippable_size_out_of_range() {
    let overrun = [0x50u8, 0x2a, 0x4d, 0x18, 0xb0, 0xfd, 0x75, 0x56];
    let wrap = [0x50u8, 0x2a, 0x4d, 0x18, 0xff, 0xff, 0xff, 0xff];
    let mut out = vec![0u8; 65536];
    let r = unsafe {
        zstd::ZSTD_decompress(
            out.as_mut_ptr().cast(),
            out.len(),
            overrun.as_ptr().cast(),
            8,
        )
    };
    assert_eq!(error_code(r), 72);
    let r = unsafe {
        zstd::ZSTD_decompress(out.as_mut_ptr().cast(), out.len(), wrap.as_ptr().cast(), 8)
    };
    assert_eq!(error_code(r), 14);

    // Behind a decoded frame the same tails answer through the loop's
    // skippable skip.
    let input = b"payload payload payload";
    let frame = stream_compress(input, 3, 128 * 1024, 128 * 1024);
    for (tail, code) in [(overrun, 72u32), (wrap, 14)] {
        let mut series = frame.clone();
        series.extend_from_slice(&tail);
        let r = unsafe {
            zstd::ZSTD_decompress(
                out.as_mut_ptr().cast(),
                out.len(),
                series.as_ptr().cast(),
                series.len(),
            )
        };
        assert_eq!(error_code(r), code);
    }
}

/// `stream_compress` with `e_flush` after every input chunk instead of
/// `e_continue`.
fn stream_compress_flushy(input: &[u8], level: c_int, in_size: usize, out_size: usize) -> Vec<u8> {
    let cctx = cctx_with(level, 0);
    let mut out_buf = vec![0u8; out_size.max(1)];
    let mut produced = Vec::new();
    let mut in_pos = 0usize;
    while in_pos < input.len() {
        let take = (input.len() - in_pos).min(in_size);
        let mut zin = zstd::ZSTD_inBuffer {
            src: input[in_pos..].as_ptr().cast(),
            size: take,
            pos: 0,
        };
        in_pos += take;
        let end = if in_pos == input.len() {
            2
        } else {
            1
        };
        loop {
            let mut zout = zstd::ZSTD_outBuffer {
                dst: out_buf.as_mut_ptr().cast(),
                size: out_buf.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, end) };
            assert!(!is_error(r));
            produced.extend_from_slice(&out_buf[..zout.pos]);
            if zin.pos == zin.size && r == 0 {
                break;
            }
        }
    }
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    produced
}

/// `stream_compress` with a `ZSTD_c_srcSizeHint` set and no pledge, the
/// field caller's parameter shape.
fn stream_compress_hinted(input: &[u8], level: c_int, in_size: usize, out_size: usize) -> Vec<u8> {
    stream_compress_hinted_workers(input, level, 0, in_size, out_size)
}

fn stream_compress_hinted_workers(
    input: &[u8],
    level: c_int,
    workers: c_int,
    in_size: usize,
    out_size: usize,
) -> Vec<u8> {
    let cctx = cctx_with(level, 0);
    if workers > 0 {
        assert_eq!(workers as usize, set_param(cctx, 400, workers));
    }
    set_param(cctx, 1004, input.len() as c_int);
    let mut in_buf = vec![0u8; in_size.max(1)];
    let mut out_buf = vec![0u8; out_size.max(1)];
    let mut produced = Vec::new();
    let mut in_pos = 0usize;
    loop {
        let take = (input.len() - in_pos).min(in_size);
        in_buf[..take].copy_from_slice(&input[in_pos..in_pos + take]);
        let mut zin = zstd::ZSTD_inBuffer {
            src: in_buf.as_ptr().cast(),
            size: take,
            pos: 0,
        };
        let end = if in_pos + take == input.len() {
            2
        } else {
            0
        };
        loop {
            let mut zout = zstd::ZSTD_outBuffer {
                dst: out_buf.as_mut_ptr().cast(),
                size: out_buf.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, end) };
            assert!(!is_error(r), "compressStream2 failed");
            produced.extend_from_slice(&out_buf[..zout.pos]);
            if zin.pos == zin.size && (end == 0 || r == 0) {
                break;
            }
            assert!(
                zout.pos > 0 || zin.pos < zin.size,
                "no forward progress (in {}/{}, out {})",
                zin.pos,
                zin.size,
                zout.pos
            );
        }
        in_pos += take;
        if in_pos == input.len() {
            break;
        }
    }
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    produced
}

/// A hinted stream picks the stock capture, so its blocks leave the core
/// mid-stream instead of at `e_end`. A slice below one block's burst leaves
/// output pending in the core across calls: the frame must still be the
/// covering slice's one, and every fed byte must land in it. The
/// sink-staging form closed the frame at the first `e_end` call whose slice
/// filled, dropping the input chunk it had not fed yet (a 128 KiB tail on
/// this shape) and then opening a second frame over the rest.
#[test]
fn hinted_stream_small_slices_keep_the_frame() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let input: Vec<u8> = (0..3 * 1024 * 1024u32)
        .map(|i| {
            if i % 5 == 0 {
                (rand() & 0xff) as u8
            } else {
                (i % 97) as u8
            }
        })
        .collect();
    for level in [1, 3] {
        let reference =
            stream_compress_hinted(&input, level, 128 * 1024, input.len() + 1024 * 1024);
        let mut plain = vec![0u8; input.len()];
        assert_eq!(
            decompress(&mut plain, &reference),
            input.len(),
            "level {level} covering: the frame lost input"
        );
        assert_eq!(plain, input, "level {level} covering roundtrip");
        for out_size in [977, 65_536, 131_072] {
            let frame = stream_compress_hinted(&input, level, 128 * 1024, out_size);
            assert_eq!(
                frame, reference,
                "level {level} out {out_size}: the delivery geometry moved the frame bytes"
            );
        }
    }
}

/// The multithreaded hinted feed's stepped close: a slice smaller than the
/// tail leaves output pending across e_end calls. The frame must stay the
/// covering slice's frame and roundtrip.
#[test]
fn mt_hinted_stream_small_slices_keep_the_frame() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let input: Vec<u8> = (0..3 * 1024 * 1024u32)
        .map(|i| {
            if i % 5 == 0 {
                (rand() & 0xff) as u8
            } else {
                (i % 97) as u8
            }
        })
        .collect();
    let reference =
        stream_compress_hinted_workers(&input, 1, 4, 128 * 1024, compress_bound(input.len()));
    for out_size in [977, 65_536, 131_072] {
        let frame = stream_compress_hinted_workers(&input, 1, 4, 128 * 1024, out_size);
        assert_eq!(
            frame, reference,
            "out {out_size}: the delivery geometry moved the MT frame bytes"
        );
    }
    let mut plain = vec![0u8; input.len()];
    assert_eq!(decompress(&mut plain, &reference), input.len());
    assert_eq!(plain, input);
}

#[test]
fn delivery_slicing_never_moves_bytes() {
    // Mixed compressibility alternates block outputs across any out size,
    // so the sink staging and the direct delivery interleave. The frame
    // must stay the one an eager caller (a single covering slice)
    // receives: the caller's buffer geometry is delivery-only, never
    // frame-shaping. The sweep crosses the raw-block output size
    // (128 KiB + header) where the interleaving flips. Flushed streams
    // are exempt by design: a flush emits whatever input arrived before
    // it, and the out size paces that arrival.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut input = Vec::new();
    for round in 0..6 {
        match round % 3 {
            // Raw-scale blocks, dense blocks and a semi-random middle so
            // block outputs land across the whole sweep band.
            0 => input.extend((0..128 * 1024u32).map(|_| (rand() & 0xff) as u8)),
            1 => input.extend((0..128 * 1024u32).map(|i| (i % 251) as u8)),
            _ => input.extend((0..128 * 1024u32).map(|i| {
                if i % 4 == 0 {
                    (rand() & 0xff) as u8
                } else {
                    (i % 251) as u8
                }
            })),
        }
    }
    let covering = input.len() + 1024 * 1024;
    for level in [1, 3] {
        let reference = stream_compress(&input, level, 128 * 1024, covering);
        let mut sizes = vec![1, 13, 7 * 1024, 140_000, 262_150, covering];
        // A dense band across the raw-block output size, where the sink
        // tail and a mid-scale block output interleave.
        sizes.extend((65_000..=135_000).step_by(5_000));
        for out_size in sizes {
            let frame = stream_compress(&input, level, 128 * 1024, out_size);
            assert_eq!(
                frame, reference,
                "level {level} out {out_size}: the delivery geometry moved the frame bytes"
            );
        }
        for out_size in [977, 131_075] {
            let frame = stream_compress_flushy(&input, level, 7 * 1024, out_size);
            let mut plain = vec![0u8; input.len()];
            assert_eq!(decompress(&mut plain, &frame), input.len());
            assert_eq!(plain, input, "level {level} flushy out {out_size}");
        }
    }
}

#[test]
fn streaming_roundtrip_tiny_buffers() {
    let big: Vec<u8> = (0..700 * 1024u32).map(|i| (i % 61) as u8).collect();
    // Big buffers first, then tiny ones on a smaller input (the one-byte
    // output steps exercise the pending-flush loop of every directive).
    let small: Vec<u8> = (0..16 * 1024u32).map(|i| (i % 97) as u8).collect();
    for (input, in_size, out_size) in [
        (&big, 128 * 1024, 128 * 1024),
        (&big, 7, 13),
        (&small, 5, 3),
    ] {
        let frame = stream_compress(input, 3, in_size, out_size);
        let mut plain = vec![0u8; input.len()];
        let m = decompress(&mut plain, &frame);
        assert_eq!(m, input.len(), "stream roundtrip {in_size}/{out_size}");
        assert_eq!(&plain, input);
    }
}

#[test]
fn flush_returns_zero_only_when_drained() {
    let input: Vec<u8> = (0..100 * 1024u32).map(|i| (i % 97) as u8).collect();
    let cctx = cctx_with(3, 0);
    let mut in_buf = input.clone();
    let mut out_buf = vec![0u8; 1024];
    let mut zin = zstd::ZSTD_inBuffer {
        src: in_buf.as_mut_ptr().cast(),
        size: in_buf.len(),
        pos: 0,
    };
    // Feed everything through e_continue.
    loop {
        let mut zout = zstd::ZSTD_outBuffer {
            dst: out_buf.as_mut_ptr().cast(),
            size: out_buf.len(),
            pos: 0,
        };
        let r = unsafe { zstd::ZSTD_compressStream(cctx, &raw mut zout, &raw mut zin) };
        assert!(!is_error(r));
        if zin.pos == zin.size {
            break;
        }
        assert!(zout.pos > 0, "e_continue made no progress");
    }
    // e_flush must reach exactly 0 through the small output buffer.
    let mut pending = usize::MAX;
    let mut flushes = 0;
    while pending != 0 {
        let mut zout = zstd::ZSTD_outBuffer {
            dst: out_buf.as_mut_ptr().cast(),
            size: out_buf.len(),
            pos: 0,
        };
        pending = unsafe { zstd::ZSTD_flushStream(cctx, &raw mut zout) };
        assert!(!is_error(pending));
        flushes += 1;
        assert!(flushes < 10_000, "flush never drained");
    }
    // endStream drains to exactly 0 and closes the frame.
    let mut pending = usize::MAX;
    while pending != 0 {
        let mut zout = zstd::ZSTD_outBuffer {
            dst: out_buf.as_mut_ptr().cast(),
            size: out_buf.len(),
            pos: 0,
        };
        pending = unsafe { zstd::ZSTD_endStream(cctx, &raw mut zout) };
        assert!(!is_error(pending));
    }
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
}

#[test]
fn stream_decode_multiframe_and_boundaries() {
    let a: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let b = b"second frame payload".to_vec();
    let mut frame = stream_compress(&a, 3, 128 * 1024, 128 * 1024);
    frame.extend(stream_compress(&b, 1, 128 * 1024, 128 * 1024));
    // A skippable frame behind the two data frames.
    frame.extend([0x50, 0x2a, 0x4d, 0x18, 3, 0, 0, 0, 9, 9, 9]);

    let dctx = dctx_with(0);
    let hint = unsafe { zstd::ZSTD_initDStream(dctx) };
    // The reference returns ZSTD_startingInputLength (the header prefix
    // size), not ZSTD_DStreamInSize.
    assert_eq!(hint, 5);
    let mut out = vec![0u8; 4096];
    let mut in_chunk = vec![0u8; 1000];
    let mut decoded = Vec::new();
    let mut in_pos = 0usize;
    let mut finished = false;
    while !finished {
        let take = (frame.len() - in_pos).min(in_chunk.len());
        in_chunk[..take].copy_from_slice(&frame[in_pos..in_pos + take]);
        in_pos += take;
        let mut zin = zstd::ZSTD_inBuffer {
            src: in_chunk.as_ptr().cast(),
            size: take,
            pos: 0,
        };
        // Drive until the stream completes (r == 0); a full output buffer
        // just means another drain call, and only a part-filled buffer
        // with r > 0 pauses for more input.
        loop {
            let mut zout = zstd::ZSTD_outBuffer {
                dst: out.as_mut_ptr().cast(),
                size: out.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
            assert!(!is_error(r), "decode stream failed: {}", error_name(r));
            decoded.extend_from_slice(&out[..zout.pos]);
            if r == 0 {
                if zin.pos == zin.size {
                    finished = true;
                    break;
                }
                // A frame completed with input remaining: the reference
                // ends the call at every frame boundary, so the next call
                // opens the next frame.
                continue;
            }
            if zout.pos < zout.size {
                assert!(
                    zin.pos < zin.size,
                    "decoder stalled needing input after the final chunk (r={r})"
                );
                break;
            }
        }
        assert!(
            finished || in_pos < frame.len(),
            "input exhausted without a 0 return"
        );
    }
    assert_eq!(&decoded[..a.len()], &a[..]);
    assert_eq!(&decoded[a.len()..], &b);
    unsafe { zstd::ZSTD_freeDStream(dctx) };
}

#[test]
fn stream_decode_error_and_wait_paths() {
    let input = b"payload payload payload";
    let frame = stream_compress(input, 1, 128 * 1024, 128 * 1024);
    let mut out = [0u8; 128];

    // A truncated stream is not an error: the decoder waits for more input
    // and reports a positive hint (libzstd cannot tell the difference).
    let dctx = dctx_with(0);
    unsafe { zstd::ZSTD_initDStream(dctx) };
    let mut truncated = frame[..frame.len() - 1].to_vec();
    let mut zin = zstd::ZSTD_inBuffer {
        src: truncated.as_mut_ptr().cast(),
        size: truncated.len(),
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: out.as_mut_ptr().cast(),
        size: out.len(),
        pos: 0,
    };
    let r = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
    assert!(!is_error(r));
    assert!(r > 0);
    // The single truncated block decodes nothing; the hint asks for input.
    assert_eq!(zout.pos, 0);
    unsafe { zstd::ZSTD_freeDStream(dctx) };

    // Bad magic is prefix_unknown on the stream path.
    let dctx = dctx_with(0);
    unsafe { zstd::ZSTD_initDStream(dctx) };
    let mut garbage = frame.clone();
    garbage[0] = 0x99;
    let mut zin = zstd::ZSTD_inBuffer {
        src: garbage.as_mut_ptr().cast(),
        size: garbage.len(),
        pos: 0,
    };
    let r = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
    assert!(is_error(r));
    assert_eq!(error_code(r), zstd::ErrorCode::PrefixUnknown as u32);
    // The failed context keeps reporting an error until reset.
    let r2 = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
    assert!(is_error(r2));
    unsafe { zstd::ZSTD_freeDStream(dctx) };
}

/// Whole-frame streaming decode of `frame`: one `ZSTD_decompressStream`
/// call per iteration offering the next `in_chunk` input bytes (0: the
/// whole frame) into an `out_chunk`-sized output buffer (0: one
/// frame-sized buffer). A frame end (ret 0) with input remaining opens
/// the next frame, exactly as a whole-stream consumer drives it.
fn stream_decode_split(
    frame: &[u8],
    expect_len: usize,
    in_chunk: usize,
    out_chunk: usize,
) -> Vec<u8> {
    let dctx = dctx_with(0);
    unsafe { zstd::ZSTD_initDStream(dctx) };
    let out_len = if out_chunk == 0 {
        expect_len.max(1)
    } else {
        out_chunk
    };
    let mut out = vec![0u8; out_len];
    let mut decoded = Vec::new();
    let mut in_pos = 0usize;
    let mut hint = 1usize;
    while in_pos < frame.len() || hint != 0 {
        let take = if in_chunk == 0 {
            frame.len() - in_pos
        } else {
            in_chunk.min(frame.len() - in_pos)
        };
        let mut zin = zstd::ZSTD_inBuffer {
            src: frame[in_pos..in_pos + take].as_ptr().cast(),
            size: take,
            pos: 0,
        };
        let mut zout = zstd::ZSTD_outBuffer {
            dst: out.as_mut_ptr().cast(),
            size: out.len(),
            pos: 0,
        };
        let r = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
        assert!(
            !is_error(r),
            "decode failed (in_chunk {in_chunk}, out_chunk {out_chunk}): {}",
            error_name(r)
        );
        decoded.extend_from_slice(&out[..zout.pos]);
        in_pos += zin.pos;
        hint = r;
        assert!(
            decoded.len() <= expect_len,
            "decoder produced {} > {} bytes",
            decoded.len(),
            expect_len
        );
    }
    unsafe { zstd::ZSTD_freeDStream(dctx) };
    decoded
}

/// Drive a whole-frame decode that must end in an error and return its
/// code (same call shape as `stream_decode_split`).
fn stream_decode_split_error(frame: &[u8], in_chunk: usize) -> u32 {
    let dctx = dctx_with(0);
    unsafe { zstd::ZSTD_initDStream(dctx) };
    let mut out = vec![0u8; 1024 * 1024];
    let mut in_pos = 0usize;
    loop {
        let take = if in_chunk == 0 {
            frame.len() - in_pos
        } else {
            in_chunk.min(frame.len() - in_pos)
        };
        let mut zin = zstd::ZSTD_inBuffer {
            src: frame[in_pos..in_pos + take].as_ptr().cast(),
            size: take,
            pos: 0,
        };
        let mut zout = zstd::ZSTD_outBuffer {
            dst: out.as_mut_ptr().cast(),
            size: out.len(),
            pos: 0,
        };
        let r = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
        if is_error(r) {
            unsafe { zstd::ZSTD_freeDStream(dctx) };
            return error_code(r);
        }
        in_pos += zin.pos;
        assert!(
            in_pos < frame.len() || r == 0,
            "decode completed without the expected error"
        );
    }
}

/// A checksummed streaming encode of `input` (no pledged size, so the
/// frame header carries no content size and the staged decode machine
/// runs instead of the single-pass shortcut).
fn checksummed_frame(input: &[u8], level: c_int) -> Vec<u8> {
    let cctx = cctx_with(level, 1);
    let frame = stream_compress_ctx(cctx, input, 8 * 1024);
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    // The trailer is really there: the same encode without the flag is
    // exactly 4 bytes shorter.
    let plain_cctx = cctx_with(level, 0);
    let plain = stream_compress_ctx(plain_cctx, input, 8 * 1024);
    unsafe { zstd::ZSTD_freeCCtx(plain_cctx) };
    assert_eq!(
        frame.len(),
        plain.len() + 4,
        "checksum flag changed the body"
    );
    frame
}

/// todo 40 regression: streaming decode of frames encoded with
/// `ZSTD_c_checksumFlag=1`. Every last-block shape must feed the engine
/// so the checksum trailer is served as its own piece — in particular
/// the empty last block an exact block multiple ends with (128 KiB of
/// zeros at level 19: one RLE block plus a 3-byte empty last block),
/// which the machine used to skip, leaving the frame open and the
/// trailer bytes parsed as the next block header.
#[test]
fn stream_decode_checksummed_frames() {
    let text: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let cases: Vec<(&str, Vec<u8>, c_int)> = vec![
        ("empty", Vec::new(), 3),
        (
            "zeros exact block (empty last block)",
            vec![0u8; 128 * 1024],
            19,
        ),
        ("zeros one past the block", vec![0u8; 128 * 1024 + 1], 19),
        ("zeros single rle block", vec![0u8; 65_536], 19),
        ("text compressed last block", text, 9),
    ];
    for (name, input, level) in &cases {
        let frame = checksummed_frame(input, *level);
        for (in_chunk, out_chunk) in [
            (0usize, 0usize),
            (1, 0),
            (0, 1),
            (1, 1),
            (3, 0),
            // input ending mid-checksum-trailer: the call boundary sits
            // two bytes into the last piece
            (frame.len().saturating_sub(2).max(1), 0),
        ] {
            let decoded = stream_decode_split(&frame, input.len(), in_chunk, out_chunk);
            assert_eq!(&decoded, input, "case {name} in {in_chunk}/{out_chunk}");
        }
    }
}

/// A multi-frame stream with mixed checksum flags decodes frame by frame.
#[test]
fn stream_decode_multiframe_mixed_checksum() {
    let a: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
    let b: Vec<u8> = vec![0u8; 128 * 1024]; // empty last block, checksummed
    let mut both = a.clone();
    both.extend_from_slice(&b);
    let ck_a = checksummed_frame(&a, 5);
    let ck_b = checksummed_frame(&b, 19);
    let plain_cctx = cctx_with(5, 0);
    let nock_a = stream_compress_ctx(plain_cctx, &a, 8 * 1024);
    unsafe { zstd::ZSTD_freeCCtx(plain_cctx) };
    for stream in [
        [ck_a.clone(), ck_b.clone()].concat(),
        [nock_a.clone(), ck_b].concat(),
    ] {
        for (in_chunk, out_chunk) in [(0usize, 0usize), (1, 0), (0, 1)] {
            let decoded = stream_decode_split(&stream, both.len(), in_chunk, out_chunk);
            assert_eq!(&decoded, &both, "in {in_chunk}/{out_chunk}");
        }
    }
}

/// The trailer is verified on the streaming path: a flipped checksum
/// byte fails with checksum_wrong on every last-block shape, including
/// the empty last block (whose corrupt trailer used to be parsed as a
/// block and fail as generic corruption instead).
#[test]
fn stream_decode_checksum_trailer_mismatch() {
    let text: Vec<u8> = (0..30_000u32).map(|i| (i % 251) as u8).collect();
    let empty_last: Vec<u8> = vec![0u8; 128 * 1024];
    for frame in [
        checksummed_frame(&text, 9),
        checksummed_frame(&empty_last, 19),
    ] {
        let mut corrupt = frame.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0xff;
        for in_chunk in [0usize, 1] {
            let code = stream_decode_split_error(&corrupt, in_chunk);
            assert_eq!(
                code,
                zstd::ErrorCode::ChecksumWrong as u32,
                "in_chunk {in_chunk}"
            );
        }
    }
}

#[test]
fn context_one_shot_and_parameter_bounds() {
    let input: Vec<u8> = (0..200 * 1024u32).map(|i| (i % 251) as u8).collect();
    let cctx = cctx_with(0, 1);
    let mut dst = vec![0u8; compress_bound(input.len())];
    // Level via ZSTD_compressCCtx's own argument.
    let n = unsafe {
        zstd::ZSTD_compressCCtx(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            input.as_ptr().cast(),
            input.len(),
            9,
        )
    };
    assert!(!is_error(n));
    // zstd.h: sticky parameters do not apply to the one-shot variants, so
    // the checksum flag set above must not change compressCCtx's output
    // (the reference library produces identical bytes).
    let cctx2 = cctx_with(0, 0);
    let mut dst2 = vec![0u8; compress_bound(input.len())];
    let m = unsafe {
        zstd::ZSTD_compressCCtx(
            cctx2,
            dst2.as_mut_ptr().cast(),
            dst2.len(),
            input.as_ptr().cast(),
            input.len(),
            9,
        )
    };
    assert!(!is_error(m));
    assert_eq!(n, m, "compressCCtx ignores the sticky checksum flag");

    // setParameter: levels clamp into the reference range, unknown
    // parameters stay unsupported, and flags clamp to 0/1.
    assert_eq!(22, set_param(cctx, 100, 1_000_000));
    assert_eq!(22, set_param(cctx, 100, 22));
    assert_eq!(3, set_param(cctx, 100, 0));
    assert_eq!(0, set_param(cctx, 100, -131_072));
    assert_eq!(1, set_param(cctx, 201, 2));
    // dictIDFlag: applied-value contract like the other flags.
    assert_eq!(0, set_param(cctx, 202, 0));
    assert_eq!(1, set_param(cctx, 202, 1));
    // enableLongDistanceMatching: the ParamSwitch tri-state (0 auto,
    // 1 enable, 2 disable), returned as the applied enum value.
    assert_eq!(1, set_param(cctx, 160, 1));
    assert_eq!(0, set_param(cctx, 160, 0));
    assert_eq!(2, set_param(cctx, 160, 2));
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 160, 3) }),
        zstd::ErrorCode::ParameterOutOfBound as u32
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 160, -1) }),
        zstd::ErrorCode::ParameterOutOfBound as u32
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 101, 99) }),
        zstd::ErrorCode::ParameterOutOfBound as u32
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 999, 1) }),
        zstd::ErrorCode::ParameterUnsupported as u32
    );
    // Parameters lock once a frame is open.
    let mut streaming = vec![0u8; 128];
    let mut zin = zstd::ZSTD_inBuffer {
        src: input.as_ptr().cast(),
        size: 16,
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: streaming.as_mut_ptr().cast(),
        size: streaming.len(),
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, 0) };
    // The compression level is the reference-authorized mid-frame update
    // (stored here, applied to the next frame); the frame-shape parameters
    // and unknown ids stay init-stage only.
    assert_eq!(
        unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 100, 5) },
        5,
        "level update authorized mid-frame"
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 101, 20) }),
        zstd::ErrorCode::StageWrong as u32
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 999, 1) }),
        zstd::ErrorCode::StageWrong as u32
    );
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    unsafe { zstd::ZSTD_freeCCtx(cctx2) };
}

#[test]
fn dictionary_roundtrip() {
    let samples: Vec<Vec<u8>> = (0..24u32)
        .map(|i| {
            format!("record-{i:03}: the same shared preamble with a varying tail {i}\n")
                .into_bytes()
        })
        .collect();
    let raw = samples.concat();
    let dict = &raw[..raw.len().min(8 * 1024)];
    let payload = b"record-042: the same shared preamble with a varying tail 42\n".repeat(64);

    let cctx = zstd::ZSTD_createCCtx();
    let mut dst = vec![0u8; compress_bound(payload.len())];
    let n = unsafe {
        zstd::ZSTD_compress_usingDict(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payload.as_ptr().cast(),
            payload.len(),
            dict.as_ptr().cast(),
            dict.len(),
            6,
        )
    };
    assert!(!is_error(n), "{}", error_name(n));
    let dctx = zstd::ZSTD_createDCtx();
    let mut plain = vec![0u8; payload.len() + 1];
    let m = unsafe {
        zstd::ZSTD_decompress_usingDict(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            dst.as_ptr().cast(),
            n,
            dict.as_ptr().cast(),
            dict.len(),
        )
    };
    assert_eq!(m, payload.len());
    assert_eq!(&plain[..m], &payload[..]);
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

#[test]
fn window_log_and_nb_workers_parameters() {
    let input: Vec<u8> = (0..300 * 1024u32).map(|i| (i % 61) as u8).collect();
    let mut dst = vec![0u8; compress_bound(input.len())];
    let mut plain = vec![0u8; input.len()];

    let cctx = cctx_with(0, 0);
    assert_eq!(14, set_param(cctx, 101, 14));
    let n = unsafe {
        zstd::ZSTD_compressCCtx(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            input.as_ptr().cast(),
            input.len(),
            19,
        )
    };
    assert!(!is_error(n));
    assert_eq!(decompress(&mut plain, &dst[..n]), input.len());
    assert_eq!(&plain, &input);
    unsafe { zstd::ZSTD_freeCCtx(cctx) };

    // nbWorkers accepts sane values; MT rides the engine's job paths.
    let cctx = cctx_with(0, 0);
    assert_eq!(4, set_param(cctx, 400, 4));
    let n = unsafe {
        zstd::ZSTD_compressCCtx(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            input.as_ptr().cast(),
            input.len(),
            3,
        )
    };
    assert!(!is_error(n));
    assert_eq!(decompress(&mut plain, &dst[..n]), input.len());
    assert_eq!(&plain, &input);
    unsafe { zstd::ZSTD_freeCCtx(cctx) };

    // The decode-side windowLogMax accepts 0 (default) and rejects garbage.
    let dctx = dctx_with(0);
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_setParameter(dctx, 100, 0) });
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_DCtx_setParameter(dctx, 100, 200) }),
        zstd::ErrorCode::ParameterOutOfBound as u32
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_DCtx_setParameter(dctx, 999, 1) }),
        zstd::ErrorCode::ParameterUnsupported as u32
    );
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

#[test]
fn ldm_switch_with_workers() {
    // ZSTD_c_enableLongDistanceMatching (160: 0 auto / 1 enable / 2
    // disable) rides the multithreaded dispatch together with nbWorkers
    // (R57): every switch value must produce a legal frame on the job
    // path (the input clears the 2 MiB MT gate).
    let input: Vec<u8> = (0..6 * 1024 * 1024u32).map(|i| (i % 61) as u8).collect();
    let mut dst = vec![0u8; compress_bound(input.len())];
    let mut plain = vec![0u8; input.len()];
    for ldm in [0, 1, 2] {
        let cctx = cctx_with(0, 0);
        assert_eq!(ldm as usize, set_param(cctx, 160, ldm));
        assert_eq!(4, set_param(cctx, 400, 4));
        let n = unsafe {
            zstd::ZSTD_compressCCtx(
                cctx,
                dst.as_mut_ptr().cast(),
                dst.len(),
                input.as_ptr().cast(),
                input.len(),
                3,
            )
        };
        assert!(!is_error(n));
        assert_eq!(decompress(&mut plain, &dst[..n]), input.len());
        assert_eq!(&plain, &input, "ldm {ldm}");
        unsafe { zstd::ZSTD_freeCCtx(cctx) };
    }
}

fn raw_dict() -> Vec<u8> {
    // A raw-content dictionary cut from the same pattern family as the
    // payload (a formatted dictionary, when present in the tree, is used by
    // the dictID tests below).
    (0..8192u32).map(|i| b'a' + (i % 23) as u8).collect()
}

fn formatted_dict() -> Option<Vec<u8>> {
    // The reference-trained dictionary the zstdx dict tests carry, when
    // present (skipped otherwise, like the in-tree dict tests).
    std::fs::read("../zstdx/dict_tests/dictionary").ok()
}

#[test]
fn reset_round_trips_on_reused_cctx() {
    // A mixed payload: regular stretches the levels compress differently,
    // unlike a pure modulus pattern (levels 3 and 9 tie there).
    let a: Vec<u8> = (0..100_000u32)
        .map(|i| {
            if i % 7 < 5 {
                b'a' + (i % 23) as u8
            } else {
                (i >> 3) as u8 ^ 0x5a
            }
        })
        .collect();
    let b: Vec<u8> = (0..40_000u32).map(|i| (i % 97) as u8).collect();
    let cctx = zstd::ZSTD_createCCtx();
    let mut dst = vec![0u8; compress_bound(a.len())];
    let mut plain = vec![0u8; a.len().max(b.len())];

    // Frame one at level 9.
    assert_eq!(9, set_param(cctx, 100, 9));
    let n1 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            a.as_ptr().cast(),
            a.len(),
        )
    };
    assert!(!is_error(n1));
    assert_eq!(decompress(&mut plain, &dst[..n1]), a.len());

    // Session reset between frames; different data, same sticky level.
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_reset(cctx, 1) });
    let n2 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            b.as_ptr().cast(),
            b.len(),
        )
    };
    assert!(!is_error(n2));
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(dst.as_ptr().cast(), n2) },
        b.len() as u64
    );

    // Parameters reset: the level returns to the default (pinned against a
    // fresh default-settings context) and a parameters reset mid-frame is
    // refused.
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_reset(cctx, 3) });
    let n3 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            a.as_ptr().cast(),
            a.len(),
        )
    };
    assert!(!is_error(n3));
    let fresh = zstd::ZSTD_createCCtx();
    let n4 = unsafe {
        zstd::ZSTD_compress2(
            fresh,
            dst.as_mut_ptr().cast(),
            dst.len(),
            a.as_ptr().cast(),
            a.len(),
        )
    };
    assert_eq!(n3, n4, "reset did not restore the default parameters");
    unsafe { zstd::ZSTD_freeCCtx(fresh) };

    // A parameters reset while a frame is open fails with stage_wrong;
    // the session-then-parameters form always succeeds.
    let mut zin = zstd::ZSTD_inBuffer {
        src: a.as_ptr().cast(),
        size: 4096,
        pos: 0,
    };
    let mut small = [0u8; 128];
    let mut zout = zstd::ZSTD_outBuffer {
        dst: small.as_mut_ptr().cast(),
        size: small.len(),
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, 0) };
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_reset(cctx, 2) }),
        zstd::ErrorCode::StageWrong as u32
    );
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_reset(cctx, 3) });

    // Unknown directive values are no-ops, as in libzstd.
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_reset(cctx, 7) });
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
}

#[test]
fn compress2_honors_sticky_params_and_loaded_dict() {
    let payload: Vec<u8> = (0..60_000u32).map(|i| (i % 251) as u8).collect();
    let dict = raw_dict();
    let cctx = zstd::ZSTD_createCCtx();
    assert_eq!(6, set_param(cctx, 100, 6));
    assert_eq!(1, set_param(cctx, 201, 1));
    let mut dst = vec![0u8; compress_bound(payload.len())];

    // Plain compress2: sticky level + checksum flag (trailer present).
    let n = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payload.as_ptr().cast(),
            payload.len(),
        )
    };
    assert!(!is_error(n));
    let mut zfh = zstd::ZSTD_FrameHeader {
        frame_content_size: 0,
        window_size: 0,
        block_size_max: 0,
        frame_type: 0,
        header_size: 0,
        dict_id: 0,
        checksum_flag: 0,
        reserved1: 0,
        reserved2: 0,
    };
    let r = unsafe { zstd::ZSTD_getFrameHeader(&raw mut zfh, dst.as_ptr().cast(), n) };
    assert_eq!(r, 0);
    assert_eq!(zfh.frame_content_size, payload.len() as u64);
    assert_eq!(zfh.checksum_flag, 1);
    assert_eq!(zfh.frame_type, 0);
    assert!(zfh.header_size >= 5);
    // Single-segment frame: window == FCS, so the block cap is the FCS.
    assert_eq!(zfh.block_size_max as u64, zfh.frame_content_size);
    assert_eq!(zfh.dict_id, 0);

    // With a loaded dictionary: the frames compress smaller and decode
    // through the same dictionary.
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_loadDictionary(cctx, dict.as_ptr().cast(), dict.len())
    });
    let nd = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payload.as_ptr().cast(),
            payload.len(),
        )
    };
    assert!(!is_error(nd), "{}", error_name(nd));
    assert!(nd < n, "dictionary must help this payload");
    let dctx = zstd::ZSTD_createDCtx();
    assert_eq!(0, unsafe {
        zstd::ZSTD_DCtx_loadDictionary(dctx, dict.as_ptr().cast(), dict.len())
    });
    let mut plain = vec![0u8; payload.len()];
    let m = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            dst.as_ptr().cast(),
            nd,
        )
    };
    assert_eq!(m, payload.len(), "{}", error_name(m));
    assert_eq!(&plain, &payload);

    // A parameters reset drops the dictionary and the checksum flag.
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_reset(cctx, 3) });
    let n2 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payload.as_ptr().cast(),
            payload.len(),
        )
    };
    assert!(!is_error(n2));
    assert!(n2 > nd, "dictionary survived the parameters reset");
    // No checksum trailer anymore: identical bytes to the flag-less frame.
    let cctx2 = zstd::ZSTD_createCCtx();
    assert_eq!(3, set_param(cctx2, 100, 3));
    let n4 = unsafe {
        zstd::ZSTD_compress2(
            cctx2,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payload.as_ptr().cast(),
            payload.len(),
        )
    };
    assert_eq!(n2, n4);

    // Tiny destination.
    let mut tiny = [0u8; 4];
    let r2 = unsafe {
        zstd::ZSTD_compress2(
            cctx2,
            tiny.as_mut_ptr().cast(),
            tiny.len(),
            payload.as_ptr().cast(),
            payload.len(),
        )
    };
    assert_eq!(error_code(r2), zstd::ErrorCode::DstSizeTooSmall as u32);
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    unsafe { zstd::ZSTD_freeCCtx(cctx2) };
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

#[test]
fn pledged_size_on_streaming_frames() {
    let payload: Vec<u8> = (0..200_000u32).map(|i| (i % 61) as u8).collect();
    let chunk = 64 * 1024;
    let cctx = zstd::ZSTD_createCCtx();
    assert_eq!(5, set_param(cctx, 100, 5));

    // Chunked streaming with a pledge: the header declares it.
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_setPledgedSrcSize(cctx, payload.len() as u64)
    });
    let frame = stream_compress_ctx(cctx, &payload, chunk);
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(frame.as_ptr().cast(), frame.len()) },
        payload.len() as u64
    );
    let mut plain = vec![0u8; payload.len()];
    assert_eq!(decompress(&mut plain, &frame), payload.len());
    assert_eq!(&plain, &payload);

    // The pledge is consumed by the frame; the next one declares nothing.
    let frame2 = stream_compress_ctx(cctx, &payload, chunk);
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(frame2.as_ptr().cast(), frame2.len()) },
        zstd::CONTENTSIZE_UNKNOWN
    );

    // UNKNOWN means "no pledge" (the default), 0 pledges an empty frame.
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_setPledgedSrcSize(cctx, zstd::CONTENTSIZE_UNKNOWN)
    });
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_setPledgedSrcSize(cctx, 0) });
    let empty = stream_compress_ctx(cctx, &[], chunk);
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(empty.as_ptr().cast(), empty.len()) },
        0
    );

    // Setting the pledge mid-frame is stage_wrong.
    let cctx2 = zstd::ZSTD_createCCtx();
    let mut zin = zstd::ZSTD_inBuffer {
        src: payload.as_ptr().cast(),
        size: 8192,
        pos: 0,
    };
    let mut small = [0u8; 256];
    let mut zout = zstd::ZSTD_outBuffer {
        dst: small.as_mut_ptr().cast(),
        size: small.len(),
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx2, &raw mut zout, &raw mut zin, 0) };
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setPledgedSrcSize(cctx2, 5) }),
        zstd::ErrorCode::StageWrong as u32
    );
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    unsafe { zstd::ZSTD_freeCCtx(cctx2) };
}

#[test]
fn cdict_reuse_matches_using_dict() {
    let dict = raw_dict();
    let payloads: Vec<Vec<u8>> = (1..=3u32)
        .map(|k| (0..50_000u32).map(|i| (i % (61 + k)) as u8).collect())
        .collect();

    let cdict = unsafe { zstd::ZSTD_createCDict(dict.as_ptr().cast(), dict.len(), 7) };
    assert!(!cdict.is_null());
    // A raw-content dictionary carries no dictID.
    assert_eq!(0, unsafe { zstd::ZSTD_getDictID_fromCDict(cdict) });

    let cctx = zstd::ZSTD_createCCtx();
    let mut via_cdict = Vec::new();
    for payload in &payloads {
        let mut dst = vec![0u8; compress_bound(payload.len())];
        let n = unsafe {
            zstd::ZSTD_compress_usingCDict(
                cctx,
                dst.as_mut_ptr().cast(),
                dst.len(),
                payload.as_ptr().cast(),
                payload.len(),
                cdict,
            )
        };
        assert!(!is_error(n), "{}", error_name(n));
        // Every frame declares its content size (usingCDict's hardcoded
        // frame parameters).
        assert_eq!(
            unsafe { zstd::ZSTD_getFrameContentSize(dst.as_ptr().cast(), n) },
            payload.len() as u64
        );
        via_cdict.push(dst[..n].to_vec());
    }

    // The same compressions through usingDict must be byte-identical.
    for (payload, frame) in payloads.iter().zip(&via_cdict) {
        let mut dst = vec![0u8; compress_bound(payload.len())];
        let n = unsafe {
            zstd::ZSTD_compress_usingDict(
                cctx,
                dst.as_mut_ptr().cast(),
                dst.len(),
                payload.as_ptr().cast(),
                payload.len(),
                dict.as_ptr().cast(),
                dict.len(),
                7,
            )
        };
        assert_eq!(&dst[..n], frame, "usingCDict and usingDict diverged");
    }

    // A NULL cdict is dictionary_wrong, per the reference.
    let mut dst = vec![0u8; compress_bound(16)];
    let r = unsafe {
        zstd::ZSTD_compress_usingCDict(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payloads[0].as_ptr().cast(),
            payloads[0].len(),
            core::ptr::null(),
        )
    };
    assert_eq!(error_code(r), zstd::ErrorCode::DictionaryWrong as u32);

    // An empty CDict transports only its level and compresses fine.
    let empty = unsafe { zstd::ZSTD_createCDict(core::ptr::null(), 0, 3) };
    assert!(!empty.is_null());
    let mut big = vec![0u8; compress_bound(payloads[0].len())];
    let n = unsafe {
        zstd::ZSTD_compress_usingCDict(
            cctx,
            big.as_mut_ptr().cast(),
            big.len(),
            payloads[0].as_ptr().cast(),
            payloads[0].len(),
            empty,
        )
    };
    assert!(!is_error(n), "{}", error_name(n));

    // free(NULL) is a no-op.
    assert_eq!(0, unsafe { zstd::ZSTD_freeCDict(core::ptr::null_mut()) });
    assert_eq!(0, unsafe { zstd::ZSTD_freeCDict(cdict) });
    assert_eq!(0, unsafe { zstd::ZSTD_freeCDict(empty) });
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
}

#[test]
fn ddict_decodes_dict_frames() {
    let dict = raw_dict();
    let payload: Vec<u8> = {
        // Payload prefixed by the dictionary content so frames reference it.
        let mut p = dict.clone();
        p.extend((0..40_000u32).map(|i| (i % 61) as u8));
        p
    };
    let cctx = zstd::ZSTD_createCCtx();
    let mut dst = vec![0u8; compress_bound(payload.len())];
    let n = unsafe {
        zstd::ZSTD_compress_usingDict(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payload.as_ptr().cast(),
            payload.len(),
            dict.as_ptr().cast(),
            dict.len(),
            6,
        )
    };
    assert!(!is_error(n));

    let ddict = unsafe { zstd::ZSTD_createDDict(dict.as_ptr().cast(), dict.len()) };
    assert!(!ddict.is_null());
    assert_eq!(0, unsafe { zstd::ZSTD_getDictID_fromDDict(ddict) });

    let dctx = zstd::ZSTD_createDCtx();
    let mut plain = vec![0u8; payload.len()];
    // Through the DDict handle...
    let m = unsafe {
        zstd::ZSTD_decompress_usingDDict(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            dst.as_ptr().cast(),
            n,
            ddict,
        )
    };
    assert_eq!(m, payload.len(), "{}", error_name(m));
    assert_eq!(&plain, &payload);
    // ...and through bytes: identical results.
    let m2 = unsafe {
        zstd::ZSTD_decompress_usingDict(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            dst.as_ptr().cast(),
            n,
            dict.as_ptr().cast(),
            dict.len(),
        )
    };
    assert_eq!(m2, payload.len());

    // A NULL DDict decodes plain and fails on the dict-referencing frame.
    let r = unsafe {
        zstd::ZSTD_decompress_usingDDict(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            dst.as_ptr().cast(),
            n,
            core::ptr::null(),
        )
    };
    assert!(is_error(r));

    assert_eq!(0, unsafe { zstd::ZSTD_freeDDict(core::ptr::null_mut()) });
    assert_eq!(0, unsafe { zstd::ZSTD_freeDDict(ddict) });
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
}

#[test]
fn load_dictionary_stage_and_stickiness() {
    // Pseudo-random bytes (incompressible on their own) ending with a copy
    // of the dictionary's head: only a decoder holding the dictionary can
    // regenerate the tail cheaply, and the encoder references the dict.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rnd = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as u8
    };
    let dict: Vec<u8> = (0..8192u32).map(|_| rnd()).collect();
    // A short head of fresh bytes, then the dictionary's tail: the tail is
    // only compressible through dictionary matches a short offset back.
    let mut payload: Vec<u8> = (0..1000u32).map(|_| rnd()).collect();
    payload.extend_from_slice(&dict[4096..]);

    // CCtx: mid-frame load is refused; after a session reset it applies.
    let cctx = zstd::ZSTD_createCCtx();
    let mut zin = zstd::ZSTD_inBuffer {
        src: payload.as_ptr().cast(),
        size: payload.len().min(8192),
        pos: 0,
    };
    let mut small = [0u8; 256];
    let mut zout = zstd::ZSTD_outBuffer {
        dst: small.as_mut_ptr().cast(),
        size: small.len(),
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, 0) };
    assert_eq!(
        error_code(unsafe {
            zstd::ZSTD_CCtx_loadDictionary(cctx, dict.as_ptr().cast(), dict.len())
        }),
        zstd::ErrorCode::StageWrong as u32
    );
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_reset(cctx, 1) });
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_loadDictionary(cctx, dict.as_ptr().cast(), dict.len())
    });
    // The loaded dictionary also rides the streaming entries.
    let frame = {
        let mut produced = Vec::new();
        let mut in_pos = 0usize;
        while in_pos < payload.len() {
            let take = (payload.len() - in_pos).min(16 * 1024);
            let mut zib = zstd::ZSTD_inBuffer {
                src: payload[in_pos..].as_ptr().cast(),
                size: take,
                pos: 0,
            };
            in_pos += take;
            loop {
                let mut buf = [0u8; 4096];
                let mut zob = zstd::ZSTD_outBuffer {
                    dst: buf.as_mut_ptr().cast(),
                    size: buf.len(),
                    pos: 0,
                };
                let end = if in_pos == payload.len() {
                    2
                } else {
                    0
                };
                let r =
                    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zob, &raw mut zib, end) };
                assert!(!is_error(r));
                produced.extend_from_slice(&buf[..zob.pos]);
                if zib.pos == zib.size && (end == 0 || r == 0) {
                    break;
                }
            }
        }
        produced
    };
    let dctx = zstd::ZSTD_createDCtx();
    assert_eq!(0, unsafe {
        zstd::ZSTD_DCtx_loadDictionary(dctx, dict.as_ptr().cast(), dict.len())
    });
    let mut plain = vec![0u8; payload.len()];
    let m = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            frame.as_ptr().cast(),
            frame.len(),
        )
    };
    assert_eq!(m, payload.len(), "{}", error_name(m));

    // initDStream drops the dictionary (legacy contract): a dict frame
    // no longer decodes through the context.
    unsafe { zstd::ZSTD_initDStream(dctx) };
    let r = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            frame.as_ptr().cast(),
            frame.len(),
        )
    };
    assert!(is_error(r));

    // A NULL dictionary returns to no-dictionary mode.
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_loadDictionary(cctx, core::ptr::null(), 0)
    });
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

#[test]
fn dctx_reset_directives() {
    let payload: Vec<u8> = (0..30_000u32).map(|i| (i % 61) as u8).collect();
    let mut dst = vec![0u8; compress_bound(payload.len())];
    let n = compress(&mut dst, &payload, 3);
    let dctx = zstd::ZSTD_createDCtx();
    let mut plain = vec![0u8; payload.len()];

    // Parameters mid-decode are refused, session reset is not, and after
    // the session reset the parameters reset succeeds.
    let mut zin = zstd::ZSTD_inBuffer {
        src: dst.as_ptr().cast(),
        size: n,
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: plain.as_mut_ptr().cast(),
        size: 100,
        pos: 0,
    };
    unsafe { zstd::ZSTD_initDStream(dctx) };
    unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_DCtx_reset(dctx, 2) }),
        zstd::ErrorCode::StageWrong as u32
    );
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_reset(dctx, 1) });
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_reset(dctx, 2) });
    // Unknown directive values are no-ops.
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_reset(dctx, 42) });

    // windowLogMax survives a session reset and drops on a parameters one.
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_setParameter(dctx, 100, 20) });
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_reset(dctx, 1) });
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_reset(dctx, 2) });
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

#[test]
fn metadata_size_entries() {
    let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let mut dst = vec![0u8; compress_bound(payload.len())];
    let n = compress(&mut dst, &payload, 9);

    // The obsolete blend: known sizes survive, everything else collapses.
    assert_eq!(
        unsafe { zstd::ZSTD_getDecompressedSize(dst.as_ptr().cast(), n) },
        payload.len() as u64
    );
    let mut empty = vec![0u8; 64];
    let en = compress(&mut empty, &[], 3);
    assert_eq!(
        unsafe { zstd::ZSTD_getDecompressedSize(empty.as_ptr().cast(), en) },
        0
    );

    // findDecompressedSize sums series, propagates unknown, rejects junk.
    assert_eq!(
        unsafe { zstd::ZSTD_findDecompressedSize(dst.as_ptr().cast(), n) },
        payload.len() as u64
    );
    let mut series = dst[..n].to_vec();
    let skip: Vec<u8> = [0x50u8, 0x2a, 0x4d, 0x18, 3, 0, 0, 0, 9, 9, 9].to_vec();
    series.extend_from_slice(&skip);
    assert_eq!(
        unsafe { zstd::ZSTD_findDecompressedSize(series.as_ptr().cast(), series.len()) },
        payload.len() as u64
    );
    let unknown = stream_compress(&payload, 9, 32 * 1024, 128 * 1024);
    assert_eq!(
        unsafe { zstd::ZSTD_findDecompressedSize(unknown.as_ptr().cast(), unknown.len()) },
        zstd::CONTENTSIZE_UNKNOWN
    );
    let mut trailing = dst[..n].to_vec();
    trailing.extend_from_slice(&[1, 2]);
    assert_eq!(
        unsafe { zstd::ZSTD_findDecompressedSize(trailing.as_ptr().cast(), trailing.len()) },
        zstd::CONTENTSIZE_ERROR
    );
    assert_eq!(
        unsafe { zstd::ZSTD_findDecompressedSize(dst.as_ptr().cast(), 0) },
        0
    );

    // frameHeaderSize: the descriptor arithmetic, srcSize_wrong below 5.
    let r = unsafe { zstd::ZSTD_frameHeaderSize(dst.as_ptr().cast(), n) };
    assert!(!is_error(r));
    assert!((5..=18).contains(&r));
    let mut zfh = zstd::ZSTD_FrameHeader {
        frame_content_size: 0,
        window_size: 0,
        block_size_max: 0,
        frame_type: 0,
        header_size: 0,
        dict_id: 0,
        checksum_flag: 0,
        reserved1: 0,
        reserved2: 0,
    };
    let g = unsafe { zstd::ZSTD_getFrameHeader(&raw mut zfh, dst.as_ptr().cast(), n) };
    assert_eq!(g, 0);
    assert_eq!(zfh.header_size as usize, r);
    // Short inputs ask for the prefix; garbage is prefix_unknown.
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameHeader(&raw mut zfh, dst.as_ptr().cast(), 0) },
        5
    );
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameHeader(&raw mut zfh, dst.as_ptr().cast(), 3) },
        5
    );
    let garbage = [9u8, 9, 9];
    assert!(is_error(unsafe {
        zstd::ZSTD_getFrameHeader(&raw mut zfh, garbage.as_ptr().cast(), 3)
    }));
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_getFrameHeader(&raw mut zfh, garbage.as_ptr().cast(), 3) }),
        zstd::ErrorCode::PrefixUnknown as u32
    );

    // Skippable frames through every metadata entry.
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(skip.as_ptr().cast(), skip.len()) },
        0
    );
    assert_eq!(
        unsafe { zstd::ZSTD_getDecompressedSize(skip.as_ptr().cast(), skip.len()) },
        0
    );
    let sh = unsafe { zstd::ZSTD_frameHeaderSize(skip.as_ptr().cast(), skip.len()) };
    let g = unsafe { zstd::ZSTD_getFrameHeader(&raw mut zfh, skip.as_ptr().cast(), skip.len()) };
    assert_eq!(g, 0);
    assert_eq!(zfh.frame_type, 1);
    assert_eq!(zfh.frame_content_size, 3);
    assert_eq!(zfh.header_size, 8);
    assert_eq!(zfh.dict_id, 0);
    // The reference applies the descriptor arithmetic to src[4] whatever
    // the magic is: size byte 3 parses as a windowed header with a 4-byte
    // dictID field -> 10.
    assert_eq!(sh, 10);

    // getDictID_fromDict / fromFrame.
    assert_eq!(
        unsafe { zstd::ZSTD_getDictID_fromDict(skip.as_ptr().cast(), skip.len()) },
        0
    );
    assert_eq!(
        unsafe { zstd::ZSTD_getDictID_fromDict(core::ptr::null(), 0) },
        0
    );
    assert_eq!(
        unsafe { zstd::ZSTD_getDictID_fromFrame(dst.as_ptr().cast(), n) },
        0
    );
    assert_eq!(
        unsafe { zstd::ZSTD_getDictID_fromFrame(dst.as_ptr().cast(), 3) },
        0
    );
}

#[test]
fn formatted_dict_ids_flow_into_headers() {
    let Some(dict) = formatted_dict() else {
        return;
    };
    if dict.len() < 8 {
        return;
    }
    let id = unsafe { zstd::ZSTD_getDictID_fromDict(dict.as_ptr().cast(), dict.len()) };
    assert!(id != 0, "the trained dictionary must carry an id");

    let payload: Vec<u8> = {
        let mut files: Vec<_> = std::fs::read_dir("../zstdx/dict_tests/files")
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        files.sort();
        match files.first() {
            Some(path) => std::fs::read(path).unwrap_or_else(|_| dict[..dict.len() / 2].to_vec()),
            None => dict[..dict.len() / 2].to_vec(),
        }
    };

    // CDict compression declares the dictID; DDict decodes by it.
    let cdict = unsafe { zstd::ZSTD_createCDict(dict.as_ptr().cast(), dict.len(), 5) };
    assert!(!cdict.is_null());
    assert_eq!(id, unsafe { zstd::ZSTD_getDictID_fromCDict(cdict) });
    let ddict = unsafe { zstd::ZSTD_createDDict(dict.as_ptr().cast(), dict.len()) };
    assert_eq!(id, unsafe { zstd::ZSTD_getDictID_fromDDict(ddict) });

    let cctx = zstd::ZSTD_createCCtx();
    let mut dst = vec![0u8; compress_bound(payload.len())];
    let n = unsafe {
        zstd::ZSTD_compress_usingCDict(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            payload.as_ptr().cast(),
            payload.len(),
            cdict,
        )
    };
    assert!(!is_error(n), "{}", error_name(n));
    assert_eq!(
        unsafe { zstd::ZSTD_getDictID_fromFrame(dst.as_ptr().cast(), n) },
        id
    );

    // A decoder without the dictionary refuses the frame.
    let dctx = zstd::ZSTD_createDCtx();
    let mut plain = vec![0u8; payload.len()];
    let r = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            dst.as_ptr().cast(),
            n,
        )
    };
    assert_eq!(error_code(r), zstd::ErrorCode::DictionaryWrong as u32);
    // Through the DDict it round-trips.
    let m = unsafe {
        zstd::ZSTD_decompress_usingDDict(
            dctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            dst.as_ptr().cast(),
            n,
            ddict,
        )
    };
    assert_eq!(m, payload.len(), "{}", error_name(m));
    assert_eq!(&plain[..m], &payload[..]);

    unsafe { zstd::ZSTD_freeCDict(cdict) };
    unsafe { zstd::ZSTD_freeDDict(ddict) };
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
}

#[test]
fn free_accepts_null() {
    assert_eq!(0, unsafe { zstd::ZSTD_freeCCtx(core::ptr::null_mut()) });
    assert_eq!(0, unsafe { zstd::ZSTD_freeDCtx(core::ptr::null_mut()) });
    assert_eq!(0, unsafe { zstd::ZSTD_freeCStream(core::ptr::null_mut()) });
    assert_eq!(0, unsafe { zstd::ZSTD_freeDStream(core::ptr::null_mut()) });
}

#[test]
fn stream_sizes() {
    assert_eq!(zstd::ZSTD_CStreamInSize(), 128 * 1024);
    assert_eq!(zstd::ZSTD_CStreamOutSize(), 131_591);
    assert_eq!(zstd::ZSTD_DStreamInSize(), 131_075);
    assert_eq!(zstd::ZSTD_DStreamOutSize(), 128 * 1024);
    let cstream = zstd::ZSTD_createCStream();
    assert!(!cstream.is_null());
    assert_eq!(0, unsafe { zstd::ZSTD_initCStream(cstream, 3) });
    assert_eq!(0, unsafe { zstd::ZSTD_freeCStream(cstream) });
    let dstream = zstd::ZSTD_createDStream();
    assert!(!dstream.is_null());
    assert!(unsafe { zstd::ZSTD_initDStream(dstream) } > 0);
    assert_eq!(0, unsafe { zstd::ZSTD_freeDStream(dstream) });
}

/// A block header claiming more than the format's 128 KiB maximum must
/// error the streaming decoder at the header, not stage megabytes of body
/// bytes that never arrive while the caller waits on a positive hint —
/// the write-shaped decoder's hardening, on its FFI twin.
#[test]
fn stream_decode_oversized_block_claim_errors() {
    let input = b"payload payload payload";
    let frame = stream_compress(input, 3, 128 * 1024, 128 * 1024);
    let mut corrupt = frame.clone();
    // Rewrite the first block header's 21-bit size field to 128 KiB + 1,
    // keeping type and last-block bits (the write-shaped test's recipe).
    // Walk the frame header (descriptor arithmetic, the stream_compress
    // shape: no dict id, FCS when declared).
    let fhd = frame[4];
    let mut header_len = 5usize;
    if fhd & 0x20 == 0 {
        header_len += 1; // window descriptor
    }
    let fcsf = fhd >> 6;
    if fcsf > 0 || fhd & 0x20 != 0 {
        header_len += [1usize, 2, 4, 8][fcsf as usize];
    }
    corrupt[header_len] = (corrupt[header_len] & 0x07) | (1 << 3);
    corrupt[header_len + 1] = 0;
    corrupt[header_len + 2] = 16;

    // One-shot decode of the same bytes errors corruption on every path.
    let mut out = vec![0u8; 4096];
    let r = decompress(&mut out, &corrupt);
    assert!(is_error(r));
    assert_eq!(error_code(r), 20); // corruption_detected

    let dctx = dctx_with(0);
    unsafe { zstd::ZSTD_initDStream(dctx) };
    let mut zin = zstd::ZSTD_inBuffer {
        src: corrupt.as_ptr().cast(),
        size: corrupt.len(),
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: out.as_mut_ptr().cast(),
        size: out.len(),
        pos: 0,
    };
    let r = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
    assert!(
        is_error(r),
        "oversized block claim must error, got hint {r}"
    );
    assert_eq!(error_code(r), 20); // corruption_detected
    // The claim is rejected at the header piece, and the reference's error
    // return sits before its input->pos commit: the caller's cursor never
    // moved (the old eager staging consumed the whole input here).
    assert_eq!(zin.pos, 0, "the claim is rejected at the header");
    unsafe { zstd::ZSTD_freeDStream(dctx) };
}

/// A dictIDFlag-suppressed frame decodes on the streaming path with the
/// formatted dictionary loaded (R56): libzstd applies a loaded dictionary
/// to every frame regardless of the header's dictID field, so the stream
/// decoder must register it under the null id too, not only its own.
#[test]
fn suppressed_dictid_stream_decodes_with_loaded_dict() {
    let Some(dict) = formatted_dict() else {
        return;
    };
    let payload: Vec<u8> = {
        let mut files: Vec<_> = std::fs::read_dir("../zstdx/dict_tests/files")
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        files.sort();
        match files.first() {
            Some(path) => std::fs::read(path).unwrap_or_else(|_| dict[..dict.len() / 2].to_vec()),
            None => dict[..dict.len() / 2].to_vec(),
        }
    };

    // Compress with the dictionary and dictIDFlag = 0, streaming.
    let cctx = zstd::ZSTD_createCCtx();
    assert_eq!(0, set_param(cctx, 202, 0));
    assert!(!is_error(unsafe {
        zstd::ZSTD_CCtx_loadDictionary(cctx, dict.as_ptr().cast(), dict.len())
    }));
    let mut produced = Vec::new();
    {
        let mut zin = zstd::ZSTD_inBuffer {
            src: payload.as_ptr().cast(),
            size: payload.len(),
            pos: 0,
        };
        let mut chunk = vec![0u8; 128 * 1024];
        loop {
            let mut zout = zstd::ZSTD_outBuffer {
                dst: chunk.as_mut_ptr().cast(),
                size: chunk.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, 2) };
            assert!(!is_error(r), "{}", error_name(r));
            produced.extend_from_slice(&chunk[..zout.pos]);
            if r == 0 {
                break;
            }
        }
    }
    assert_eq!(
        unsafe { zstd::ZSTD_getDictID_fromFrame(produced.as_ptr().cast(), produced.len()) },
        0,
        "the flag must suppress the header field"
    );
    unsafe { zstd::ZSTD_freeCCtx(cctx) };

    // Streaming decode with the dictionary loaded: the frame carries no
    // dictID, so the dictionary applies through its null-id registration.
    // initDStream first — the legacy contract clears any dictionary
    // reference on it (ZSTD_DCtx_refDDict(zds, NULL)).
    let dctx = zstd::ZSTD_createDCtx();
    assert!(unsafe { zstd::ZSTD_initDStream(dctx) } > 0);
    assert!(!is_error(unsafe {
        zstd::ZSTD_DCtx_loadDictionary(dctx, dict.as_ptr().cast(), dict.len())
    }));
    let mut decoded = Vec::with_capacity(payload.len());
    {
        let mut zin = zstd::ZSTD_inBuffer {
            src: produced.as_ptr().cast(),
            size: produced.len(),
            pos: 0,
        };
        let mut chunk = vec![0u8; 128 * 1024];
        loop {
            let mut zout = zstd::ZSTD_outBuffer {
                dst: chunk.as_mut_ptr().cast(),
                size: chunk.len(),
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut zout, &raw mut zin) };
            assert!(!is_error(r), "decode stream failed: {}", error_name(r));
            decoded.extend_from_slice(&chunk[..zout.pos]);
            if r == 0 {
                break;
            }
        }
    }
    assert_eq!(decoded, payload);
    unsafe { zstd::ZSTD_freeDStream(dctx) };
}

/// R67 round 2, one-shot bad-magic gating: a garbage tail is believed
/// (prefix_unknown) only past fhsize + block header (9 with a bare
/// descriptor, 17 with an 8-byte FCS field); below that it is leftover
/// input (srcSize_wrong). A decoded frame in front promotes any tail to
/// srcSize_wrong (the reference's moreThan1Frame rule); a skippable
/// frame never promotes.
#[test]
fn oneshot_bad_magic_gating() {
    let mut out = vec![0u8; 8192];
    let payload: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 251) as u8).collect();
    let mut cmp = vec![0u8; compress_bound(payload.len())];
    let c = compress(&mut cmp, &payload, 5);
    assert!(!is_error(c), "{}", error_name(c));

    for descriptor in [0x00u8, 0xc0] {
        let gate = if descriptor == 0xc0 {
            14 + 3
        } else {
            6 + 3
        };
        for len in 0..=gate + 2 {
            let garbage: Vec<u8> = (0..len)
                .map(|i| match i {
                    0 => 0x11,
                    1 => 0x22,
                    2 => 0x33,
                    3 => 0x44,
                    4 => descriptor,
                    i => i as u8,
                })
                .collect();
            let frame_tail = [cmp[..c].to_vec(), garbage.clone()].concat();
            let skip_tail = [
                [0x50u8, 0x2a, 0x4d, 0x18, 4, 0, 0, 0, 1, 2, 3, 4].to_vec(),
                garbage.clone(),
            ]
            .concat();
            let series = [
                ("gar-only", garbage.clone()),
                ("frm+gar", frame_tail),
                ("skip+gar", skip_tail),
            ];
            for (tag, input) in series {
                if input.is_empty() {
                    assert_eq!(0, decompress(&mut out, &input), "{tag} empty");
                    continue;
                }
                let r = decompress(&mut out, &input);
                // A whole frame (garbage tail of length zero) decodes.
                if len == 0 {
                    let want = if tag == "skip+gar" {
                        0
                    } else {
                        payload.len()
                    };
                    assert_eq!(want, r, "{tag} len=0");
                    continue;
                }
                assert!(is_error(r), "{tag} len={len} must error");
                // A decoded frame in front promotes everything.
                let want = if tag == "frm+gar" || len < gate {
                    72 // srcSize_wrong
                } else {
                    10 // prefix_unknown
                };
                assert_eq!(
                    want,
                    error_code(r),
                    "{tag} descriptor={descriptor:#x} len={len}"
                );
            }
        }
    }
}

/// R67 round 2, null and truncated buffers through the context family:
/// a null dst reads as zero capacity (dstSize_tooSmall for real output,
/// success for an empty frame); a null src below the prefix size is the
/// reference's no-deref srcSize_wrong; valid short prefixes of a frame
/// are leftover input.
#[test]
fn null_buffer_family() {
    let payload: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 251) as u8).collect();
    let mut cmp = vec![0u8; compress_bound(payload.len())];
    let c = compress(&mut cmp, &payload, 5);
    let mut out = vec![0u8; 8192];
    let dctx = dctx_with(0);

    let r = unsafe {
        zstd::ZSTD_decompressDCtx(dctx, out.as_mut_ptr().cast(), 0, cmp.as_ptr().cast(), c)
    };
    assert!(
        is_error(r) && error_code(r) == 70,
        "dst0: {}",
        error_name(r)
    );
    let r = unsafe {
        zstd::ZSTD_decompressDCtx(dctx, core::ptr::null_mut(), 100, cmp.as_ptr().cast(), c)
    };
    assert!(
        is_error(r) && error_code(r) == 70,
        "null dst: {}",
        error_name(r)
    );
    let r = unsafe {
        zstd::ZSTD_decompressDCtx(dctx, out.as_mut_ptr().cast(), 8192, core::ptr::null(), 4)
    };
    assert!(
        is_error(r) && error_code(r) == 72,
        "null src4: {}",
        error_name(r)
    );
    let r = unsafe {
        zstd::ZSTD_decompressDCtx(dctx, out.as_mut_ptr().cast(), 8192, core::ptr::null(), 0)
    };
    assert_eq!(0, r, "null src0");
    for n in [1usize, 4, 8] {
        let r = unsafe {
            zstd::ZSTD_decompressDCtx(dctx, out.as_mut_ptr().cast(), 8192, cmp.as_ptr().cast(), n)
        };
        assert!(is_error(r) && error_code(r) == 72, "short src {n}");
    }
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

/// R67 round 2, the deprecated DStream init family: every entry returns
/// ZSTD_startingInputLength (5); `usingDict`/`usingDDict` arm their
/// dictionary for the following frames, and `resetDStream` keeps it.
#[test]
fn deprecated_dstream_inits() {
    let Some(dict) = formatted_dict() else {
        return;
    };
    let payload = b"record-042: the same shared preamble with a varying tail 42\n".repeat(64);
    let cctx = zstd::ZSTD_createCCtx();
    let mut cmp = vec![0u8; compress_bound(payload.len())];
    let c = unsafe {
        zstd::ZSTD_compress_usingDict(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            payload.as_ptr().cast(),
            payload.len(),
            dict.as_ptr().cast(),
            dict.len(),
            6,
        )
    };
    assert!(!is_error(c), "{}", error_name(c));
    unsafe { zstd::ZSTD_freeCCtx(cctx) };

    let decode_stream = |zds: *mut zstd::ZSTD_DStream| -> usize {
        let mut plain = vec![0u8; payload.len() + 1];
        let mut zin = zstd::ZSTD_inBuffer {
            src: cmp.as_ptr().cast(),
            size: c,
            pos: 0,
        };
        let mut zout = zstd::ZSTD_outBuffer {
            dst: plain.as_mut_ptr().cast(),
            size: plain.len(),
            pos: 0,
        };
        loop {
            let r = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut zin) };
            assert!(!is_error(r), "{}", error_name(r));
            if r == 0 {
                break;
            }
        }
        zout.pos
    };

    let zds = zstd::ZSTD_createDStream();
    assert_eq!(5, unsafe { zstd::ZSTD_initDStream(zds) });
    assert_eq!(5, unsafe {
        zstd::ZSTD_initDStream_usingDict(zds, dict.as_ptr().cast(), dict.len())
    });
    assert_eq!(payload.len(), decode_stream(zds));
    // resetDStream keeps the dictionary; initDStream drops it.
    assert_eq!(5, unsafe { zstd::ZSTD_resetDStream(zds) });
    assert_eq!(payload.len(), decode_stream(zds));
    assert_eq!(5, unsafe { zstd::ZSTD_initDStream(zds) });
    unsafe { zstd::ZSTD_freeDStream(zds) };

    let zds2 = zstd::ZSTD_createDStream();
    let ddict = unsafe { zstd::ZSTD_createDDict(dict.as_ptr().cast(), dict.len()) };
    assert!(!ddict.is_null());
    assert_eq!(5, unsafe { zstd::ZSTD_initDStream_usingDDict(zds2, ddict) });
    assert_eq!(payload.len(), decode_stream(zds2));
    unsafe { zstd::ZSTD_freeDDict(ddict) };
    unsafe { zstd::ZSTD_freeDStream(zds2) };
}

/// R67 round 2, the streaming no-forward-progress guard: sustained
/// starvation mid-frame errors on the 16th call (inputEmpty with output
/// room, destFull without); a session reset revives; the between-frames
/// hint (9) sits before the guard; compressStream2 has no guard.
#[test]
fn no_forward_progress_guard() {
    let payload: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 251) as u8).collect();
    let mut cmp = vec![0u8; compress_bound(payload.len())];
    let c = compress(&mut cmp, &payload, 5);
    let mut out = vec![0u8; 8192];

    // Mid-frame starvation: inputEmpty on call 16, revive after a reset.
    let zds = zstd::ZSTD_createDStream();
    unsafe { zstd::ZSTD_initDStream(zds) };
    let feed = 60.min(c - 1);
    let mut zin = zstd::ZSTD_inBuffer {
        src: cmp.as_ptr().cast(),
        size: feed,
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: out.as_mut_ptr().cast(),
        size: out.len(),
        pos: 0,
    };
    let _ = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut zin) };
    let mut last = 0usize;
    let mut calls = 0;
    for _ in 0..30 {
        let mut ein = zstd::ZSTD_inBuffer {
            src: core::ptr::null(),
            size: 0,
            pos: 0,
        };
        last = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut ein) };
        calls += 1;
        if is_error(last) {
            break;
        }
    }
    assert_eq!(16, calls);
    assert!(
        is_error(last) && error_code(last) == 82,
        "{}",
        error_name(last)
    );
    unsafe { zstd::ZSTD_initDStream(zds) };
    let mut zin = zstd::ZSTD_inBuffer {
        src: cmp.as_ptr().cast(),
        size: c,
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: out.as_mut_ptr().cast(),
        size: out.len(),
        pos: 0,
    };
    let mut total = 0usize;
    loop {
        let r = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut zin) };
        assert!(!is_error(r), "{}", error_name(r));
        total += zout.pos;
        zout.pos = 0;
        if r == 0 {
            break;
        }
    }
    assert_eq!(payload.len(), total, "revive");
    // Post-completion: the next-frame hint, never an error, never
    // counting toward the guard.
    for _ in 0..25 {
        let mut ein = zstd::ZSTD_inBuffer {
            src: core::ptr::null(),
            size: 0,
            pos: 0,
        };
        let h = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut ein) };
        assert!(!is_error(h) && h == 9, "post-done hint {h}");
    }
    unsafe { zstd::ZSTD_freeDStream(zds) };

    // Zero-capacity output: destFull. The first call still consumes and
    // decodes one block into the internal pending buffer (progress, guard
    // reset); sixteen stuck flush calls follow, so the guard fires on
    // call 17 - the reference's exact count, where the old eager staging
    // consumed nothing and fired on 16.
    let zds = zstd::ZSTD_createDStream();
    unsafe { zstd::ZSTD_initDStream(zds) };
    let mut zin = zstd::ZSTD_inBuffer {
        src: cmp.as_ptr().cast(),
        size: c,
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: core::ptr::null_mut(),
        size: 0,
        pos: 0,
    };
    let mut last = 0usize;
    let mut calls = 0;
    for _ in 0..25 {
        last = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut zin) };
        calls += 1;
        if is_error(last) {
            break;
        }
    }
    assert!(
        is_error(last) && error_code(last) == 80,
        "{}",
        error_name(last)
    );
    assert_eq!(17, calls);
    unsafe { zstd::ZSTD_freeDStream(zds) };

    // compressStream2 has no such guard: sustained empty e_continue is
    // simply a zero-return.
    let cctx = zstd::ZSTD_createCCtx();
    unsafe { zstd::ZSTD_CCtx_reset(cctx, 1) };
    let mut obuf = vec![0u8; 4096];
    for _ in 0..20 {
        let mut ein = zstd::ZSTD_inBuffer {
            src: core::ptr::null(),
            size: 0,
            pos: 0,
        };
        let mut zout = zstd::ZSTD_outBuffer {
            dst: obuf.as_mut_ptr().cast(),
            size: obuf.len(),
            pos: 0,
        };
        let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut ein, 0) };
        assert!(!is_error(r), "{}", error_name(r));
    }
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
}

// ---------------------------------------------------------------------------
// r75: bounds, cParams helpers, estimates, frame walk, readback, prefixes
// ---------------------------------------------------------------------------

fn bounds_c(param: c_int) -> (i64, i32, i32) {
    let b = zstd::ZSTD_cParam_getBounds(param);
    (b.error as i64, b.lowerBound, b.upperBound)
}

fn bounds_d(param: c_int) -> (i64, i32, i32) {
    let b = zstd::ZSTD_dParam_getBounds(param);
    (b.error as i64, b.lowerBound, b.upperBound)
}

#[test]
fn param_bounds_matrix() {
    // Reference values of the non-multithread build.
    for (id, err, lo, hi) in [
        (100, 0, -131_072, 22),
        (101, 0, 10, 31),
        (102, 0, 6, 30),
        (103, 0, 6, 30),
        (104, 0, 1, 30),
        (105, 0, 3, 7),
        (106, 0, 0, 131_072),
        (107, 0, 1, 9),
        (160, 0, 0, 2),
        (161, 0, 6, 30),
        (162, 0, 4, 4096),
        (163, 0, 1, 8),
        (164, 0, 0, 25),
        (200, 0, 0, 1),
        (201, 0, 0, 1),
        (202, 0, 0, 1),
        // The worker knobs collapse without ZSTD_MULTITHREAD.
        (400, 0, 0, 0),
        (401, 0, 0, 0),
        (402, 0, 0, 0),
        (500, 0, 0, 1),
        (1000, 0, 0, 1),
        (1001, 0, 0, 3),
        (1002, 0, 0, 2),
        (1004, 0, 0, i32::MAX),
        (1015, 0, 1024, 131_072),
        (1016, 0, 0, 2),
        (1017, 0, 0, 6),
        // Unknown ids, and 1003 which the reference retired.
        (99, 40, 0, 0),
        (1003, 40, 0, 0),
        (1018, 40, 0, 0),
    ] {
        assert_eq!(bounds_c(id), (-err, lo, hi), "c bounds {id}");
    }
    for (id, err, lo, hi) in [
        (100, 0, 10, 31),
        (1000, 0, 0, 1),
        (1001, 0, 0, 1),
        (1002, 0, 0, 1),
        (1003, 0, 0, 1),
        (1004, 0, 0, 1),
        (1005, 0, 1024, 131_072),
        (99, 40, 0, 0),
        (1006, 40, 0, 0),
    ] {
        assert_eq!(bounds_d(id), (-err, lo, hi), "d bounds {id}");
    }
}

#[test]
fn cparams_helpers_match_reference_rows() {
    let cp = zstd::ZSTD_getCParams(3, 0, 0);
    assert_eq!(
        (
            cp.windowLog,
            cp.chainLog,
            cp.hashLog,
            cp.searchLog,
            cp.minMatch,
            cp.targetLength
        ),
        (21, 16, 17, 1, 5, 0)
    );
    assert_eq!(cp.strategy, zstd::ZSTD_strategy::ZSTD_dfast);
    // The small-source rows downsize through the adjust chain.
    let cp = zstd::ZSTD_getCParams(3, 16 * 1024, 0);
    assert_eq!(cp.windowLog, 14);
    let cp = zstd::ZSTD_getCParams(3, 16 * 1024 + 1, 0);
    assert_eq!(
        (cp.windowLog, cp.chainLog, cp.hashLog, cp.searchLog),
        (15, 15, 16, 2)
    );
    // Negative levels ride row 0 with the acceleration target length.
    let cp = zstd::ZSTD_getCParams(-7, 0, 0);
    assert_eq!(
        (cp.windowLog, cp.targetLength, cp.strategy),
        (19, 7, zstd::ZSTD_strategy::ZSTD_fast)
    );
    let cp = zstd::ZSTD_getCParams(-131_072, 0, 0);
    assert_eq!(cp.targetLength, 131_072);
    let cp = zstd::ZSTD_getCParams(100, 0, 0);
    assert_eq!(
        (cp.windowLog, cp.strategy),
        (27, zstd::ZSTD_strategy::ZSTD_btultra2)
    );
    // getParams adds the default frame flags.
    let p = zstd::ZSTD_getParams(1, 1 << 20, 4096);
    assert_eq!(
        (
            p.fParams.contentSizeFlag,
            p.fParams.checksumFlag,
            p.fParams.noDictIDFlag
        ),
        (1, 0, 0)
    );
    assert_eq!(p.cParams.windowLog, 19);

    // adjustCParams clamps garbage into range; checkCParams rejects it.
    let wild = zstd::ZSTD_compressionParameters {
        windowLog: 45,
        chainLog: 3,
        hashLog: 77,
        searchLog: 0,
        minMatch: 1,
        targetLength: 999_999,
        strategy: zstd::ZSTD_strategy(12),
    };
    let r = zstd::ZSTD_checkCParams(wild);
    assert_eq!(error_code(r), 42); // parameter_outOfBound
    let adj = zstd::ZSTD_adjustCParams(wild, 1 << 17, 0);
    assert_eq!(
        (
            adj.windowLog,
            adj.chainLog,
            adj.hashLog,
            adj.searchLog,
            adj.minMatch,
            adj.targetLength,
            adj.strategy
        ),
        (17, 6, 18, 1, 3, 131_072, zstd::ZSTD_strategy::ZSTD_btultra2)
    );
    let row = zstd::ZSTD_getCParams(12, 0, 0);
    assert_eq!(zstd::ZSTD_checkCParams(row), 0);
    // srcSize 0 adjusts as unknown; a known size shrinks the window.
    let adj = zstd::ZSTD_adjustCParams(zstd::ZSTD_getCParams(19, 0, 0), 8192, 0);
    assert_eq!(adj.windowLog, 13);
}

#[test]
fn estimates_match_reference_numbers() {
    // Reference-object constants of the tracked build (see docs/dev/ffi.md).
    assert_eq!(zstd::ZSTD_estimateDCtxSize(), 95_976);
    assert_eq!(zstd::ZSTD_estimateCCtxSize(-1), 549_912);
    assert_eq!(zstd::ZSTD_estimateCCtxSize(1), 582_680);
    assert_eq!(zstd::ZSTD_estimateCCtxSize(3), 1_303_576);
    assert_eq!(zstd::ZSTD_estimateCCtxSize(19), 85_196_950);
    assert_eq!(zstd::ZSTD_estimateCCtxSize(22), 739_590_294);
    assert_eq!(
        zstd::ZSTD_estimateCCtxSize(100),
        zstd::ZSTD_estimateCCtxSize(22)
    );
    assert_eq!(zstd::ZSTD_estimateCStreamSize(1), 1_369_625);
    assert_eq!(zstd::ZSTD_estimateCStreamSize(22), 874_070_679);
    assert!(zstd::ZSTD_estimateCStreamSize(1) > zstd::ZSTD_estimateCCtxSize(1));
    let fast = zstd::ZSTD_compressionParameters {
        windowLog: 10,
        chainLog: 10,
        hashLog: 17,
        searchLog: 1,
        minMatch: 5,
        targetLength: 0,
        strategy: zstd::ZSTD_strategy::ZSTD_fast,
    };
    assert_eq!(zstd::ZSTD_estimateCCtxSize_usingCParams(fast), 553_752);
    let lazy2 = zstd::ZSTD_compressionParameters {
        windowLog: 21,
        chainLog: 21,
        hashLog: 22,
        searchLog: 5,
        minMatch: 3,
        targetLength: 16,
        strategy: zstd::ZSTD_strategy::ZSTD_lazy2,
    };
    assert_eq!(zstd::ZSTD_estimateCCtxSize_usingCParams(lazy2), 26_327_446);
    assert_eq!(
        zstd::ZSTD_estimateCStreamSize_usingCParams(lazy2),
        28_687_255
    );
    assert_eq!(zstd::ZSTD_estimateCDictSize(0, 3), 801_344);
    assert_eq!(zstd::ZSTD_estimateCDictSize(4096, 3), 117_312);
    assert_eq!(
        zstd::ZSTD_estimateCDictSize_advanced(4096, fast, zstd::DictLoadMethod::ByReference),
        543_296
    );
    assert_eq!(
        zstd::ZSTD_estimateCDictSize_advanced(4096, fast, zstd::DictLoadMethod::ByCopy),
        547_392
    );
    assert_eq!(
        zstd::ZSTD_estimateDDictSize(0, zstd::DictLoadMethod::ByReference),
        27_352
    );
    assert_eq!(
        zstd::ZSTD_estimateDDictSize(1000, zstd::DictLoadMethod::ByCopy),
        28_352
    );
    assert_eq!(zstd::ZSTD_estimateDStreamSize(0), 96_040);
    assert_eq!(zstd::ZSTD_estimateDStreamSize(131_072), 620_328);
    assert_eq!(zstd::ZSTD_sequenceBound(0), 2);
    assert_eq!(zstd::ZSTD_sequenceBound(131_072), 43_820);
    assert_eq!(
        zstd::ZSTD_decodingBufferSize_min(1 << 20, u64::MAX),
        (1 << 20) + 2 * 131_072 + 64
    );
    assert_eq!(zstd::ZSTD_decodingBufferSize_min(1 << 20, 100), 100);
    // LDM-heavy rows grow through the LDM tables.
    let ultra = zstd::ZSTD_compressionParameters {
        windowLog: 27,
        chainLog: 27,
        hashLog: 25,
        searchLog: 9,
        minMatch: 3,
        targetLength: 999,
        strategy: zstd::ZSTD_strategy::ZSTD_btultra2,
    };
    assert!(
        zstd::ZSTD_estimateCCtxSize_usingCParams(ultra)
            > zstd::ZSTD_estimateCCtxSize_usingCParams(fast)
    );
}

#[test]
fn frame_walk_entries() {
    let src: Vec<u8> = (0..70_000u32)
        .map(|i| (b'a' + (i % 23) as u8) + (i % 7 < 5) as u8 * 3)
        .collect();
    let mut cmp = vec![0u8; compress_bound(src.len())];
    let c = compress(&mut cmp, &src, 5);
    let frame = &cmp[..c];
    assert_eq!(
        unsafe { zstd::ZSTD_decompressBound(frame.as_ptr().cast(), c) },
        70_000
    );
    // Margin: header + block headers + one block of slack, structurally.
    let margin = unsafe { zstd::ZSTD_decompressionMargin(frame.as_ptr().cast(), c) };
    assert!(margin >= c && margin - c < 3 * 131_072 + 64);
    // fromFrame agrees with the size-driven estimate.
    let window = unsafe { zstd::ZSTD_getFrameContentSize(frame.as_ptr().cast(), c) } as usize;
    assert_eq!(
        unsafe { zstd::ZSTD_estimateDStreamSize_fromFrame(frame.as_ptr().cast(), c) },
        zstd::ZSTD_estimateDStreamSize(window)
    );
    // Error cells match the reference codes.
    assert_eq!(
        unsafe { zstd::ZSTD_decompressBound(core::ptr::null(), 0) },
        0
    );
    assert_eq!(
        unsafe { zstd::ZSTD_decompressBound(frame.as_ptr().cast(), 0) },
        0
    );
    let junk = [7u8; 32];
    assert_eq!(
        unsafe { zstd::ZSTD_decompressBound(junk.as_ptr().cast(), 32) },
        u64::MAX - 1
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_decompressionMargin(junk.as_ptr().cast(), 32) }),
        10
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_decompressionMargin(frame.as_ptr().cast(), c - 1) }),
        20
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_estimateDStreamSize_fromFrame(junk.as_ptr().cast(), 32) }),
        10
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_estimateDStreamSize_fromFrame(frame.as_ptr().cast(), 3) }),
        72
    );
}

#[test]
fn skippable_payload_roundtrip() {
    let payload = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    let mut out = [0u8; 32];
    let w = unsafe {
        zstd::ZSTD_writeSkippableFrame(
            out.as_mut_ptr().cast(),
            out.len(),
            payload.as_ptr().cast(),
            payload.len(),
            9,
        )
    };
    assert_eq!(w, 8 + payload.len());
    assert_eq!(&out[..4], &0x184d_2a59u32.to_le_bytes());
    assert_eq!(
        u32::from_le_bytes(out[4..8].try_into().unwrap()),
        payload.len() as u32
    );
    let mut back = [0u8; 32];
    let mut variant = 99u32;
    let r = unsafe {
        zstd::ZSTD_readSkippableFrame(
            back.as_mut_ptr().cast(),
            back.len(),
            &raw mut variant,
            out.as_ptr().cast(),
            w,
        )
    };
    assert_eq!(r, payload.len());
    assert_eq!(variant, 9);
    assert_eq!(&back[..payload.len()], &payload);
    // Variant and capacity bounds, and the non-skippable rejection.
    assert_eq!(
        error_code(unsafe {
            zstd::ZSTD_writeSkippableFrame(
                out.as_mut_ptr().cast(),
                out.len(),
                payload.as_ptr().cast(),
                payload.len(),
                16,
            )
        }),
        42
    );
    assert_eq!(
        error_code(unsafe {
            zstd::ZSTD_writeSkippableFrame(
                out.as_mut_ptr().cast(),
                8,
                payload.as_ptr().cast(),
                payload.len(),
                0,
            )
        }),
        70
    );
    assert_eq!(
        error_code(unsafe {
            zstd::ZSTD_readSkippableFrame(
                back.as_mut_ptr().cast(),
                back.len(),
                core::ptr::null_mut(),
                payload.as_ptr().cast(),
                payload.len(),
            )
        }),
        14
    );
    // A zstd frame answers frameParameter_unsupported, magic first.
    let src = vec![0x28u8, 0xb5, 0x2f, 0xfd, 0xa0, 0x70, 0x11, 0x01, 0, 0, 0, 0];
    assert_eq!(
        error_code(unsafe {
            zstd::ZSTD_readSkippableFrame(
                back.as_mut_ptr().cast(),
                back.len(),
                core::ptr::null_mut(),
                src.as_ptr().cast(),
                src.len(),
            )
        }),
        14
    );
    assert_eq!(
        unsafe { zstd::ZSTD_isSkippableFrame(out.as_ptr().cast(), w) },
        1
    );
    assert_eq!(
        unsafe { zstd::ZSTD_isSkippableFrame(src.as_ptr().cast(), src.len()) },
        0
    );
    assert_eq!(zstd::ZSTD_isDeterministicBuild(), 1);
}

#[test]
fn parameter_readback_and_block_size() {
    let cctx = zstd::ZSTD_createCCtx();
    let read = |param: c_int| -> (usize, i32) {
        let mut v = -7777;
        let r = unsafe { zstd::ZSTD_CCtx_getParameter(cctx, param, &raw mut v) };
        (r, v)
    };
    assert_eq!(read(100), (0, 3));
    assert_eq!(read(101), (0, 0));
    assert_eq!(read(102), (0, 0));
    assert_eq!(read(106), (0, 0));
    assert_eq!(read(107), (0, 0));
    assert_eq!(read(160), (0, 0));
    assert_eq!(read(200), (0, 1));
    assert_eq!(read(201), (0, 0));
    assert_eq!(read(202), (0, 1));
    assert_eq!(read(400), (0, 0));
    assert_eq!(error_code(read(401).0), 40);
    assert_eq!(error_code(read(12345).0), 40);
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 100, 9) };
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 101, 20) };
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 160, 1) };
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 200, 0) };
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 201, 1) };
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 202, 0) };
    assert_eq!(read(100), (0, 9));
    assert_eq!(read(101), (0, 20));
    assert_eq!(read(160), (0, 1));
    assert_eq!(read(200), (0, 0));
    assert_eq!(read(201), (0, 1));
    assert_eq!(read(202), (0, 0));
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 100, 0) };
    assert_eq!(read(100), (0, 3));
    unsafe { zstd::ZSTD_CCtx_reset(cctx, 3) };
    assert_eq!(read(101), (0, 0));

    // getBlockSize: 0 fresh, the applied frame's shape after compress2,
    // surviving a session reset.
    assert_eq!(unsafe { zstd::ZSTD_getBlockSize(cctx) }, 0);
    let data: Vec<u8> = (0..4096u32).map(|i| b'x' + (i % 9) as u8).collect();
    let mut cmp = vec![0u8; compress_bound(4096)];
    unsafe {
        zstd::ZSTD_compress2(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            data.as_ptr().cast(),
            4096,
        )
    };
    assert_eq!(unsafe { zstd::ZSTD_getBlockSize(cctx) }, 4096);
    unsafe { zstd::ZSTD_CCtx_reset(cctx, 1) };
    assert_eq!(unsafe { zstd::ZSTD_getBlockSize(cctx) }, 4096);
    unsafe { zstd::ZSTD_freeCCtx(cctx) };

    let dctx = zstd::ZSTD_createDCtx();
    let mut v = -7777;
    let r = unsafe { zstd::ZSTD_DCtx_getParameter(dctx, 100, &raw mut v) };
    assert_eq!((r, v), (0, 27));
    unsafe { zstd::ZSTD_DCtx_setParameter(dctx, 100, 24) };
    let r = unsafe { zstd::ZSTD_DCtx_getParameter(dctx, 100, &raw mut v) };
    assert_eq!((r, v), (0, 24));
    let r = unsafe { zstd::ZSTD_DCtx_getParameter(dctx, 1000, &raw mut v) };
    assert_eq!((r, v), (0, 0));
    let r = unsafe { zstd::ZSTD_DCtx_getParameter(dctx, 1006, &raw mut v) };
    assert_eq!(error_code(r), 40);
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

/// `ZSTD_c_srcSizeHint` stores, reads back, clears and refuses out-of-range
/// values; a hint set on the streaming path stays a row-sizing hint, so the
/// frame still decodes and (with content size on but no pledge) keeps its
/// header free of a declared size.
#[test]
fn src_size_hint_roundtrip() {
    let cctx = zstd::ZSTD_createCCtx();
    assert!(!cctx.is_null());
    let read = |param: c_int| -> (usize, i32) {
        let mut v = -7777;
        let r = unsafe { zstd::ZSTD_CCtx_getParameter(cctx, param, &raw mut v) };
        (r, v)
    };
    assert_eq!(read(1004), (0, 0));
    assert_eq!(500_000, set_param(cctx, 1004, 500_000));
    assert_eq!(read(1004), (0, 500_000));
    assert!(is_error(set_raw(cctx, 1004, -1)));
    assert_eq!(read(1004), (0, 500_000));
    assert_eq!(0, set_param(cctx, 1004, 0));
    assert_eq!(read(1004), (0, 0));

    let payload = shapes().pop().expect("shapes");
    assert_eq!(
        payload.len(),
        set_param(cctx, 1004, payload.len() as c_int) as usize
    );
    let frame = stream_compress_ctx(cctx, &payload, 64 * 1024);
    unsafe { zstd::ZSTD_freeCCtx(cctx) };

    let mut out = vec![0u8; payload.len() + 1];
    let written = decompress(&mut out, &frame);
    assert!(!is_error(written));
    assert_eq!(&out[..written], &payload[..]);
}

/// setParameter without the success contract: the raw return for negative
/// srcSizeHint must be an error, not an applied value.
fn set_raw(cctx: *mut zstd::ZSTD_CCtx, param: c_int, value: c_int) -> usize {
    unsafe { zstd::ZSTD_CCtx_setParameter(cctx, param, value) }
}

#[test]
fn prefix_family_roundtrip_and_single_use() {
    let buf: Vec<u8> = (0..(1u32 << 19))
        .map(|i| b'a' + (i % 23) as u8 + (i % 11 < 7) as u8 * 5)
        .collect();
    let (prefix, tail) = buf.split_at(1 << 18);
    let cap = compress_bound(tail.len());
    let mut cmp = vec![0u8; cap * 2];
    let mut out = vec![0u8; 1 << 18];

    let cctx = zstd::ZSTD_createCCtx();
    unsafe { zstd::ZSTD_CCtx_refPrefix(cctx, prefix.as_ptr().cast(), prefix.len()) };
    let c1 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            tail.as_ptr().cast(),
            tail.len(),
        )
    };
    assert!(!is_error(c1));
    // The prefix is single-use: the next frame matches a fresh-context
    // compression byte for byte.
    let c2 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            cmp[c1..].as_mut_ptr().cast(),
            cmp.len() - c1,
            tail.as_ptr().cast(),
            tail.len(),
        )
    };
    let mut fresh = vec![0u8; cap];
    let c2_plain = unsafe {
        zstd::ZSTD_CCtx_reset(cctx, 3);
        zstd::ZSTD_compress2(
            cctx,
            fresh.as_mut_ptr().cast(),
            fresh.len(),
            tail.as_ptr().cast(),
            tail.len(),
        )
    };
    assert_eq!(c2, c2_plain);
    assert_eq!(&cmp[c1..c1 + c2], &fresh[..c2]);

    let dctx = zstd::ZSTD_createDCtx();
    unsafe { zstd::ZSTD_DCtx_refPrefix(dctx, prefix.as_ptr().cast(), prefix.len()) };
    let d = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            cmp.as_ptr().cast(),
            c1,
        )
    };
    assert_eq!(d, tail.len());
    assert_eq!(&out[..tail.len()], tail);
    // The decode prefix is use_once: the same frame fails a second read.
    let d = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            cmp.as_ptr().cast(),
            c1,
        )
    };
    assert!(is_error(d), "use_once prefix decoded twice");
    // The plain second frame decodes without any prefix.
    let d = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            cmp[c1..].as_ptr().cast(),
            c2,
        )
    };
    assert_eq!(d, tail.len());

    // refPrefix mid-frame is stage_wrong.
    unsafe { zstd::ZSTD_CCtx_reset(cctx, 3) };
    let mut obuf = vec![0u8; cap];
    let mut ein = zstd::ZSTD_inBuffer {
        src: tail.as_ptr().cast(),
        size: tail.len(),
        pos: 0,
    };
    let mut eout = zstd::ZSTD_outBuffer {
        dst: obuf.as_mut_ptr().cast(),
        size: obuf.len(),
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut eout, &raw mut ein, 0) };
    let r = unsafe { zstd::ZSTD_CCtx_refPrefix(cctx, prefix.as_ptr().cast(), 4096) };
    assert_eq!(error_code(r), 60); // stage_wrong

    // loadDictionary_advanced content types.
    unsafe { zstd::ZSTD_CCtx_reset(cctx, 3) };
    unsafe {
        zstd::ZSTD_CCtx_loadDictionary_advanced(
            cctx,
            tail.as_ptr().cast(),
            4096,
            zstd::DictLoadMethod::ByCopy,
            zstd::DictContentType::FullDict,
        )
    };
    let r = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            out.as_mut_ptr().cast(),
            out.len(),
            tail.as_ptr().cast(),
            1000,
        )
    };
    assert_eq!(error_code(r), 30); // dictionary_corrupted (lazy, at the frame)
    unsafe { zstd::ZSTD_CCtx_reset(cctx, 3) };
    let r = unsafe { zstd::ZSTD_CCtx_loadDictionary_byReference(cctx, tail.as_ptr().cast(), 4096) };
    assert_eq!(r, 0);

    // refDDict attach and clear.
    let ddict = unsafe { zstd::ZSTD_createDDict(prefix.as_ptr().cast(), prefix.len()) };
    unsafe { zstd::ZSTD_DCtx_reset(dctx, 3) };
    let r = unsafe { zstd::ZSTD_DCtx_refDDict(dctx, ddict) };
    assert_eq!(r, 0);
    let d = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            cmp.as_ptr().cast(),
            c1,
        )
    };
    assert_eq!(d, tail.len());
    assert_eq!(
        unsafe { zstd::ZSTD_DCtx_refDDict(dctx, core::ptr::null()) },
        0
    );
    unsafe { zstd::ZSTD_freeDDict(ddict) };

    // A prefix attached at a frame boundary applies to the NEXT frame of a
    // live stream (the generation re-arm): frame A decodes plain, then the
    // prefix is attached before frame B, which needs it.
    let a_plain = {
        let mut abuf = vec![0u8; cap];
        let n = compress(&mut abuf, tail, 3);
        abuf.truncate(n);
        abuf
    };
    unsafe { zstd::ZSTD_DCtx_reset(dctx, 3) };
    let mut dout = zstd::ZSTD_outBuffer {
        dst: out.as_mut_ptr().cast(),
        size: out.len(),
        pos: 0,
    };
    // Frame A completes with a 0 return (fed alone: one call would stage
    // through into frame B).
    let mut din = zstd::ZSTD_inBuffer {
        src: a_plain.as_ptr().cast(),
        size: a_plain.len(),
        pos: 0,
    };
    loop {
        let h = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut dout, &raw mut din) };
        assert!(!is_error(h), "{}", error_name(h));
        if h == 0 {
            break;
        }
    }
    assert_eq!(dout.pos, tail.len());
    // ...then the prefix attaches between frames and frame B decodes with
    // it (no re-arm would leave B undecodable).
    assert_eq!(
        unsafe { zstd::ZSTD_DCtx_refPrefix(dctx, prefix.as_ptr().cast(), prefix.len()) },
        0
    );
    dout.pos = 0;
    let mut din_b = zstd::ZSTD_inBuffer {
        src: cmp.as_ptr().cast(),
        size: c1,
        pos: 0,
    };
    loop {
        let h = unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut dout, &raw mut din_b) };
        assert!(!is_error(h), "{}", error_name(h));
        if h == 0 {
            break;
        }
    }
    assert_eq!(dout.pos, tail.len());
    assert_eq!(&out[..tail.len()], tail);

    unsafe { zstd::ZSTD_freeCCtx(cctx) };
    unsafe { zstd::ZSTD_freeDCtx(dctx) };
}

// Round 92 streaming-transcript pins: the frames are the reference
// library's own compressed output, so every cell is the reference's exact
// call-by-call (ret, input.pos, output.pos, error-code) record for one
// input chunking and output capacity. The same record, over the whole
// shape matrix, is byte-diffed against libzstd by the C harness.

/// 4096-byte corpus slice, one-shot level 5 with checksum.
const T_F_CK: &[u8] = &[
    0x28, 0xb5, 0x2f, 0xfd, 0x64, 0x00, 0x0f, 0xe5, 0x36, 0x00, 0xfa, 0x6f, 0xdc, 0x1a, 0x35, 0x20,
    0x22, 0xeb, 0x43, 0xa1, 0x24, 0x1b, 0xb5, 0x00, 0x12, 0x00, 0x8b, 0x3b, 0x79, 0xe9, 0x3a, 0x8b,
    0x35, 0x64, 0x0c, 0x2f, 0xcd, 0x07, 0xcc, 0xf5, 0x10, 0x25, 0xbb, 0xc9, 0x6e, 0xb2, 0x9b, 0xec,
    0x26, 0xbb, 0x59, 0xcb, 0x55, 0xf0, 0xdb, 0x03, 0x84, 0xec, 0x41, 0xe8, 0xff, 0x6b, 0x04, 0x61,
    0xd6, 0x07, 0x45, 0x01, 0x9a, 0x01, 0x9f, 0x01, 0xa2, 0x01, 0x36, 0xa1, 0xc8, 0x37, 0x4d, 0xeb,
    0x8f, 0xde, 0xe1, 0x6e, 0x25, 0xe2, 0x68, 0xa3, 0xca, 0xa1, 0x4d, 0xe7, 0x03, 0x62, 0x86, 0x39,
    0xb0, 0x46, 0xc2, 0xf0, 0x8a, 0x82, 0xea, 0x2b, 0xb5, 0xdb, 0xb8, 0xe4, 0xc3, 0x04, 0xee, 0x39,
    0x07, 0x30, 0x94, 0x42, 0x4a, 0xc2, 0x4c, 0x5e, 0x45, 0xcb, 0x12, 0xc6, 0x56, 0x17, 0x95, 0x3b,
    0x65, 0x27, 0x1d, 0x43, 0x69, 0x93, 0x04, 0xf4, 0x8d, 0x03, 0xec, 0x55, 0xeb, 0xdd, 0xc4, 0x7f,
    0x36, 0x00, 0x70, 0xc4, 0xcd, 0x58, 0x84, 0x14, 0x95, 0x0d, 0x50, 0x9f, 0xe5, 0xcc, 0x77, 0x56,
    0x16, 0xc8, 0x19, 0xaf, 0x67, 0xd5, 0x1b, 0xfc, 0xb8, 0x61, 0x7c, 0xf8, 0x7a, 0x22, 0xee, 0xb2,
    0x3d, 0x78, 0x10, 0x93, 0x54, 0x8e, 0xca, 0xeb, 0xe6, 0x64, 0xe8, 0xd6, 0xfa, 0xe6, 0xb7, 0xb7,
    0x99, 0x42, 0xeb, 0xe1, 0x5b, 0x38, 0xb2, 0xe7, 0x03, 0x60, 0x63, 0xbd, 0xaf, 0x9d, 0x82, 0xdf,
    0xd2, 0x10, 0xc7, 0x90, 0x14, 0x73, 0x41, 0xd5, 0x18, 0x53, 0x5f, 0xcb, 0xe7, 0xd9, 0x0f, 0x7b,
    0x24, 0x83, 0x4f, 0xba, 0xac, 0x21, 0xf9, 0xdc, 0xa2, 0x3d, 0x3e, 0x84, 0xba, 0x9b, 0xd3, 0x09,
    0xec, 0x9b, 0xa5, 0x29, 0x04, 0xe5, 0x5a, 0xde, 0xc8, 0x1a, 0x16, 0xd7, 0x68, 0x82, 0x9d, 0x3d,
    0x44, 0x0b, 0xe0, 0x6c, 0x7b, 0x32, 0x3d, 0xd1, 0x98, 0x6d, 0x25, 0xc3, 0xfb, 0xe9, 0xe2, 0x2f,
    0x33, 0x80, 0x67, 0xe9, 0x63, 0xa7, 0x08, 0x6a, 0x0a, 0x1a, 0x7a, 0xd2, 0x9e, 0x19, 0x8d, 0x23,
    0xdb, 0xc7, 0x93, 0x8f, 0x82, 0xd5, 0x3f, 0x0b, 0x17, 0x81, 0xec, 0xd3, 0x05, 0xde, 0x7c, 0x34,
    0xcc, 0x95, 0x96, 0x0e, 0x3e, 0xc9, 0x2d, 0x71, 0xd9, 0x09, 0x8a, 0xd5, 0x2e, 0xcb, 0xfe, 0x75,
    0x82, 0x9e, 0x12, 0x6b, 0x69, 0x94, 0xe8, 0xc9, 0xc2, 0x6c, 0x1b, 0xcd, 0x0b, 0xa7, 0xfd, 0x28,
    0x9c, 0xf0, 0xbd, 0xc5, 0x58, 0x84, 0x9d, 0xda, 0xc1, 0xd7, 0x99, 0xd4, 0x66, 0x7d, 0x8b, 0xa5,
    0x51, 0xc5, 0x1b, 0x35, 0xd5, 0x3c, 0x16, 0xb7, 0x82, 0x93, 0xcf, 0x86, 0xf2, 0x36, 0x84, 0x02,
    0x5f, 0x92, 0x48, 0x8f, 0x7c, 0xe6, 0x08, 0xf8, 0x64, 0x40, 0x7a, 0x56, 0x2b, 0xab, 0x1d, 0xae,
    0x93, 0x6e, 0x6a, 0xb9, 0x0e, 0xfb, 0xbb, 0x30, 0x3b, 0xf3, 0xee, 0x3d, 0x44, 0xf8, 0x3f, 0x50,
    0xc4, 0xa5, 0x64, 0xc5, 0x77, 0x70, 0xa8, 0x54, 0x52, 0xba, 0x06, 0xb9, 0x99, 0xcb, 0x24, 0x6b,
    0x19, 0x80, 0x87, 0x90, 0xa6, 0x8e, 0x83, 0x74, 0xcb, 0x24, 0xfa, 0x3d, 0xbf, 0xeb, 0x8e, 0x21,
    0x6e, 0xbb, 0xa6, 0xe7, 0x1b, 0x96, 0xf0, 0xeb, 0xb6, 0xec, 0x91, 0xce, 0xf4, 0xf7, 0x7b, 0xfe,
    0xeb, 0x50, 0x8e, 0xdf, 0x76, 0x3d, 0xc9, 0x43, 0x8e, 0xe1, 0xd7, 0xb5, 0x52, 0xb1, 0xaa, 0xe9,
    0xef, 0x93, 0x99, 0xb3, 0xeb, 0x39, 0x7e, 0x17, 0xf0, 0xa3, 0x67, 0x39, 0x86, 0xab, 0x20, 0xb6,
    0xec, 0xaa, 0xa6, 0x01, 0x51, 0xee, 0x58, 0x14, 0x7f, 0x95, 0x71, 0x63, 0xf9, 0xb0, 0x02, 0x12,
    0x29, 0xdd, 0x89, 0x1c, 0x6c, 0x52, 0x5e, 0xa3, 0x60, 0xd5, 0xbd, 0xec, 0x1b, 0x12, 0xd0, 0x13,
    0x58, 0xb4, 0x60, 0xa2, 0xbd, 0xd8, 0x9f, 0x0d, 0x66, 0xe9, 0xbd, 0xf3, 0x7e, 0x40, 0x3a, 0x0e,
    0x62, 0x8d, 0xf1, 0xc0, 0x2a, 0x95, 0x58, 0xcf, 0x01, 0xcc, 0x70, 0x85, 0x58, 0x7c, 0x91, 0x1f,
    0x10, 0xa7, 0x4e, 0x03, 0x74, 0x3d, 0x17, 0xf8, 0x1d, 0x32, 0x6f, 0xce, 0x03, 0x70, 0xe1, 0x9a,
    0xf4, 0x2d, 0xca, 0x2f, 0xfd, 0xe4, 0xa3, 0xbd, 0x95, 0xc9, 0xd3, 0x3e, 0x04, 0xa6, 0xd7, 0xb5,
    0xfd, 0xc3, 0xd1, 0x6b, 0xce, 0xb0, 0xf9, 0xb4, 0xb7, 0x2c, 0xfe, 0xf5, 0xbe, 0xf0, 0x23, 0xcf,
    0x38, 0x4c, 0xa1, 0x5a, 0xb5, 0x44, 0x87, 0xda, 0x99, 0xf9, 0x3c, 0x61, 0xd1, 0x08, 0xe2, 0x2d,
    0x5c, 0xd6, 0x94, 0x76, 0xdc, 0x37, 0x0c, 0xfc, 0x68, 0xe3, 0x2d, 0xa1, 0x10, 0xce, 0x4a, 0x4c,
    0x2b, 0xd9, 0x72, 0x40, 0x4f, 0xe4, 0x74, 0x5d, 0x07, 0xf5, 0x76, 0x23, 0x37, 0xf4, 0xec, 0xd7,
    0x76, 0x11, 0xd2, 0xfb, 0x83, 0xb6, 0xa3, 0xa1, 0x57, 0xc5, 0xe3, 0x5f, 0x19, 0x87, 0x23, 0x91,
    0xc5, 0x64, 0x3c, 0xa8, 0x4f, 0x7b, 0x74, 0xe8, 0x8d, 0xf9, 0x8d, 0x0f, 0x2b, 0xd9, 0xd8, 0x86,
    0xac, 0x76, 0x7c, 0xe1, 0x42, 0x11, 0xf3, 0x5f, 0x19, 0xb7, 0xd7, 0x17, 0x18, 0x6c, 0x30, 0x8d,
    0xce, 0xc8, 0xfb, 0x30, 0x65, 0xda, 0x71, 0x9d, 0xc3, 0xef, 0x9d, 0x2f, 0xe8, 0xdc, 0x4a, 0x5b,
    0x85, 0xed, 0x87, 0x18, 0xb1, 0xab, 0x20, 0x5f, 0xcd, 0xbb, 0xff, 0x90, 0x0e, 0x3c, 0x40, 0x84,
    0xf8, 0x29, 0x8f, 0x4a, 0xe7, 0xe9, 0xed, 0xd8, 0xbc, 0xe0, 0x67, 0xf7, 0x20, 0xf1, 0x8c, 0x39,
    0x6a, 0x2e, 0x31, 0xae, 0x62, 0xa1, 0x9f, 0x25, 0xbe, 0x21, 0x7d, 0xc0, 0x5f, 0x4a, 0x69, 0x21,
    0x97, 0x1c, 0xaf, 0x90, 0x9c, 0x47, 0xce, 0x4a, 0xb5, 0x4f, 0xc9, 0x43, 0xfb, 0xf7, 0x53, 0x5b,
    0x4f, 0x34, 0xc6, 0x96, 0xd2, 0xf3, 0x3e, 0xc2, 0xf9, 0x1f, 0xcc, 0xe1, 0x70, 0x75, 0xe2, 0x34,
    0x37, 0xaa, 0x1b, 0xa2, 0xce, 0xb7, 0x34, 0x73, 0xb6, 0xac, 0x17, 0x39, 0x1e, 0xc2, 0x59, 0xed,
    0xf7, 0xbb, 0x81, 0xfe, 0xfc, 0xe8, 0x85, 0x7b, 0x05, 0x14, 0xa6, 0x03, 0xa7, 0x54, 0x14, 0x72,
    0x35, 0x57, 0x32, 0xdb, 0xb7, 0xea, 0x8c, 0x3b, 0x95, 0x3c, 0xb4, 0xda, 0xd4, 0x9a, 0xe9, 0xfb,
    0xb9, 0x15, 0x76, 0x9d, 0xba, 0xd7, 0xb1, 0xcc, 0xbf, 0xa3, 0x0b, 0xa7, 0xe4, 0x13, 0x6f, 0xf9,
    0xa0, 0x46, 0x4d, 0xd1, 0x8b, 0xe2, 0xe6, 0x31, 0x35, 0xd8, 0x94, 0x8e, 0x2f, 0xf2, 0xa6, 0x5e,
    0x12, 0x74, 0xcd, 0x74, 0xf8, 0x17, 0xd6, 0xdb, 0x0e, 0x0b, 0x3b, 0x61, 0x49, 0xef, 0x8a, 0xe4,
    0x78, 0x87, 0xf2, 0xec, 0xae, 0x2f, 0xa0, 0x7b, 0x1b, 0x10, 0x1a, 0x85, 0x66, 0x8b, 0x25, 0xd8,
    0x6f, 0x1a, 0x06, 0x3d, 0x19, 0x43, 0x7b, 0x93, 0xf2, 0xb5, 0x7f, 0x41, 0x3a, 0x1c, 0x8b, 0x60,
    0x7c, 0xc1, 0x49, 0x25, 0xda, 0xd4, 0x0f, 0xcf, 0xe6, 0x2f, 0x25, 0x36, 0x46, 0x1b, 0x0f, 0xa7,
    0xa1, 0xb6, 0x6a, 0xe2, 0x7a, 0x5a, 0xf9, 0x86, 0x9a, 0xf7, 0x56, 0x1f, 0x4c, 0xa1, 0x33, 0x4d,
    0x20, 0x95, 0x47, 0x2e, 0xca, 0x8b, 0x45, 0xeb, 0x25, 0xbb, 0x3b, 0xb0, 0x40, 0x07, 0xd2, 0x6a,
    0xa7, 0xd4, 0xfa, 0x17, 0x52, 0xf6, 0x08, 0xcc, 0xb7, 0x32, 0xcb, 0xdf, 0x95, 0x89, 0x2b, 0xe6,
    0x71, 0x1d, 0x98, 0x9a, 0x49, 0x48, 0x47, 0xc2, 0x9b, 0x95, 0x8c, 0xd8, 0x43, 0x33, 0xbe, 0xff,
    0xeb, 0x44, 0x34, 0xb7, 0xc9, 0xd0, 0x9f, 0x11, 0xe4, 0xf6, 0x44, 0x84, 0xbb, 0xf2, 0x52, 0x25,
    0xaf, 0xdc, 0xcb, 0x80, 0x4c, 0xc8, 0xc6, 0x3a, 0x46, 0xdf, 0x35, 0x99, 0xd0, 0x55, 0x89, 0xed,
    0x1b, 0x5c, 0x0f, 0xdf, 0xb0, 0x31, 0x04, 0x7a, 0xc5, 0x24, 0xfd, 0x4a, 0x44, 0x70, 0xfa, 0x32,
    0x66, 0xc3, 0xa0, 0x52, 0xb1, 0xa1, 0x7b, 0x29, 0xcd, 0x29, 0x26, 0xbb, 0xb5, 0x80, 0x3f, 0xc4,
    0x55, 0x5b, 0x78, 0x72, 0x89, 0xce, 0x7c, 0x49, 0x0a, 0x37, 0x54, 0x26, 0xdc, 0x5b, 0x49, 0xd1,
    0xfe, 0xfc, 0xac, 0x85, 0xdc, 0x58, 0xb4, 0x0e, 0x80, 0xdc, 0xdd, 0x30, 0xd2, 0x04, 0xc8, 0x5a,
    0x0f, 0xd0, 0x7e, 0xd2, 0x86, 0x5d, 0xe1, 0x7f, 0x3f, 0xbb, 0xfc, 0x6a, 0x55, 0x70, 0xdf, 0x47,
    0xec, 0x07, 0xa6, 0x6e, 0xe1, 0xba, 0x93, 0xa6, 0x59, 0x8b, 0x93, 0x4d, 0x89, 0x78, 0x1c, 0x86,
    0x6a, 0x26, 0x4c, 0x77, 0x82, 0xa1, 0xcf, 0x36, 0x76, 0xfb, 0x3d, 0x81, 0x15, 0x93, 0xa4, 0x57,
    0x55, 0x79, 0x1f, 0x1e, 0xd9, 0x91, 0x6f, 0x65, 0xf1, 0xf6, 0x33, 0x00, 0x34, 0x0c, 0xa3, 0xdd,
    0xb2, 0xd4, 0xa7, 0x6b, 0x6c, 0x13, 0xf7, 0xdb, 0xa9, 0xff, 0x32, 0x10, 0xf1, 0x2f, 0x3d, 0xe2,
    0x2a, 0x3d, 0x35, 0x70, 0x8a, 0x8e, 0xe4, 0x37, 0xcf, 0x39, 0x64, 0xd7, 0xc4, 0xf8, 0x38, 0x68,
    0x75, 0x19, 0x0b, 0xae, 0x63, 0x1f, 0xdf, 0x0d, 0xc6, 0x1d, 0xc6, 0x04, 0x2b, 0x4d, 0xa6, 0x4a,
    0x28, 0xf3, 0x13, 0x4e, 0xb2, 0x1a, 0xe0, 0xfa, 0x67, 0x6f, 0x5f, 0x01, 0xd1, 0x5c, 0x6c, 0xbb,
    0x8b, 0xe9, 0x8f, 0xf0, 0xec, 0x02, 0x0d, 0xde, 0xb0, 0x11, 0x7f, 0x12, 0x23, 0x5c, 0x4d, 0x64,
    0x8c, 0x81, 0x49, 0x85, 0xd2, 0xa3, 0x6f, 0xda, 0x98, 0xa1, 0x9b, 0x6c, 0x93, 0x18, 0xfc, 0x20,
    0x43, 0x75, 0x8d, 0x22, 0x2e, 0x13, 0x49, 0xdf, 0x66, 0x70, 0x17, 0x71, 0x02, 0x53, 0x5e, 0xa5,
    0x96, 0x80, 0xb9, 0x00, 0x11, 0x72, 0x9e, 0x97, 0xd5, 0xd0, 0x87, 0x9d, 0x90, 0x92, 0x0e, 0x52,
    0xa6, 0xb5, 0x22, 0xa5, 0x4f, 0xfb, 0x61, 0x7b, 0x7d, 0xbe, 0x46, 0x52, 0xfe, 0xc7, 0x34, 0xf8,
    0x1b, 0x02, 0xb1, 0x9e, 0x0e, 0xf5, 0x70, 0x49, 0x6f, 0x23, 0x68, 0x5e, 0x9b, 0x63, 0x75, 0x2e,
    0x7c, 0x92, 0x65, 0xed, 0x25, 0x2a, 0x52, 0xa0, 0xbf, 0xe4, 0xc1, 0x3d, 0x35, 0x08, 0x17, 0x79,
    0x49, 0xa5, 0x88, 0x72, 0x30, 0xad, 0xdc, 0xc5, 0x68, 0xc5, 0xf3, 0x76, 0xaf, 0x2c, 0x1a, 0x08,
    0x59, 0x4b, 0xc7, 0xa1, 0xc7, 0x54, 0x62, 0x9b, 0x4d, 0xbe, 0x40, 0xa2, 0x3f, 0x88, 0x24, 0x38,
    0x8c, 0xc7, 0xb8, 0x07, 0x9b, 0xda, 0xa8, 0xa9, 0x97, 0x88, 0x9b, 0xf9, 0x32, 0x36, 0x0a, 0x0b,
    0xfe, 0x4e, 0xb2, 0xc6, 0xb1, 0xe7, 0x26, 0x90, 0xf3, 0x6f, 0x0d, 0x37, 0x61, 0x27, 0xdc, 0xe1,
    0x2c, 0x95, 0x82, 0x93, 0x6b, 0xfd, 0xc9, 0x95, 0x2e, 0x56, 0xbc, 0x76, 0x5f, 0x52, 0x44, 0x43,
    0x81, 0xb5, 0x75, 0xd0, 0xf4, 0x7f, 0x85, 0x6c, 0x33, 0x90, 0xaf, 0x82, 0xaf, 0x7f, 0x0b, 0x0b,
    0x6f, 0xfb, 0xe3, 0x54, 0x4f, 0xf5, 0xec, 0xd3, 0x01, 0x17, 0xe7, 0x14, 0x08, 0x58, 0x1a, 0x75,
    0xbc, 0x9e, 0x38, 0x35, 0xd3, 0x97, 0x2b, 0x47, 0xc2, 0x67, 0xdf, 0xee, 0xa3, 0x3f, 0x18, 0xcb,
    0x41, 0xfa, 0x29, 0x95, 0x63, 0x31, 0xca, 0x76, 0xae, 0x56, 0x44, 0xcc, 0xbd, 0xe8, 0x91, 0x6e,
    0x32, 0xd6, 0x02, 0x1a, 0xf6, 0x7c, 0x45, 0xf6, 0x98, 0xa8, 0x37, 0x8d, 0xdb, 0xaf, 0x19, 0x08,
    0x2f, 0xa0, 0x14, 0xeb, 0x40, 0xa1, 0x4e, 0x71, 0xd1, 0xe7, 0x10, 0xce, 0x21, 0xc4, 0x58, 0x2e,
    0x9e, 0xbc, 0x90, 0xc0, 0xfa, 0xcd, 0x5d, 0xb4, 0x2c, 0x3f, 0x2c, 0xbf, 0x87, 0x68, 0xc2, 0xd1,
    0xb8, 0xd4, 0xef, 0x93, 0x43, 0x6d, 0x19, 0x97, 0xb3, 0x56, 0x46, 0xd8, 0xa1, 0x7e, 0xd0, 0x57,
    0x8a, 0xad, 0x15, 0x5e, 0xcf, 0xe6, 0xcb, 0x0e, 0x3c, 0xf3, 0xa6, 0x6b, 0x7e, 0xac, 0x33, 0xf8,
    0x55, 0x66, 0x4c, 0x55, 0xa4, 0xc2, 0x5d, 0xfa, 0x5a, 0x97, 0xb9, 0xd0, 0x93, 0x35, 0x83, 0xe4,
    0x79, 0x3b, 0xf5, 0x1e, 0x97, 0xdb, 0x20, 0xd2, 0xdf, 0xd1, 0xde, 0x51, 0x3c, 0xe0, 0x09, 0x82,
    0xa9, 0x16, 0x8f, 0x1c, 0xaa, 0x46, 0x3e, 0x3a, 0x5c, 0xd1, 0xe8, 0x7b, 0x4e, 0x86, 0x66, 0xec,
    0x6c, 0xc9, 0xe4, 0x7a, 0xa2, 0x24, 0xfb, 0x6d, 0xc0, 0x0b, 0x63, 0xea, 0x8f, 0x32, 0x84, 0x0b,
    0x70, 0x8b, 0x7f, 0x28, 0xf5, 0x33, 0x51, 0xa7, 0xe2, 0x33, 0x57, 0x09, 0xc3, 0x42, 0xd5, 0x78,
    0x10, 0x5c, 0xb5, 0x99, 0x31, 0x17, 0xcd, 0xca, 0x47, 0xb2, 0xe7, 0x1e, 0xe3, 0x84, 0xb7, 0xf4,
    0xe9, 0x13, 0x40, 0x39, 0xa5, 0xa1, 0xfc, 0xe6, 0x62, 0xfd, 0x3a, 0xda, 0x19, 0xbf, 0xd0, 0x50,
    0x26, 0x5a, 0x08, 0x6d, 0x7a, 0x49, 0xd9, 0x46, 0x0c, 0xf1, 0xee, 0x58, 0xfb, 0x63, 0xf4, 0xc0,
    0x73, 0x7c, 0xc6, 0xed, 0xa3, 0x5a, 0x46, 0xa8, 0x47, 0xda, 0xcd, 0x7e, 0x9b, 0x6c, 0x57, 0x1e,
    0x9e, 0xd1, 0x4c, 0x6d, 0x39, 0xe9, 0x6e, 0x88, 0xfa, 0x4d, 0x04, 0xdd, 0x44, 0x24, 0x61, 0xbc,
    0xcf, 0xb4, 0x8f, 0x91, 0x27, 0xbe, 0x91, 0x0b, 0x38, 0xae, 0x4e, 0x9f, 0xfb, 0x1d, 0x42, 0x9a,
    0x05, 0x81, 0xd6, 0xce, 0x2f, 0x82, 0x3f, 0xa8, 0x12, 0x48, 0xf0, 0xd7, 0xff, 0x3b, 0xe2, 0xdf,
    0x0d, 0x12, 0xc0, 0x7f, 0x91, 0xd4, 0x42, 0x11, 0x01, 0xc0, 0x5a, 0x3e, 0x88, 0x51, 0x7c, 0x76,
    0xc6, 0x93, 0x81, 0x24, 0x5b, 0xad, 0x8b, 0xc4, 0xfc, 0xca,
];

/// the same slice without checksum.
const T_F_NC: &[u8] = &[
    0x28, 0xb5, 0x2f, 0xfd, 0x60, 0x00, 0x0f, 0xe5, 0x36, 0x00, 0xfa, 0x6f, 0xdc, 0x1a, 0x35, 0x20,
    0x22, 0xeb, 0x43, 0xa1, 0x24, 0x1b, 0xb5, 0x00, 0x12, 0x00, 0x8b, 0x3b, 0x79, 0xe9, 0x3a, 0x8b,
    0x35, 0x64, 0x0c, 0x2f, 0xcd, 0x07, 0xcc, 0xf5, 0x10, 0x25, 0xbb, 0xc9, 0x6e, 0xb2, 0x9b, 0xec,
    0x26, 0xbb, 0x59, 0xcb, 0x55, 0xf0, 0xdb, 0x03, 0x84, 0xec, 0x41, 0xe8, 0xff, 0x6b, 0x04, 0x61,
    0xd6, 0x07, 0x45, 0x01, 0x9a, 0x01, 0x9f, 0x01, 0xa2, 0x01, 0x36, 0xa1, 0xc8, 0x37, 0x4d, 0xeb,
    0x8f, 0xde, 0xe1, 0x6e, 0x25, 0xe2, 0x68, 0xa3, 0xca, 0xa1, 0x4d, 0xe7, 0x03, 0x62, 0x86, 0x39,
    0xb0, 0x46, 0xc2, 0xf0, 0x8a, 0x82, 0xea, 0x2b, 0xb5, 0xdb, 0xb8, 0xe4, 0xc3, 0x04, 0xee, 0x39,
    0x07, 0x30, 0x94, 0x42, 0x4a, 0xc2, 0x4c, 0x5e, 0x45, 0xcb, 0x12, 0xc6, 0x56, 0x17, 0x95, 0x3b,
    0x65, 0x27, 0x1d, 0x43, 0x69, 0x93, 0x04, 0xf4, 0x8d, 0x03, 0xec, 0x55, 0xeb, 0xdd, 0xc4, 0x7f,
    0x36, 0x00, 0x70, 0xc4, 0xcd, 0x58, 0x84, 0x14, 0x95, 0x0d, 0x50, 0x9f, 0xe5, 0xcc, 0x77, 0x56,
    0x16, 0xc8, 0x19, 0xaf, 0x67, 0xd5, 0x1b, 0xfc, 0xb8, 0x61, 0x7c, 0xf8, 0x7a, 0x22, 0xee, 0xb2,
    0x3d, 0x78, 0x10, 0x93, 0x54, 0x8e, 0xca, 0xeb, 0xe6, 0x64, 0xe8, 0xd6, 0xfa, 0xe6, 0xb7, 0xb7,
    0x99, 0x42, 0xeb, 0xe1, 0x5b, 0x38, 0xb2, 0xe7, 0x03, 0x60, 0x63, 0xbd, 0xaf, 0x9d, 0x82, 0xdf,
    0xd2, 0x10, 0xc7, 0x90, 0x14, 0x73, 0x41, 0xd5, 0x18, 0x53, 0x5f, 0xcb, 0xe7, 0xd9, 0x0f, 0x7b,
    0x24, 0x83, 0x4f, 0xba, 0xac, 0x21, 0xf9, 0xdc, 0xa2, 0x3d, 0x3e, 0x84, 0xba, 0x9b, 0xd3, 0x09,
    0xec, 0x9b, 0xa5, 0x29, 0x04, 0xe5, 0x5a, 0xde, 0xc8, 0x1a, 0x16, 0xd7, 0x68, 0x82, 0x9d, 0x3d,
    0x44, 0x0b, 0xe0, 0x6c, 0x7b, 0x32, 0x3d, 0xd1, 0x98, 0x6d, 0x25, 0xc3, 0xfb, 0xe9, 0xe2, 0x2f,
    0x33, 0x80, 0x67, 0xe9, 0x63, 0xa7, 0x08, 0x6a, 0x0a, 0x1a, 0x7a, 0xd2, 0x9e, 0x19, 0x8d, 0x23,
    0xdb, 0xc7, 0x93, 0x8f, 0x82, 0xd5, 0x3f, 0x0b, 0x17, 0x81, 0xec, 0xd3, 0x05, 0xde, 0x7c, 0x34,
    0xcc, 0x95, 0x96, 0x0e, 0x3e, 0xc9, 0x2d, 0x71, 0xd9, 0x09, 0x8a, 0xd5, 0x2e, 0xcb, 0xfe, 0x75,
    0x82, 0x9e, 0x12, 0x6b, 0x69, 0x94, 0xe8, 0xc9, 0xc2, 0x6c, 0x1b, 0xcd, 0x0b, 0xa7, 0xfd, 0x28,
    0x9c, 0xf0, 0xbd, 0xc5, 0x58, 0x84, 0x9d, 0xda, 0xc1, 0xd7, 0x99, 0xd4, 0x66, 0x7d, 0x8b, 0xa5,
    0x51, 0xc5, 0x1b, 0x35, 0xd5, 0x3c, 0x16, 0xb7, 0x82, 0x93, 0xcf, 0x86, 0xf2, 0x36, 0x84, 0x02,
    0x5f, 0x92, 0x48, 0x8f, 0x7c, 0xe6, 0x08, 0xf8, 0x64, 0x40, 0x7a, 0x56, 0x2b, 0xab, 0x1d, 0xae,
    0x93, 0x6e, 0x6a, 0xb9, 0x0e, 0xfb, 0xbb, 0x30, 0x3b, 0xf3, 0xee, 0x3d, 0x44, 0xf8, 0x3f, 0x50,
    0xc4, 0xa5, 0x64, 0xc5, 0x77, 0x70, 0xa8, 0x54, 0x52, 0xba, 0x06, 0xb9, 0x99, 0xcb, 0x24, 0x6b,
    0x19, 0x80, 0x87, 0x90, 0xa6, 0x8e, 0x83, 0x74, 0xcb, 0x24, 0xfa, 0x3d, 0xbf, 0xeb, 0x8e, 0x21,
    0x6e, 0xbb, 0xa6, 0xe7, 0x1b, 0x96, 0xf0, 0xeb, 0xb6, 0xec, 0x91, 0xce, 0xf4, 0xf7, 0x7b, 0xfe,
    0xeb, 0x50, 0x8e, 0xdf, 0x76, 0x3d, 0xc9, 0x43, 0x8e, 0xe1, 0xd7, 0xb5, 0x52, 0xb1, 0xaa, 0xe9,
    0xef, 0x93, 0x99, 0xb3, 0xeb, 0x39, 0x7e, 0x17, 0xf0, 0xa3, 0x67, 0x39, 0x86, 0xab, 0x20, 0xb6,
    0xec, 0xaa, 0xa6, 0x01, 0x51, 0xee, 0x58, 0x14, 0x7f, 0x95, 0x71, 0x63, 0xf9, 0xb0, 0x02, 0x12,
    0x29, 0xdd, 0x89, 0x1c, 0x6c, 0x52, 0x5e, 0xa3, 0x60, 0xd5, 0xbd, 0xec, 0x1b, 0x12, 0xd0, 0x13,
    0x58, 0xb4, 0x60, 0xa2, 0xbd, 0xd8, 0x9f, 0x0d, 0x66, 0xe9, 0xbd, 0xf3, 0x7e, 0x40, 0x3a, 0x0e,
    0x62, 0x8d, 0xf1, 0xc0, 0x2a, 0x95, 0x58, 0xcf, 0x01, 0xcc, 0x70, 0x85, 0x58, 0x7c, 0x91, 0x1f,
    0x10, 0xa7, 0x4e, 0x03, 0x74, 0x3d, 0x17, 0xf8, 0x1d, 0x32, 0x6f, 0xce, 0x03, 0x70, 0xe1, 0x9a,
    0xf4, 0x2d, 0xca, 0x2f, 0xfd, 0xe4, 0xa3, 0xbd, 0x95, 0xc9, 0xd3, 0x3e, 0x04, 0xa6, 0xd7, 0xb5,
    0xfd, 0xc3, 0xd1, 0x6b, 0xce, 0xb0, 0xf9, 0xb4, 0xb7, 0x2c, 0xfe, 0xf5, 0xbe, 0xf0, 0x23, 0xcf,
    0x38, 0x4c, 0xa1, 0x5a, 0xb5, 0x44, 0x87, 0xda, 0x99, 0xf9, 0x3c, 0x61, 0xd1, 0x08, 0xe2, 0x2d,
    0x5c, 0xd6, 0x94, 0x76, 0xdc, 0x37, 0x0c, 0xfc, 0x68, 0xe3, 0x2d, 0xa1, 0x10, 0xce, 0x4a, 0x4c,
    0x2b, 0xd9, 0x72, 0x40, 0x4f, 0xe4, 0x74, 0x5d, 0x07, 0xf5, 0x76, 0x23, 0x37, 0xf4, 0xec, 0xd7,
    0x76, 0x11, 0xd2, 0xfb, 0x83, 0xb6, 0xa3, 0xa1, 0x57, 0xc5, 0xe3, 0x5f, 0x19, 0x87, 0x23, 0x91,
    0xc5, 0x64, 0x3c, 0xa8, 0x4f, 0x7b, 0x74, 0xe8, 0x8d, 0xf9, 0x8d, 0x0f, 0x2b, 0xd9, 0xd8, 0x86,
    0xac, 0x76, 0x7c, 0xe1, 0x42, 0x11, 0xf3, 0x5f, 0x19, 0xb7, 0xd7, 0x17, 0x18, 0x6c, 0x30, 0x8d,
    0xce, 0xc8, 0xfb, 0x30, 0x65, 0xda, 0x71, 0x9d, 0xc3, 0xef, 0x9d, 0x2f, 0xe8, 0xdc, 0x4a, 0x5b,
    0x85, 0xed, 0x87, 0x18, 0xb1, 0xab, 0x20, 0x5f, 0xcd, 0xbb, 0xff, 0x90, 0x0e, 0x3c, 0x40, 0x84,
    0xf8, 0x29, 0x8f, 0x4a, 0xe7, 0xe9, 0xed, 0xd8, 0xbc, 0xe0, 0x67, 0xf7, 0x20, 0xf1, 0x8c, 0x39,
    0x6a, 0x2e, 0x31, 0xae, 0x62, 0xa1, 0x9f, 0x25, 0xbe, 0x21, 0x7d, 0xc0, 0x5f, 0x4a, 0x69, 0x21,
    0x97, 0x1c, 0xaf, 0x90, 0x9c, 0x47, 0xce, 0x4a, 0xb5, 0x4f, 0xc9, 0x43, 0xfb, 0xf7, 0x53, 0x5b,
    0x4f, 0x34, 0xc6, 0x96, 0xd2, 0xf3, 0x3e, 0xc2, 0xf9, 0x1f, 0xcc, 0xe1, 0x70, 0x75, 0xe2, 0x34,
    0x37, 0xaa, 0x1b, 0xa2, 0xce, 0xb7, 0x34, 0x73, 0xb6, 0xac, 0x17, 0x39, 0x1e, 0xc2, 0x59, 0xed,
    0xf7, 0xbb, 0x81, 0xfe, 0xfc, 0xe8, 0x85, 0x7b, 0x05, 0x14, 0xa6, 0x03, 0xa7, 0x54, 0x14, 0x72,
    0x35, 0x57, 0x32, 0xdb, 0xb7, 0xea, 0x8c, 0x3b, 0x95, 0x3c, 0xb4, 0xda, 0xd4, 0x9a, 0xe9, 0xfb,
    0xb9, 0x15, 0x76, 0x9d, 0xba, 0xd7, 0xb1, 0xcc, 0xbf, 0xa3, 0x0b, 0xa7, 0xe4, 0x13, 0x6f, 0xf9,
    0xa0, 0x46, 0x4d, 0xd1, 0x8b, 0xe2, 0xe6, 0x31, 0x35, 0xd8, 0x94, 0x8e, 0x2f, 0xf2, 0xa6, 0x5e,
    0x12, 0x74, 0xcd, 0x74, 0xf8, 0x17, 0xd6, 0xdb, 0x0e, 0x0b, 0x3b, 0x61, 0x49, 0xef, 0x8a, 0xe4,
    0x78, 0x87, 0xf2, 0xec, 0xae, 0x2f, 0xa0, 0x7b, 0x1b, 0x10, 0x1a, 0x85, 0x66, 0x8b, 0x25, 0xd8,
    0x6f, 0x1a, 0x06, 0x3d, 0x19, 0x43, 0x7b, 0x93, 0xf2, 0xb5, 0x7f, 0x41, 0x3a, 0x1c, 0x8b, 0x60,
    0x7c, 0xc1, 0x49, 0x25, 0xda, 0xd4, 0x0f, 0xcf, 0xe6, 0x2f, 0x25, 0x36, 0x46, 0x1b, 0x0f, 0xa7,
    0xa1, 0xb6, 0x6a, 0xe2, 0x7a, 0x5a, 0xf9, 0x86, 0x9a, 0xf7, 0x56, 0x1f, 0x4c, 0xa1, 0x33, 0x4d,
    0x20, 0x95, 0x47, 0x2e, 0xca, 0x8b, 0x45, 0xeb, 0x25, 0xbb, 0x3b, 0xb0, 0x40, 0x07, 0xd2, 0x6a,
    0xa7, 0xd4, 0xfa, 0x17, 0x52, 0xf6, 0x08, 0xcc, 0xb7, 0x32, 0xcb, 0xdf, 0x95, 0x89, 0x2b, 0xe6,
    0x71, 0x1d, 0x98, 0x9a, 0x49, 0x48, 0x47, 0xc2, 0x9b, 0x95, 0x8c, 0xd8, 0x43, 0x33, 0xbe, 0xff,
    0xeb, 0x44, 0x34, 0xb7, 0xc9, 0xd0, 0x9f, 0x11, 0xe4, 0xf6, 0x44, 0x84, 0xbb, 0xf2, 0x52, 0x25,
    0xaf, 0xdc, 0xcb, 0x80, 0x4c, 0xc8, 0xc6, 0x3a, 0x46, 0xdf, 0x35, 0x99, 0xd0, 0x55, 0x89, 0xed,
    0x1b, 0x5c, 0x0f, 0xdf, 0xb0, 0x31, 0x04, 0x7a, 0xc5, 0x24, 0xfd, 0x4a, 0x44, 0x70, 0xfa, 0x32,
    0x66, 0xc3, 0xa0, 0x52, 0xb1, 0xa1, 0x7b, 0x29, 0xcd, 0x29, 0x26, 0xbb, 0xb5, 0x80, 0x3f, 0xc4,
    0x55, 0x5b, 0x78, 0x72, 0x89, 0xce, 0x7c, 0x49, 0x0a, 0x37, 0x54, 0x26, 0xdc, 0x5b, 0x49, 0xd1,
    0xfe, 0xfc, 0xac, 0x85, 0xdc, 0x58, 0xb4, 0x0e, 0x80, 0xdc, 0xdd, 0x30, 0xd2, 0x04, 0xc8, 0x5a,
    0x0f, 0xd0, 0x7e, 0xd2, 0x86, 0x5d, 0xe1, 0x7f, 0x3f, 0xbb, 0xfc, 0x6a, 0x55, 0x70, 0xdf, 0x47,
    0xec, 0x07, 0xa6, 0x6e, 0xe1, 0xba, 0x93, 0xa6, 0x59, 0x8b, 0x93, 0x4d, 0x89, 0x78, 0x1c, 0x86,
    0x6a, 0x26, 0x4c, 0x77, 0x82, 0xa1, 0xcf, 0x36, 0x76, 0xfb, 0x3d, 0x81, 0x15, 0x93, 0xa4, 0x57,
    0x55, 0x79, 0x1f, 0x1e, 0xd9, 0x91, 0x6f, 0x65, 0xf1, 0xf6, 0x33, 0x00, 0x34, 0x0c, 0xa3, 0xdd,
    0xb2, 0xd4, 0xa7, 0x6b, 0x6c, 0x13, 0xf7, 0xdb, 0xa9, 0xff, 0x32, 0x10, 0xf1, 0x2f, 0x3d, 0xe2,
    0x2a, 0x3d, 0x35, 0x70, 0x8a, 0x8e, 0xe4, 0x37, 0xcf, 0x39, 0x64, 0xd7, 0xc4, 0xf8, 0x38, 0x68,
    0x75, 0x19, 0x0b, 0xae, 0x63, 0x1f, 0xdf, 0x0d, 0xc6, 0x1d, 0xc6, 0x04, 0x2b, 0x4d, 0xa6, 0x4a,
    0x28, 0xf3, 0x13, 0x4e, 0xb2, 0x1a, 0xe0, 0xfa, 0x67, 0x6f, 0x5f, 0x01, 0xd1, 0x5c, 0x6c, 0xbb,
    0x8b, 0xe9, 0x8f, 0xf0, 0xec, 0x02, 0x0d, 0xde, 0xb0, 0x11, 0x7f, 0x12, 0x23, 0x5c, 0x4d, 0x64,
    0x8c, 0x81, 0x49, 0x85, 0xd2, 0xa3, 0x6f, 0xda, 0x98, 0xa1, 0x9b, 0x6c, 0x93, 0x18, 0xfc, 0x20,
    0x43, 0x75, 0x8d, 0x22, 0x2e, 0x13, 0x49, 0xdf, 0x66, 0x70, 0x17, 0x71, 0x02, 0x53, 0x5e, 0xa5,
    0x96, 0x80, 0xb9, 0x00, 0x11, 0x72, 0x9e, 0x97, 0xd5, 0xd0, 0x87, 0x9d, 0x90, 0x92, 0x0e, 0x52,
    0xa6, 0xb5, 0x22, 0xa5, 0x4f, 0xfb, 0x61, 0x7b, 0x7d, 0xbe, 0x46, 0x52, 0xfe, 0xc7, 0x34, 0xf8,
    0x1b, 0x02, 0xb1, 0x9e, 0x0e, 0xf5, 0x70, 0x49, 0x6f, 0x23, 0x68, 0x5e, 0x9b, 0x63, 0x75, 0x2e,
    0x7c, 0x92, 0x65, 0xed, 0x25, 0x2a, 0x52, 0xa0, 0xbf, 0xe4, 0xc1, 0x3d, 0x35, 0x08, 0x17, 0x79,
    0x49, 0xa5, 0x88, 0x72, 0x30, 0xad, 0xdc, 0xc5, 0x68, 0xc5, 0xf3, 0x76, 0xaf, 0x2c, 0x1a, 0x08,
    0x59, 0x4b, 0xc7, 0xa1, 0xc7, 0x54, 0x62, 0x9b, 0x4d, 0xbe, 0x40, 0xa2, 0x3f, 0x88, 0x24, 0x38,
    0x8c, 0xc7, 0xb8, 0x07, 0x9b, 0xda, 0xa8, 0xa9, 0x97, 0x88, 0x9b, 0xf9, 0x32, 0x36, 0x0a, 0x0b,
    0xfe, 0x4e, 0xb2, 0xc6, 0xb1, 0xe7, 0x26, 0x90, 0xf3, 0x6f, 0x0d, 0x37, 0x61, 0x27, 0xdc, 0xe1,
    0x2c, 0x95, 0x82, 0x93, 0x6b, 0xfd, 0xc9, 0x95, 0x2e, 0x56, 0xbc, 0x76, 0x5f, 0x52, 0x44, 0x43,
    0x81, 0xb5, 0x75, 0xd0, 0xf4, 0x7f, 0x85, 0x6c, 0x33, 0x90, 0xaf, 0x82, 0xaf, 0x7f, 0x0b, 0x0b,
    0x6f, 0xfb, 0xe3, 0x54, 0x4f, 0xf5, 0xec, 0xd3, 0x01, 0x17, 0xe7, 0x14, 0x08, 0x58, 0x1a, 0x75,
    0xbc, 0x9e, 0x38, 0x35, 0xd3, 0x97, 0x2b, 0x47, 0xc2, 0x67, 0xdf, 0xee, 0xa3, 0x3f, 0x18, 0xcb,
    0x41, 0xfa, 0x29, 0x95, 0x63, 0x31, 0xca, 0x76, 0xae, 0x56, 0x44, 0xcc, 0xbd, 0xe8, 0x91, 0x6e,
    0x32, 0xd6, 0x02, 0x1a, 0xf6, 0x7c, 0x45, 0xf6, 0x98, 0xa8, 0x37, 0x8d, 0xdb, 0xaf, 0x19, 0x08,
    0x2f, 0xa0, 0x14, 0xeb, 0x40, 0xa1, 0x4e, 0x71, 0xd1, 0xe7, 0x10, 0xce, 0x21, 0xc4, 0x58, 0x2e,
    0x9e, 0xbc, 0x90, 0xc0, 0xfa, 0xcd, 0x5d, 0xb4, 0x2c, 0x3f, 0x2c, 0xbf, 0x87, 0x68, 0xc2, 0xd1,
    0xb8, 0xd4, 0xef, 0x93, 0x43, 0x6d, 0x19, 0x97, 0xb3, 0x56, 0x46, 0xd8, 0xa1, 0x7e, 0xd0, 0x57,
    0x8a, 0xad, 0x15, 0x5e, 0xcf, 0xe6, 0xcb, 0x0e, 0x3c, 0xf3, 0xa6, 0x6b, 0x7e, 0xac, 0x33, 0xf8,
    0x55, 0x66, 0x4c, 0x55, 0xa4, 0xc2, 0x5d, 0xfa, 0x5a, 0x97, 0xb9, 0xd0, 0x93, 0x35, 0x83, 0xe4,
    0x79, 0x3b, 0xf5, 0x1e, 0x97, 0xdb, 0x20, 0xd2, 0xdf, 0xd1, 0xde, 0x51, 0x3c, 0xe0, 0x09, 0x82,
    0xa9, 0x16, 0x8f, 0x1c, 0xaa, 0x46, 0x3e, 0x3a, 0x5c, 0xd1, 0xe8, 0x7b, 0x4e, 0x86, 0x66, 0xec,
    0x6c, 0xc9, 0xe4, 0x7a, 0xa2, 0x24, 0xfb, 0x6d, 0xc0, 0x0b, 0x63, 0xea, 0x8f, 0x32, 0x84, 0x0b,
    0x70, 0x8b, 0x7f, 0x28, 0xf5, 0x33, 0x51, 0xa7, 0xe2, 0x33, 0x57, 0x09, 0xc3, 0x42, 0xd5, 0x78,
    0x10, 0x5c, 0xb5, 0x99, 0x31, 0x17, 0xcd, 0xca, 0x47, 0xb2, 0xe7, 0x1e, 0xe3, 0x84, 0xb7, 0xf4,
    0xe9, 0x13, 0x40, 0x39, 0xa5, 0xa1, 0xfc, 0xe6, 0x62, 0xfd, 0x3a, 0xda, 0x19, 0xbf, 0xd0, 0x50,
    0x26, 0x5a, 0x08, 0x6d, 0x7a, 0x49, 0xd9, 0x46, 0x0c, 0xf1, 0xee, 0x58, 0xfb, 0x63, 0xf4, 0xc0,
    0x73, 0x7c, 0xc6, 0xed, 0xa3, 0x5a, 0x46, 0xa8, 0x47, 0xda, 0xcd, 0x7e, 0x9b, 0x6c, 0x57, 0x1e,
    0x9e, 0xd1, 0x4c, 0x6d, 0x39, 0xe9, 0x6e, 0x88, 0xfa, 0x4d, 0x04, 0xdd, 0x44, 0x24, 0x61, 0xbc,
    0xcf, 0xb4, 0x8f, 0x91, 0x27, 0xbe, 0x91, 0x0b, 0x38, 0xae, 0x4e, 0x9f, 0xfb, 0x1d, 0x42, 0x9a,
    0x05, 0x81, 0xd6, 0xce, 0x2f, 0x82, 0x3f, 0xa8, 0x12, 0x48, 0xf0, 0xd7, 0xff, 0x3b, 0xe2, 0xdf,
    0x0d, 0x12, 0xc0, 0x7f, 0x91, 0xd4, 0x42, 0x11, 0x01, 0xc0, 0x5a, 0x3e, 0x88, 0x51, 0x7c, 0x76,
    0xc6, 0x93, 0x81, 0x24, 0x5b, 0xad,
];

/// a one-byte payload with checksum.
const T_F1_CK: &[u8] = &[
    0x28, 0xb5, 0x2f, 0xfd, 0x24, 0x01, 0x09, 0x00, 0x00, 0x61, 0x5b, 0x6e, 0x8c, 0xa9,
];

/// Two hand-built skippable frames (magic, LE32 size, content).
const T_SKIP_ONLY: &[u8] = &[
    0x50, 0x2a, 0x4d, 0x18, 0x0b, 0x00, 0x00, 0x00, 0x53, 0x4b, 0x49, 0x50, 0x43, 0x4f, 0x4e, 0x54,
    0x45, 0x4e, 0x54, 0x50, 0x2a, 0x4d, 0x18, 0x0b, 0x00, 0x00, 0x00, 0x53, 0x4b, 0x49, 0x50, 0x43,
    0x4f, 0x4e, 0x54, 0x45, 0x4e, 0x54,
];

/// f_ck, whole input, 50-byte output: the release stops inside the first block's flush, the hint is
/// the checksum piece (4), and the input stops four bytes short of the frame end.
const X_CK_OUT50: [(usize, usize, usize, i32); 82] = [
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (4, 1766, 50, 0),
    (0, 1770, 46, 0),
];

/// f_ck, zero-capacity output: the first call consumes and decodes one block (progress, guard
/// reset), sixteen stuck flush calls follow, and the guard fires destFull on call 17 - the
/// reference's count.
const X_CK_OUT0: [(usize, usize, usize, i32); 17] = [
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (4, 1766, 0, 0),
    (0, 1766, 0, 80),
];

/// f_nc, zero-capacity output: the frame decodes whole, the hostage byte is held back (input one
/// short of the frame end, ret 1), and the guard fires on call 17.
const X_NC_OUT0: [(usize, usize, usize, i32); 17] = [
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (1, 1765, 0, 0),
    (0, 1765, 0, 80),
];

/// f_ck, 60-byte input chunks: the hint counts the block body plus three preload bytes minus the
/// staged prefix, and the final 30-byte chunk decodes the whole frame in one call.
const X_CK_FEED60: [(usize, usize, usize, i32); 30] = [
    (1706, 60, 0, 0),
    (1646, 60, 0, 0),
    (1586, 60, 0, 0),
    (1526, 60, 0, 0),
    (1466, 60, 0, 0),
    (1406, 60, 0, 0),
    (1346, 60, 0, 0),
    (1286, 60, 0, 0),
    (1226, 60, 0, 0),
    (1166, 60, 0, 0),
    (1106, 60, 0, 0),
    (1046, 60, 0, 0),
    (986, 60, 0, 0),
    (926, 60, 0, 0),
    (866, 60, 0, 0),
    (806, 60, 0, 0),
    (746, 60, 0, 0),
    (686, 60, 0, 0),
    (626, 60, 0, 0),
    (566, 60, 0, 0),
    (506, 60, 0, 0),
    (446, 60, 0, 0),
    (386, 60, 0, 0),
    (326, 60, 0, 0),
    (266, 60, 0, 0),
    (206, 60, 0, 0),
    (146, 60, 0, 0),
    (86, 60, 0, 0),
    (26, 60, 0, 0),
    (0, 30, 4096, 0),
];

/// two skippable frames: each completes its own call with the answer 0.
const X_SKIP_ONLY: [(usize, usize, usize, i32); 2] = [(0, 19, 0, 0), (0, 38, 0, 0)];

/// the one-byte frame completes in one call.
const X_F1_CK: [(usize, usize, usize, i32); 1] = [(0, 14, 1, 0)];

const T_DICT: &[u8] = &[
    0xae, 0xb9, 0x91, 0x0c, 0xe0, 0xce, 0x44, 0x2e, 0x85, 0xd3, 0xff, 0x47, 0xf8, 0x9b, 0xe8, 0x79,
    0x38, 0xbf, 0xb1, 0xcf, 0xc7, 0x7e, 0xd5, 0x20, 0x02, 0xe8, 0xd3, 0xc2, 0x7f, 0x2c, 0x1e, 0x21,
    0x7a, 0xe4, 0x36, 0xb0, 0xb3, 0x1d, 0xa1, 0xff, 0x88, 0xed, 0x49, 0x88, 0xab, 0x41, 0x14, 0x67,
    0xf8, 0x7d, 0x2e, 0x2e, 0xe9, 0xf3, 0x8e, 0x10, 0xfe, 0x9b, 0x3b, 0xeb, 0xad, 0xa9, 0xdd, 0xd8,
    0x16, 0x26, 0xbc, 0x74, 0x14, 0x05, 0x2b, 0x5f, 0x3e, 0x72, 0x57, 0x11, 0x76, 0x30, 0x87, 0x39,
    0xb6, 0x8d, 0x16, 0x40, 0x55, 0x68, 0xd4, 0x6e, 0x49, 0x4d, 0x3c, 0x5f, 0x4a, 0x1f, 0x3f, 0x47,
    0xbd, 0x87, 0x40, 0xa8, 0x70, 0xe8, 0xaa, 0xa0, 0x55, 0x41, 0x6c, 0x8e, 0x9c, 0x81, 0x6a, 0x10,
    0x4b, 0x77, 0x48, 0xb4, 0xfd, 0xef, 0xbf, 0xd4, 0xea, 0x0a, 0x5f, 0x42, 0x22, 0x16, 0x75, 0xbd,
    0x0e, 0x4f, 0x50, 0xfe, 0x2a, 0xba, 0x4c, 0x00, 0xce, 0x75, 0xf7, 0x03, 0xff, 0x64, 0x12, 0xb4,
    0xb6, 0x2c, 0xdb, 0xc0, 0xf5, 0x42, 0x52, 0x76, 0xa8, 0xf7, 0x82, 0x20, 0xea, 0x04, 0x8e, 0xc7,
    0xeb, 0x0a, 0x59, 0x06, 0xf1, 0x6b, 0x71, 0x5a, 0xec, 0x69, 0xa4, 0x41, 0x0a, 0x29, 0xa9, 0xe8,
    0x13, 0x87, 0x67, 0x35, 0x01, 0x8e, 0xca, 0x68, 0x74, 0xe9, 0xb2, 0xd9, 0x91, 0x7c, 0x3e, 0xa4,
    0x80, 0x82, 0x1b, 0x6a, 0xa6, 0xf9, 0x8d, 0x4f, 0x39, 0x8c, 0x8a, 0xcb, 0xf1, 0x2d, 0x36, 0x72,
    0x53, 0x92, 0x63, 0xe4, 0xdf, 0x6b, 0x99, 0x5c, 0xb0, 0x39, 0xf6, 0xae, 0x01, 0xd8, 0x70, 0xf6,
    0x37, 0x63, 0x08, 0xbe, 0x03, 0x0a, 0xad, 0x69, 0xf8, 0xdd, 0xe7, 0x50, 0x4c, 0x23, 0x6c, 0x2b,
    0xd1, 0x3b, 0x25, 0xa4, 0x1c, 0x80, 0x09, 0x68, 0x0d, 0xbe, 0x6d, 0xbb, 0xf5, 0xb3, 0xcb, 0x9a,
    0x2f, 0x68, 0x34, 0xee, 0x5d, 0x2f, 0xbe, 0xb4, 0x3c, 0x5e, 0x88, 0xb4, 0x37, 0x55, 0xca, 0xfa,
    0xa9, 0xf6, 0x9d, 0x35, 0xf0, 0x40, 0x92, 0x5d, 0xa4, 0x51, 0x66, 0x6b, 0xab, 0x89, 0x98, 0x88,
    0xbc, 0x16, 0x64, 0xe3, 0x63, 0x28, 0x83, 0x52, 0x9d, 0x0d, 0xdb, 0x98, 0x81, 0x61, 0x60, 0xcd,
    0x7e, 0x04, 0xb2, 0x1b, 0x32, 0xc1, 0xee, 0xdd, 0x43, 0x84, 0xcf, 0xbf, 0x82, 0xe2, 0x45, 0x80,
    0x75, 0xd1, 0x14, 0x62, 0xe6, 0xb5, 0xb8, 0x72, 0x90, 0x64, 0x33, 0xd6, 0x25, 0x21, 0x68, 0xe1,
    0xa4, 0x45, 0x28, 0xb4, 0x94, 0xf4, 0x77, 0x91, 0x53, 0x20, 0x7f, 0xc6, 0x65, 0xf7, 0x0d, 0x8e,
    0xae, 0x5e, 0xda, 0x55, 0xe2, 0x7d, 0x80, 0x1d, 0xdc, 0xc3, 0xe9, 0x1e, 0xcd, 0x00, 0x5d, 0x17,
    0x6f, 0x76, 0xe6, 0xb2, 0x21, 0x75, 0xdf, 0xe6, 0xfb, 0x89, 0xc2, 0xa5, 0x0b, 0x47, 0x8a, 0xc7,
    0x69, 0xbd, 0xa5, 0xb3, 0xcc, 0x41, 0x7b, 0xb8, 0x07, 0xea, 0x77, 0x15, 0x4c, 0x65, 0x8b, 0x6c,
    0xe6, 0x17, 0x22, 0x02, 0x83, 0xff, 0x88, 0xf0, 0xc7, 0x2b, 0x9a, 0x96, 0x64, 0xb9, 0xba, 0x71,
    0x51, 0xf8, 0x74, 0xe0, 0xbf, 0x6c, 0xec, 0x90, 0x5b, 0xb4, 0xa0, 0x48, 0xc8, 0x46, 0x59, 0x67,
    0x4a, 0xad, 0x51, 0xbf, 0x4d, 0xd9, 0xbe, 0xd0, 0xee, 0x7c, 0x79, 0xa4, 0xea, 0x17, 0x31, 0xce,
    0x4d, 0x07, 0x7e, 0xe7, 0xc3, 0x44, 0xfc, 0xbf, 0xa0, 0x76, 0x95, 0xc5, 0x91, 0x6b, 0xda, 0x05,
    0x8c, 0xa0, 0x63, 0x61, 0xaa, 0xf3, 0x5c, 0xe7, 0xb1, 0x36, 0xa5, 0x23, 0xbe, 0xb4, 0x18, 0xdb,
    0xe3, 0xdd, 0xeb, 0x27, 0xf5, 0xd4, 0xaa, 0xee, 0xe3, 0xa4, 0xa3, 0x2b, 0xa5, 0xcb, 0xfd, 0x06,
    0x47, 0x8c, 0x69, 0x4f, 0x55, 0x74, 0x5b, 0xf0, 0x7a, 0x94, 0x63, 0x63, 0x68, 0x96, 0x17, 0xa6,
    0x8d, 0x06, 0x91, 0xeb, 0x04, 0x67, 0xd7, 0xa5, 0x0f, 0xf7, 0xed, 0x30, 0x15, 0xfd, 0x99, 0x55,
    0xde, 0x08, 0xb6, 0x70, 0xfb, 0x7d, 0x01, 0x71, 0x69, 0xb5, 0x68, 0xe5, 0x63, 0x34, 0x72, 0xf3,
    0x8b, 0x6f, 0x0d, 0xc9, 0x94, 0x4a, 0xb4, 0xc9, 0x4b, 0x24, 0x12, 0x2d, 0xc6, 0x72, 0x13, 0xd7,
    0xd3, 0x48, 0x3f, 0x81, 0x3b, 0x13, 0x76, 0x35, 0x59, 0x63, 0xaf, 0x4c, 0x1b, 0xc6, 0xe8, 0x0a,
    0xc2, 0x72, 0x80, 0x5a, 0xf5, 0xd9, 0x0d, 0xab, 0x83, 0x8c, 0x09, 0xdb, 0xd5, 0xc3, 0xb0, 0x05,
    0xfe, 0x46, 0x8f, 0x55, 0xb0, 0xba, 0xcf, 0x93, 0xdd, 0xa1, 0x32, 0xfc, 0xc6, 0x8b, 0x39, 0x03,
    0x99, 0xe8, 0x33, 0xdd, 0xa8, 0x98, 0x18, 0x6e, 0xd0, 0xa6, 0x98, 0x60, 0xfc, 0xf9, 0x58, 0xa7,
    0xf6, 0xa4, 0x78, 0xf6, 0xe9, 0x1a, 0x11, 0x29, 0xca, 0xd6, 0x05, 0x9f, 0x3a, 0x49, 0x19, 0x0c,
    0x89, 0x06, 0xcc, 0x73, 0x64, 0x41, 0xf3, 0x63, 0x8d, 0xf2, 0x99, 0x57, 0x16, 0x3f, 0xdd, 0xa2,
    0xd3, 0x0b, 0x11, 0x49, 0x56, 0x5e, 0xef, 0xbf, 0x27, 0xcf, 0x54, 0xde, 0x4a, 0x5a, 0xab, 0xe0,
    0x91, 0x07, 0xb2, 0x9c, 0x8c, 0x2b, 0x86, 0xc8, 0xae, 0x59, 0x72, 0xf8, 0x6f, 0x3d, 0xd7, 0x61,
    0x0d, 0xc1, 0x56, 0x68, 0x01, 0x53, 0x89, 0x64, 0x8e, 0xbf, 0xe5, 0x90, 0x2b, 0x33, 0x9f, 0xb3,
    0xaa, 0x91, 0x4c, 0x5c, 0xa9, 0x24, 0xec, 0x11, 0xfc, 0x7a, 0x00, 0x61, 0xf7, 0x37, 0x14, 0xa8,
    0x70, 0x3e, 0x48, 0x91, 0x8a, 0x76, 0xb9, 0x57, 0xc5, 0xfe, 0x77, 0x26, 0x78, 0xd3, 0xa4, 0x31,
    0x4d, 0x09, 0xb8, 0xda, 0xc7, 0x08, 0x04, 0xbe, 0x4e, 0x53, 0x77, 0x54, 0xba, 0x75, 0xed, 0x1a,
    0x25, 0xd0, 0x53, 0x00, 0x17, 0x27, 0x41, 0xff, 0x15, 0x3e, 0xec, 0x61, 0x0b, 0x46, 0x78, 0xb5,
    0x29, 0x5c, 0xeb, 0x6c, 0x97, 0x0b, 0x0a, 0xcc, 0xf4, 0x29, 0x79, 0x68, 0x7d, 0x7c, 0xb1, 0x2b,
    0xa6, 0xf0, 0x72, 0xcd, 0x78, 0xfa, 0x0e, 0x46, 0x46, 0x0b, 0x8b, 0x43, 0xae, 0xfd, 0x93, 0x5b,
    0xa9, 0x14, 0x54, 0xb1, 0x77, 0x75, 0x52, 0xab, 0x05, 0x0b, 0x89, 0x07, 0xfa, 0xed, 0x48, 0x82,
    0x71, 0xb3, 0xed, 0x43, 0xbd, 0xe7, 0xec, 0x3a, 0x1e, 0x51, 0x57, 0x1f, 0x37, 0xf4, 0x27, 0x1c,
    0x64, 0xeb, 0x04, 0xb6, 0xb6, 0xca, 0x1e, 0x12, 0xf8, 0x25, 0x90, 0x3e, 0xf0, 0xa9, 0x2e, 0xfd,
    0xa7, 0x2e, 0x2c, 0x7d, 0x5d, 0x58, 0x0b, 0x47, 0x53, 0xab, 0xf6, 0x00, 0x16, 0x28, 0x9d, 0xbc,
    0x81, 0x9d, 0x6e, 0x62, 0xdd, 0xf6, 0xa9, 0xce, 0x91, 0x87, 0x09, 0x4b, 0xa1, 0xe4, 0xfe, 0x16,
    0xbf, 0x0c, 0xdb, 0xb1, 0x58, 0x75, 0xfe, 0x89, 0xd0, 0x97, 0xf5, 0xa7, 0xb4, 0x2d, 0xd3, 0xe8,
    0xd1, 0xb8, 0xe6, 0x43, 0xf6, 0x91, 0x87, 0xca, 0xa1, 0x4f, 0xc3, 0x65, 0xfe, 0x7b, 0x86, 0x58,
    0x5a, 0x84, 0x38, 0xae, 0x6a, 0xd0, 0xd9, 0x20, 0x3d, 0x1a, 0xc8, 0xb8, 0x06, 0x47, 0x50, 0x7c,
    0xa9, 0xdd, 0xf3, 0xaa, 0x75, 0xc1, 0xf7, 0x4c, 0xea, 0x9e, 0x2e, 0x54, 0x4c, 0xd1, 0x41, 0x34,
    0x57, 0xa4, 0xcb, 0xb9, 0xee, 0x21, 0xb1, 0xfe, 0x1a, 0x77, 0x5e, 0x03, 0xfc, 0x1b, 0x1f, 0x56,
    0x08, 0x7c, 0x0a, 0x00, 0x7f, 0x4d, 0xf8, 0xb8, 0xce, 0x71, 0x72, 0xd4, 0xab, 0x06, 0xd6, 0xa4,
    0x85, 0x37, 0x9d, 0x24, 0x85, 0x1b, 0x65, 0x84, 0xca, 0x19, 0x41, 0x8d, 0xe3, 0x74, 0xc7, 0x52,
    0xfd, 0xa5, 0xc5, 0x5a, 0x43, 0x68, 0x04, 0x21, 0xed, 0x33, 0xd2, 0x35, 0xd7, 0x61, 0xd2, 0x9c,
    0x47, 0xd8, 0x89, 0x2e, 0xb3, 0x33, 0x8f, 0x1a, 0x22, 0xe7, 0xdf, 0x70, 0x6e, 0xa4, 0xef, 0x76,
    0x7e, 0xb4, 0xf0, 0x96, 0x71, 0x49, 0x36, 0x54, 0x71, 0x67, 0x9c, 0x95, 0xfd, 0xc2, 0x4a, 0x38,
    0xa1, 0xe0, 0xc2, 0x1f, 0x40, 0x83, 0x0b, 0x0c, 0xf4, 0xf0, 0x5e, 0xd5, 0x1b, 0xcd, 0x04, 0x8e,
    0xa9, 0x99, 0x4c, 0xa7, 0xc3, 0x04, 0xec, 0xae, 0x33, 0xe3, 0xb8, 0x35, 0x1e, 0xfe, 0x1c, 0x35,
    0x94, 0x06, 0x7c, 0x64, 0x3b, 0x7f, 0x47, 0x11, 0xde, 0xe9, 0x82, 0x5f, 0x10, 0x42, 0xb6, 0x99,
    0x90, 0xfd, 0x8c, 0x61, 0x77, 0x5d, 0x35, 0x3e, 0x47, 0x13, 0xc7, 0xd1, 0xfb, 0x94, 0xd4, 0xe2,
    0x48, 0x1a, 0x04, 0xa3, 0x65, 0x89, 0x50, 0xe7, 0x94, 0x37, 0xdc, 0x1e, 0x53, 0x30, 0xf8, 0xa1,
    0x2c, 0x6f, 0x7f, 0x12, 0x8d, 0x7a, 0xd0, 0x88, 0x4b, 0xaf, 0x4f, 0x74, 0x7e, 0x3c, 0xf0, 0xbe,
    0x5c, 0x86, 0xc3, 0x56, 0x9f, 0x34, 0xb4, 0x92, 0xd3, 0x52, 0xa2, 0xec, 0x2f, 0x81, 0x4d, 0x92,
    0x36, 0x46, 0x8b, 0x70, 0x05, 0xc5, 0x65, 0xc9, 0x00, 0x1e, 0xc6, 0x04, 0xa0, 0x1f, 0x1d, 0xa3,
    0x9c, 0x07, 0x4e, 0x6e, 0xc7, 0x81, 0xdb, 0x93, 0xb5, 0x84, 0x53, 0x74, 0x98, 0x93, 0x43, 0x40,
    0x6e, 0x04, 0xa3, 0xf8, 0xff, 0xf4, 0x41, 0x99, 0xbd, 0xfb, 0xa2, 0xc0, 0x37, 0xee, 0xdb, 0xa0,
    0x4b, 0x73, 0x91, 0x8e, 0x83, 0x3a, 0xe0, 0xa7, 0x49, 0xf0, 0x25, 0x77, 0x94, 0x57, 0x75, 0x09,
    0x85, 0xd2, 0x26, 0x32, 0xe5, 0xec, 0x09, 0x6e, 0xd3, 0x44, 0x79, 0x3c, 0xde, 0x8f, 0xf0, 0x6a,
    0x43, 0x07, 0x85, 0x59, 0xde, 0x8a, 0x2d, 0x31, 0x2d, 0x77, 0x6a, 0xc7, 0x20, 0xa3, 0x0f, 0xd1,
    0xff, 0x3f, 0x11, 0x3e, 0xcc, 0xd1, 0xf2, 0xee, 0xee, 0xaa, 0xd5, 0xc8, 0x80, 0x4b, 0x33, 0xf9,
    0xec, 0x00, 0x52, 0x95, 0x17, 0xe7, 0x51, 0x30, 0x26, 0x39, 0xd6, 0xa6, 0xa4, 0x46, 0xde, 0x2e,
    0xa5, 0xdd, 0xea, 0x1e, 0x7f, 0x5e, 0xe9, 0xd8, 0x80, 0xeb, 0x48, 0x28, 0xd2, 0x69, 0xbd, 0x94,
    0x20, 0x6a, 0xcb, 0x0d, 0x26, 0x04, 0x7b, 0x5c, 0x88, 0x08, 0x31, 0xe7, 0x88, 0xa3, 0x91, 0x80,
    0xc2, 0xa3, 0xcf, 0x6a, 0x0f, 0x61, 0x67, 0x13, 0x51, 0x41, 0x92, 0x93, 0x52, 0x8e, 0xf9, 0xe1,
    0xf1, 0xdb, 0x10, 0x72, 0xed, 0xd6, 0x3f, 0xdb, 0x36, 0x64, 0x5b, 0x5d, 0x0f, 0xdb, 0x36, 0x32,
    0x2e, 0x59, 0x23, 0x1c, 0x21, 0x98, 0x3b, 0xfd, 0xb4, 0x64, 0x23, 0xb7, 0x55, 0x08, 0xcd, 0xf3,
    0xf9, 0x46, 0x81, 0xf2, 0xd7, 0x05, 0xa1, 0xe6, 0x2c, 0xb7, 0xb2, 0x5d, 0x4a, 0x31, 0x58, 0x8c,
    0x6d, 0x6c, 0x98, 0xf5, 0xac, 0x9f, 0x19, 0x19, 0xc8, 0x83, 0x81, 0x36, 0x42, 0x4d, 0x6e, 0x2a,
    0x16, 0xb5, 0x7f, 0xe4, 0x1e, 0x1c, 0x54, 0x6a, 0x7f, 0xad, 0x52, 0xdf, 0x51, 0xcf, 0xe7, 0x94,
    0xc3, 0x25, 0xcb, 0x7c, 0x8d, 0xcf, 0x03, 0x4e, 0x84, 0xc6, 0x17, 0xa6, 0x66, 0xba, 0x12, 0xec,
    0x06, 0x15, 0x57, 0x8a, 0xb3, 0x19, 0x8a, 0x5b, 0x52, 0xd1, 0x09, 0xa8, 0x7c, 0x44, 0x72, 0xdf,
    0x32, 0xa1, 0x27, 0xf6, 0xbc, 0x23, 0xa3, 0xec, 0x6c, 0x0c, 0x6b, 0x6c, 0x43, 0x4d, 0xed, 0xb5,
    0xfd, 0xeb, 0xf4, 0x83, 0x28, 0x38, 0xf9, 0x27, 0x91, 0xe3, 0xdc, 0xc4, 0xba, 0xca, 0xbc, 0x85,
    0xa0, 0x7e, 0x83, 0x15, 0x11, 0xa9, 0x49, 0xd0, 0x92, 0x06, 0x8e, 0xf5, 0x85, 0xb6, 0xe0, 0xeb,
    0xdb, 0x42, 0x56, 0xcb, 0xf8, 0x79, 0xa2, 0xbb, 0x07, 0xca, 0x39, 0x00, 0x0f, 0x47, 0xda, 0x1e,
    0xfe, 0xfc, 0xfd, 0x0c, 0x73, 0xa0, 0x21, 0x4a, 0x4f, 0x32, 0x6e, 0x1d, 0x1e, 0x52, 0x4a, 0xb9,
    0xa7, 0xfb, 0xa9, 0xa1, 0x1a, 0x5b, 0xf7, 0x13, 0xe1, 0x21, 0x5f, 0x0f, 0xd5, 0xff, 0x3b, 0x43,
    0xe0, 0x6d, 0xfa, 0x7d, 0x6f, 0x63, 0x42, 0xa9, 0x63, 0xf4, 0x36, 0xff, 0x92, 0x60, 0x31, 0x24,
    0xb4, 0x2a, 0x36, 0x51, 0x95, 0xe3, 0xdc, 0xb1, 0xf5, 0x72, 0x26, 0x74, 0xcb, 0x79, 0x30, 0x1b,
    0xf7, 0xa4, 0xc3, 0x71, 0xf7, 0x1d, 0xeb, 0xbd, 0xaa, 0x69, 0x47, 0xaa, 0x35, 0x66, 0x2c, 0x6a,
    0x8a, 0xd5, 0xf1, 0xa4, 0x85, 0x62, 0xaf, 0xef, 0x97, 0xb2, 0x52, 0x66, 0x05, 0xef, 0x16, 0xd6,
    0xce, 0x3a, 0x47, 0x23, 0x72, 0xf4, 0xfc, 0xf3, 0x2e, 0x92, 0xb2, 0xf3, 0x6c, 0x2c, 0x32, 0x92,
    0xc9, 0x6e, 0x1f, 0x9a, 0xfd, 0x04, 0xe4, 0xb5, 0xbc, 0xa5, 0x03, 0x29, 0x92, 0xe7, 0xa5, 0x17,
    0x7b, 0xa3, 0x39, 0x78, 0xa2, 0xf6, 0x15, 0x38, 0x41, 0xa6, 0x91, 0xa7, 0x1c, 0x33, 0x71, 0x75,
    0xf2, 0x61, 0x43, 0x38, 0xbf, 0x49, 0xe2, 0x7d, 0x6a, 0x40, 0xcd, 0xa2, 0xaf, 0xdd, 0x05, 0xf4,
    0x9a, 0xd0, 0xce, 0xe6, 0x3a, 0x7c, 0x10, 0x2b, 0x4a, 0x22, 0x64, 0xc7, 0xc5, 0x4f, 0xca, 0x79,
    0xf2, 0x86, 0xe7, 0x37, 0x0b, 0x95, 0x40, 0x58, 0x33, 0x1f, 0x06, 0x08, 0xb1, 0x32, 0xa0, 0x23,
    0x3e, 0xe2, 0xd4, 0x52, 0x8e, 0xa1, 0x2f, 0x79, 0x2d, 0x5c, 0xef, 0x21, 0x0c, 0x79, 0xa6, 0x14,
    0x68, 0x8e, 0x05, 0x3e, 0xe8, 0x44, 0xe8, 0xbb, 0xc8, 0x08, 0x22, 0x0e, 0xec, 0xb8, 0x7b, 0x1e,
    0x0e, 0xd6, 0xa2, 0x61, 0x64, 0x4a, 0x96, 0xce, 0xdc, 0xf4, 0xa5, 0x99, 0xb2, 0x2e, 0x13, 0x12,
    0x79, 0x9f, 0x09, 0xbe, 0x8a, 0x7e, 0x91, 0x00, 0x20, 0x55, 0x92, 0x78, 0xbc, 0xfb, 0x4f, 0x1c,
    0x03, 0xff, 0x98, 0xdd, 0x35, 0x6a, 0xd9, 0xc2, 0x5b, 0x6d, 0x26, 0x8c, 0x3b, 0x72, 0x09, 0x62,
    0xf3, 0xb4, 0xb8, 0xc3, 0x67, 0xac, 0xb5, 0xba, 0xb0, 0xda, 0x38, 0x90, 0x3d, 0x70, 0xad, 0x4d,
    0x88, 0x81, 0xe0, 0x55, 0x32, 0x88, 0x29, 0xec, 0x47, 0x3f, 0x59, 0xc1, 0x5c, 0x1b, 0x2d, 0x80,
    0x5c, 0x69, 0x77, 0x72, 0x3e, 0xa6, 0x32, 0xa8, 0x6f, 0xc9, 0x3d, 0x54, 0x0b, 0x3a, 0x03, 0x8c,
    0x57, 0x65, 0x92, 0x92, 0xc3, 0x42, 0xa6, 0x32, 0x5c, 0x82, 0xbb, 0x11, 0xc3, 0x73, 0xe6, 0x7a,
    0xb8, 0x8b, 0x36, 0x18, 0x9b, 0x54, 0x16, 0xe7, 0x9b, 0xba, 0x7e, 0x33, 0x94, 0x46, 0xa3, 0xdd,
    0x31, 0x13, 0x90, 0x4c, 0x22, 0x79, 0x32, 0xfe, 0x36, 0xb3, 0xaa, 0x9e, 0x9c, 0xf9, 0x33, 0xd0,
    0x80, 0x73, 0x20, 0xef, 0xe8, 0x68, 0xf4, 0xb3, 0x5d, 0x64, 0x1a, 0x9e, 0x4a, 0x94, 0xe5, 0x01,
    0xb4, 0x6f, 0xae, 0xf3, 0x9a, 0x24, 0x1d, 0x4a, 0x3f, 0x8d, 0x59, 0x8d, 0xd8, 0x79, 0xe4, 0xb9,
    0x23, 0xcf, 0x0f, 0xa7, 0x6a, 0x30, 0xec, 0xaf, 0x4e, 0x4b, 0x74, 0x98, 0x79, 0xf1, 0xc3, 0x1c,
    0x17, 0x32, 0x18, 0x8d, 0xc6, 0xb7, 0x5c, 0xb9, 0xcb, 0x4f, 0x62, 0x67, 0xa6, 0x85, 0xef, 0x29,
    0x53, 0x83, 0x72, 0x6a, 0xa2, 0x44, 0xbc, 0xd4, 0x1a, 0x38, 0x72, 0x53, 0x81, 0xe7, 0xd4, 0xe9,
    0x12, 0xd1, 0x9f, 0x58, 0xd2, 0x38, 0x4a, 0x33, 0x6b, 0x08, 0x1c, 0x1b, 0x98, 0x91, 0x01, 0x82,
    0xbf, 0xba, 0xcf, 0xc5, 0xea, 0x13, 0x60, 0x80, 0x9c, 0x12, 0x4c, 0xf0, 0x5d, 0xc9, 0xa3, 0xaa,
    0x42, 0x31, 0x9e, 0x9f, 0x71, 0xc5, 0xb3, 0x86, 0xd1, 0x0b, 0xc6, 0x21, 0xbb, 0x44, 0x9f, 0x36,
    0xa7, 0x9e, 0x23, 0x1c, 0xbc, 0xcc, 0x5f, 0xf6, 0x9c, 0x21, 0x70, 0x6f, 0xbf, 0xeb, 0xea, 0xc4,
    0x61, 0x5e, 0xb6, 0xd0, 0x48, 0x70, 0xe3, 0x0f, 0x8b, 0xaf, 0xf2, 0xa9, 0x07, 0x49, 0x0c, 0xb5,
    0xe0, 0x3d, 0x18, 0xe5, 0x0f, 0x62, 0x45, 0x08, 0x60, 0x4e, 0x62, 0xbd, 0x93, 0xec, 0x35, 0x0a,
    0xa0, 0xdc, 0x9c, 0x9a, 0xed, 0xb3, 0x8b, 0xfc, 0x6f, 0x30, 0x79, 0xc3, 0x9c, 0x6c, 0xb8, 0xc1,
    0xc4, 0xa9, 0x96, 0x64, 0x45, 0x64, 0x50, 0x32, 0x1c, 0x3f, 0x24, 0x99, 0xb9, 0x60, 0x89, 0xc4,
    0xb5, 0x11, 0x4c, 0xdb, 0x87, 0x91, 0x43, 0x9d, 0x73, 0xd7, 0x23, 0x18, 0xca, 0x7f, 0x38, 0x40,
    0x8f, 0x59, 0xf6, 0x50, 0x40, 0x07, 0xe3, 0xdd, 0xe5, 0x0d, 0xe4, 0x39, 0xc0, 0xf1, 0xaa, 0xc2,
    0x1e, 0x77, 0xb7, 0x14, 0xc8, 0x58, 0xb3, 0xfb, 0x75, 0xee, 0xdc, 0x7b, 0x9e, 0x5b, 0xf9, 0x1f,
    0x16, 0xb1, 0x37, 0xdc, 0x25, 0x47, 0x02, 0xa0, 0x67, 0xa9, 0x85, 0x45, 0x49, 0x85, 0xd6, 0xe3,
    0xa7, 0x30, 0x9e, 0xfd, 0xba, 0x23, 0x08, 0xd2, 0x88, 0x27, 0x28, 0x26, 0x2d, 0x71, 0x9d, 0xc8,
    0x79, 0xd4, 0x85, 0x16, 0xc7, 0x0f, 0x39, 0x30, 0x57, 0xf2, 0xaa, 0x8a, 0xd4, 0xcf, 0xc2, 0x04,
    0x92, 0xef, 0xb4, 0x6c, 0x71, 0xc0, 0x9f, 0x2c, 0x22, 0xdf, 0xc8, 0xef, 0xa3, 0x0e, 0x44, 0xdf,
    0xa4, 0xad, 0xff, 0x24, 0x02, 0x9b, 0x2c, 0xbe, 0xa2, 0x02, 0x5c, 0x00, 0xd6, 0x4e, 0x9d, 0x04,
    0xe2, 0x77, 0x8a, 0x19, 0x9b, 0x97, 0x6a, 0xe3, 0xf6, 0xdc, 0x9d, 0x46, 0x44, 0x9f, 0xa5, 0xe5,
    0x76, 0x51, 0x6b, 0xb0, 0x4a, 0x6a, 0xe3, 0xec, 0x85, 0x05, 0x03, 0x7c, 0x89, 0xdf, 0x3c, 0x42,
    0xe4, 0x53, 0xd6, 0xe3, 0x48, 0x2c, 0x81, 0x21, 0x38, 0xb1, 0x07, 0x9a, 0x40, 0x86, 0x28, 0xd3,
    0x6c, 0x32, 0x06, 0x60, 0xfb, 0x72, 0x44, 0x29, 0x32, 0xc5, 0x26, 0x01, 0x99, 0xfb, 0x69, 0xe6,
    0x15, 0x8b, 0x37, 0x9e, 0xfc, 0x6d, 0x69, 0x60, 0x3a, 0x19, 0x34, 0xf2, 0xed, 0xc1, 0x21, 0x53,
    0xe6, 0xe0, 0x9b, 0xed, 0x43, 0x69, 0xdb, 0x85, 0xfb, 0x98, 0x92, 0x05, 0x49, 0xe8, 0x00, 0x50,
    0xa3, 0x7a, 0xa6, 0x78, 0x4a, 0x99, 0xf1, 0x97, 0xff, 0x07, 0x2c, 0x14, 0x04, 0xa3, 0x4d, 0xed,
    0x95, 0x9b, 0xd3, 0xaf, 0x4d, 0xb5, 0xd0, 0x86, 0x85, 0x0e, 0x33, 0x0a, 0x08, 0xf7, 0xd5, 0xd5,
    0x89, 0x9b, 0x1f, 0xd0, 0xd7, 0xe3, 0xf5, 0xf0, 0xee, 0xc5, 0x4a, 0xa3, 0xfc, 0x30, 0x2d, 0x9f,
    0x74, 0xbb, 0x75, 0x21, 0x26, 0xcd, 0x38, 0x31, 0x86, 0xe6, 0x40, 0x76, 0x0b, 0x83, 0xd6, 0x6a,
    0x0d, 0xbf, 0xd3, 0x55, 0x96, 0xc4, 0xea, 0x02, 0xbd, 0x5f, 0x72, 0x32, 0xfa, 0x80, 0x0c, 0xd3,
    0xaa, 0xcc, 0xee, 0xe9, 0xbe, 0x80, 0x71, 0xca, 0x73, 0xf5, 0x4d, 0xcb, 0x6c, 0x64, 0xaf, 0xb8,
    0xed, 0x93, 0x97, 0xd4, 0x05, 0x3d, 0x7a, 0x19, 0xbc, 0x94, 0x8d, 0x12, 0x1c, 0x53, 0x43, 0x13,
    0x09, 0x8e, 0x78, 0x3f, 0xf2, 0x26, 0xeb, 0x86, 0x3f, 0x31, 0x42, 0xd7, 0x00, 0xa8, 0x9a, 0xbe,
    0x47, 0x1e, 0xa0, 0x3b, 0x42, 0x56, 0x67, 0x8c, 0x87, 0x57, 0x44, 0x7a, 0xa9, 0xf0, 0xc7, 0x06,
    0xbc, 0x1f, 0xe1, 0x54, 0xdd, 0xff, 0x6e, 0xa9, 0xd0, 0xce, 0x8b, 0xc7, 0xb4, 0x55, 0xea, 0x54,
    0xf1, 0xd6, 0xb5, 0x53, 0xf7, 0xb6, 0xdc, 0xd6, 0x36, 0x4c, 0x08, 0x4c, 0xdc, 0x10, 0x1f, 0x88,
    0x3e, 0x2e, 0x2b, 0x6a, 0x2b, 0xbd, 0x99, 0x61, 0x57, 0xd2, 0xec, 0x16, 0x43, 0xd1, 0xe9, 0x55,
    0xb2, 0x17, 0x53, 0x1e, 0x69, 0x87, 0xd2, 0x47, 0xe0, 0xc8, 0x82, 0x5b, 0xab, 0xbd, 0x55, 0x14,
    0x47, 0x6b, 0x96, 0x8b, 0x6a, 0x16, 0xe5, 0x0b, 0x13, 0x2e, 0x29, 0xb0, 0xe0, 0xdb, 0x1d, 0xd5,
    0xad, 0xbb, 0xa4, 0x05, 0x7e, 0xf8, 0xf0, 0x26, 0xd8, 0x82, 0xce, 0x7c, 0xcc, 0x88, 0x17, 0x1c,
    0x33, 0xc5, 0x2f, 0x01, 0x03, 0xb6, 0x28, 0x8d, 0x8d, 0x01, 0x04, 0x77, 0xd3, 0x14, 0xce, 0xbc,
    0x15, 0xa3, 0x42, 0xc5, 0xd3, 0x0c, 0x9a, 0xf1, 0xbd, 0x53, 0xf4, 0x4b, 0xad, 0x76, 0xe3, 0xf6,
    0x2e, 0x53, 0x18, 0xb0, 0xc6, 0x12, 0xc3, 0xef, 0xcb, 0x0c, 0xa3, 0x22, 0x59, 0xbf, 0x18, 0x7e,
    0x5f, 0xff, 0xe7, 0x3a, 0x10, 0xf9, 0xcd, 0xf9, 0x6e, 0x71, 0xb5, 0xa9, 0x95, 0x6f, 0x94, 0xdf,
    0x7e, 0x53, 0xe2, 0x20, 0x63, 0xd7, 0x08, 0xb0, 0x8e, 0x78, 0xcc, 0x85, 0x73, 0x98, 0x23, 0xbf,
    0x99, 0x0a, 0xaa, 0x22, 0xc2, 0xb8, 0xe5, 0x11, 0xe4, 0x0a, 0x23, 0xe8, 0x75, 0xa5, 0x8e, 0xf8,
    0xaf, 0x0b, 0xc4, 0xa2, 0xe1, 0xab, 0xf3, 0xf8, 0x41, 0x44, 0x31, 0x1f, 0x19, 0x72, 0x43, 0x19,
    0xd0, 0xcf, 0xab, 0x6e, 0xd5, 0x47, 0xe6, 0x36, 0x82, 0x2f, 0xdb, 0xc5, 0xad, 0x98, 0x41, 0xa7,
    0x2b, 0x1d, 0x52, 0x21, 0xe5, 0xb6, 0x39, 0x29, 0xc8, 0x31, 0x87, 0x08, 0xc8, 0x0b, 0xb0, 0x73,
    0xbb, 0x68, 0x45, 0xef, 0xe8, 0xb2, 0x32, 0xfd, 0x4a, 0xa8, 0xd8, 0x8e, 0x97, 0x72, 0x6b, 0x16,
    0x6d, 0x8c, 0x73, 0x85, 0x03, 0x05, 0xb5, 0x4f, 0xfc, 0xab, 0x86, 0x1e, 0xb5, 0x41, 0xed, 0xbe,
    0x73, 0x22, 0xcf, 0x7b, 0x42, 0x83, 0x04, 0x66, 0x32, 0x32, 0x24, 0x57, 0x2d, 0x98, 0x6b, 0x30,
    0xab, 0x25, 0xd5, 0x32, 0x4c, 0x3a, 0x22, 0x25, 0x1a, 0x9d, 0xfa, 0x7e, 0x3b, 0xc8, 0xed, 0xc2,
    0xd9, 0x37, 0x95, 0x5c, 0x9a, 0x40, 0x61, 0x7a, 0x0f, 0x19, 0xe3, 0x24, 0x85, 0x1f, 0xe2, 0x9f,
    0x20, 0xbe, 0x86, 0x66, 0xda, 0x3e, 0xd5, 0xea, 0x91, 0x8a, 0x2e, 0x48, 0x50, 0xe8, 0x51, 0xf4,
    0x7a, 0xd2, 0x95, 0xa8, 0x7d, 0x0e, 0x5f, 0x74, 0xfe, 0x95, 0x2d, 0xb7, 0x40, 0xc5, 0x91, 0x1f,
    0x4c, 0x51, 0x40, 0x5d, 0xdc, 0x9f, 0x41, 0xa7, 0x89, 0x7d, 0x8d, 0x36, 0x88, 0x70, 0xf5, 0x6f,
    0xb4, 0xd1, 0xb3, 0x64, 0x97, 0x62, 0x3c, 0x07, 0xab, 0x85, 0xe2, 0x93, 0x67, 0x77, 0x0d, 0x68,
    0xe5, 0x4e, 0xbb, 0x98, 0x33, 0xa5, 0x61, 0x7d, 0xa4, 0x8f, 0xca, 0x7f, 0xe6, 0x82, 0xcd, 0xef,
    0xa9, 0xbc, 0xad, 0x86, 0xf2, 0xcc, 0x2d, 0x2b, 0x1f, 0x8b, 0x70, 0x4f, 0xcc, 0x30, 0x07, 0x9e,
    0xdf, 0x01, 0x58, 0x75, 0xeb, 0xa6, 0xca, 0x2f, 0x4b, 0xf6, 0xcc, 0x90, 0x02, 0xff, 0x6f, 0xcb,
    0x23, 0xcc, 0x79, 0xa0, 0xbb, 0xf2, 0xaf, 0xae, 0x9f, 0xdd, 0xaf, 0xa4, 0x3e, 0x4b, 0x3c, 0xab,
    0x04, 0x7b, 0x34, 0x96, 0x2e, 0x40, 0x38, 0xac, 0xd2, 0xe9, 0x64, 0xb5, 0x57, 0x84, 0xe5, 0x5c,
    0xe8, 0xf9, 0x73, 0xec, 0xaf, 0x64, 0x7a, 0xd6, 0x4a, 0x8e, 0x17, 0x9b, 0xe8, 0xdb, 0x50, 0xb0,
    0xba, 0xa2, 0xcc, 0x38, 0xa4, 0x8d, 0xc9, 0x14, 0x5c, 0x5b, 0xce, 0x5f, 0xf9, 0x9d, 0x92, 0x3d,
    0x95, 0xcd, 0x43, 0xc3, 0x6f, 0x64, 0xf8, 0xbd, 0x4b, 0x2d, 0xa2, 0xd8, 0x35, 0xa9, 0x7c, 0x60,
    0x98, 0xe5, 0x29, 0xe7, 0xdb, 0x0a, 0x98, 0x9b, 0x3a, 0xea, 0x38, 0x3e, 0xab, 0xfe, 0xf4, 0xc4,
    0xa1, 0x96, 0xe5, 0x18, 0x86, 0x49, 0xa8, 0x5b, 0x4b, 0xf5, 0x66, 0xfd, 0xdc, 0x6e, 0xda, 0xed,
    0xf3, 0xd9, 0x72, 0xb1, 0x39, 0xff, 0x7c, 0x75, 0x75, 0x3e, 0x15, 0x29, 0xc1, 0xe5, 0xf5, 0x2e,
    0x9c, 0xa4, 0x63, 0xe4, 0xb5, 0xe5, 0x2d, 0x99, 0xd9, 0x0a, 0xa2, 0x3d, 0xd7, 0x77, 0x77, 0x81,
    0xa5, 0x30, 0xfe, 0x06, 0x24, 0x48, 0x5b, 0x42, 0x9f, 0x4e, 0x28, 0xcb, 0xe8, 0x43, 0x3f, 0x41,
    0xb8, 0xc1, 0xe9, 0x47, 0x53, 0x69, 0xfe, 0xb5, 0xea, 0xd5, 0xfc, 0xe9, 0x95, 0x51, 0x53, 0xec,
    0x5a, 0xa1, 0xf1, 0x16, 0x27, 0xf8, 0xf1, 0x93, 0x0b, 0xd0, 0xbe, 0x79, 0x68, 0x8e, 0x3f, 0xa3,
    0x08, 0x20, 0x61, 0xe4, 0xf6, 0x87, 0x28, 0x9f, 0x96, 0xb5, 0x21, 0x7d, 0x78, 0x99, 0xf1, 0x3d,
    0xa9, 0x91, 0x09, 0xc2, 0xa6, 0xf9, 0x0c, 0x60, 0x40, 0x4c, 0xc8, 0x33, 0x4a, 0xec, 0xa8, 0x75,
    0x89, 0x73, 0xf1, 0x3a, 0x9f, 0x9c, 0x10, 0xe7, 0xb2, 0xc4, 0xff, 0x9f, 0x4b, 0x10, 0xbf, 0x10,
    0x0e, 0xa8, 0xe7, 0xfc, 0x9d, 0x8c, 0xff, 0xe2, 0x1c, 0xde, 0x91, 0xa8, 0x9e, 0x1c, 0x0c, 0x91,
    0xc6, 0x08, 0x8f, 0xd3, 0xb0, 0x62, 0x7e, 0x8c, 0x20, 0x3f, 0xe2, 0x69, 0xf4, 0x99, 0x72, 0x9f,
    0x25, 0x8b, 0x09, 0xde, 0x71, 0x8a, 0xc7, 0x48, 0x39, 0x9f, 0x13, 0x65, 0x51, 0x49, 0x88, 0x41,
    0x18, 0xef, 0xaf, 0x78, 0x2e, 0x7f, 0x9b, 0x02, 0x02, 0xac, 0x23, 0xc9, 0x29, 0xec, 0xdd, 0x2f,
    0xcb, 0x29, 0x6f, 0x20, 0x22, 0xd1, 0x1a, 0x14, 0x1b, 0xbd, 0x8d, 0xf6, 0xac, 0xbf, 0x95, 0xb6,
    0xc8, 0x63, 0xbc, 0xdc, 0xe4, 0x29, 0x72, 0xfa, 0x87, 0x1f, 0x29, 0x42, 0xaf, 0xaf, 0x3b, 0x5e,
    0xc7, 0x91, 0x03, 0x96, 0xb2, 0xeb, 0xad, 0x5e, 0x57, 0x9c, 0x71, 0x8e, 0xdc, 0x4b, 0xd7, 0x7c,
    0xd2, 0x18, 0xb4, 0xca, 0xdb, 0x67, 0xad, 0xc9, 0x9e, 0xec, 0xdc, 0xda, 0x41, 0x23, 0xe7, 0x1c,
    0xc4, 0x9d, 0x60, 0x0c, 0x8d, 0xb5, 0xae, 0x2a, 0xf1, 0x26, 0xf7, 0xe4, 0xe7, 0x08, 0x47, 0xb5,
    0x43, 0x7a, 0x04, 0xd8, 0xa8, 0xd0, 0xf1, 0xea, 0xb9, 0x9a, 0x28, 0xc0, 0x14, 0xf6, 0xe5, 0xb4,
    0x33, 0x94, 0xb9, 0x03, 0xca, 0x5d, 0x1e, 0x23, 0x61, 0x0e, 0xff, 0x49, 0x4b, 0x83, 0x22, 0xce,
    0xcd, 0x39, 0xdd, 0x06, 0xc1, 0x32, 0xb2, 0x23, 0x8b, 0x75, 0xc5, 0x66, 0xc2, 0xdd, 0xe1, 0x14,
    0x26, 0x14, 0x92, 0xb3, 0x28, 0xc6, 0x84, 0x2e, 0x7d, 0x23, 0x9d, 0x2d, 0xd2, 0x19, 0xf4, 0x0e,
    0x70, 0xd3, 0xa6, 0x93, 0x23, 0x9e, 0xfc, 0xed, 0x24, 0xfd, 0x12, 0x62, 0x59, 0xef, 0x00, 0xf6,
    0x8f, 0xfd, 0x98, 0xb9, 0x6f, 0xca, 0xbe, 0x3b, 0x80, 0xd8, 0xb6, 0x8a, 0x39, 0x86, 0x17, 0xbd,
    0x18, 0x11, 0xc7, 0x0f, 0x2c, 0x4b, 0xb7, 0x82, 0x6d, 0x92, 0x8a, 0xc5, 0x49, 0xd2, 0xc2, 0x6c,
    0x3e, 0x35, 0xb0, 0x8f, 0xee, 0x50, 0x75, 0x68, 0x35, 0x0d, 0xb0, 0xaf, 0x5a, 0x06, 0xd3, 0x91,
    0x68, 0x2b, 0x81, 0xfa, 0x65, 0x42, 0xd1, 0x86, 0xc8, 0x6f, 0x8a, 0xea, 0x9c, 0xa2, 0x1d, 0x38,
    0x34, 0x6d, 0xe4, 0x32, 0x74, 0x2d, 0x69, 0x1f, 0xb3, 0x95, 0x42, 0x60, 0xc6, 0xac, 0x47, 0x40,
    0x6a, 0x92, 0xcc, 0x18, 0x1f, 0x9a, 0x22, 0xa6, 0x3a, 0x27, 0xc4, 0xad, 0xf8, 0xb5, 0x33, 0x4e,
    0x9e, 0x16, 0x11, 0x01, 0xaa, 0x0e, 0xe3, 0xc8, 0x7a, 0x45, 0x4c, 0x21, 0xb0, 0xc9, 0xf3, 0x23,
    0xda, 0x5b, 0x03, 0x41, 0xc7, 0xae, 0x27, 0xee, 0x11, 0xf0, 0x17, 0x5a, 0x8a, 0x50, 0xd0, 0xa6,
    0x7d, 0x86, 0xfb, 0x0b, 0xce, 0x78, 0xe2, 0xb6, 0xa2, 0x70, 0xb1, 0x4a, 0xd3, 0x44, 0xb1, 0x67,
    0xd6, 0x83, 0xee, 0x3f, 0x9a, 0x17, 0x58, 0x4a, 0x7c, 0x79, 0xe4, 0x7c, 0xbb, 0x21, 0x9f, 0x91,
    0x73, 0x07, 0x8c, 0x07, 0xcf, 0xea, 0xf6, 0x4a, 0xcd, 0x30, 0x01, 0xbb, 0xa5, 0xe0, 0x75, 0xa0,
    0xe0, 0xfe, 0x48, 0xa0, 0xf4, 0x5c, 0x7c, 0x91, 0xaf, 0xdb, 0x51, 0x51, 0x0c, 0x11, 0xb3, 0x72,
    0x70, 0x6d, 0xee, 0xb8, 0x31, 0x69, 0x3c, 0x2e, 0x9e, 0x30, 0x4a, 0xee, 0xbc, 0x4b, 0xc1, 0x52,
    0x1a, 0x39, 0x1b, 0x71, 0xa0, 0x94, 0x99, 0x24, 0x1d, 0x63, 0x77, 0xa0, 0xb3, 0x27, 0x39, 0xb9,
    0x28, 0x99, 0x46, 0x7c, 0x04, 0x8d, 0x06, 0x99, 0x46, 0x0a, 0x72, 0x29, 0x4d, 0x84, 0xaa, 0xf1,
    0x61, 0x3d, 0xa4, 0x5b, 0x25, 0x6f, 0x1e, 0xe1, 0x66, 0x3f, 0xff, 0x10, 0x9e, 0x3c, 0x10, 0x0d,
    0x2c, 0x06, 0x47, 0x14, 0x5a, 0x60, 0xec, 0xe5, 0xe3, 0x01, 0x81, 0xd5, 0x75, 0xf6, 0x39, 0x2e,
    0xb4, 0x52, 0x1d, 0x30, 0x9d, 0x76, 0xbe, 0x84, 0x89, 0xd8, 0x8a, 0x37, 0x0c, 0x63, 0x17, 0xa2,
    0x81, 0x09, 0xc7, 0x2b, 0xb6, 0x65, 0xd9, 0xf6, 0x6d, 0xa5, 0x20, 0x00, 0xd9, 0xba, 0x44, 0x48,
    0x8a, 0x8a, 0x6d, 0xe1, 0xfd, 0xf9, 0xa8, 0x20, 0x53, 0x44, 0xfa, 0x27, 0xf8, 0x18, 0x14, 0x76,
    0x90, 0x4e, 0xbe, 0x44, 0x27, 0xf1, 0x48, 0xa9, 0xf2, 0x8c, 0x75, 0x92, 0xe2, 0x28, 0xae, 0x04,
    0x76, 0xab, 0x8c, 0x18, 0x97, 0x9d, 0x78, 0x0c, 0xcd, 0xee, 0xe8, 0xad, 0xe5, 0x64, 0xf8, 0x11,
    0x98, 0xeb, 0x16, 0xd6, 0x76, 0xcc, 0xb9, 0xab, 0x9a, 0x98, 0xf5, 0x37, 0x34, 0x46, 0x69, 0x5d,
    0x4d, 0x76, 0x31, 0x41, 0x83, 0x56, 0x0a, 0x72, 0x69, 0x75, 0x35, 0x5d, 0x45, 0x97, 0xf4, 0xcd,
    0xd0, 0xb3, 0xd4, 0x20, 0x8c, 0xd0, 0x9f, 0xfe, 0xbf, 0x5e, 0x13, 0xe4, 0x3c, 0x46, 0xf4, 0x4c,
    0xc4, 0xd7, 0x36, 0x7b, 0x3b, 0xa9, 0x91, 0xf7, 0xcf, 0xc2, 0x07, 0xbe, 0x7d, 0x35, 0x06, 0xf5,
    0x3f, 0x86, 0xef, 0x10, 0x51, 0x25, 0x31, 0xfa, 0x67, 0x83, 0x6f, 0xf1, 0x86, 0x68, 0x9a, 0x6f,
    0xca, 0x0d, 0x4c, 0xb3, 0xba, 0x47, 0x70, 0x56, 0x19, 0xe4, 0x5b, 0xe8, 0x3e, 0xe6, 0x29, 0x7e,
    0x55, 0x8b, 0x8f, 0x4f, 0xbd, 0x8a, 0x1d, 0xe9, 0x24, 0xd8, 0xd9, 0xc1, 0x60, 0x09, 0xfa, 0x84,
    0x8b, 0x99, 0xcf, 0x40, 0x36, 0x1f, 0x64, 0xab, 0x4b, 0x6a, 0x09, 0xd0, 0x39, 0xf3, 0x09, 0x7d,
    0x85, 0xbc, 0x7f, 0xf8, 0x09, 0xa3, 0xde, 0xad, 0x9a, 0x18, 0xd7, 0xc0, 0xfd, 0xf9, 0x86, 0x9a,
    0x45, 0x18, 0x70, 0xc4, 0x2d, 0xae, 0x61, 0xa8, 0x93, 0x2a, 0x8f, 0xfc, 0x42, 0x36, 0xdc, 0x95,
    0xaf, 0xc6, 0x9b, 0x98, 0x15, 0x5e, 0x00, 0x00, 0x43, 0x37, 0x37, 0x0f, 0xa0, 0xf1, 0x8e, 0x43,
    0xa3, 0x64, 0xcd, 0x0b, 0xaf, 0x64, 0x95, 0x24, 0x41, 0x37, 0x88, 0xc7, 0xd5, 0x34, 0x71, 0x42,
    0x7e, 0x7f, 0xf9, 0xa8, 0xa0, 0x4b, 0x57, 0x89, 0x3a, 0xd8, 0xed, 0x29, 0xe8, 0x3f, 0x2b, 0x65,
    0x96, 0x33, 0xb5, 0x01, 0xfc, 0x5d, 0x9d, 0x08, 0x55, 0x8e, 0x18, 0xc1, 0x3a, 0x32, 0x90, 0x14,
    0x79, 0x64, 0x46, 0x90, 0xf5, 0x80, 0x5a, 0x21, 0x27, 0xb8, 0x0e, 0xfb, 0x45, 0x84, 0x29, 0x36,
    0x7e, 0x84, 0xd8, 0x35, 0x9f, 0xd5, 0x37, 0xf0, 0xc5, 0xfa, 0xfa, 0x70, 0xcc, 0x62, 0x39, 0xff,
    0x76, 0xa3, 0x78, 0xd8, 0x14, 0x6b, 0x72, 0x52, 0xe9, 0xb6, 0xd8, 0x23, 0xd8, 0xaf, 0xc9, 0x66,
    0x90, 0x93, 0x1f, 0x34, 0x89, 0x11, 0xd7, 0x67, 0xc9, 0x7b, 0x7c, 0x83, 0xdb, 0x84, 0x06, 0x8b,
    0x3e, 0x27, 0xac, 0x1d, 0x00, 0xb0, 0x76, 0x51, 0xf4, 0x7c, 0x73, 0xc4, 0x8f, 0x26, 0xfa, 0x65,
    0xa5, 0x3e, 0x2e, 0x35, 0x66, 0x2f, 0x69, 0x92, 0xd5, 0x00, 0xfe, 0xcc, 0x42, 0xb7, 0x09, 0xc0,
    0xb5, 0x92, 0xf0, 0x11, 0x6d, 0xce, 0xe0, 0x64, 0x1a, 0x1e, 0x05, 0xe0, 0x4d, 0xc8, 0x76, 0xf4,
    0xf3, 0xdc, 0x18, 0x74, 0x11, 0xe8, 0x2d, 0xe6, 0x4c, 0x1c, 0x74, 0xa8, 0x58, 0x33, 0xb1, 0x84,
    0x7f, 0x6a, 0x06, 0x1d, 0xd8, 0xf6, 0x42, 0xa7, 0x66, 0x15, 0xbd, 0x9f, 0xb3, 0x70, 0xbe, 0x5e,
    0x36, 0xee, 0x69, 0x98, 0x35, 0x1b, 0xff, 0x11, 0x11, 0xd9, 0x43, 0xf9, 0xfb, 0x39, 0x70, 0x1d,
    0xe1, 0x88, 0x21, 0x7d, 0x99, 0x23, 0xce, 0x2a, 0x87, 0x39, 0x20, 0x51, 0xf6, 0xbe, 0x03, 0x8c,
];

const T_DICT2X: &[u8] = &[
    0x28, 0xb5, 0x2f, 0xfd, 0x60, 0xe8, 0x0a, 0x95, 0x1f, 0x00, 0x84, 0x3e, 0xf8, 0x09, 0xf4, 0x24,
    0x5b, 0xcc, 0x3d, 0x16, 0x99, 0x09, 0x30, 0xe7, 0x17, 0x40, 0xd5, 0x66, 0x27, 0x2a, 0x7d, 0xa7,
    0xe9, 0xe8, 0x4c, 0x69, 0xdd, 0xf3, 0x66, 0x9e, 0x8b, 0x04, 0xec, 0x12, 0x48, 0xd7, 0x8b, 0xae,
    0x93, 0x46, 0xcc, 0x5b, 0x57, 0x97, 0xec, 0xef, 0xb6, 0x57, 0x92, 0x2c, 0xef, 0xd5, 0x35, 0x21,
    0x85, 0xf8, 0xc2, 0xc2, 0xde, 0x4a, 0xbe, 0x8e, 0xd7, 0xa5, 0x10, 0x45, 0xfc, 0x73, 0xd7, 0xc3,
    0x12, 0xed, 0x9e, 0xd7, 0xf8, 0x03, 0x65, 0xe8, 0x08, 0xb2, 0x9d, 0x21, 0x4c, 0xb7, 0x23, 0x22,
    0xb9, 0xf5, 0xaa, 0x91, 0xf4, 0x66, 0xac, 0xfb, 0xb2, 0x7b, 0xe5, 0x65, 0xb5, 0x4e, 0x79, 0x93,
    0x6f, 0x70, 0x1a, 0xd7, 0x78, 0x93, 0xca, 0x6e, 0x31, 0xcf, 0xb0, 0x58, 0x51, 0xc5, 0x16, 0x1b,
    0xef, 0xc6, 0xb7, 0x1a, 0x7d, 0x37, 0x5c, 0x23, 0xe0, 0xb7, 0x20, 0x93, 0x5e, 0x7a, 0x3f, 0xa7,
    0x8b, 0x59, 0x96, 0xd2, 0xaf, 0x6f, 0xba, 0x3f, 0xa0, 0x94, 0x25, 0x2c, 0xd9, 0x96, 0xc9, 0x51,
    0xf9, 0xd8, 0x3e, 0x66, 0x6e, 0xdf, 0xc1, 0xc8, 0x74, 0xe2, 0xd4, 0x07, 0x62, 0x3b, 0xa6, 0x3e,
    0xd4, 0x8c, 0x09, 0xb8, 0x12, 0xf2, 0x78, 0x74, 0x75, 0x8e, 0x90, 0xeb, 0xf2, 0xe1, 0x5f, 0x96,
    0xeb, 0x09, 0x88, 0xba, 0x00, 0x94, 0x9d, 0xaa, 0x11, 0x47, 0x60, 0xa0, 0xfa, 0x92, 0x8a, 0xcd,
    0x07, 0xb4, 0x0b, 0x66, 0xea, 0xa1, 0x4d, 0x53, 0xe8, 0x84, 0xe0, 0x61, 0x6f, 0x0b, 0xc3, 0x5c,
    0xcd, 0x05, 0xc4, 0x85, 0x5b, 0xd5, 0xf9, 0xfb, 0x74, 0x2e, 0x92, 0xe2, 0x8a, 0x25, 0xf7, 0xd8,
    0x37, 0x72, 0x23, 0xbc, 0x87, 0xdb, 0x33, 0xaa, 0x6f, 0x2a, 0x26, 0x32, 0x21, 0xe2, 0xa9, 0x6b,
    0xb8, 0x0a, 0x5b, 0xc9, 0x2c, 0x1b, 0xde, 0x8b, 0xcd, 0x3d, 0x25, 0x55, 0x9a, 0x83, 0xeb, 0xd1,
    0x86, 0x07, 0xa8, 0x79, 0xcb, 0x43, 0xb5, 0x6a, 0x71, 0xaa, 0x5e, 0xbb, 0x92, 0xfc, 0xbf, 0x31,
    0x64, 0xae, 0x64, 0x75, 0x5f, 0x60, 0xfa, 0x6d, 0x1f, 0xe7, 0x06, 0x07, 0x86, 0xd9, 0x73, 0xb9,
    0x90, 0x41, 0xa8, 0x3e, 0x46, 0x58, 0x96, 0xe1, 0x40, 0x4a, 0xe9, 0xff, 0x3f, 0x93, 0x81, 0x37,
    0x29, 0xa1, 0xa5, 0x05, 0xae, 0x06, 0x4f, 0x82, 0x98, 0x5c, 0x2a, 0x8e, 0x16, 0x82, 0x41, 0xb5,
    0xdf, 0x7b, 0x9f, 0x29, 0x81, 0x5c, 0x83, 0xc2, 0xf5, 0x1d, 0xd2, 0x95, 0x42, 0x00, 0x7b, 0x84,
    0x8b, 0x80, 0x0c, 0xcd, 0xf0, 0x32, 0xd9, 0x15, 0xd3, 0x0f, 0xf3, 0x6e, 0x04, 0x25, 0xb5, 0xd6,
    0xaf, 0x79, 0x20, 0x09, 0x52, 0xac, 0xf3, 0xff, 0x19, 0xce, 0xa1, 0xdc, 0xa2, 0x61, 0x73, 0xea,
    0xde, 0x02, 0xc8, 0xbf, 0x2f, 0x95, 0xb1, 0x90, 0x16, 0x37, 0x59, 0x04, 0x5e, 0xb9, 0x34, 0x73,
    0xf7, 0x35, 0x78, 0x7e, 0x63, 0x89, 0x07, 0xc0, 0xfe, 0xab, 0x5c, 0xd3, 0x92, 0x5c, 0xac, 0x7e,
    0x14, 0x12, 0xa7, 0x24, 0xad, 0x97, 0xbf, 0x4c, 0xed, 0xb0, 0x56, 0x75, 0x9c, 0x88, 0xb1, 0xbd,
    0x7c, 0x38, 0xbf, 0xe2, 0x22, 0x80, 0x53, 0xdf, 0xf5, 0x92, 0x69, 0x5f, 0xc8, 0x4f, 0x27, 0x1f,
    0x9e, 0xc1, 0x08, 0x43, 0x1b, 0x14, 0x1d, 0xd2, 0x29, 0x60, 0x9f, 0xfc, 0xba, 0x87, 0xfe, 0x4a,
    0x11, 0xd1, 0x28, 0x5c, 0xc7, 0xe7, 0x3d, 0x9c, 0x4d, 0x82, 0x88, 0x4a, 0x7f, 0x9b, 0x59, 0x82,
    0x41, 0x9e, 0x7e, 0x88, 0x9e, 0x36, 0x9d, 0x10, 0x3f, 0xd9, 0x51, 0x62, 0x09, 0xf1, 0x3e, 0x76,
    0xee, 0x33, 0xaa, 0x1f, 0xdd, 0xd0, 0x20, 0xba, 0x03, 0x9c, 0x81, 0xe7, 0xe1, 0xd6, 0x1f, 0xb9,
    0x84, 0x77, 0x88, 0xba, 0x63, 0x78, 0x78, 0x72, 0x26, 0x65, 0x53, 0xff, 0x2b, 0x92, 0x02, 0x60,
    0xe4, 0x00, 0xc4, 0x4a, 0xb7, 0x75, 0x13, 0xcc, 0x5c, 0x21, 0x32, 0x00, 0xc4, 0x3f, 0x73, 0x12,
    0x03, 0x58, 0x82, 0x37, 0xc4, 0x3f, 0xc0, 0xfc, 0x0d, 0xb9, 0x16, 0x4f, 0xd1, 0xff, 0xe4, 0xad,
    0xd7, 0x19, 0x63, 0xdb, 0x42, 0xe0, 0x0e, 0xb5, 0xdf, 0x19, 0xd9, 0x37, 0xc7, 0x15, 0x2c, 0x06,
    0xba, 0xa4, 0xbc, 0xa9, 0xb1, 0xe6, 0xbd, 0x5f, 0xbe, 0xa4, 0x39, 0x99, 0x77, 0xc2, 0x5a, 0x7f,
    0x88, 0xf9, 0x56, 0x14, 0x2a, 0xd7, 0xd2, 0x56, 0x1a, 0x94, 0xe6, 0xc8, 0xe1, 0xf1, 0x7f, 0x58,
    0xf8, 0xe9, 0x4a, 0x83, 0x99, 0x98, 0xad, 0xd2, 0x00, 0xe2, 0x27, 0x23, 0x1b, 0x59, 0x04, 0xbc,
    0x0d, 0xb6, 0x1e, 0x26, 0x8f, 0xce, 0xe0, 0xd2, 0x54, 0x73, 0x99, 0x02, 0x7c, 0xe4, 0x1d, 0xe6,
    0x4d, 0x56, 0xf7, 0x16, 0x46, 0xe1, 0x5b, 0x0c, 0x37, 0x53, 0x3c, 0x5d, 0xfe, 0xc7, 0x13, 0x81,
    0x1d, 0x01, 0xd5, 0x70, 0x72, 0x14, 0x64, 0xd0, 0xc9, 0xf2, 0x84, 0xc3, 0x5a, 0x27, 0x89, 0x12,
    0xc6, 0x5f, 0x81, 0xf8, 0x3d, 0x2e, 0x15, 0x58, 0x0d, 0x53, 0x04, 0x3c, 0x68, 0xfb, 0xf6, 0x0b,
    0xf4, 0x8b, 0xbe, 0x8f, 0x21, 0x98, 0x2d, 0x6f, 0x78, 0x6d, 0xdf, 0xda, 0x55, 0x75, 0x31, 0x19,
    0x8d, 0x3b, 0x2b, 0xc4, 0x65, 0x7f, 0x6c, 0xf8, 0xb7, 0xd4, 0xc4, 0x62, 0xad, 0x27, 0xdc, 0x29,
    0xc0, 0xd9, 0xdc, 0x02, 0xf9, 0x0e, 0x41, 0x36, 0xf3, 0x11, 0x09, 0x0e, 0x61, 0x2c, 0x1b, 0x4a,
    0xac, 0x1a, 0x57, 0xe7, 0x11, 0xfe, 0x2f, 0x72, 0x0e, 0xa1, 0xf1, 0x06, 0x4c, 0x96, 0x69, 0xd0,
    0xe9, 0xe2, 0x75, 0x0a, 0xc8, 0xb0, 0xaa, 0x82, 0x2a, 0xcb, 0x24, 0xc9, 0x60, 0x7d, 0x7b, 0x9e,
    0x59, 0x84, 0x98, 0x9d, 0x40, 0x85, 0x7f, 0xf7, 0x86, 0x86, 0x89, 0x86, 0xbc, 0x77, 0x6a, 0x66,
    0x2a, 0x5a, 0xe5, 0xc4, 0xda, 0xa5, 0xa6, 0x3b, 0xc6, 0xe3, 0x95, 0x1f, 0x30, 0x6e, 0x15, 0xbb,
    0xf2, 0xac, 0xc2, 0x18, 0x71, 0xf5, 0x67, 0xf7, 0x94, 0xad, 0x33, 0xa0, 0x11, 0xfe, 0xeb, 0xe2,
    0x02, 0x99, 0xb2, 0xce, 0x72, 0x60, 0x3b, 0x3e, 0x8f, 0x27, 0x0b, 0x2a, 0x4b, 0xa3, 0xda, 0x2e,
    0xea, 0x9d, 0x08, 0x4e, 0x55, 0x12, 0x7b, 0xa4, 0x04, 0x8a, 0xcd, 0x31, 0xee, 0xb9, 0xd9, 0x3b,
    0x50, 0x56, 0xd3, 0x7c, 0x39, 0x54, 0x12, 0x3d, 0xd8, 0x0a, 0xed, 0x34, 0x47, 0xb6, 0x99, 0x97,
    0x09, 0xe9, 0xdc, 0x00, 0x3b, 0xc4, 0xbc, 0xf3, 0x77, 0x92, 0xa6, 0x1e, 0x56, 0x05, 0x84, 0xf7,
    0xa6, 0x52, 0x15, 0x6f, 0x59, 0x83, 0x4d, 0x2e, 0x57, 0x7f, 0xa8, 0x6f, 0xad, 0x5f, 0x00, 0x22,
    0x78, 0xaa, 0xd3, 0x5e, 0x33, 0x10, 0x54, 0xfc, 0xba, 0xba, 0x41, 0x38, 0x2b, 0xbe, 0x65, 0x9c,
    0x66, 0x1d, 0xfc, 0x15, 0xd5, 0x1a, 0x63, 0x35, 0x4e, 0x58, 0xcb, 0x0a, 0x50, 0xf9, 0xd5, 0xf3,
    0x03, 0x6e, 0x08, 0xee, 0x63, 0xc7, 0x8d, 0xb2, 0x70, 0x91, 0x83, 0xe5, 0xd1, 0x20, 0x51, 0xe5,
    0x5f, 0x3d, 0x42, 0xb8, 0x06, 0x9a, 0x13, 0xee, 0x61, 0x25, 0xe1, 0xd8, 0x17, 0xc4, 0xa6, 0x32,
    0x9a, 0x97, 0xe5, 0x30, 0x8f, 0xe7, 0x3b, 0x87, 0x4d, 0xe1, 0xdd, 0xbd, 0x36, 0x14, 0x5c, 0xbe,
    0x33, 0xe9, 0x5e, 0x7d, 0x06, 0x48, 0xc0, 0xdc, 0x99, 0x94, 0xba, 0x53, 0x66, 0x2a, 0x2d, 0x2f,
    0xc4, 0xa2, 0x43, 0x9b, 0x94, 0xe6, 0x7a, 0xe0, 0xa6, 0xc7, 0x25, 0x73, 0x79, 0x96, 0x7b, 0x47,
    0xd2, 0x74, 0x5a, 0xe7, 0x01, 0x00, 0xe8, 0xfb, 0x5f, 0xdf, 0x0f, 0xd3, 0x28, 0xb5, 0x2f, 0xfd,
    0x60, 0xe8, 0x0a, 0x95, 0x1f, 0x00, 0x84, 0x3e, 0xbf, 0x47, 0x8b, 0x64, 0x09, 0x02, 0x05, 0xf8,
    0x97, 0x1c, 0x87, 0xa8, 0x90, 0xd8, 0xdd, 0xa5, 0xc3, 0x1d, 0x99, 0x81, 0x11, 0x70, 0x68, 0xab,
    0x92, 0x52, 0x60, 0xae, 0x7d, 0x21, 0x46, 0x7f, 0x5f, 0x96, 0xb4, 0x1f, 0xb5, 0x2e, 0x01, 0xa8,
    0xe7, 0x13, 0x3c, 0xe7, 0x89, 0xbe, 0xef, 0xfd, 0x6f, 0x7f, 0xd6, 0x38, 0x36, 0x19, 0xb6, 0xbb,
    0xc9, 0xfe, 0x5c, 0xc7, 0xb2, 0x2e, 0xa7, 0xa9, 0x98, 0x9f, 0xe0, 0xc0, 0x26, 0x8c, 0xd0, 0x1b,
    0xeb, 0x41, 0xe6, 0x42, 0xfb, 0x77, 0xa6, 0x58, 0xa2, 0x9a, 0x68, 0x91, 0x17, 0xe9, 0x25, 0xc0,
    0xc2, 0xaa, 0xb5, 0x17, 0xad, 0xe3, 0x7a, 0x33, 0x67, 0x62, 0xee, 0xb2, 0x6f, 0x24, 0x35, 0x80,
    0x6d, 0xbe, 0x18, 0x30, 0x59, 0x2d, 0xb8, 0x71, 0xef, 0xaf, 0x08, 0xec, 0x1b, 0x55, 0x8b, 0xed,
    0x96, 0xda, 0x7c, 0xa3, 0xba, 0x47, 0x0d, 0x11, 0x5a, 0xc8, 0x3e, 0x40, 0xa2, 0xe9, 0x93, 0x43,
    0x63, 0xd4, 0x15, 0xfd, 0x69, 0xb1, 0x82, 0xa1, 0xa3, 0xff, 0x11, 0x9c, 0xac, 0x90, 0xc5, 0x6a,
    0xc3, 0xbf, 0x62, 0xb2, 0x08, 0x2d, 0x85, 0xce, 0x4a, 0xec, 0x6d, 0x54, 0xdc, 0x28, 0x15, 0xdb,
    0x75, 0x7e, 0x20, 0xa9, 0xa4, 0x2e, 0x17, 0x33, 0xb6, 0xf7, 0x63, 0xc2, 0x6f, 0x64, 0x3c, 0xc0,
    0x60, 0x2d, 0x46, 0x96, 0x29, 0xea, 0x77, 0x0f, 0xc4, 0xf1, 0x74, 0x4d, 0xa4, 0x9d, 0xd5, 0x57,
    0x24, 0x0b, 0x6f, 0x7c, 0x2d, 0xd5, 0xb3, 0xff, 0x49, 0x9c, 0xdf, 0x64, 0xe6, 0xd2, 0x03, 0xec,
    0xfb, 0x7d, 0x67, 0xd0, 0x2a, 0xdf, 0x0c, 0x8e, 0x76, 0x50, 0x3d, 0x83, 0x0b, 0x89, 0x6e, 0x14,
    0x69, 0x09, 0x3b, 0x63, 0x0e, 0xb1, 0x3b, 0x17, 0xac, 0x74, 0x62, 0x55, 0xe5, 0xc6, 0xfe, 0x38,
    0x06, 0xe1, 0x1d, 0xfb, 0x32, 0x67, 0xde, 0xc5, 0x46, 0x3e, 0xa3, 0x99, 0x31, 0x17, 0xee, 0x3c,
    0xa6, 0x1c, 0x80, 0xad, 0x55, 0x81, 0xf4, 0x38, 0x68, 0x2f, 0x66, 0x29, 0x76, 0x9d, 0xe2, 0xd9,
    0x9f, 0xfa, 0x7f, 0x55, 0xfc, 0x3c, 0xa4, 0x88, 0xf8, 0xd0, 0x8a, 0x07, 0x21, 0x29, 0x4f, 0x41,
    0x49, 0xe5, 0xf2, 0xcf, 0x44, 0x84, 0x7c, 0xf0, 0xef, 0xb1, 0x21, 0xf3, 0xac, 0xe3, 0x55, 0xeb,
    0xeb, 0xb3, 0xff, 0x96, 0x64, 0xf1, 0xe9, 0x79, 0xf9, 0xdd, 0x6e, 0x1a, 0xb3, 0x38, 0xb4, 0x6f,
    0xbd, 0x2e, 0x96, 0xc6, 0xf7, 0x75, 0xd3, 0x20, 0xff, 0xe4, 0xd7, 0x77, 0x72, 0xcd, 0x58, 0x16,
    0x65, 0x75, 0x2d, 0x1c, 0x3a, 0x74, 0x96, 0x92, 0x11, 0x6b, 0x4e, 0x9a, 0x82, 0xe4, 0x68, 0x50,
    0x6a, 0xf2, 0xf3, 0x4c, 0xa9, 0xc5, 0x15, 0x19, 0x6e, 0x61, 0xa8, 0x15, 0xd1, 0xc1, 0x33, 0x99,
    0xc7, 0x60, 0x51, 0x2a, 0xfb, 0x11, 0x6a, 0x42, 0xed, 0x5a, 0x69, 0xd2, 0x32, 0x9d, 0xda, 0x5c,
    0xd0, 0x1b, 0x9a, 0x7a, 0x79, 0xd6, 0x50, 0xbf, 0xbc, 0xc7, 0xa6, 0x2b, 0xc8, 0x7a, 0xc5, 0x87,
    0x84, 0xca, 0xe1, 0x51, 0x99, 0xc9, 0xc1, 0x51, 0x14, 0x21, 0xf7, 0x6c, 0xf2, 0x1c, 0x84, 0xc5,
    0xef, 0xf8, 0x07, 0x28, 0x31, 0x2c, 0x61, 0x77, 0xe1, 0xb8, 0x51, 0xdd, 0x56, 0x63, 0xbe, 0xe5,
    0xbb, 0x45, 0xe0, 0x45, 0xcd, 0xd8, 0xe1, 0x71, 0xd5, 0x13, 0xb5, 0x00, 0x09, 0xab, 0xbe, 0xb6,
    0xc3, 0xe3, 0x06, 0x25, 0xde, 0x37, 0xd9, 0xc2, 0xd8, 0x09, 0x2a, 0x64, 0x2f, 0xbe, 0x77, 0x05,
    0xc5, 0x15, 0xd9, 0xc7, 0xab, 0xbe, 0x2d, 0x40, 0xc1, 0x01, 0xe7, 0x6b, 0xa2, 0x31, 0xc9, 0x03,
    0xaf, 0xf1, 0x7d, 0xe6, 0x5e, 0x1c, 0xe8, 0x71, 0x3d, 0x7f, 0x0d, 0x49, 0x4f, 0xc1, 0x69, 0xbd,
    0x5d, 0xe5, 0x68, 0xc8, 0x37, 0x0e, 0xe7, 0xc5, 0xcc, 0xac, 0x60, 0xdb, 0x2b, 0x23, 0xaa, 0x19,
    0x60, 0x19, 0x0a, 0xe4, 0xe7, 0x39, 0x42, 0x49, 0xd4, 0x66, 0x50, 0xb6, 0xc6, 0x77, 0x54, 0x72,
    0xce, 0xda, 0x37, 0xaf, 0x4a, 0x98, 0x0c, 0x46, 0xe6, 0x08, 0x86, 0x41, 0xc5, 0xa5, 0xbd, 0x9d,
    0x64, 0xd4, 0xdc, 0xde, 0x81, 0xcb, 0x96, 0x2f, 0x15, 0x73, 0xa0, 0xf1, 0x1e, 0x20, 0xd6, 0x18,
    0x33, 0x8c, 0x50, 0x39, 0x29, 0x0b, 0x40, 0xb3, 0x9f, 0xdb, 0x8d, 0xe1, 0xe1, 0xc3, 0x85, 0xd8,
    0x30, 0x92, 0x99, 0xa4, 0x55, 0x25, 0x39, 0x0c, 0xda, 0x18, 0xfd, 0x1f, 0x04, 0x36, 0x00, 0x4c,
    0x66, 0xcd, 0x71, 0x12, 0x07, 0xad, 0x54, 0x1d, 0x33, 0xd1, 0x57, 0x04, 0x1e, 0x7e, 0xe0, 0xce,
    0x0c, 0xc7, 0x7e, 0xe7, 0x52, 0x05, 0x5a, 0x56, 0xbc, 0x3a, 0xd0, 0xe6, 0x1f, 0xe7, 0xe0, 0x72,
    0x71, 0x99, 0xf2, 0x9d, 0x19, 0xb4, 0xfc, 0xdd, 0x59, 0x74, 0x4c, 0x8f, 0x1b, 0x1e, 0x7e, 0x6c,
    0x5b, 0xb3, 0x13, 0x46, 0x92, 0x76, 0xee, 0xda, 0x81, 0xef, 0xab, 0x95, 0x68, 0x21, 0xb4, 0x4f,
    0x81, 0x28, 0x45, 0x23, 0x29, 0x65, 0x3e, 0xd4, 0xf9, 0xb1, 0x68, 0xab, 0x5d, 0x50, 0xfa, 0xd3,
    0x16, 0x1d, 0xb3, 0x5f, 0xe1, 0x57, 0x76, 0x7e, 0x73, 0xbc, 0xce, 0x6c, 0xa5, 0x4b, 0xaa, 0x75,
    0x6a, 0xf3, 0xe9, 0x42, 0x81, 0x4d, 0x5e, 0xfe, 0x97, 0x0d, 0x4a, 0x93, 0xe8, 0x66, 0xe1, 0xff,
    0x18, 0x40, 0xd7, 0x04, 0x85, 0x6b, 0xb2, 0x9b, 0x21, 0xec, 0x0a, 0xdc, 0x78, 0x32, 0x2f, 0x1f,
    0x1d, 0xea, 0xf5, 0x52, 0xf5, 0xf7, 0xb2, 0xa3, 0x79, 0xbe, 0xe3, 0x8d, 0xe4, 0xa7, 0x6a, 0x44,
    0x17, 0x2b, 0x83, 0x32, 0x08, 0x78, 0x85, 0xfa, 0x8a, 0x87, 0xff, 0xf7, 0xdc, 0x60, 0x4e, 0xf0,
    0x8e, 0x0f, 0x27, 0x06, 0x1b, 0x9b, 0x7c, 0xc6, 0x07, 0x8e, 0xc7, 0xb8, 0x59, 0xc6, 0xb9, 0xb1,
    0x7c, 0x29, 0x3c, 0x1b, 0x81, 0xf6, 0x14, 0xbe, 0xa6, 0x4c, 0x96, 0x27, 0xad, 0x8f, 0x7c, 0x89,
    0xf5, 0xb9, 0xfb, 0x80, 0x0d, 0xb3, 0x04, 0xf9, 0x26, 0xc0, 0x63, 0x70, 0x56, 0x54, 0x37, 0xd5,
    0xae, 0x35, 0xf4, 0x4d, 0xac, 0x54, 0x34, 0x4e, 0xfc, 0x16, 0x5a, 0x90, 0xd5, 0x35, 0xb1, 0xf0,
    0x73, 0x39, 0xd8, 0x8b, 0x30, 0x90, 0x0c, 0xae, 0x58, 0x12, 0xdc, 0x3a, 0x57, 0xc0, 0x2f, 0xb1,
    0xdf, 0x75, 0x86, 0x04, 0x56, 0x52, 0x41, 0x27, 0x08, 0xc4, 0xd6, 0x04, 0xe7, 0xc2, 0x09, 0xfb,
    0x15, 0x16, 0xc5, 0x5f, 0xbc, 0x2c, 0xd7, 0xf4, 0x2e, 0xa5, 0xad, 0xa8, 0x1d, 0x47, 0x55, 0x9e,
    0xd9, 0xd6, 0x1e, 0x5a, 0xb2, 0x11, 0xed, 0x93, 0x44, 0x07, 0x16, 0x08, 0xdb, 0x41, 0x97, 0xd1,
    0x67, 0x74, 0xbc, 0x43, 0x89, 0xe0, 0xf4, 0x0a, 0x6d, 0x8f, 0x9b, 0xe6, 0xef, 0x28, 0xae, 0xc5,
    0x0a, 0xcb, 0xcc, 0xe8, 0x44, 0xb8, 0xd9, 0x80, 0x01, 0x0b, 0x9e, 0x8b, 0x90, 0xc4, 0x45, 0x13,
    0xa2, 0x3b, 0xca, 0x11, 0xfb, 0xe7, 0x26, 0x2e, 0x1d, 0x5b, 0xa2, 0x0a, 0x95, 0x7f, 0x6f, 0xfe,
    0x47, 0x76, 0x5f, 0x53, 0x9d, 0xd9, 0x0a, 0xda, 0xd1, 0x92, 0xbd, 0x77, 0x64, 0xfb, 0x03, 0xc7,
    0xa6, 0x8a, 0x13, 0x37, 0x92, 0x87, 0xed, 0xcb, 0xa0, 0xf1, 0xdd, 0x43, 0xb0, 0xd9, 0xf5, 0x4e,
    0xe6, 0x33, 0x27, 0x64, 0x73, 0xd6, 0x53, 0xdc, 0xac, 0x9d, 0x21, 0x3c, 0x33, 0x94, 0x8a, 0xbe,
    0xcc, 0x61, 0x29, 0xa6, 0x50, 0xf3, 0x31, 0xf7, 0xe3, 0x6a, 0xab, 0x95, 0xcd, 0xde, 0xfa, 0xd4,
    0x01, 0x00, 0xe8, 0xfb, 0x5f, 0xdf, 0x0f, 0xd3,
];

const X_DICT2X_I7_HEAD: [(usize, usize, usize, i32); 8] = [
    (3, 7, 0, 0),
    (1006, 7, 0, 0),
    (999, 7, 0, 0),
    (992, 7, 0, 0),
    (985, 7, 0, 0),
    (978, 7, 0, 0),
    (971, 7, 0, 0),
    (964, 7, 0, 0),
];

const X_DICT2X_I7_TAIL: [(usize, usize, usize, i32); 3] =
    [(10, 7, 0, 0), (3, 7, 0, 0), (0, 3, 3048, 0)];

/// The C harness protocol: offer input in fixed chunks; within a chunk
/// keep calling while input remains; a completed frame with input left
/// re-calls for the next frame; stop at an error.
fn drive_transcript(
    zds: *mut zstd::ZSTD_DStream,
    frame: &[u8],
    in_chunk: usize,
    out_chunk: usize,
    record: &mut Vec<(usize, usize, usize, i32)>,
) {
    let mut out_buf = vec![0u8; out_chunk.max(1)];
    let mut fed = 0usize;
    'outer: while fed < frame.len() {
        let take = if in_chunk > 0 {
            (frame.len() - fed).min(in_chunk)
        } else {
            frame.len() - fed
        };
        let mut zin = zstd::ZSTD_inBuffer {
            src: frame[fed..].as_ptr().cast(),
            size: take,
            pos: 0,
        };
        fed += take;
        loop {
            let mut zout = zstd::ZSTD_outBuffer {
                dst: out_buf.as_mut_ptr().cast(),
                size: out_chunk,
                pos: 0,
            };
            let r = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut zin) };
            let err = if is_error(r) {
                error_code(r) as i32
            } else {
                0
            };
            record.push((
                if err == 0 {
                    r
                } else {
                    0
                },
                zin.pos,
                zout.pos,
                err,
            ));
            if err != 0 {
                break 'outer;
            }
            if r == 0 {
                if zin.pos < zin.size {
                    continue;
                }
                break 'outer;
            }
            if zin.pos == zin.size {
                break;
            }
        }
    }
}

/// (name, frame, input chunk, output capacity, expected call records)
type TranscriptCell = (
    &'static str,
    &'static [u8],
    usize,
    usize,
    &'static [(usize, usize, usize, i32)],
);

#[test]
fn streaming_transcript_pins() {
    let cells: &[TranscriptCell] = &[
        ("ck-out50", T_F_CK, 0, 50, &X_CK_OUT50),
        ("ck-out0", T_F_CK, 0, 0, &X_CK_OUT0),
        ("nc-out0", T_F_NC, 0, 0, &X_NC_OUT0),
        ("ck-feed60", T_F_CK, 60, 1 << 20, &X_CK_FEED60),
        ("skip-only", T_SKIP_ONLY, 0, 1 << 20, &X_SKIP_ONLY),
        ("f1-ck", T_F1_CK, 0, 1 << 20, &X_F1_CK),
    ];
    for (name, frame, in_chunk, out_chunk, expect) in cells {
        let zds = zstd::ZSTD_createDStream();
        assert_eq!(5, unsafe { zstd::ZSTD_initDStream(zds) });
        let mut record = Vec::new();
        drive_transcript(zds, frame, *in_chunk, *out_chunk, &mut record);
        for (i, (got, want)) in record.iter().zip(expect.iter()).enumerate() {
            assert_eq!(
                got,
                want,
                "{name} call {}: got {got:?}, expected {want:?}",
                i + 1
            );
        }
        assert_eq!(
            record.len(),
            expect.len(),
            "{name}: {} calls, expected {}",
            record.len(),
            expect.len()
        );
        unsafe { zstd::ZSTD_freeDStream(zds) };
    }

    // Post-completion: the between-frames hint is 9 (max(FRAME_HEADER_MIN,
    // wanted) - staged + 3 with nothing staged) and never an error.
    let zds = zstd::ZSTD_createDStream();
    unsafe { zstd::ZSTD_initDStream(zds) };
    let mut record = Vec::new();
    drive_transcript(zds, T_F_CK, 0, 1 << 20, &mut record);
    assert_eq!(record, vec![(0, 1770, 4096, 0)]);
    for _ in 0..25 {
        let mut ein = zstd::ZSTD_inBuffer {
            src: core::ptr::null(),
            size: 0,
            pos: 0,
        };
        let mut zout = zstd::ZSTD_outBuffer {
            dst: core::ptr::null_mut(),
            size: 0,
            pos: 0,
        };
        let h = unsafe { zstd::ZSTD_decompressStream(zds, &raw mut zout, &raw mut ein) };
        assert!(!is_error(h) && h == 9, "post-done hint {h}");
    }
    unsafe { zstd::ZSTD_freeDStream(zds) };

    // A partial next-frame prefix narrows the hint to its staged
    // remainder: five bytes of a skippable header want eight, so the
    // loadHeader formula gives max(6, 8) - 5 + 3 = 6.
    let zds = zstd::ZSTD_createDStream();
    unsafe { zstd::ZSTD_initDStream(zds) };
    let mut record = Vec::new();
    let prefix = &T_SKIP_ONLY[..5];
    drive_transcript(zds, prefix, 5, 1 << 20, &mut record);
    assert_eq!(record, vec![(6, 5, 0, 0)]);
    unsafe { zstd::ZSTD_freeDStream(zds) };
}

/// The r2i transcript cells: dictionary streaming and the streaming
/// window clamp. Frames and expectations are the reference library's own
/// record over the same driver protocol (the C harness carries the full
/// grid); these pins hold the compact head.
#[test]
fn streaming_transcript_dict_and_wlogmax_pins() {
    // dict2x, whole input: each frame takes the single-pass shortcut with
    // the dictionary attached, and the boundary call re-arms it for the
    // second frame.
    let zds = zstd::ZSTD_createDStream();
    assert_eq!(5, unsafe { zstd::ZSTD_initDStream(zds) });
    assert_eq!(0, unsafe {
        zstd::ZSTD_DCtx_loadDictionary(zds, T_DICT.as_ptr().cast(), T_DICT.len())
    });
    let mut record = Vec::new();
    drive_transcript(zds, T_DICT2X, 0, 1 << 20, &mut record);
    assert_eq!(record, vec![(0, 1020, 3048, 0), (0, 2040, 3048, 0)]);
    unsafe { zstd::ZSTD_freeDStream(zds) };

    // dict2x, 7-byte chunks: the buffered stage machine carries the
    // dictionary through both frames. The opening hints stage the first
    // header; the tail drains the second frame to its last three bytes.
    let zds = zstd::ZSTD_createDStream();
    assert_eq!(5, unsafe { zstd::ZSTD_initDStream(zds) });
    assert_eq!(0, unsafe {
        zstd::ZSTD_DCtx_loadDictionary(zds, T_DICT.as_ptr().cast(), T_DICT.len())
    });
    let mut record = Vec::new();
    drive_transcript(zds, T_DICT2X, 7, 1 << 20, &mut record);
    assert_eq!(record.len(), 293);
    for (i, (got, want)) in record[..8].iter().zip(X_DICT2X_I7_HEAD.iter()).enumerate() {
        assert_eq!(got, want, "dict2x I7 head call {}", i + 1);
    }
    for (i, (got, want)) in record[record.len() - 3..]
        .iter()
        .zip(X_DICT2X_I7_TAIL.iter())
        .enumerate()
    {
        assert_eq!(got, want, "dict2x I7 tail call {}", i + 1);
    }
    unsafe { zstd::ZSTD_freeDStream(zds) };

    // windowLogMax 10 (parameter id 100) over the one-byte frame plus the
    // 4096-byte frame: the first decodes, its clamped window exactly the
    // cap, and the second frame's header consult errors at the boundary
    // with frameParameter_windowTooLarge. The 15-byte chunks keep the
    // driver off the single-pass shortcut, which never consults the cap.
    let wlm: Vec<u8> = [T_F1_CK, T_F_CK].concat();
    let zds = zstd::ZSTD_createDStream();
    assert_eq!(5, unsafe { zstd::ZSTD_initDStream(zds) });
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_setParameter(zds, 100, 10) });
    let mut record = Vec::new();
    drive_transcript(zds, &wlm, 15, 1 << 20, &mut record);
    assert_eq!(record, vec![(0, 14, 1, 0), (8, 15, 0, 0), (0, 0, 0, 16)]);
    unsafe { zstd::ZSTD_freeDStream(zds) };
}

/// `ZSTD_CCtx_refThreadPool`: only the NULL re-attach (this layer's
/// process-global worker pool) has an engine counterpart, so it is a
/// stage-gated no-op; a caller-owned pool is refused with
/// `parameter_unsupported` instead of being stored and ignored.
#[test]
fn ref_thread_pool_null_only() {
    let cctx = zstd::ZSTD_createCCtx();
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_refThreadPool(cctx, core::ptr::null_mut())
    });
    let cookie = 0u8;
    let pool = (&raw const cookie)
        .cast::<zstd::ZSTD_threadPool>()
        .cast_mut();
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_refThreadPool(cctx, pool) }),
        zstd::ErrorCode::ParameterUnsupported as u32
    );

    // Mid-frame the entry is stage-gated, as in the reference.
    let src: Vec<u8> = (0..4096u32).map(|i| (i % 61) as u8).collect();
    let mut dst = vec![0u8; 64];
    let mut zin = zstd::ZSTD_inBuffer {
        src: src.as_ptr().cast(),
        size: src.len(),
        pos: 0,
    };
    let mut zout = zstd::ZSTD_outBuffer {
        dst: dst.as_mut_ptr().cast(),
        size: dst.len(),
        pos: 0,
    };
    let r = unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut zout, &raw mut zin, 0) };
    assert!(!is_error(r));
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_refThreadPool(cctx, core::ptr::null_mut()) }),
        zstd::ErrorCode::StageWrong as u32
    );
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_reset(cctx, 1) });
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_refThreadPool(cctx, core::ptr::null_mut())
    });
    unsafe { zstd::ZSTD_freeCCtx(cctx) };
}

/// The advanced context constructors and `refCDict`: the null-default
/// `customMem` shape works, anything else is refused (the recorded
/// deviation where the reference honors a matched allocator pair), and
/// the attached handle's creation params carry every following frame.
#[test]
fn advanced_constructors_and_refcdict() {
    unsafe extern "C" fn nop_free(_: *mut core::ffi::c_void) {}
    let def = zstd::ZSTD_customMem {
        customAlloc: None,
        customFree: None,
        opaque: core::ptr::null_mut(),
    };
    let half = zstd::ZSTD_customMem {
        customAlloc: None,
        customFree: Some(nop_free),
        opaque: core::ptr::null_mut(),
    };

    let cctx = zstd::ZSTD_createCCtx_advanced(def);
    assert!(!cctx.is_null());
    assert!(zstd::ZSTD_createCCtx_advanced(half).is_null());
    let dctx = zstd::ZSTD_createDCtx_advanced(def);
    assert!(!dctx.is_null());
    assert!(zstd::ZSTD_createDCtx_advanced(half).is_null());
    let zcs = zstd::ZSTD_createCStream_advanced(def);
    let zds = zstd::ZSTD_createDStream_advanced(def);
    assert!(!zcs.is_null() && !zds.is_null());
    assert!(zstd::ZSTD_createCStream_advanced(half).is_null());
    assert!(zstd::ZSTD_createDStream_advanced(half).is_null());

    let buf: Vec<u8> = (0..(1u32 << 17))
        .map(|i| b'a' + (i % 23) as u8 + (i % 11 < 7) as u8 * 5)
        .collect();
    let cap = compress_bound(buf.len());
    let mut cmp = vec![0u8; cap * 2];
    let mut out = vec![0u8; buf.len()];

    // The attached handle's level (19) wins over the context's (1): the
    // frame bytes match usingCDict on a fresh context.
    let cdict = unsafe { zstd::ZSTD_createCDict(buf.as_ptr().cast(), 1 << 16, 19) };
    assert!(!cdict.is_null());
    assert_eq!(1, unsafe { zstd::ZSTD_CCtx_setParameter(cctx, 100, 1) });
    assert_eq!(0, unsafe { zstd::ZSTD_CCtx_refCDict(cctx, cdict) });
    let c1 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            buf.as_ptr().cast(),
            buf.len(),
        )
    };
    assert!(!is_error(c1));
    let mut via = vec![0u8; cap];
    let c2 = unsafe {
        zstd::ZSTD_compress_usingCDict(
            zstd::ZSTD_createCCtx(),
            via.as_mut_ptr().cast(),
            via.len(),
            buf.as_ptr().cast(),
            buf.len(),
            cdict,
        )
    };
    assert_eq!(c1, c2);
    assert_eq!(&cmp[..c1], &via[..c2]);
    let frame1 = cmp[..c1].to_vec();

    // The handle's content is the frame's history: decode needs it.
    let ddict = unsafe { zstd::ZSTD_createDDict(buf.as_ptr().cast(), 1 << 16) };
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_refDDict(dctx, ddict) });
    let d = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            frame1.as_ptr().cast(),
            frame1.len(),
        )
    };
    assert_eq!(d, buf.len());
    assert_eq!(&out[..buf.len()], &buf);
    unsafe { zstd::ZSTD_freeDDict(ddict) };

    // refCDict(NULL) clears the slot: the next frame runs the sticky
    // level again.
    assert_eq!(0, unsafe {
        zstd::ZSTD_CCtx_refCDict(cctx, core::ptr::null())
    });
    let c3 = unsafe {
        zstd::ZSTD_compress2(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            buf.as_ptr().cast(),
            buf.len(),
        )
    };
    assert!(!is_error(c3));
    assert_ne!(c1, c3);

    unsafe {
        zstd::ZSTD_freeCDict(cdict);
        zstd::ZSTD_freeCCtx(cctx);
        zstd::ZSTD_freeDCtx(dctx);
        zstd::ZSTD_freeCStream(zcs);
        zstd::ZSTD_freeDStream(zds);
    }
}

/// The params-bag refusals this layer adds on top of the reference
/// contract: a knob the engine cannot honor fails loudly at apply time
/// (`parameter_unsupported`) instead of being silently ignored, and the
/// advanced CDict constructors refuse an explicit knob set with NULL.
/// The bag's own storage, bounds and readback are reference-exact and
/// pinned by the C harness.
#[test]
fn cctx_params_refusal_deviations() {
    let buf: Vec<u8> = (0..(1u32 << 16))
        .map(|i| b'a' + (i % 23) as u8 + (i % 11 < 7) as u8 * 5)
        .collect();
    let def = zstd::ZSTD_customMem {
        customAlloc: None,
        customFree: None,
        opaque: core::ptr::null_mut(),
    };

    let bag = zstd::ZSTD_createCCtxParams();
    assert!(!bag.is_null());
    assert_eq!(0, unsafe { zstd::ZSTD_CCtxParams_init(bag, 3) });
    assert_eq!(25, unsafe {
        zstd::ZSTD_CCtxParams_setParameter(bag, 102, 25)
    });
    // The bag stores the knob, but no context can adopt it.
    let cctx = zstd::ZSTD_createCCtx();
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setParametersUsingCCtxParams(cctx, bag) }),
        40
    );
    // The zeroed knobs fail the reference bounds check first (0 is out
    // of the chainLog range, as in libzstd).
    assert_eq!(
        error_code(unsafe {
            zstd::ZSTD_CCtx_setCParams(cctx, zstd::ZSTD_compressionParameters {
                windowLog: 20,
                chainLog: 0,
                hashLog: 0,
                searchLog: 0,
                minMatch: 0,
                targetLength: 0,
                strategy: zstd::ZSTD_strategy(0),
            })
        }),
        42
    );
    // The zeroed knobs fail the reference bounds check first (0 is out
    // of the chainLog range, as in libzstd).
    // A fully valid knob set (the level row) passes the bounds check and
    // then hits the refusal: this engine exposes no per-knob tuning.
    let row = zstd::ZSTD_getCParams(3, 0, 0);
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_CCtx_setCParams(cctx, row) }),
        40
    );
    // A bounds failure comes back as the reference's out-of-bound error.
    assert_eq!(
        error_code(unsafe {
            zstd::ZSTD_CCtx_setCParams(cctx, zstd::ZSTD_compressionParameters {
                windowLog: 99,
                chainLog: 0,
                hashLog: 0,
                searchLog: 0,
                minMatch: 0,
                targetLength: 0,
                strategy: zstd::ZSTD_strategy(0),
            })
        }),
        42
    );

    // The advanced CDict constructors refuse an explicit knob set.
    assert!(
        unsafe {
            zstd::ZSTD_createCDict_advanced(
                buf.as_ptr().cast(),
                buf.len(),
                zstd::DictLoadMethod::ByCopy,
                zstd::DictContentType::Auto,
                zstd::ZSTD_compressionParameters {
                    windowLog: 0,
                    chainLog: 0,
                    hashLog: 22,
                    searchLog: 0,
                    minMatch: 0,
                    targetLength: 0,
                    strategy: zstd::ZSTD_strategy(0),
                },
                def,
            )
        }
        .is_null()
    );
    assert_eq!(0, unsafe { zstd::ZSTD_CCtxParams_init(bag, 3) });
    assert_eq!(20, unsafe {
        zstd::ZSTD_CCtxParams_setParameter(bag, 101, 20)
    });
    assert!(
        unsafe {
            zstd::ZSTD_createCDict_advanced2(
                buf.as_ptr().cast(),
                buf.len(),
                zstd::DictLoadMethod::ByCopy,
                zstd::DictContentType::Auto,
                bag,
                def,
            )
        }
        .is_null()
    );

    unsafe {
        zstd::ZSTD_freeCCtxParams(bag);
        zstd::ZSTD_freeCCtx(cctx);
    }
}

/// The introspection family: frame progression follows the reference's
/// single-threaded counters (accumulating across calls, produced ==
/// flushed, surviving the finished frame), toFlushNow answers the
/// non-multithread build's constant 0, sizeof reports this layer's own
/// footprint (with the loaded-dictionary term on the compression side),
/// and mergeBlockDelimiters folds markers in place.
#[test]
fn introspection_family() {
    let buf: Vec<u8> = (0..(1u32 << 17))
        .map(|i| b'a' + (i % 23) as u8 + (i % 11 < 7) as u8 * 5)
        .collect();
    let cctx = zstd::ZSTD_createCCtx();
    let mut cmp = vec![0u8; 1 << 20];

    let mut ob = zstd::ZSTD_outBuffer {
        dst: cmp.as_mut_ptr().cast(),
        size: 4096,
        pos: 0,
    };
    let mut ib = zstd::ZSTD_inBuffer {
        src: buf.as_ptr().cast(),
        size: buf.len(),
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut ob, &raw mut ib, 0) };
    let first_flush = ob.pos;
    let mut ob2 = zstd::ZSTD_outBuffer {
        dst: unsafe { cmp.as_mut_ptr().add(4096) }.cast(),
        size: cmp.len() - 4096,
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut ob2, &raw mut ib, 0) };
    let fp = zstd::ZSTD_getFrameProgression(cctx);
    assert_eq!(fp.consumed, buf.len() as u64);
    assert_eq!(fp.ingested, fp.consumed);
    assert_eq!(fp.flushed, (first_flush + ob2.pos) as u64);
    assert_eq!(fp.produced, fp.flushed);
    assert_eq!(fp.currentJobID, 0);
    assert_eq!(fp.nbActiveWorkers, 0);
    assert_eq!(0, zstd::ZSTD_toFlushNow(cctx));
    // finish and drain: the counters survive the finished frame
    let mut empty = zstd::ZSTD_inBuffer {
        src: buf.as_ptr().cast(),
        size: 0,
        pos: 0,
    };
    unsafe { zstd::ZSTD_compressStream2(cctx, &raw mut ob2, &raw mut empty, 2) };
    let fp = zstd::ZSTD_getFrameProgression(cctx);
    assert_eq!(fp.consumed, buf.len() as u64);

    // sizeof: the stream handles alias their contexts; the dictionary
    // content rides the compression-side count; NULL answers 0.
    assert_eq!(0, unsafe { zstd::ZSTD_sizeof_CCtx(core::ptr::null()) });
    let sc = unsafe { zstd::ZSTD_sizeof_CCtx(cctx) };
    assert!(sc > 0);
    assert_eq!(sc, unsafe {
        zstd::ZSTD_sizeof_CStream(cctx.cast::<zstd::ZSTD_CStream>().cast())
    });
    let dctx = zstd::ZSTD_createDCtx();
    assert_eq!(unsafe { zstd::ZSTD_sizeof_DCtx(dctx) }, unsafe {
        zstd::ZSTD_sizeof_DStream(dctx.cast::<zstd::ZSTD_DStream>().cast())
    });
    let cd_full = unsafe { zstd::ZSTD_createCDict(buf.as_ptr().cast(), buf.len(), 3) };
    let cd_empty = unsafe { zstd::ZSTD_createCDict(core::ptr::null(), 0, 3) };
    assert_eq!(
        unsafe { zstd::ZSTD_sizeof_CDict(cd_full) },
        unsafe { zstd::ZSTD_sizeof_CDict(cd_empty) } + buf.len()
    );

    // mergeBlockDelimiters: the in-place fold, plus the null-array guard
    // the reference does not carry.
    let mut seqs = [
        zstd::ZSTD_Sequence {
            offset: 10,
            litLength: 4,
            matchLength: 5,
            rep: 0,
        },
        zstd::ZSTD_Sequence {
            offset: 0,
            litLength: 6,
            matchLength: 0,
            rep: 0,
        },
        zstd::ZSTD_Sequence {
            offset: 12,
            litLength: 3,
            matchLength: 4,
            rep: 0,
        },
        zstd::ZSTD_Sequence {
            offset: 0,
            litLength: 5,
            matchLength: 0,
            rep: 0,
        },
    ];
    let left = unsafe { zstd::ZSTD_mergeBlockDelimiters(seqs.as_mut_ptr(), seqs.len()) };
    assert_eq!(left, 2);
    assert_eq!(seqs[0].litLength, 4);
    assert_eq!(seqs[1].offset, 12);
    assert_eq!(seqs[1].litLength, 9);
    assert_eq!(0, unsafe {
        zstd::ZSTD_mergeBlockDelimiters(core::ptr::null_mut(), 5)
    });

    unsafe {
        zstd::ZSTD_freeCCtx(cctx);
        zstd::ZSTD_freeDCtx(dctx);
        zstd::ZSTD_freeCDict(cd_full);
        zstd::ZSTD_freeCDict(cd_empty);
    }
}

/// `ZSTD_compress_advanced`: the deprecated struct-driven one-shot. The
/// reference applies the cParams literally, so this layer takes exactly the
/// row the context's level yields for the source and dictionary size and
/// refuses anything else with `parameter_unsupported` (silently ignoring a
/// knob would emit a frame the caller did not ask for). Out-of-bounds knobs
/// stay the reference's `parameter_outOfBound`. Pinned byte-identical to the
/// level's `compress_usingDict` frame; the C harness runs the same relation on
/// the reference build.
#[test]
fn compress_advanced_row_gate() {
    let buf: Vec<u8> = (0..(1u32 << 16))
        .map(|i| b'a' + (i % 23) as u8 + (i % 11 < 7) as u8 * 5)
        .collect();
    let dict: Vec<u8> = (0..8192u32).map(|i| b'a' + (i % 23) as u8).collect();
    let cctx = zstd::ZSTD_createCCtx();
    let base_cctx = zstd::ZSTD_createCCtx();
    let mut cmp = vec![0u8; 1 << 20];
    let mut plain = vec![0u8; 1 << 20];

    for &level in &[3, 9] {
        for &with_dict in &[false, true] {
            let (dict_ptr, dict_len) = if with_dict {
                (dict.as_ptr().cast(), dict.len())
            } else {
                (core::ptr::null(), 0)
            };
            let params = zstd::ZSTD_getParams(level, buf.len() as u64, dict_len);
            assert_eq!(level as usize, unsafe {
                zstd::ZSTD_CCtx_setParameter(cctx, 100, level)
            });
            let advanced = unsafe {
                zstd::ZSTD_compress_advanced(
                    cctx,
                    cmp.as_mut_ptr().cast(),
                    cmp.len(),
                    buf.as_ptr().cast(),
                    buf.len(),
                    dict_ptr,
                    dict_len,
                    params,
                )
            };
            assert!(!is_error(advanced), "{}", error_name(advanced));
            let base = unsafe {
                zstd::ZSTD_compress_usingDict(
                    base_cctx,
                    plain.as_mut_ptr().cast(),
                    plain.len(),
                    buf.as_ptr().cast(),
                    buf.len(),
                    dict_ptr,
                    dict_len,
                    level,
                )
            };
            assert_eq!(advanced, base, "level {level} dict {with_dict}");
            assert_eq!(&cmp[..advanced], &plain[..base]);
        }
    }

    // One knob off the row: refused rather than silently ignored.
    let mut params = zstd::ZSTD_getParams(3, buf.len() as u64, 0);
    params.cParams.chainLog += 1;
    let r = unsafe {
        zstd::ZSTD_compress_advanced(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            buf.as_ptr().cast(),
            buf.len(),
            core::ptr::null(),
            0,
            params,
        )
    };
    assert_eq!(error_code(r), zstd::ErrorCode::ParameterUnsupported as u32);

    // An out-of-bounds knob is the reference's checkCParams answer.
    let mut params = zstd::ZSTD_getParams(3, buf.len() as u64, 0);
    params.cParams.minMatch = 1;
    let r = unsafe {
        zstd::ZSTD_compress_advanced(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            buf.as_ptr().cast(),
            buf.len(),
            core::ptr::null(),
            0,
            params,
        )
    };
    assert_eq!(error_code(r), zstd::ErrorCode::ParameterOutOfBound as u32);

    // An empty source has no expressible row: ZSTD_getParams reads a 0 size
    // as unknown, while the engine applies the empty-source row.
    let params = zstd::ZSTD_getParams(3, 0, 0);
    let r = unsafe {
        zstd::ZSTD_compress_advanced(
            cctx,
            cmp.as_mut_ptr().cast(),
            cmp.len(),
            buf.as_ptr().cast(),
            0,
            core::ptr::null(),
            0,
            params,
        )
    };
    assert_eq!(error_code(r), zstd::ErrorCode::ParameterUnsupported as u32);

    unsafe {
        zstd::ZSTD_freeCCtx(cctx);
        zstd::ZSTD_freeCCtx(base_cctx);
    };
}

/// `ZSTD_compress_usingCDict_advanced`: the handle's params with the frame
/// flags taken from `fParams` instead of libzstd's hardcoded
/// `{contentSize=1, checksum=0, noDictID=0}`. The canonical flag set is
/// byte-identical to `ZSTD_compress_usingCDict`; the other cells pin the
/// header consequences (content size unknown, the four-byte checksum trailer,
/// the suppressed dictID) and the NULL-handle answer.
#[test]
fn compress_using_cdict_advanced_frame_parameters() {
    let dict = raw_dict();
    let buf: Vec<u8> = (0..(1u32 << 16))
        .map(|i| b'a' + (i % 23) as u8 + (i % 11 < 7) as u8 * 5)
        .collect();
    let cdict = unsafe { zstd::ZSTD_createCDict(dict.as_ptr().cast(), dict.len(), 19) };
    let ddict = unsafe { zstd::ZSTD_createDDict(dict.as_ptr().cast(), dict.len()) };
    let cctx = zstd::ZSTD_createCCtx();
    let dctx = zstd::ZSTD_createDCtx();
    let mut frame = vec![0u8; 1 << 20];
    let mut plain = vec![0u8; 1 << 20];
    let mut out = vec![0u8; buf.len()];

    let fparams = |content: c_int, checksum: c_int, no_dict_id: c_int| zstd::ZSTD_frameParameters {
        contentSizeFlag: content,
        checksumFlag: checksum,
        noDictIDFlag: no_dict_id,
    };
    let advanced = |f: zstd::ZSTD_frameParameters, dst: &mut [u8]| unsafe {
        zstd::ZSTD_compress_usingCDict_advanced(
            cctx,
            dst.as_mut_ptr().cast(),
            dst.len(),
            buf.as_ptr().cast(),
            buf.len(),
            cdict,
            f,
        )
    };

    let canonical = advanced(fparams(1, 0, 0), &mut frame);
    let base = unsafe {
        zstd::ZSTD_compress_usingCDict(
            cctx,
            plain.as_mut_ptr().cast(),
            plain.len(),
            buf.as_ptr().cast(),
            buf.len(),
            cdict,
        )
    };
    assert_eq!(canonical, base, "{}", error_name(canonical));
    assert_eq!(&frame[..canonical], &plain[..base]);

    // Content size off: the header declares it unknown, the frame differs and
    // still decodes.
    let hidden = advanced(fparams(0, 0, 0), &mut frame);
    assert!(!is_error(hidden), "{}", error_name(hidden));
    assert_ne!(hidden, canonical);
    assert_eq!(
        unsafe { zstd::ZSTD_getFrameContentSize(frame.as_ptr().cast(), hidden) },
        zstd::CONTENTSIZE_UNKNOWN
    );
    let d = unsafe {
        zstd::ZSTD_decompress_usingDDict(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            frame.as_ptr().cast(),
            hidden,
            ddict,
        )
    };
    assert_eq!(d, buf.len(), "{}", error_name(d));
    assert_eq!(&out[..], &buf[..]);

    // Checksum on: a four-byte trailer and the header flag.
    let checked = advanced(fparams(1, 1, 0), &mut frame);
    assert!(!is_error(checked), "{}", error_name(checked));
    assert_eq!(checked, canonical + 4);
    let mut zfh = dirty_frame_header();
    assert_eq!(0, unsafe {
        zstd::ZSTD_getFrameHeader(&raw mut zfh, frame.as_ptr().cast(), checked)
    });
    assert_eq!(zfh.checksum_flag, 1);
    let d = unsafe {
        zstd::ZSTD_decompress_usingDDict(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            frame.as_ptr().cast(),
            checked,
            ddict,
        )
    };
    assert_eq!(d, buf.len(), "{}", error_name(d));

    // The dictID flag needs a formatted dictionary: the trained one is
    // optional in the tree.
    if let Some(formatted) = formatted_dict()
        && formatted.len() >= 8
    {
        let id =
            unsafe { zstd::ZSTD_getDictID_fromDict(formatted.as_ptr().cast(), formatted.len()) };
        if id != 0 {
            let cd =
                unsafe { zstd::ZSTD_createCDict(formatted.as_ptr().cast(), formatted.len(), 5) };
            let payload = &formatted[..formatted.len() / 2];
            let stamped = |no_dict_id: c_int, dst: &mut [u8]| unsafe {
                zstd::ZSTD_compress_usingCDict_advanced(
                    cctx,
                    dst.as_mut_ptr().cast(),
                    dst.len(),
                    payload.as_ptr().cast(),
                    payload.len(),
                    cd,
                    fparams(1, 0, no_dict_id),
                )
            };
            let with_id = stamped(0, &mut frame);
            assert!(!is_error(with_id), "{}", error_name(with_id));
            assert_eq!(
                unsafe { zstd::ZSTD_getDictID_fromFrame(frame.as_ptr().cast(), with_id) },
                id
            );
            let bare = stamped(1, &mut frame);
            assert!(!is_error(bare), "{}", error_name(bare));
            assert_eq!(
                unsafe { zstd::ZSTD_getDictID_fromFrame(frame.as_ptr().cast(), bare) },
                0
            );
            assert!(bare < with_id);
            unsafe { zstd::ZSTD_freeCDict(cd) };
        }
    }

    // A NULL handle is the reference's dictionary_wrong, checked before the
    // frame is built.
    let nul = unsafe {
        zstd::ZSTD_compress_usingCDict_advanced(
            cctx,
            frame.as_mut_ptr().cast(),
            frame.len(),
            buf.as_ptr().cast(),
            buf.len(),
            core::ptr::null(),
            fparams(1, 0, 0),
        )
    };
    assert_eq!(error_code(nul), zstd::ErrorCode::DictionaryWrong as u32);

    unsafe {
        zstd::ZSTD_freeCCtx(cctx);
        zstd::ZSTD_freeDCtx(dctx);
        zstd::ZSTD_freeCDict(cdict);
        zstd::ZSTD_freeDDict(ddict);
    }
}

/// `ZSTD_DCtx_setFormat`: the zstd1 format is the decoder's only mode and
/// already the default, so the set is a no-op; a value outside the
/// reference's `ZSTD_d_format` bounds answers `parameter_outOfBound`, the
/// magicless format has no engine mode here and answers
/// `parameter_unsupported` (recorded deviation: the reference stores it and
/// fails at decode time), and the mid-frame `stage_wrong` gate comes from the
/// `ZSTD_DCtx_setParameter` path the reference routes through.
#[test]
fn dctx_set_format_zstd1_only() {
    let dctx = zstd::ZSTD_createDCtx();
    let cctx = zstd::ZSTD_createCCtx();
    assert_eq!(0, unsafe { zstd::ZSTD_DCtx_setFormat(dctx, 0) });
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_DCtx_setFormat(dctx, 1) }),
        zstd::ErrorCode::ParameterUnsupported as u32
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_DCtx_setFormat(dctx, 7) }),
        zstd::ErrorCode::ParameterOutOfBound as u32
    );
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_DCtx_setFormat(dctx, -1) }),
        zstd::ErrorCode::ParameterOutOfBound as u32
    );

    // The zstd1 set is a no-op: a normal frame decodes afterwards.
    let buf: Vec<u8> = (0..(1u32 << 16))
        .map(|i| b'a' + (i % 23) as u8 + (i % 11 < 7) as u8 * 5)
        .collect();
    let mut frame = vec![0u8; compress_bound(buf.len())];
    let n = compress(&mut frame, &buf, 3);
    assert!(!is_error(n), "{}", error_name(n));
    let mut out = vec![0u8; buf.len()];
    let d = unsafe {
        zstd::ZSTD_decompressDCtx(
            dctx,
            out.as_mut_ptr().cast(),
            out.len(),
            frame.as_ptr().cast(),
            n,
        )
    };
    assert_eq!(d, buf.len(), "{}", error_name(d));
    assert_eq!(&out[..], &buf[..]);

    // Mid-frame the reference's setParameter gate answers stage_wrong.
    let mut ib = zstd::ZSTD_inBuffer {
        src: frame.as_ptr().cast(),
        size: n,
        pos: 0,
    };
    let mut ob = zstd::ZSTD_outBuffer {
        dst: out.as_mut_ptr().cast(),
        size: 1,
        pos: 0,
    };
    unsafe { zstd::ZSTD_decompressStream(dctx, &raw mut ob, &raw mut ib) };
    assert_eq!(
        error_code(unsafe { zstd::ZSTD_DCtx_setFormat(dctx, 0) }),
        zstd::ErrorCode::StageWrong as u32
    );

    unsafe {
        zstd::ZSTD_freeCCtx(cctx);
        zstd::ZSTD_freeDCtx(dctx);
    }
}

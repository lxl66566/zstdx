//! Ramp-frame piece-parallel decode tests. These run in their own test
//! binary (process): the ramp-depth and piece-router overrides are
//! process-global statics, and the unit-test binary runs its tests on
//! parallel threads where the override would leak into other tests'
//! MT encodes (their mt-vs-st ratio gates assume ungated jobs).
//!
//! The overrides and the MT paths they exercise are std-gated.
#![cfg(feature = "std")]

use std::{io::Write, sync::MutexGuard};

use zstdx::{
    DecoderOptions, EncoderOptions, Level, bulk,
    decoding::{DEFAULT_MAX_WINDOW_SIZE, FrameDecoder, errors::FrameDecoderError},
    piece_engagements, set_mt_ramp_depth_for_tests, set_piece_decode_for_tests,
};

/// The override knobs are process-global statics, so the tests taking them
/// must not overlap: hold this lock for the whole test body.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const RAMP: u64 = 2 * 1024 * 1024;
const MAX_WINDOW: u64 = DEFAULT_MAX_WINDOW_SIZE;

fn textish(len: usize) -> Vec<u8> {
    let words: Vec<&[u8]> = vec![
        b"the ", b"quick ", b"brown ", b"fox ", b"jumps ", b"over ", b"lazy ", b"dog ", b"lorem ",
        b"ipsum ", b"dolor ", b"sit ", b"amet ",
    ];
    let mut state = 7u64;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let w = words[((state >> 33) as usize) % words.len()];
        let take = w.len().min(len - out.len());
        out.extend_from_slice(&w[..take]);
    }
    out
}

/// Semi-structured records (json-like literal runs with matches).
fn records(len: usize) -> Vec<u8> {
    let mut state = 12345u64;
    let mut data = Vec::with_capacity(len);
    let mut id = 0u64;
    while data.len() < len {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let user = (state >> 33) % 5000;
        let event = match (state >> 45) % 5 {
            0 => "click",
            1 => "view",
            2 => "purchase",
            3 => "error",
            _ => "login",
        };
        data.extend_from_slice(
            format!(
                "{{\"id\":{id},\"user\":\"user_{user}\",\"event\":\"{event}\",\"ts\":{}}}",
                1700000000 + id
            )
            .as_bytes(),
        );
        id += 1;
    }
    data
}

fn decode_mt(comp: &[u8], raw_len: usize, workers: u32) -> Vec<u8> {
    let out =
        bulk::decompress_with(comp, 1 << 20, &DecoderOptions::new().threads(workers)).unwrap();
    assert_eq!(out.len(), raw_len);
    out
}

/// Ramp-encoded MT frames must decode byte-exact through the piece
/// executor (both entry points, several worker counts and levels), the
/// engagement counter must move, and the sequential decoder must agree.
#[test]
fn ramp_frames_decode_byte_exact() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    // Near-offset matches over a literal floor: the pure i%61 cycle
    // compresses to ~1.6 KB (below the MT decoder's input floor), so seed
    // random literals to keep the frame in the parallel regime while the
    // matches stay short-offset (the ramp's hardest case).
    let runs = {
        let mut state = 99u64;
        (0..16 * 1024 * 1024)
            .map(|i| {
                if i % 16 == 0 {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (state >> 33) as u8
                } else {
                    (i % 61) as u8
                }
            })
            .collect::<Vec<u8>>()
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("text", textish(16 * 1024 * 1024)),
        ("records", records(16 * 1024 * 1024)),
        ("runs", runs),
    ];
    for (name, data) in &cases {
        for level in [Level::Fastest, Level::Fast, Level::Balanced] {
            for workers in [2u32, 4, 8] {
                let compressed = bulk::compress_with(
                    data,
                    &EncoderOptions::new(level).workers(workers).checksum(true),
                )
                .unwrap();
                let before = piece_engagements();
                let out = decode_mt(&compressed, data.len(), workers);
                assert_eq!(&out, data, "{name}/{level:?}/{workers}");
                assert!(
                    piece_engagements() > before,
                    "{name}/{level:?}/{workers}: piece executor did not engage"
                );
                // The vec path (append behind a prefix) must agree.
                let mut appended = vec![0x41u8; 1024];
                let prefix = appended.clone();
                zstdx::decoding::mt_decode_to_vec_for_tests(
                    &compressed,
                    &mut appended,
                    workers,
                    MAX_WINDOW,
                )
                .unwrap();
                assert_eq!(&appended[..prefix.len()], &prefix[..]);
                assert_eq!(&appended[prefix.len()..], data);
                // libzstd decodes the same frame (wire-legal output).
                let mut lib = Vec::new();
                zstd::stream::copy_decode(compressed.as_slice(), &mut lib).unwrap();
                assert_eq!(lib, *data, "{name}/{level:?}/{workers} via libzstd");
            }
        }
    }
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// dll-class payload at the mid-size capture band (the dll32 shape): a
/// pseudo-random 256 KiB base block repeated from 1 MiB on to fill 32 MiB,
/// each copy re-seeding a 64 KiB region with fresh bytes at a varying
/// offset. The first four copies stay unique and a 4 KiB pair sits inside
/// the head, so the twin bar fills past the screen's near span rather than
/// before it (dll32 fills it at 3.56 MiB); the recurring unmutated spans
/// are what pins the level-3 capture grid at 4 MiB jobs,
/// worker-independent, and the base's wide alphabet clears the screen's
/// symbol bar. The re-seeded
/// bytes mix one hot byte value into the random stream at two depths: the
/// copies opening a job (every 16th, one per 4 MiB grid cell) hold their
/// literals near 7.9 bits/byte — the literals gate's sampled reject raws
/// such a block on a fresh state while the exact huffman compare wins it
/// once a carried hold skips the sample — and the mid-job copies sit near
/// 7.2, passing the sample and setting the hold a reused state then
/// carries across the job boundary.
fn dll_class_head() -> Vec<u8> {
    const BLOCK: usize = 256 * 1024;
    const SEED: usize = 64 * 1024;
    let mut state = 0x243f_6a88_85a3_08d3u64;
    let step = |state: &mut u64| {
        *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (*state >> 33) as u8
    };
    let base = (0..BLOCK).map(|_| step(&mut state)).collect::<Vec<u8>>();
    let mut head = Vec::with_capacity(128 * BLOCK);
    for copy in 0..128 {
        if copy < 4 {
            // The screen's cheap-reject bar reads [0, 1 MiB), so the near
            // span stays novel up to the 4 KiB pair below.
            let novel: Vec<u8> = (0..BLOCK).map(|_| step(&mut state)).collect();
            head.extend_from_slice(&novel);
        } else {
            head.extend_from_slice(&base);
        }
        // One in 64 bytes hot on the job-opening copies, one in 8 on the
        // mid-job ones.
        let hot = copy % 16 == 0;
        let at = (copy * SEED) % (BLOCK - SEED);
        for b in &mut head[copy * BLOCK + at..][..SEED] {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            *b = if hot && state.trailing_zeros() >= 6 || !hot && state.trailing_zeros() >= 3 {
                0xa5
            } else {
                (state >> 33) as u8
            };
        }
    }
    head.copy_within(4096..8192, (128 << 10) + 4096);
    head
}

/// Ramped MT frames are worker-count invariant: with the per-job entropy
/// reset dropping the literals gate's sticky hold, a job that runs on a
/// reused pooled state (worker count below the job count) encodes exactly
/// like one on a fresh state. Regression: the hold survived the reset, so
/// a dll-class job-boundary block steered between raw and huffman
/// literals and the ramped frame bytes keyed on the worker count.
#[test]
fn ramp_frames_are_worker_invariant() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    // 32 MiB on the level-3 dfast row pins the capture grid at 4 MiB
    // jobs (8 of them): worker 2 and 4 reuse pooled states across the
    // jobs, 8 and 16 run every job on a fresh one. This row and band is
    // where the dll-class leak fired.
    let src = dll_class_head();
    let mut frames = Vec::new();
    for workers in [2u32, 4, 8, 16] {
        frames.push(
            bulk::compress_with(
                &src,
                &EncoderOptions::new(Level::from_zstd(3))
                    .workers(workers)
                    .checksum(true),
            )
            .unwrap(),
        );
    }
    set_mt_ramp_depth_for_tests(u64::MAX);
    for f in &frames[1..] {
        assert_eq!(f, &frames[0], "ramped frame keyed on worker count");
    }
    let out = bulk::decompress(&frames[0], src.len()).unwrap();
    assert_eq!(out, src);
}

/// Non-ramp frames (encoder override off, router still on) must never
/// engage and stay byte-exact — the serial stage B through the piece
/// driver's fallback or the stock path, indistinguishable either way.
#[test]
fn plain_frames_do_not_engage() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(true);
    let data = textish(16 * 1024 * 1024);
    let compressed = bulk::compress_with(
        &data,
        &EncoderOptions::new(Level::Fastest)
            .workers(4)
            .checksum(true),
    )
    .unwrap();
    let before = piece_engagements();
    assert_eq!(decode_mt(&compressed, data.len(), 4), data);
    assert_eq!(piece_engagements(), before, "plain frames must not engage");

    // zstd-encoded bulk frame through the piece router: serial fallback.
    let zcomp = zstd::bulk::compress(&data, 3).unwrap();
    assert_eq!(decode_mt(&zcomp, data.len(), 4), data);
    assert_eq!(piece_engagements(), before);
    set_piece_decode_for_tests(false);
}

/// A pledged streaming MT encode shares the bulk job grid and gates the
/// same way, so its frames engage too.
#[test]
fn pledged_stream_ramp_frame_engages() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data = textish(12 * 1024 * 1024);
    let opts = EncoderOptions::new(Level::Fastest)
        .workers(4)
        .checksum(true)
        .pledged_size(Some(data.len() as u64));
    let mut enc = zstdx::stream::write::Encoder::with_options(Vec::new(), opts).unwrap();
    enc.write_all(&data).unwrap();
    let compressed = enc.finish().unwrap();
    let before = piece_engagements();
    assert_eq!(decode_mt(&compressed, data.len(), 4), data);
    assert!(piece_engagements() > before, "stream frame did not engage");
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// Corrupt ramp frames must surface an error (decode or checksum), never a
/// panic, hang or silent garbage.
#[test]
fn corrupt_ramp_frame_errors() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data = records(16 * 1024 * 1024);
    let mut compressed = bulk::compress_with(
        &data,
        &EncoderOptions::new(Level::Fastest)
            .workers(4)
            .checksum(true),
    )
    .unwrap();
    let mid = compressed.len() / 2;
    for pos in [mid, mid + 1] {
        let mut c = compressed.clone();
        c[pos] ^= 0xff;
        let _ = bulk::decompress_with(&c, 1 << 20, &DecoderOptions::new().threads(4));
    }
    // Trailer corruption must report the checksum mismatch.
    let last = compressed.len() - 1;
    compressed[last] ^= 0xff;
    let err =
        bulk::decompress_with(&compressed, 1 << 20, &DecoderOptions::new().threads(4)).unwrap_err();
    assert!(err.to_string().contains("checksum"), "{err}");
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// A too-small output buffer must be rejected before any write, and the
/// frame must still decode afterwards (the abort path leaves the driver
/// reusable).
#[test]
fn undersized_output_errors() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data = textish(8 * 1024 * 1024);
    let compressed =
        bulk::compress_with(&data, &EncoderOptions::new(Level::Fastest).workers(4)).unwrap();
    let mut small = vec![0u8; data.len() - 1];
    let err = zstdx::decoding::mt_decode_all_for_tests(&compressed, &mut small, 4, MAX_WINDOW)
        .unwrap_err();
    assert!(err.to_string().contains("at least as many bytes"), "{err}");
    // Same frame again, exact size.
    assert_eq!(decode_mt(&compressed, data.len(), 4), data);
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// The piece executor honors the checksum-verification switch: a
/// corrupted trailer decodes to the right bytes with verification off and
/// reports the mismatch with the default.
#[test]
fn verify_checksum_off_decodes_corrupted_trailer() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data = textish(16 * 1024 * 1024);
    let mut compressed =
        bulk::compress_with(&data, &EncoderOptions::new(Level::Fastest).workers(4)).unwrap();
    let last = compressed.len() - 1;
    compressed[last] ^= 0xff;

    let before = piece_engagements();
    let out = bulk::decompress_with(
        &compressed,
        1 << 20,
        &DecoderOptions::new().threads(4).verify_checksum(false),
    )
    .unwrap();
    assert_eq!(out, data);
    assert!(
        piece_engagements() > before,
        "the piece executor did not engage"
    );

    let err =
        bulk::decompress_with(&compressed, 1 << 20, &DecoderOptions::new().threads(4)).unwrap_err();
    assert!(
        matches!(
            err,
            zstdx::Error::Frame(FrameDecoderError::ChecksumMismatch { .. })
        ),
        "{err}"
    );
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// Multi-frame and unpledged inputs must not route to the piece executor
/// even with the router on (single pledged frame only), and stay correct.
#[test]
fn multi_frame_does_not_engage() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let a = textish(6 * 1024 * 1024);
    let b = records(6 * 1024 * 1024);
    let mut two = bulk::compress_with(
        &a,
        &EncoderOptions::new(Level::Fastest)
            .workers(2)
            .checksum(true),
    )
    .unwrap();
    two.extend_from_slice(
        &bulk::compress_with(
            &b,
            &EncoderOptions::new(Level::Fastest)
                .workers(2)
                .checksum(true),
        )
        .unwrap(),
    );
    let mut expect = a.clone();
    expect.extend_from_slice(&b);
    let before = piece_engagements();
    assert_eq!(decode_mt(&two, expect.len(), 4), expect);
    assert_eq!(piece_engagements(), before, "multi-frame input engaged");
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// The sequential decoder cross-check used by the byte-exact tests.
#[test]
fn sequential_decoder_agrees() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data = records(8 * 1024 * 1024);
    let compressed = bulk::compress_with(
        &data,
        &EncoderOptions::new(Level::Fastest)
            .workers(4)
            .checksum(true),
    )
    .unwrap();
    let mut seq = vec![0u8; data.len()];
    let mut decoder = FrameDecoder::new();
    let n = decoder.decode_all(&compressed, &mut seq).unwrap();
    assert_eq!(&seq[..n], &data[..]);
    assert_eq!(decode_mt(&compressed, data.len(), 4), data);
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// High-ratio frames compress below the MT decoder's 512 KiB input floor
/// (text 32 MiB -> ~100 KB); the pledged content size, not the compressed
/// size, must route them into the piece executor.
#[test]
fn high_ratio_small_input_engages() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    // Pure short-period cycle: extreme ratio, a few KB compressed.
    let data: Vec<u8> = (0..8 * 1024 * 1024).map(|i| (i % 61) as u8).collect();
    for level in [Level::Fastest, Level::Fast, Level::Balanced] {
        for workers in [2u32, 4, 8] {
            let compressed = bulk::compress_with(
                &data,
                &EncoderOptions::new(level).workers(workers).checksum(true),
            )
            .unwrap();
            assert!(
                compressed.len() < 512 * 1024,
                "{level:?}/{workers}: {} must sit below the MT input floor",
                compressed.len()
            );
            let before = piece_engagements();
            assert_eq!(decode_mt(&compressed, data.len(), workers), data);
            assert!(
                piece_engagements() > before,
                "{level:?}/{workers}: piece executor did not engage below the input floor"
            );
        }
    }
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// A below-floor frame whose pledge misses the piece regime must stay
/// serial: no engagement, still byte-exact.
#[test]
fn small_pledge_does_not_engage() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data: Vec<u8> = (0..1024 * 1024).map(|i| (i % 61) as u8).collect();
    let compressed = bulk::compress_with(
        &data,
        &EncoderOptions::new(Level::Fastest)
            .workers(4)
            .checksum(true),
    )
    .unwrap();
    assert!(compressed.len() < 512 * 1024);
    let before = piece_engagements();
    assert_eq!(decode_mt(&compressed, data.len(), 4), data);
    assert_eq!(piece_engagements(), before, "sub-regime pledge engaged");
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// Byte offset of a pledged frame's Frame_Content_Size field (the encoder
/// always emits the window descriptor and no dictionary id, so the field
/// starts right behind them).
fn fcs_at(frame: &[u8]) -> usize {
    let fhd = frame[4];
    assert_eq!(fhd & 3, 0, "no dictionary id expected");
    assert_eq!((fhd >> 5) & 1, 0, "no single-segment flag expected");
    assert!(fhd >> 6 != 0, "no FCS field present");
    5 + 1
}

/// A patched pledge kills every candidate grid (staged output cannot tile
/// it), so the piece driver falls back to its serial stage B — which must
/// verify the frame's declared size like the sequential decoder instead of
/// returning the executed byte count.
#[test]
fn pledged_fcs_mismatch_errors_through_serial_fallback() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data = textish(8 * 1024 * 1024);
    let opts = EncoderOptions::new(Level::Fastest)
        .workers(4)
        .checksum(true)
        .pledged_size(Some(data.len() as u64));
    let mut enc = zstdx::stream::write::Encoder::with_options(Vec::new(), opts).unwrap();
    enc.write_all(&data).unwrap();
    let mut compressed = enc.finish().unwrap();
    let at = fcs_at(&compressed);
    compressed[at] += 1;

    let err =
        bulk::decompress_with(&compressed, 1 << 20, &DecoderOptions::new().threads(4)).unwrap_err();
    assert!(
        err.to_string().contains("Frame_Content_Size mismatch"),
        "{err}"
    );
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(false);
}

/// Handcrafted frame whose staged prefix hits the pledge exactly while the
/// frame keeps producing output: 16 raw 128-KiB blocks (2 MiB = the
/// pledge), then ~50k compressed restart blocks (7 bytes out each). The
/// head stages in microseconds (raw staging only records body ranges), so
/// the prefix [0, 2 MiB) is cut and validated - raw blocks carry no
/// sequences, no piece reads below its start - and a winner can settle
/// long before the tail's single big final segment finishes its ~50k
/// section decodes. The verdict must stay unconsumable until staging
/// completes: taking the pieces then would silently drop the tail and
/// return Ok(pledge) where every other path reports the Frame_Content_Size
/// mismatch. The head-to-tail staging ratio (~us vs ~ms) pins the race
/// pre-fix; post-fix the outcome is timing-independent.
#[test]
fn overlong_frame_after_early_winner_errors() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(u64::MAX);
    set_piece_decode_for_tests(true);

    let block = vec![0xaau8; 128 * 1024];
    let push_raw = |frame: &mut Vec<u8>, last: bool| {
        let raw = ((block.len() as u32) << 3) | u32::from(last);
        frame.extend_from_slice(&raw.to_le_bytes()[..3]);
        frame.extend_from_slice(&block);
    };
    let mut frame = Vec::new();
    frame.extend_from_slice(&0xfd2fb528u32.to_le_bytes());
    frame.push(0x80); // FCS flag 2 (4-byte field), no single segment/checksum/dict
    frame.push(0x38); // window log 17 (128 KiB): full-size raw blocks are legal
    frame.extend_from_slice(&(2 * 1024 * 1024u32).to_le_bytes());
    for _ in 0..16 {
        push_raw(&mut frame, false);
    }
    // Restart blocks: raw literals + one RLE-mode sequence (explicit FSE
    // tables, no Huffman rebuild) - the restart points past the frame
    // start, so the scan cuts segments around them and the bulk of them
    // lands in one big slowly-staged final segment.
    let restart = [
        0x20u8, 0x30, 0x31, 0x32, 0x33, // raw literals section, 4 bytes
        0x01, 0x54, 0x04, 0x00, 0x00, 0x01, // 1 sequence, all-RLE FSE modes
    ];
    let tail_blocks = 50_000;
    for i in 0..tail_blocks {
        let raw = ((restart.len() as u32) << 3) | (2 << 1) | u32::from(i + 1 == tail_blocks);
        frame.extend_from_slice(&raw.to_le_bytes()[..3]);
        frame.extend_from_slice(&restart);
    }

    // Sequential baseline: the lie is reported (decode_all_to_vec needs the
    // geometric retry to fit the actual ~2.35 MiB output first).
    let mut capacity = 1 << 20;
    let err = loop {
        let mut seq_out = Vec::with_capacity(capacity);
        match FrameDecoder::new().decode_all_to_vec(&frame, &mut seq_out) {
            Ok(()) => panic!("sequential decoder accepted the overlong frame"),
            Err(FrameDecoderError::TargetTooSmall) => capacity *= 2,
            Err(e) => break e,
        }
    };
    assert!(
        err.to_string().contains("Frame_Content_Size mismatch"),
        "{err}"
    );

    let err =
        bulk::decompress_with(&frame, 1 << 20, &DecoderOptions::new().threads(8)).unwrap_err();
    assert!(
        err.to_string().contains("Frame_Content_Size mismatch"),
        "{err}"
    );
    set_piece_decode_for_tests(false);
}

/// Seeded corruption smoke: pseudo-random mutations over a ramp frame and
/// a plain MT frame must never panic or hang through either parallel entry
/// point; decode errors and checksum mismatches are both acceptable
/// verdicts (the fuzz target decode_mt covers the same property with
/// byte-exact sequential parity; this pins it in the test suite).
#[test]
fn mutation_smoke_no_panics() {
    let _guard = serial();
    set_mt_ramp_depth_for_tests(RAMP);
    set_piece_decode_for_tests(true);
    let data = records(4 * 1024 * 1024);
    let ramp = bulk::compress_with(
        &data,
        &EncoderOptions::new(Level::Fastest)
            .workers(4)
            .checksum(true),
    )
    .unwrap();
    set_mt_ramp_depth_for_tests(u64::MAX);
    let plain = bulk::compress_with(
        &data,
        &EncoderOptions::new(Level::Balanced)
            .workers(2)
            .checksum(true),
    )
    .unwrap();

    let mut state = 0x243f_6a88_85a3_08d3u64;
    let mut next = |modulus: u64| -> u64 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 33) % modulus
    };
    for _ in 0..256 {
        for frame in [&ramp, &plain] {
            let mut c = frame.clone();
            for _ in 0..=next(8) {
                let pos = next(c.len() as u64) as usize;
                c[pos] ^= 1 + next(255) as u8;
            }
            let _ = bulk::decompress_with(&c, 1 << 20, &DecoderOptions::new().threads(4));
            let mut appended = Vec::new();
            let _ = zstdx::decoding::mt_decode_to_vec_for_tests(&c, &mut appended, 4, MAX_WINDOW);
        }
    }
    set_piece_decode_for_tests(false);
}

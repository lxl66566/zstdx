#![no_main]
//! Pooled dictionary encode identity + roundtrip over the dictionary
//! attachment surfaces (R55-R58): `bulk::compress_with` with a raw and a
//! parsed dictionary, the compat `bulk::Compressor` raw attachment
//! (repeat calls, re-set, error replay), and a reused `FrameCompressor`
//! interleaving `set_dictionary`/`set_parsed_dictionary` across frames
//! (the seed-image cache's displacement paths).
//!
//! Properties: an invalid dictionary surfaces as the documented error on
//! every fallible surface (never a panic; the low-level compressor's raw
//! form documents a compress-time panic, so it only ever sees
//! pre-validated bytes); every produced frame decodes back to the payload
//! through our decoder with the dictionary attached; the second identical
//! call's bytes equal the first call's (fresh-seed determinism on the raw
//! path, image-cache restore exactness on the parsed path); the cached
//! path's frame equals the fresh-parse path's.

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use zstdx::{
    DecoderOptions, EncoderDictionary, EncoderOptions, Level, bulk, compat,
    encoding::{FrameCompressor, MatchGeneratorDriver},
};

const LADDER: [Level; 4] = [Level::Fastest, Level::Fast, Level::Balanced, Level::Best];

fn u16_at(data: &[u8], i: usize) -> usize {
    usize::from(u16::from_le_bytes([
        data.get(i).copied().unwrap_or(0),
        data.get(i + 1).copied().unwrap_or(0),
    ]))
}

/// Cyclic fill from a template so short inputs still yield full-length
/// buffers (an empty template degenerates to zeros).
fn fill(template: &[u8], len: usize) -> Vec<u8> {
    if template.is_empty() {
        return vec![0u8; len];
    }
    (0..len).map(|i| template[i % template.len()]).collect()
}

/// The template slice starting at `off` (cyclically).
fn region(pool: &[u8], off: usize) -> &[u8] {
    if pool.is_empty() {
        &[]
    } else {
        &pool[off % pool.len()..]
    }
}

fn decode_with_dict(frame: &[u8], dict: &[u8], payload: &[u8], what: &str) {
    let out = bulk::decompress_with(frame, 0, &DecoderOptions::new().dictionary(dict))
        .unwrap_or_else(|e| panic!("{what} does not decode through our decoder: {e}"));
    assert_eq!(&out[..], payload, "{what} roundtrip differs");
}

fn decode_plain(frame: &[u8], payload: &[u8], what: &str) {
    let out = bulk::decompress(frame, 0)
        .unwrap_or_else(|e| panic!("{what} does not decode through our decoder: {e}"));
    assert_eq!(&out[..], payload, "{what} roundtrip differs");
}

/// One frame out of a reused compressor (the drain is swapped fresh and
/// retrieved after `compress`).
fn fc_frame<'a>(
    fc: &mut FrameCompressor<Cursor<&'a [u8]>, Vec<u8>, MatchGeneratorDriver>,
    payload: &'a [u8],
) -> Vec<u8> {
    let _old = fc.set_drain(Vec::new());
    fc.set_source(Cursor::new(payload));
    fc.compress();
    fc.take_drain().expect("drain was just set")
}

fuzz_target!(|data: &[u8]| {
    dict_small_call_seed(data);
    dict_window_echo_seed(data);

    // Parameter head; short inputs default everything.
    let level = LADDER[data.first().copied().unwrap_or(0) as usize % LADDER.len()];
    let other_level = LADDER[(data.first().copied().unwrap_or(0) as usize
        + 1
        + data.get(12).copied().unwrap_or(0) as usize % (LADDER.len() - 1))
        % LADDER.len()];
    let mut mask = data.get(1).copied().unwrap_or(0);
    if mask == 0 {
        mask = 0b1111;
    }
    let shape = data.get(2).copied().unwrap_or(0);
    let plen = u16_at(data, 3) % (64 * 1024);
    // At least 2 bytes: the truncation shape halves the length, and an
    // empty dictionary is a legitimate parse whose attach/detach
    // semantics differ per surface (options attach, compat detaches) —
    // the cross-surface byte identity below assumes a non-empty one.
    let dlen = 2 + u16_at(data, 5) % (32 * 1024);
    let pool = &data[13.min(data.len())..];

    // The dictionary blob: a slice of the input at a mutated offset/width,
    // then the shape's truncation/flip (formatted-shaped slices come from
    // the seed corpus; any bytes form a raw-content dictionary).
    let mut dict: Vec<u8> = fill(region(pool, u16_at(data, 9)), dlen);
    match (shape >> 1) % 4 {
        1 => dict.truncate(dict.len() / 2),
        2 => {
            let mid = dict.len() / 2;
            dict[mid] ^= 0xff;
        },
        3 => {
            let mid = dict.len() / 2;
            dict[mid] ^= 0xff;
            dict.truncate(dict.len().saturating_sub(dict.len() / 4));
        },
        _ => {},
    }
    // A second, differently-sized slice of the same bytes for the
    // displacement pattern (its parse validity is checked before use).
    let dict2: Vec<u8> = fill(&dict, 1 + dict.len() * (1 + shape as usize % 7) / 8);

    // The payload: either pure input bytes or half dictionary-correlated
    // (the correlated half exercises dictionary matches).
    let template = region(pool, u16_at(data, 7));
    let payload: Vec<u8> = if shape & 1 != 0 && !dict.is_empty() {
        let head = fill(&dict, plen / 2);
        let mut p = head;
        p.extend(fill(template, plen - p.len()));
        p
    } else {
        fill(template, plen)
    };
    let pledge = Some(payload.len() as u64);

    let parsed = EncoderDictionary::parse(&dict);
    let parsed2 = EncoderDictionary::parse(&dict2);

    match parsed {
        // The documented error surfaces: `compress_with` fails, the compat
        // attachment errors at the first compress and replays at every
        // later one, and detaching heals.
        Err(parse_err) => {
            let opts = EncoderOptions::new(level).dictionary(&dict);
            match bulk::compress_with(&payload, &opts) {
                Err(e) => assert!(
                    matches!(e, zstdx::Error::Dictionary(_)),
                    "wrong error for an invalid dictionary: {e} (parse said {parse_err})"
                ),
                Ok(frame) => panic!(
                    "compress_with accepted a dictionary the parse rejected: {} bytes",
                    frame.len()
                ),
            }
            let li = level.as_i32();
            let mut c = compat::bulk::Compressor::with_dictionary(li, &dict).unwrap();
            assert!(c.compress(&payload).is_err(), "first compress must fail");
            assert!(c.compress(&payload).is_err(), "the failure must replay");
            c.set_dictionary(li, &dict).unwrap();
            assert!(
                c.compress(&payload).is_err(),
                "a re-set attachment must re-parse and fail again"
            );
            c.set_dictionary(li, &[]).unwrap();
            let plain = c
                .compress(&payload)
                .expect("detaching must heal the compressor");
            decode_plain(&plain, &payload, "post-detach plain frame");
        },
        Ok(parsed) => {
            // (a) bulk: raw and parsed attachments, repeat calls.
            let opts_raw = EncoderOptions::new(level)
                .dictionary(&dict)
                .pledged_size(pledge);
            let r1 = bulk::compress_with(&payload, &opts_raw).unwrap();
            let r2 = bulk::compress_with(&payload, &opts_raw).unwrap();
            assert_eq!(r1, r2, "raw-path repeat call diverged");

            let opts_par = EncoderOptions::new(level)
                .parsed_dictionary(&parsed)
                .pledged_size(pledge);
            let p1 = bulk::compress_with(&payload, &opts_par).unwrap();
            let p2 = bulk::compress_with(&payload, &opts_par).unwrap();
            assert_eq!(
                p1, p2,
                "cached-path frame differs from the fresh-parse frame"
            );
            assert_eq!(
                r1, p1,
                "raw and parsed attachments produce different frames"
            );
            decode_with_dict(&r1, &dict, &payload, "raw-path frame");
            decode_with_dict(&p2, &dict, &payload, "cached-path frame");

            // (b) the compat attachment: repeat calls ride the cached
            // parse, a re-set discards it wholesale.
            if mask & 0b10 != 0 {
                let li = level.as_i32();
                let mut c = compat::bulk::Compressor::with_dictionary(li, &dict).unwrap();
                let c1 = c.compress(&payload).unwrap();
                let c2 = c.compress(&payload).unwrap();
                assert_eq!(c1, c2, "compat repeat call diverged");
                assert_eq!(
                    c1, r1,
                    "compat frame differs from the equivalent compress_with call"
                );
                c.set_dictionary(li, &dict).unwrap();
                let c3 = c.compress(&payload).unwrap();
                assert_eq!(c3, c1, "re-set attachment diverged");
                decode_with_dict(&c3, &dict, &payload, "compat frame");
                c.set_dictionary(li, &[]).unwrap();
                let plain = c.compress(&payload).unwrap();
                decode_plain(&plain, &payload, "compat detached plain frame");
            }

            // (c) a reused low-level compressor: parsed and raw
            // attachments displaced across sequential frames (the raw
            // form re-parses per frame, so every swap displaces the seed
            // image), with a second compressor at another level
            // interleaved; identical repeats must stay byte-identical.
            // The source length is always declared: the unpledged raw
            // form sizes its window from the dictionary content alone and
            // emits blocks past it (engine bug, referred — see the R59B
            // campaign notes), so the documented shape-declaring use is
            // what runs here.
            if mask & 0b100 != 0 {
                let shape_len = zstdx::InputShape::default().with_len(payload.len() as u64);
                let mut fc: FrameCompressor<Cursor<&[u8]>, Vec<u8>, MatchGeneratorDriver> =
                    FrameCompressor::new(level);
                fc.set_input_shape(shape_len);
                let mut fc2: FrameCompressor<Cursor<&[u8]>, Vec<u8>, MatchGeneratorDriver> =
                    FrameCompressor::new(other_level);
                fc2.set_input_shape(shape_len);

                let f1 = {
                    fc.set_parsed_dictionary(&parsed);
                    fc_frame(&mut fc, &payload)
                };
                let f2 = {
                    fc.set_dictionary(&dict);
                    fc_frame(&mut fc, &payload)
                };
                let f3 = {
                    fc.set_parsed_dictionary(&parsed);
                    fc_frame(&mut fc, &payload)
                };
                let f4 = match &parsed2 {
                    Ok(p2d) => {
                        fc2.set_parsed_dictionary(p2d);
                        Some(fc_frame(&mut fc2, &payload))
                    },
                    // The raw form documents a compress-time panic on
                    // invalid bytes, so only pre-validated dicts go in.
                    Err(_) => None,
                };
                // Consecutive identical calls: a guaranteed seed-image
                // cache hit on the second.
                let f5 = fc_frame(&mut fc, &payload);
                let f6 = fc_frame(&mut fc, &payload);

                assert_eq!(f5, f6, "seed-image cache restore is not exact");
                assert_eq!(f1, f3, "parsed frame changed across displacements");
                assert_eq!(f1, f5, "displacement changed the frame bytes");
                assert_eq!(f2, f1, "raw and parsed low-level frames differ");
                for (f, what) in [
                    (&f1, "low-level parsed frame"),
                    (&f2, "low-level raw frame"),
                    (&f5, "low-level cached frame"),
                ] {
                    decode_with_dict(f, &dict, &payload, what);
                }
                if let Some(f4) = &f4 {
                    decode_with_dict(f4, &dict2, &payload, "low-level second-dict frame");
                }
            }

            // (d) the stream write core on the same pooled thread: a pledged
            // frame takes the fast/dfast attached-table restore (and must
            // equal the bulk frame on the attach band), while an unpledged
            // frame keeps the copied image; repeats must stay byte-identical
            // and every frame roundtrip through the dictionary.
            if mask & 0b1000 != 0 {
                use std::io::Write as _;
                let encode_stream = |pledge: bool| -> Vec<u8> {
                    let mut opts = EncoderOptions::new(level).parsed_dictionary(&parsed);
                    if pledge {
                        opts = opts.pledged_size(Some(payload.len() as u64));
                    }
                    let mut sink = Vec::new();
                    let mut enc =
                        zstdx::stream::write::Encoder::with_options(&mut sink, opts).unwrap();
                    enc.write_all(&payload).unwrap();
                    enc.finish().unwrap();
                    sink
                };
                let pledged1 = encode_stream(true);
                let span = dict.len() + payload.len();
                let attach_band = match level {
                    Level::Fastest => payload.len() <= 8 * 1024 && span <= 16 * 1024 * 1024,
                    Level::Fast => span <= 256 * 1024 && payload.len() <= 32 * 1024,
                    _ => false,
                };
                if attach_band {
                    assert_eq!(pledged1, p1, "pledged stream dict frame differs from bulk");
                }
                decode_with_dict(&pledged1, &dict, &payload, "pledged stream dict frame");
                let pledged2 = encode_stream(true);
                assert_eq!(pledged2, pledged1, "pooled stream dict restore diverged");
                let open1 = encode_stream(false);
                decode_with_dict(&open1, &dict, &payload, "open stream dict frame");
                let open2 = encode_stream(false);
                assert_eq!(open2, open1, "open stream dict frame repeat diverged");
                // Pledged again after the open frame: the open restore
                // detached the attached tables, so the re-attach clears and
                // restores the same bytes.
                assert_eq!(
                    encode_stream(true),
                    pledged1,
                    "post-open re-attach diverged"
                );
            }
        },
    }
});

/// Committed R158 dictionary small-call seed: one cell per input over the
/// attached fast and dfast row geometries (H15 fast, dfast (17,16) and
/// (18,18)), the attach-gate payload edges and a non-attached control,
/// with a 97-symbol literal payload that drives the description-floor
/// reuse arm. Every cell checks raw/parsed repeat identity and the
/// dictionary roundtrip on the shared pooled state.
fn dict_small_call_seed(data: &[u8]) {
    let byte = |i: usize| data.get(i).copied().unwrap_or(0x5a);
    // One cell per input is cheap; a quarter-gated slice keeps the target's
    // per-input cost bounded while a campaign still covers every cell.
    if byte(12) & 3 != 0 {
        return;
    }
    const CELLS: [(i32, usize, usize); 10] = [
        (1, 8 * 1024, 50),
        (1, 64 * 1024, 4096),
        (1, 32 * 1024, 8 * 1024 + 1),
        (3, 64 * 1024, 50),
        (3, 64 * 1024, 8192),
        (4, 120 * 1024, 20 * 1024),
        (4, 120 * 1024, 32 * 1024 + 1),
        (9, 16 * 1024, 4096),
        (1, 8 * 1024, 2 * 128 * 1024),
        (3, 64 * 1024, 2 * 128 * 1024),
    ];
    let (level_raw, dict_len, plen) = CELLS[byte(13) as usize % CELLS.len()];
    let mut dict: Vec<u8> = (0..dict_len)
        .map(|i| data.get(i % data.len().max(1)).copied().unwrap_or(0xa5))
        .collect();
    // Raw dictionary: keep the formatted-dictionary magic clear.
    dict[..4].fill(0x5a);
    let payload: Vec<u8> = if plen == 2 * 128 * 1024 {
        // Two full blocks: block one builds a Huffman table over a
        // 97-symbol alphabet, block two carries 32 literals (largest
        // symbol 96) ahead of one long copy, entering the description-floor
        // reuse arm on a raw dictionary frame.
        const BLOCK: usize = 128 * 1024;
        let mut s = 0x0123_4567_89ab_cdefu64;
        let mut first = Vec::with_capacity(BLOCK);
        for _ in 0..BLOCK {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            first.push(((s >> 33) as usize % 97) as u8);
        }
        let mut p = Vec::with_capacity(plen);
        p.extend_from_slice(&first);
        let lit_start = p.len();
        let mut l = 0x9e37_79b9u64;
        for i in 0..32 {
            l ^= l << 13;
            l ^= l >> 7;
            l ^= l << 17;
            p.push(((l >> 40) as usize % 89) as u8);
            if i == 31 {
                p[lit_start + i] = 96;
            }
        }
        p.extend_from_slice(&first[..BLOCK - 32]);
        p
    } else if plen == 50 {
        let mut p = Vec::with_capacity(plen);
        let seed = byte(14);
        for i in 0..plen {
            p.push(((i as u8).wrapping_mul(37).wrapping_add(seed) % 90) as u8);
        }
        p[plen - 1] = 96;
        p
    } else {
        fill(region(&dict, byte(15) as usize), plen)
    };
    let level = Level::from_zstd(level_raw);
    let parsed = EncoderDictionary::parse(&dict).unwrap();
    let opts_raw = EncoderOptions::new(level).checksum(false).dictionary(&dict);
    let r1 = bulk::compress_with(&payload, &opts_raw).unwrap();
    let r2 = bulk::compress_with(&payload, &opts_raw).unwrap();
    assert_eq!(r1, r2, "small-call raw repeat diverged");
    let opts_par = EncoderOptions::new(level)
        .checksum(false)
        .parsed_dictionary(&parsed);
    let p1 = bulk::compress_with(&payload, &opts_par).unwrap();
    let p2 = bulk::compress_with(&payload, &opts_par).unwrap();
    assert_eq!(p1, p2, "small-call cached repeat diverged");
    assert_eq!(r1, p1, "small-call raw and parsed frames differ");
    decode_with_dict(&p1, &dict, &payload, "small-call dict frame");
}

/// Deterministic xorshift64 source, seeded from the fuzz bytes.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 33) as u8
    }
}

/// Dictionary content echoed past a FORCED window (R73): the payload
/// repeats dictionary fragments at spans the declared window does not
/// cover, compressed with the raw dictionary attached and the window
/// forced small — the window-adoption edge a plain payload corpus never
/// reaches (the R71 campaign limit). The frame decodes back through our
/// streaming decoder and the reference STREAMING decoder with the
/// dictionary (the generation model: dictionary content past the ring
/// wrap is not reachable, so any offset the encoder emits past the
/// window into expired dictionary content rejects there).
fn dict_window_echo_seed(data: &[u8]) {
    let byte = |i: usize| data.get(i).copied().unwrap_or(0x5a);
    let seed = u64::from_le_bytes([
        byte(0),
        byte(1),
        byte(2),
        byte(3),
        byte(4),
        byte(5),
        byte(6),
        byte(7),
    ]) | 0x0123_4567_89ab_cdef;
    let mut rng = Rng(seed);
    let dict_len = [4 * 1024usize, 8 * 1024, 16 * 1024][byte(0) as usize % 3];
    let mut dict: Vec<u8> = (0..dict_len)
        .map(|i| data.get(i % data.len().max(1)).copied().unwrap_or(0xa5))
        .collect();
    // Keep the dictionary raw whatever the fuzz bytes: a magic prefix
    // would route the parse into the formatted path (and fail there).
    dict[..4].fill(0x5a);
    let window_log = 10 + byte(1) as usize % 3;
    let window = 1usize << window_log;
    let len = (window * 6).min(32 * 1024);

    // The payload: dictionary fragments re-drawn with window-spanning
    // gaps, or the dictionary's head replayed a half-payload later.
    let payload: Vec<u8> = match byte(2) & 1 {
        0 => {
            let nfrag = 8 + rng.next() as usize % 24;
            let frag_len = 8 + rng.next() as usize % 24;
            let frags: Vec<&[u8]> = (0..nfrag)
                .map(|k| {
                    let start = (k * 37 + 11) % (dict_len - frag_len);
                    &dict[start..start + frag_len]
                })
                .collect();
            let gap = window / 2 + rng.next() as usize % (window / 2).max(1) + 1;
            let mut out = Vec::with_capacity(len);
            while out.len() < len {
                out.extend_from_slice(frags[rng.next() as usize % nfrag]);
                for _ in 0..gap {
                    out.push(rng.byte());
                }
            }
            out.truncate(len);
            out
        },
        _ => {
            let mut out = Vec::with_capacity(len);
            while out.len() < len / 2 {
                for _ in 0..(16 + rng.next() as usize % 32) {
                    out.push(rng.byte());
                }
            }
            let echo = &dict[..(len - out.len()).min(dict.len())];
            out.extend_from_slice(echo);
            out.truncate(len);
            out
        },
    };

    let level = Level::from_zstd([3i32, 9, 13, 19][byte(3) as usize % 4]);
    let opts = EncoderOptions::new(level)
        .dictionary(&dict)
        .with_input_shape(zstdx::InputShape::default().with_window_log(window_log as u32));
    let frame = bulk::compress_with(&payload, &opts).unwrap();

    // Own streaming decode with the dictionary attached the options way.
    let mut streaming_decoder = zstdx::decoding::FrameDecoder::new();
    streaming_decoder
        .add_options_dict(std::sync::Arc::new(
            zstdx::decoding::Dictionary::load(&dict).unwrap(),
        ))
        .unwrap();
    let mut dec =
        zstdx::decoding::StreamingDecoder::new_with_decoder(frame.as_slice(), streaming_decoder)
            .unwrap();
    let mut back = Vec::with_capacity(payload.len() + 16);
    std::io::Read::read_to_end(&mut dec, &mut back).unwrap();
    assert_eq!(
        &back[..],
        &payload[..],
        "zstdx streaming dict-echo decode differs"
    );

    // Reference streaming decode with the dictionary.
    let mut zback = Vec::new();
    let mut zdec = zstd::stream::Decoder::with_dictionary(frame.as_slice(), &dict).unwrap();
    std::io::Read::read_to_end(&mut zdec, &mut zback)
        .expect("reference rejects the dict-echo frame");
    assert_eq!(&zback[..], &payload[..], "zstd dict-echo bytes differ");
}

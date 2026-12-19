#[cfg(all(test, feature = "std"))]
use crate::tests::mem_gate::{HeavyMem, heavy_mem};
#[test]
fn test_dict_parsing() {
    use alloc::vec;

    use crate::decoding::dictionary::Dictionary;
    let mut raw = vec![0u8; 8];

    // correct magic num
    raw[0] = 0x37;
    raw[1] = 0xa4;
    raw[2] = 0x30;
    raw[3] = 0xec;

    // dict-id
    let dict_id = 0x47232101;
    raw[4] = 0x01;
    raw[5] = 0x21;
    raw[6] = 0x23;
    raw[7] = 0x47;

    // tables copied from ./dict_tests/dictionary
    let raw_tables = &[
        54, 16, 192, 155, 4, 0, 207, 59, 239, 121, 158, 116, 220, 93, 114, 229, 110, 41, 249, 95,
        165, 255, 83, 202, 254, 68, 74, 159, 63, 161, 100, 151, 137, 21, 184, 183, 189, 100, 235,
        209, 251, 174, 91, 75, 91, 185, 19, 39, 75, 146, 98, 177, 249, 14, 4, 35, 0, 0, 0, 40, 40,
        20, 10, 12, 204, 37, 196, 1, 173, 122, 0, 4, 0, 128, 1, 2, 2, 25, 32, 27, 27, 22, 24, 26,
        18, 12, 12, 15, 16, 11, 69, 37, 225, 48, 20, 12, 6, 2, 161, 80, 40, 20, 44, 137, 145, 204,
        46, 0, 0, 0, 0, 0, 116, 253, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    raw.extend(&raw_tables[..]);

    // offset history 3,10,25 (every rep must fall inside the 25 content bytes,
    // mirroring libzstd's ZSTD_loadDEntropy check)
    raw.extend(vec![3, 0, 0, 0]);
    raw.extend(vec![10, 0, 0, 0]);
    raw.extend(vec![25, 0, 0, 0]);

    // just some random bytes
    let raw_content = vec![
        1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 1, 1, 123, 3, 234, 23, 234, 34, 23, 234, 34, 34, 234, 234,
    ];
    raw.extend(&raw_content);

    let dict = Dictionary::decode_dict(&raw).unwrap();

    assert_eq!(dict.id, dict_id, "Dict-id did not get parsed correctly");
    assert_eq!(
        dict.dict_content, raw_content,
        "dict content did not get parsed correctly"
    );
    assert_eq!(
        dict.offset_hist,
        [3, 10, 25],
        "offset history did not get parsed correctly"
    );

    // test magic num checking
    raw[0] = 1;
    raw[1] = 1;
    raw[2] = 1;
    raw[3] = 1;
    assert!(
        Dictionary::decode_dict(&raw).is_err(),
        "The dict got decoded but the magic num was incorrect!"
    );

    // a rep of 0 or one past the content size is rejected at load time
    raw[0] = 0x37;
    raw[1] = 0xa4;
    raw[2] = 0x30;
    raw[3] = 0xec;
    let corrupt_reps: [&[u8]; 2] = [
        &[0, 0, 0, 0, 10, 0, 0, 0, 25, 0, 0, 0], // rep1 == 0
        &[3, 0, 0, 0, 10, 0, 0, 0, 26, 0, 0, 0], // rep3 > content size
    ];
    for reps in corrupt_reps {
        let mut corrupt = raw[..raw.len() - 12 - raw_content.len()].to_vec();
        corrupt.extend_from_slice(reps);
        corrupt.extend_from_slice(&raw_content);
        assert!(
            Dictionary::decode_dict(&corrupt).is_err(),
            "dict with reps {reps:?} must be rejected"
        );
    }
}

#[test]
fn test_dict_decoding() {
    extern crate std;
    use alloc::{borrow::ToOwned, string::String, vec::Vec};
    use std::{
        fs,
        io::{BufReader, Read},
        println,
    };

    use crate::decoding::{BlockDecodingStrategy, FrameDecoder};

    let mut success_counter = 0;
    let mut fail_counter_diff = 0;
    let mut fail_counter_size = 0;
    let mut fail_counter_bytes_read = 0;
    let mut total_counter = 0;
    let mut failed: Vec<String> = Vec::new();

    let mut speeds = Vec::new();
    let mut speeds_read = Vec::new();

    let Some(entries) = super::fixture_entries("./dict_tests/files") else {
        return;
    };
    let mut files: Vec<_> = entries.into_iter().collect();
    let dict = BufReader::new(fs::File::open("./dict_tests/dictionary").unwrap());
    let dict: Vec<u8> = dict.bytes().map(|x| x.unwrap()).collect();

    files.sort_by_key(|x| match x {
        Err(_) => String::new(),
        Ok(entry) => entry.path().to_str().unwrap().to_owned(),
    });

    let mut frame_dec = FrameDecoder::new();
    let dict = crate::decoding::dictionary::Dictionary::decode_dict(&dict).unwrap();
    frame_dec.add_dict(dict).unwrap();

    for file in files {
        let f = file.unwrap();
        let metadata = f.metadata().unwrap();
        let file_size = metadata.len();

        let p = String::from(f.path().to_str().unwrap());
        // corpus files are generated with a lowercase .zst suffix
        #[allow(clippy::case_sensitive_file_extension_comparisons)]
        if !p.ends_with(".zst") {
            continue;
        }
        println!("Trying file: {p}");

        let mut content = fs::File::open(f.path()).unwrap();

        frame_dec.reset(&mut content).unwrap();

        let start_time = std::time::Instant::now();
        /////DECODING
        frame_dec
            .decode_blocks(&mut content, BlockDecodingStrategy::All)
            .unwrap();
        let result = frame_dec.collect().unwrap();
        let end_time = start_time.elapsed();

        match frame_dec.get_checksum_from_data() {
            Some(chksum) => {
                #[cfg(feature = "hash")]
                if frame_dec.get_calculated_checksum().unwrap() == chksum {
                    println!("Checksums are ok!\n");
                } else {
                    println!(
                        "Checksum did not match! From data: {}, calculated while decoding: {}\n",
                        chksum,
                        frame_dec.get_calculated_checksum().unwrap()
                    );
                }
                #[cfg(not(feature = "hash"))]
                println!("Checksum feature not enabled, skipping. From data: {chksum}\n");
            },
            None => println!("No checksums to test\n"),
        }

        let mut original_p = p.clone();
        original_p.truncate(original_p.len() - 4);
        let original_f = BufReader::new(fs::File::open(original_p).unwrap());
        let original: Vec<u8> = original_f.bytes().map(|x| x.unwrap()).collect();

        println!("Results for file: {}", p.clone());
        let mut success = true;

        if original.len() != result.len() {
            println!(
                "Result has wrong length: {}, should be: {}",
                result.len(),
                original.len()
            );
            success = false;
            fail_counter_size += 1;
        }

        if frame_dec.bytes_read_from_source() != file_size {
            println!(
                "Framedecoder counted wrong amount of bytes: {}, should be: {}",
                frame_dec.bytes_read_from_source(),
                file_size
            );
            success = false;
            fail_counter_bytes_read += 1;
        }

        let mut counter = 0;
        let min = if original.len() < result.len() {
            original.len()
        } else {
            result.len()
        };
        for idx in 0..min {
            if original[idx] != result[idx] {
                counter += 1;
                // println!(
                //    "Original {} not equal to result {} at byte: {}",
                //    original[idx], result[idx], idx,
                //);
            }
        }

        if counter > 0 {
            println!("Result differs in at least {counter} bytes from original");
            success = false;
            fail_counter_diff += 1;
        }

        if success {
            success_counter += 1;
        } else {
            failed.push(p.clone());
        }
        total_counter += 1;

        let dur = end_time.as_micros() as usize;
        let speed = result.len()
            / if dur == 0 {
                1
            } else {
                dur
            };
        let speed_read = file_size as usize
            / if dur == 0 {
                1
            } else {
                dur
            };
        println!("SPEED: {speed}");
        println!("SPEED_read: {speed_read}");
        speeds.push(speed);
        speeds_read.push(speed_read);
    }

    println!("###################");
    println!("Summary:");
    println!("###################");
    println!(
        "Total: {total_counter}, Success: {success_counter}, WrongSize: {fail_counter_size}, \
         WrongBytecount: {fail_counter_bytes_read}, Diffs: {fail_counter_diff}"
    );
    println!("Failed files: ");
    for f in &failed {
        println!("{f}");
    }

    let speed_len = speeds.len();
    let sum_speed: usize = speeds.into_iter().sum();
    let avg_speed = sum_speed / speed_len;
    let avg_speed_bps = avg_speed * 1_000_000;
    if avg_speed_bps < 1000 {
        println!("Average speed: {avg_speed_bps} B/s");
    } else if avg_speed_bps < 1_000_000 {
        println!("Average speed: {} KB/s", avg_speed_bps / 1000);
    } else {
        println!("Average speed: {} MB/s", avg_speed_bps / 1_000_000);
    }

    let speed_read_len = speeds_read.len();
    let sum_speed_read: usize = speeds_read.into_iter().sum();
    let avg_speed_read = sum_speed_read / speed_read_len;
    let avg_speed_read_bps = avg_speed_read * 1_000_000;
    if avg_speed_read_bps < 1000 {
        println!("Average speed reading: {avg_speed_read_bps} B/s");
    } else if avg_speed_bps < 1_000_000 {
        println!("Average speed reading: {} KB/s", avg_speed_read_bps / 1000);
    } else {
        println!(
            "Average speed reading: {} MB/s",
            avg_speed_read_bps / 1_000_000
        );
    }

    assert!(failed.is_empty(), "failed files: {failed:?}");
}

/// Encoder-side dictionary roundtrips and libzstd interop over the real
/// `zstd --train` fixture: compress the raw .service files against the
/// dictionary, decode with our decoder and with libzstd, and cross-check
/// sizes against libzstd's own dictionary encoding of the same files.
#[test]
fn test_dict_encoding() {
    extern crate std;
    use alloc::vec::Vec;
    use std::fs;

    let Some(entries) = super::fixture_entries("./dict_tests/files") else {
        return;
    };
    let dict: Vec<u8> = fs::read("./dict_tests/dictionary").unwrap();

    let mut files: Vec<_> = entries
        .into_iter()
        .filter_map(|f| {
            let p = f.ok()?.path();
            (p.extension()?.to_str()? == "service").then_some(p)
        })
        .collect();
    files.sort();
    let files = &files[..files.len().min(40)];

    let mut ours_smaller = 0;
    let mut theirs_smaller = 0;
    for path in files {
        let data = fs::read(path).unwrap();
        for level in [
            crate::Level::Fastest,
            crate::Level::Fast,
            crate::Level::Balanced,
        ] {
            let opts = crate::EncoderOptions::new(level).dictionary(&dict);
            let compressed = crate::bulk::compress_with(&data, &opts).unwrap();
            // our decoder, dictionary attached
            let dec_opts = crate::DecoderOptions::new().dictionary(&dict);
            let roundtrip =
                crate::bulk::decompress_with(&compressed, data.len(), &dec_opts).unwrap();
            assert_eq!(roundtrip, data, "{path:?} at {level:?}");
            // libzstd decodes our dictionary frames
            let mut zdec = zstd::bulk::Decompressor::with_dictionary(&dict).unwrap();
            let mut zout = alloc::vec![0u8; data.len()];
            let n = zdec.decompress_to_buffer(&compressed, &mut zout).unwrap();
            assert_eq!(&zout[..n], &data[..], "libzstd decode of {path:?}");
            // and encodes the same content for a size cross-check
            let mut zenc = zstd::bulk::Compressor::with_dictionary(level.as_i32(), &dict).unwrap();
            let zcomp = zenc.compress(&data).unwrap();
            if compressed.len() <= zcomp.len() {
                ours_smaller += 1;
            } else {
                theirs_smaller += 1;
            }
        }
    }
    assert!(
        ours_smaller + theirs_smaller > 0,
        "no dictionary comparisons ran"
    );
    std::println!("dict sizes: ours <= libzstd in {ours_smaller}, behind in {theirs_smaller}");
}

/// `FrameCompressor::set_parsed_dictionary` shares one parse across
/// frames: multi-frame reuse on a single compressor produces the exact
/// bytes the raw `set_dictionary` form (one fresh compressor per frame,
/// parse per frame) produces, and the two attach forms displace each
/// other.
#[test]
fn frame_compressor_parsed_dictionary_multi_frame() {
    extern crate std;
    use alloc::vec::Vec;
    use std::fs;

    let Some(entries) = super::fixture_entries("./dict_tests/files") else {
        return;
    };
    let dict: Vec<u8> = fs::read("./dict_tests/dictionary").unwrap();
    let mut files: Vec<_> = entries
        .into_iter()
        .filter_map(|f| {
            let p = f.ok()?.path();
            (p.extension()?.to_str()? == "service").then_some(p)
        })
        .collect();
    files.sort();
    let sources: Vec<Vec<u8>> = files
        .into_iter()
        .take(3)
        .map(|p| fs::read(p).unwrap())
        .collect();
    if sources.is_empty() {
        return;
    }

    // Parsed form: one compressor, many frames, one shared parse.
    let parsed = crate::EncoderDictionary::parse(&dict).unwrap();
    let mut enc = crate::encoding::FrameCompressor::new(crate::Level::Fast);
    enc.set_parsed_dictionary(&parsed);
    let mut parsed_frames = Vec::new();
    for src in &sources {
        enc.set_source(src.as_slice());
        enc.set_drain(Vec::new());
        enc.compress();
        let frame = enc.set_drain(Vec::new()).expect("drain was just set");
        parsed_frames.push(frame);
    }
    assert!(parsed_frames.iter().all(|f| !f.is_empty()));

    // Raw form: a fresh compressor per frame parses its own dictionary and
    // must land on the same bytes.
    for (src, parsed_frame) in sources.iter().zip(&parsed_frames) {
        let mut raw = crate::encoding::FrameCompressor::new(crate::Level::Fast);
        raw.set_dictionary(&dict);
        raw.set_source(src.as_slice());
        let mut out = Vec::new();
        raw.set_drain(&mut out);
        raw.compress();
        assert_eq!(&out, parsed_frame, "raw and parsed forms disagree");
    }

    // The attach forms displace each other: parsed after raw, raw after
    // parsed.
    let src = sources[0].as_slice();
    enc.set_dictionary(&dict);
    enc.set_source(src);
    enc.set_drain(Vec::new());
    enc.compress();
    let raw_again = enc.set_drain(Vec::new()).unwrap();
    assert_eq!(raw_again, parsed_frames[0]);
    enc.set_parsed_dictionary(&parsed);
    enc.set_source(src);
    enc.set_drain(Vec::new());
    enc.compress();
    let parsed_again = enc.set_drain(Vec::new()).unwrap();
    assert_eq!(parsed_again, parsed_frames[0]);

    // and every frame roundtrips through the dictionary decoder
    let mut dec = crate::decoding::FrameDecoder::new();
    dec.add_dict(crate::decoding::Dictionary::decode_dict(&dict).unwrap())
        .unwrap();
    for (src, frame) in sources.iter().zip(&parsed_frames) {
        let mut input = frame.as_slice();
        dec.reset(&mut input).unwrap();
        dec.decode_blocks(&mut input, crate::decoding::BlockDecodingStrategy::All)
            .unwrap();
        assert_eq!(dec.collect().unwrap(), *src);
    }
}

/// The ring decode path (dictionary frames) enforces the declared
/// Frame_Content_Size against its own output count: a pledged dict stream
/// decodes clean, and corrupting only the header's FCS field rejects the
/// frame at the finish point.
#[test]
fn dict_frame_content_size_is_enforced() {
    extern crate std;
    use alloc::{string::String, vec::Vec};
    use std::{fs, println};

    use crate::decoding::{BlockDecodingStrategy, FrameDecoder, errors::FrameDecoderError};

    let Some(dict) = super::fixture_bytes("./dict_tests/dictionary") else {
        return;
    };
    let Some(mut files) = super::fixture_entries("./dict_tests/files") else {
        return;
    };
    files.sort_by_key(|f| match f {
        Ok(entry) => entry.path().to_string_lossy().into_owned(),
        Err(_) => String::new(),
    });
    let Some(path) = files
        .into_iter()
        .filter_map(|f| f.ok().map(|f| f.path()))
        .find(|p| p.extension().is_some_and(|e| e == "service"))
    else {
        return;
    };
    let mut data = fs::read(path).unwrap();
    data.truncate(64 * 1024);

    // A pledged dictionary stream: its header declares the content size.
    let mut sink = Vec::new();
    let mut enc = crate::stream::write::Encoder::with_options(
        &mut sink,
        crate::EncoderOptions::new(crate::Level::Fastest)
            .dictionary(&dict)
            .pledged_size(Some(data.len() as u64)),
    )
    .unwrap();
    crate::io::Write::write_all(&mut enc, &data).unwrap();
    enc.finish().unwrap();

    let decode = |frame: &[u8]| -> Result<Vec<u8>, FrameDecoderError> {
        let mut dec = FrameDecoder::new();
        dec.add_dict(crate::decoding::Dictionary::decode_dict(&dict).unwrap())?;
        let mut source = frame;
        dec.reset(&mut source)?;
        dec.decode_blocks(&mut source, BlockDecodingStrategy::All)?;
        dec.collect().ok_or(FrameDecoderError::NotYetInitialized)
    };

    assert_eq!(decode(&sink).unwrap(), data);

    // Corrupt only the declared FCS field: the blocks still decode, the
    // frame must still be rejected, naming the mismatch.
    let (declared, fcs_at) = super::multi_frame::locate_fcs(&sink);
    assert_eq!(declared, data.len() as u64);
    let mut corrupt = sink;
    corrupt[fcs_at] = corrupt[fcs_at].wrapping_add(1);
    match decode(&corrupt) {
        Err(FrameDecoderError::ContentSizeMismatch { declared, actual }) => {
            assert_eq!(declared, data.len() as u64 + 1);
            assert_eq!(actual, data.len() as u64);
        },
        other => panic!("expected ContentSizeMismatch, got {other:?}"),
    }
    println!("dict frame FCS check at {} bytes", data.len());
}

/// Fixtures for the seed-image cache gates: the formatted dictionary plus
/// three payload shapes (4 KiB json-ish, 64 KiB text, 4 KiB of dict-twin
/// repeats) and a raw-content dictionary.
#[cfg(all(test, feature = "std"))]
struct SeedCacheFixtures {
    formatted: alloc::vec::Vec<u8>,
    raw: alloc::vec::Vec<u8>,
    payloads: alloc::vec::Vec<alloc::vec::Vec<u8>>,
}

#[cfg(all(test, feature = "std"))]
fn seed_cache_fixtures() -> Option<SeedCacheFixtures> {
    extern crate std;
    use alloc::{vec, vec::Vec};
    use std::fs;
    let formatted = fs::read("./dict_tests/dictionary").ok()?;
    let mut text = Vec::new();
    for entry in super::fixture_entries("./dict_tests/files")?
        .into_iter()
        .flatten()
    {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("service") {
            text.extend_from_slice(&fs::read(path).unwrap());
            if text.len() >= 64 * 1024 {
                break;
            }
        }
    }
    if text.is_empty() {
        return None;
    }
    let mut json = alloc::string::String::new();
    for i in 0..128 {
        use core::fmt::Write as _;
        core::write!(
            json,
            "{{\"unit\":{},\"state\":\"active\",\"path\":\"/system slice {}\",\"score\":{}}}",
            i,
            i % 7,
            i * 31
        )
        .unwrap();
    }
    // Repeats of dictionary content: the shape the dictionary exists for.
    let twins = formatted[formatted.len() - 4096..].to_vec();
    let raw = formatted[64..64 + 48 * 1024].to_vec();
    Some(SeedCacheFixtures {
        formatted,
        raw,
        payloads: vec![json.into_bytes(), text, twins],
    })
}

/// A dictionary seed-image hit shares its remembered entropy tables with
/// the image instead of cloning them into the frame, and the shared tables
/// still encode byte-identically to a fresh seeding.
#[cfg(feature = "std")]
#[test]
fn dict_seed_cache_shares_entropy_tables() {
    use crate::encoding::frame_compressor::PrevEntropy;
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let parsed = crate::EncoderDictionary::parse(&f.formatted).unwrap();
    let shared = parsed.shared();
    let level = crate::Level::from_zstd(1);
    let payload = &f.payloads[0];
    let shape = crate::InputShape {
        len: Some((payload.len() + shared.content.len()) as u64),
        window_log: None,
    };
    let mut state = crate::encoding::frame_compressor::new_owned_state();
    crate::encoding::dictionary::seed_with_cache(
        &mut state,
        &shared,
        level,
        shape,
        crate::LdmMode::Auto,
    );
    let expected = seed_cache_fresh_frame(&parsed, level, payload);
    let first = crate::encoding::frame_compressor::compress_with_state_dictionary(
        &mut state,
        payload,
        parsed.header_id(),
        false,
        None,
    );
    assert_eq!(first, expected, "fresh capture frame");
    crate::encoding::dictionary::seed_with_cache(
        &mut state,
        &shared,
        level,
        shape,
        crate::LdmMode::Auto,
    );
    assert!(matches!(
        state.last_huff_table,
        Some(PrevEntropy::Shared(_))
    ));
    assert!(matches!(
        state.fse_tables.ll_previous,
        Some(PrevEntropy::Shared(_))
    ));
    assert!(matches!(
        state.fse_tables.ml_previous,
        Some(PrevEntropy::Shared(_))
    ));
    assert!(matches!(
        state.fse_tables.of_previous,
        Some(PrevEntropy::Shared(_))
    ));
    let restored = crate::encoding::frame_compressor::compress_with_state_dictionary(
        &mut state,
        payload,
        parsed.header_id(),
        false,
        None,
    );
    assert_eq!(restored, expected, "restored frame with shared tables");
}

/// The uncached fresh-seed reference for a (dict, level, payload): the
/// mt-fallback slice entry builds a fresh owned state per call.
#[cfg(all(test, feature = "std"))]
fn seed_cache_fresh_frame(
    dict: &crate::EncoderDictionary,
    level: crate::Level,
    payload: &[u8],
) -> alloc::vec::Vec<u8> {
    let shared = dict.shared();
    crate::encoding::compress_slice_with_dictionary(
        payload,
        level,
        false,
        crate::InputShape {
            len: Some(payload.len() as u64),
            window_log: None,
        },
        &shared,
        None,
    )
}

/// The seed-image cache's output contract: a frame seeded from a restored
/// image is byte-identical to one seeded fresh, across the level ladder,
/// both dictionary kinds, and cache misses that must not hit (level and
/// dictionary changes interleaved between hits).
#[cfg(feature = "std")]
#[test]
fn dict_seed_image_cache_byte_identity() {
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let dicts = [&f.formatted[..], &f.raw[..]];
    for level in [1i32, 3, 9, 13, 15, 19] {
        for (di, &dict) in dicts.iter().enumerate() {
            let parsed = crate::EncoderDictionary::parse(dict).unwrap();
            let level = crate::Level::from_zstd(level);
            let cached = |payload: &[u8]| -> alloc::vec::Vec<u8> {
                let options = crate::EncoderOptions::new(level)
                    .checksum(false)
                    .parsed_dictionary(&parsed);
                crate::bulk::compress_with(payload, &options).unwrap()
            };
            let other_level = crate::Level::from_zstd(if level.as_i32() == 1 {
                19
            } else {
                1
            });
            let other_options = crate::EncoderOptions::new(other_level)
                .checksum(false)
                .parsed_dictionary(&parsed);
            let other_dict_options = crate::EncoderOptions::new(level)
                .checksum(false)
                .parsed_dictionary(&crate::EncoderDictionary::parse(&f.raw).unwrap());

            for payload in &f.payloads {
                // Capture (pool cold on this thread for the key, or left
                // by an earlier iteration with another key).
                let first = cached(payload);
                assert_eq!(
                    first,
                    seed_cache_fresh_frame(&parsed, level, payload),
                    "capture frame (dict {di}, L{})",
                    level.as_i32()
                );
                // Hit: same key again, pool warm from the frame above.
                assert_eq!(
                    cached(payload),
                    seed_cache_fresh_frame(&parsed, level, payload),
                    "restore frame (dict {di}, L{})",
                    level.as_i32()
                );
                // A different payload length: its own seed key, which may
                // project onto this one (same class) or not; either way the
                // frame must equal its own fresh frame.
                let short = &payload[..payload.len() / 2];
                assert_eq!(
                    cached(short),
                    seed_cache_fresh_frame(&parsed, level, short),
                    "half-size frame (dict {di}, L{})",
                    level.as_i32()
                );
                // Interleaved misses: another level, another dictionary,
                // then the original key again (the slot was displaced, so
                // this re-seeds and re-captures).
                crate::bulk::compress_with(payload, &other_options).unwrap();
                crate::bulk::compress_with(payload, &other_dict_options).unwrap();
                assert_eq!(
                    cached(payload),
                    seed_cache_fresh_frame(&parsed, level, payload),
                    "post-miss frame (dict {di}, L{})",
                    level.as_i32()
                );
            }
        }
    }
}

/// The cache's `FrameCompressor` reuse path: multi-frame reuse through the
/// per-instance slot produces the fresh-seed bytes at every frame, with
/// key-displacing frames interleaved.
#[cfg(feature = "std")]
#[test]
fn dict_seed_image_cache_frame_compressor_reuse() {
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let sources: alloc::vec::Vec<&[u8]> =
        f.payloads.iter().map(alloc::vec::Vec::as_slice).collect();
    for level in [crate::Level::from_zstd(3), crate::Level::from_zstd(19)] {
        let parsed = crate::EncoderDictionary::parse(&f.formatted).unwrap();
        // A fresh compressor per frame is the fresh-seed reference (the
        // same frame shape the reuse path emits, checksum and all).
        let fresh_frame = |src: &[u8]| {
            let mut fresh = crate::encoding::FrameCompressor::new(level);
            fresh.set_parsed_dictionary(&parsed);
            fresh.set_source(src);
            let mut out = alloc::vec::Vec::new();
            fresh.set_drain(&mut out);
            fresh.compress();
            out
        };
        let mut enc = crate::encoding::FrameCompressor::new(level);
        enc.set_parsed_dictionary(&parsed);
        for src in &sources {
            enc.set_source(*src);
            enc.set_drain(alloc::vec::Vec::new());
            enc.compress();
            let reused = enc.set_drain(alloc::vec::Vec::new()).unwrap();
            assert_eq!(reused, fresh_frame(src), "reuse L{}", level.as_i32());
        }
        // Displace the key (a raw dictionary), then come back: the next
        // frame re-seeds and still matches.
        enc.set_dictionary(&f.raw[..1024]);
        enc.set_source(sources[0]);
        enc.set_drain(alloc::vec::Vec::new());
        enc.compress();
        let _ = enc.set_drain(alloc::vec::Vec::new()).unwrap();
        enc.set_parsed_dictionary(&parsed);
        enc.set_source(sources[0]);
        enc.set_drain(alloc::vec::Vec::new());
        enc.compress();
        let back = enc.set_drain(alloc::vec::Vec::new()).unwrap();
        assert_eq!(
            back,
            fresh_frame(sources[0]),
            "post-displacement L{}",
            level.as_i32()
        );
    }
}

/// The cache's stream-core path: encoders materializing from the pooled
/// core (dict cores pool now, see `ST_CORE_POOL`) restore the seeded
/// image and produce the fresh-core bytes.
#[cfg(feature = "std")]
#[test]
fn dict_seed_image_cache_stream_core() {
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let parsed = crate::EncoderDictionary::parse(&f.formatted).unwrap();
    let encode = |payload: &[u8], level: crate::Level| -> alloc::vec::Vec<u8> {
        let mut sink = alloc::vec::Vec::new();
        let mut enc = crate::stream::write::Encoder::with_options(
            &mut sink,
            crate::EncoderOptions::new(level)
                .checksum(false)
                .parsed_dictionary(&parsed),
        )
        .unwrap();
        crate::io::Write::write_all(&mut enc, payload).unwrap();
        enc.finish().unwrap();
        sink
    };
    for level in [
        crate::Level::from_zstd(3),
        crate::Level::from_zstd(13),
        crate::Level::from_zstd(19),
    ] {
        // First encoder on this thread: fresh core (capture). Later ones:
        // pooled cores (restores). A plain encoder and an other-level
        // dict encoder ride the same pool in between — the plain one
        // re-seeds through its own path, the other-level one displaces
        // the dict image.
        let first = encode(&f.payloads[0], level);
        let second = encode(&f.payloads[1], level);
        let third = encode(&f.payloads[0], level);
        let _plain = {
            let mut sink = alloc::vec::Vec::new();
            let mut enc = crate::stream::write::Encoder::with_options(
                &mut sink,
                crate::EncoderOptions::new(crate::Level::from_zstd(1)),
            )
            .unwrap();
            crate::io::Write::write_all(&mut enc, b"plain interlude").unwrap();
            enc.finish().unwrap();
            sink
        };
        let fourth = encode(&f.payloads[1], level);
        let _ = encode(&f.payloads[0], crate::Level::from_zstd(9));
        let fifth = encode(&f.payloads[0], level);
        assert_eq!(third, first, "restored stream core L{}", level.as_i32());
        assert_eq!(
            fifth,
            first,
            "post-displacement stream core L{}",
            level.as_i32()
        );
        assert_eq!(
            fourth,
            second,
            "second payload stream core L{}",
            level.as_i32()
        );
        // And the frames decode with the dictionary.
        let mut dec = crate::decoding::FrameDecoder::new();
        dec.add_dict(crate::decoding::Dictionary::decode_dict(&f.formatted).unwrap())
            .unwrap();
        for (frame, want) in [(&first, &f.payloads[0]), (&second, &f.payloads[1])] {
            let mut input = frame.as_slice();
            dec.reset(&mut input).unwrap();
            dec.decode_blocks(&mut input, crate::decoding::BlockDecodingStrategy::All)
                .unwrap();
            assert_eq!(dec.collect().unwrap(), *want);
        }
    }
}

/// The restore leaves the driver exactly in the freshly seeded state
/// (modulo the documented unreachable/neutralized residue) and the
/// entropy side with the dictionary tables: the construction-level twin
/// of the byte-identity gates.
#[cfg(feature = "std")]
#[test]
fn dict_seed_image_state_equality() {
    use crate::encoding::frame_compressor::{CompressState, new_owned_state};
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    for level in [1i32, 3, 9, 13, 15, 19] {
        let level = crate::Level::from_zstd(level);
        let dict = alloc::sync::Arc::new(
            crate::encoding::dictionary::EncDictionary::parse(&f.formatted).unwrap(),
        );
        let shape = crate::InputShape {
            len: Some(f.payloads[0].len() as u64 + dict.content.len() as u64),
            window_log: None,
        };
        // Fresh seeding, canonicalized like a capture would.
        let mut fresh: CompressState<crate::encoding::match_generator::MatchGeneratorDriver> =
            new_owned_state();
        crate::encoding::dictionary::reset_with_dictionary_mode(
            &mut fresh,
            &dict,
            level,
            shape,
            crate::LdmMode::Auto,
        );
        fresh.matcher.canonicalize_for_seed_capture();
        // The price seeding and eager tree fill mirror the capture
        // path's seeding order (canonicalize, seed prices, fill,
        // capture).
        if let Some((huff, ll, ml, of)) = dict.entropy_tables() {
            fresh.matcher.seed_opt_prices_from_dict(huff, ll, ml, of);
        }
        fresh.matcher.seed_fill_dictionary_tree();
        // Pooled seeding: capture, run a frame to dirty the state,
        // displace the key with another level, dirty again, then a key
        // hit restores.
        let mut pooled = new_owned_state();
        crate::encoding::dictionary::seed_with_cache(
            &mut pooled,
            &dict,
            level,
            shape,
            crate::LdmMode::Auto,
        );
        let _ = crate::encoding::frame_compressor::compress_with_state_dictionary(
            &mut pooled,
            &f.payloads[1],
            dict.header_id(),
            false,
            None,
        );
        crate::encoding::dictionary::seed_with_cache(
            &mut pooled,
            &dict,
            crate::Level::from_zstd(level.as_i32() % 19 + 1),
            shape,
            crate::LdmMode::Auto,
        );
        let _ = crate::encoding::frame_compressor::compress_with_state_dictionary(
            &mut pooled,
            &f.payloads[2],
            dict.header_id(),
            false,
            None,
        );
        crate::encoding::dictionary::seed_with_cache(
            &mut pooled,
            &dict,
            level,
            shape,
            crate::LdmMode::Auto,
        );
        assert!(
            crate::encoding::match_generator::same_seeded_state(&fresh.matcher, &pooled.matcher),
            "driver state diverges at L{}",
            level.as_i32()
        );
        assert_eq!(
            fresh.last_huff_table.is_some(),
            pooled.last_huff_table.is_some()
        );
        assert_eq!(
            fresh.fse_tables.ll_previous.is_some(),
            pooled.fse_tables.ll_previous.is_some()
        );
        assert_eq!(fresh.dict_entropy.huff, pooled.dict_entropy.huff);
        assert_eq!(fresh.dict_entropy.ll, pooled.dict_entropy.ll);
        assert_eq!(fresh.dict_entropy.cost_mode, pooled.dict_entropy.cost_mode);
    }
}

/// Deterministic non-uniform filler (LCG): uniform content would collapse
/// the gate probe and the parses to their O(1) forms and never write the
/// tree tables this gate needs dirty.
#[cfg(all(test, feature = "std"))]
fn lcg_bytes(len: usize, seed: u64) -> alloc::vec::Vec<u8> {
    let mut out = alloc::vec::Vec::with_capacity(len);
    let mut x = seed;
    while out.len() < len {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        out.extend_from_slice(&x.to_le_bytes()[..7]);
    }
    out.truncate(len);
    out
}

/// The opt-family skip shape (dictionary content past the row's stock
/// search domain; L16's 4 MiB reach under a 5 MiB dictionary): the eager
/// tree fill cannot apply, so the image carries no tree bytes and a
/// restore must retire the live tables' residue the way a re-seed's
/// reset does — the opt coordinate origin's advance past every written
/// position — instead of rewinding it to the captured value, which
/// leaves the frames that ran since the capture alive as candidates
/// (their entries resolve at shifted positions inside the new window).
#[cfg(feature = "std")]
#[test]
fn dict_seed_image_opt_skip_shape_retires_residue() {
    use crate::encoding::frame_compressor::{CompressState, new_owned_state};

    let dict = alloc::sync::Arc::new(crate::encoding::dictionary::EncDictionary::raw_content(
        &lcg_bytes(5 << 20, 0x243f_6a88),
    ));
    let payload = lcg_bytes(64 << 10, 0x1319_8a2e);
    let level = crate::Level::from_zstd(16);
    let shape = crate::InputShape {
        len: Some(payload.len() as u64 + dict.content.len() as u64),
        window_log: None,
    };
    // The fresh reference: seed, canonicalize, skip fill (the shape's
    // `dict_tree_filled` is false — the dictionary outruns the reach).
    let mut fresh: CompressState<crate::encoding::match_generator::MatchGeneratorDriver> =
        new_owned_state();
    crate::encoding::dictionary::reset_with_dictionary_mode(
        &mut fresh,
        &dict,
        level,
        shape,
        crate::LdmMode::Auto,
    );
    fresh.matcher.canonicalize_for_seed_capture();
    fresh.matcher.seed_fill_dictionary_tree();
    assert!(
        !fresh.matcher.dict_tree_filled(),
        "the fixture must engage the skip shape"
    );
    // Pooled: capture, run a frame (its parse writes the tree tables at
    // the captured origin), then the same key again — a hit.
    let mut pooled = new_owned_state();
    crate::encoding::dictionary::seed_with_cache(
        &mut pooled,
        &dict,
        level,
        shape,
        crate::LdmMode::Auto,
    );
    let _ = crate::encoding::frame_compressor::compress_with_state_dictionary(
        &mut pooled,
        &payload,
        dict.header_id(),
        false,
        None,
    );
    crate::encoding::dictionary::seed_with_cache(
        &mut pooled,
        &dict,
        level,
        shape,
        crate::LdmMode::Auto,
    );
    assert!(
        crate::encoding::match_generator::same_seeded_state(&fresh.matcher, &pooled.matcher),
        "the skip-shape restore must retire the live tree residue"
    );
    // And the restored frame parses like a fresh-seeded one.
    let restored = crate::encoding::frame_compressor::compress_with_state_dictionary(
        &mut pooled,
        &payload,
        dict.header_id(),
        false,
        None,
    );
    let mut virgin = new_owned_state();
    crate::encoding::dictionary::reset_with_dictionary_mode(
        &mut virgin,
        &dict,
        level,
        shape,
        crate::LdmMode::Auto,
    );
    let fresh_frame = crate::encoding::frame_compressor::compress_with_state_dictionary(
        &mut virgin,
        &payload,
        dict.header_id(),
        false,
        None,
    );
    assert_eq!(restored, fresh_frame, "skip-shape restored frame bytes");
}

/// `dict_seed_key`'s no-drift gate: across the threshold ladder the key
/// derived from the inputs equals what a real seeding resolved on the
/// driver plus the entropy side's literals-stream class. Any new length
/// read added to the seeding without a key slot lands here first.
#[cfg(all(test, feature = "std"))]
#[test]
fn dict_seed_key_mirror_sweep() {
    use crate::encoding::frame_compressor::{CompressState, new_owned_state};

    // The decisions under test read the content's length, not its bytes;
    // a small dictionary keeps the sweep's seedings cheap.
    let dict = alloc::sync::Arc::new(crate::encoding::dictionary::EncDictionary::raw_content(
        &lcg_bytes(4096, 0x5dee_ce6d),
    ));
    let dict_len = dict.content.len() as u64;
    // Span (payload + dict) thresholds the resolution reads: the window
    // clamp at every power of two, the literals-stream flip at 64 KiB, the
    // small-src flag at 128 KiB, the dict-row ceiling at 256 KiB, the LDM
    // full-window bar — each probed from both sides.
    let mut spans: alloc::vec::Vec<u64> = alloc::vec![0, 1, 8, 9, 100, 4096];
    for bar in [64 * 1024, 128 * 1024, 256 * 1024, 1 << 25, 1 << 26] {
        spans.extend_from_slice(&[bar - 1, bar, bar + 1]);
    }
    for k in 12..27u32 {
        let p = 1u64 << k;
        spans.extend_from_slice(&[p - 1, p, p + 1]);
    }
    spans.sort_unstable();
    spans.dedup();

    let levels = [1i32, 3, 4, 5, 8, 9, 10, 11, 12, 13, 16, 19, 22];
    let combos = [
        (None, crate::LdmMode::Auto),
        (None, crate::LdmMode::Enable),
        (None, crate::LdmMode::Disable),
        (Some(17u32), crate::LdmMode::Auto),
        (Some(27u32), crate::LdmMode::Auto),
        (Some(27u32), crate::LdmMode::Enable),
    ];
    for &raw in &levels {
        let level = crate::Level::from_zstd(raw);
        for &(window_log, ldm) in &combos {
            for &span in &spans {
                let shape = crate::InputShape {
                    len: Some(span),
                    window_log,
                };
                let key =
                    crate::encoding::match_generator::dict_seed_key(level, shape, ldm, dict_len);
                let mut state: CompressState<
                    crate::encoding::match_generator::MatchGeneratorDriver,
                > = new_owned_state();
                crate::encoding::dictionary::reset_with_dictionary_mode(
                    &mut state, &dict, level, shape, ldm,
                );
                assert!(
                    state.matcher.seed_key_mirror_ok(&key),
                    "resolutions diverged at L{raw} span {span} wl {window_log:?} {ldm:?}"
                );
                assert_eq!(
                    state.dict_entropy.lit_streams,
                    key.lit_streams(),
                    "lit_streams diverged at L{raw} span {span} wl {window_log:?}"
                );
            }
            // The unpledged arm: the dict-row ceiling keys on the
            // dictionary's own size there.
            let shape = crate::InputShape {
                len: None,
                window_log,
            };
            let key = crate::encoding::match_generator::dict_seed_key(level, shape, ldm, dict_len);
            let mut state: CompressState<crate::encoding::match_generator::MatchGeneratorDriver> =
                new_owned_state();
            crate::encoding::dictionary::reset_with_dictionary_mode(
                &mut state, &dict, level, shape, ldm,
            );
            assert!(
                state.matcher.seed_key_mirror_ok(&key),
                "unpledged resolutions diverged at L{raw} wl {window_log:?} {ldm:?}"
            );
        }
    }
}

/// The projection classes the key actually carves: lengths inside one
/// class share it, decision-flipping lengths do not.
#[cfg(all(test, feature = "std"))]
#[test]
fn dict_seed_key_len_classes() {
    use crate::encoding::match_generator::dict_seed_key;

    let dict_len = 110_240u64;
    let key = |payload: u64| {
        dict_seed_key(
            crate::Level::from_zstd(5),
            crate::InputShape {
                len: Some(dict_len + payload),
                window_log: None,
            },
            crate::LdmMode::Auto,
            dict_len,
        )
    };
    // One class: the small-record band over the same dictionary (the
    // window bucket, the small-payload swap arm and the span classes all
    // agree inside it).
    assert_eq!(key(4096), key(5000));
    assert_eq!(key(4096), key(16 * 1024));
    // The small-dict row swap's payload ceiling, the window clamp's
    // span bucket (ceil-log2 flips between 2^k and 2^k + 1), the
    // dict-row span ceiling: each flips a decision and with it the key.
    assert_ne!(key(16 * 1024), key(16 * 1024 + 1));
    let span_pow2 = (1u64 << 18) - dict_len;
    assert_ne!(key(span_pow2), key(span_pow2 + 1));
    let row_span = 256 * 1024 - dict_len;
    assert_ne!(key(row_span), key(row_span + 1));
}

/// A capture at one payload length restores for a different length in the
/// same projection class: the cache slot survives (the seeding took the
/// restore path, no re-seed), the state equals a fresh seeding at the new
/// length, and the frame parses like a fresh-seeded one.
#[cfg(feature = "std")]
#[test]
fn dict_seed_image_len_class_restore() {
    use crate::encoding::frame_compressor::{CompressState, new_owned_state};

    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let dict = alloc::sync::Arc::new(
        crate::encoding::dictionary::EncDictionary::parse(&f.formatted).unwrap(),
    );
    let dict_len = dict.content.len() as u64;
    // Two payload sizes in one class: the json payload and a 37-byte
    // shorter cut of it, both under every bar the resolution reads.
    let a = &f.payloads[0];
    let b = &a[..a.len() - 37];
    let shape_of = |p: &[u8]| crate::InputShape {
        len: Some(p.len() as u64 + dict_len),
        window_log: None,
    };
    for level in [1i32, 9, 13, 19] {
        let level = crate::Level::from_zstd(level);
        assert_eq!(
            crate::encoding::match_generator::dict_seed_key(
                level,
                shape_of(a),
                crate::LdmMode::Auto,
                dict_len
            ),
            crate::encoding::match_generator::dict_seed_key(
                level,
                shape_of(b),
                crate::LdmMode::Auto,
                dict_len
            ),
            "fixture lengths must land in one class at L{}",
            level.as_i32()
        );
        // Fresh reference at the shorter length.
        let mut fresh: CompressState<crate::encoding::match_generator::MatchGeneratorDriver> =
            new_owned_state();
        crate::encoding::dictionary::reset_with_dictionary_mode(
            &mut fresh,
            &dict,
            level,
            shape_of(b),
            crate::LdmMode::Auto,
        );
        fresh.matcher.canonicalize_for_seed_capture();
        if let Some((huff, ll, ml, of)) = dict.entropy_tables() {
            fresh.matcher.seed_opt_prices_from_dict(huff, ll, ml, of);
        }
        fresh.matcher.seed_fill_dictionary_tree();
        // Pooled: capture at the longer length, dirty the state with a
        // frame, then seed the shorter length — a same-class restore.
        let mut pooled = new_owned_state();
        crate::encoding::dictionary::seed_with_cache(
            &mut pooled,
            &dict,
            level,
            shape_of(a),
            crate::LdmMode::Auto,
        );
        let slot = pooled
            .seed_cache
            .as_ref()
            .map(|c| core::ptr::from_ref(&**c))
            .expect("capture");
        let _ = crate::encoding::frame_compressor::compress_with_state_dictionary(
            &mut pooled,
            a,
            dict.header_id(),
            false,
            None,
        );
        crate::encoding::dictionary::seed_with_cache(
            &mut pooled,
            &dict,
            level,
            shape_of(b),
            crate::LdmMode::Auto,
        );
        assert_eq!(
            pooled
                .seed_cache
                .as_ref()
                .map(|c| core::ptr::from_ref(&**c)),
            Some(slot),
            "a same-class length must take the restore path at L{}",
            level.as_i32()
        );
        assert!(
            crate::encoding::match_generator::same_seeded_state(&fresh.matcher, &pooled.matcher),
            "restored state diverges at L{}",
            level.as_i32()
        );
        let restored = crate::encoding::frame_compressor::compress_with_state_dictionary(
            &mut pooled,
            b,
            dict.header_id(),
            false,
            None,
        );
        let mut virgin = new_owned_state();
        crate::encoding::dictionary::reset_with_dictionary_mode(
            &mut virgin,
            &dict,
            level,
            shape_of(b),
            crate::LdmMode::Auto,
        );
        let fresh_frame = crate::encoding::frame_compressor::compress_with_state_dictionary(
            &mut virgin,
            b,
            dict.header_id(),
            false,
            None,
        );
        assert_eq!(
            restored,
            fresh_frame,
            "same-class frame bytes at L{}",
            level.as_i32()
        );
    }
}

/// An unpledged `FrameCompressor` dictionary frame feeds arbitrary-length
/// input through a stream-shaped reader; folding the unknown length into a
/// dict-sized span clamped the window to the dictionary and the frame
/// landed past the block-size bound (`min(window, 128 KiB)`) — rejected by
/// every decoder.
#[test]
fn unpledged_frame_compressor_dict_keeps_full_window() {
    use alloc::vec::Vec;

    let dict: Vec<u8> = (0..4 * 1024u32).map(|i| (i % 251) as u8).collect();
    let mut src = Vec::with_capacity(256 * 1024);
    while src.len() < 256 * 1024 {
        for i in 0..977u32 {
            src.push((i % 253) as u8);
        }
    }
    let mut enc = crate::encoding::FrameCompressor::new(crate::Level::Fast);
    enc.set_dictionary(&dict);
    enc.set_source(src.as_slice());
    let mut frame = Vec::new();
    enc.set_drain(&mut frame);
    enc.compress();
    let dec = crate::DecoderOptions::new().dictionary(&dict);
    let back = crate::bulk::decompress_with(&frame, 0, &dec)
        .expect("the unpledged dict frame must decode");
    assert_eq!(&back[..], &src[..]);
}

/// libzstd's `ZSTD_writeFrameHeader` has no dictionary carve-out:
/// `singleSegment = contentSizeFlag && windowSize >= pledgedSrcSize`. A
/// dictionary frame whose window covers the pledged size drops the window
/// descriptor exactly like a plain frame, and the FCS field rides the same
/// class edges plain frames use (the 2-byte class's -256 offset stretches
/// it to 65791). Pinned by byte-comparing our header prefix against the
/// reference's own dictionary frame of the same content, at sizes around
/// the FCS class boundary, plus a dictionary decode of our frame.
#[test]
fn dict_frame_single_segment_header_matches_reference() {
    extern crate std;
    use alloc::vec::Vec;

    let Some(dict) = super::fixture_bytes("./dict_tests/dictionary") else {
        return;
    };
    let dict_id = crate::EncoderDictionary::parse(&dict)
        .unwrap()
        .header_id()
        .expect("the fixture dictionary declares an id");
    let dict_id_len = match dict_id {
        1..=0xff => 1usize,
        0x100..=0xffff => 2,
        _ => 4,
    };
    let payload = |len: usize| -> Vec<u8> {
        let line = b"[Unit]\nDescription=dictionary frame header fixture\n";
        (0u16..)
            .flat_map(|i| line.iter().copied().chain([b'a' + (i % 26) as u8]))
            .take(len)
            .collect()
    };
    // Inside the 2-byte FCS class, at its top edge 65791, and one past it.
    for len in [300usize, 4096, 65791, 65792] {
        let data = payload(len);
        for level in [1, 9, 19] {
            let opts = crate::EncoderOptions::new(crate::Level::from_zstd(level))
                .checksum(false)
                .dictionary(&dict)
                .pledged_size(Some(len as u64));
            let ours = crate::bulk::compress_with(&data, &opts).unwrap();
            let mut zenc = zstd::bulk::Compressor::with_dictionary(level, &dict).unwrap();
            let theirs = zenc.compress(&data).unwrap();
            let desc = ours[4];
            // The dict-widened window covers every one of these sizes: the
            // single-segment form, no window descriptor byte.
            assert_eq!(
                desc >> 5 & 1,
                1,
                "single-segment at len {len} level {level}"
            );
            // libzstd's fcsCode edges: (v>=256) + (v>=65536+256) + (v>=0xFFFFFFFF)
            let fcs_flag = match len as u64 {
                0..=255 => 0u8,
                256..=65791 => 1,
                v if v < u32::MAX as u64 => 2,
                _ => 3,
            };
            assert_eq!(desc >> 6, fcs_flag, "fcs class at len {len}");
            let header_len = 4 + 1 + dict_id_len + [1usize, 2, 4, 8][fcs_flag as usize];
            assert_eq!(
                &ours[..header_len],
                &theirs[..header_len],
                "header prefix at len {len} level {level}"
            );
            let back = crate::bulk::decompress_with(
                &ours,
                len,
                &crate::DecoderOptions::new().dictionary(&dict),
            )
            .unwrap();
            assert_eq!(&back[..], &data[..], "decode at len {len} level {level}");
        }
    }
}

/// The opt family's dictionary-frame prices come from the dictionary's
/// own entropy tables (`ZSTD_rescaleFreqs`' dictionary branch), never
/// from a statistics parse replayed over the dictionary content: the
/// replay's own-parse prior fragmented the sequence stream on
/// foreign-content dictionaries, reading json 64 KiB over the systemd
/// fixture at level 19 at +1274 B against libzstd with 4050 sequences
/// against its 2450. The pin bounds every opt row's dictionary frame
/// against the zstd crate's own frame of the same payload over the same
/// dictionary, and round-trips our frame through the reference decoder.
#[test]
fn dict_opt_rows_stay_in_the_reference_class() {
    extern crate std;
    use alloc::vec::Vec;
    use std::format;

    let Some(dict) = super::fixture_bytes("./dict_tests/dictionary") else {
        return;
    };
    // Json-shaped records: a foreign-content payload for the systemd
    // fixture, the shape the replay prior fragmented.
    let mut payload = Vec::with_capacity(64 * 1024);
    let mut i = 0u32;
    while payload.len() < 64 * 1024 {
        let rec = format!(
            "{{\"id\":{},\"name\":\"record-{}\",\"tags\":[\"a\",\"b\"],\"ok\":{}}}\n",
            i,
            i,
            i.is_multiple_of(2) as u8
        );
        payload.extend_from_slice(rec.as_bytes());
        i += 1;
    }
    payload.truncate(64 * 1024);
    let len = payload.len();
    for level in [17, 19, 22] {
        let opts = crate::EncoderOptions::new(crate::Level::from_zstd(level))
            .checksum(false)
            .dictionary(&dict)
            .pledged_size(Some(len as u64));
        let ours = crate::bulk::compress_with(&payload, &opts).unwrap();
        let mut zenc = zstd::bulk::Compressor::with_dictionary(level, &dict).unwrap();
        let theirs = zenc.compress(&payload).unwrap();
        // The table prior reads within the reference class (measured
        // +75 B at level 19 on this cell; the bound leaves tuning room
        // without re-admitting the four-figure fragmentation class).
        assert!(
            ours.len() <= theirs.len() + 128,
            "level {level}: ours {} vs reference {}",
            ours.len(),
            theirs.len()
        );
        // Our frame round-trips through both decoders.
        let back = crate::bulk::decompress_with(
            &ours,
            len,
            &crate::DecoderOptions::new().dictionary(&dict),
        )
        .unwrap();
        assert_eq!(&back[..], &payload[..], "our decode at level {level}");
        let mut zdec = zstd::bulk::Decompressor::with_dictionary(&dict).unwrap();
        let mut zout = alloc::vec![0u8; len];
        let n = zdec.decompress_to_buffer(&ours, &mut zout).unwrap();
        assert_eq!(&zout[..n], &payload[..], "libzstd decode at level {level}");
    }
}

/// Regression: every shape fold that adds the dictionary length to a
/// caller size hint used plain `+`, so an absurd hint (u64::MAX) panicked
/// under overflow checks (debug/paranoid) and wrapped to a tiny value in
/// release (u64::MAX - 8 + dict_len), clamping the window to ~1 KiB while
/// the frame still decoded. The folds saturate now: an absurd dict hint
/// keeps the unknown/huge shape, declaring the same window a merely-large
/// hint gets on the same path.
#[cfg(feature = "std")]
#[test]
fn dictionary_absurd_hint_saturates_the_shape_fold() {
    use alloc::vec::Vec;

    let _mem = heavy_mem(HeavyMem::Mid);

    let dict: Vec<u8> = (0..4 * 1024u32).map(|i| (i % 251) as u8).collect();
    let data: Vec<u8> = (0..200_000).map(|i| (i % 251) as u8).collect();
    let dec_opts = crate::DecoderOptions::new().dictionary(&dict);
    for level in [
        crate::Level::Fastest,
        crate::Level::Balanced,
        crate::Level::Ultra,
    ] {
        // The huge-shape reference per path (bulk ST/MT jobs, stream ST/MT
        // core — every path folds the hint its own way): a hint no addition
        // can overflow (1 << 40).
        for (workers, stream) in [(0, false), (4, false), (0, true), (4, true)] {
            let mut reference = None;
            for hint in [1u64 << 40, u64::MAX - 8, u64::MAX] {
                let opts = crate::EncoderOptions::new(level)
                    .workers(workers)
                    .dictionary(&dict)
                    .with_input_shape(crate::InputShape {
                        len: Some(hint),
                        window_log: None,
                    });
                let frame = if stream {
                    let mut sink = Vec::new();
                    let mut enc =
                        crate::stream::write::Encoder::with_options(&mut sink, opts).unwrap();
                    crate::io::Write::write_all(&mut enc, &data).unwrap();
                    enc.finish().unwrap();
                    sink
                } else {
                    crate::bulk::compress_with(&data, &opts).unwrap()
                };
                let window = crate::decoding::frame::read_frame_header(&mut frame.as_slice())
                    .unwrap()
                    .0
                    .window_size()
                    .unwrap();
                match reference {
                    None => reference = Some(window),
                    Some(w) => assert_eq!(
                        window, w,
                        "{level:?} workers {workers} stream {stream} hint {hint}"
                    ),
                }
                let got = crate::bulk::decompress_with(&frame, 0, &dec_opts).unwrap();
                assert_eq!(got, data, "{level:?} hint {hint}");
            }
        }
    }
}
/// A formatted dictionary's parsed tables stay Repeat-ready across frames:
/// reference frames decoded consecutively on one decoder keep decoding (the
/// raw-content dictionary's not-ready marks must not leak here).
#[cfg(all(test, feature = "std"))]
#[test]
fn formatted_dictionary_frames_decode_in_sequence_on_one_decoder() {
    extern crate std;
    use alloc::vec;

    use crate::decoding::{FrameDecoder, dictionary::Dictionary};

    let Some(dict) = super::fixture_bytes("./dict_tests/dictionary") else {
        return;
    };
    // Corpus-like unit text: small and dict-shaped, so both encoders open
    // the frame's first block in Repeat mode over the dictionary's tables.
    let payload = b"[Unit]\nDescription=entropy table reuse service\nAfter=network.target\n\n[Service]\nType=simple\nExecStart=/usr/bin/sleep infinity\n\n[Install]\nWantedBy=multi-user.target\n";

    let mut stream = vec![];
    let mut zenc = zstd::bulk::Compressor::with_dictionary(3, &dict).unwrap();
    stream.extend(zenc.compress(payload).unwrap());
    let oenc = crate::bulk::compress_with(
        payload,
        &crate::EncoderOptions::new(crate::Level::from_zstd(3)).dictionary(&dict),
    )
    .unwrap();
    stream.extend(oenc);

    let mut dec = FrameDecoder::new();
    dec.add_dict(Dictionary::decode_dict(&dict).unwrap())
        .unwrap();

    // One decoder, the reference frame and our own back to back.
    let mut out = vec![0u8; payload.len() * 2];
    let n = dec.decode_all(&stream, &mut out).unwrap();
    assert_eq!(n, payload.len() * 2);
    let mut expected = payload.to_vec();
    expected.extend_from_slice(payload);
    assert_eq!(&out[..n], &expected[..]);
}

/// The small-src BtLazy dictionary fill cache: the seeding skips the tree
/// capture there (the tree hash width is screened over dictionary plus
/// block), so the frame fills the dictionary prefix itself and caches it.
/// Same-length payloads of the two screen classes share one seed key and
/// flip the width (narrow json keeps the row's 5, wide text drops to 4);
/// every frame must stay byte-identical to the uncached fresh seeding.
#[cfg(feature = "std")]
#[test]
fn dict_btlazy_small_src_fill_cache_matches_fresh_seeding() {
    extern crate std;
    use alloc::{string::String, vec::Vec};
    use core::fmt::Write as _;

    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    // Narrow dictionary content: a small repeated alphabet, so the combined
    // window stays under the wide screen bar for the json payload and
    // clears it for the text payload.
    let dict_content: Vec<u8> = b"abcdefghijklmnop"
        .iter()
        .copied()
        .cycle()
        .take(8 * 1024)
        .collect();
    // Narrow-alphabet json payload.
    let mut json = String::new();
    while json.len() < 8192 {
        let i = json.len();
        write!(
            json,
            "{{\"unit\":{i},\"state\":\"active\",\"path\":\"/system slice {}\",\"score\":{}}}",
            i % 7,
            i * 31
        )
        .unwrap();
    }
    let json = json.into_bytes()[..8192].to_vec();
    // Wide-alphabet dictionary-shaped payload.
    let text = f.payloads[1][..8192].to_vec();

    let parsed = crate::EncoderDictionary::raw_content(&dict_content);
    let shared = parsed.shared();
    let level = crate::Level::from_zstd(9);
    let mut state = crate::encoding::frame_compressor::new_owned_state();
    for (payload, want_mls) in [(&json, 5usize), (&text, 4), (&json, 5)] {
        let shape = crate::InputShape {
            len: Some((payload.len() + shared.content.len()) as u64),
            window_log: None,
        };
        for round in 0..2 {
            crate::encoding::dictionary::seed_with_cache(
                &mut state,
                &shared,
                level,
                shape,
                crate::LdmMode::Auto,
            );
            let frame = crate::encoding::frame_compressor::compress_with_state_dictionary(
                &mut state,
                payload,
                parsed.header_id(),
                false,
                None,
            );
            assert_eq!(
                frame,
                seed_cache_fresh_frame(&parsed, level, payload),
                "frame bytes at width {want_mls} round {round}"
            );
            assert_eq!(
                state.matcher.dict_btlazy_fill_mls(),
                Some(want_mls),
                "cached prefix fill width at round {round}"
            );
        }
    }
}

/// A pledged dictionary stream seeds with a known span, so the fast/dfast
/// attached-table representation engages on the pooled stream core too; its
/// frame must match the single-tree fresh seeding byte for byte.
#[cfg(feature = "std")]
#[test]
fn dict_attach_stream_pledged_byte_identity() {
    extern crate std;
    use alloc::vec::Vec;
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let parsed = crate::EncoderDictionary::parse(&f.formatted).unwrap();
    let shared = parsed.shared();
    for level in [crate::Level::from_zstd(1), crate::Level::from_zstd(3)] {
        for payload in &f.payloads {
            // Single-tree fresh reference with the pledged content size.
            let expected = crate::encoding::compress_slice_with_dictionary(
                payload,
                level,
                false,
                crate::InputShape {
                    len: Some(payload.len() as u64),
                    window_log: None,
                },
                &shared,
                Some(payload.len() as u64),
            );
            let mut sink = Vec::new();
            let mut enc = crate::stream::write::Encoder::with_options(
                &mut sink,
                crate::EncoderOptions::new(level)
                    .checksum(false)
                    .parsed_dictionary(&parsed)
                    .pledged_size(Some(payload.len() as u64)),
            )
            .unwrap();
            crate::io::Write::write_all(&mut enc, payload).unwrap();
            enc.finish().unwrap();
            assert_eq!(
                sink,
                expected,
                "pledged stream dict frame L{} payload {}",
                level.as_i32(),
                payload.len()
            );
        }
    }
    // Repeat one attached-band shape through the pooled stream core: the
    // second frame restores the attached image and advances its payload tag,
    // and a plain interlude materializes the attached tables before the
    // next dict frame re-attaches with a clear.
    let payload = &f.payloads[2];
    for level in [crate::Level::from_zstd(1), crate::Level::from_zstd(3)] {
        let expected = crate::encoding::compress_slice_with_dictionary(
            payload,
            level,
            false,
            crate::InputShape {
                len: Some(payload.len() as u64),
                window_log: None,
            },
            &shared,
            Some(payload.len() as u64),
        );
        let encode = || {
            let mut sink = Vec::new();
            let mut enc = crate::stream::write::Encoder::with_options(
                &mut sink,
                crate::EncoderOptions::new(level)
                    .checksum(false)
                    .parsed_dictionary(&parsed)
                    .pledged_size(Some(payload.len() as u64)),
            )
            .unwrap();
            crate::io::Write::write_all(&mut enc, payload).unwrap();
            enc.finish().unwrap();
            sink
        };
        assert_eq!(encode(), expected, "pooled restore L{}", level.as_i32());
        assert_eq!(
            encode(),
            expected,
            "repeated pooled restore L{}",
            level.as_i32()
        );
        let mut sink = Vec::new();
        let mut enc = crate::stream::write::Encoder::with_options(
            &mut sink,
            crate::EncoderOptions::new(level),
        )
        .unwrap();
        crate::io::Write::write_all(&mut enc, b"plain interlude payload").unwrap();
        enc.finish().unwrap();
        assert_eq!(
            encode(),
            expected,
            "post-plain re-attach L{}",
            level.as_i32()
        );
    }
}

/// The attached-table representation on the pooled ST stream core across a
/// mixed in-process sequence: pledged attach restores, an unpledged (open)
/// dictionary frame that must detach the attach and restore the copied
/// image, a second open frame on the detached state, re-attached pledged
/// frames, and a payload length change inside the same attach projection
/// class. Every frame must match its fresh single-tree reference byte for
/// byte and decode through the dictionary.
#[cfg(feature = "std")]
#[test]
fn dict_attach_stream_open_and_pledged_pooled_sequence() {
    extern crate std;
    use alloc::vec::Vec;
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let parsed = crate::EncoderDictionary::parse(&f.formatted).unwrap();
    let encode_stream = |level: crate::Level, payload: &[u8], pledge: bool| -> Vec<u8> {
        let mut opts = crate::EncoderOptions::new(level)
            .checksum(false)
            .parsed_dictionary(&parsed);
        if pledge {
            opts = opts.pledged_size(Some(payload.len() as u64));
        }
        let mut sink = Vec::new();
        let mut enc = crate::stream::write::Encoder::with_options(&mut sink, opts).unwrap();
        crate::io::Write::write_all(&mut enc, payload).unwrap();
        enc.finish().unwrap();
        sink
    };
    let pledged_reference = |level: crate::Level, payload: &[u8]| -> Vec<u8> {
        crate::encoding::compress_slice_with_dictionary(
            payload,
            level,
            false,
            crate::InputShape {
                len: Some(payload.len() as u64),
                window_log: None,
            },
            &parsed.shared(),
            Some(payload.len() as u64),
        )
    };
    let assert_dict_roundtrip = |frame: &[u8], payload: &[u8], what: &str| {
        let back = crate::bulk::decompress_with(
            frame,
            0,
            &crate::DecoderOptions::new().dictionary(&f.formatted),
        )
        .unwrap_or_else(|e| panic!("{what} does not decode: {e}"));
        assert_eq!(&back[..], payload, "{what} roundtrip differs");
    };

    let base_payload = &f.payloads[2];
    let alt_payload = &f.payloads[0][..f.payloads[0].len() - 37];
    for level in [crate::Level::from_zstd(1), crate::Level::from_zstd(3)] {
        let expected = pledged_reference(level, base_payload);
        // Capture + attached restore on the pooled stream core.
        assert_eq!(
            encode_stream(level, base_payload, true),
            expected,
            "capture pledged L{}",
            level.as_i32()
        );
        assert_eq!(
            encode_stream(level, base_payload, true),
            expected,
            "attached restores L{}",
            level.as_i32()
        );
        // Open stream on the attached state: the open key is unpledged, so
        // the restore detaches and restores the copied image. A cold-pool
        // thread is the fresh-state reference.
        let open_pooled = encode_stream(level, base_payload, false);
        let open_fresh = {
            let parsed = parsed.clone();
            let payload = base_payload.clone();
            std::thread::spawn(move || -> Vec<u8> {
                let opts = crate::EncoderOptions::new(level)
                    .checksum(false)
                    .parsed_dictionary(&parsed);
                let mut sink = Vec::new();
                let mut enc = crate::stream::write::Encoder::with_options(&mut sink, opts).unwrap();
                crate::io::Write::write_all(&mut enc, &payload).unwrap();
                enc.finish().unwrap();
                sink
            })
            .join()
            .unwrap()
        };
        assert_eq!(
            open_pooled,
            open_fresh,
            "open stream after attach L{}",
            level.as_i32()
        );
        assert_dict_roundtrip(&open_pooled, base_payload, "open stream");
        // Second open frame rides the detached pooled state.
        assert_eq!(
            encode_stream(level, base_payload, false),
            open_fresh,
            "repeated open stream L{}",
            level.as_i32()
        );
        // Re-attach after the open interlude and a different payload
        // length inside the same attach key.
        assert_eq!(
            encode_stream(level, alt_payload, true),
            pledged_reference(level, alt_payload),
            "alt pledged attach L{}",
            level.as_i32()
        );
        assert_eq!(
            encode_stream(level, base_payload, true),
            expected,
            "post-alt re-attach L{}",
            level.as_i32()
        );
        assert_dict_roundtrip(&expected, base_payload, "base pledged stream");
    }
}

/// The R158 dictionary small-call surfaces on the pooled slice state: the
/// attached fast H15 and dfast (17,16)/(18,18) constant-log bodies, the
/// Huffman description-floor reuse decision over a 96-weight stream, and the
/// attach-gate edges, interleaved with non-attached rows. Every frame must
/// equal its fresh single-tree reference byte for byte and decode through
/// the dictionary.
#[cfg(feature = "std")]
#[test]
fn dict_small_call_attach_and_floor_pooled_sequence() {
    extern crate std;
    use alloc::vec::Vec;
    let Some(f) = seed_cache_fixtures() else {
        return;
    };
    let parsed = crate::EncoderDictionary::parse(&f.formatted).unwrap();
    // 50 literals whose largest symbol is 96: the wire weight stream holds
    // 96 weights (inside the floor's 64..=128 band) and the literal length
    // sits in the `raw_desc_len + 12` arm that invokes the description floor.
    let mut narrow = Vec::with_capacity(50);
    for i in 0..50u32 {
        narrow.push(((i * 37) % 90) as u8);
    }
    narrow[49] = 96;
    // `payload <= 8 KiB` for fast attach, `<= 32 KiB` for dfast attach, and
    // just past 16 KiB at level 4 to keep the dfast row instead of the
    // small-dict chain swap; the 20 KiB payload keeps span at 130 KiB so the
    // dfast row resolves (18,18).
    let fast_text = f.payloads[0][..4096].to_vec();
    let dfast_text = f.payloads[1][..8192].to_vec();
    let wide_dfast = f.payloads[1][..20 * 1024].to_vec();
    let level = crate::Level::from_zstd;
    let cells: [(crate::Level, &[u8], &str); 6] = [
        (level(1), &narrow, "fast H15 narrow"),
        (level(1), &fast_text, "fast H15 text"),
        (level(3), &narrow, "dfast 17/16 narrow"),
        (level(3), &dfast_text, "dfast 17/16 text"),
        (level(4), &wide_dfast, "dfast 18/18 wide"),
        (level(1), &fast_text, "fast H15 repeat"),
    ];
    let compress = |level: crate::Level, payload: &[u8]| -> Vec<u8> {
        crate::bulk::compress_with(
            payload,
            &crate::EncoderOptions::new(level)
                .checksum(false)
                .parsed_dictionary(&parsed),
        )
        .unwrap()
    };
    for (lvl, payload, what) in cells {
        let want = seed_cache_fresh_frame(&parsed, lvl, payload);
        assert_eq!(compress(lvl, payload), want, "{what}: pooled frame");
        assert_eq!(compress(lvl, payload), want, "{what}: repeat frame");
        // Burn the shared state with non-attached rows and a raw dictionary
        // frame, then the attached frame must restore the same bytes.
        let _ = crate::bulk::compress_with(
            &f.payloads[1],
            &crate::EncoderOptions::new(level(13))
                .checksum(false)
                .parsed_dictionary(&parsed),
        )
        .unwrap();
        let _ = crate::bulk::compress(payload, level(19));
        assert_eq!(compress(lvl, payload), want, "{what}: post-burn frame");
        let back = crate::bulk::decompress_with(
            &want,
            0,
            &crate::DecoderOptions::new().dictionary(&f.formatted),
        )
        .unwrap();
        assert_eq!(&back[..], payload, "{what}: roundtrip differs");
    }
}

/// The eager dictionary seed fill (the pooled cache path through
/// `bulk::compress_with`) and the uncached lazy fill (`compress_slice_with_dictionary`)
/// produce identical frames over skip-crossing seed boundaries and short
/// dictionaries: a long dictionary match whose insert skip carries the seed
/// fill past its tail boundary must not re-insert match interiors on the
/// deferred first-block fill, and a dictionary shorter than `HASH_READ`
/// leaves the whole content to the frame.
#[cfg(feature = "std")]
#[test]
fn dict_seed_tail_skip_cursor_matches_lazy_frame_bytes() {
    use alloc::vec::Vec;
    let mut copied = lcg_bytes(9000, 0x51a2_b3c4_d5e6_f708);
    let src: Vec<u8> = copied[1000..1400].to_vec();
    copied[8600..9000].copy_from_slice(&src);
    let dicts: Vec<(&str, Vec<u8>)> = alloc::vec![
        ("all-same 9000", alloc::vec![b'A'; 9000]),
        ("short 4", alloc::vec![0x31, 0x32, 0x33, 0x34]),
        ("short 7", lcg_bytes(7, 0x1234_5678_9abc_def0)),
        ("copied tail 9000", copied),
        ("52 KiB repeat", {
            let mut d = lcg_bytes(52 * 1024, 0x2468_ace0_1357_9bdf);
            let block: Vec<u8> = d[100..3600].to_vec();
            d[48 * 1024..48 * 1024 + block.len()].copy_from_slice(&block);
            d
        },),
    ];
    let payloads: Vec<(&str, Vec<u8>)> = alloc::vec![
        ("all-A 1024", alloc::vec![b'A'; 1024]),
        ("random 1024", lcg_bytes(1024, 0x0f1e_2d3c_4b5a_6978)),
        ("random 4096", lcg_bytes(4096, 0x8899_aabb_ccdd_eeff)),
    ];
    for (dict_label, dict) in &dicts {
        let parsed = crate::EncoderDictionary::raw_content(dict);
        let shared = parsed.shared();
        for level in [
            crate::Level::from_zstd(13),
            crate::Level::from_zstd(19),
            crate::Level::from_zstd(22),
        ] {
            for (payload_label, payload) in &payloads {
                let cached = crate::bulk::compress_with(
                    payload,
                    &crate::EncoderOptions::new(level)
                        .checksum(false)
                        .parsed_dictionary(&parsed),
                )
                .unwrap();
                let lazy = crate::encoding::compress_slice_with_dictionary(
                    payload,
                    level,
                    false,
                    crate::InputShape {
                        len: Some(payload.len() as u64),
                        window_log: None,
                    },
                    &shared,
                    None,
                );
                assert_eq!(
                    cached,
                    lazy,
                    "cached vs lazy frame ({dict_label}, {payload_label}, L{})",
                    level.as_i32()
                );
            }
        }
    }
}

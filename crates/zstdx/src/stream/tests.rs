//! Tests for the streaming encoders: byte-equality with the one-shot paths,
//! option plumbing, drop behavior and interop with the reference decoder.

use alloc::{collections::VecDeque, vec, vec::Vec};

use crate::{
    EncoderOptions, Level, bulk, encoding,
    io::Write as _,
    stream::{raw, read, write},
    tests::mem_gate::{HeavyMem, heavy_mem},
};

#[cfg(test)]
fn shapes() -> Vec<Vec<u8>> {
    let mut pseudo_random = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        pseudo_random ^= pseudo_random << 13;
        pseudo_random ^= pseudo_random >> 7;
        pseudo_random ^= pseudo_random << 17;
        pseudo_random
    };
    alloc::vec![
        alloc::vec![],
        alloc::vec![1],
        alloc::vec![7u8; 5],
        alloc::vec![b'x'; 300 * 1024],
        (0..128 * 1024).map(|_| (rand() & 0xff) as u8).collect(),
        (0..900 * 1024).map(|i| (i % 61) as u8).collect(),
        // exact block multiple: the trailing empty last block case
        alloc::vec![b'y'; 128 * 1024],
    ]
}

#[cfg(test)]
fn write_in_chunks<W: crate::io::Write>(data: &[u8], chunk: usize, enc: &mut write::Encoder<W>) {
    for piece in data.chunks(chunk) {
        enc.write_all(piece).unwrap();
    }
}

#[test]
fn write_encoder_matches_oneshot_bytes() {
    for input in shapes() {
        for level in [Level::Uncompressed, Level::Fastest] {
            let reference = encoding::compress_to_vec(input.as_slice(), level);
            // one big write, byte-sized writes and block-sized writes must
            // all produce the identical frame; the byte cadence only runs
            // on the small shapes (it exercises the same sub-block
            // accumulation as the 7 KiB cadence, at per-write cost)
            let chunks: &[usize] = if input.len() <= 8 * 1024 {
                &[usize::MAX, 1, 7 * 1024, 128 * 1024]
            } else {
                &[usize::MAX, 7 * 1024, 128 * 1024]
            };
            for chunk in chunks {
                let mut sink = Vec::new();
                let mut enc = write::Encoder::new(&mut sink, level).unwrap();
                write_in_chunks(&input, *chunk, &mut enc);
                enc.finish().unwrap();
                assert_eq!(
                    sink,
                    reference,
                    "len {} level {level:?} chunk {chunk}",
                    input.len()
                );
            }
        }
    }
}

#[test]
fn read_encoder_matches_oneshot_bytes() {
    for input in shapes() {
        let reference = encoding::compress_to_vec(input.as_slice(), Level::Fastest);
        let mut enc = read::Encoder::new(input.as_slice(), Level::Fastest).unwrap();
        let mut out = Vec::new();
        crate::io::Read::read_to_end(&mut enc, &mut out).unwrap();
        assert_eq!(out, reference, "len {}", input.len());
    }
}

/// Deliver everything the raw encoder holds: partial `split`-sized
/// deliveries first, the remainder through the writer entry.
fn deliver_raw_all(enc: &mut raw::Encoder, out: &mut Vec<u8>, split: usize) {
    let mut buf = vec![0u8; split.max(1)];
    while enc.pending_output() > 0 {
        let n = enc.split_output(&mut buf);
        out.extend_from_slice(&buf[..n]);
    }
    enc.write_output_to(out).unwrap();
}

/// The write cadence — deliver everything after every write and before
/// flush and finish — must produce the `write::Encoder` bytes exactly:
/// the FFI boundary drives the raw encoder on that cadence, so a drift
/// here would move its frames.
#[test]
fn raw_encoder_matches_write_encoder_bytes() {
    #[cfg(feature = "std")]
    let workers = [1u32, 4];
    #[cfg(not(feature = "std"))]
    let workers = [1u32];
    for input in shapes() {
        for level in [Level::Uncompressed, Level::Fastest] {
            for w in workers {
                for chunk in [7 * 1024, 128 * 1024] {
                    // The one-byte split cadence only runs on the small
                    // shapes: it exercises the same partial-delivery
                    // accounting as the 977-byte one, at per-take cost.
                    let splits: &[usize] = if input.len() <= 8 * 1024 {
                        &[1, 977, 128 * 1024]
                    } else {
                        &[977, 128 * 1024]
                    };
                    for split in splits {
                        let options = EncoderOptions::new(level).workers(w);
                        let mut reference = Vec::new();
                        {
                            let mut enc =
                                write::Encoder::with_options(&mut reference, options.clone())
                                    .unwrap();
                            for (i, piece) in input.chunks(chunk).enumerate() {
                                enc.write_all(piece).unwrap();
                                if i == 1 {
                                    enc.flush().unwrap();
                                }
                            }
                            enc.do_finish().unwrap();
                        }
                        let mut got = Vec::new();
                        let mut enc = raw::Encoder::with_options(options).unwrap();
                        for (i, piece) in input.chunks(chunk).enumerate() {
                            enc.write(piece).unwrap();
                            if i == 1 {
                                enc.flush();
                            }
                            deliver_raw_all(&mut enc, &mut got, *split);
                        }
                        enc.finish().unwrap();
                        deliver_raw_all(&mut enc, &mut got, *split);
                        assert_eq!(
                            got,
                            reference,
                            "len {} level {level:?} workers {w} chunk {chunk} split {split}",
                            input.len()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn pledged_size_lands_in_header() {
    let data = vec![b'z'; 100 * 1024];
    let mut sink = Vec::new();
    let mut enc = write::Encoder::with_options(
        &mut sink,
        EncoderOptions::new(Level::Fastest).pledged_size(Some(data.len() as u64)),
    )
    .unwrap();
    enc.write_all(&data).unwrap();
    enc.finish().unwrap();
    assert_eq!(bulk::decompress(&sink, 0).unwrap(), data);
    #[cfg(feature = "std")]
    {
        let content_size = zstd::zstd_safe::get_frame_content_size(&sink).unwrap();
        assert_eq!(content_size, Some(data.len() as u64));
    }
}

/// A pledged stream below 256 bytes used to serialize a 1-byte
/// Frame_Content_Size field the windowed descriptor cannot express (flag 0
/// means the field is absent), shifting every following byte — both this
/// crate's and the reference decoder rejected the frame. The declaration is
/// dropped now and the frame must roundtrip.
#[test]
fn small_pledged_streams_roundtrip() {
    for n in [0usize, 1, 200, 255, 256, 300] {
        let data = vec![b'x'; n];
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest).pledged_size(Some(n as u64)),
        )
        .unwrap();
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
        assert_eq!(crate::stream::decode_all(&sink[..]).unwrap(), data, "n={n}");
        #[cfg(feature = "std")]
        assert_eq!(
            zstd::stream::decode_all(&sink[..]).unwrap(),
            data,
            "reference n={n}"
        );
    }
}

/// The pledged-size contract: a write pushing the fed total past the
/// pledge fails that write itself (libzstd's srcSize_wrong at the first
/// overrun — deterministic, before anything is staged), a stream ending
/// exactly on the pledge finishes cleanly, and an under-run fails at
/// finish instead of emitting a closing block over wrong content. On
/// multi-core builds the mt core keeps the same contract.
#[test]
fn pledged_size_mismatch_fails_write_and_finish() {
    let data = vec![b'q'; 20];
    #[cfg(feature = "std")]
    let workers = [1u32, 4];
    #[cfg(not(feature = "std"))]
    let workers = [1u32];
    for w in workers {
        // Over-run: the offending write errors, the stream stays open but
        // unusable (a rejected retry then finish both fail).
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest)
                .workers(w)
                .pledged_size(Some(10)),
        )
        .unwrap();
        let err = enc.write_all(&data).unwrap_err();
        let msg = alloc::format!("{err}");
        assert!(
            msg.contains("pledged content size 10 does not match the 20 bytes written"),
            "workers {w}: {err}"
        );
        match enc.finish() {
            Err(crate::Error::PledgedSizeMismatch { pledged: 10, .. }) => {},
            other => panic!("workers {w} finish after over-run: got {other:?}"),
        }
        assert!(sink.is_empty(), "no frame byte may be emitted");

        // Exactly-pledged: writes and finish all succeed and roundtrip.
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest)
                .workers(w)
                .pledged_size(Some(data.len() as u64)),
        )
        .unwrap();
        enc.write_all(&data[..10]).unwrap();
        enc.write_all(&data[10..]).unwrap();
        enc.finish().unwrap();
        assert_eq!(crate::stream::decode_all(&sink[..]).unwrap(), data);

        // Under-run (pledged 100, fed 20): only finish can see it; workers(4)
        // keeps the output empty because neither core encodes a 20-byte tail
        // ahead of finish.
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest)
                .workers(w)
                .pledged_size(Some(100)),
        )
        .unwrap();
        enc.write_all(&data).unwrap();
        match enc.finish() {
            Err(crate::Error::PledgedSizeMismatch {
                pledged: p,
                actual: a,
            }) => assert_eq!((p, a), (100, data.len() as u64)),
            other => panic!("workers {w} under-run: got {other:?}"),
        }
        assert!(sink.is_empty(), "no frame may be emitted");
    }
}

/// `input_shape(len)` is a non-binding size hint (libzstd's srcSizeHint,
/// the ST core's rule), never a hard content contract: a stream may run
/// past it at any worker count. The mt core once keyed its
/// PledgedSizeMismatch gates on the shape length, so the very options
/// that streamed cleanly at workers(1) errored at workers(4) the moment
/// the fed total crossed the hint — while a genuine pledge keeps the
/// contract above at every count.
#[test]
fn input_shape_len_is_a_hint_not_a_pledge() {
    let data = vec![b'h'; 300 * 1024];
    #[cfg(feature = "std")]
    let workers = [1u32, 4];
    #[cfg(not(feature = "std"))]
    let workers = [1u32];
    for w in workers {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest)
                .workers(w)
                .with_input_shape(crate::InputShape {
                    len: Some(64 * 1024),
                    window_log: None,
                }),
        )
        .unwrap();
        // One write straight past the hint, then finish over the actual
        // total: both must pass, and the hint never reaches the header.
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
        assert_eq!(bulk::decompress(&sink, 0).unwrap(), data, "workers {w}");
        #[cfg(feature = "std")]
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(&sink).unwrap(),
            None,
            "workers {w}: a hint never serializes an FCS field"
        );
    }
}

/// A read-side encoder surfaces the same contract: a source that ends
/// short of the pledge errors on the read hitting EOF (the core finishes
/// there), and finish() keeps reporting the failure afterwards.
#[test]
fn pledged_size_mismatch_fails_read_encoder() {
    let data = vec![b'r'; 40];
    let mut enc = read::Encoder::with_options(
        data.as_slice(),
        EncoderOptions::new(Level::Fastest).pledged_size(Some(100)),
    )
    .unwrap();
    let mut out = Vec::new();
    // The read path crosses the io::Error boundary, so the check matches the
    // Display text the umbrella error carries through both io backends.
    let err = crate::io::Read::read_to_end(&mut enc, &mut out).unwrap_err();
    let msg = alloc::format!("{err}");
    assert!(
        msg.contains("pledged content size 100 does not match the 40 bytes written"),
        "{err}"
    );
    match enc.finish() {
        Err(crate::Error::PledgedSizeMismatch {
            pledged: 100,
            actual: 40,
        }) => {},
        other => panic!("expected PledgedSizeMismatch, got {other:?}"),
    }
}

/// The read-side encoder's over-run arm: a source longer than the pledge
/// errors on the read that carried the crossing bytes (both cores), not
/// only at the EOF finish.
#[test]
fn pledged_overrun_fails_read_encoder() {
    let data = vec![b'r'; 40];
    #[cfg(feature = "std")]
    let workers = [1u32, 4];
    #[cfg(not(feature = "std"))]
    let workers = [1u32];
    for w in workers {
        let mut enc = read::Encoder::with_options(
            data.as_slice(),
            EncoderOptions::new(Level::Fastest)
                .workers(w)
                .pledged_size(Some(10)),
        )
        .unwrap();
        let mut out = Vec::new();
        let err = crate::io::Read::read_to_end(&mut enc, &mut out).unwrap_err();
        let msg = alloc::format!("{err}");
        assert!(
            msg.contains("pledged content size 10 does not match the 40 bytes written"),
            "workers {w}: {err}"
        );
    }
}

/// Finishing while encoded bytes are still pending would drop the frame's
/// closing block (the last block + checksum are the pending tail), leaving
/// every byte already read a truncated stream decoders reject. finish()
/// rejects that state instead; the escape is reading to end of stream.
#[test]
fn finish_with_unread_output_errors() {
    let data: Vec<u8> = (0..300 * 1024).map(|i| (i % 251) as u8).collect();
    let mut enc = read::Encoder::new(data.as_slice(), Level::Fastest).unwrap();
    let mut partial = [0u8; 128];
    let n = crate::io::Read::read(&mut enc, &mut partial).unwrap();
    assert!(n > 0);
    match enc.finish() {
        Err(crate::Error::UnreadOutput { bytes }) => assert!(bytes > 0, "{bytes}"),
        other => panic!("expected UnreadOutput, got {other:?}"),
    }

    // the documented contract: read to end of stream, then finish reclaims
    // the reader and the delivered frame decodes
    let mut enc = read::Encoder::new(data.as_slice(), Level::Fastest).unwrap();
    let mut comp = Vec::new();
    crate::io::Read::read_to_end(&mut enc, &mut comp).unwrap();
    enc.finish().unwrap();
    assert_eq!(bulk::decompress(&comp, 0).unwrap(), data);
}

/// try_finish is the abandon path: where finish drops the reader together
/// with the error, it hands both back, so a caller giving up on the frame
/// keeps the source.
#[test]
fn try_finish_hands_reader_back_on_error() {
    #[derive(Debug)]
    enum Stage {
        Serving,
        Blocked,
        Recovered,
    }
    #[derive(Debug)]
    struct BlockingSource {
        data: Vec<u8>,
        pos: usize,
        stage: Stage,
    }
    impl crate::io::Read for BlockingSource {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, crate::io::Error> {
            if let Stage::Blocked = self.stage {
                // a one-shot transient error; the source recovers afterwards
                self.stage = Stage::Recovered;
                return Err(crate::io::Error::from(crate::io::ErrorKind::WouldBlock));
            }
            let n = (self.data.len() - self.pos).min(buf.len());
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            if let Stage::Serving = self.stage {
                self.stage = Stage::Blocked;
            }
            Ok(n)
        }
    }

    let data: Vec<u8> = (0..64 * 1024u32).map(|i| (i % 251) as u8).collect();
    let mut enc = read::Encoder::new(
        BlockingSource {
            data: data.clone(),
            pos: 0,
            stage: Stage::Serving,
        },
        Level::Fastest,
    )
    .unwrap();
    // the source blocks on the second pull: no block completed, nothing is
    // readable yet, and the read surfaces the source error
    assert!(crate::io::Read::read(&mut enc, &mut [0u8; 16]).is_err());
    let mut reader = match enc.try_finish() {
        Err((crate::Error::UnreadOutput { bytes }, reader)) => {
            assert!(bytes > 0, "{bytes}");
            reader
        },
        other => panic!("expected (UnreadOutput, reader), got {other:?}"),
    };
    // the reclaimed reader still serves the unconsumed remainder
    let mut rest = Vec::new();
    crate::io::Read::read_to_end(&mut reader, &mut rest).unwrap();
    assert!(!rest.is_empty());
    assert_eq!(&data[data.len() - rest.len()..], &rest[..]);

    // on success it behaves like finish
    let mut enc = read::Encoder::new(data.as_slice(), Level::Fastest).unwrap();
    let mut comp = Vec::new();
    crate::io::Read::read_to_end(&mut enc, &mut comp).unwrap();
    enc.try_finish().unwrap();
    assert_eq!(bulk::decompress(&comp, 0).unwrap(), data);
}

#[test]
fn checksum_option_toggles_trailer() {
    let data = vec![b'c'; 64 * 1024];
    let with = {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest).checksum(true),
        )
        .unwrap();
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
        sink
    };
    let without = {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest).checksum(false),
        )
        .unwrap();
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
        sink
    };
    if cfg!(feature = "hash") {
        assert_eq!(with.len(), without.len() + 4);
    } else {
        assert_eq!(with.len(), without.len());
    }
    assert_eq!(bulk::decompress(&with, 0).unwrap(), data);
    assert_eq!(bulk::decompress(&without, 0).unwrap(), data);
}

#[test]
fn auto_finish_closes_frame() {
    let data = b"auto finished frame payload";
    let mut sink = Vec::new();
    {
        let mut enc = write::Encoder::new(&mut sink, Level::Fastest)
            .unwrap()
            .auto_finish();
        enc.write_all(data).unwrap();
    }
    assert_eq!(bulk::decompress(&sink, 0).unwrap(), data);
}

#[cfg(feature = "std")]
#[test]
fn on_finish_reports_result_and_writer() {
    let data = b"callback sees the finished writer";
    let mut sink = Vec::new();
    let seen = std::cell::RefCell::new(0usize);
    {
        let mut enc = write::Encoder::new(&mut sink, Level::Fastest)
            .unwrap()
            .on_finish(|res: crate::Result<&mut Vec<u8>>| {
                *seen.borrow_mut() = res.unwrap().len();
            });
        enc.write_all(data).unwrap();
    }
    // the callback received the same buffer the frame went into
    assert_eq!(*seen.borrow(), sink.len());
    assert_eq!(bulk::decompress(&sink, 0).unwrap(), data);
}

#[test]
fn flush_forces_partial_block() {
    // Incompressible payload: a flushed partial block is visible in the
    // sink as roughly its own size of bytes.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let data: Vec<u8> = (0..10 * 1024).map(|_| (rand() & 0xff) as u8).collect();
    let mut sink = Vec::new();
    let mut enc = write::Encoder::new(&mut sink, Level::Fastest).unwrap();
    enc.write_all(&data).unwrap();
    enc.flush().unwrap();
    // observe the sink through the encoder to keep the borrow valid
    let flushed_len = enc.get_ref().len();
    assert!(flushed_len > 5 * 1024);
    enc.write_all(&data).unwrap();
    enc.finish().unwrap();
    let mut expect = data.clone();
    expect.extend_from_slice(&data);
    assert_eq!(bulk::decompress(&sink, 0).unwrap(), expect);
}

/// A writer serving a scripted sequence of partial accepts (`Ok(n)`) and
/// errors, then accepting everything; `received` holds the bytes a real
/// writer would have taken.
#[cfg(test)]
struct ScriptedWriter {
    script: VecDeque<Result<usize, crate::io::Error>>,
    received: Vec<u8>,
}

#[cfg(test)]
impl crate::io::Write for ScriptedWriter {
    fn write(&mut self, buf: &[u8]) -> Result<usize, crate::io::Error> {
        match self.script.pop_front() {
            Some(Ok(n)) => {
                let n = n.min(buf.len());
                self.received.extend_from_slice(&buf[..n]);
                Ok(n)
            },
            Some(Err(e)) => Err(e),
            None => {
                self.received.extend_from_slice(buf);
                Ok(buf.len())
            },
        }
    }

    fn flush(&mut self) -> Result<(), crate::io::Error> {
        Ok(())
    }
}

fn would_block() -> crate::io::Error {
    crate::io::Error::from(crate::io::ErrorKind::WouldBlock)
}

/// Regression: a drain failure after a partial underlying write must keep
/// the undelivered encoded bytes addressable — clearing the pending output
/// on error dropped a frame stretch the writer never received, and the
/// retried stream shipped corrupt (both decoder-refused and silent).
#[test]
fn partial_write_then_error_keeps_pending_output() {
    // Two-plus full blocks past the fast rows' screen-staging gate (4 MiB:
    // below it a single write defers every emission to finish, so no drain
    // could fail): the first drain carries bytes the writer half-accepts
    // before failing.
    let data: Vec<u8> = (0..5 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let mut writer = ScriptedWriter {
        script: [Ok(1), Err(would_block())].into(),
        received: Vec::new(),
    };
    let mut enc = write::Encoder::new(&mut writer, Level::Fastest).unwrap();
    assert!(crate::io::Write::write(&mut enc, &data).is_err());
    // observe the sink through the encoder to keep the borrow valid
    assert_eq!(enc.get_ref().received.len(), 1);
    // The retry (here the flush of the staged tail) resumes the same bytes;
    // the finished frame must decode to exactly the input.
    enc.flush().unwrap();
    let writer = enc.finish().unwrap();
    assert_eq!(bulk::decompress(&writer.received, 0).unwrap(), data);
    #[cfg(feature = "std")]
    {
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(writer.received.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data);
    }
}

/// Regression: the multithreaded core's `write_output_to` deducted
/// `out_bytes` only after a fully drained queue segment, so a write that
/// failed mid-drain (the writer accepted a prefix, then WouldBlock) left
/// `pending_output` over-reporting by the delivered prefix — the undelivered
/// count the retry contract is stated over. The deduction must follow the
/// `queue_read` cursor on the failure path too, exactly like
/// `split_output`'s per-take accounting.
#[cfg(feature = "std")]
#[test]
fn mt_pending_output_survives_a_failed_drain() {
    let data: Vec<u8> = (0..6 * 1024 * 1024 + 7).map(|i| (i % 251) as u8).collect();
    let opts = EncoderOptions::new(Level::Balanced)
        .workers(4)
        .checksum(false)
        .pledged_size(Some(data.len() as u64));
    // The same options through the write encoder: the total frame bytes
    // the raw encoder must deliver (the mt core's bytes never depend on
    // the delivery cadence).
    let reference = {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(&mut sink, opts.clone()).unwrap();
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
        sink
    };
    let mut enc = raw::Encoder::with_options(opts).unwrap();
    enc.write(&data).unwrap();
    enc.finish().unwrap();
    // The sink accepts 5 bytes, fails once, then accepts everything.
    let mut writer = ScriptedWriter {
        script: [Ok(5), Err(would_block())].into(),
        received: Vec::new(),
    };
    assert!(enc.write_output_to(&mut writer).is_err());
    assert_eq!(
        writer.received.len() + enc.pending_output(),
        reference.len(),
        "pending_output must count exactly the undelivered bytes"
    );
    // The retry completes the delivery and the assembled frame decodes.
    enc.write_output_to(&mut writer).unwrap();
    assert_eq!(enc.pending_output(), 0);
    assert_eq!(writer.received, reference);
    assert_eq!(bulk::decompress(&writer.received, 0).unwrap(), data);
}

/// Regression: `finish` after a partially drained output must not patch the
/// last-block flag into bytes the writer already received. A failed drain
/// leaves `out_read` inside the buffer with the block header delivered, and
/// the in-place patch arm only checked `off < output.len()`: it patched the
/// delivered byte, emitted no closing block, appended the checksum and
/// returned Ok — an unclosed frame on the wire. The arm must also require
/// `off >= out_read`, so this stream closes with an empty last block like
/// any eagerly drained consumer's.
#[test]
fn finish_after_partial_drain_closes_the_frame() {
    #[derive(Debug)]
    enum Stage {
        First,
        Stall,
        Drain,
    }
    /// Accepts all but the final byte of the first write, fails once, then
    /// accepts everything: the drain stalls with the whole block history
    /// delivered and one byte pending.
    struct StallOnceWriter {
        stage: Stage,
        received: Vec<u8>,
    }
    impl crate::io::Write for StallOnceWriter {
        fn write(&mut self, buf: &[u8]) -> Result<usize, crate::io::Error> {
            match self.stage {
                Stage::First => {
                    self.stage = Stage::Stall;
                    let n = buf.len() - 1;
                    self.received.extend_from_slice(&buf[..n]);
                    Ok(n)
                },
                Stage::Stall => {
                    self.stage = Stage::Drain;
                    Err(would_block())
                },
                Stage::Drain => {
                    self.received.extend_from_slice(buf);
                    Ok(buf.len())
                },
            }
        }

        fn flush(&mut self) -> Result<(), crate::io::Error> {
            Ok(())
        }
    }
    // Two-plus full blocks past the fast rows' screen-staging gate (4 MiB:
    // below it a single write defers every emission to finish) on the
    // fixed 128 KiB grid (Fastest never pre-splits), so the drain carries
    // whole blocks and finish runs with an empty staging.
    let data: Vec<u8> = (0..5 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let mut writer = StallOnceWriter {
        stage: Stage::First,
        received: Vec::new(),
    };
    let mut enc = write::Encoder::new(&mut writer, Level::Fastest).unwrap();
    // the io backends map the inner error's kind differently, so only the
    // failure itself is part of the contract here
    assert!(crate::io::Write::write(&mut enc, &data).is_err());
    // The documented retry contract: finish delivers the pending tail and
    // the assembled stream must decode back to the input.
    let writer = enc.finish().unwrap();
    assert_eq!(bulk::decompress(&writer.received, 0).unwrap(), data);
    #[cfg(feature = "std")]
    {
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(writer.received.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data);
    }
}

/// One 128 KiB block: 64 KiB of wide random bytes then 64 KiB of word text,
/// so the opt rows' post-parse splitter cuts the block at the entropy shift
/// into several wire blocks (only the last of which may carry the frame's
/// last-block flag).
#[cfg(test)]
fn entropy_shift_block(seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut out = Vec::with_capacity(128 * 1024);
    while out.len() < 64 * 1024 {
        out.push((rand() >> 33) as u8);
    }
    let words: [&[u8]; 6] = [b"alpha ", b"beta ", b"gamma ", b"delta ", b"eps ", b"zeta "];
    while out.len() < 128 * 1024 {
        let w = words[(rand() >> 40) as usize % words.len()];
        out.extend_from_slice(w);
    }
    out.truncate(128 * 1024);
    out
}

/// Walk a checksummed frame's wire blocks (3-byte headers, RLE bodies are
/// one byte) and return their count, stopping at the first last-flagged
/// header.
#[cfg(test)]
fn wire_blocks(frame: &[u8]) -> usize {
    let desc = frame[4];
    let single = (desc >> 5) & 1 == 1;
    let mut pos = 5
        + usize::from(!single)
        + match desc & 3 {
            1 => 1,
            2 => 2,
            3 => 4,
            _ => 0,
        }
        + if desc >> 6 == 0 {
            usize::from(single)
        } else {
            1usize << (desc >> 6)
        };
    let mut n = 0;
    while pos + 3 <= frame.len() {
        let b0 = frame[pos];
        let size = ((b0 >> 3) as usize)
            | ((frame[pos + 1] as usize) << 5)
            | ((frame[pos + 2] as usize) << 13);
        let body = if (b0 >> 1) & 3 == 1 {
            1
        } else {
            size
        };
        pos += 3 + body;
        n += 1;
        if b0 & 1 == 1 {
            break;
        }
    }
    n
}

/// Regression: `finish` with the output still undelivered must patch the
/// last-block flag into the LAST wire fragment of a split final block. The
/// tail recorded the block's first header offset, so the patch flagged the
/// first fragment and every byte after it (the remaining fragments plus the
/// checksum) became out-of-frame garbage: the raw encoder's documented
/// cadence — write, finish, then deliver — shipped a frame both decoders
/// rejected while the eagerly delivered cadence of the same input decoded.
#[test]
fn finish_with_undelivered_output_flags_split_last_fragment() {
    let data = entropy_shift_block(0x1717);
    let level = Level::Ultra;

    // Eager cadence: deliver everything before finish. The closing header
    // already left, so the frame ends with an empty last block.
    let mut eager = raw::Encoder::new(level).unwrap();
    eager.write(&data).unwrap();
    let mut eager_out = Vec::new();
    deliver_raw_all(&mut eager, &mut eager_out, 977);
    eager.finish().unwrap();
    deliver_raw_all(&mut eager, &mut eager_out, 977);
    assert_eq!(bulk::decompress(&eager_out, 0).unwrap(), data);

    // The documented lagging cadence: nothing delivered until after finish.
    let mut lag = raw::Encoder::new(level).unwrap();
    lag.write(&data).unwrap();
    lag.finish().unwrap();
    let mut lag_out = Vec::new();
    deliver_raw_all(&mut lag, &mut lag_out, 977);

    // The splitter really cut the block, and the lagging frame is the eager
    // one with the last fragment flagged in place instead of an appended
    // empty last block: one wire block fewer, 3 bytes shorter.
    let (eager_blocks, lag_blocks) = (wire_blocks(&eager_out), wire_blocks(&lag_out));
    assert!(lag_blocks >= 2, "the final block did not split");
    assert_eq!(eager_blocks, lag_blocks + 1);
    assert_eq!(lag_out.len() + 3, eager_out.len());
    assert_eq!(bulk::decompress(&lag_out, 0).unwrap(), data);
    #[cfg(feature = "std")]
    {
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(lag_out.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data);
    }

    // Pledged control: the final block closes at write time with the flag
    // already on the wire, so the cadence cannot move the frame bytes.
    let opts = EncoderOptions::new(level).pledged_size(Some(data.len() as u64));
    let mut lag = raw::Encoder::with_options(opts.clone()).unwrap();
    lag.write(&data).unwrap();
    lag.finish().unwrap();
    let mut lag_out = Vec::new();
    deliver_raw_all(&mut lag, &mut lag_out, 977);
    let mut eager = raw::Encoder::with_options(opts).unwrap();
    eager.write(&data).unwrap();
    let mut eager_out = Vec::new();
    deliver_raw_all(&mut eager, &mut eager_out, 977);
    eager.finish().unwrap();
    deliver_raw_all(&mut eager, &mut eager_out, 977);
    assert_eq!(lag_out, eager_out);
    assert_eq!(bulk::decompress(&lag_out, 0).unwrap(), data);
}

/// Regression: a `write::Encoder` drain that fails mid-stream keeps the
/// undelivered tail, so `finish` runs with output pending and must still
/// close a split final block on its last fragment (same patch arm as the
/// raw encoder's lagging cadence above). The frame used to close on the
/// first fragment and finish reported Ok over a broken stream.
#[test]
fn stalled_drain_finish_flags_split_last_fragment() {
    let data = entropy_shift_block(0x1717);
    let level = Level::Ultra;

    let mut good = Vec::new();
    {
        let mut enc = write::Encoder::new(&mut good, level).unwrap();
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
    }
    assert_eq!(bulk::decompress(&good, 0).unwrap(), data);

    // The sink accepts 3 bytes, fails once, then accepts everything: the
    // drain stalls with the frame header still undelivered.
    let mut writer = ScriptedWriter {
        script: [Ok(3), Err(would_block())].into(),
        received: Vec::new(),
    };
    let mut enc = write::Encoder::new(&mut writer, level).unwrap();
    assert!(crate::io::Write::write(&mut enc, &data).is_err());
    let writer = enc.finish().unwrap();
    assert_eq!(writer.received.len() + 3, good.len());
    assert_eq!(bulk::decompress(&writer.received, 0).unwrap(), data);
    #[cfg(feature = "std")]
    {
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(writer.received.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data);
    }
}

/// A mid-stream `flush` closes the staged block (and its split fragments)
/// without the last flag, so the frame still needs finish's closing block.
/// The two delivery cadences around that interleaving must produce the same
/// bytes: flush hands the output over eagerly, but a consumer that keeps
/// everything undelivered until after finish must land on the identical
/// frame — the same cadence-independence the unflushed stream keeps, with
/// the last-block patch running while a flushed block's fragments sit in
/// the pending tail.
#[test]
fn flush_then_finish_keeps_cadence_independent_bytes() {
    let data = entropy_shift_block(0x1717);
    let level = Level::Ultra;
    let (head, tail) = data.split_at(96 * 1024);

    // Eager: deliver after every step. The flush closes the head's block.
    let mut eager = raw::Encoder::new(level).unwrap();
    eager.write(head).unwrap();
    eager.flush();
    let mut eager_out = Vec::new();
    deliver_raw_all(&mut eager, &mut eager_out, 977);
    eager.write(tail).unwrap();
    eager.finish().unwrap();
    deliver_raw_all(&mut eager, &mut eager_out, 977);

    // Lagging: same write/flush schedule, nothing delivered until after
    // finish.
    let mut lag = raw::Encoder::new(level).unwrap();
    lag.write(head).unwrap();
    lag.flush();
    lag.write(tail).unwrap();
    lag.finish().unwrap();
    let mut lag_out = Vec::new();
    deliver_raw_all(&mut lag, &mut lag_out, 977);

    assert_eq!(lag_out, eager_out);
    assert_eq!(bulk::decompress(&lag_out, 0).unwrap(), data);
    #[cfg(feature = "std")]
    {
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(lag_out.as_slice(), &mut decoded).unwrap();
        assert_eq!(decoded, data);
    }
}

#[test]
fn workers_option_routes() {
    // std builds accept workers > 1 (multithreaded core, or the
    // single-threaded fallback for raw levels and single-core processes);
    // no_std builds keep rejecting it.
    #[cfg(feature = "std")]
    {
        let data = b"stream mt smoke payload";
        let mut sink = Vec::new();
        let mut enc =
            write::Encoder::with_options(&mut sink, EncoderOptions::new(Level::Fastest).workers(2))
                .unwrap();
        enc.write_all(data).unwrap();
        enc.finish().unwrap();
        assert_eq!(bulk::decompress(&sink, 0).unwrap(), data);
    }
    #[cfg(not(feature = "std"))]
    assert!(matches!(
        write::Encoder::with_options(Vec::new(), EncoderOptions::new(Level::Fastest).workers(2)),
        Err(crate::Error::Unsupported {
            feature: crate::Feature::Multithread
        })
    ));
}

#[cfg(feature = "std")]
#[test]
fn interop_with_zstd_crate() {
    let data: Vec<u8> = (0..300 * 1024).map(|i| (i % 199) as u8).collect();
    let mut sink = Vec::new();
    let mut enc = write::Encoder::new(&mut sink, Level::Fastest).unwrap();
    enc.write_all(&data).unwrap();
    enc.finish().unwrap();
    let mut decoded = Vec::new();
    zstd::stream::copy_decode(sink.as_slice(), &mut decoded).unwrap();
    assert_eq!(decoded, data);

    // read-side encoder output decodes with libzstd too
    let mut enc = read::Encoder::new(data.as_slice(), Level::Fastest).unwrap();
    let mut compressed = Vec::new();
    crate::io::Read::read_to_end(&mut enc, &mut compressed).unwrap();
    let mut decoded = Vec::new();
    zstd::stream::copy_decode(compressed.as_slice(), &mut decoded).unwrap();
    assert_eq!(decoded, data);
}

/// A concatenated stream: three frames of different shapes with skippable
/// frames wedged between them.
#[cfg(test)]
fn multi_frame_stream() -> (Vec<u8>, Vec<u8>) {
    let a = bulk::compress(b"first frame", Level::Fastest);
    let b = bulk::compress(vec![7u8; 200 * 1024].as_slice(), Level::Uncompressed);
    let c = bulk::compress(&[], Level::Fastest);
    let mut stream = Vec::new();
    stream.extend_from_slice(&a);
    stream.extend_from_slice(&0x184d2a50u32.to_le_bytes());
    stream.extend_from_slice(&300u32.to_le_bytes());
    stream.extend(core::iter::repeat_n(0xab, 300));
    stream.extend_from_slice(&b);
    stream.extend_from_slice(&0x184d2a5fu32.to_le_bytes());
    stream.extend_from_slice(&0u32.to_le_bytes());
    stream.extend_from_slice(&c);
    let mut plain = Vec::new();
    plain.extend_from_slice(b"first frame");
    plain.extend(core::iter::repeat_n(7u8, 200 * 1024));
    (stream, plain)
}

#[test]
fn read_decoder_is_transparent_over_frames() {
    let (stream, plain) = multi_frame_stream();
    let mut dec = read::Decoder::new(stream.as_slice()).unwrap();
    let mut out = Vec::new();
    crate::io::Read::read_to_end(&mut dec, &mut out).unwrap();
    assert_eq!(out, plain);

    // single_frame stops after the first frame
    let mut dec = read::Decoder::new(stream.as_slice())
        .unwrap()
        .single_frame();
    let mut out = Vec::new();
    crate::io::Read::read_to_end(&mut dec, &mut out).unwrap();
    assert_eq!(out, b"first frame");
}

/// single_frame leaves the source at the next frame's first byte: it must
/// not consume the following frame's header while deciding to stop (the
/// pass-through decode loops chain a fresh decoder per frame).
#[test]
fn read_decoder_single_frame_stops_at_the_boundary() {
    let first = bulk::compress(b"first frame", Level::Fastest);
    let second = bulk::compress(vec![7u8; 200 * 1024].as_slice(), Level::Uncompressed);
    let stream = [first.clone(), second.clone()].concat();
    let mut source = stream.as_slice();
    {
        let mut dec = read::Decoder::new(&mut source).unwrap().single_frame();
        let mut out = Vec::new();
        crate::io::Read::read_to_end(&mut dec, &mut out).unwrap();
        assert_eq!(out, b"first frame");
    }
    let mut remaining = Vec::new();
    crate::io::Read::read_to_end(&mut source, &mut remaining).unwrap();
    assert_eq!(remaining, second);
}

#[test]
fn write_decoder_is_transparent_over_frames() {
    let (stream, plain) = multi_frame_stream();
    let mut sink = Vec::new();
    {
        let mut dec = write::Decoder::new(&mut sink).unwrap();
        for chunk in stream.chunks(9 * 1024) {
            dec.write_all(chunk).unwrap();
        }
        dec.flush().unwrap();
    }
    assert_eq!(sink, plain);
}

/// A block header claiming more than the format's 128 KiB maximum must
/// error the write-shaped decoder at the header, not stage megabytes of
/// body bytes that never arrive — the same input errors `BlockSizeTooLarge`
/// on every read path.
#[test]
fn oversized_block_claim_errors_write_decoder() {
    let compressed = bulk::compress(b"payload", Level::Fastest);
    let mut corrupt = compressed.clone();
    // Locate the first block header behind the frame header, then rewrite
    // its 21-bit size field to 128 KiB + 1, keeping type and last-block
    // bits.
    let mut probe = compressed.as_slice();
    crate::decoding::frame::read_frame_header(&mut probe).unwrap();
    let header_len = compressed.len() - probe.len();
    corrupt[header_len] = (corrupt[header_len] & 0x07) | (1 << 3);
    corrupt[header_len + 1] = 0;
    corrupt[header_len + 2] = 16;
    let mut sink = Vec::new();
    let mut dec = write::Decoder::new(&mut sink).unwrap();
    let err = dec.write_all(&corrupt).unwrap_err();
    let text = alloc::format!("{err}");
    assert!(
        text.contains("Blocksize was bigger"),
        "unexpected error: {text}"
    );
    assert!(bulk::decompress(&corrupt, b"payload".len()).is_err());
    assert!(crate::stream::decode_all(corrupt.as_slice()).is_err());
}

#[test]
fn one_liner_functions_roundtrip() {
    let data: Vec<u8> = (0..150 * 1024).map(|i| (i * 31 % 251) as u8).collect();
    let compressed = crate::stream::encode_all(data.as_slice(), Level::Fastest).unwrap();
    assert_eq!(
        crate::stream::decode_all(compressed.as_slice()).unwrap(),
        data
    );
    let mut sink = Vec::new();
    crate::stream::copy_decode(compressed.as_slice(), &mut sink).unwrap();
    assert_eq!(sink, data);
    let mut re_encoded = Vec::new();
    crate::stream::copy_encode(data.as_slice(), &mut re_encoded, Level::Fastest).unwrap();
    assert_eq!(
        crate::stream::decode_all(re_encoded.as_slice()).unwrap(),
        data
    );
}

#[test]
fn truncated_stream_is_an_error() {
    let data: Vec<u8> = (0..100 * 1024).map(|i| (i % 97) as u8).collect();
    let compressed = bulk::compress(&data, Level::Fastest);
    let truncated = &compressed[..compressed.len() - 5];
    assert!(
        read::Decoder::new(truncated).is_err() || {
            let Ok(mut dec) = read::Decoder::new(truncated) else {
                return;
            };
            let mut out = Vec::new();
            crate::io::Read::read_to_end(&mut dec, &mut out).is_err()
        }
    );
    // garbage magic
    let bad = [0u8, 1, 2, 3, 4, 5, 6, 7];
    assert!(read::Decoder::new(bad.as_slice()).is_err());
    // clean empty stream is an error at construction (libzstd parity)
    assert!(read::Decoder::new(b"".as_slice()).is_err());
}

// Multithreaded streaming encoders: roundtrips through both decoders,
// output independent of the write pattern, byte-identity with the bulk mt
// path under an exact pledge, flush and read-side (pump_from) coverage.
#[cfg(feature = "std")]
mod mt {
    use alloc::format;

    use super::*;
    use crate::{
        io::Read as _,
        tests::mem_gate::{HeavyMem, heavy_mem},
    };

    fn lcg(len: usize) -> Vec<u8> {
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        (0..len).map(|_| (rand() & 0xff) as u8).collect()
    }

    /// Text-like data: repeating vocabulary with variation, so matches,
    /// repcodes and entropy coding all engage across job boundaries.
    pub(super) fn textish(len: usize) -> Vec<u8> {
        let words: [&[u8]; 13] = [
            b"the ", b"quick ", b"brown ", b"fox ", b"jumps ", b"over ", b"lazy ", b"dog ",
            b"lorem ", b"ipsum ", b"dolor ", b"sit ", b"amet ",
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

    fn shapes() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("text", textish(5 * 1024 * 1024 + 123)),
            ("zeros", vec![0u8; 4 * 1024 * 1024]),
            ("random", lcg(2 * 1024 * 1024 + 7)),
            // exact job-size multiple: the trailing empty last block case
            ("exact-jobs", textish(4 * 1024 * 1024)),
            ("small", textish(100 * 1024)),
            ("empty", Vec::new()),
        ]
    }

    fn encode_write(
        data: &[u8],
        chunk: usize,
        level: Level,
        workers: u32,
        checksum: bool,
        pledged: Option<u64>,
    ) -> Vec<u8> {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(level)
                .workers(workers)
                .checksum(checksum)
                .pledged_size(pledged),
        )
        .unwrap();
        for piece in data.chunks(chunk) {
            enc.write_all(piece).unwrap();
        }
        enc.finish().unwrap();
        sink
    }

    fn assert_both_decoders(comp: &[u8], data: &[u8], label: &str) {
        assert_eq!(bulk::decompress(comp, 0).unwrap(), data, "{label}");
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(comp, &mut decoded).unwrap();
        assert_eq!(decoded, data, "{label}");
    }

    /// The mid-band far-class fixture (this module's capture subject: a
    /// 4 KiB pair in the head keeps the screen's cheap-reject bar open,
    /// the 3 MiB unit copies carry the paying far class past the screen's
    /// near span) plus a same-size random twin (the screen-rejecting
    /// never-arms control).
    fn midband_fixture_with_random_twin() -> (Vec<u8>, Vec<u8>) {
        let mib = 1024 * 1024;
        let head = lcg(4 * 256 * 1024);
        let unit = lcg(3 * mib);
        let mut data = Vec::with_capacity(head.len() + 11 * unit.len());
        data.extend_from_slice(&head);
        for copy in 0..11u32 {
            for (i, &b) in unit.iter().enumerate() {
                data.push(if i % 4096 == (copy as usize * 1024) % 4096 {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        data.copy_within(..4096, 128 << 10);
        let random = lcg(data.len());
        (data, random)
    }

    /// A write-side stream frame under an explicit LDM mode: pledged or
    /// open (`pledged = false`), with an optional input shape.
    fn stream_frame(
        data: &[u8],
        level: Level,
        mode: crate::LdmMode,
        workers: u32,
        pledged: bool,
        shape: Option<crate::InputShape>,
    ) -> Vec<u8> {
        let mut opts = EncoderOptions::new(level)
            .long_distance_matching(mode)
            .workers(workers)
            .pledged_size(pledged.then_some(data.len() as u64));
        if let Some(shape) = shape {
            opts = opts.with_input_shape(shape);
        }
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(&mut sink, opts).unwrap();
        enc.write_all(data).unwrap();
        enc.finish().unwrap();
        sink
    }

    fn frame_header_window(frame: &[u8]) -> u64 {
        crate::decoding::frame::read_frame_header(frame)
            .unwrap()
            .0
            .window_size()
            .unwrap()
    }

    #[test]
    fn roundtrip_both_decoders() {
        for (name, data) in shapes() {
            for workers in [2u32, 4, 8] {
                for checksum in [true, false] {
                    let label = format!("{name}/mt{workers}/ck{checksum}");
                    let comp =
                        encode_write(&data, 64 * 1024, Level::Fastest, workers, checksum, None);
                    assert_both_decoders(&comp, &data, &label);
                }
            }
        }
    }

    /// Deeper levels must ride the job path too: the repcode gate and the
    /// fresh-table job start interact with the deeper search.
    #[test]
    fn chain_levels_roundtrip() {
        let data = textish(4 * 1024 * 1024);
        for level in [Level::Fast, Level::Balanced] {
            let comp = encode_write(&data, 128 * 1024, level, 4, true, None);
            assert_both_decoders(&comp, &data, &format!("{level:?}"));
        }
    }

    /// A job whose strip tail sits in a period-1 run acquires the seed
    /// offset 1; once the job-start repcode gate opens, the rep probe's
    /// one-byte pos-advance makes the seed probe's candidate land on the
    /// iteration's own index — a zero-offset self-compare the store gate
    /// priced with ilog2(0). The panicked worker's jobs assembled empty,
    /// shipping frames missing whole jobs (the 2026-09-17 P0: unpledged
    /// row-9 stream-mt frames corrupt past 32 MiB). The second text head
    /// supplies the far-match anchors the failing alignment needs; the
    /// word generator is fixed so the alignment is reproduced exactly.
    #[test]
    fn strip_tail_period_run_roundtrips() {
        let mut rand = {
            let mut state = 0x9e37_79b9_7f4a_7c15u64;
            move || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            }
        };
        let words: Vec<Vec<u8>> = (0..64)
            .map(|_| {
                let len = 3 + (rand() % 7) as usize;
                (0..len).map(|_| 97 + (rand() % 26) as u8).collect()
            })
            .collect();
        let textish_words = |len: usize| {
            let mut state = 7u64;
            let mut out = Vec::with_capacity(len);
            while out.len() < len {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let w = &words[((state >> 33) as usize) % words.len()];
                let take = w.len().min(len - out.len());
                out.extend_from_slice(&w[..take]);
            }
            out
        };
        let head = textish_words(384 * 1024);
        let mut data = Vec::with_capacity(head.len() * 2 + 384 * 1024);
        data.extend_from_slice(&head);
        data.resize(head.len() + 384 * 1024, 0);
        data.extend_from_slice(&head);
        for workers in [2u32, 8] {
            let comp = encode_write(&data, usize::MAX, Level::Balanced, workers, true, None);
            assert_both_decoders(&comp, &data, &format!("seed1/mt{workers}"));
        }
    }

    /// Without flushes the job grid is absolute, so the frame bytes must not
    /// depend on how the input was written — regardless of where the bursts
    /// land (whole-input writes burst once at the end, small writes several
    /// times on the way).
    #[test]
    fn output_independent_of_write_pattern() {
        let data = textish(5 * 1024 * 1024 + 77);
        for workers in [2u32, 4] {
            let reference = encode_write(&data, usize::MAX, Level::Fastest, workers, true, None);
            for chunk in [64 * 1024, 128 * 1024, 333 * 1024, 1024 * 1024] {
                assert_eq!(
                    encode_write(&data, chunk, Level::Fastest, workers, true, None),
                    reference,
                    "workers {workers} chunk {chunk}"
                );
            }
        }
    }

    /// One write_all carrying the whole 32 MiB stream: far above the epoch
    /// scale, so the write loop refills through many bounded recycling
    /// steps; it must neither stall nor corrupt the frame.
    #[test]
    fn single_write_all_roundtrip() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let data = textish(32 * 1024 * 1024);
        let comp = encode_write(&data, usize::MAX, Level::Fastest, 4, true, None);
        assert_both_decoders(&comp, &data, "32MiB single write");
    }

    /// The reach probe on the multithreaded stream core (see
    /// `encoding::reach_probe`): an open-ended Balanced stream crossing the
    /// probe's staging gate runs the deferred decision, and the frame bytes
    /// must stay a pure function of the input — whichever way the decision
    /// lands and however the writes are chunked.
    #[test]
    fn reach_probe_unpledged_mt_write_independent() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let gate = encoding::reach_probe::PROBE_MIN_FRAME as usize;
        for (name, data) in [
            ("jsonish", jsonish(gate + 1024 * 1024)),
            ("near_local", near_local(gate + 1024 * 1024)),
        ] {
            let reference = encode_write(&data, usize::MAX, Level::Balanced, 4, false, None);
            for chunk in [64 * 1024, 333 * 1024, 3 * 1024 * 1024] {
                assert_eq!(
                    encode_write(&data, chunk, Level::Balanced, 4, false, None),
                    reference,
                    "{name}: chunk {chunk}"
                );
            }
            assert_eq!(
                bulk::decompress(&reference, data.len()).unwrap(),
                data,
                "{name}"
            );
        }
        // A flush ahead of the gate decides the stock reach; the stream
        // still must roundtrip.
        let data = jsonish(gate + 512 * 1024);
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Balanced).workers(4),
        )
        .unwrap();
        write_in_chunks(&data[..1024 * 1024], 128 * 1024, &mut enc);
        enc.flush().unwrap();
        write_in_chunks(&data[1024 * 1024..], 128 * 1024, &mut enc);
        enc.finish().unwrap();
        assert_eq!(bulk::decompress(&sink, data.len()).unwrap(), data);
    }

    /// A stream written exactly to its pledge shares the bulk job grid (and
    /// job flags), so the outputs must be byte-identical.
    #[test]
    fn pledged_stream_matches_bulk_mt() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let data = textish(7 * 1024 * 1024 + 999);
        for workers in [2u32, 4] {
            for checksum in [true, false] {
                let bulk_mt = encoding::mt::compress_slice_mt(
                    &data,
                    Level::Fastest,
                    checksum,
                    workers,
                    None,
                    None,
                    None,
                    crate::LdmMode::Auto,
                );
                let streamed = encode_write(
                    &data,
                    1024 * 1024,
                    Level::Fastest,
                    workers,
                    checksum,
                    Some(data.len() as u64),
                );
                assert_eq!(streamed, bulk_mt, "workers {workers} checksum {checksum}");
            }
        }
        // The opt rows exercise the strip/job-floor coupling and ultra's
        // job-boundary seed parse — the deep tiers' job paths. One combo:
        // the deep parse is slow under debug builds (the data still splits
        // into two jobs at the opt strip's 4 MiB floor).
        let deep = textish(4 * 1024 * 1024 + 512 * 1024);
        for level in [Level::Opt, Level::Ultra] {
            let bulk_mt = encoding::mt::compress_slice_mt(
                &deep,
                level,
                false,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let streamed =
                encode_write(&deep, 1024 * 1024, level, 4, false, Some(deep.len() as u64));
            assert_eq!(streamed, bulk_mt, "{level:?}");
        }
        // The Balanced row on a shrink-class head: the deferred stream
        // probe shares the bulk strip, job floor and reach, so a pledged
        // stream stays byte-identical to bulk mt there too.
        let near = jsonish(9 * 1024 * 1024 + 123 * 1024);
        let bulk_mt = encoding::mt::compress_slice_mt(
            &near,
            Level::Balanced,
            false,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        let streamed = encode_write(
            &near,
            1024 * 1024,
            Level::Balanced,
            4,
            false,
            Some(near.len() as u64),
        );
        assert_eq!(streamed, bulk_mt);
    }

    /// The pledged stream's fixed grid is the bulk job grid at every row.
    /// The Balanced row is the one where the level's stream history span
    /// (`stream_overlap_for`: the whole 8 MiB window on a source in the
    /// 4..8 MiB band) and the bulk strip (`strip_for_choice`: the 4 MiB
    /// chain reach) differ, so the grid floor must ride the strip: a
    /// window-floored grid collapses the frame onto one job while bulk
    /// cuts it at the reach, and the pledged stream drifts off the bulk
    /// bytes from the second job's start.
    #[test]
    fn pledged_stream_grid_rides_the_bulk_strip() {
        let _mem = heavy_mem(HeavyMem::Mid);
        // jsonish below the probe's 8 MiB size gate: the stock Keep verdict
        // with no capture (the 8 MiB window sits under the mid-size bar),
        // the plain band where the floors once split. 4 MiB + 13 is the
        // first divergent tail offset; 8 MiB is the probe gate boundary (a
        // Shrink frame re-grids both paths alike).
        for len in [5 * 1024 * 1024, 4 * 1024 * 1024 + 13, 8 * 1024 * 1024] {
            let data = jsonish(len);
            let bulk_mt = encoding::mt::compress_slice_mt(
                &data,
                Level::Balanced,
                false,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let streamed = encode_write(
                &data,
                512 * 1024,
                Level::Balanced,
                4,
                false,
                Some(data.len() as u64),
            );
            assert_eq!(streamed, bulk_mt, "len {len}");
            assert_both_decoders(&streamed, &data, "level9 len {len}");
        }
        // Rows that already agreed keep their equality: the strip and the
        // stream overlap coincide there, and the fix must not move them.
        let data = jsonish(5 * 1024 * 1024 + 7);
        for level in [Level::Fast, Level::Ultra] {
            let bulk_mt = encoding::mt::compress_slice_mt(
                &data,
                level,
                false,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let streamed =
                encode_write(&data, 512 * 1024, level, 4, false, Some(data.len() as u64));
            assert_eq!(streamed, bulk_mt, "{level:?}");
        }
    }

    /// The btlazy rows' resolved grid reaches both entries (R147): the
    /// pledged stream re-cuts the bulk grid at its domain resolve, so a
    /// twin-sparse wide head takes one equal segment per worker and a
    /// tile-dense one keeps the pinned grid on both, byte for byte at the
    /// same worker count. The pin is worker-independent; the equal grid
    /// keys on the worker count by design.
    #[test]
    fn pledged_best_grid_matches_bulk_at_the_head_density() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        let len = 8 * MIB + 123;
        let sparse = lcg(len);
        let unit = lcg(441 * 1024);
        let tiled = (0..len).map(|i| unit[i % unit.len()]).collect::<Vec<u8>>();
        let bulk_at = |data: &[u8], workers: u32| {
            encoding::mt::compress_slice_mt(
                data,
                Level::Best,
                false,
                workers,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        for data in [&sparse, &tiled] {
            let bulk = bulk_at(data, 4);
            let streamed = encode_write(
                data,
                1024 * 1024,
                Level::Best,
                4,
                false,
                Some(data.len() as u64),
            );
            assert_eq!(streamed, bulk, "the pledged grid equals the bulk grid");
            assert_both_decoders(&streamed, data, "pledged best grid");
        }
        assert_eq!(
            bulk_at(&tiled, 4),
            bulk_at(&tiled, 8),
            "the twin-dense head keeps the pinned worker-independent grid"
        );
        assert_ne!(
            bulk_at(&sparse, 4),
            bulk_at(&sparse, 8),
            "the equal grid keys on the worker count"
        );
    }

    /// The sparse-head duplicated-body fixture promotes through every
    /// frame entry that holds the frame body: ST bulk, MT bulk at four and
    /// eight workers, and the ST/MT streaming cores on their owned and
    /// pledged forms. The copy-free control stays Dense and the open
    /// unpledged stream keeps the head-only fallback without probing.
    #[test]
    fn body_probe_promotes_best_frames_across_entries() {
        use crate::encoding::far_screen::{
            body_probe_count, reset_body_probe_count, sparse_head_body_fixture,
        };
        let _mem = heavy_mem(HeavyMem::Mid);
        let with_copy = sparse_head_body_fixture(true);
        let control = sparse_head_body_fixture(false);
        let len = with_copy.len() as u64;
        let bulk_mt = |data: &[u8], workers: u32| {
            encoding::mt::compress_slice_mt(
                data,
                Level::Best,
                false,
                workers,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let copy_mt4 = bulk_mt(&with_copy, 4);
        reset_body_probe_count();
        let copy_mt8 = bulk_mt(&with_copy, 8);
        assert_eq!(body_probe_count(), 1, "MT bulk plans the probe once");
        let control_mt4 = bulk_mt(&control, 4);
        let control_mt8 = bulk_mt(&control, 8);
        assert_both_decoders(&copy_mt4, &with_copy, "bulk mt4 fixture");
        assert_both_decoders(&copy_mt8, &with_copy, "bulk mt8 fixture");
        for (workers, copy_frame, control_frame) in [
            (4u32, &copy_mt4, &control_mt4),
            (8u32, &copy_mt8, &control_mt8),
        ] {
            assert!(
                copy_frame.len() + 1_000_000 < control_frame.len(),
                "bulk mt{workers} fixture {} against control {}",
                copy_frame.len(),
                control_frame.len()
            );
        }
        let mt_opts = |workers: u32, pledged: bool| {
            let opts = EncoderOptions::new(Level::Best)
                .workers(workers)
                .checksum(false);
            if pledged {
                opts.pledged_size(Some(len))
            } else {
                opts
            }
        };
        // Owned and pledged MT streaming frames equal the bulk MT frame
        // and each plan the probe once.
        for workers in [4u32, 8] {
            let opts = mt_opts(workers, true);
            reset_body_probe_count();
            let owned = owned_frame(with_copy.clone().into(), opts.clone());
            assert_eq!(body_probe_count(), 1, "owned mt{workers}");
            let read = read_frame(&with_copy, opts);
            reset_body_probe_count();
            let written = encode_write(
                &with_copy,
                1024 * 1024,
                Level::Best,
                workers,
                false,
                Some(len),
            );
            assert_eq!(body_probe_count(), 1, "pledged write mt{workers}");
            let expected = if workers == 4 {
                &copy_mt4
            } else {
                &copy_mt8
            };
            assert_eq!(&owned, expected, "owned mt{workers} equals bulk");
            assert_eq!(&read, expected, "read pledged mt{workers} equals bulk");
            assert_eq!(&written, expected, "write pledged mt{workers} equals bulk");
            let control_owned = owned_frame(control.clone().into(), mt_opts(workers, true));
            assert!(
                owned.len() + 1_000_000 < control_owned.len(),
                "owned mt{workers} fixture {} against control {}",
                owned.len(),
                control_owned.len()
            );
        }
        // ST streaming: owned and pledged forms resolve the body class and
        // shrink; write chunking stays byte-neutral. Open unpledged keeps
        // the head-only fallback and never runs the body probe.
        let st_opts = |pledged: bool| {
            let opts = EncoderOptions::new(Level::Best).workers(0).checksum(false);
            if pledged {
                opts.pledged_size(Some(len))
            } else {
                opts
            }
        };
        reset_body_probe_count();
        let st_owned = owned_frame(with_copy.clone().into(), st_opts(true));
        assert_eq!(body_probe_count(), 1, "ST owned pledged");
        let st_read = read_frame(&with_copy, st_opts(true));
        reset_body_probe_count();
        let st_whole = encode_write(&with_copy, usize::MAX, Level::Best, 0, false, Some(len));
        assert_eq!(body_probe_count(), 1, "ST pledged write");
        let st_chunked = encode_write(&with_copy, 1024 * 1024, Level::Best, 0, false, Some(len));
        assert_eq!(st_owned, st_read, "ST owned equals read pledged");
        assert_eq!(st_whole, st_read, "ST whole write equals read pledged");
        assert_eq!(st_chunked, st_read, "ST chunked write equals read pledged");
        assert_both_decoders(&st_owned, &with_copy, "ST owned pledged fixture");
        let st_control = owned_frame(control.clone().into(), st_opts(true));
        assert!(
            st_owned.len() + 1_000_000 < st_control.len(),
            "ST owned fixture {} against control {}",
            st_owned.len(),
            st_control.len()
        );
        // Open unpledged streams fall back to the head verdict: no body
        // probe runs, the frame roundtrips, and the MT open frame keeps its
        // copy-free-control size class.
        for workers in [0u32, 4] {
            reset_body_probe_count();
            let open = encode_write(&with_copy, 1024 * 1024, Level::Best, workers, false, None);
            assert_eq!(body_probe_count(), 0, "open unpledged w{workers} probes");
            assert_both_decoders(&open, &with_copy, "open unpledged fixture");
            if workers == 4 {
                let open_control =
                    encode_write(&control, 1024 * 1024, Level::Best, workers, false, None);
                assert!(
                    open.len() + 500_000 > open_control.len(),
                    "open mt fallback stays Dense: {} against {}",
                    open.len(),
                    open_control.len()
                );
            }
        }
    }

    /// A stream written exactly to its pledge and the bulk slice entry with
    /// the size declared produce byte-identical frames — the equivalence the
    /// FFI one-shot rides. Covers both header forms (single-segment below
    /// the row's window, windowed above), checksum on/off, a forced window
    /// log, the reach-probe row and a dictionary frame.
    #[test]
    fn pledged_stream_matches_declared_bulk_st() {
        let single_segment = |frame: &[u8]| (frame[4] >> 5) & 1 == 1;
        // Small sources take the single-segment form on both entries.
        for len in [300usize, 200 * 1024] {
            let data = textish(len);
            for checksum in [true, false] {
                let streamed = encode_write(
                    &data,
                    64 * 1024,
                    Level::Fastest,
                    0,
                    checksum,
                    Some(data.len() as u64),
                );
                let bulk = encoding::compress_slice_shaped_declared(
                    &data,
                    Level::Fastest,
                    checksum,
                    crate::InputShape::default(),
                    Some(data.len() as u64),
                );
                assert_eq!(streamed, bulk, "len {len} checksum {checksum}");
                assert!(
                    single_segment(&streamed),
                    "len {len} must be single-segment"
                );
            }
        }
        // Past the row's window the frames stay windowed; balanced rides the
        // reach probe's donated path, fastest the far-class screen band.
        let data = jsonish(9 * 1024 * 1024 + 123 * 1024);
        for level in [Level::Fastest, Level::Balanced] {
            let streamed =
                encode_write(&data, 1024 * 1024, level, 0, false, Some(data.len() as u64));
            let bulk = encoding::compress_slice_shaped_declared(
                &data,
                level,
                false,
                crate::InputShape::default(),
                Some(data.len() as u64),
            );
            assert_eq!(streamed, bulk, "{level:?}");
            assert_ne!(streamed[4] >> 6, 0, "{level:?} must declare the size");
        }
        // A forced window log rides both entries through InputShape.
        let data = textish(3 * 1024 * 1024 + 5);
        for window_log in [18u32, 22] {
            let shape = crate::InputShape::default().with_window_log(window_log);
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Fast)
                    .with_input_shape(shape)
                    .checksum(false)
                    .pledged_size(Some(data.len() as u64)),
            )
            .unwrap();
            for piece in data.chunks(1024 * 1024) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            let bulk = encoding::compress_slice_shaped_declared(
                &data,
                Level::Fast,
                false,
                shape,
                Some(data.len() as u64),
            );
            assert_eq!(sink, bulk, "window log {window_log}");
        }
        // Dictionary frames follow the same single-segment rule: their
        // dict-widened window covers the pledge, so the window descriptor
        // drops there too, and the stream and bulk entries still agree.
        if let Ok(dict) = std::fs::read("./dict_tests/dictionary") {
            let data = textish(128 * 1024);
            let opts = || {
                EncoderOptions::new(Level::Fastest)
                    .dictionary(&dict)
                    .pledged_size(Some(data.len() as u64))
            };
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(&mut sink, opts()).unwrap();
            enc.write_all(&data).unwrap();
            enc.finish().unwrap();
            assert_eq!((sink[4] >> 5) & 1, 1, "dict pledge takes single-segment");
            let bulk = bulk::compress_with(&data, &opts()).unwrap();
            assert_eq!(sink, bulk);
        }
    }

    /// a keep-class frame whose clamped window lands in the bulk capture's
    /// class must share the bulk grid, strips and JobPrefix arming, so the
    /// pledged stream is byte-identical to bulk mt — without it the clamped
    /// window sits below the `Job` bar and the stream pays a chain-only
    /// single-job parse (dll32: 5,460,884 vs bulk's 4,390,255). The corpus
    /// mirrors `mt_midsize_prefix_ldm_keeps_far_repeats`: a code-like
    /// wide-alphabet head, a 1 MiB in-unit repeat, and four mutated copies
    /// of one 5 MiB unit (redundancy beyond the chain reach, exactly LDM's
    /// class).
    #[test]
    fn pledged_midsize_capture_matches_bulk() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let unit_len = 5 * 1024 * 1024;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        let mut patterns = Vec::with_capacity(96);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..96 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut head = Vec::with_capacity(head_len);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < head_len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        unit[..head_len].copy_from_slice(&head);
        unit[1024 * 1024..1024 * 1024 + head_len].copy_from_slice(&head);
        let mut data = Vec::with_capacity(4 * unit_len);
        for copy in 0..4u32 {
            for (i, &b) in unit.iter().enumerate() {
                data.push(if i % 4096 == (copy as usize * 1024) % 4096 {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        let st = encoding::compress_slice_to_vec(&data, Level::Balanced);
        for (workers, checksum) in [(4u32, true), (4, false), (8, true)] {
            let bulk_mt = encoding::mt::compress_slice_mt(
                &data,
                Level::Balanced,
                checksum,
                workers,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            let streamed = encode_write(
                &data,
                1024 * 1024,
                Level::Balanced,
                workers,
                checksum,
                Some(data.len() as u64),
            );
            assert_eq!(streamed, bulk_mt, "workers {workers} checksum {checksum}");
            assert!(
                bulk_mt.len() <= st.len() + st.len() / 50,
                "the far class must ride the capture: mt {} vs st {}",
                bulk_mt.len(),
                st.len()
            );
        }
    }

    /// A pledged keep-class frame whose clamped window reaches the
    /// full-window band (at `LDM_FULL_WINDOW` and beyond) runs the bulk
    /// windowed model on the stream side too: the pinned capture grid,
    /// window-wide strips and the stream-side publisher's snapshot chain
    /// (see `LdmChain`) — the recorded gap stood the stream on the stock
    /// worker-scaled grid with per-job LDM restarts instead (dll100 l9:
    /// +12 to +17 percent over bulk; dll400: +19). The pinned grid is
    /// worker-independent, so 2/4/8 workers must agree with bulk and each
    /// other byte for byte, and the write cadence must not move the bytes
    /// either (fine chunks park the publisher's walk between posts, coarse
    /// ones walk it whole).
    #[test]
    fn pledged_windowed_capture_matches_bulk() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let unit_len = 8 * 1024 * 1024;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        let mut patterns = Vec::with_capacity(96);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..96 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut head = Vec::with_capacity(head_len);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < head_len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        unit[..head_len].copy_from_slice(&head);
        unit[1024 * 1024..1024 * 1024 + head_len].copy_from_slice(&head);
        // 34 MiB: past the mid-size band's 32 MiB edge, so the
        // source-clamped window reaches 64 MiB — the full-window band.
        let tail_len = unit_len / 4;
        let mut data = Vec::with_capacity(4 * unit_len + tail_len);
        for copy in 0..5u32 {
            let up = if copy < 4 {
                unit_len
            } else {
                tail_len
            };
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..up].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        // The far class must ride the capture on both entries: the
        // frames sit well below the chain-only parse.
        let st = encoding::compress_slice_to_vec(&data, Level::Balanced);
        let bulk_at = |workers: u32| {
            encoding::mt::compress_slice_mt(
                &data,
                Level::Balanced,
                true,
                workers,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            )
        };
        let w8 = bulk_at(8);
        assert!(
            w8.len() <= st.len() + st.len() / 50,
            "the far class must ride the capture: mt {} vs st {}",
            w8.len(),
            st.len()
        );
        for workers in [2u32, 4, 8] {
            let bulk_mt = bulk_at(workers);
            assert_eq!(bulk_mt, w8, "the pinned capture grid is worker-independent");
            let streamed = encode_write(
                &data,
                1024 * 1024,
                Level::Balanced,
                workers,
                true,
                Some(data.len() as u64),
            );
            assert_eq!(streamed, w8, "workers {workers}");
            let fine = encode_write(
                &data,
                64 * 1024,
                Level::Balanced,
                workers,
                true,
                Some(data.len() as u64),
            );
            assert_eq!(fine, w8, "chunk cadence at {workers} workers");
        }
        // Both decoders roundtrip the frame.
        let back = bulk::decompress_with(&w8, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, data);
        let mut reference = Vec::new();
        zstd::stream::copy_decode(w8.as_slice(), &mut reference).unwrap();
        assert_eq!(reference, data);
    }

    /// The windowed band's mid-stream stream adopters — jobs starting
    /// past the window, whose strip views are non-zero-based while the
    /// publisher's snapshots are absolute — must shift the adopted
    /// snapshot into view coordinates exactly (see
    /// `LdmState::restore_shifted`): an unshifted restore re-anchors the
    /// remainder fill at the wrong bytes, the divergence the port's first
    /// field probe read at 80 MiB, where the last job's window base sat
    /// at offset 6 MiB. 148 MiB grids ten 16 MiB jobs over the W26
    /// window (the bulk twin `mt_windowed_midstream_adoption_is_timing_free`
    /// runs the same lattice): jobs 8-9 start at 128/144 MiB with window
    /// bases 64/80 MiB, past the first publish — the mid-stream adopter
    /// class the shift serves — and the fine-cadence rounds park the
    /// publisher's walk between posts.
    #[test]
    fn stream_windowed_midstream_adoption_matches_bulk() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let unit_len = 5 * MIB;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        let mut patterns = Vec::with_capacity(96);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..96 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut head = Vec::with_capacity(head_len);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < head_len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        unit[..head_len].copy_from_slice(&head);
        unit[MIB..MIB + head_len].copy_from_slice(&head);
        let total = 148 * MIB;
        let mut data = Vec::with_capacity(total);
        for copy in 0.. {
            if data.len() >= total {
                break;
            }
            let take = unit.len().min(total - data.len());
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..take].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        let bulk16 = encoding::mt::compress_slice_mt(
            &data,
            Level::Balanced,
            true,
            16,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        for workers in [4u32, 8, 16] {
            let streamed = encode_write(
                &data,
                2 * MIB,
                Level::Balanced,
                workers,
                true,
                Some(data.len() as u64),
            );
            assert_eq!(streamed, bulk16, "workers {workers}");
            let fine = encode_write(
                &data,
                64 * 1024,
                Level::Balanced,
                workers,
                true,
                Some(data.len() as u64),
            );
            assert_eq!(fine, bulk16, "fine cadence at {workers} workers");
        }
        let back = bulk::decompress_with(&bulk16, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, data);
        let mut reference = Vec::new();
        zstd::stream::copy_decode(bulk16.as_slice(), &mut reference).unwrap();
        assert_eq!(reference, data);
    }

    /// An absurd pledge on a fast row must not stall `write` behind a
    /// pledge-proportional schedule walk: the first staged band resolves
    /// the capture schedule in window-bounded time, the writes return,
    /// and finish reports the (genuinely promised) mismatch — before the
    /// closed-form fix the first `write` walked n_jobs = u64::MAX / 16 MiB
    /// candidates, so this test hanging is the regression signal.
    #[test]
    fn absurd_pledge_fast_row_write_returns_bounded() {
        // Head twins (the capture's collision screen must pass so the
        // schedule actually runs) followed by stream bytes.
        let head = lcg(128 * 1024);
        let mut band = head.clone();
        band.extend_from_slice(&head);
        band.extend_from_slice(&textish(2 * 1024 * 1024 - band.len()));
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest)
                .workers(4)
                .pledged_size(Some(u64::MAX)),
        )
        .unwrap();
        enc.write_all(&band).unwrap();
        enc.write_all(&band).unwrap();
        match enc.finish() {
            Err(crate::Error::PledgedSizeMismatch { .. }) => {},
            other => panic!("absurd pledge: got {other:?}"),
        }
    }

    /// A mid-band hint (unpledged `input_shape(len)` — compat's
    /// ContentSizeFlag=false degradation of a pledge lands exactly here)
    /// must stream like any open frame: the armed capture takes the
    /// open-length lattice and the header stays FCS-less, and the stream
    /// may end short of the hint — the mt core once treated the hint as
    /// a hard pledge, so this very stream errored at finish.
    #[test]
    fn fast_row_midband_hint_streams_like_open() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let (data, _) = midband_fixture_with_random_twin();
        let frame = stream_frame(
            &data,
            Level::Fastest,
            crate::LdmMode::Auto,
            4,
            false,
            Some(crate::InputShape {
                len: Some(40 * 1024 * 1024),
                window_log: None,
            }),
        );
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(&frame).unwrap(),
            None,
            "a hint never serializes an FCS field"
        );
        assert_both_decoders(&frame, &data, "mid-band hinted open stream");
    }

    /// The fast rows' far-class capture on the pledged stream (the R23
    /// port of the R21/R22 bulk capture): a mid-band far-class frame —
    /// the `encoding::mt` fixture class, a 4 KiB head pair keeping the
    /// screen's cheap-reject bar and 3 MiB unit copies carrying the paying
    /// 2-4 MiB class — arms exactly as the bulk planner arms it,
    /// so the pledged stream is byte-identical to the bulk mt frame at
    /// every worker count and write pattern, and lands far under the
    /// stock unpledged stream. A same-size random pledge stays stock
    /// (header byte-for-byte a below-band pledge's), and a flush inside
    /// the staging span cancels the capture back to the stock schedule.
    #[test]
    fn fast_row_midband_stream_capture_arms_and_random_stays_stock() {
        let _mem = heavy_mem(HeavyMem::CapScale);
        let mib = 1024 * 1024;
        let head = lcg(4 * 256 * 1024);
        let unit = lcg(3 * mib);
        let mut data = Vec::with_capacity(head.len() + 11 * unit.len());
        data.extend_from_slice(&head);
        for copy in 0..11u32 {
            for (i, &b) in unit.iter().enumerate() {
                data.push(if i % 4096 == (copy as usize * 1024) % 4096 {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        data.copy_within(..4096, 128 << 10);
        for level in [Level::Fastest, Level::Fast] {
            let bulk_mt4 = encoding::mt::compress_slice_mt(
                &data,
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            for workers in [4u32, 8] {
                let streamed = encode_write(
                    &data,
                    1024 * 1024,
                    level,
                    workers,
                    true,
                    Some(data.len() as u64),
                );
                assert_eq!(streamed, bulk_mt4, "{level:?} workers {workers}");
            }
            // The staging gate holds no schedule input: the write pattern
            // cannot reach the frame bytes.
            let fine = encode_write(&data, 128 * 1024, level, 4, true, Some(data.len() as u64));
            assert_eq!(fine, bulk_mt4, "{level:?}: write-pattern independence");
            assert_both_decoders(&bulk_mt4, &data, &format!("{level:?} armed stream"));
            // The armed capture carries the far class cross-job, and the
            // unpledged stream joins the armed class (R24: its own
            // length-free lattice, no pledged twin to equal): both mt
            // forms stay inside the armed ST body's split class — the
            // stock schedule this replaced sat far above it.
            let unpledged = encode_write(&data, 1024 * 1024, level, 4, true, None);
            let st = encode_write(&data, 1024 * 1024, level, 1, true, None);
            assert!(
                bulk_mt4.len() <= st.len() + st.len() / 50
                    && unpledged.len() <= st.len() + st.len() / 50,
                "{level:?}: armed bulk {} / unpledged {} vs armed st {}",
                bulk_mt4.len(),
                unpledged.len(),
                st.len()
            );
        }
        // A random mid-band pledge fails the screen and keeps the stock
        // header: byte-for-byte the prefix a below-band random pledge
        // carries (the FCS tail differs; the prefix compared here does
        // not).
        let random = lcg(data.len());
        let screened = encode_write(
            &random,
            512 * 1024,
            Level::Fastest,
            4,
            false,
            Some(random.len() as u64),
        );
        let below_band = encode_write(
            &random[..15 * mib],
            512 * 1024,
            Level::Fastest,
            4,
            false,
            Some(15 * mib as u64),
        );
        assert_eq!(&screened[..6], &below_band[..6], "stock header moved");
        assert_both_decoders(&screened, &random, "screened random pledge");
        // A flush inside the staging span cancels the capture: the frame
        // stays decodable, deterministic in its write pattern, and pays
        // the stock parse (the far class lost — well above the armed
        // size).
        let flushed = |chunk: usize| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Fastest)
                    .workers(4)
                    .checksum(false)
                    .pledged_size(Some(data.len() as u64)),
            )
            .unwrap();
            enc.write_all(&data[..mib]).unwrap();
            enc.flush().unwrap();
            for piece in data[mib..].chunks(chunk) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        let a = flushed(1024 * 1024);
        assert_eq!(a, flushed(128 * 1024), "flush-cancelled determinism");
        assert_both_decoders(&a, &data, "flush-cancelled mid-band");
        let armed = encoding::mt::compress_slice_mt(
            &data,
            Level::Fastest,
            false,
            4,
            None,
            None,
            None,
            crate::LdmMode::Auto,
        );
        assert!(
            a.len() > armed.len() + armed.len() / 2,
            "the flush-cancelled frame must pay the stock parse: {} vs armed {}",
            a.len(),
            armed.len()
        );
    }

    /// The mid-band far-class fixture — `Auto`'s fast-row capture
    /// subject — run per explicit LDM mode on the pledged stream-MT core
    /// (the R58 port of the R57 bulk dispatch). `Disable` stands every
    /// stream capture down: no far screen, no pinned grid, the stock row
    /// window, LDM off in every job — and it never arms anything on its
    /// own (on the screen-rejecting random twin, where `Auto` keeps the
    /// stock window, the bytes are `Auto`'s exactly). The fast rows'
    /// stock strips equal the bulk dispatch's and the grid formula is
    /// shared, so the frame is byte-identical to the bulk `Disable`
    /// dispatch's. `Enable` rides the raised window (27 clamped by the
    /// pledge to 2^26) with the fast-row capture off and per-job forcing
    /// on: the raised strip floors the grid at one whole-source job —
    /// worker-invariant by construction — and the one-job shape is the
    /// bulk `Enable` dispatch's own, byte-identical there too.
    #[test]
    fn ldm_mode_stream_mt_tri_state_midband() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let (data, random) = midband_fixture_with_random_twin();
        let stream = |data: &[u8], mode: crate::LdmMode, workers: u32| {
            stream_frame(data, Level::Fastest, mode, workers, true, None)
        };
        let bulk = |mode: crate::LdmMode| {
            bulk::compress_with(
                &data,
                &EncoderOptions::new(Level::Fastest)
                    .long_distance_matching(mode)
                    .workers(4),
            )
            .unwrap()
        };

        // Auto arms the capture (the far window header; the midband test
        // above holds its bulk byte-parity).
        let auto = stream(&data, crate::LdmMode::Auto, 4);
        assert_eq!(frame_header_window(&auto), 1 << 26);

        // Disable: no screen, no pinned grid, no far window — the stock
        // row window, the far repeats left on the table, and the frame is
        // the bulk Disable dispatch's exactly.
        let dis = stream(&data, crate::LdmMode::Disable, 4);
        assert_eq!(frame_header_window(&dis), 1 << 20);
        assert!(
            dis.len() > auto.len(),
            "the disarmed parse cannot reach the far repeats ({} vs {})",
            dis.len(),
            auto.len()
        );
        assert_both_decoders(&dis, &data, "Disable mid-band stream");
        assert_eq!(
            dis,
            bulk(crate::LdmMode::Disable),
            "fast-row Disable parity"
        );

        // The override never arms anything on its own: where Auto stays
        // stock (the random twin fails the screen), Disable is
        // byte-identical to it.
        assert_eq!(
            stream(&random, crate::LdmMode::Disable, 4),
            stream(&random, crate::LdmMode::Auto, 4),
            "Disable must be a no-op where nothing arms"
        );

        // Enable: the raised window with per-job forcing, the fast-row
        // capture off. The raised strip floors the grid at one
        // whole-source job, so the bytes cannot move with the worker
        // count, and the shape matches the bulk Enable dispatch.
        let en = stream(&data, crate::LdmMode::Enable, 4);
        assert_eq!(en, stream(&data, crate::LdmMode::Enable, 2));
        assert_eq!(frame_header_window(&en), 1 << 26);
        assert!(en.len() < dis.len(), "enable must reach the far repeats");
        assert_eq!(en, bulk(crate::LdmMode::Enable), "fast-row Enable parity");
        assert_both_decoders(&en, &data, "Enable mid-band stream");
    }

    /// The unpledged twins of the tri-state (no bulk twin exists — the
    /// dispatch is one-shot): `Auto`'s open capture arms on the verdict
    /// alone (R24); `Disable` keeps the stock window with every capture
    /// stood down; `Enable` declares the unclamped raised window before
    /// any content exists — the open stream's header decides pre-content,
    /// the sanctioned divergence (the ST unpledged entry's own shape) —
    /// and the open capture never arms under it (the screen is off).
    #[test]
    fn ldm_mode_stream_mt_unpledged_tri_state() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let (data, random) = midband_fixture_with_random_twin();
        let open = |data: &[u8], mode: crate::LdmMode| {
            stream_frame(data, Level::Fastest, mode, 4, false, None)
        };

        let auto = open(&data, crate::LdmMode::Auto);
        assert_eq!(
            frame_header_window(&auto),
            1 << 26,
            "the open capture armed"
        );

        let dis = open(&data, crate::LdmMode::Disable);
        assert_eq!(frame_header_window(&dis), 1 << 20);
        assert!(dis.len() > auto.len());
        assert_both_decoders(&dis, &data, "Disable open stream");

        let en = open(&data, crate::LdmMode::Enable);
        assert_eq!(
            frame_header_window(&en),
            1 << 27,
            "the unclamped raised window"
        );
        assert!(en.len() < dis.len(), "enable must reach the far repeats");
        assert_both_decoders(&en, &data, "Enable open stream");

        assert_eq!(
            open(&random, crate::LdmMode::Disable),
            open(&random, crate::LdmMode::Auto),
            "Disable must be a no-op where nothing arms"
        );
    }

    /// The raised-window shape on the stream capture planning (R58, the
    /// stream-side analog of the bulk `capture_job_size` clamp fix): a
    /// forced `with_window_log(25)` on a fast row widens the strip (the
    /// fast rows' strip IS the window) past the capture grid's 16 MiB
    /// ceiling. R73 made a forced window cap the far-class lattice (the
    /// lift only raises an AUTO window), so Auto keeps the forced 2^25
    /// with the capture stood down; the R57/R58 floor-cap class stays
    /// exercised by the explicit `Enable` arms below, whose raised strip
    /// floors the grid at one whole-source job instead. Every shape must
    /// complete and decode.
    #[test]
    fn ldm_mode_stream_mt_raised_window_capture_grid() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let (data, _) = midband_fixture_with_random_twin();
        let raised = crate::InputShape::default().with_window_log(25);

        // Auto + the forced window (R73): a user-forced windowLog caps
        // the far-class lattice — the screen and capture stand down, the
        // header keeps the forced 2^25 and the strip stays the forced
        // window (the lift only raises an AUTO window; C's override
        // order makes the forced value hard). Pre-R73 this widened the
        // declared window to 2^26 on the screen's accept.
        let auto = stream_frame(
            &data,
            Level::Fastest,
            crate::LdmMode::Auto,
            4,
            true,
            Some(raised),
        );
        assert_eq!(frame_header_window(&auto), 1 << 25);
        assert_both_decoders(&auto, &data, "raised-window auto stream");

        // Enable + the forced window: the capture stands down; the 32 MiB
        // strip floors the grid at one whole-source job.
        let en = stream_frame(
            &data,
            Level::Fastest,
            crate::LdmMode::Enable,
            4,
            true,
            Some(raised),
        );
        assert_eq!(frame_header_window(&en), 1 << 25);
        assert_both_decoders(&en, &data, "raised-window enabled stream");

        // The unpledged Enable twin: the growing grid under the raised
        // strip, with the header at the forced 2^25 (no declared length
        // exists to clamp it).
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::Fastest)
                .long_distance_matching(crate::LdmMode::Enable)
                .with_input_shape(raised)
                .workers(4),
        )
        .unwrap();
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
        assert_eq!(frame_header_window(&sink), 1 << 25);
        assert_both_decoders(&sink, &data, "raised-window open enabled stream");
    }

    /// The chain-row subject (the reach probe's: the donated keep side,
    /// the far-class screens, the whole-window strip) under the explicit
    /// modes. Below every capture band the jobs parse with LDM off under
    /// `Auto` and `Disable` alike, and the far-dead strip cap is
    /// byte-exact by the FarClass argument — so `Disable` is
    /// byte-identical to `Auto` here too (the donation arms `Job` under
    /// it, the verdict and grid follow, nothing engages). `Enable`
    /// forces the far source on in every job at the raised window
    /// (27 clamped by the pledge) — a different, smaller parse that must
    /// stay deterministic and decode.
    #[test]
    fn ldm_mode_stream_mt_chain_row_probe() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let data = textish(9 * 1024 * 1024 + 123 * 1024);
        let stream =
            |mode: crate::LdmMode| stream_frame(&data, Level::Balanced, mode, 4, true, None);

        let auto = stream(crate::LdmMode::Auto);
        let dis = stream(crate::LdmMode::Disable);
        assert_eq!(dis, auto, "Disable is a no-op below every band");
        assert_both_decoders(&dis, &data, "Disable chain-row stream");

        let en = stream(crate::LdmMode::Enable);
        assert_eq!(en, stream(crate::LdmMode::Enable), "deterministic");
        assert_eq!(
            frame_header_window(&en),
            1 << 24,
            "27 clamped by the pledge"
        );
        assert!(en.len() <= auto.len(), "forcing cannot lose the far class");
        assert_both_decoders(&en, &data, "Enable chain-row stream");
    }

    /// The fast rows' full-band stream capture (>= LDM_FULL_WINDOW
    /// pledged): geometry arms the window, the collision screen gates on
    /// the staged first block, and the late jobs cold re-arm their
    /// mid-stream window spans — the R22 SelfFill schedule on the stream
    /// core. The pledged stream equals the bulk mt frame byte for byte
    /// and stays worker-independent and run-to-run deterministic.
    #[test]
    fn fast_row_fullband_stream_capture_self_fills_midstream_jobs() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let total = 76 * MIB;
        let unit_len = 5 * MIB;
        let mut unit = lcg(unit_len);
        let head_len = 256 * 1024;
        let mut patterns = Vec::with_capacity(96);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..96 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            patterns.push(state.to_le_bytes());
        }
        let mut head = Vec::with_capacity(head_len);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < head_len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&patterns[(pick >> 33) as usize % 96]);
        }
        unit[..head_len].copy_from_slice(&head);
        unit[MIB..MIB + head_len].copy_from_slice(&head);
        let mut data = Vec::with_capacity(total);
        for copy in 0..u32::MAX {
            if data.len() >= total {
                break;
            }
            let take = unit.len().min(total - data.len());
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..take].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        for level in [Level::Fastest, Level::Fast] {
            let bulk_mt4 = encoding::mt::compress_slice_mt(
                &data,
                level,
                true,
                4,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            for workers in [4u32, 8] {
                let streamed = encode_write(
                    &data,
                    3 * MIB,
                    level,
                    workers,
                    true,
                    Some(data.len() as u64),
                );
                assert_eq!(streamed, bulk_mt4, "{level:?} workers {workers}");
            }
            assert_both_decoders(&bulk_mt4, &data, &format!("{level:?} fullband stream"));
            let again = encode_write(&data, MIB, level, 8, true, Some(data.len() as u64));
            assert_eq!(again, bulk_mt4, "{level:?}: run-to-run determinism");
            let st = encoding::mt::compress_slice_mt(
                &data,
                level,
                true,
                1,
                None,
                None,
                None,
                crate::LdmMode::Auto,
            );
            assert!(
                bulk_mt4.len() <= st.len() + st.len() / 20,
                "{level:?}: the far class must survive the self-fill: stream-mt {} vs armed st {}",
                bulk_mt4.len(),
                st.len()
            );
        }
    }

    #[test]
    fn pooled_state_reuse_is_output_neutral() {
        use crate::encoding::{
            frame_compressor::{compress_job_blocks, new_slice_state, reset_slice_state},
            match_generator::LdmArming,
            reach_probe::ReachChoice,
        };
        let data = jsonish(11 * 1024 * 1024 + 100 * 1024);
        let shape = crate::InputShape::default();
        let reset =
            |st: &mut encoding::frame_compressor::CompressState<encoding::MatchGeneratorDriver>| {
                reset_slice_state(
                    st,
                    Level::Balanced,
                    shape,
                    ReachChoice::Shrink,
                    LdmArming::Job,
                );
            };
        let mk = || {
            let mut st = new_slice_state();
            reset(&mut st);
            st
        };
        // Job B on a fresh state vs on a pooled state that already parsed a
        // prior job (up to a full-window one): the reset + strip prefill
        // must retire every output-shaping carryover, so the pool's reuse
        // keeps a job's bytes a function of the frame content alone.
        let b = 5 * 1024 * 1024..10 * 1024 * 1024;
        let fresh = compress_job_blocks(&mut mk(), &data, b.clone(), Level::Balanced, 4096, false);
        for a in [
            0..5 * 1024 * 1024usize,
            0..4096usize,
            1024 * 1024..3 * 1024 * 1024usize,
        ] {
            let mut st = mk();
            compress_job_blocks(&mut st, &data, a.clone(), Level::Balanced, 4096, false);
            reset(&mut st);
            let reused =
                compress_job_blocks(&mut st, &data, b.clone(), Level::Balanced, 4096, false);
            assert_eq!(reused, fresh, "job A {a:?}");
        }
    }

    /// The row band's attempts verdict (levels 5-8) keys on each job's own
    /// strip head, so the dieted head table a narrow job resolves must not
    /// survive into the next job's reset: a wide job after a narrow one
    /// reads its stock bytes back.
    #[test]
    fn row_light_head_log_job_verdict_is_per_job() {
        use crate::encoding::{
            frame_compressor::{compress_job_blocks, new_slice_state, reset_slice_state},
            match_generator::LdmArming,
            reach_probe::ReachChoice,
        };
        // Incompressible bytes under a wide head, then jsonish content: the
        // two jobs' strip heads resolve opposite classes.
        const WIDE: usize = 4 * 1024 * 1024;
        let level = Level::from_zstd(5);
        let shape = crate::InputShape::default();
        let reset =
            |st: &mut encoding::frame_compressor::CompressState<encoding::MatchGeneratorDriver>| {
                reset_slice_state(st, level, shape, ReachChoice::Shrink, LdmArming::Job);
            };
        let mk = || {
            let mut st = new_slice_state();
            reset(&mut st);
            st
        };
        let mut data = Vec::with_capacity(2 * WIDE);
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        while data.len() < WIDE {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            data.extend_from_slice(&s.to_le_bytes());
        }
        data.truncate(WIDE);
        data.extend(jsonish(WIDE));
        let wide_job = 0..2 * 1024 * 1024;
        let narrow_job = WIDE..WIDE + 2 * 1024 * 1024;
        for (first, second) in [
            (wide_job.clone(), narrow_job.clone()),
            (narrow_job.clone(), wide_job.clone()),
        ] {
            let fresh = compress_job_blocks(&mut mk(), &data, second.clone(), level, 4096, false);
            let mut st = mk();
            compress_job_blocks(&mut st, &data, first.clone(), level, 4096, false);
            reset(&mut st);
            let reused = compress_job_blocks(&mut st, &data, second.clone(), level, 4096, false);
            assert_eq!(reused, fresh, "job {second:?} after {first:?}");
        }
    }

    /// Text-like wide-alphabet input (the local `mt` module's shape, so the
    /// balanced tier's cold-start DUBT head arms on it: >= 4 MiB,
    /// >= 48 distinct bytes).
    #[cfg(feature = "std")]
    fn words(len: usize) -> Vec<u8> {
        const WORDS: [&[u8]; 13] = [
            b"the ", b"quick ", b"brown ", b"fox ", b"jumps ", b"over ", b"lazy ", b"dog ",
            b"lorem ", b"ipsum ", b"dolor ", b"sit ", b"amet ",
        ];
        let mut state = 7u64;
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let w = WORDS[((state >> 33) as usize) % WORDS.len()];
            let take = w.len().min(len - out.len());
            out.extend_from_slice(&w[..take]);
        }
        out
    }

    /// A plain stream encoded on a fresh core vs on the pooled core a
    /// prior stream on the same thread returned (the ST core pool):
    /// pooled table residue must never shape the bytes. The best tier
    /// covers the DUBT tables — whose ring keeps stale content under the
    /// heads-only frame-start clear (link provenance, see `dubt.rs`) —
    /// and the balanced tier the row-9 head's ring; a cross-level burn
    /// additionally rides `apply_level`'s realloc path.
    #[cfg(feature = "std")]
    #[test]
    fn pooled_st_core_reuse_is_output_neutral() {
        let stream = |data: &[u8], level: Level| {
            let mut enc =
                read::Encoder::with_options(data, EncoderOptions::new(level).checksum(false))
                    .unwrap();
            let mut out = Vec::new();
            crate::io::Read::read_to_end(&mut enc, &mut out).unwrap();
            enc.finish().unwrap();
            out
        };
        let a = words(5 * 1024 * 1024 + 7);
        let b = words(4 * 1024 * 1024 + 999);
        for level in [Level::Best, Level::Balanced] {
            let fresh = stream(&b, level);
            let _ = stream(&a, level);
            assert_eq!(stream(&b, level), fresh, "same-level burn at {level:?}");
            let _ = stream(&a, Level::Fastest);
            assert_eq!(stream(&b, level), fresh, "cross-level burn at {level:?}");
        }
        // The level-down the window-capacity shrink rides (see
        // `apply_level`): a Fast frame after a Best frame on the pooled
        // core must equal a fresh core's Fast bytes.
        let fast_fresh = stream(&b, Level::Fast);
        let _ = stream(&a, Level::Best);
        assert_eq!(stream(&b, Level::Fast), fast_fresh, "fast after best");
    }

    /// One frame from the NT-store source reader over the same bytes, at
    /// the same options the read-side reference runs.
    pub(super) fn nt_frame(raw: &[u8], options: EncoderOptions) -> Vec<u8> {
        let mut enc = read::Encoder::with_options(read::NtSource::new(raw), options)
            .expect("nt source encoder");
        let mut comp = Vec::new();
        enc.read_to_end(&mut comp).expect("nt read");
        enc.finish().expect("nt finish");
        comp
    }

    /// One frame from the zero-copy entry over `source`, at the same options
    /// the read-side reference runs.
    pub(super) fn owned_frame(source: read::OwnedSource, options: EncoderOptions) -> Vec<u8> {
        let mut enc = read::OwnedEncoder::with_options(source, options).expect("owned entry");
        let mut comp = Vec::new();
        enc.read_to_end(&mut comp).expect("owned read");
        enc.finish().expect("owned finish");
        comp
    }

    /// One frame from the read-side pump over the same bytes, the owned
    /// entry's reference.
    pub(super) fn read_frame(raw: &[u8], options: EncoderOptions) -> Vec<u8> {
        let mut enc = read::Encoder::with_options(raw, options).expect("read encoder");
        let mut comp = Vec::new();
        enc.read_to_end(&mut comp).expect("read");
        enc.finish().expect("finish");
        comp
    }

    /// The read-side entry points' byte contracts over one shared sweep:
    /// the zero-copy owned feed and the NT-source reader must both equal
    /// the plain read pump's frame over the same bytes at the same options.
    /// The job schedule is a pure function of the stream offset, so the
    /// feed's cadence is not an input: the owned source feeds in one step
    /// where the 1 MiB pump pulls produce the frame, and the NT reader's
    /// kernel path (pulls at and above `NT_MIN`) plus the plain copy below
    /// it must both land on the slice reader's bytes. Covers the
    /// single-threaded demotion (workers 0), the growing and fixed grids
    /// (open and pledged), the probe rows (Balanced), the fast-row
    /// capture staging (Fastest over the 4 MiB span) and the checksum
    /// absorb reading the owned source.
    #[test]
    fn owned_and_nt_entries_match_read_encoder_bytes() {
        let _mem = heavy_mem(HeavyMem::Mid);
        for (name, data) in shapes() {
            for level in [Level::Fastest, Level::Balanced] {
                for workers in [0u32, 2, 4] {
                    for pledged in [false, true] {
                        let label = format!("{name}/{level:?}/w{workers}/pledged{pledged}");
                        let options = || {
                            EncoderOptions::new(level)
                                .workers(workers)
                                .checksum(true)
                                .pledged_size(pledged.then_some(data.len() as u64))
                        };
                        let reference = read_frame(&data, options());
                        let frame = owned_frame(data.clone().into(), options());
                        assert_eq!(frame, reference, "{label}: owned feed diverged");
                        assert_eq!(nt_frame(&data, options()), reference, "{label}: nt source");
                    }
                }
            }
        }
    }

    /// The reader's own `Read` contract: it fills up to the requested span,
    /// serves the source's end as `Ok(0)`, and copies the same bytes on
    /// both sides of `NT_MIN` (a spanning pull that shrinks below the bar
    /// mid-source keeps the plain path).
    #[test]
    fn nt_source_read_semantics() {
        let data = textish(700 * 1024);
        let mut src = read::NtSource::new(&data);
        let mut probe = [0u8; 4096];
        assert_eq!(src.read(&mut probe).unwrap(), 4096);
        assert_eq!(&probe, &data[..4096]);
        // A pull larger than the source drains it in one step.
        let mut big = alloc::vec![0u8; data.len() * 2];
        let n = src.read(&mut big).unwrap();
        assert_eq!(n, data.len() - 4096);
        assert_eq!(&big[..n], &data[4096..]);
        // Past the end: `Ok(0)`, the plain source's EOF signal.
        assert_eq!(src.read(&mut probe).unwrap(), 0);
        // The reader does not consume the source: it borrows it.
        assert_eq!(data.len(), 700 * 1024);
        let nt_min = crate::common::nt_copy::NT_MIN;
        // A pull exactly at the threshold takes the kernel path; a
        // shrinking remainder below it keeps the plain copy — both
        // reproduce the source bytes.
        let mut tail = read::NtSource::new(&data[4096..]);
        let mut at_bar = alloc::vec![0u8; nt_min];
        assert_eq!(tail.read(&mut at_bar).unwrap(), nt_min);
        assert_eq!(&at_bar, &data[4096..4096 + nt_min]);
        let mut rest = alloc::vec![0u8; data.len()];
        let n = tail.read(&mut rest).unwrap();
        assert_eq!(n, data.len() - 4096 - nt_min);
        assert_eq!(&rest[..n], &data[4096 + nt_min..]);
        let mut empty = [0u8; 0];
        assert_eq!(tail.read(&mut empty).unwrap(), 0);
    }

    /// Every `OwnedSource` arm must produce the same frame: the core holds
    /// a raw view of whichever arm's bytes, so a move or a shared handle
    /// must be invisible to the encode. The static arm exercises the
    /// `'static` feed, the shared arm a borrowed-behind-`Arc` one.
    #[test]
    fn owned_source_arms_agree() {
        let data = textish(2 * 1024 * 1024 + 31);
        let options = || {
            EncoderOptions::new(Level::Fastest)
                .workers(4)
                .checksum(true)
        };
        let reference = owned_frame(data.clone().into(), options());
        let shared: alloc::sync::Arc<[u8]> = data.as_slice().into();
        assert_eq!(
            owned_frame(shared.into(), options()),
            reference,
            "shared arm"
        );
        let leaked: &'static [u8] = data.clone().leak();
        assert_eq!(
            owned_frame(leaked.into(), options()),
            reference,
            "static arm"
        );
        let boxed: alloc::boxed::Box<[u8]> = data.clone().into_boxed_slice();
        assert_eq!(owned_frame(boxed.into(), options()), reference, "box arm");
    }

    /// A mid-stream flush stays the write path's documented rebase: the
    /// owned entry keeps the unflushed stream's bytes (equal to the write
    /// path fed without a flush, the chunking-independent form), while a
    /// write-path flush re-grids early and its bytes diverge. The owned
    /// feed adds no flush semantics of its own.
    #[test]
    fn owned_entry_and_the_write_path_flush_rebase() {
        let a = textish(3 * 1024 * 1024 + 77);
        let b = lcg(1024 * 1024);
        let mut expect = a.clone();
        expect.extend_from_slice(&b);
        let options = || {
            EncoderOptions::new(Level::Fastest)
                .workers(4)
                .checksum(false)
        };
        let reference = read_frame(&expect, options());
        let owned = owned_frame(expect.clone().into(), options());
        assert_eq!(
            owned, reference,
            "owned equals the read pump over the concatenation"
        );

        let no_flush = encode_write(&expect, 64 * 1024, Level::Fastest, 4, false, None);
        assert_eq!(
            no_flush, reference,
            "the unflushed write path keeps the chunking-independent frame"
        );

        let mut flushed = Vec::new();
        let mut enc = write::Encoder::with_options(&mut flushed, options()).unwrap();
        enc.write_all(&a).unwrap();
        enc.flush().unwrap();
        enc.write_all(&b).unwrap();
        enc.finish().unwrap();
        assert_both_decoders(&flushed, &expect, "flush-interleaved");
        assert_ne!(
            flushed, reference,
            "a write-path mid-stream flush re-grids and must diverge (the documented rebase)"
        );
    }

    /// The error contract mirrors the read encoder's: a pledge the source
    /// does not match fails the first read (the whole source feeds in one
    /// step, so both mismatch directions surface there), and the source
    /// comes back with the error either way.
    #[test]
    fn owned_entry_pledge_mismatch_errors_the_first_read() {
        let data = textish(700 * 1024);
        for pledged in [data.len() as u64 - 1024, data.len() as u64 + 1024] {
            let options = || {
                EncoderOptions::new(Level::Fastest)
                    .workers(4)
                    .pledged_size(Some(pledged))
            };
            let mut enc = read::OwnedEncoder::with_options(data.clone().into(), options()).unwrap();
            let mut sink = vec![0u8; 256];
            // The read path crosses the io::Error boundary, so the check
            // matches the Display text the umbrella error carries (the
            // read encoder's own mismatch test runs the same shape).
            let err = crate::io::Read::read(&mut enc, &mut sink).unwrap_err();
            let msg = alloc::format!("{err}");
            assert!(
                msg.contains(&format!("pledged content size {pledged} does not match")),
                "{err}"
            );
            let (err, source) = enc.try_finish().unwrap_err();
            match err {
                crate::Error::PledgedSizeMismatch { pledged: p, .. } => assert_eq!(p, pledged),
                other => panic!("expected PledgedSizeMismatch, got {other:?}"),
            }
            assert_eq!(source.as_slice(), data);
        }
    }

    /// Finishing before the output drained refuses with `UnreadOutput` and
    /// hands the source back, mirroring the read encoder's contract.
    #[test]
    fn owned_entry_finish_requires_drained_output() {
        let data = textish(1024 * 1024 + 5);
        let mut enc = read::OwnedEncoder::new(data.clone().into(), Level::Fastest).unwrap();
        let mut sink = vec![0u8; 64];
        let n = enc.read(&mut sink).unwrap();
        assert!(n > 0);
        let (err, source) = enc.try_finish().unwrap_err();
        assert!(matches!(err, crate::Error::UnreadOutput { .. }));
        assert_eq!(source.as_slice(), data);
    }

    /// The degenerate sources: an empty frame closes over an empty source
    /// in every arm, and roundtrips.
    #[test]
    fn owned_entry_empty_source_roundtrips() {
        for source in [
            read::OwnedSource::from(Vec::new()),
            read::OwnedSource::Static(&[]),
        ] {
            let mut enc = read::OwnedEncoder::new(source, Level::Balanced).unwrap();
            let mut comp = Vec::new();
            enc.read_to_end(&mut comp).expect("empty read");
            let source = enc.finish().unwrap();
            assert!(source.as_slice().is_empty());
            assert_both_decoders(&comp, b"", "owned empty source");
        }
    }

    /// A flush makes the pending bytes visible early at the cost of a
    /// re-gridded job boundary; the reassembled stream must still decode.
    #[test]
    fn flush_interleaved_roundtrip() {
        let a = textish(2 * 1024 * 1024 + 5);
        let b = lcg(1024 * 1024);
        let mut sink = Vec::new();
        let mut enc =
            write::Encoder::with_options(&mut sink, EncoderOptions::new(Level::Fastest).workers(3))
                .unwrap();
        enc.write_all(&a).unwrap();
        enc.flush().unwrap();
        enc.write_all(&b).unwrap();
        enc.flush().unwrap();
        enc.write_all(&a).unwrap();
        enc.finish().unwrap();
        let mut expect = a.clone();
        expect.extend_from_slice(&b);
        expect.extend_from_slice(&a);
        assert_both_decoders(&sink, &expect, "flush-interleaved");
    }

    /// The read-side encoder drives the core through pump_from's small
    /// reads; the multithreaded bursts must stay transparent there.
    #[test]
    fn read_encoder_roundtrip() {
        let data = textish(3 * 1024 * 1024 + 9);
        for workers in [2u32, 4] {
            let mut enc = read::Encoder::with_options(
                data.as_slice(),
                EncoderOptions::new(Level::Fastest)
                    .checksum(true)
                    .workers(workers),
            )
            .unwrap();
            let mut comp = Vec::new();
            enc.read_to_end(&mut comp).unwrap();
            enc.finish().unwrap();
            assert_both_decoders(&comp, &data, &format!("read-side mt{workers}"));
        }
    }

    /// Raw-block levels fall back to the single-threaded core: the output
    /// must be byte-identical to a workers-less stream.
    #[test]
    fn uncompressed_level_falls_back_to_single() {
        let data = lcg(300 * 1024);
        let mt = encode_write(&data, 64 * 1024, Level::Uncompressed, 4, false, None);
        let st = encode_write(&data, 64 * 1024, Level::Uncompressed, 0, false, None);
        assert_eq!(mt, st);
    }

    /// The stream-MT cores resolve the plain-lattice balanced store verdict
    /// per frame (see `MtEncoderCore::frame_bal_head`): a textreal l9 frame
    /// parses the row twin wholesale, so its bytes are the bulk dispatch's
    /// own storage and cannot depend on the write cadence. The pin reads the
    /// same frame at three chunkings; an open stream takes the verdict from
    /// the span it streams before its head gate clears, which is stable
    /// across them.
    #[cfg(all(test, feature = "std"))]
    #[test]
    fn stream_mt_storage_verdict_is_cadence_free() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let Ok(data) = std::fs::read("../../bench/corpus/textreal.raw") else {
            std::println!("skipping: textreal.raw not present (bench corpus)");
            return;
        };
        let level = Level::Balanced;
        let reference = encode_write(&data, usize::MAX, level, 4, false, None);
        for chunk in [1024 * 1024, 7 * 1024 * 1024 + 512] {
            let frame = encode_write(&data, chunk, level, 4, false, None);
            assert_eq!(frame, reference, "chunk {chunk}");
        }
        assert_both_decoders(&reference, &data, "stream mt storage verdict");
    }

    /// The pledged stream keeps the bulk dispatch's storage on the class the
    /// substitution arms: a text l9 frame reads the same bytes through the
    /// stream-MT core as through the bulk-MT one (the record's pledged-equals-
    /// bulk contract), and the row twin reproduces the tiled text's chain
    /// parse there. The open stream diverges by its own grown strip.
    #[cfg(all(test, feature = "std"))]
    #[test]
    fn pledged_stream_mt_keeps_the_bulk_storage() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let Ok(data) = std::fs::read("../../bench/corpus/text.raw") else {
            std::println!("skipping: text.raw not present (bench corpus)");
            return;
        };
        let level = Level::Balanced;
        let opts = EncoderOptions::new(level)
            .workers(4)
            .checksum(false)
            .pledged_size(Some(data.len() as u64));
        let bulk = bulk::compress_with(&data, &opts).unwrap();
        let stream = encode_write(&data, usize::MAX, level, 4, false, Some(data.len() as u64));
        assert_eq!(stream, bulk, "the pledged stream left the bulk storage");
        assert_both_decoders(&stream, &data, "pledged stream mt storage");
    }

    /// The storage verdict is per frame and the pooled job state hands none
    /// of it across frames: a pledged text frame (the row verdict) sits
    /// between two pledged json frames (the chain verdict) and still reads
    /// its bulk twin's bytes, as do both chain frames. A row parse left in
    /// the pool would move the later chain frame, and a chain reset would
    /// move the row frame.
    #[cfg(all(test, feature = "std"))]
    #[test]
    fn pledged_stream_mt_storage_is_pooled_deterministic() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let (Ok(row), Ok(chain)) = (
            std::fs::read("../../bench/corpus/text.raw"),
            std::fs::read("../../bench/corpus/json.raw"),
        ) else {
            std::println!("skipping: text.raw/json.raw not present (bench corpus)");
            return;
        };
        let level = Level::Balanced;
        let pledged = |data: &[u8]| {
            let opts = EncoderOptions::new(level)
                .workers(4)
                .checksum(false)
                .pledged_size(Some(data.len() as u64));
            let bulk = bulk::compress_with(data, &opts).unwrap();
            let stream = encode_write(data, usize::MAX, level, 4, false, Some(data.len() as u64));
            (bulk, stream)
        };
        let (chain_bulk, chain_first) = pledged(&chain);
        let (row_bulk, row_stream) = pledged(&row);
        let (_, chain_last) = pledged(&chain);
        assert_eq!(row_stream, row_bulk, "the row frame after a chain frame");
        assert_eq!(chain_first, chain_bulk, "the first chain frame");
        assert_eq!(
            chain_last, chain_bulk,
            "the chain frame after the row frame"
        );
        assert_both_decoders(&row_stream, &row, "pooled row frame");
    }

    /// A stream that ends below the probe's size bar keeps the chain: the
    /// short pledged frame parses the bulk dispatch's bytes, whose verdict
    /// the declared length already holds on the chain.
    #[cfg(all(test, feature = "std"))]
    #[test]
    fn short_pledged_stream_mt_keeps_the_chain() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let Ok(data) = std::fs::read("../../bench/corpus/text.raw") else {
            std::println!("skipping: text.raw not present (bench corpus)");
            return;
        };
        let data = &data[..4 * 1024 * 1024];
        let level = Level::Balanced;
        let opts = EncoderOptions::new(level)
            .workers(4)
            .checksum(false)
            .pledged_size(Some(data.len() as u64));
        let bulk = bulk::compress_with(data, &opts).unwrap();
        let stream = encode_write(data, usize::MAX, level, 4, false, Some(data.len() as u64));
        assert_eq!(stream, bulk, "the short pledged stream left the chain");
        assert_both_decoders(&stream, data, "short pledged stream");
    }
}

#[cfg(feature = "std")]
#[test]
fn decoders_decode_libzstd_frames() {
    let data: Vec<u8> = (0..128 * 1024).map(|i| (i % 211) as u8).collect();
    let compressed = zstd::stream::encode_all(data.as_slice(), 3).unwrap();

    let mut out = Vec::new();
    crate::io::Read::read_to_end(
        &mut read::Decoder::new(compressed.as_slice()).unwrap(),
        &mut out,
    )
    .unwrap();
    assert_eq!(out, data);

    let mut sink = Vec::new();
    {
        let mut dec = write::Decoder::new(&mut sink).unwrap();
        dec.write_all(&compressed).unwrap();
        dec.flush().unwrap();
    }
    assert_eq!(sink, data);
}

/// Near-local vocabulary text (the shape the reach probe's shrunk domain
/// serves), sized above the probe's engagement floor.
#[cfg(test)]
fn near_local(len: usize) -> Vec<u8> {
    let words: [&[u8]; 13] = [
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

/// The balanced storage verdict's stream-core residue contract (R78): a
/// substituted frame skips the reach probe, and the pooled single-threaded
/// core carries `reach_choice` across frames by design — so the row frame
/// must re-declare Keep itself. Without it, a shrink-class frame ahead of
/// a wide one hands the row's successor a stale Shrink and collapses a
/// later chain frame's domain (the stream dump caught it as a skewed-cell
/// split). The pin: a narrow unpledged frame after [shrink, row] parses
/// exactly as it does after [row] alone.
#[cfg(all(test, feature = "std"))]
#[test]
fn balanced_row_frame_redeclares_reach_on_the_pooled_core() {
    let fixture = |rel: &str| match std::fs::read(rel) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::println!("skipping: {rel} not present (bench corpus)");
            None
        },
        Err(e) => panic!("failed to read fixture {rel}: {e}"),
    };
    // The corpus's own classes: json shrinks (the probe's calibration),
    // text takes the row twin, skewed stays a narrow chain frame.
    let Some(json) = fixture("../../bench/corpus/json.raw") else {
        return;
    };
    let Some(text) = fixture("../../bench/corpus/text.raw") else {
        return;
    };
    let Some(skewed) = fixture("../../bench/corpus/skewed.raw") else {
        return;
    };
    let level = Level::Balanced;
    let pledged = |data: &[u8]| {
        let mut enc = read::Encoder::with_options(
            data,
            EncoderOptions::new(level)
                .checksum(false)
                .pledged_size(Some(data.len() as u64)),
        )
        .unwrap();
        let mut out = Vec::new();
        crate::io::Read::read_to_end(&mut enc, &mut out).unwrap();
        enc.finish().unwrap();
        out
    };
    let open = |data: &[u8]| {
        let mut enc =
            read::Encoder::with_options(data, EncoderOptions::new(level).checksum(false)).unwrap();
        let mut out = Vec::new();
        crate::io::Read::read_to_end(&mut enc, &mut out).unwrap();
        enc.finish().unwrap();
        out
    };
    // The reference runs first, on a pool whose reach residue is the
    // default Keep: [row] then narrow-unpledged pins the narrow frame's
    // Keep-parse bytes. The probe sequence then runs [shrink, row] ahead
    // of the same narrow frame — the substituted frame must re-declare
    // Keep, or the shrink rides through it into the narrow parse.
    let _ = pledged(&text);
    let after_row = open(&skewed);
    let _ = pledged(&json);
    let _ = pledged(&text);
    let after_shrink_row = open(&skewed);
    assert_eq!(
        after_shrink_row, after_row,
        "a substituted frame must leave the pooled core's reach at Keep"
    );
}

/// Json-shaped records (a small user pool over near-local structure): the
/// shrink class of the reach probe (see `encoding::reach_probe`) — its far
/// chain candidates displace nearer repcode reuse, so the shrunk reach
/// parses the head cheaper.
#[cfg(all(test, feature = "std"))]
fn jsonish(len: usize) -> Vec<u8> {
    use std::format;
    let mut state = 42u64;
    let mut rnd = move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 33) as u32
    };
    let events = ["click", "view", "purchase", "error", "login"];
    let mut out = Vec::with_capacity(len);
    let mut id = 0u64;
    while out.len() < len {
        let user = rnd() % 5000;
        let payload = rnd() % 25;
        let score = rnd() % 1_000_000;
        let rec = format!(
            "{{\"id\":{},\"user\":\"user_{}\",\"event\":\"{}\",\"ts\":{},\"payload\":\"{}\",\"\
             score\":{}.{:06}}}\n",
            id,
            user,
            events[(rnd() % 5) as usize],
            1700000000 + id,
            "x".repeat(payload as usize),
            score / 1_000_000,
            score % 1_000_000
        );
        out.extend_from_slice(rec.as_bytes());
        id += 1;
    }
    out
}

/// The reach probe (see `encoding::reach_probe`): a pledged Balanced stream
/// above the engagement floor runs the whole staging path — probe parse,
/// reach decision, head replay — and must stay a valid, deterministic
/// frame whichever way the decision lands.
#[test]
fn reach_probe_stream_roundtrips() {
    let _mem = heavy_mem(HeavyMem::Mid);
    let len = encoding::reach_probe::PROBE_MIN_FRAME as usize + 123 * 1024;
    let data = near_local(len);
    // The mt leg needs the std-gated worker paths.
    #[cfg(feature = "std")]
    let legs = [(1, "st"), (4, "mt")];
    #[cfg(not(feature = "std"))]
    let legs = [(1, "st")];
    for (workers, label) in legs {
        let options = || {
            EncoderOptions::new(Level::Balanced)
                .pledged_size(Some(len as u64))
                .workers(workers)
        };
        let encode = || {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(&mut sink, options()).unwrap();
            // Odd chunk sizes cross the probe's staging window and the
            // block boundaries in every alignment.
            write_in_chunks(&data, 333 * 1024 + 7, &mut enc);
            enc.finish().unwrap();
            sink
        };
        let a = encode();
        let b = encode();
        assert_eq!(a, b, "{label}: stream must be deterministic");
        assert_eq!(bulk::decompress(&a, len).unwrap(), data, "{label}");
        #[cfg(feature = "std")]
        {
            let mut decoded = Vec::new();
            zstd::stream::copy_decode(a.as_slice(), &mut decoded).unwrap();
            assert_eq!(decoded, data, "{label}: libzstd must decode");
        }
    }
    // Unpledged and unflushed: the open gate fires at PROBE_MIN_FRAME
    // streamed bytes and the verdicts run, so the stream must roundtrip
    // whichever way they land; an explicit flush mid-head cancels the
    // pending gate the same way.
    let mut sink = Vec::new();
    let mut enc =
        write::Encoder::with_options(&mut sink, EncoderOptions::new(Level::Balanced)).unwrap();
    write_in_chunks(&data, 128 * 1024, &mut enc);
    enc.finish().unwrap();
    assert_eq!(bulk::decompress(&sink, len).unwrap(), data);
    let mut sink = Vec::new();
    let mut enc = write::Encoder::with_options(
        &mut sink,
        EncoderOptions::new(Level::Balanced).pledged_size(Some(len as u64)),
    )
    .unwrap();
    enc.write_all(&data[..1024 * 1024]).unwrap();
    enc.flush().unwrap();
    write_in_chunks(&data[1024 * 1024..], 512 * 1024, &mut enc);
    enc.finish().unwrap();
    assert_eq!(bulk::decompress(&sink, len).unwrap(), data);
}

/// The balanced row's head verdicts on the open single-threaded stream
/// core (see `encoding::reach_probe`): a hint-less stream holds its
/// staged blocks until the probe's minimum frame has streamed, then
/// resolves both verdicts over the staged head. The frame bytes stay a
/// pure function of the input whichever way the verdicts land, however
/// the writes are chunked across the gate.
#[test]
fn open_balanced_head_verdicts_are_chunk_independent() {
    let gate = encoding::reach_probe::PROBE_MIN_FRAME as usize;
    let data = near_local(gate + 1024 * 1024);
    let mut sink = Vec::new();
    let mut enc = write::Encoder::new(&mut sink, Level::Balanced).unwrap();
    enc.write_all(&data).unwrap();
    enc.finish().unwrap();
    let reference = sink;
    for chunk in [64 * 1024, 333 * 1024 + 7, 3 * 1024 * 1024] {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::new(&mut sink, Level::Balanced).unwrap();
        write_in_chunks(&data, chunk, &mut enc);
        enc.finish().unwrap();
        assert_eq!(sink, reference, "chunk {chunk}");
    }
    assert_eq!(bulk::decompress(&reference, data.len()).unwrap(), data);
}

/// A stream ending below the open gate keeps the stock bytes: the gate
/// deferred the whole frame's emissions to finish, and the closing shape
/// must still match the one-shot's, both the exact block grid's empty
/// closing block and the ragged tail's partial last block.
#[test]
fn open_balanced_finish_before_gate_keeps_stock_bytes() {
    let mib = 1024 * 1024;
    for len in [4 * mib, 4 * mib + 123 * 1024] {
        let data = near_local(len);
        let stock = encoding::compress_to_vec(data.as_slice(), Level::Balanced);
        let mut sink = Vec::new();
        let mut enc = write::Encoder::new(&mut sink, Level::Balanced).unwrap();
        write_in_chunks(&data, 128 * 1024, &mut enc);
        enc.finish().unwrap();
        assert_eq!(sink, stock, "len {len}");
    }
}

/// A flush before the open gate cancels both verdicts: the staged prefix
/// drains at the stock reach and the frame keeps the one-shot stock
/// bytes. The fixture's narrow alphabet skips the pre-split detector, so
/// a flush landing on the block grid keeps the stock block grid. Unflushed
/// past the gate, the verdicts move the frame off the stock bytes, which
/// is the pin that the flush is what kept them.
#[cfg(all(test, feature = "std"))]
#[test]
fn open_balanced_flush_before_gate_keeps_stock_bytes() {
    let gate = encoding::reach_probe::PROBE_MIN_FRAME as usize;
    let data = jsonish(gate + 123 * 1024);
    let stock = encoding::compress_to_vec(data.as_slice(), Level::Balanced);
    let mib = 1024 * 1024;
    let mut sink = Vec::new();
    let mut enc = write::Encoder::new(&mut sink, Level::Balanced).unwrap();
    write_in_chunks(&data[..4 * mib], 128 * 1024, &mut enc);
    enc.flush().unwrap();
    write_in_chunks(&data[4 * mib..], 333 * 1024 + 7, &mut enc);
    enc.finish().unwrap();
    assert_eq!(sink, stock);
    let mut sink = Vec::new();
    let mut enc = write::Encoder::new(&mut sink, Level::Balanced).unwrap();
    write_in_chunks(&data, 333 * 1024 + 7, &mut enc);
    enc.finish().unwrap();
    assert_ne!(sink, stock, "the armed frame must leave the stock bytes");
    assert_eq!(bulk::decompress(&sink, data.len()).unwrap(), data);
}

/// The armed open frame's pooled-core residue contract: the probe's
/// verdict must not carry onto a later frame on the pooled
/// single-threaded core — a Shrink off an armed open frame would collapse
/// a later best-tier frame's tree domain (the shrink-residue class), and
/// a verdict leaking onto a later open stream is the dump-stream
/// nondeterminism class. A spawned thread's fresh pool is the reference.
#[cfg(all(test, feature = "std"))]
#[test]
fn open_balanced_armed_frame_leaves_no_residue_on_the_pooled_core() {
    let gate = encoding::reach_probe::PROBE_MIN_FRAME as usize;
    let shrink = jsonish(gate + 512 * 1024);
    let open = |data: &[u8], level: Level| {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::new(&mut sink, level).unwrap();
        write_in_chunks(data, 256 * 1024, &mut enc);
        enc.finish().unwrap();
        sink
    };
    // The armed frame: the gate fired and the probe moved the frame off
    // the stock parse (the shrink class).
    let armed = open(&shrink, Level::Balanced);
    let stock = encoding::compress_to_vec(shrink.as_slice(), Level::Balanced);
    assert_ne!(armed, stock);
    // The core sat in the thread-local pool at the closure's drop. The
    // later best-tier frame must parse exactly as a fresh core's, and so
    // must a later open balanced frame on the same pooled core.
    let best = jsonish(512 * 1024 + 123);
    let pooled_best = open(&best, Level::Best);
    let fresh_best = std::thread::spawn(move || open(&best, Level::Best))
        .join()
        .unwrap();
    assert_eq!(
        pooled_best, fresh_best,
        "a best-tier frame after an armed frame"
    );
    let again = open(&shrink, Level::Balanced);
    let fresh_again = std::thread::spawn(move || open(&shrink, Level::Balanced))
        .join()
        .unwrap();
    assert_eq!(again, fresh_again, "an open frame after an armed frame");
    assert_eq!(again, armed);
}

/// The far-alive unpledged stream's strip floor (the chain row's
/// `strip_fill_floor` in the match generator): a hinted l9 stream keeps
/// its whole-window job strips while the strip's chain grid fill covers
/// only the reach tail, so the beyond-reach grid positions the fill skips
/// must stay unobservable through the worker-state pool — the second
/// in-process encode runs on pooled drivers whose links still hold the
/// first encode's below-floor slots, and the origin advance must kill
/// them there exactly as it does within one frame. The fixture keeps the
/// far class alive (a wide-alphabet head that parses, unit twins at a
/// 5 MiB lag, beyond the chain row's 4 MiB reach and inside the row
/// twin's 16 MiB): the far-dead frame's cap follows the storage its jobs
/// parse, so it keeps those twins and lands within a small delta of the
/// alive frame. A second fixture places its twins past the row reach (a
/// 17 MiB lag, inside the whole-window strip) and the dead frame must
/// lose them. Together the two legs pin that the floor left the LDM
/// ingestion whole and that the cap still stations the storage's reach.
#[cfg(all(test, feature = "std"))]
#[test]
fn far_alive_strip_floor_pool_sequence_roundtrips() {
    let _mem = heavy_mem(HeavyMem::CapScale);
    let mib = 1024 * 1024;
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut random = |len: usize| (0..len).map(|_| (rand() & 0xff) as u8).collect::<Vec<_>>();
    // A wide-alphabet random span tiled once per phase entry: the bytes
    // at each phase's 4 KiB offsets carry the XOR, so copies whose phases
    // agree stay real twins for the far-repeat screen's strided samples
    // while no two copies are byte-exact.
    let tiled = |unit: &[u8], phases: &[usize]| {
        let mut out = Vec::with_capacity(phases.len() * unit.len());
        for &phase in phases {
            for (i, &b) in unit.iter().enumerate() {
                out.push(if i % 4096 == phase % 4096 {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        out
    };
    // Head: four mutated copies of a 256 KiB span (a wide alphabet the
    // storage verdict and the head screen read), then five mutated copies
    // of a 5 MiB unit (the beyond-chain-reach twin class); its first and
    // last copies share a mutation phase, so the far-repeat screen's
    // strided samples read their 20 MiB lag and keep the class alive.
    let head = tiled(&random(256 * 1024), &[0, 1024, 2048, 3072]);
    let inside = [
        head.clone(),
        tiled(&random(5 * mib), &[0, 1024, 2048, 3072, 0]),
    ]
    .concat();
    // The same head, then two copies of a 17 MiB unit sharing a phase:
    // past the row twin's 16 MiB reach and inside the whole-window strip.
    let beyond = [head, tiled(&random(17 * mib), &[0, 0])].concat();
    let encode = |data: &[u8], ldm: crate::LdmMode, workers: u32| {
        let shape = crate::InputShape {
            len: Some(data.len() as u64),
            window_log: None,
        };
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(
            &mut sink,
            EncoderOptions::new(Level::from_zstd(9))
                .workers(workers)
                .with_input_shape(shape)
                .long_distance_matching(ldm),
        )
        .unwrap();
        write_in_chunks(data, 128 * 1024, &mut enc);
        enc.finish().unwrap();
        sink
    };
    // The 26 MiB stream grids into 14 MiB Growing jobs at 16 workers, so
    // the tail job's strip spans ~14 MiB — well past the 4 MiB reach the
    // floor rests on, and the finish tail's shared-prefix build runs the
    // floored continuation fills on the same frame.
    let alive = encode(&inside, crate::LdmMode::Auto, 16);
    let pooled = encode(&inside, crate::LdmMode::Auto, 16);
    assert_eq!(
        alive, pooled,
        "the pooled second encode must repeat the bytes"
    );
    assert_eq!(bulk::decompress(&alive, inside.len()).unwrap(), inside);
    #[cfg(feature = "std")]
    {
        let mut decoded = Vec::new();
        zstd::stream::copy_decode(alive.as_slice(), &mut decoded).unwrap();
        assert_eq!(
            decoded, inside,
            "libzstd must decode the floored-strip frame"
        );
    }
    let dead = encode(&inside, crate::LdmMode::Disable, 16);
    assert_eq!(bulk::decompress(&dead, inside.len()).unwrap(), inside);
    assert!(
        dead.len() <= alive.len() + inside.len() / 1024,
        "the far-dead frame must keep the in-reach twins: {} vs {}",
        dead.len(),
        alive.len()
    );
    // Job zero spans the whole beyond frame at two workers, so the
    // far-repeat screen reads both copies and keeps the class alive.
    let alive_far = encode(&beyond, crate::LdmMode::Auto, 2);
    let dead_far = encode(&beyond, crate::LdmMode::Disable, 2);
    assert_eq!(bulk::decompress(&alive_far, beyond.len()).unwrap(), beyond);
    assert_eq!(bulk::decompress(&dead_far, beyond.len()).unwrap(), beyond);
    assert!(
        dead_far.len() > alive_far.len() + beyond.len() / 16,
        "the far-dead frame must lose the past-reach twins: {} vs {}",
        dead_far.len(),
        alive_far.len()
    );
}

/// Single-threaded streaming dictionary shape (R50): the unpledged dict
/// stream keeps the unknown-length row like libzstd's CONTENTSIZE_UNKNOWN
/// (see the test).
#[cfg(feature = "std")]
mod st_dict {
    use super::*;

    /// An unpledged dictionary stream keeps the unknown-length shape
    /// (libzstd's CONTENTSIZE_UNKNOWN — the mt core folds the same way):
    /// the src+dict window clamp must not engage, so a payload spanning
    /// far past the dictionary keeps the row's full window. The old
    /// `unwrap_or(0) + dict_len` fold clamped such streams to a
    /// dict-sized window, blinding the parse to any repeat beyond it.
    #[test]
    fn unpledged_dict_stream_keeps_full_window() {
        use crate::io::Read as _;

        let Ok(raw) = std::fs::read("./dict_tests/dictionary") else {
            return;
        };
        // A 256 KiB unit, a 256 KiB gap, the unit's twin (a 512 KiB match
        // distance — far past the ~51 KiB dictionary, well inside the best
        // row's 4 MiB tree domain), then a fresh tail.
        let unit = mt::textish(256 * 1024);
        let mut data = unit.clone();
        data.extend(mt::textish(256 * 1024));
        data.extend_from_slice(&unit);
        data.extend(mt::textish(64 * 1024));
        // Best (btlazy2): the tree row never arms the dict-row knobs, so the
        // frame isolates the window shape — the folded form clamps the tree's
        // search domain to the dict size and loses the repeat outright.
        let unpledged = |data: &[u8]| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Best).dictionary(&raw),
            )
            .unwrap();
            write_in_chunks(data, 100 * 1024, &mut enc);
            enc.finish().unwrap();
            sink
        };
        let frame = unpledged(&data);
        let mut decoder = read::Decoder::with_options(
            frame.as_slice(),
            crate::DecoderOptions::new().dictionary(&raw),
        )
        .unwrap();
        let mut back = Vec::new();
        decoder.read_to_end(&mut back).unwrap();
        assert_eq!(back, data);
        let mut zd = zstd::bulk::Decompressor::with_dictionary(&raw).unwrap();
        assert_eq!(zd.decompress(&frame, data.len()).unwrap(), data);
        // The full-window verdict: replace the twin with its reversal (same
        // vocabulary and entropy, no positional twin) and the frame must grow
        // by roughly the twin's compressed size — a dict-clamped window
        // cannot see the 512 KiB repeat, so both variants would compress the
        // tail identically.
        let mut blinded = data.clone();
        let reversed: Vec<u8> = unit.iter().rev().copied().collect();
        blinded[512 * 1024..768 * 1024].copy_from_slice(&reversed);
        let control = unpledged(&blinded);
        assert!(
            frame.len() + 16 * 1024 < control.len(),
            "repeat frame {} vs control {}",
            frame.len(),
            control.len()
        );
    }
}

/// Multithreaded dictionary streaming: job zero seeds from the dictionary
/// on the burst path (both grids), the frames decode through our decoder
/// and libzstd with the same dictionary, and a pledged dict stream is
/// byte-identical to the bulk dict frame at the same worker count (the
/// same parity the plain mt frames keep).
#[cfg(feature = "std")]
mod mt_dict {
    use super::*;
    use crate::{
        io::Read as _,
        tests::mem_gate::{HeavyMem, heavy_mem},
    };

    fn dict_fixture() -> Option<(Vec<u8>, Vec<u8>)> {
        let raw = std::fs::read("./dict_tests/dictionary").ok()?;
        let content = encoding::dictionary::EncDictionary::parse(&raw)
            .ok()?
            .content;
        let mut data = content.clone();
        data.extend_from_slice(&content);
        data.extend(mt::textish((2 << 20) + 100 * 1024 - data.len()));
        Some((raw, data))
    }

    fn decode_with_dict(frame: &[u8], dict: &[u8]) -> Vec<u8> {
        let mut decoder =
            read::Decoder::with_options(frame, crate::DecoderOptions::new().dictionary(dict))
                .unwrap();
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn roundtrips_and_interops() {
        let Some((raw, data)) = dict_fixture() else {
            return;
        };
        for workers in [2u32, 4, 8] {
            for (level, chunk) in [(Level::Fastest, 64 * 1024), (Level::Balanced, 300 * 1024)] {
                let mut sink = Vec::new();
                let mut enc = write::Encoder::with_options(
                    &mut sink,
                    EncoderOptions::new(level)
                        .workers(workers)
                        .dictionary(&raw)
                        .pledged_size(Some(data.len() as u64)),
                )
                .unwrap();
                for piece in data.chunks(chunk) {
                    enc.write_all(piece).unwrap();
                }
                enc.finish().unwrap();
                assert_eq!(decode_with_dict(&sink, &raw), data, "{level:?} w{workers}");
                let mut zd = zstd::bulk::Decompressor::with_dictionary(&raw).unwrap();
                assert_eq!(
                    zd.decompress(&sink, data.len()).unwrap(),
                    data,
                    "{level:?} w{workers} libzstd"
                );
            }
        }
        // Unpledged (the growing grid), odd write sizes: chunking must not
        // move the bytes either.
        let mut a = Vec::new();
        let mut b = Vec::new();
        for (sink, chunk) in [(&mut a, 777 * 103), (&mut b, 3 << 20)] {
            let mut enc = write::Encoder::with_options(
                sink,
                EncoderOptions::new(Level::Fast).workers(4).dictionary(&raw),
            )
            .unwrap();
            for piece in data.chunks(chunk) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
        }
        assert_eq!(a, b);
        assert_eq!(decode_with_dict(&a, &raw), data);
    }

    /// Far-class payload (dll-shaped, R54's capture fixture): a 256 KiB
    /// head drawn from a pool of 96 random 64-byte blocks — the 8-gram
    /// repeats pass the capture head screen (whose odd stride defeats any
    /// single-period tiling), and its twin mass stays under the far
    /// screen's bar inside the 1 MiB near span — then 3 MiB random units
    /// tiled: the unit period sits past the fast rows' stock window and
    /// past the screen's near span (the far class the W26 widening pays
    /// for) and inside the chain reach, with an 8-byte motif every 2 KiB
    /// keeping blocks matchable for the incompressibility gate.
    fn far_class_payload(len: usize) -> Vec<u8> {
        const MIB: usize = 1024 * 1024;
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut blocks = Vec::new();
        for _ in 0..96 {
            blocks.push((0..64).map(|_| (rand() & 0xff) as u8).collect::<Vec<u8>>());
        }
        let mut unit: Vec<u8> = (0..3 * MIB).map(|_| (rand() & 0xff) as u8).collect();
        let word: [u8; 8] = core::array::from_fn(|_| (rand() & 0xff) as u8);
        let mut i = 0;
        while i + 64 <= unit.len() {
            for k in 0..8 {
                unit[i + k * 8..i + k * 8 + 8].copy_from_slice(&word);
            }
            i += 2048;
        }
        let mut data = Vec::with_capacity(len);
        let mut pick = 0xdead_beef_cafeu64;
        while data.len() < 256 * 1024 {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            data.extend_from_slice(&blocks[(pick >> 33) as usize % 96]);
        }
        while data.len() < len {
            let take = unit.len().min(len - data.len());
            data.extend_from_slice(&unit[..take]);
        }
        data
    }

    fn dict_stream(data: &[u8], chunk: usize, opts: &EncoderOptions) -> Vec<u8> {
        let mut sink = Vec::new();
        let mut enc = write::Encoder::with_options(&mut sink, opts.clone()).unwrap();
        for piece in data.chunks(chunk) {
            enc.write_all(piece).unwrap();
        }
        enc.finish().unwrap();
        sink
    }

    /// The capture classes on dictionary frames (R54): a far-class payload
    /// with a dictionary arms the chain rows' mid-size capture and the
    /// fast rows' screened capture exactly as a plain frame does — the
    /// schedules are pure functions of the source bytes the jobs>0 strips
    /// borrow, the dict seed staying inside job zero's owned window. The
    /// armed frame must be worker-count-independent (the pinned grids),
    /// a pledged dict stream must stay byte-identical to the bulk dict
    /// frame on the armed bands, and every cell roundtrips through both
    /// decoders with the dictionary.
    #[test]
    fn dict_mt_capture_classes() {
        let Some((raw, _)) = dict_fixture() else {
            return;
        };
        let data = far_class_payload(32 * 1024 * 1024);
        for level in [Level::Balanced, Level::Fast] {
            let bulk_of = |workers: u32| {
                bulk::compress_with(
                    &data,
                    &EncoderOptions::new(level).workers(workers).dictionary(&raw),
                )
                .unwrap()
            };
            let mt4 = bulk_of(4);
            assert_eq!(mt4, bulk_of(8), "{level:?}: the pinned capture grid");
            assert_eq!(mt4, bulk_of(16), "{level:?}: the pinned capture grid");
            // The far class survived the job split. The fast row is where
            // the widening pays outright: the 3 MiB-period twins sit past
            // its stock window, so the ST dict frame carries them not at
            // all — an armed mt frame must beat it by the units' whole
            // cost (a silently un-armed mt would sit at the ST size plus
            // job boundaries). The chain row's ST twin already carries
            // the far class frame-continuously through its own LDM, so
            // the capture's contract there is the job-split parity: mt
            // stays inside the ordinary boundary cost of st.
            let st =
                bulk::compress_with(&data, &EncoderOptions::new(level).dictionary(&raw)).unwrap();
            if level == Level::Fast {
                assert!(
                    mt4.len() < st.len() * 3 / 4,
                    "{level:?}: armed mt {} vs stock-window st {}",
                    mt4.len(),
                    st.len()
                );
            } else {
                assert!(
                    mt4.len() <= st.len() + st.len() / 50,
                    "{level:?}: armed mt {} vs st {}",
                    mt4.len(),
                    st.len()
                );
            }
            // Pledged stream parity on the armed band.
            for workers in [2u32, 4, 8] {
                let stream = dict_stream(
                    &data,
                    1024 * 1024,
                    &EncoderOptions::new(level)
                        .workers(workers)
                        .dictionary(&raw)
                        .pledged_size(Some(data.len() as u64)),
                );
                assert_eq!(
                    stream, mt4,
                    "{level:?} w{workers}: pledged stream vs bulk on the armed band"
                );
            }
            assert_eq!(decode_with_dict(&mt4, &raw), data, "{level:?}");
            let mut zd = zstd::bulk::Decompressor::with_dictionary(&raw).unwrap();
            assert_eq!(
                zd.decompress(&mt4, data.len()).unwrap(),
                data,
                "{level:?} libzstd"
            );
        }
    }

    /// The unpledged dict stream on the armed classes stays a pure function
    /// of the input (the open fast-row capture's lattice and the growing
    /// grid's finish tail share the strip-fill schedule), and a far-dead
    /// dict payload (random — both far screens reject) keeps the same
    /// property with the screens armed.
    #[test]
    fn dict_stream_capture_write_independent() {
        let Some((raw, _)) = dict_fixture() else {
            return;
        };
        let cells: [(&str, Level, Vec<u8>); 3] = [
            ("far/fast", Level::Fast, far_class_payload(32 * 1024 * 1024)),
            (
                "far/balanced",
                Level::Balanced,
                far_class_payload(32 * 1024 * 1024),
            ),
            ("dead/balanced", Level::Balanced, {
                let mut state = 0x0db1_a5eed_u64;
                (0..32 * 1024 * 1024)
                    .map(|_| {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        (state & 0xff) as u8
                    })
                    .collect()
            }),
        ];
        for (name, level, data) in cells {
            let reference = dict_stream(
                &data,
                usize::MAX,
                &EncoderOptions::new(level).workers(4).dictionary(&raw),
            );
            for chunk in [64 * 1024, 333 * 1024, 3 * 1024 * 1024] {
                assert_eq!(
                    dict_stream(
                        &data,
                        chunk,
                        &EncoderOptions::new(level).workers(4).dictionary(&raw),
                    ),
                    reference,
                    "{name}: chunk {chunk}"
                );
            }
            assert_eq!(decode_with_dict(&reference, &raw), data, "{name}");
        }
    }

    /// The capture engagement's header re-serialization must keep a
    /// suppressed dict id suppressed (R56): the armed fast-row header is
    /// the frame's own header — `include_dictid(false)` holds on the
    /// engagement path, not only the construction-time one.
    #[test]
    fn dict_mt_capture_keeps_suppressed_dictid() {
        let Some((raw, _)) = dict_fixture() else {
            return;
        };
        let data = far_class_payload(32 * 1024 * 1024);
        // The engaged band and fixture of `dict_mt_capture_classes`'s Fast
        // cell, with the header id suppressed: the frame must carry no
        // Dictionary_ID (the bulk entry demotes to ST here; the stream MT
        // core is the suppressed dict frame's only mt form).
        let stream = dict_stream(
            &data,
            1024 * 1024,
            &EncoderOptions::new(Level::Fast)
                .workers(4)
                .dictionary(&raw)
                .pledged_size(Some(data.len() as u64))
                .include_dictid(false),
        );
        assert_eq!(
            zstd::zstd_safe::get_dict_id_from_frame(&stream),
            None,
            "the engaged header re-stamped the suppressed dict id"
        );
        assert_eq!(decode_with_dict(&stream, &raw), data);
    }

    #[test]
    fn pledged_stream_matches_bulk_dict_mt() {
        let Some((raw, data)) = dict_fixture() else {
            return;
        };
        for (workers, checksum) in [(2u32, true), (4, false)] {
            let opts = || {
                EncoderOptions::new(Level::Balanced)
                    .workers(workers)
                    .checksum(checksum)
                    .dictionary(&raw)
                    .pledged_size(Some(data.len() as u64))
            };
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(&mut sink, opts()).unwrap();
            for piece in data.chunks(1024 * 1024) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            let bulk = bulk::compress_with(&data, &opts()).unwrap();
            assert_eq!(sink, bulk, "workers {workers} checksum {checksum}");
        }
    }

    /// The dictionary frames' pooled residue dimension: the mt stream core
    /// returns its worker states and the thread's accumulate buffers to
    /// pools a prior dict frame filled, so a dict stream encoded after
    /// another one on the same thread must keep the fresh frame's bytes —
    /// the dict seed and the plain (dict-less) burn both leave state
    /// behind, and neither may shape the next frame. In-process sequence,
    /// per the pooling invariants (a fresh-process artifact cannot see it).
    #[test]
    fn dict_mt_pooled_reuse_is_output_neutral() {
        let Some((raw, data)) = dict_fixture() else {
            return;
        };
        let plain = mt::textish(data.len());
        let opts = |dict: bool| {
            let mut o = EncoderOptions::new(Level::Balanced)
                .workers(4)
                .checksum(false)
                .pledged_size(Some(data.len() as u64));
            if dict {
                o = o.dictionary(&raw);
            }
            o
        };
        let encode = |data: &[u8], dict: bool| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(&mut sink, opts(dict)).unwrap();
            for piece in data.chunks(700 * 1024) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        let fresh = encode(&data, true);
        // A dict frame, then a plain frame, then the dict frame again: the
        // pool saw both shapes between the two runs of the same payload.
        let _ = encode(&plain, false);
        assert_eq!(
            encode(&data, true),
            fresh,
            "a plain burn must not shape the pooled dict frame"
        );
        let _ = encode(&data, true);
        assert_eq!(
            encode(&data, true),
            fresh,
            "a dict burn must not shape the pooled dict frame"
        );
        assert_eq!(decode_with_dict(&fresh, &raw), data);
    }

    /// The deep rows' windowed-LDM class (R88, `mt::deep_ldm_band`): a
    /// pledged Best-tier frame whose far repeats sit beyond the tree
    /// domain engages the windowed schedule at its first post, and the
    /// pledged stream keeps matching the bulk frame byte for byte — the
    /// pinned grid, the window-wide job views and the per-job cold LDM
    /// fill are the same schedule on both sides whatever the write
    /// chunking and the worker count.
    #[test]
    fn deep_rows_windowed_ldm_pledged_stream_matches_bulk() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        let total = 17 * MIB + 123 * 1024;
        let unit_len = 5 * MIB;
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut unit: Vec<u8> = (0..unit_len).map(|_| (rand() & 0xff) as u8).collect();
        let head_len = 256 * 1024;
        let blocks: Vec<Vec<u8>> = (0..96)
            .map(|_| (0..64).map(|_| (rand() & 0xff) as u8).collect())
            .collect();
        let mut pick = 0xdead_beef_cafeu64;
        let mut i = 0;
        while i + 64 <= head_len {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            let block = &blocks[(pick >> 33) as usize % 96];
            unit[i..i + 64].copy_from_slice(block);
            i += 64;
        }
        let mut data = Vec::with_capacity(total);
        for copy in 0..u32::MAX {
            if data.len() >= total {
                break;
            }
            let take = unit.len().min(total - data.len());
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..take].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        for (workers, chunk) in [(2u32, usize::MAX), (4, 1024 * 1024), (4, 7 * 1024)] {
            let opts = || {
                EncoderOptions::new(Level::Best)
                    .workers(workers)
                    .checksum(true)
                    .pledged_size(Some(data.len() as u64))
            };
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(&mut sink, opts()).unwrap();
            for piece in data.chunks(chunk) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            let bulk = bulk::compress_with(&data, &opts()).unwrap();
            assert_eq!(sink, bulk, "workers {workers} chunk {chunk}");
            let back = bulk::decompress_with(&sink, 0, &crate::DecoderOptions::new()).unwrap();
            assert_eq!(back, data, "workers {workers} chunk {chunk}");
        }
    }

    /// The deep rows' windowed-LDM class on the open stream (the unpledged
    /// twin of the test above): the staging span's length evidence arms the
    /// class once the stream proves itself mid-size-class, and the
    /// engagement re-grids the frame onto the pinned bulk lattice from
    /// offset zero, so the armed bytes are identical across worker counts
    /// and write chunkings (the growing grid's epochs were worker-keyed).
    /// A stream that ends below the span never arms: its bytes stay the
    /// stock growing-grid model whatever the switch says.
    #[test]
    fn deep_rows_windowed_ldm_open_stream_arms_at_the_staging_span() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let _switch = DEEP_BAND_SWITCH.lock().unwrap();
        // The deep-band far fixture itself (R88's inline form: the same
        // bytes DEEP_BAND_FAR generates).
        let data = &DEEP_BAND_FAR[..];
        let encode = |data: &[u8], workers: u32, chunk: usize| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Best)
                    .workers(workers)
                    .checksum(true),
            )
            .unwrap();
            for piece in data.chunks(chunk) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        // The armed frame is worker- and chunking-independent.
        let armed = encode(data, 2, usize::MAX);
        for (workers, chunk) in [(4u32, 1024 * 1024), (4, 7 * 1024), (8, 256 * 1024)] {
            assert_eq!(
                encode(data, workers, chunk),
                armed,
                "workers {workers} chunk {chunk}"
            );
        }
        let back = bulk::decompress_with(&armed, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, data, "armed open deep band");
        // The stock growing-grid model is the reference the class must
        // beat on this fixture (its tiled unit keeps a paying far class
        // while the per-job LDM restarts cost the stock row).
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(false);
        let stock = encode(data, 4, 1024 * 1024);
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(true);
        assert_ne!(
            stock, armed,
            "the open arm must move the armed cells' bytes"
        );
        assert!(
            armed.len() < stock.len(),
            "the far class must pay: armed {} vs stock {}",
            armed.len(),
            stock.len()
        );
        // Below the staging span the class never arms: the short stream's
        // bytes are the stock model with the arm on or off, including a
        // length that lands exactly on the growing grid's first epoch
        // boundary (the cancel's posting catch-up keeps the stock
        // close-through-the-empty-block shape) and one inside a job.
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(false);
        let stock_boundary = encode(&data[..16 * MIB], 4, 1024 * 1024);
        let stock_mid = encode(&data[..15 * MIB], 4, 1024 * 1024);
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(true);
        let armed_boundary = encode(&data[..16 * MIB], 4, 1024 * 1024);
        let armed_mid = encode(&data[..15 * MIB], 4, 1024 * 1024);
        assert_eq!(
            armed_boundary, stock_boundary,
            "a stream below the staging span never arms (epoch boundary)"
        );
        assert_eq!(
            armed_mid, stock_mid,
            "a stream below the staging span never arms (mid-job)"
        );
        let back =
            bulk::decompress_with(&armed_boundary, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, &data[..16 * MIB], "below-span open deep band");
    }

    /// The open dense-binary deep feed: a dense-long head (1 KiB
    /// pseudo-random blocks cycled) arms the serial LDM feed on the open
    /// stream and the frame stays worker- and chunking-independent, with
    /// the pooled source and the read pump agreeing.
    #[test]
    fn dense_binary_open_deep_band_feed_is_worker_and_chunk_independent() {
        const MIB: usize = 1024 * 1024;
        let _switch = DEEP_BAND_SWITCH.lock().unwrap();
        let _mem = heavy_mem(HeavyMem::Mid);
        let mut blocks = Vec::new();
        let mut state = 0x243f_6a88_85a3_08d3u64;
        for _ in 0..8 {
            let mut block = Vec::with_capacity(1024);
            while block.len() < 1024 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                block.extend_from_slice(&state.to_le_bytes());
            }
            blocks.push(block);
        }
        let mut head = Vec::with_capacity(MIB);
        let mut pick = 0xdead_beef_cafeu64;
        while head.len() < MIB {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            head.extend_from_slice(&blocks[(pick >> 33) as usize % blocks.len()]);
        }
        let data: Vec<u8> = head.iter().copied().cycle().take(34 * MIB).collect();
        let encode = |workers: u32, chunk: usize| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Best)
                    .workers(workers)
                    .checksum(true),
            )
            .unwrap();
            for piece in data.chunks(chunk) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        let armed = encode(2, usize::MAX);
        for (workers, chunk) in [(4u32, MIB), (4, 7 * 1024), (8, 256 * 1024)] {
            assert_eq!(
                encode(workers, chunk),
                armed,
                "workers {workers} chunk {chunk}"
            );
        }
        let back = bulk::decompress_with(&armed, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, data, "open dense-binary deep feed roundtrip");
        let options = || EncoderOptions::new(Level::Best).workers(4).checksum(false);
        let (owned, reference) = owned_vs_read_frame(&data, data.clone().into(), options);
        assert_eq!(owned, reference, "owned feed diverged on the deep feed");
        let back = bulk::decompress(&owned, 0).unwrap();
        assert_eq!(back, data, "owned deep-feed roundtrip");
    }

    /// The owned frame and the read-pump reference over the same bytes at
    /// the same options: the armed-band parity tests' pair.
    fn owned_vs_read_frame(
        data: &[u8],
        source: read::OwnedSource,
        options: impl Fn() -> EncoderOptions,
    ) -> (Vec<u8>, Vec<u8>) {
        (
            mt::owned_frame(source, options()),
            mt::read_frame(data, options()),
        )
    }

    /// Serializes the tests that flip the process-global unpledged
    /// deep-band switch (`set_stream_deep_band_for_tests`).
    static DEEP_BAND_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Far-structured payload for the deep-band stream tests: a random
    /// unit whose head repeats a small block vocabulary (the paying far
    /// class the head screen keys on), tiled to `total` with one flipped
    /// byte per 4096 so the far distance stays the only redundancy.
    fn deep_band_far_fixture(total: usize, unit_len: usize) -> Vec<u8> {
        let mut state = 0x0123_4567_89ab_cdefu64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut unit: Vec<u8> = (0..unit_len).map(|_| (rand() & 0xff) as u8).collect();
        let head_len = 256 * 1024;
        let blocks: Vec<Vec<u8>> = (0..96)
            .map(|_| (0..64).map(|_| (rand() & 0xff) as u8).collect())
            .collect();
        let mut pick = 0x0dd_ba11_5eedu64;
        let mut i = 0;
        while i + 64 <= head_len.min(unit_len) {
            pick = pick.wrapping_mul(6364136223846793005).wrapping_add(1);
            let block = &blocks[(pick >> 33) as usize % 96];
            unit[i..i + 64].copy_from_slice(block);
            i += 64;
        }
        let mut data = Vec::with_capacity(total);
        for copy in 0..u32::MAX {
            if data.len() >= total {
                break;
            }
            let take = unit.len().min(total - data.len());
            let flip = (copy as usize * 1024) % 4096;
            for (i, &b) in unit[..take].iter().enumerate() {
                data.push(if i % 4096 == flip {
                    b ^ 0x5a
                } else {
                    b
                });
            }
        }
        data
    }

    /// The deep band's open schedule (`JobGrid::Fixed` at the pinned bulk
    /// job size) is per-frame state resolved from the frame head, while the
    /// worker state pool carries the previous frame's driver. A fresh
    /// process sees one verdict, so the pooled contract needs an in-process
    /// sequence: an armed deep-row frame and a non-armed frame alternate
    /// through the stream-mt entry, and every frame must equal the frame
    /// the same entry produces as its first frame on a fresh thread. The
    /// armed frame's bytes are also identical at two worker counts, the
    /// offset-keyed property of the pinned lattice.
    #[test]
    fn pooled_deep_head_ramp_is_per_frame() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let _switch = DEEP_BAND_SWITCH.lock().unwrap();
        let armed = &DEEP_BAND_FAR[..];
        // Below the staging span: the growing grid, no deep resolution.
        let plain = mt::textish(5 * 1024 * 1024 + 3);
        let opts = || EncoderOptions::new(Level::Best).workers(2).checksum(true);
        let reference = |data: &[u8]| {
            let data = data.to_vec();
            let opts = opts();
            std::thread::spawn(move || {
                encoding::frame_compressor::clear_state_pool_for_tests();
                mt::read_frame(&data, opts)
            })
            .join()
            .unwrap()
        };
        let (armed_ref, plain_ref) = (reference(armed), reference(&plain));
        assert_eq!(
            mt::read_frame(armed, opts().workers(4)),
            armed_ref,
            "the armed frame must not key on the worker count"
        );
        for round in 0..2 {
            assert_eq!(
                mt::read_frame(armed, opts()),
                armed_ref,
                "armed frame at round {round}"
            );
            assert_eq!(
                mt::read_frame(&plain, opts()),
                plain_ref,
                "plain frame at round {round}"
            );
        }
    }

    /// The deep-band stream tests' shared subject: five tests in this
    /// module encode the same 17 MiB bytes, so the generator runs once.
    static DEEP_BAND_FAR: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
        deep_band_far_fixture(17 * 1024 * 1024 + 123 * 1024, 5 * 1024 * 1024)
    });

    /// A forced `window_log` below the mid-size bar keeps an open deep-row
    /// stream on the stock growing grid by construction: the subject check
    /// keys on the row window, so the staging gate never holds a post and
    /// the arm switch moves no byte. A small size hint clamps the row
    /// window below the bar the same way. The unforced control on the
    /// same payload arms, so the pinned gate is the window key and not a
    /// dead fixture.
    #[test]
    fn forced_small_window_keeps_the_stock_deep_grid() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        let _switch = DEEP_BAND_SWITCH.lock().unwrap();
        let data = &DEEP_BAND_FAR[..];
        let encode = |shape: crate::InputShape| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Best)
                    .workers(4)
                    .checksum(true)
                    .with_input_shape(shape),
            )
            .unwrap();
            for piece in data.chunks(MIB) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        // Forced window below the mid-size bar: stock bytes either way.
        let forced = crate::InputShape::default().with_window_log(24);
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(false);
        let stock = encode(forced);
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(true);
        assert_eq!(encode(forced), stock, "a forced small window never stages");
        // A small size hint clamps the row window below the bar too.
        let hinted = crate::InputShape::default().with_len(8 * MIB as u64);
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(false);
        let stock_hint = encode(hinted);
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(true);
        assert_eq!(encode(hinted), stock_hint, "a small size hint never stages");
        // Control: unforced, the same payload arms and the far class pays.
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(false);
        let stock_plain = encode(crate::InputShape::default());
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(true);
        let armed = encode(crate::InputShape::default());
        assert_ne!(stock_plain, armed, "the control payload must arm");
        assert!(
            armed.len() < stock_plain.len(),
            "the far class must pay: armed {} vs stock {}",
            armed.len(),
            stock_plain.len()
        );
    }

    /// An unpledged deep-row stream past the staging buffer's own 256 MiB
    /// cap. The armed frame keeps its pinned-grid bytes worker-independent
    /// over the whole stream, with the windowed prefill's 64 MiB retention
    /// live, and roundtrips through our decoder and the reference one. The
    /// armed grid posts each job the moment it stages, so its live span
    /// stays at the strip plus one job and the capped buffer never wraps;
    /// the stock growing-grid twin is the stream that fills the cap, so
    /// its leg pins the cap's own recycle: one stock encode past the cap,
    /// roundtrip-clean through both decoders at a second worker count.
    /// 32-bit targets ignore this test: its purpose is crossing the buffer
    /// cap, so the peak — the 264 MiB fixture, the full-window deep-row
    /// strip riding the 256 MiB-capped buffer, the decode output's 512 MiB
    /// doubling growth and the pooled buffers retained mid-test — exceeds
    /// the ~3 GiB user address space of a 32-bit process, and the
    /// allocation-failure abort takes the whole serial run down with it.
    #[cfg_attr(
        target_pointer_width = "32",
        ignore = "cap-scale peak exceeds the 32-bit address space"
    )]
    #[test]
    fn deep_band_open_stream_past_the_buffer_cap() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let _switch = DEEP_BAND_SWITCH.lock().unwrap();
        let data = deep_band_far_fixture(264 * MIB, 5 * MIB);
        let encode = |workers: u32| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Best)
                    .workers(workers)
                    .checksum(true),
            )
            .unwrap();
            for piece in data.chunks(4 * MIB) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        let armed8 = encode(8);
        let armed4 = encode(4);
        assert_eq!(armed4, armed8, "the armed grid stays worker-independent");
        drop(armed4);
        let back = bulk::decompress_with(&armed8, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, data, "armed open deep band past the cap");
        drop(back);
        let mut reference = Vec::new();
        zstd::stream::copy_decode(armed8.as_slice(), &mut reference).unwrap();
        assert_eq!(reference, data, "reference decode of the armed frame");
        drop(reference);
        // The stock leg is the wrap case: the growing grid stages a whole
        // epoch before any of it posts, so past the cap the buffer
        // recycles at grid lines under the row's stock retention. Its
        // bytes are worker-keyed by design, so the pin is the roundtrip.
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(false);
        let stock = encode(4);
        crate::stream::encoder_mt::set_stream_deep_band_for_tests(true);
        assert_ne!(stock, armed8, "the stock leg must differ from armed");
        assert!(
            armed8.len() < stock.len(),
            "the far class must pay at scale"
        );
        let back = bulk::decompress_with(&stock, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, data, "the wrapped stock frame roundtrips");
        drop(back);
        let mut reference = Vec::new();
        zstd::stream::copy_decode(stock.as_slice(), &mut reference).unwrap();
        assert_eq!(reference, data, "reference decode of the wrapped frame");
    }

    /// The opt family's serial LDM feed on the pledged stream (R92's
    /// stream arm): the posting thread's incremental pass publishes the
    /// same candidates the bulk feed thread publishes over the same
    /// absolute chunk lattice, so the armed pledged stream is
    /// byte-identical to the bulk mt frame at every worker count and
    /// write chunking, and stays fixed across encoders (the pooled
    /// states must not carry another frame's candidates). The unpledged
    /// twin keeps the growing grid's stock bytes whatever the switch
    /// says (the open arm's content key is the dense-long binary class,
    /// which the far-repeat fixture does not take), a single-job pledge
    /// never arms, and the armed frame beats the stock per-job model on
    /// the far fixture.
    #[test]
    fn opt_serial_ldm_feed_pledged_stream_matches_bulk() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let _switch = encoding::mt::FEED_TEST_SWITCH.lock().unwrap();
        // The reach head fill covers the per-job strip's outer reach band, so
        // the feed's far class sits past the 8 MiB reach.
        let data_owned = deep_band_far_fixture(17 * MIB + 123 * 1024, 9 * MIB);
        let data = data_owned.as_slice();
        let opts = |level: Level, workers: u32| {
            EncoderOptions::new(level)
                .workers(workers)
                .checksum(true)
                .pledged_size(Some(data.len() as u64))
        };
        let stream = |level: Level, workers: u32, chunk: usize| {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(&mut sink, opts(level, workers)).unwrap();
            for piece in data.chunks(chunk) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        for (level, workers, chunk) in [
            (Level::Opt, 2u32, usize::MAX),
            (Level::Opt, 4, MIB),
            // A cadence off the block lattice is the discriminator: the
            // publication must park at chunk boundaries whatever the
            // write sizes leave buffered at a post.
            (Level::Opt, 4, 7 * 1024),
            (Level::Opt, 8, 999_983),
            (Level::Ultra, 2, usize::MAX),
            (Level::Ultra, 4, 7 * 1024),
        ] {
            let frame = stream(level, workers, chunk);
            let bulk = bulk::compress_with(data, &opts(level, workers)).unwrap();
            assert_eq!(
                frame, bulk,
                "{level:?} workers {workers} chunk {chunk}: the armed stream equals the bulk feed \
                 frame"
            );
            let back = bulk::decompress_with(&frame, 0, &crate::DecoderOptions::new()).unwrap();
            assert_eq!(back, data, "{level:?} workers {workers} chunk {chunk}");
            let mut reference = Vec::new();
            zstd::stream::copy_decode(frame.as_slice(), &mut reference).unwrap();
            assert_eq!(reference, data, "{level:?} workers {workers} chunk {chunk}");
        }
        assert_eq!(
            stream(Level::Opt, 4, MIB),
            stream(Level::Opt, 4, MIB),
            "frame determinism across encoders"
        );
        // The stock per-job model is the reference the pledged stream arm
        // must beat; the unpledged twin does not take the dense-long key on
        // this far-repeat fixture, so its bytes stay stock with the switch
        // on or off.
        let open_frame = || {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Opt).workers(4).checksum(true),
            )
            .unwrap();
            for piece in data.chunks(MIB) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        encoding::set_ldm_feed_for_tests(false);
        let stock = stream(Level::Opt, 4, MIB);
        let open = open_frame();
        encoding::set_ldm_feed_for_tests(true);
        let armed = stream(Level::Opt, 4, MIB);
        assert_ne!(stock, armed, "the stream arm must move the armed cells");
        assert!(
            armed.len() < stock.len(),
            "the far class must pay: armed {} vs stock {}",
            armed.len(),
            stock.len()
        );
        assert_eq!(
            open,
            open_frame(),
            "the open far-repeat frame keeps the per-job model"
        );
        // A pledge below one job never arms (job zero already runs the
        // frame-continuous LDM of a frame start): the bytes stay stock.
        let short = &data[..512 * 1024];
        let short_frame = |feed_on: bool| {
            encoding::set_ldm_feed_for_tests(feed_on);
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Opt)
                    .workers(4)
                    .checksum(true)
                    .pledged_size(Some(short.len() as u64)),
            )
            .unwrap();
            enc.write_all(short).unwrap();
            enc.finish().unwrap();
            sink
        };
        let on = short_frame(true);
        let off = short_frame(false);
        // The stand-down was the fixture's own; leave the process-global
        // feed armed for the next switch holder.
        encoding::set_ldm_feed_for_tests(true);
        assert_eq!(on, off, "a single-job pledge never arms");
        let back = bulk::decompress_with(&on, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, short);
    }

    /// A flush cuts jobs off the fixed grid, so the armed stream departs
    /// from the bulk frame there by design (a flush block is a semantic
    /// boundary); the feed's spans then end at the lattice point below the
    /// flush cut, a pure function of the cadence. The pins are the
    /// roundtrip through both decoders and the frame's repeatability
    /// across encoders, at a cut off the block lattice.
    #[test]
    fn opt_serial_ldm_feed_pledged_stream_flush_cadence() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        let _switch = encoding::mt::FEED_TEST_SWITCH.lock().unwrap();
        let data = &DEEP_BAND_FAR[..];
        let flushed = || {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Opt)
                    .workers(4)
                    .checksum(true)
                    .pledged_size(Some(data.len() as u64)),
            )
            .unwrap();
            for piece in data.chunks(3 * MIB + 7 * 1024) {
                enc.write_all(piece).unwrap();
                enc.flush().unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        let a = flushed();
        let b = flushed();
        assert_eq!(a, b, "flush-cadence frame determinism across encoders");
        let back = bulk::decompress_with(&a, 0, &crate::DecoderOptions::new()).unwrap();
        assert_eq!(back, data, "our decoder roundtrips the flushed frame");
        let mut reference = Vec::new();
        zstd::stream::copy_decode(a.as_slice(), &mut reference).unwrap();
        assert_eq!(reference, data, "reference decoder roundtrips");
    }

    /// A job starting past the feed window borrows a frozen view whose
    /// base sits past zero, so the published splits must arrive re-based
    /// into the view's coordinates (the consumer's matcher runs
    /// view-relative): absolute splits would offset every candidate by
    /// the view base and the job would parse its region against the
    /// candidates of a region one base earlier — the dll100 scale gap
    /// this class produced. A forced window at the mid-size bar keeps
    /// the crossing inside a 41 MiB fixture (the stock row window would
    /// need a pledge past 72 MiB before any job start exceeds it).
    #[test]
    fn opt_serial_ldm_feed_pledged_stream_matches_bulk_past_the_window() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::CapScale);
        let _switch = encoding::mt::FEED_TEST_SWITCH.lock().unwrap();
        let data = deep_band_far_fixture(41 * MIB + 123 * 1024, 5 * MIB);
        let shape = crate::InputShape::default().with_window_log(25);
        let opts = |level: Level, workers: u32| {
            EncoderOptions::new(level)
                .workers(workers)
                .checksum(true)
                .with_input_shape(shape)
                .pledged_size(Some(data.len() as u64))
        };
        for (level, workers, chunk) in [
            (Level::Opt, 4u32, MIB),
            // A cadence off the block lattice, so the posting-side re-base
            // is exercised at whatever buffer state a post lands on.
            (Level::Ultra, 4, 999_983),
        ] {
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(&mut sink, opts(level, workers)).unwrap();
            for piece in data.chunks(chunk) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            let bulk = bulk::compress_with(&data, &opts(level, workers)).unwrap();
            assert_eq!(
                sink, bulk,
                "{level:?} workers {workers}: a job past the window keeps matching the bulk feed \
                 frame"
            );
            let back = bulk::decompress_with(&sink, 0, &crate::DecoderOptions::new()).unwrap();
            assert_eq!(back, data, "{level:?} workers {workers}");
            let mut reference = Vec::new();
            zstd::stream::copy_decode(sink.as_slice(), &mut reference).unwrap();
            assert_eq!(reference, data, "{level:?} workers {workers}");
        }
    }

    /// The engaged deep band reads its staging evidence and the finish tail's
    /// shared prefix fill off the input: the windowed prefill, the spf
    /// build's segment fill and the far-class screens all borrow input spans,
    /// and under the zero-copy feed those are the owned source's bytes.
    /// Pledged and open (the staging-span arm) both pin.
    #[test]
    fn owned_entry_matches_read_encoder_deep_band() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let _switch = DEEP_BAND_SWITCH.lock().unwrap();
        let data = &DEEP_BAND_FAR[..];
        for pledged in [false, true] {
            let options = || {
                EncoderOptions::new(Level::Best)
                    .workers(4)
                    .checksum(false)
                    .pledged_size(pledged.then_some(data.len() as u64))
            };
            let (owned, reference) = owned_vs_read_frame(data, data.to_vec().into(), options);
            assert_eq!(
                owned, reference,
                "deep band pledged {pledged}: owned feed diverged"
            );
            let back = bulk::decompress(&owned, 0).unwrap();
            assert_eq!(back, data, "owned deep band roundtrip");
        }
    }

    /// The opt family's engaged serial-LDM feed advances over the buffered
    /// bytes on the posting thread; under the zero-copy feed that walk
    /// reads the owned source directly, and the posted spans must stay
    /// identical to the read pump's publication.
    #[test]
    fn owned_entry_matches_read_encoder_opt_feed() {
        let _mem = heavy_mem(HeavyMem::Mid);
        let _switch = encoding::mt::FEED_TEST_SWITCH.lock().unwrap();
        let data = &DEEP_BAND_FAR[..];
        for pledged in [false, true] {
            let options = || {
                EncoderOptions::new(Level::Opt)
                    .workers(4)
                    .checksum(true)
                    .pledged_size(pledged.then_some(data.len() as u64))
            };
            let (owned, reference) = owned_vs_read_frame(data, data.to_vec().into(), options);
            assert_eq!(
                owned, reference,
                "opt feed pledged {pledged}: owned feed diverged"
            );
            let back = bulk::decompress(&owned, 0).unwrap();
            assert_eq!(back, data, "owned opt feed roundtrip");
        }
    }

    /// The open opt feed's near-band guard: a job whose published feed span
    /// carries no candidate keeps the per-job model (its own LDM and the
    /// tree's reach band) instead of losing the 4 to 8 MiB near history to
    /// the feed's beyond-reach filter. The fixture's head arms the open
    /// dense-long key and its body carries 32-byte twins at a 6 MiB lag,
    /// below the LDM's 64-byte minimum match, so every feed span stays
    /// empty and the feed-armed frame equals the feed-off per-job frame.
    #[test]
    fn opt_feed_empty_span_keeps_the_per_job_near_band() {
        const MIB: usize = 1024 * 1024;
        let _mem = heavy_mem(HeavyMem::Mid);
        let _switch = encoding::mt::FEED_TEST_SWITCH.lock().unwrap();
        let mut block = Vec::with_capacity(1024);
        let mut state = 0x243f_6a88_85a3_08d3u64;
        while block.len() < 1024 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            block.extend_from_slice(&state.to_le_bytes());
        }
        block.truncate(1024);
        let mut data = vec![0u8; 11 * MIB];
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        for chunk in data.chunks_mut(8) {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            let word = s.to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        for i in 0..(MIB / 1024) {
            data[i * 1024..(i + 1) * 1024].copy_from_slice(&block);
        }
        let mut t = 8 * MIB + MIB / 2;
        while t + 32 + 128 < 11 * MIB {
            let src = t - 6 * MIB;
            let copy: [u8; 32] = data[src..src + 32].try_into().unwrap();
            data[t..t + 32].copy_from_slice(&copy);
            t += 96;
        }
        assert_eq!(
            encoding::match_generator::bt_domain_class(&data[..8 * 1024]),
            encoding::match_generator::BtDomain::DenseCompare,
            "the head must arm the open dense-long key"
        );
        assert!(
            encoding::match_generator::ldm_head_parses(
                &data[..crate::common::MAX_BLOCK_SIZE as usize]
            ),
            "the head must pass the feed screen"
        );
        let stream_frame = |feed_on: bool| {
            encoding::set_ldm_feed_for_tests(feed_on);
            let mut sink = Vec::new();
            let mut enc = write::Encoder::with_options(
                &mut sink,
                EncoderOptions::new(Level::Opt).workers(4).checksum(true),
            )
            .unwrap();
            for piece in data.chunks(256 * 1024) {
                enc.write_all(piece).unwrap();
            }
            enc.finish().unwrap();
            sink
        };
        let armed = stream_frame(true);
        let stock = stream_frame(false);
        let bulk_armed = bulk::compress_with(
            &data,
            &EncoderOptions::new(Level::Opt).workers(4).checksum(true),
        )
        .unwrap();
        encoding::set_ldm_feed_for_tests(false);
        let bulk_stock = bulk::compress_with(
            &data,
            &EncoderOptions::new(Level::Opt).workers(4).checksum(true),
        )
        .unwrap();
        encoding::set_ldm_feed_for_tests(true);
        assert_eq!(
            armed, stock,
            "empty-span jobs keep the per-job near-band coverage"
        );
        assert_eq!(
            bulk_armed, bulk_stock,
            "bulk empty-span jobs keep the per-job near-band coverage"
        );
        let back = bulk::decompress(&armed, 0).unwrap();
        assert_eq!(back, data, "open opt fallback roundtrip");
    }
}

//! A raw block stream decodes a frame's blocks exactly like the frame
//! decoder, through the public [`BlockDecoder`]: compressed bodies through
//! [`BlockDecoder::decompress_block`], stored ones through
//! [`BlockDecoder::insert_block`], with the entropy tables, repcodes and
//! output history carried across calls.

use alloc::{vec, vec::Vec};

use crate::{
    blocks::block::BlockType,
    decoding::{BlockDecoder, FrameDecoder},
};

#[test]
fn block_stream_matches_the_frame_decoder() {
    let Some(compressed) = super::fixture_bytes("./decodecorpus_files/z000088.zst") else {
        return;
    };
    // The frame's own decode is the reference output: 320 KiB window, a
    // checksum trailer and several blocks.
    let mut expected = vec![0u8; 1 << 20];
    let expected_len = FrameDecoder::new()
        .decode_all(compressed.as_slice(), &mut expected)
        .unwrap();
    expected.truncate(expected_len);

    let mut content = compressed.as_slice();
    let header = crate::decoding::frame::read_frame_header(&mut content)
        .unwrap()
        .0;
    assert_eq!(header.window_size().unwrap(), 327_680);
    let mut reader = crate::decoding::block_decoder::new();
    let mut stream = BlockDecoder::new();
    let mut out = Vec::new();
    let mut blocks = 0usize;
    loop {
        let (block_header, _) = reader.read_block_header(&mut content).unwrap();
        let (body, rest) = content.split_at(block_header.content_size as usize);
        content = rest;
        match block_header.block_type {
            BlockType::Compressed => {
                let before = out.len();
                out.resize(before + 128 * 1024, 0);
                let written = stream.decompress_block(&mut out[before..], body).unwrap();
                out.truncate(before + written);
            },
            // A block stream has no RLE body: the caller stores the
            // expanded span and declares it.
            BlockType::RLE | BlockType::Raw => {
                let before = out.len();
                if block_header.block_type == BlockType::RLE {
                    let byte = body.first().copied().expect("RLE carries one byte");
                    out.resize(before + block_header.decompressed_size as usize, byte);
                } else {
                    out.extend_from_slice(body);
                }
                assert_eq!(stream.insert_block(&out[before..]), out.len() - before);
            },
            other @ BlockType::Reserved => panic!("fixture carries a {other} block"),
        }
        blocks += 1;
        if block_header.last_block {
            break;
        }
    }
    assert!(blocks > 1, "the fixture should cross several blocks");
    assert_eq!(out, expected, "block stream vs frame decoder");
}

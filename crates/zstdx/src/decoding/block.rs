//! Raw block-stream decoding: the codec side of libzstd's block API
//! (`ZSTD_decompressBlock` / `ZSTD_insertBlock`).
//!
//! A block stream has no frame around it. The caller hands over one
//! compressed block body at a time and declares the uncompressed blocks it
//! stored itself; the decoder keeps the entropy tables, the `{1, 4, 8}`
//! repcode history and the decoded output window across calls.
//! [`BlockDecoder`] owns that state; a frame's
//! [`FrameDecoder`](super::FrameDecoder) holds its own, so a block stream
//! never sees a frame's post-frame tables, repcodes or history.

use crate::{
    blocks::block::{BlockHeader, BlockType},
    common::MAX_BLOCK_SIZE,
    decoding::{
        block_decoder::BlockDecoder as BlockReader,
        errors::{DecodeBlockContentError, DecompressBlockError, FrameDecoderError},
        scratch::DecoderScratch,
    },
};

/// Retained output history of a block stream, at the frame path's default
/// window scale ([`super::DEFAULT_MAX_WINDOW_SIZE`]). A back-reference older
/// than this answers corruption where libzstd reads the caller's still-live
/// output buffers, the one bounded difference of the copied window.
const BLOCK_HISTORY: usize = 1 << 27;

/// libzstd's block mode caps one body at `ZSTD_BLOCKSIZE_MAX` whatever the
/// context's window setting.
const MAX_BLOCK_BODY: usize = MAX_BLOCK_SIZE as usize;

/// Decodes a stream of raw zstd blocks (no frame header, no block headers).
pub struct BlockDecoder {
    scratch: DecoderScratch,
}

impl BlockDecoder {
    /// A decoder in `ZSTD_decompressBegin`'s state: default tables, the
    /// `{1, 4, 8}` repcodes, no history.
    #[must_use]
    pub fn new() -> Self {
        Self {
            scratch: DecoderScratch::new(BLOCK_HISTORY),
        }
    }

    /// Return to the construction state (`ZSTD_decompressBegin`).
    pub fn reset(&mut self) {
        self.scratch.reset(BLOCK_HISTORY);
    }

    /// `ZSTD_insertBlock`: the caller wrote `block` into the stream's
    /// history. Returns the block size it recorded.
    pub fn insert_block(&mut self, block: &[u8]) -> usize {
        self.scratch.buffer.push(block);
        self.scratch.buffer.trim_to_window();
        block.len()
    }

    /// `ZSTD_decompressBlock`: decode one compressed block body into
    /// `target`, keeping the output as history. A body past the per-block
    /// maximum is malformed input, not a large block.
    pub fn decompress_block(
        &mut self,
        target: &mut [u8],
        body: &[u8],
    ) -> Result<usize, FrameDecoderError> {
        if body.len() > MAX_BLOCK_BODY {
            return Err(FrameDecoderError::FailedToReadBlockBody(
                DecodeBlockContentError::DecompressBlockError(
                    DecompressBlockError::BlockBodyTooLarge {
                        size: body.len(),
                        max: MAX_BLOCK_BODY,
                    },
                ),
            ));
        }
        let header = BlockHeader {
            last_block: false,
            block_type: BlockType::Compressed,
            // A compressed block's output size is only known after decoding.
            decompressed_size: 0,
            content_size: body.len() as u32,
        };
        let before = self.scratch.buffer.len();
        BlockReader::decode_block_content(&header, &mut self.scratch, body)
            .map_err(|e| FrameDecoderError::FailedToReadBlockBody(e.into()))?;
        let written = self.scratch.buffer.len() - before;
        if written > target.len() {
            // The caller cannot take the block. Drop the decoded bytes so
            // the history stays at the window bound; both the reference's
            // and this decoder's state are undefined after the failure.
            self.scratch.buffer.trim_to_window();
            return Err(FrameDecoderError::TargetTooSmall);
        }
        let copied = self.scratch.buffer.copy_appended(before, target);
        debug_assert_eq!(
            copied, written,
            "the block's output leaves the window whole"
        );
        self.scratch.buffer.trim_to_window();
        debug_assert!(
            self.scratch.buffer.len() <= BLOCK_HISTORY,
            "the retained history stays at the window bound"
        );
        Ok(written)
    }
}

impl Default for BlockDecoder {
    fn default() -> Self {
        Self::new()
    }
}

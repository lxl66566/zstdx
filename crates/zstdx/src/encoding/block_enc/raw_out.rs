//! Job-local block emission: inline encoded bytes plus raw block payloads
//! left in the job source until the consumer copies them.

use alloc::vec::Vec;

use crate::encoding::{block_header::BlockHeader, checksum::BlockChecksum};

/// The destination block emitters write to. The slice path writes every
/// byte inline; the multithreaded job path records raw payloads as spans
/// of the job source, so their bytes are copied once at assembly or
/// delivery instead of into a per-job buffer first.
pub(crate) trait BlockSink {
    /// Build the sink for one job whose first `prefix` bytes are already
    /// emitted. `src` is the job's source slice and `job_len` its byte
    /// length.
    #[cfg(feature = "std")]
    fn new_out(prefix: Vec<u8>, src: &[u8], job_len: usize, block_floor: usize) -> Self;
    /// Emitted bytes so far.
    fn len(&self) -> usize;
    /// The inline byte buffer: writes past its end append in output order.
    fn inline(&mut self) -> &mut Vec<u8>;
    /// The next block enters the compressed path (a large enough inline
    /// reserve happens here, so all-raw jobs never allocate for output).
    fn begin_compress(&mut self);
    /// Emit one raw block's payload, absorbing `block[hashed..]` into the
    /// frame checksum.
    fn push_raw(&mut self, hasher: &mut impl BlockChecksum, block: &[u8], hashed: usize);
    /// Drop the bytes emitted since `at`.
    fn truncate(&mut self, at: usize);
    /// Overwrite the three-byte header at `at`.
    fn patch(&mut self, at: usize, header: BlockHeader);
}

impl BlockSink for Vec<u8> {
    #[cfg(feature = "std")]
    fn new_out(mut prefix: Vec<u8>, _src: &[u8], job_len: usize, block_floor: usize) -> Self {
        prefix.reserve(job_len + 3 * (job_len / block_floor + 1) + 8);
        prefix
    }

    fn len(&self) -> usize {
        Vec::len(self)
    }

    fn inline(&mut self) -> &mut Vec<u8> {
        self
    }

    fn begin_compress(&mut self) {}

    fn push_raw(&mut self, hasher: &mut impl BlockChecksum, block: &[u8], hashed: usize) {
        hasher.raw_out(self, block, hashed);
    }

    fn truncate(&mut self, at: usize) {
        Vec::truncate(self, at);
    }

    fn patch(&mut self, at: usize, header: BlockHeader) {
        let mut prefix = [0u8; 3];
        header.serialize_into(&mut prefix);
        self[at..at + 3].copy_from_slice(&prefix);
    }
}

#[cfg(feature = "std")]
mod job_out {
    use super::{BlockChecksum, BlockHeader, BlockSink, Vec};

    /// One raw payload run: it starts at inline offset `at` and copies `len`
    /// bytes from source offset `src`.
    #[derive(Clone, Copy)]
    struct RawRun {
        at: usize,
        src: usize,
        len: usize,
    }

    /// A multithreaded job's emitted blocks: inline bytes (headers, RLE
    /// payloads and compressed blocks) plus raw payload spans into the source
    /// slice the job was emitted from.
    pub(crate) struct JobOut {
        pub(crate) inline: Vec<u8>,
        raw: Vec<RawRun>,
        raw_len: usize,
        src_base: usize,
        src_len: usize,
        job_len: usize,
        block_floor: usize,
        reserved: bool,
    }

    impl JobOut {
        /// A job output that is all inline (dictionary job zero, donated
        /// prefix, aborted slot).
        pub(crate) fn from_inline(inline: Vec<u8>) -> Self {
            Self {
                inline,
                raw: Vec::new(),
                raw_len: 0,
                src_base: 0,
                src_len: 0,
                job_len: 0,
                block_floor: 1,
                reserved: true,
            }
        }

        /// Total emitted bytes.
        pub(crate) fn emitted(&self) -> usize {
            self.inline.len() + self.raw_len
        }

        /// Append this job's output to `dst`, copying the raw payloads from the
        /// same source slice the job was emitted from.
        pub(crate) fn append_to(&self, src: &[u8], dst: &mut Vec<u8>) {
            let mut at = 0;
            for run in &self.raw {
                dst.extend_from_slice(&self.inline[at..run.at]);
                dst.extend_from_slice(&src[run.src..run.src + run.len]);
                at = run.at;
            }
            dst.extend_from_slice(&self.inline[at..]);
        }
    }

    impl BlockSink for JobOut {
        fn new_out(prefix: Vec<u8>, src: &[u8], job_len: usize, block_floor: usize) -> Self {
            let mut inline = prefix;
            inline.reserve(3 * (job_len / block_floor + 1) + 8);
            Self {
                inline,
                raw: Vec::new(),
                raw_len: 0,
                src_base: src.as_ptr() as usize,
                src_len: src.len(),
                job_len,
                block_floor,
                reserved: false,
            }
        }

        fn len(&self) -> usize {
            self.emitted()
        }

        fn inline(&mut self) -> &mut Vec<u8> {
            &mut self.inline
        }

        fn begin_compress(&mut self) {
            if self.reserved {
                return;
            }
            self.reserved = true;
            let remaining = self.job_len.saturating_sub(self.len());
            let headers = 3 * (self.job_len / self.block_floor + 1) + 8;
            self.inline.reserve(remaining + headers);
        }

        fn push_raw(&mut self, hasher: &mut impl BlockChecksum, block: &[u8], hashed: usize) {
            let src = (block.as_ptr() as usize).wrapping_sub(self.src_base);
            debug_assert!(
                src <= self.src_len && block.len() <= self.src_len - src,
                "raw block outside the job source"
            );
            if hashed < block.len() {
                hasher.hash_tail(&block[hashed..]);
            }
            self.raw.push(RawRun {
                at: self.inline.len(),
                src,
                len: block.len(),
            });
            self.raw_len += block.len();
        }

        fn truncate(&mut self, at: usize) {
            debug_assert!(at >= self.raw_len && at <= self.len());
            self.inline.truncate(at - self.raw_len);
        }

        fn patch(&mut self, at: usize, header: BlockHeader) {
            let mut prefix = [0u8; 3];
            header.serialize_into(&mut prefix);
            let at = at - self.raw_len;
            self.inline[at..at + 3].copy_from_slice(&prefix);
        }
    }
}

#[cfg(feature = "std")]
pub(crate) use job_out::JobOut;

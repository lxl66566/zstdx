//! Decoder-side sequence recording for differential parse analysis
//! (`seq_dump` dev feature): every sequence the decoder emits is appended to
//! a thread-local log, so a reference frame (e.g. libzstd output) can be
//! turned into (ll, ml, of-wire) triples for comparison against our encoder's
//! parse. Compiled out entirely unless the feature is on.

use alloc::vec::Vec;
use std::cell::RefCell;

/// One decoded sequence, wire values (`of` as stored in the frame).
#[derive(Clone, Copy, Debug)]
pub struct DumpedSeq {
    pub ll: u32,
    pub ml: u32,
    pub of: u32,
}

/// The copy kernel one executed match ran through, i.e. the executor's
/// source-to-destination distance class (see `wildcopy_match` and
/// `copy_wrapped_match`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CopyForm {
    /// In-generation source at distance >= 16: the 16-byte chunk loop.
    Chunk16,
    /// In-generation source at distance 8..16: an 8-byte kernel after the
    /// offset is lifted to 8.
    Chunk8,
    /// In-generation source at distance < 8: the `dec32` table's
    /// overlap-adjustment copy, then an 8-byte kernel.
    Overlap8,
    /// Source in the wrapped-away previous generation.
    Wrapped,
    /// Out-of-line exact path (`exec_sequence_end`): one or more plain
    /// `copy` calls, no overshoot.
    Exact,
}

/// One executed match: its absolute output position, match length, resolved
/// offset and the copy kernel that served it.
#[derive(Clone, Copy, Debug)]
pub struct ExecMatch {
    pub pos: u64,
    pub ml: u32,
    pub offset: u64,
    pub form: CopyForm,
}

// Ground-truth match execution on the flat path: one entry per executed
// sequence. Cross-checks the wire-dump resolution in the analysis tools.
std::thread_local! {
    static EXEC: RefCell<Vec<ExecMatch>> = const { RefCell::new(Vec::new()) };
}

std::thread_local! {
    static LOG: RefCell<Vec<DumpedSeq>> = const { RefCell::new(Vec::new()) };
}

/// Record hook called from `decode_step`; one call per decoded sequence.
pub(crate) fn record(ll: u32, ml: u32, of: u32) {
    LOG.with_borrow_mut(|log| log.push(DumpedSeq { ll, ml, of }));
}

/// Record hook called once per executed match on the flat decode path.
/// `pos` is the match start's absolute output position.
pub(crate) fn record_exec(pos: u64, ml: u32, offset: u64, form: CopyForm) {
    EXEC.with_borrow_mut(|e| {
        e.push(ExecMatch {
            pos,
            ml,
            offset,
            form,
        })
    });
}

/// Take the recorded sequences, clearing the log.
pub fn take() -> Vec<DumpedSeq> {
    LOG.with_borrow_mut(std::mem::take)
}

/// Take the recorded executed matches, clearing the log.
pub fn take_exec() -> Vec<ExecMatch> {
    EXEC.with_borrow_mut(std::mem::take)
}

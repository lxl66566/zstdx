//! Porting layer for code written against the [`zstd` crate] (the libzstd
//! bindings): the same module layout, type names, numeric levels and
//! `io::Result` signatures, on top of the pure-Rust implementation.
//!
//! Swap `zstd::` for `zstdx::compat::` and most code compiles unchanged.
//! Known differences, all forced by what this crate implements today:
//!
//! - Numeric levels map exactly through [`Level::from_zstd`][crate::Level::from_zstd];
//!   `compression_level_range` answers 1..=22 (no accelerated levels), and a level of 0 selects the
//!   default (3).
//! - `multithread(n)` with `n > 1` runs the native multithreaded streaming encoder; it must be set
//!   before the stream starts. Dictionary-taking constructors are supported (a dictionary seeds the
//!   frame's first job under `multithread` too), including the prepared
//!   [`dict::EncoderDictionary`]/[`dict::DecoderDictionary`] forms; the trainers live in [`dict`]
//!   behind the `dict_builder` feature.
//! - `zstd_safe` (and the `stream::{raw,zio}` layer around it) has no equivalent; the native
//!   low-level API is [`crate::encoding`]/[`crate::decoding`]. The context wrappers therefore take
//!   no `'a` lifetime, and `with_context`/`with_writer`/`with_encoder`/`with_decoder`/
//!   `set_parameter`/`context_mut` and the borrowing
//!   `dict::{EncoderDictionary,DecoderDictionary}::new` constructors have no counterpart.
//!   `set_target_cblock_size` is out as well: it asks for fixed-size transport chunks, and the
//!   sub-block splitting that would honor it loses ratio on every measured shape, so the setter
//!   reopens only behind an explicit transport-chunk API.
//! - `bulk::Decompressor::decompress` treats `capacity` as a growing hint, where the zstd crate
//!   errors when the content exceeds it; [`bulk::Decompressor::upper_bound`] always answers
//!   (upstream needs the `experimental` feature).
//! - `stream::read::{Encoder,Decoder}` take `R: Read` directly instead of wrapping it in a
//!   `BufReader`, so `get_ref`/`get_mut`/`finish` expose `R`, not `BufReader<R>`.
//!
//! ## Level anchor
//!
//! A level value names the row of the same number here and in libzstd, and the rows are anchored
//! on libzstd's strategy families, so a drop-in caller keeps the class it asked for:
//!
//! | level | zstdx row | libzstd default row |
//! |---|---|---|
//! | 1 | `fast`, 768 KiB window | `fast`, 512 KiB window |
//! | 3 | `dfast`, 2 MiB window | `dfast`, 2 MiB window |
//! | 9 | chain (`lazy2`), 64 MiB window, 4 MiB reach, LDM | `lazy2`, 4 MiB window, no LDM |
//! | 13 | `btlazy2`, 64 MiB window, 8 MiB reach, LDM | `btlazy2`, 4 MiB window |
//! | 19 | `btultra2` over the optimal parser, 64 MiB window, 8 MiB reach, LDM | `btultra2`, 8 MiB window, no LDM below window log 27 |
//!
//! The search geometry inside a row is this crate's own, so `-mx9` selects libzstd's `lazy2`
//! class at a wider window with the long-distance matcher armed. Re-anchoring the ladder on
//! libzstd's rows moves frame bytes by design, which makes it a parity decision rather than a
//! compat gap. The per-row geometry and the field measurements are in
//! `docs/src/dev/bench/ffi-stream-gap.md`.
//!
//! [`zstd` crate]: https://docs.rs/zstd/0.13

use std::io;

pub mod bulk;
pub mod dict;
pub mod stream;

#[cfg(test)]
mod tests;

// The zstd crate re-exports these at its root: `zstd::Encoder` is the
// write-side encoder, `zstd::Decoder` the read-side decoder.
#[doc(no_inline)]
pub use stream::{decode_all, encode_all, read::Decoder, write::Encoder};

use crate::Level;

/// The accepted `window_log_max` range, libzstd's `ZSTD_d_windowLogMax`
/// bounds; the upper end also keeps `1 << log` from overflowing. Shared by
/// the stream decoders and the bulk `Decompressor`.
const WINDOW_LOG_MAX_RANGE: core::ops::RangeInclusive<u32> = 10..=31;

/// Validates a `window_log_max` value against libzstd's bounds.
fn check_window_log_max(log: u32) -> io::Result<()> {
    if WINDOW_LOG_MAX_RANGE.contains(&log) {
        Ok(())
    } else {
        Err(io::Error::other(crate::Error::Parameter(
            crate::ParameterError::WindowLogMaxOutOfRange(log),
        )))
    }
}

/// Default compression level, mirroring the zstd crate's constant.
pub const DEFAULT_COMPRESSION_LEVEL: i32 = 3;

/// The accepted range of compression levels.
pub fn compression_level_range() -> core::ops::RangeInclusive<i32> {
    1..=22
}

/// Map a numeric libzstd level onto this crate's level. Level 0 is
/// libzstd's "default" (3), unlike the crate-native convention where
/// [`Level::Uncompressed`] wraps data in raw blocks.
pub(crate) fn map_level(level: i32) -> Level {
    if level == 0 {
        Level::from_zstd(DEFAULT_COMPRESSION_LEVEL)
    } else {
        Level::from_zstd(level)
    }
}

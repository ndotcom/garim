// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's two readers of bytes another process writes, for
//! the fuzz targets in `fuzz/` (ADR-0014), and for them only: this module
//! exists only under `cfg(fuzzing)`, which `cargo fuzz` sets, and is not
//! part of the crate's API. The neutral half is private, so these wrap it.

use std::sync::atomic::AtomicU64;
use std::time::Duration;

use garim_core::{CaptureTime, FrameBuffer, FrameSize, PixelFormat};

use crate::process::records::{Decoded, Decoder};
use crate::process::ring::{CopyOutcome, Peek, Reader};

/// What the host's look at a ring found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Take {
    /// No ring holds the size asked.
    NoRing,
    /// Nothing new.
    Nothing,
    /// The slot changed under the read.
    Torn,
    /// Something a correct child never writes.
    Malformed,
    /// Publication `n` was ready; `copied` says whether its copy held.
    Ready {
        /// The publication's number.
        n: u64,
        /// Whether the copy was whole.
        copied: bool,
    },
}

/// The host's peek and copy over `words`, for frames of `width` by
/// `height`, after publication `last_n` captured at `last_ns`, with the
/// host's clock at `now_ns`.
pub fn ring_take(
    words: &[AtomicU64],
    (width, height): (u32, u32),
    last_n: u64,
    last_ns: u64,
    now_ns: u64,
) -> Take {
    let Ok(size) = FrameSize::new(width, height) else {
        return Take::NoRing;
    };
    let Some(reader) = Reader::new(words, size) else {
        return Take::NoRing;
    };
    let at = |ns| CaptureTime::from_duration(Duration::from_nanos(ns));
    match reader.peek(last_n, at(last_ns), &|| at(now_ns)) {
        Peek::Nothing => Take::Nothing,
        Peek::Torn => Take::Torn,
        Peek::Malformed => Take::Malformed,
        Peek::Ready { n, .. } => {
            let Ok(mut out) = FrameBuffer::new(PixelFormat::Bgra8, size) else {
                return Take::NoRing;
            };
            let copied = reader.copy(n, &mut out.frame_mut()) == CopyOutcome::Copied;
            Take::Ready { n, copied }
        }
    }
}

/// What the record decoder made of a stream.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Decoding {
    /// Whole records read.
    pub records: usize,
    /// The stream held a malformed record (the reading stops there).
    pub malformed: bool,
    /// The stream ended, also part-way through a record.
    pub ended: bool,
}

/// Decodes `bytes` handed over in takes of the sizes `splits` gives (each
/// at least one byte; the last take gets the rest), then the peer's end.
pub fn decode_records(bytes: &[u8], splits: &[u8]) -> Decoding {
    let mut decoder = Decoder::default();
    let mut decoding = Decoding::default();
    let mut rest = bytes;
    let mut sizes = splits.iter().map(|size| usize::from(*size).max(1)).cycle();
    loop {
        let found = decoder.next(|into| {
            if rest.is_empty() {
                return None;
            }
            let size = sizes.next().unwrap_or(1).min(into.len()).min(rest.len());
            let (taken, left) = rest.split_at(size);
            into.get_mut(..size)?.copy_from_slice(taken);
            rest = left;
            Some(size)
        });
        match found {
            Decoded::Record(_) => decoding.records += 1,
            Decoded::Nothing => {}
            Decoded::Malformed => {
                decoding.malformed = true;
                return decoding;
            }
            Decoded::PeerEnded => {
                decoding.ended = true;
                return decoding;
            }
        }
    }
}

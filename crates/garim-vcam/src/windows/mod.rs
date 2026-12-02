// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows transport and reader watch of ADR-0021 (with its amendment
//! of 2026-12-02): the transport creates a section of three BGRA frame
//! slots (`Local\GarimCamera.2.Frames`) that every DirectShow filter maps
//! read-only and polls on its own clock; the process's reader watch creates
//! a table of 32 reader records (`...Readers`), in which each streaming
//! filter keeps a heartbeat and the watch keeps its beat, and an event
//! (`...Wake`) a filter sets after it claims a record. A slot is read under
//! a sequence check; a frame is shown only while its stamp is younger than
//! the freshness limit.
//!
//! [`layout`] holds the byte layout, which the filter's header is generated
//! from with `cbindgen`, and the pure rules over it: writing and checking a
//! header, the slot and sequence values of a write, and the scan of the
//! readers table. It has no `unsafe`, no I/O and no Windows API, so it is
//! built, tested and fuzzed (ADR-0014) on every system. Mapping the
//! sections, the atomic accesses and the named objects are the glue that
//! comes with the host's transport under `cfg(windows)`. What the rules
//! read is a copy that glue made with atomic (or volatile) reads, never a
//! slice of memory another process writes. A header is built in a local
//! array and stored into the mapping word by word, the magic last: the
//! name is visible to other processes from its creation on.
//!
//! [`tries`] is the cadence of the host's real tries, `watch_plan` the
//! watch's schedule and `registered` the reading of the filter's
//! registration, all pure as `layout`. The rest is the glue, under
//! `cfg(windows)`: `sys` is its only FFI, `objects` the three objects and
//! their descriptors, `writer` the frame writes, `readers` the table's
//! scan and beat, `watch` the reader watch, `camera` the [`SectionCamera`].

pub(crate) mod layout;
#[cfg(any(windows, test))]
mod registered;
#[cfg(any(windows, test))]
mod tries;
#[cfg(any(windows, test))]
mod watch_plan;

#[cfg(windows)]
mod camera;
#[cfg(windows)]
mod objects;
#[cfg(windows)]
mod readers;
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "FFI glue to the Win32 memory, event and security calls, ADR-0021"
)]
mod sys;
#[cfg(test)]
#[cfg(windows)]
mod tests;
#[cfg(windows)]
mod watch;
#[cfg(windows)]
mod writer;

#[cfg(windows)]
pub use camera::{SectionCamera, system_camera};
#[cfg(windows)]
pub(crate) use watch::Watch;
#[cfg(windows)]
pub use watch::system_reader_watch;

/// Whether this process may be a host (ADR-0021, "Who may feed"): its
/// token readable and at medium integrity or higher, and the calling
/// thread not impersonating; the reader watch's rule (`watch_plan::admit`).
/// Anything that cannot be read is `false`.
#[cfg(windows)]
#[must_use]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the crate's root exposes it in the same pull request"
    )
)]
pub(crate) fn may_feed() -> bool {
    matches!(
        (sys::process_integrity_rid(), sys::impersonating()),
        (Ok(rid), Ok(impersonating)) if watch_plan::admit(rid, impersonating)
    )
}

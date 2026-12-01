// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows transport of ADR-0021: the host creates a section of three
//! BGRA frame slots (`Local\GarimCamera.1.Frames`) that every DirectShow
//! filter maps read-only and polls on its own clock, a table of 32 reader
//! records (`...Readers`) in which each streaming filter keeps a heartbeat,
//! and an event (`...Wake`) a filter sets after it claims a record. A slot
//! is read under a sequence check; a frame is shown only while its stamp is
//! younger than the freshness limit.
//!
//! [`layout`] holds the byte layout, which the filter's header is generated
//! from with `cbindgen`, and the pure rules over it: writing and checking a
//! header, the slot and sequence values of a write, and the scan of the
//! readers table. It has no `unsafe`, no I/O and no Windows API, so it is
//! built, tested and fuzzed (ADR-0014) on every system. Mapping the
//! sections, the atomic accesses and the named objects are the glue that
//! comes with the host's transport under `cfg(windows)`. What the rules
//! read is a copy that glue made with atomic (or volatile) reads, never a
//! slice of memory another process writes; the host may write a header
//! straight into its own mapping, which no other process writes.

pub(crate) mod layout;

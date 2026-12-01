// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows transport's codecs for the fuzz targets in `fuzz/`
//! (ADR-0014), and for them only: this module exists only under
//! `cfg(fuzzing)`, which `cargo fuzz` sets, and is not part of the crate's
//! API. Besides the codecs, the offset of the frames header's first field
//! after the identity fields, so the header target compares exactly the
//! bytes the check reads, whatever the layout.

pub use crate::windows::layout::{
    FRAMES_OFFSET_HOST_STATE, HeaderFault, ReaderMemory, Scan, check_frames_header, scan_readers,
    write_frames_header,
};

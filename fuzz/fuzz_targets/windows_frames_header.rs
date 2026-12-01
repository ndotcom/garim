// SPDX-License-Identifier: GPL-3.0-or-later
//! The filter's check of a frames header (ADR-0021) over any bytes. Input:
//! the section length (8 bytes, little-endian), then the header bytes.

#![no_main]

use garim_vcam::fuzzing::{FRAMES_OFFSET_HOST_STATE, check_frames_header, write_frames_header};
use libfuzzer_sys::fuzz_target;

/// Magic to pixel format, the fields the check compares: everything before
/// the host state.
const IDENTITY_BYTES: usize = 40;
const _: () = assert!(IDENTITY_BYTES == FRAMES_OFFSET_HOST_STATE as usize);

fuzz_target!(|data: &[u8]| {
    let Some((len, header)) = data.split_first_chunk::<8>() else {
        return;
    };
    if check_frames_header(header, u64::from_le_bytes(*len)).is_ok() {
        // Accepted bytes are exactly what this build's writer stores.
        let mut written = [0; 64];
        assert!(write_frames_header(&mut written).is_ok());
        assert_eq!(header[..IDENTITY_BYTES], written[..IDENTITY_BYTES]);
    }
});

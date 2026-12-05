// SPDX-License-Identifier: GPL-3.0-or-later
//! On Windows the product binary is a GUI-subsystem program, so a start
//! opens no console window. This is the test that fails without the
//! crate root's `windows_subsystem` attribute: the field would then be 3
//! (`IMAGE_SUBSYSTEM_WINDOWS_CUI`).

#![cfg(windows)]

/// `IMAGE_SUBSYSTEM_WINDOWS_GUI` in the PE optional header.
const WINDOWS_GUI: u16 = 2;

#[test]
fn the_product_binary_is_a_gui_subsystem_program() {
    let image = std::fs::read(env!("CARGO_BIN_EXE_garim-app")).unwrap();
    let at = |offset: usize, len: usize| &image[offset..offset + len];
    // The DOS header's `e_lfanew`: where the PE header starts.
    let pe = u32::from_le_bytes(at(0x3C, 4).try_into().unwrap()) as usize;
    assert_eq!(at(pe, 4), b"PE\0\0");
    // The optional header follows the 4-byte signature and the 20-byte
    // file header; its `Subsystem` field is at 68 in PE32 and PE32+ alike.
    let subsystem = u16::from_le_bytes(at(pe + 24 + 68, 2).try_into().unwrap());
    assert_eq!(subsystem, WINDOWS_GUI);
}

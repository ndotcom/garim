// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns an `.ico` file into a compiled resource file (`.res`) that holds
//! it as the program's icon, for the MSVC linker: LINK takes a `.res` file
//! as an input and converts it to COFF itself (Microsoft, ".Res Files as
//! Linker Input"), so no resource compiler is needed. makepad's
//! `libs/win_resource` and the Copilot shim in VS Code's sources write
//! `.res` files directly for the same reason.
//!
//! This file is compiled twice: into the build script (`build.rs`, which
//! links the result into `garim-app.exe`) and into the test
//! `tests/icon_resource.rs`, which holds the writer to what Microsoft's
//! resource compiler wrote for a fixture, byte for byte.
//!
//! The layout: a `.res` file is a list of entries, each a 32-byte header
//! (data size, header size 32, type and name as `FFFF <number>`, data
//! version, memory flags, language, version, characteristics) followed
//! by its data and zero padding to a multiple of 4. The first entry is
//! empty (type 0, name 0). Then one icon entry (`RT_ICON`, 3) per image,
//! in the `.ico`'s order, named 1 to n, holding the image's bytes
//! unchanged. Then one group entry (`RT_GROUP_ICON`, 14) named 1: the
//! `.ico`'s 6-byte header, then per image the first 12 bytes of its
//! directory entry and its icon's number.
//!
//! The memory flags (0x1010 for an icon, 0x1030 for the group) and the
//! language (0x0409, US English) are what Microsoft's resource compiler
//! writes with `/l 0x409`. The group is number 1 and nothing is named: with
//! no named group, the shell shows the icon group with the lowest number
//! (Raymond Chen, The Old New Thing, 2025-02-10 and 2025-04-23).
//!
//! The group copies each directory entry's planes and bit count as the
//! `.ico` states them, and only 1 plane with a bit count above 0 is held
//! against Microsoft's compiler by the fixture, so an entry that states
//! anything else is refused rather than written in a way nobody checked.

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const ICON_FLAGS: u16 = 0x1010;
const GROUP_FLAGS: u16 = 0x1030;
const LANGUAGE: u16 = 0x0409;
const ICO_HEADER: usize = 6;
const ICO_ENTRY: usize = 16;
/// The part of an `.ico` directory entry a group entry keeps: width,
/// height, colours, reserved, planes, bit count and size.
const KEPT_ENTRY: usize = 12;

/// One image of an `.ico` file: the part of its directory entry the group
/// keeps, and its bytes.
struct Image<'a> {
    kept: [u8; KEPT_ENTRY],
    data: &'a [u8],
}

/// Returns the `.res` file that holds `ico` as icon group 1, in US English.
///
/// # Errors
///
/// A sentence naming the fault when `ico` is not a well-formed icon file:
/// shorter than its header, a reserved field that is not 0, a type that is
/// not 1, no image, a directory or an image that passes the end of the
/// file, an image of size 0, or a directory entry whose planes are not 1
/// or whose bit count is 0. Never panics, whatever the input.
pub fn icon_res(ico: &[u8]) -> Result<Vec<u8>, String> {
    let images = images(ico)?;
    let mut res = Vec::new();
    push_entry(&mut res, 0, 0, 0, &[])?;
    let mut group = vec![0, 0, 1, 0];
    group.extend_from_slice(&to_u16(images.len())?.to_le_bytes());
    for (index, image) in images.iter().enumerate() {
        let id = to_u16(index + 1)?;
        push_entry(&mut res, RT_ICON, id, ICON_FLAGS, image.data)?;
        group.extend_from_slice(&image.kept);
        group.extend_from_slice(&id.to_le_bytes());
    }
    push_entry(&mut res, RT_GROUP_ICON, 1, GROUP_FLAGS, &group)?;
    Ok(res)
}

/// Reads the `.ico`'s header and directory, checking every bound.
fn images(ico: &[u8]) -> Result<Vec<Image<'_>>, String> {
    let (Some(reserved), Some(kind), Some(count)) =
        (u16_at(ico, 0), u16_at(ico, 2), u16_at(ico, 4))
    else {
        return Err("the icon file is shorter than its 6-byte header.".to_owned());
    };
    if reserved != 0 {
        return Err(format!(
            "the icon file's reserved field is {reserved}, not 0."
        ));
    }
    if kind != 1 {
        return Err(format!("the icon file's type is {kind}, not 1 (an icon)."));
    }
    if count == 0 {
        return Err("the icon file holds no image.".to_owned());
    }
    let mut images = Vec::with_capacity(usize::from(count));
    for index in 0..usize::from(count) {
        images.push(image(ico, index, count)?);
    }
    Ok(images)
}

/// Reads image `index` of the directory: the entry's kept part and the
/// image's bytes.
fn image(ico: &[u8], index: usize, count: u16) -> Result<Image<'_>, String> {
    let start = ICO_HEADER + ICO_ENTRY * index;
    let entry: &[u8; ICO_ENTRY] = ico
        .get(start..start + ICO_ENTRY)
        .and_then(|entry| entry.try_into().ok())
        .ok_or_else(|| {
            format!("the icon file's directory of {count} entries passes the end of the file.")
        })?;
    let [kept @ .., o0, o1, o2, o3] = *entry;
    let [_, _, _, _, p0, p1, b0, b1, s0, s1, s2, s3] = kept;
    let (planes, bits) = (u16::from_le_bytes([p0, p1]), u16::from_le_bytes([b0, b1]));
    if planes != 1 || bits == 0 {
        return Err(format!(
            "image {index} of the icon file states {planes} planes and {bits} bits per pixel in \
             its directory; this writer copies those fields and takes only 1 plane and a bit \
             count above 0: regenerate the icon."
        ));
    }
    let size = u32::from_le_bytes([s0, s1, s2, s3]);
    let offset = u32::from_le_bytes([o0, o1, o2, o3]);
    if size == 0 {
        return Err(format!("image {index} of the icon file has size 0."));
    }
    let past = || format!("image {index} of the icon file lies past the end of the file.");
    let end = offset.checked_add(size).ok_or_else(past)?;
    let range =
        usize::try_from(offset).map_err(|_| past())?..usize::try_from(end).map_err(|_| past())?;
    let data = ico.get(range).ok_or_else(past)?;
    Ok(Image { kept, data })
}

/// Appends one entry: its header, `data`, and zero padding to a multiple
/// of 4.
fn push_entry(
    res: &mut Vec<u8>,
    kind: u16,
    name: u16,
    flags: u16,
    data: &[u8],
) -> Result<(), String> {
    let size =
        u32::try_from(data.len()).map_err(|_| "an icon image is larger than 4 GiB.".to_owned())?;
    let language = if kind == 0 { 0 } else { LANGUAGE };
    res.extend_from_slice(&size.to_le_bytes());
    res.extend_from_slice(&32_u32.to_le_bytes());
    for half in [0xFFFF, kind, 0xFFFF, name] {
        res.extend_from_slice(&half.to_le_bytes());
    }
    res.extend_from_slice(&0_u32.to_le_bytes());
    res.extend_from_slice(&flags.to_le_bytes());
    res.extend_from_slice(&language.to_le_bytes());
    res.extend_from_slice(&[0; 8]);
    res.extend_from_slice(data);
    res.resize(res.len().next_multiple_of(4), 0);
    Ok(())
}

fn to_u16(value: usize) -> Result<u16, String> {
    u16::try_from(value).map_err(|_| format!("the icon file holds more than {} images.", u16::MAX))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(pair.try_into().ok()?))
}

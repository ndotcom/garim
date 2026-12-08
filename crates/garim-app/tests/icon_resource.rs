// SPDX-License-Identifier: GPL-3.0-or-later
//! The icon resource the build script links into `garim-app.exe`
//! (`build_icon_res.rs`): on a fixture it is byte for byte what
//! Microsoft's resource compiler wrote for the same `.ico`
//! (`tests/fixtures/icon_resource/SOURCES.md`); the app icon converts with
//! every image kept in order; and a malformed `.ico` is an error, never a
//! panic.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "../build_icon_res.rs"]
mod build_icon_res;

use std::path::PathBuf;

use build_icon_res::icon_res;
use proptest::prelude::*;

/// The resource types a `.res` file names by number (`winuser.h`).
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// What Microsoft's resource compiler writes for an icon's images and its
/// group under `/l 0x409`.
const ICON_FLAGS: u16 = 0x1010;
const GROUP_FLAGS: u16 = 0x1030;
const LANGUAGE: u16 = 0x0409;

/// The sides of the app icon's images, in the `.ico`'s order.
const APP_ICON_SIDES: [u16; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn fixture(name: &str) -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/icon_resource");
    std::fs::read(dir.join(name)).unwrap()
}

fn app_icon() -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon");
    std::fs::read(dir.join("garim.ico")).unwrap()
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// One entry of a `.res` file: its numeric type and name, flags, language
/// and data. Every name and type in these files is a number.
struct Entry {
    kind: u16,
    name: u16,
    flags: u16,
    language: u16,
    data: Vec<u8>,
}

/// Reads every entry of a `.res` file, checking that each header starts
/// at a multiple of 4 and that nothing is left after the last entry.
fn entries(res: &[u8]) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < res.len() {
        assert_eq!(at % 4, 0, "a header at {at} is not 4-aligned");
        let data_size = u32_at(res, at);
        let header_size = u32_at(res, at + 4);
        assert_eq!(header_size, 32, "header at {at}");
        assert_eq!(u16_at(res, at + 8), 0xFFFF, "type at {at} is not a number");
        assert_eq!(u16_at(res, at + 12), 0xFFFF, "name at {at} is not a number");
        assert_eq!(u32_at(res, at + 16), 0, "data version at {at}");
        assert_eq!(
            &res[at + 24..at + 32],
            &[0; 8],
            "version and characteristics at {at}"
        );
        let start = at + header_size;
        out.push(Entry {
            kind: u16_at(res, at + 10),
            name: u16_at(res, at + 14),
            flags: u16_at(res, at + 20),
            language: u16_at(res, at + 22),
            data: res[start..start + data_size].to_vec(),
        });
        at = (start + data_size).next_multiple_of(4);
    }
    assert_eq!(at, res.len(), "something after the last entry");
    out
}

/// The `.ico`'s directory entries (16 bytes each) and image bytes.
fn ico_images(ico: &[u8]) -> Vec<(&[u8], &[u8])> {
    let count = usize::from(u16_at(ico, 4));
    (0..count)
        .map(|i| {
            let entry = &ico[6 + 16 * i..6 + 16 * (i + 1)];
            let size = u32_at(entry, 8);
            let offset = u32_at(entry, 12);
            (entry, &ico[offset..offset + size])
        })
        .collect()
}

#[test]
fn the_writer_matches_microsofts_compiler_on_the_fixture() {
    assert!(icon_res(&fixture("two.ico")).unwrap() == fixture("two.res"));
}

#[test]
fn the_app_icon_converts_and_keeps_every_image() {
    let ico = app_icon();
    let images = ico_images(&ico);
    let sides: Vec<u16> = images
        .iter()
        .map(|(entry, _)| {
            if entry[0] == 0 {
                256
            } else {
                u16::from(entry[0])
            }
        })
        .collect();
    assert_eq!(sides, APP_ICON_SIDES);

    let res = icon_res(&ico).unwrap();
    let entries = entries(&res);
    let n = images.len();
    assert_eq!(
        entries.len(),
        n + 2,
        "one empty entry, the images, one group"
    );

    let first = &entries[0];
    assert_eq!(
        (first.kind, first.name, first.flags, first.language),
        (0, 0, 0, 0)
    );
    assert!(first.data.is_empty());

    for (i, ((_, image), entry)) in images.iter().zip(&entries[1..=n]).enumerate() {
        let id = u16::try_from(i + 1).unwrap();
        assert_eq!((entry.kind, entry.name), (RT_ICON, id));
        assert_eq!((entry.flags, entry.language), (ICON_FLAGS, LANGUAGE));
        assert!(entry.data == *image, "image {id} differs from the .ico's");
    }

    let group = &entries[n + 1];
    assert_eq!((group.kind, group.name), (RT_GROUP_ICON, 1));
    assert_eq!((group.flags, group.language), (GROUP_FLAGS, LANGUAGE));
    assert_eq!(&group.data[..4], &[0, 0, 1, 0]);
    assert_eq!(usize::from(u16_at(&group.data, 4)), n);
    assert_eq!(group.data.len(), 6 + 14 * n);
    for (i, (ico_entry, _)) in images.iter().enumerate() {
        let item = &group.data[6 + 14 * i..6 + 14 * (i + 1)];
        assert_eq!(&item[..12], &ico_entry[..12], "group entry {i}");
        assert_eq!(usize::from(u16_at(item, 12)), i + 1, "group entry {i}'s id");
    }
}

/// A 6-byte `.ico` header.
fn header(reserved: u16, kind: u16, count: u16) -> Vec<u8> {
    [reserved, kind, count]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// A one-image `.ico` whose directory entry names `size` and `offset`,
/// followed by `tail` bytes of image data.
fn one_image(size: u32, offset: u32, tail: usize) -> Vec<u8> {
    let mut ico = header(0, 1, 1);
    ico.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
    ico.extend_from_slice(&size.to_le_bytes());
    ico.extend_from_slice(&offset.to_le_bytes());
    ico.resize(ico.len() + tail, 0xAB);
    ico
}

#[test]
fn a_malformed_icon_is_an_error_not_a_panic() {
    let cases: [(&str, Vec<u8>, &str); 10] = [
        ("empty", Vec::new(), "shorter than"),
        ("5 bytes", vec![0; 5], "shorter than"),
        ("reserved 1", header(1, 1, 1), "reserved"),
        ("type 2", header(0, 2, 1), "type"),
        ("count 0", header(0, 1, 0), "no image"),
        ("count 0xFFFF in 6 bytes", header(0, 1, 0xFFFF), "directory"),
        (
            "directory past the end",
            one_image(4, 22, 0)[..20].to_vec(),
            "directory",
        ),
        ("offset past the end", one_image(4, 100, 4), "past the end"),
        (
            "offset plus size overflows",
            one_image(u32::MAX, 22, 4),
            "past the end",
        ),
        ("size 0", one_image(0, 22, 4), "size 0"),
    ];
    for (what, ico, says) in cases {
        let message = icon_res(&ico).expect_err(what);
        assert!(
            message.contains(says),
            "{what}: {message:?} does not say {says:?}"
        );
    }
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = icon_res(&bytes);
    }
}

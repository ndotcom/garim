// SPDX-License-Identifier: GPL-3.0-or-later
//! The version resource the build script links into `garim-app.exe`
//! (`build_version_res.rs`): on the fixture it is byte for byte what
//! Microsoft's resource compiler wrote for the same strings
//! (`tests/fixtures/version_resource/SOURCES.md`); it follows the icon in
//! the file the build writes; it states the package's version and the
//! copyright line of the macOS bundle; and a version that is not three
//! numbers, or a buffer that is not a resource file, is an error that
//! leaves the buffer as it was, never a panic.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "../build_icon_res.rs"]
mod build_icon_res;
#[path = "../build_version_res.rs"]
mod build_version_res;

use std::collections::BTreeMap;
use std::path::PathBuf;

use build_icon_res::icon_res;
use build_version_res::append_version;
use proptest::prelude::*;

/// The resource type of a version resource (`RT_VERSION`, `winuser.h`).
const RT_VERSION: u16 = 16;
/// What Microsoft's resource compiler writes for a version resource under
/// `/l 0x409`.
const VERSION_FLAGS: u16 = 0x0030;
const LANGUAGE: u16 = 0x0409;
/// The signature and structure version of `VS_FIXEDFILEINFO`.
const FIXED_SIGNATURE: u32 = 0xFEEF_04BD;
const FIXED_STRUCTURE: u32 = 0x0001_0000;
/// The empty first entry of every `.res` file: data size 0, header size
/// 32, type 0 and name 0 as numbers, everything else 0.
const EMPTY_ENTRY: [u8; 32] = [
    0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0,
];

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Vec<u8> {
    std::fs::read(manifest_dir().join("tests/fixtures/version_resource/version.res")).unwrap()
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// The data of the one entry that follows the first `skip` bytes of
/// `res`, after checking its header: a version resource named 1, with the
/// compiler's flags and language, and nothing after its padding.
fn version_entry(res: &[u8], skip: usize) -> &[u8] {
    let header = &res[skip..skip + 32];
    let size = u32_at(header, 0) as usize;
    assert_eq!(u32_at(header, 4), 32, "header size");
    assert_eq!(
        [
            u16_at(header, 8),
            u16_at(header, 10),
            u16_at(header, 12),
            u16_at(header, 14)
        ],
        [0xFFFF, RT_VERSION, 0xFFFF, 1],
        "type and name"
    );
    assert_eq!(u32_at(header, 16), 0, "data version");
    assert_eq!(
        (u16_at(header, 20), u16_at(header, 22)),
        (VERSION_FLAGS, LANGUAGE)
    );
    assert_eq!(&header[24..32], &[0; 8], "version and characteristics");
    let start = skip + 32;
    assert_eq!((start + size).next_multiple_of(4), res.len(), "one entry");
    &res[start..start + size]
}

/// One node of a version resource's tree.
struct Node {
    key: String,
    is_text: bool,
    value_len: u16,
    value: Vec<u8>,
    children: Vec<Node>,
}

/// Reads the node at `at` of `data`, checking that it and each child
/// start at a multiple of 4 counted from the start of the data.
fn node(data: &[u8], at: usize) -> Node {
    assert_eq!(at % 4, 0, "a node at {at} is not 4-aligned");
    let end = at + usize::from(u16_at(data, at));
    let value_len = u16_at(data, at + 2);
    let kind = u16_at(data, at + 4);
    assert!(kind <= 1, "type {kind} at {at}");
    let mut units = Vec::new();
    let mut cursor = at + 6;
    while u16_at(data, cursor) != 0 {
        units.push(u16_at(data, cursor));
        cursor += 2;
    }
    let key = String::from_utf16(&units).unwrap();
    let value_start = (cursor + 2).next_multiple_of(4);
    let value_bytes = usize::from(value_len) * if kind == 1 { 2 } else { 1 };
    let value = data[value_start..value_start + value_bytes].to_vec();
    let mut children = Vec::new();
    let mut last = value_start + value_bytes;
    let mut child = last.next_multiple_of(4);
    while child < end {
        children.push(node(data, child));
        last = child + usize::from(u16_at(data, child));
        child = last.next_multiple_of(4);
    }
    assert_eq!(last, end, "the length of the node at {at}");
    Node {
        key,
        is_text: kind == 1,
        value_len,
        value,
        children,
    }
}

fn child<'a>(parent: &'a Node, key: &str) -> &'a Node {
    let found: Vec<&Node> = parent.children.iter().filter(|c| c.key == key).collect();
    assert_eq!(found.len(), 1, "{key} under {}", parent.key);
    found[0]
}

/// A text value as UTF-16 code units, checked to end in its one NUL.
fn text_units(node: &Node) -> Vec<u16> {
    assert!(node.is_text, "{} is not text", node.key);
    let mut units: Vec<u16> = node
        .value
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    assert_eq!(units.pop(), Some(0), "{} does not end in NUL", node.key);
    assert!(!units.contains(&0), "{} holds a NUL", node.key);
    units
}

/// The copyright line of the macOS bundle: the text between `<string>`
/// and `</string>` on the line after `<key>NSHumanReadableCopyright</key>`.
fn plist_copyright(plist: &str) -> Option<String> {
    let normalised = plist.replace("\r\n", "\n");
    let mut lines = normalised.lines();
    lines.find(|line| line.trim() == "<key>NSHumanReadableCopyright</key>")?;
    let line = lines.next()?.trim();
    let inner = line.strip_prefix("<string>")?.strip_suffix("</string>")?;
    Some(inner.to_owned())
}

/// Whether the copyright line stated in the resource is the bundle's.
fn same_copyright(stated: &str, plist: &str) -> Result<(), String> {
    match plist_copyright(plist) {
        Some(bundle) if bundle == stated => Ok(()),
        Some(bundle) => Err(format!(
            "the bundle says {bundle:?}, the resource {stated:?}"
        )),
        None => Err("the bundle states no copyright line".to_owned()),
    }
}

#[test]
fn the_version_entry_matches_microsofts_compiler() {
    let expected = fixture();
    assert_eq!(&expected[..32], &EMPTY_ENTRY);
    let mut res = EMPTY_ENTRY.to_vec();
    append_version(&mut res, "1.2.34").unwrap();
    assert!(res == expected, "the entry differs from the compiler's");
}

#[test]
fn the_build_appends_the_version_after_the_icon() {
    let ico = std::fs::read(manifest_dir().join("../../assets/icon/garim.ico")).unwrap();
    let icon = icon_res(&ico).unwrap();
    let mut res = icon.clone();
    append_version(&mut res, "1.2.34").unwrap();
    assert!(res.starts_with(&icon), "the icon's entries changed");
    version_entry(&res, icon.len());
    assert!(
        res[icon.len()..] == fixture()[32..],
        "the version entry differs"
    );
}

fn fixed_numbers(root: &Node) -> Vec<u32> {
    assert_eq!((root.is_text, root.value_len), (false, 52));
    root.value
        .as_chunks::<4>()
        .0
        .iter()
        .map(|quad| u32::from_le_bytes(*quad))
        .collect()
}

#[test]
fn the_resource_states_garims_identity() {
    let version = env!("CARGO_PKG_VERSION");
    let mut res = EMPTY_ENTRY.to_vec();
    append_version(&mut res, version).unwrap();
    let data = version_entry(&res, 32);
    let root = node(data, 0);
    assert_eq!(root.key, "VS_VERSION_INFO");
    assert_eq!(usize::from(u16_at(data, 0)), data.len());

    let parts: Vec<u32> = version.split('.').map(|p| p.parse().unwrap()).collect();
    let (ms, ls) = ((parts[0] << 16) | parts[1], parts[2] << 16);
    assert_eq!(
        fixed_numbers(&root),
        [
            FIXED_SIGNATURE,
            FIXED_STRUCTURE,
            ms,
            ls,
            ms,
            ls,
            0x3F,
            0,
            0x0004_0004,
            1,
            0,
            0,
            0
        ]
    );

    let table = child(child(&root, "StringFileInfo"), "040904B0");
    let strings: BTreeMap<&str, String> = table
        .children
        .iter()
        .map(|n| (n.key.as_str(), String::from_utf16(&text_units(n)).unwrap()))
        .collect();
    let expected: BTreeMap<&str, String> = [
        ("CompanyName", "Netwalk Studio"),
        ("FileDescription", "Garim"),
        ("FileVersion", version),
        ("InternalName", "garim-app"),
        (
            "LegalCopyright",
            "Copyright \u{a9} 2026 Netwalk Studio. GPL-3.0-or-later.",
        ),
        ("OriginalFilename", "garim-app.exe"),
        ("ProductName", "Garim"),
        ("ProductVersion", version),
    ]
    .into_iter()
    .map(|(k, v)| (k, v.to_owned()))
    .collect();
    assert_eq!(strings, expected);
    assert!(text_units(child(table, "LegalCopyright")).contains(&0x00A9));

    let plist_path = manifest_dir().join("../../platform/macos/HostApp/Info.plist.in");
    let plist = String::from_utf8(std::fs::read(plist_path).unwrap()).unwrap();
    same_copyright(&strings["LegalCopyright"], &plist).unwrap();
    let planted = plist.replace("Netwalk Studio.", "Someone Else.");
    assert!(same_copyright(&strings["LegalCopyright"], &planted).is_err());

    let translation = child(child(&root, "VarFileInfo"), "Translation");
    assert_eq!((translation.is_text, translation.value_len), (false, 4));
    assert_eq!(translation.value, [0x09, 0x04, 0xB0, 0x04]);
}

#[test]
fn a_version_that_is_not_three_numbers_is_refused() {
    for version in [
        "1.2",
        "1.2.3.4",
        "1.2.3-rc.1",
        "1.2.3+b",
        "1..3",
        "",
        "-1.2.3",
        "1.2.65536",
        "1.2.x",
        " 1.2.3",
        "1.2.3 ",
        "+1.2.3",
        "01.2.3",
        "1.2.03",
        "\u{661}.\u{662}.\u{663}",
    ] {
        let mut res = EMPTY_ENTRY.to_vec();
        let message = append_version(&mut res, version).expect_err(version);
        assert!(
            message.contains(version),
            "{message:?} does not name {version:?}"
        );
        assert_eq!(res, EMPTY_ENTRY, "{version:?} changed the buffer");
    }
}

#[test]
fn a_resource_that_is_not_a_res_is_refused() {
    for len in [0, 30, 34] {
        let mut res = vec![0; len];
        append_version(&mut res, "1.2.3").expect_err("not a .res");
        assert_eq!(res, vec![0; len], "length {len} changed");
    }
}

/// Whether `text` is three decimal numbers from 0 to 65535 joined by
/// dots, none with a leading zero, judged without parsing to `u16`.
fn three_numbers(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (*part == "0" || !part.starts_with('0'))
                && (part.len() < 5 || (part.len() == 5 && *part <= "65535"))
        })
}

proptest! {
    #[test]
    fn any_text_never_panics_and_is_taken_only_as_three_numbers(
        version in prop_oneof![".*", "[0-9+ -]{0,7}(\\.[0-9a-z+ -]{0,7}){0,4}"]
    ) {
        let mut res = EMPTY_ENTRY.to_vec();
        let taken = append_version(&mut res, &version).is_ok();
        prop_assert_eq!(taken, three_numbers(&version));
        prop_assert_eq!(res.len() % 4, 0);
        if !taken {
            prop_assert_eq!(&res[..], &EMPTY_ENTRY[..]);
        }
    }
}

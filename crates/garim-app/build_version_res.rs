// SPDX-License-Identifier: GPL-3.0-or-later
//! Appends the version resource of `garim-app.exe` to a compiled resource
//! file (`.res`), for the MSVC linker. Windows reads it for the file's
//! properties, the task manager and the dialogs that name a program.
//!
//! Its strings are the identity the program states about itself to
//! Windows: the product's name, its maker, the copyright line and its
//! version. They are literal text by `engineering.md`'s exception for such
//! identity, the same in every language. The copyright line equals the
//! macOS bundle's `NSHumanReadableCopyright`
//! (`platform/macos/HostApp/Info.plist.in`), and a test holds it so.
//! FileDescription is the product's name alone because Windows presents
//! it as the program's name. Others set theirs so: OBS Studio,
//! `frontend/cmake/windows/obs.rc.in` at 08a2eb30 (L10-18); Zed,
//! `crates/windows_resources/src/windows_resources.rs` at 263fb111
//! (L99-104); VS Code's `@vscode/gulp-electron`, `src/win32.js` at
//! e6cf69fc (L226-236).
//!
//! The layout, the memory flags (0x0030) and the language (0x0409, US
//! English, code page 1200) are what Microsoft's resource compiler writes
//! with `/l 0x409`: the test `tests/version_resource.rs` holds this writer
//! to the compiler's output for a fixture, byte for byte. Any change of a
//! string here needs that fixture compiled again on Windows
//! (`tests/fixtures/version_resource/SOURCES.md`).
//!
//! The data is a tree of nodes. Each node: its length, its value's
//! length, its type (1 text, 0 binary), its key as UTF-16 with a NUL, zero
//! padding to a multiple of 4, its value, then its children, each starting
//! at a multiple of 4. A node's length runs to the last byte of its value
//! or of its last child, without the padding after it.
//!
//! This file is compiled twice: into the build script (`build.rs`, which
//! links the result into `garim-app.exe`) and into the test.

const RT_VERSION: u16 = 16;
const VERSION_FLAGS: u16 = 0x0030;
const LANGUAGE: u16 = 0x0409;
const PRODUCT: &str = "Garim";
const DESCRIPTION: &str = "Garim";
const COMPANY: &str = "Netwalk Studio";
const COPYRIGHT: &str = "Copyright \u{a9} 2026 Netwalk Studio. GPL-3.0-or-later.";
const INTERNAL: &str = "garim-app";
const ORIGINAL: &str = "garim-app.exe";

/// Appends the version resource (type 16, name 1, US English) for
/// `version` to `res`, a `.res` file that already begins with its empty
/// first entry. Only `res`'s length is checked, not that entry's content.
///
/// # Errors
///
/// A sentence naming the fault, with `res` left unchanged: `res` is
/// shorter than one 32-byte entry or not a multiple of 4 bytes long;
/// `version` is not exactly three decimal numbers from 0 to 65535 joined
/// by dots, with no leading zero (a pre-release or build suffix is
/// refused, as the macOS side's version rule refuses one); or a node would be
/// longer than 65,535 bytes. Never panics, whatever the input.
pub fn append_version(res: &mut Vec<u8>, version: &str) -> Result<(), String> {
    if res.len() < 32 || !res.len().is_multiple_of(4) {
        return Err(format!(
            "the resource file is {} bytes long, not a whole number of entries.",
            res.len()
        ));
    }
    let numbers = parse_version(version)?;
    let data = version_info(numbers, version)?;
    let size = u32::try_from(data.len())
        .map_err(|_| "the version resource is larger than 4 GiB.".to_owned())?;
    let mut entry = Vec::with_capacity(32 + data.len() + 3);
    entry.extend_from_slice(&size.to_le_bytes());
    entry.extend_from_slice(&32_u32.to_le_bytes());
    for half in [0xFFFF, RT_VERSION, 0xFFFF, 1] {
        entry.extend_from_slice(&half.to_le_bytes());
    }
    entry.extend_from_slice(&0_u32.to_le_bytes());
    entry.extend_from_slice(&VERSION_FLAGS.to_le_bytes());
    entry.extend_from_slice(&LANGUAGE.to_le_bytes());
    entry.extend_from_slice(&[0; 8]);
    entry.extend_from_slice(&data);
    pad4(&mut entry);
    res.extend_from_slice(&entry);
    Ok(())
}

/// The three numbers of `version`, each 0 to 65535 in ASCII decimal
/// digits with no leading zero.
fn parse_version(version: &str) -> Result<[u16; 3], String> {
    let refuse = || {
        format!(
            "the version {version:?} is not three numbers from 0 to 65535 joined by dots \
             and written without leading zeros; the Windows build takes no pre-release or \
             build suffix."
        )
    };
    let mut parts = version.split('.');
    let mut numbers = [0_u16; 3];
    for number in &mut numbers {
        let part = parts.next().ok_or_else(refuse)?;
        let leading_zero = part.len() > 1 && part.starts_with('0');
        if part.is_empty() || leading_zero || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(refuse());
        }
        *number = part.parse().map_err(|_| refuse())?;
    }
    if parts.next().is_some() {
        return Err(refuse());
    }
    Ok(numbers)
}

/// The whole tree: the fixed information, the string table, the
/// translation.
fn version_info(numbers: [u16; 3], version: &str) -> Result<Vec<u8>, String> {
    let strings = [
        string_node("CompanyName", COMPANY)?,
        string_node("FileDescription", DESCRIPTION)?,
        string_node("FileVersion", version)?,
        string_node("InternalName", INTERNAL)?,
        string_node("LegalCopyright", COPYRIGHT)?,
        string_node("OriginalFilename", ORIGINAL)?,
        string_node("ProductName", PRODUCT)?,
        string_node("ProductVersion", version)?,
    ];
    let table = node("040904B0", true, 0, &[], &children(&strings))?;
    let string_info = node("StringFileInfo", true, 0, &[], &table)?;
    let translation = node("Translation", false, 4, &[0x09, 0x04, 0xB0, 0x04], &[])?;
    let var_info = node("VarFileInfo", true, 0, &[], &translation)?;
    let fixed = fixed_info(numbers);
    node(
        "VS_VERSION_INFO",
        false,
        52,
        &fixed,
        &children(&[string_info, var_info]),
    )
}

/// `VS_FIXEDFILEINFO`: signature, structure version, the file's and the
/// product's version, the flags mask 0x3F, no flags, `VOS_NT_WINDOWS32`,
/// `VFT_APP`, no subtype and no date.
fn fixed_info([major, minor, patch]: [u16; 3]) -> Vec<u8> {
    let high = (u32::from(major) << 16) | u32::from(minor);
    let low = u32::from(patch) << 16;
    [
        0xFEEF_04BD,
        0x0001_0000,
        high,
        low,
        high,
        low,
        0x3F,
        0,
        0x0004_0004,
        1,
        0,
        0,
        0,
    ]
    .iter()
    .flat_map(|field: &u32| field.to_le_bytes())
    .collect()
}

/// A text node whose value is `text` with its NUL; its value length
/// counts UTF-16 units.
fn string_node(key: &str, text: &str) -> Result<Vec<u8>, String> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let value: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    node(key, true, to_u16(units.len())?, &value, &[])
}

/// One node: header, key, padding, value, and the children, which start
/// after padding when there are any.
fn node(
    key: &str,
    is_text: bool,
    value_len: u16,
    value: &[u8],
    children: &[u8],
) -> Result<Vec<u8>, String> {
    let mut out = vec![0; 2];
    out.extend_from_slice(&value_len.to_le_bytes());
    out.extend_from_slice(&u16::from(is_text).to_le_bytes());
    out.extend(key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    pad4(&mut out);
    out.extend_from_slice(value);
    if !children.is_empty() {
        pad4(&mut out);
        out.extend_from_slice(children);
    }
    let length = to_u16(out.len())?.to_le_bytes();
    out.splice(0..2, length);
    Ok(out)
}

/// The nodes laid one after another, each starting at a multiple of 4;
/// no padding after the last.
fn children(nodes: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for child in nodes {
        pad4(&mut out);
        out.extend_from_slice(child);
    }
    out
}

fn pad4(bytes: &mut Vec<u8>) {
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}

fn to_u16(value: usize) -> Result<u16, String> {
    u16::try_from(value)
        .map_err(|_| "a node of the version resource is longer than 65,535 bytes.".to_owned())
}

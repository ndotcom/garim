// SPDX-License-Identifier: GPL-3.0-or-later
//! The update manifest's reader on arbitrary bytes (ADR-0026): neither half
//! may panic. `verify` gets the test public key, so a seed that is the
//! signed fixture reaches the signature check's success path;
//! `parse_verified` gets the same bytes directly, so the parser is fuzzed
//! as if they had been verified, and a newer verdict's tables (macOS,
//! Windows x64 and Windows ARM64, each read by `parse_verified` after the
//! comparison) are asked for every target and for no target, and each file
//! is read field by field; `macos_payload` also gets the raw bytes
//! directly, so the table's reader is fuzzed whatever the verdict. The
//! reader's two files are compiled by path: they use nothing from
//! `garim-app`'s crate root, and depending on `garim-app` would pull its
//! window and runtime into this build.

#![no_main]

use libfuzzer_sys::fuzz_target;
use minisign_verify::PublicKey;

#[path = "../../crates/garim-app/src/updater/manifest.rs"]
mod manifest;
#[path = "../../crates/garim-app/src/updater/version.rs"]
mod version;

/// The test public key of `tests/fixtures/updater/test.pub`.
const TEST_KEY: &str = "RWT10eSkoK0IxMw97goZP9+vjKxv7QEod1zIj0XEeshoFQ9XxBs1PTDn";

/// Every answer `Payloads::of` gives: no target, then each target. `Target`
/// has no list of its own, so a new variant must be added here by hand.
const TARGETS: [Option<manifest::Target>; 4] = [
    None,
    Some(manifest::Target::MacosArm64),
    Some(manifest::Target::WindowsX64),
    Some(manifest::Target::WindowsArm64),
];

fuzz_target!(|data: &[u8]| {
    let keys: Vec<PublicKey> = PublicKey::from_base64(TEST_KEY).into_iter().collect();
    if let Ok(signed) = manifest::verify(data, &keys) {
        let _ = manifest::parse_verified(signed, "0.1.0");
    }
    if let Ok(manifest::Verdict::Newer {
        version,
        released,
        files,
    }) = manifest::parse_verified(data, "0.1.0")
    {
        let _ = (version.to_string(), released);
        for target in TARGETS {
            if let Ok(manifest::Payload::File { file, size, sha256 }) = files.of(target) {
                let _ = (file.len(), size, sha256.len());
            }
        }
    }
    let _ = manifest::macos_payload(data);
    let _ = manifest::read(data, &keys, "0.1.0-dev");
});

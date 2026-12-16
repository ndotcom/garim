// SPDX-License-Identifier: GPL-3.0-or-later
//! A release version as the update manifest writes it (ADR-0026, step 4).
//!
//! Pure. Outside `updater` it is named by the strings that format the
//! newer-version and install lines (`i18n`), by the window's install
//! states and its scripted update seam (`window`), by the bundle check
//! (`platform`), by the demo example, which builds one through the
//! public [`Version::parse`], and by the fuzz target, which compiles this
//! file by path (`fuzz/fuzz_targets/update_manifest.rs`); that is why it
//! uses nothing from `crate::`.

use std::fmt;

/// A release version: three decimal fields, compared field by field, so
/// `0.10.0` is above `0.9.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl Version {
    /// Reads `x.y.z`: exactly three fields of ASCII digits that fit a `u32`,
    /// no sign, no leading zero except a lone `0`, nothing before or after.
    /// A version it returns prints back as the same text. Never panics;
    /// any other text, the empty one included, gives `None`.
    pub fn parse(text: &str) -> Option<Version> {
        let mut fields = text.split('.').map(field);
        let version = Version {
            major: fields.next()??,
            minor: fields.next()??,
            patch: fields.next()??,
        };
        fields.next().is_none().then_some(version)
    }
}

fn field(text: &str) -> Option<u32> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let leading_zero = text.len() > 1 && text.starts_with('0');
    (digits && !leading_zero).then(|| text.parse().ok())?
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

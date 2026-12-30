// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture child's token on Windows (ADR-0032): the text the host puts
//! on the child's command line, after the token argument, so the child can
//! take its handles and check its memory. Its form is `w1` and seven
//! decimal numbers, separated by commas; the child reads it strictly and
//! refuses any other text. Safe code only, and nothing from the rest of
//! the crate, so the fuzz target compiles this file by its path.

use std::ffi::OsStr;

/// What the child needs to take its handles and check its memory; its
/// form is this backend's: `w1` and seven decimal numbers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Token {
    /// The host's process id.
    pub(super) host: u32,
    /// The section's handle value in the host.
    pub(super) section: u64,
    /// The frame event's handle value in the host.
    pub(super) frame: u64,
    /// The host-to-child event's handle value in the host.
    pub(super) to_child: u64,
    /// The child-to-host event's handle value in the host.
    pub(super) to_host: u64,
    /// The section's length in bytes.
    pub(super) section_bytes: u64,
    /// The ring's length in words.
    pub(super) ring_words: u64,
}

impl Token {
    /// The token's text.
    pub(super) fn value(&self) -> String {
        format!(
            "w1,{},{},{},{},{},{},{}",
            self.host,
            self.section,
            self.frame,
            self.to_child,
            self.to_host,
            self.section_bytes,
            self.ring_words
        )
    }

    /// Reads a token strictly: `w1`, then seven fields of decimal digits
    /// only (no sign, no space, no leading zero, so that a token read is
    /// exactly the text [`Token::value`] writes), each within `u64` and
    /// the first within `u32`, and nothing more.
    pub(super) fn parse(text: &OsStr) -> Option<Token> {
        let mut fields = text.to_str()?.split(',');
        if fields.next()? != "w1" {
            return None;
        }
        let mut numbers = [0_u64; 7];
        for number in &mut numbers {
            *number = digits(fields.next()?)?;
        }
        if fields.next().is_some() {
            return None;
        }
        let [
            host,
            section,
            frame,
            to_child,
            to_host,
            section_bytes,
            ring_words,
        ] = numbers;
        Some(Token {
            host: u32::try_from(host).ok()?,
            section,
            frame,
            to_child,
            to_host,
            section_bytes,
            ring_words,
        })
    }
}

fn digits(field: &str) -> Option<u64> {
    if field.is_empty()
        || (field.len() > 1 && field.starts_with('0'))
        || !field.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    field.parse().ok()
}

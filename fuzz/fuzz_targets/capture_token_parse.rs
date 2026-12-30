// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows capture child's token (ADR-0032), the text it reads from its
//! command line: reading any input may not panic, and a text that is read
//! is exactly the text the token writes, which reads back the same. Input:
//! the bytes as the text, when they are UTF-8. The token's file is compiled
//! by path: it uses nothing but `std`, and it lives in a module that exists
//! only on Windows.

#![no_main]

use std::ffi::OsStr;

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/garim-capture/src/windows/process/token.rs"]
mod token;

use token::Token;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Some(token) = Token::parse(OsStr::new(text)) else {
        return;
    };
    let written = token.value();
    assert_eq!(written, text);
    assert_eq!(Token::parse(OsStr::new(&written)), Some(token));
});

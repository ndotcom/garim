// SPDX-License-Identifier: GPL-3.0-or-later
//! The start's pure parts (the token, the command line) and the watch on a
//! real process.

use std::ffi::{OsStr, OsString};

use super::super::spawn::{
    EXIT_TERMINATED, Hooks, ProcessWatch, TOKEN_ARGUMENT, Token, command_line, start_child,
};
use super::super::sys;
use super::ended_process;
use crate::process::seams::Exited;

fn token() -> Token {
    Token {
        host: 4242,
        section: 0x1A4,
        frame: 0x1A8,
        to_child: 0x1AC,
        to_host: 0x1B0,
        section_bytes: 12_288,
        ring_words: 488,
    }
}

#[test]
fn the_token_reads_back_as_written() {
    let written = token().value();
    assert_eq!(written, "w1,4242,420,424,428,432,12288,488");
    assert_eq!(Token::parse(OsStr::new(&written)), Some(token()));
}

#[test]
fn a_wrong_token_is_refused() {
    let wrong = [
        "",
        "w1",
        "w1,4242,420,424,428,432,12288",
        "w1,4242,420,424,428,432,12288,488,1",
        "w2,4242,420,424,428,432,12288,488",
        "w1,4242,420,424,428,432,12288,x",
        "w1,+4242,420,424,428,432,12288,488",
        "w1, 4242,420,424,428,432,12288,488",
        "w1,4242,420,424,428,432,12288,488 ",
        "w1,4242,,424,428,432,12288,488",
        "w1,4242,420,424,428,432,12288,18446744073709551616",
        "w1,4294967296,420,424,428,432,12288,488",
        "W1,4242,420,424,428,432,12288,488",
        "w1,04242,420,424,428,432,12288,488",
        "w1,4242,420,424,428,432,12288,0488",
        "w1,4242,00,424,428,432,12288,488",
    ];
    for token in wrong {
        assert_eq!(Token::parse(OsStr::new(token)), None, "{token:?}");
    }
}

#[test]
fn a_zero_field_is_read_as_written() {
    let text = "w1,4242,0,424,428,432,12288,488";
    let zero = Token {
        section: 0,
        ..token()
    };
    assert_eq!(Token::parse(OsStr::new(text)), Some(zero));
    assert_eq!(zero.value(), text);
}

#[test]
fn the_command_line_quotes_the_path_and_ends_with_the_token() {
    let line = command_line(
        OsStr::new(r"C:\Program Files\Garim\Garim.exe"),
        &[],
        &token(),
    )
    .unwrap();
    assert_eq!(
        line,
        OsString::from(format!(
            r#""C:\Program Files\Garim\Garim.exe" {TOKEN_ARGUMENT}{}"#,
            token().value()
        ))
    );
}

#[test]
fn a_trailing_backslash_is_doubled_before_the_closing_quote() {
    let line = command_line(OsStr::new(r"C:\odd\"), &[], &token()).unwrap();
    assert!(line.to_string_lossy().starts_with(r#""C:\odd\\" "#));
}

#[test]
fn the_helpers_word_goes_between_the_path_and_the_token() {
    let word = [OsString::from("--role=windows-child")];
    let line = command_line(OsStr::new(r"C:\h.exe"), &word, &token()).unwrap();
    assert!(
        line.to_string_lossy()
            .starts_with(r#""C:\h.exe" --role=windows-child --capture-process="#)
    );
}

#[test]
fn a_quote_in_the_path_or_a_space_in_a_word_is_refused() {
    assert_eq!(
        command_line(OsStr::new(r#"C:\a"b.exe"#), &[], &token()),
        None
    );
    let spaced = [OsString::from("two words")];
    assert_eq!(
        command_line(OsStr::new(r"C:\h.exe"), &spaced, &token()),
        None
    );
    let quoted = [OsString::from("a\"b")];
    assert_eq!(
        command_line(OsStr::new(r"C:\h.exe"), &quoted, &token()),
        None
    );
    let empty = [OsString::new()];
    assert_eq!(
        command_line(OsStr::new(r"C:\h.exe"), &empty, &token()),
        None
    );
}

#[test]
fn a_watch_on_an_ended_process_says_exited_and_terminate_is_harmless() {
    let watch = ProcessWatch::new(ended_process());
    assert!(watch.has_exited());
    assert!(watch.wait(std::time::Duration::ZERO));
    watch.terminate();
    watch.terminate();
    assert_ne!(sys::exit_code(watch.process()), Some(EXIT_TERMINATED));
}

#[test]
fn a_refused_executable_is_a_start_error() {
    // A directory is no executable: `CreateProcessW` refuses it and no
    // process exists.
    let exe = std::env::current_exe().unwrap();
    let directory = exe.parent().unwrap().as_os_str().to_owned();
    let line = command_line(&directory, &[], &token()).unwrap();
    let job = sys::job_kill_on_close().unwrap();
    assert!(start_child(&directory, &line, &job, &Hooks::NONE).is_err());
}

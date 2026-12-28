// SPDX-License-Identifier: GPL-3.0-or-later
//! The check at start's verdict, its team and its holder. The teams here
//! are made up.

use crate::updater::{SelfCheck, SelfOff, SelfVerdict, Team, UpdateHandle};

const MADE_UP: &str = "ABCDE12345";

#[test]
fn the_team_rule() {
    assert_eq!(
        Team::parse(MADE_UP).map(|t| t.as_str().to_owned()),
        Some(MADE_UP.to_owned())
    );
    assert!(Team::parse("0123456789").is_some());
    for refused in [
        "",
        "ABCDE1234",
        "ABCDE123456",
        "abcde12345",
        "ABCDE 2345",
        "ABCDÉ1234",
        "ABCDE1234\n",
        "ABCDE-2345",
    ] {
        assert!(Team::parse(refused).is_none(), "{refused:?}");
    }
}

#[test]
fn a_teams_debug_text_does_not_hold_the_team() {
    let team = Team::parse(MADE_UP).unwrap();
    let text = format!("{team:?}");
    assert!(!text.contains(MADE_UP), "{text}");
    let verdict = format!("{:?}", SelfVerdict::Passed { team });
    assert!(!verdict.contains(MADE_UP), "{verdict}");
}

#[test]
fn a_holder_starts_pending() {
    assert_eq!(SelfCheck::default().verdict(), SelfVerdict::Pending);
}

#[test]
fn a_holder_gives_back_what_was_set() {
    let holder = SelfCheck::default();
    holder.set(SelfVerdict::Off(SelfOff::Bundle(-67050)));
    assert_eq!(holder.verdict(), SelfVerdict::Off(SelfOff::Bundle(-67050)));
    let team = Team::parse(MADE_UP).unwrap();
    holder.set(SelfVerdict::Passed { team: team.clone() });
    assert_eq!(holder.verdict(), SelfVerdict::Passed { team });
}

/// Every `.rs` file under `dir`, at any depth, but none under a `tests`
/// directory (those are test code).
fn product_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                product_files(&path, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// `text`'s product code by lines, comments gone and test items removed
/// wherever they stand ([`crate::window::test_support::product_lines`]).
fn product_lines(text: &str) -> Vec<String> {
    crate::window::test_support::product_lines(text)
}

/// `SelfCheck::set` is exported only because the check at start, in
/// `platform`, writes the verdict; nothing else in the product may.
#[test]
fn only_the_check_at_start_sets_the_verdict() {
    // Built in pieces, so this test's own text is not a match.
    let calls = [concat!("holder", ".set("), concat!(".set(", "SelfVerdict")];
    let split =
        product_lines("a\r\nholder.set(x);\r\n#[cfg(test)]\r\nfn t() { b.set(y); }\r\nc();\r\n");
    let has = |text: &str| split.iter().any(|line| line.contains(text));
    assert!(has("holder.set(x);") && has("c();"), "{split:?}");
    assert!(!has("b.set(y);"), "{split:?}");

    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    product_files(&src, &mut files);
    let mut setters: Vec<String> = files
        .iter()
        .filter(|file| {
            let text = std::fs::read_to_string(file).unwrap();
            product_lines(&text)
                .iter()
                .any(|line| calls.iter().any(|call| line.contains(call)))
        })
        .map(|file| {
            file.strip_prefix(&src)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    setters.sort();
    assert_eq!(setters, ["platform/self_check.rs"]);
}

#[test]
fn the_update_handle_hands_out_one_holder() {
    let handle = UpdateHandle::new(true, None, crate::updater::Unasked::BySelfCheck);
    let (first, second) = (handle.self_check(), handle.clone().self_check());
    assert_eq!(second.verdict(), SelfVerdict::Pending);
    first.set(SelfVerdict::Off(SelfOff::Spawn));
    assert_eq!(second.verdict(), SelfVerdict::Off(SelfOff::Spawn));
}

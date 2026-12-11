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

#[test]
fn the_update_handle_hands_out_one_holder() {
    let handle = UpdateHandle::new();
    let (first, second) = (handle.self_check(), handle.clone().self_check());
    assert_eq!(second.verdict(), SelfVerdict::Pending);
    first.set(SelfVerdict::Off(SelfOff::Spawn));
    assert_eq!(second.verdict(), SelfVerdict::Off(SelfOff::Spawn));
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The check at start (ADR-0029): whether this run is the signed,
//! notarized Garim of the developer team its bundle names. The sequence,
//! the requirement's text, the panic boundary and the log line live here,
//! with no `unsafe` and nothing per system, so they are tested on every
//! system; the system calls behind [`Signing`] are macOS's
//! (`platform/macos.rs`), the only caller in the product.
//!
//! Invariants: the team is read from the running bundle and checked
//! against the release script's rule before anything is asked of the
//! system; the bundle on disk is checked only after the running code has
//! passed; nothing is written, nothing connects (both checks are made with
//! the system's no-network flag), and the log line carries a fixed word
//! and the system's status code, never a path or the team.

use std::panic::{self, AssertUnwindSafe};

use crate::updater::{SelfCheck, SelfOff, SelfVerdict, Team};

/// The information dictionary's key that names the developer team; the
/// release script writes it (`platform/macos/scripts/lib-update-entry.sh`).
pub(super) const TEAM_KEY: &str = "GarimDeveloperTeam";

/// Garim's bundle identifier, fixed here and never read from the bundle
/// being checked, as in the release script.
pub(super) const APP_ID: &str = "me.netwalk.garim";

/// The code requirement a release of `team` satisfies: the release
/// script's text, which ADR-0029 writes out in full (`anchor apple
/// generic` alone would also accept development signatures).
pub(super) fn requirement(team: &Team) -> String {
    format!(
        "identifier \"{APP_ID}\" and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = \"{}\" and notarized",
        team.as_str()
    )
}

/// What the check at start asks of the system. One product implementation
/// (macOS); tests script it.
pub(super) trait Signing {
    /// The string under [`TEAM_KEY`] in the running bundle's information
    /// dictionary, if there is one.
    fn team_entry(&self) -> Option<String>;
    /// The running code against `requirement`.
    fn check_running(&self, requirement: &str) -> Result<(), CheckError>;
    /// The running code's bundle on disk against `requirement`.
    fn check_bundle(&self, requirement: &str) -> Result<(), CheckError>;
}

/// Why one of [`Signing`]'s checks did not pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CheckError {
    /// The system did not accept the requirement's text.
    RequirementText,
    /// The running code lies in no application bundle.
    NotABundle,
    /// The system's status code for a check that failed.
    Status(i32),
}

/// The verdict of `signing`: the team entry first, then the running code,
/// then, only if that passed, the bundle on disk, each against the
/// requirement built from the entry.
pub(super) fn verdict_of(signing: &dyn Signing) -> SelfVerdict {
    let Some(entry) = signing.team_entry() else {
        return SelfVerdict::Off(SelfOff::NoTeamEntry);
    };
    let Some(team) = Team::parse(&entry) else {
        return SelfVerdict::Off(SelfOff::BadTeamEntry);
    };
    let requirement = requirement(&team);
    let off = |error, status: fn(i32) -> SelfOff| {
        SelfVerdict::Off(match error {
            CheckError::RequirementText => SelfOff::RequirementText,
            CheckError::NotABundle => SelfOff::NotABundle,
            CheckError::Status(code) => status(code),
        })
    };
    if let Err(error) = signing.check_running(&requirement) {
        return off(error, SelfOff::RunningCode);
    }
    if let Err(error) = signing.check_bundle(&requirement) {
        return off(error, SelfOff::Bundle);
    }
    SelfVerdict::Passed { team }
}

/// `job`'s verdict, or [`SelfOff::Panicked`] when it panics: a panic in
/// the check never reaches the thread that runs it.
pub(super) fn caught(job: impl FnOnce() -> SelfVerdict) -> SelfVerdict {
    panic::catch_unwind(AssertUnwindSafe(job)).unwrap_or(SelfVerdict::Off(SelfOff::Panicked))
}

/// Logs the verdict in one line, a fixed word and a status code, then
/// leaves it in `holder`.
pub(super) fn finish(holder: &SelfCheck, verdict: SelfVerdict) {
    tracing::info!(
        verdict = word(&verdict),
        code = code(&verdict),
        "the check at start finished"
    );
    holder.set(verdict);
}

/// What the log says of `verdict`: a fixed word, never a value's text.
fn word(verdict: &SelfVerdict) -> &'static str {
    match verdict {
        SelfVerdict::Pending => "pending",
        SelfVerdict::Passed { .. } => "passed",
        SelfVerdict::Off(off) => match off {
            SelfOff::NoTeamEntry => "off: no team entry",
            SelfOff::BadTeamEntry => "off: bad team entry",
            SelfOff::RequirementText => "off: requirement text",
            SelfOff::RunningCode(_) => "off: running code",
            SelfOff::NotABundle => "off: not a bundle",
            SelfOff::Bundle(_) => "off: bundle",
            SelfOff::Panicked => "off: panicked",
            SelfOff::Spawn => "off: spawn",
        },
    }
}

/// The system's status code of a failed check, else 0.
fn code(verdict: &SelfVerdict) -> i32 {
    match verdict {
        SelfVerdict::Off(SelfOff::RunningCode(code) | SelfOff::Bundle(code)) => *code,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::Path;

    /// A made-up team; no test uses a real one.
    const MADE_UP: &str = "ABCDE12345";

    fn team() -> Team {
        Team::parse(MADE_UP).unwrap()
    }

    /// `text`'s lines, CRLF read as LF.
    fn lines_of(text: &str) -> Vec<String> {
        text.replace("\r\n", "\n")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The release script's lines.
    fn script_lines() -> Vec<String> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../platform/macos/scripts/lib-update-entry.sh");
        lines_of(&std::fs::read_to_string(path).unwrap())
    }

    /// The script read as checked out with either line ending.
    #[test]
    fn the_requirement_is_the_release_scripts_text() {
        for ending in ["\n", "\r\n"] {
            let lines = lines_of(&script_lines().join(ending));
            let marker = "printf -v update_requirement '=";
            let line = lines
                .iter()
                .find(|line| line.contains(marker))
                .expect("the requirement's line");
            let format = &line[line.find(marker).unwrap() + marker.len()..];
            let format = &format[..format.rfind('\'').unwrap()];
            assert_eq!(format.matches("%s").count(), 2, "{format}");
            let filled = format.replacen("%s", APP_ID, 1).replacen("%s", MADE_UP, 1);
            assert_eq!(filled, requirement(&team()));
        }
    }

    #[test]
    fn the_key_and_the_identifier_are_the_scripts() {
        let lines = script_lines();
        let has = |line: String| lines.iter().filter(|l| **l == line).count();
        assert_eq!(has(format!("DEVELOPER_TEAM_KEY={TEAM_KEY}")), 1);
        assert_eq!(has(format!("UPDATE_APP_ID={APP_ID}")), 1);
    }

    /// A scripted system: its answers, and every call it was asked, with
    /// the requirement it was handed.
    struct Scripted {
        entry: Option<&'static str>,
        running: Result<(), CheckError>,
        bundle: Result<(), CheckError>,
        calls: RefCell<Vec<(&'static str, String)>>,
    }

    impl Scripted {
        fn new(entry: Option<&'static str>) -> Scripted {
            Scripted {
                entry,
                running: Ok(()),
                bundle: Ok(()),
                calls: RefCell::new(Vec::new()),
            }
        }

        fn asked(&self) -> Vec<&'static str> {
            self.calls.borrow().iter().map(|(call, _)| *call).collect()
        }
    }

    impl Signing for Scripted {
        fn team_entry(&self) -> Option<String> {
            self.calls.borrow_mut().push(("team_entry", String::new()));
            self.entry.map(str::to_owned)
        }

        fn check_running(&self, requirement: &str) -> Result<(), CheckError> {
            let call = ("check_running", requirement.to_owned());
            self.calls.borrow_mut().push(call);
            self.running
        }

        fn check_bundle(&self, requirement: &str) -> Result<(), CheckError> {
            let call = ("check_bundle", requirement.to_owned());
            self.calls.borrow_mut().push(call);
            self.bundle
        }
    }

    #[test]
    fn no_entry_is_no_team_entry_and_asks_nothing_else() {
        let system = Scripted::new(None);
        assert_eq!(verdict_of(&system), SelfVerdict::Off(SelfOff::NoTeamEntry));
        assert_eq!(system.asked(), ["team_entry"]);
    }

    #[test]
    fn a_bad_entry_is_refused_before_any_check() {
        for entry in ["abcde12345", "ABCDE1234", "", "ABCDE12345 "] {
            let system = Scripted::new(Some(entry));
            assert_eq!(
                verdict_of(&system),
                SelfVerdict::Off(SelfOff::BadTeamEntry),
                "{entry:?}"
            );
            assert_eq!(system.asked(), ["team_entry"]);
        }
    }

    #[test]
    fn a_requirement_text_that_does_not_parse_is_off() {
        let mut system = Scripted::new(Some(MADE_UP));
        system.running = Err(CheckError::RequirementText);
        let verdict = verdict_of(&system);
        assert_eq!(verdict, SelfVerdict::Off(SelfOff::RequirementText));
        assert_eq!(system.asked(), ["team_entry", "check_running"]);
        let mut system = Scripted::new(Some(MADE_UP));
        system.bundle = Err(CheckError::RequirementText);
        let verdict = verdict_of(&system);
        assert_eq!(verdict, SelfVerdict::Off(SelfOff::RequirementText));
    }

    #[test]
    fn a_failed_running_check_skips_the_bundle_check() {
        let mut system = Scripted::new(Some(MADE_UP));
        system.running = Err(CheckError::Status(-67050));
        let verdict = verdict_of(&system);
        assert_eq!(verdict, SelfVerdict::Off(SelfOff::RunningCode(-67050)));
        assert_eq!(system.asked(), ["team_entry", "check_running"]);
    }

    #[test]
    fn a_failed_bundle_check_is_off_with_its_status() {
        let mut system = Scripted::new(Some(MADE_UP));
        system.bundle = Err(CheckError::Status(-67062));
        let verdict = verdict_of(&system);
        assert_eq!(verdict, SelfVerdict::Off(SelfOff::Bundle(-67062)));
        let asked = ["team_entry", "check_running", "check_bundle"];
        assert_eq!(system.asked(), asked);
    }

    #[test]
    fn a_path_that_is_no_bundle_is_off() {
        let mut system = Scripted::new(Some(MADE_UP));
        system.bundle = Err(CheckError::NotABundle);
        assert_eq!(verdict_of(&system), SelfVerdict::Off(SelfOff::NotABundle));
        let mut system = Scripted::new(Some(MADE_UP));
        system.running = Err(CheckError::NotABundle);
        assert_eq!(verdict_of(&system), SelfVerdict::Off(SelfOff::NotABundle));
        assert_eq!(system.asked(), ["team_entry", "check_running"]);
    }

    #[test]
    fn both_passing_is_passed_with_the_team() {
        let system = Scripted::new(Some(MADE_UP));
        assert_eq!(verdict_of(&system), SelfVerdict::Passed { team: team() });
    }

    #[test]
    fn both_checks_are_handed_the_same_requirement() {
        let system = Scripted::new(Some(MADE_UP));
        verdict_of(&system);
        let calls = system.calls.borrow();
        let handed: Vec<&str> = calls[1..].iter().map(|(_, r)| r.as_str()).collect();
        assert_eq!(handed, [requirement(&team()), requirement(&team())]);
    }

    #[test]
    fn a_check_that_panics_is_off_and_the_caller_goes_on() {
        let verdict = caught(|| panic!("a check that panics"));
        assert_eq!(verdict, SelfVerdict::Off(SelfOff::Panicked));
        let holder = SelfCheck::default();
        finish(&holder, caught(|| panic!("a check that panics")));
        assert_eq!(holder.verdict(), SelfVerdict::Off(SelfOff::Panicked));
    }

    #[test]
    fn the_log_line_is_a_word_and_a_code() {
        let holder = SelfCheck::default();
        let text = crate::test_log::captured(|| {
            finish(&holder, SelfVerdict::Passed { team: team() });
        });
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("verdict=\"passed\" code=0"), "{text}");
        assert!(!text.contains(MADE_UP), "{text}");
        assert_eq!(holder.verdict(), SelfVerdict::Passed { team: team() });
        let text = crate::test_log::captured(|| {
            finish(&holder, SelfVerdict::Off(SelfOff::Bundle(-67050)));
        });
        assert!(
            text.contains("verdict=\"off: bundle\" code=-67050"),
            "{text}"
        );
    }

    #[test]
    fn every_verdict_has_its_word() {
        let cases = [
            (SelfVerdict::Pending, "pending", 0),
            (SelfVerdict::Passed { team: team() }, "passed", 0),
            (
                SelfVerdict::Off(SelfOff::NoTeamEntry),
                "off: no team entry",
                0,
            ),
            (
                SelfVerdict::Off(SelfOff::BadTeamEntry),
                "off: bad team entry",
                0,
            ),
            (
                SelfVerdict::Off(SelfOff::RequirementText),
                "off: requirement text",
                0,
            ),
            (
                SelfVerdict::Off(SelfOff::RunningCode(-1)),
                "off: running code",
                -1,
            ),
            (
                SelfVerdict::Off(SelfOff::NotABundle),
                "off: not a bundle",
                0,
            ),
            (SelfVerdict::Off(SelfOff::Bundle(-2)), "off: bundle", -2),
            (SelfVerdict::Off(SelfOff::Panicked), "off: panicked", 0),
            (SelfVerdict::Off(SelfOff::Spawn), "off: spawn", 0),
        ];
        for (verdict, expected, status) in cases {
            assert_eq!((word(&verdict), code(&verdict)), (expected, status));
        }
    }
}

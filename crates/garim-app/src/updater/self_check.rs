// SPDX-License-Identifier: GPL-3.0-or-later
//! The check at start's verdict (ADR-0029): whether this run of Garim is
//! the signed, notarized Garim of the developer team its bundle names, and
//! so may update itself. The check is made once per run, on a thread of its
//! own, by the macOS code in `platform`; its verdict is held here, where
//! the update code reads it. Until it is set, and on every system where no
//! check is made, the verdict is [`SelfVerdict::Pending`], which permits
//! nothing.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

/// Whether this run of Garim may update itself: the result of the check at
/// start. It speaks of the signature only (a signed Garim run from any
/// folder passes); where Garim runs from is the install's own condition.
/// Only [`SelfVerdict::Passed`] permits anything; every other value means off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SelfVerdict {
    /// The check has not finished, or is never made on this system.
    #[default]
    Pending,
    /// The running code and its bundle satisfy the release's requirement
    /// for the developer team the bundle names.
    Passed {
        /// The developer team the bundle names; for the install's check of a successor.
        team: Team,
    },
    /// This run does not update itself.
    Off(SelfOff),
}

/// Why a run does not update itself. A kind, and for a failed check the
/// system's status code; never a path, a team or the system's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfOff {
    /// The bundle's information dictionary has no developer team entry
    /// (every unsigned and development build).
    NoTeamEntry,
    /// The entry is not ten characters of `A-Z0-9`.
    BadTeamEntry,
    /// The system did not accept the requirement's text.
    RequirementText,
    /// The running code does not satisfy the requirement; the system's status.
    RunningCode(i32),
    /// The running code lies in no application bundle.
    NotABundle,
    /// The bundle on disk does not satisfy the requirement; the system's status.
    Bundle(i32),
    /// The check panicked; the panic was caught on its thread.
    Panicked,
    /// The check's thread could not be started.
    Spawn,
}

/// A developer team identifier: ten characters of `A-Z0-9`. Its `Debug`
/// text does not show it, and it has no `Display`, so no log line can
/// carry it.
#[derive(Clone, PartialEq, Eq)]
pub struct Team(String);

impl Team {
    /// `text` as a team when it is exactly ten bytes, each `A-Z` or `0-9`
    /// (the release script's rule); `None` otherwise.
    pub fn parse(text: &str) -> Option<Team> {
        let valid = text.len() == 10
            && text
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
        valid.then(|| Team(text.to_owned()))
    }

    /// The identifier's text, for building the requirement. Never log it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Team {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Team(…)")
    }
}

/// Where the check at start leaves its verdict. Cheap to clone; every
/// clone sees the same verdict.
#[derive(Clone, Default)]
pub struct SelfCheck {
    verdict: Arc<Mutex<SelfVerdict>>,
}

impl SelfCheck {
    /// Sets the verdict. Only the check at start may call this
    /// (`platform/self_check.rs`, pinned by a source-text test). It is
    /// exported because that check, in `platform`, writes it, and an item of
    /// this file that only macOS reaches cannot be crate-private without
    /// being unreached, and so warned of, on the other systems.
    pub fn set(&self, verdict: SelfVerdict) {
        *self.verdict.lock().unwrap_or_else(PoisonError::into_inner) = verdict;
    }

    /// The verdict as it stands; what the automatic update check asks.
    /// Never blocks for long and never fails.
    pub fn verdict(&self) -> SelfVerdict {
        self.verdict
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

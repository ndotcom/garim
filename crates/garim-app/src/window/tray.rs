// SPDX-License-Identifier: GPL-3.0-or-later
//! The tray as the window uses it, without any system's types: what it is
//! asked to show ([`Shown`]), what the user chose in its menu
//! ([`TrayEvent`]), the handle a system's tray implements
//! ([`TrayHandle`], built by `crate::platform::build_tray`), and
//! [`TrayState`], which hands the handle only what changed.
//!
//! Invariants:
//! - [`Shown`] can carry an application's name in its sentence, so it has
//!   no `Debug` and is never logged.
//! - A view is handed to the handle until it took, and then not again: a
//!   tray's update may cost a call into the system's menu bar or shell. A
//!   view the system did not take is tried again, at most twice per
//!   [`TRAY_POLL`]; a different view goes at once.

use std::time::{Duration, Instant};

use crate::view_model::tray::{Glyph, TrayPresence};

/// How often the app looks after the tray when nothing else wakes it:
/// `logic` asks for a pass this often, so the tray follows the keeper
/// while no `ui` runs: eframe gives a hidden or minimised window logic
/// passes only when one was asked for (`eframe-0.37.0/src/native/run.rs`).
/// LinuxBroadcast asks from its `logic` every 150 ms while minimised
/// (`crates/app/src/ui/mod.rs`); 500 ms keeps the tray within a second of
/// the state at two wake-ups a second. A shown window asks for its own
/// earlier repaint (`window::app`'s `REPAINT`) only while a loop exists,
/// an app reads Garim Camera, a bare face may be or was sent, or the
/// update notice is drawn (`view_model::camera_pace`); a still screen is
/// drawn at this poll, and the keeper wakes it when the loop's phase
/// changes (`Keeper::set_wake`).
///
/// The ceiling: while the window is not drawn (hidden, minimised or
/// covered), a change of state, a bare face being sent included, reaches
/// the tray within one poll plus eframe's floor for a window that is not
/// visible (`INVISIBLE_WINDOW_REPAINT_INTERVAL`, 100 ms, `run.rs`), about
/// 600 ms. Just after the window stopped being drawn, the first logic pass
/// (asked for by the last drawn pass, so within that floor) leaves the
/// tray to that drawn pass, which adds at most one floor: about 700 ms.
/// Both are under the plan's one second. That ceiling holds for a show
/// that takes; a view the tray refused is tried again at the next pass at
/// least half a poll later, so each refusal adds up to one poll.
pub(crate) const TRAY_POLL: Duration = Duration::from_millis(500);

/// What the tray is asked to show: the glyph, and the state sentence that
/// is both the tooltip and the menu's first line. Compared to skip
/// unchanged updates.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) glyph: Glyph,
    pub(crate) sentence: String,
}

/// Defined in `platform`, the one module where the systems' differences
/// (here: which systems send events yet) may be written.
pub(crate) use crate::platform::TrayEvent;

/// The tray as the app uses it. Two implementations: the system's
/// (`crate::platform`) and the tests' recording one.
pub(crate) trait TrayHandle {
    /// Shows `shown`; false when the system did not take all of it, in
    /// which case [`TrayState`] tries the same view again later.
    fn show(&mut self, shown: &Shown) -> bool;
    /// The events queued since the last call, oldest first.
    fn events(&mut self) -> Vec<TrayEvent>;
    /// Whether the system is known to hold the icon. That is not proof that
    /// anyone can see it: what `Present` rests on is each system's (its
    /// tray's doc says).
    fn presence(&self) -> TrayPresence;
    /// Lets the system's tray follow what changes outside Garim (the
    /// taskbar's theme). Called at most once per half [`TRAY_POLL`].
    fn refresh(&mut self);
}

/// The tray's handle, what it took last and what it refused.
pub(crate) struct TrayState {
    handle: Box<dyn TrayHandle>,
    /// The view the tray last took in full; `None` after any show that
    /// did not take (the tray may then show parts of two views).
    last_taken: Option<Shown>,
    /// The view whose show last failed, and when.
    failed: Option<(Shown, Instant)>,
    /// When the handle was last refreshed.
    refreshed: Option<Instant>,
}

impl TrayState {
    pub(crate) fn new(handle: Box<dyn TrayHandle>) -> TrayState {
        TrayState {
            handle,
            last_taken: None,
            failed: None,
            refreshed: None,
        }
    }

    /// Hands `shown` to the tray at `now`, unless the tray already took
    /// it, or it is the view that failed less than half a [`TRAY_POLL`]
    /// ago. Half the poll: the app asks for a pass every poll, and a wake
    /// that comes a little early must not push the retry to the next one.
    pub(crate) fn show(&mut self, shown: Shown, now: Instant) {
        if self.last_taken.as_ref() == Some(&shown) {
            return;
        }
        let waiting = self.failed.as_ref().is_some_and(|(failed, at)| {
            *failed == shown && now.saturating_duration_since(*at) < TRAY_POLL / 2
        });
        if waiting {
            return;
        }
        if self.handle.show(&shown) {
            self.last_taken = Some(shown);
            self.failed = None;
        } else {
            self.last_taken = None;
            self.failed = Some((shown, now));
        }
    }

    /// The handle's answer: whether the system is known to hold the icon.
    pub(crate) fn presence(&self) -> TrayPresence {
        self.handle.presence()
    }

    /// Refreshes the handle at `now`, unless it was refreshed less than
    /// half a [`TRAY_POLL`] ago.
    pub(crate) fn refresh(&mut self, now: Instant) {
        let recent = self
            .refreshed
            .is_some_and(|at| now.saturating_duration_since(at) < TRAY_POLL / 2);
        if !recent {
            self.refreshed = Some(now);
            self.handle.refresh();
        }
    }

    /// The events queued since the last call, oldest first.
    pub(crate) fn events(&mut self) -> Vec<TrayEvent> {
        self.handle.events()
    }
}

#[cfg(test)]
pub(crate) mod recording {
    //! A tray that records what it was shown and hands out the events a
    //! test queued.

    use std::cell::RefCell;
    use std::rc::Rc;

    use super::{Shown, TrayEvent, TrayHandle, TrayPresence};

    /// What the recording tray saw, shared with the test.
    #[derive(Default)]
    pub(crate) struct Record {
        /// Every view it was handed, taken or not.
        pub(crate) shown: Vec<Shown>,
        pub(crate) queued: Vec<TrayEvent>,
        /// When true, shows do not take.
        pub(crate) refuse: bool,
        /// When true, the presence is `Unknown`; else `Present`.
        pub(crate) unknown: bool,
        /// When true, the presence is also `Unknown` until a show has been
        /// recorded, as Windows' tray answers before its first show.
        pub(crate) unknown_until_shown: bool,
        /// How many times it was refreshed.
        pub(crate) refreshed: usize,
    }

    /// The recording tray; its [`Record`] is shared with the test.
    pub(crate) struct Recording(pub(crate) Rc<RefCell<Record>>);

    impl TrayHandle for Recording {
        fn show(&mut self, shown: &Shown) -> bool {
            let mut record = self.0.borrow_mut();
            record.shown.push(shown.clone());
            !record.refuse
        }

        fn events(&mut self) -> Vec<TrayEvent> {
            std::mem::take(&mut self.0.borrow_mut().queued)
        }

        fn presence(&self) -> TrayPresence {
            let record = self.0.borrow();
            if record.unknown || (record.unknown_until_shown && record.shown.is_empty()) {
                TrayPresence::Unknown
            } else {
                TrayPresence::Present
            }
        }

        fn refresh(&mut self) {
            self.0.borrow_mut().refreshed += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::recording::{Record, Recording};
    use super::*;

    fn shown(glyph: Glyph, sentence: &str) -> Shown {
        Shown {
            glyph,
            sentence: sentence.to_owned(),
        }
    }

    fn recorded() -> (Rc<RefCell<Record>>, TrayState) {
        let record = Rc::new(RefCell::new(Record::default()));
        let state = TrayState::new(Box::new(Recording(Rc::clone(&record))));
        (record, state)
    }

    fn told(record: &RefCell<Record>) -> Vec<String> {
        let record = record.borrow();
        record.shown.iter().map(|it| it.sentence.clone()).collect()
    }

    fn refuse(record: &RefCell<Record>, refuse: bool) {
        record.borrow_mut().refuse = refuse;
    }

    #[test]
    fn the_state_forwards_only_changes() {
        let (record, mut state) = recorded();
        let now = Instant::now();
        let resting = shown(Glyph::HollowMask, "Resting");
        let covered = shown(Glyph::SolidMask, "Face covered");
        let same_glyph = shown(Glyph::SolidMask, "Face covered · Zoom");
        for each in [
            &resting,
            &resting,
            &covered,
            &covered,
            &same_glyph,
            &resting,
        ] {
            state.show(each.clone(), now);
        }
        let told = &record.borrow().shown;
        assert_eq!(told.len(), 4);
        assert!(told[0] == resting && told[1] == covered);
        assert!(told[2] == same_glyph && told[3] == resting);
    }

    #[test]
    fn a_show_that_took_is_not_sent_again() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        let a = shown(Glyph::HollowMask, "A");
        for later in [Duration::ZERO, TRAY_POLL, TRAY_POLL * 10] {
            state.show(a.clone(), t0 + later);
        }
        assert_eq!(told(&record), ["A"]);
    }

    #[test]
    fn a_failed_show_is_retried_on_the_next_call() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        let a = shown(Glyph::HollowMask, "A");
        refuse(&record, true);
        state.show(a.clone(), t0);
        refuse(&record, false);
        state.show(a.clone(), t0 + TRAY_POLL / 2);
        assert_eq!(told(&record), ["A", "A"]);
        // It took: not sent again.
        state.show(a, t0 + TRAY_POLL);
        assert_eq!(told(&record), ["A", "A"]);
    }

    #[test]
    fn a_failed_show_is_not_retried_before_the_poll_interval() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        let a = shown(Glyph::HollowMask, "A");
        refuse(&record, true);
        state.show(a.clone(), t0);
        state.show(a.clone(), t0);
        state.show(a, t0 + TRAY_POLL / 2 - Duration::from_nanos(1));
        assert_eq!(told(&record), ["A"]);
    }

    #[test]
    fn a_view_refused_again_waits_from_its_last_try() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        let a = shown(Glyph::HollowMask, "A");
        refuse(&record, true);
        state.show(a.clone(), t0);
        state.show(a.clone(), t0 + TRAY_POLL / 2);
        assert_eq!(told(&record).len(), 2);
        state.show(a.clone(), t0 + TRAY_POLL - Duration::from_nanos(1));
        assert_eq!(told(&record).len(), 2);
        state.show(a, t0 + TRAY_POLL);
        assert_eq!(told(&record).len(), 3);
    }

    #[test]
    fn a_different_view_after_a_failed_show_is_sent_at_once() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        refuse(&record, true);
        state.show(shown(Glyph::HollowMask, "A"), t0);
        state.show(shown(Glyph::SolidMask, "B"), t0);
        assert_eq!(told(&record), ["A", "B"]);
    }

    #[test]
    fn a_view_that_took_before_a_failed_one_is_sent_again() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        let a = shown(Glyph::HollowMask, "A");
        state.show(a.clone(), t0);
        refuse(&record, true);
        state.show(shown(Glyph::SolidMask, "B"), t0);
        refuse(&record, false);
        state.show(a, t0);
        assert_eq!(told(&record), ["A", "B", "A"]);
    }

    #[test]
    fn a_view_that_failed_then_was_replaced_is_sent_at_once_when_offered_again() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        let a = shown(Glyph::HollowMask, "A");
        refuse(&record, true);
        state.show(a.clone(), t0);
        refuse(&record, false);
        state.show(shown(Glyph::SolidMask, "B"), t0);
        state.show(a, t0);
        assert_eq!(told(&record), ["A", "B", "A"]);
    }

    #[test]
    fn the_tray_is_refreshed_at_most_once_per_poll() {
        let (record, mut state) = recorded();
        let t0 = Instant::now();
        let count = || record.borrow().refreshed;
        state.refresh(t0);
        assert_eq!(count(), 1);
        state.refresh(t0);
        state.refresh(t0 + TRAY_POLL / 2 - Duration::from_nanos(1));
        assert_eq!(count(), 1);
        state.refresh(t0 + TRAY_POLL / 2);
        assert_eq!(count(), 2);
    }

    #[test]
    fn the_presence_is_the_handles() {
        let (record, state) = recorded();
        assert_eq!(state.presence(), TrayPresence::Present);
        record.borrow_mut().unknown = true;
        assert_eq!(state.presence(), TrayPresence::Unknown);
    }

    #[test]
    fn events_are_handed_on_in_order_once() {
        let (record, mut state) = recorded();
        record.borrow_mut().queued = vec![TrayEvent::Open, TrayEvent::Quit];
        assert_eq!(state.events(), [TrayEvent::Open, TrayEvent::Quit]);
        assert!(state.events().is_empty());
    }
}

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
//! - The handle is told of a change once, and of nothing else: a tray's
//!   update may cost a call into the system's menu bar.

use crate::view_model::tray::Glyph;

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
    /// Shows `shown`. Called only when it changed ([`TrayState`]); a
    /// system call that fails is ignored, the next change tries again.
    fn show(&mut self, shown: &Shown);
    /// The events queued since the last call, oldest first.
    fn events(&mut self) -> Vec<TrayEvent>;
}

/// The tray's handle and the last [`Shown`] it was given.
pub(crate) struct TrayState {
    handle: Box<dyn TrayHandle>,
    last: Option<Shown>,
}

impl TrayState {
    pub(crate) fn new(handle: Box<dyn TrayHandle>) -> TrayState {
        TrayState { handle, last: None }
    }

    /// Hands `shown` to the tray when it differs from the last one.
    pub(crate) fn show(&mut self, shown: Shown) {
        if self.last.as_ref() != Some(&shown) {
            self.handle.show(&shown);
            self.last = Some(shown);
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

    use super::{Shown, TrayEvent, TrayHandle};

    /// What the recording tray saw, shared with the test.
    #[derive(Default)]
    pub(crate) struct Record {
        pub(crate) shown: Vec<Shown>,
        pub(crate) queued: Vec<TrayEvent>,
    }

    /// The recording tray; its [`Record`] is shared with the test.
    pub(crate) struct Recording(pub(crate) Rc<RefCell<Record>>);

    impl TrayHandle for Recording {
        fn show(&mut self, shown: &Shown) {
            self.0.borrow_mut().shown.push(shown.clone());
        }

        fn events(&mut self) -> Vec<TrayEvent> {
            std::mem::take(&mut self.0.borrow_mut().queued)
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

    #[test]
    fn the_state_forwards_only_changes() {
        let record = Rc::new(RefCell::new(Record::default()));
        let mut state = TrayState::new(Box::new(Recording(Rc::clone(&record))));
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
            state.show(each.clone());
        }
        let told = &record.borrow().shown;
        assert_eq!(told.len(), 4);
        assert!(told[0] == resting && told[1] == covered);
        assert!(told[2] == same_glyph && told[3] == resting);
    }

    #[test]
    fn events_are_handed_on_in_order_once() {
        let record = Rc::new(RefCell::new(Record::default()));
        let mut state = TrayState::new(Box::new(Recording(Rc::clone(&record))));
        record.borrow_mut().queued = vec![TrayEvent::Open, TrayEvent::Quit];
        assert_eq!(state.events(), [TrayEvent::Open, TrayEvent::Quit]);
        assert!(state.events().is_empty());
    }
}

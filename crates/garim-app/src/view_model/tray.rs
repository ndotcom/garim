// SPDX-License-Identifier: GPL-3.0-or-later
//! What the tray shows for the pipeline's state (ui-spec sections 3 and 5),
//! whether its Quit goes ahead, and what closing the window does.
//!
//! Invariants:
//! - Pure, as the rest of [`crate::view_model`]: the caller passes the facts
//!   in and draws the result.
//! - The tray reads the same row as the window ([`window_view`]); its
//!   states of its own are rules 4 to 6 of [`tray_view`]: the camera's end
//!   awaited or overdue, previewing while nobody reads a live picture, and
//!   resting.
//! - A bare face, or a frame planned with covering off, that is sent, may
//!   be held by a reader, or is shown never gets a mask glyph, and its
//!   sentence is the window's bare-face warning. One exception, by the
//!   decision that only a face that counts is covered (ADR-0004's second
//!   amendment of 2026-12-20): a detected face that does not count yet,
//!   beside a covered face, is uncovered for as long as it does not count,
//!   and the tray shows the mask glyph; the glyph does not change for it.

use garim_core::CaptureErrorKind;

use super::{
    BackgroundFault, BackgroundNote, CameraEnd, DriverStep, Facts, Liveness, Message, Readers, Row,
    SetupStep, StateView, badge_for, window_view,
};

/// The tray's four glyphs (ui-spec section 3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Glyph {
    /// A meeting app uses the normal camera, or a bare face goes out or is
    /// shown: the user's face may be seen uncovered.
    Camera,
    /// Something needs the user: setup, a stopped loop, a Garim Camera that
    /// cannot be fed, another feeder, or face covering that could not start.
    MaskWithDot,
    /// A face is covered, or the frame stands in for it.
    SolidMask,
    /// Resting or getting ready.
    HollowMask,
}

/// What the tray shows: the glyph, and the sentence that is both the
/// tooltip and the menu's first, disabled item. It can carry an
/// application's name in its sentence, so it is never logged, not with
/// `{:?}` either.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TrayView {
    /// The icon.
    pub glyph: Glyph,
    /// The state sentence; one of [`super::STATE_IDS`], with `$app` set
    /// exactly when the identifier takes it.
    pub sentence: Message,
}

/// The tray's glyph and sentence for `facts`. `wanted`: whether anything
/// asks for a loop now: the window is shown (later also: a reader keeps the
/// loop). Total; the first matching rule wins:
///
/// 1. A bare-face row ([`Row::BareFaceSent`], [`Row::BareFaceLastSent`],
///    [`Row::BareFaceShownHere`]) or a not-covering row
///    ([`Row::NotCoveringSent`], [`Row::NotCoveringLastSent`],
///    [`Row::NotCoveringShownHere`]): [`Glyph::Camera`], and the window's
///    [`super::StateView::bare_output_warning`] as the sentence. The camera
///    glyph already means that the picture goes out without the cover, which
///    is what covering switched off does, so it has no glyph of its own.
/// 2. [`Row::NormalCameraInUse`]: [`Glyph::Camera`], with the window's
///    strip as the sentence (ui-spec section 6: the tooltip carries the
///    same sentence), or its badge when no app name is known.
/// 3. A setup step is shown (`setup`, [`super::setup_step`]):
///    [`Glyph::MaskWithDot`] with the "setup needed" badge, whether or not
///    the window is shown, since the step asks for no loop; the checking
///    frame ([`SetupStep::Checking`]) and the finding frame
///    ([`DriverStep::Finding`]), which ask nothing of the user, read as
///    getting ready instead, [`Glyph::HollowMask`] with the "preparing"
///    badge. A set-up step outranks rule 4: the step needs the user first.
/// 4. A stop waits for its camera's end, or a start that failed or was
///    given up for a capture process it left behind ([`Facts::camera_end`]):
///    once the wait is overdue, [`Glyph::MaskWithDot`] with the not-released
///    sentence; before, [`Glyph::HollowMask`] with "closing the camera".
/// 5. Previewing ([`nobody_reads`]): a known count of none, none the keeper
///    waits for, and the window's row says what a live loop's own picture
///    is: [`Glyph::HollowMask`] with the previewing badge, whether or not
///    the window still asks for the loop (after it stops asking, the loop
///    lives on until the keeper's turn stops it, and the camera is on until
///    then). A count that is not known never matches, so a shown window
///    with a covered picture then gives the solid mask (ui-spec section 3).
/// 6. Resting: nothing wants a loop, the loop is not live, none exists or
///    starts ([`Facts::loop_exists_or_starting`]), no camera-permission
///    error is kept, no app is known to read the Garim Camera and the
///    keeper waits for none ([`Facts::reader_lately`]): [`Glyph::HollowMask`]
///    with the resting badge.
/// 7. [`Row::FaceCovered`], [`Row::NoPerson`] or
///    [`Row::FaceNotFoundBlurred`] with a background note
///    ([`Facts::background_note`]): the note's sentence, with
///    [`Glyph::MaskWithDot`] when the effect cannot run and the row's own
///    glyph while it waits. The tray says no mask note, but it says this
///    one: what goes out is not the person with the effect, and with the
///    window hidden the tray is the status line (ADR-0028). Otherwise the
///    row's glyph, with the window's badge as the sentence; so a start under
///    way that nothing wants shows the window row's own "getting ready".
///
/// What Resting claims: no loop runs or starts, the ending of the last
/// loop's camera handle has returned, and no capture process a start left
/// behind is known to be alive (the keeper publishes a start's leftover in
/// the same announcement as its outcome, so the first word after such a
/// start is never Resting). That is all Garim knows: on Windows
/// the handle's drop can return at its own bound before the device is
/// released, and Garim does not see the camera's light.
///
/// Why rule 6 exists: with no loop, the keeper reports an unknown reader
/// count and either "not started" or a start error it kept, which the
/// window's table reads as starting or stopped. That is right for a window
/// that asks for a picture and wrong for the tray, whose normal state is
/// that nothing is wanted. An unknown reader count rests here, a deliberate
/// exception to [`Readers::Unknown`]'s "never treated as no reader": it is
/// safe because rule 1 counts an unknown count as a possible reader, so a
/// bare face that may be held is said before rule 6 is reached.
///
/// A bare-face or not-covering row never gets a mask glyph and never reads
/// covered or resting: with the window hidden, the tray is the status line
/// that `privacy-invariants.md` asks for while a bare face goes out.
pub fn tray_view(facts: &Facts, wanted: bool, setup: Option<SetupStep>) -> TrayView {
    // The tray offers no action, so whether the camera group would show
    // does not matter here.
    let view = window_view(facts, false);
    let (glyph, sentence) = match view.row {
        Row::BareFaceSent
        | Row::BareFaceLastSent
        | Row::BareFaceShownHere
        | Row::NotCoveringSent
        | Row::NotCoveringLastSent
        | Row::NotCoveringShownHere => {
            // `window_view` always gives these rows their warning; the
            // badge only keeps the function total.
            let warning = view.bare_output_warning().unwrap_or(&view.badge);
            (Glyph::Camera, warning.clone())
        }
        Row::NormalCameraInUse => (Glyph::Camera, view.strip().unwrap_or(&view.badge).clone()),
        _ if matches!(
            setup,
            Some(SetupStep::Checking | SetupStep::Driver(DriverStep::Finding))
        ) =>
        {
            (Glyph::HollowMask, Message::plain("state-badge-preparing"))
        }
        _ if setup.is_some() => (
            Glyph::MaskWithDot,
            Message::plain("state-badge-setup-needed"),
        ),
        _ => without_a_step(facts, wanted, view),
    };
    TrayView { glyph, sentence }
}

/// Rules 4 to 7 of [`tray_view`], once no bare face, normal camera or
/// setup step has decided.
fn without_a_step(facts: &Facts, wanted: bool, view: StateView) -> (Glyph, Message) {
    match view.row {
        _ if facts.camera_end == CameraEnd::Overdue => (
            Glyph::MaskWithDot,
            Message::plain("state-strip-camera-not-released"),
        ),
        _ if facts.camera_end == CameraEnd::Awaited => (
            Glyph::HollowMask,
            Message::plain("state-badge-closing-camera"),
        ),
        row if nobody_reads(facts, row) => (Glyph::HollowMask, badge_for(Row::Previewing, facts)),
        _ if resting_by_rule(facts, wanted) => (Glyph::HollowMask, badge_for(Row::Resting, facts)),
        row @ (Row::FaceCovered | Row::NoPerson | Row::FaceNotFoundBlurred)
            if facts.background_note.is_some() =>
        {
            background_said(row, facts.background_note, view.badge)
        }
        row => (glyph_for(row), view.badge),
    }
}

/// Rule 7 of [`tray_view`]: the background note as the sentence, with the
/// dot when the effect cannot run and the row's own glyph while it waits.
/// `fallback` keeps the function total for a note of `None`, which the
/// caller's guard excludes.
fn background_said(row: Row, note: Option<BackgroundNote>, fallback: Message) -> (Glyph, Message) {
    match note {
        Some(note) => {
            let glyph = match note.fault {
                BackgroundFault::CannotRun => Glyph::MaskWithDot,
                BackgroundFault::Waiting => glyph_for(row),
            };
            (glyph, Message::plain(note.strip_id()))
        }
        None => (glyph_for(row), fallback),
    }
}

/// Rule 5 of [`tray_view`]: no application reads the Garim Camera (a known
/// count of none, and none until a moment ago), and the window's row says
/// what a live loop's own picture is. The camera is then on and nothing is
/// sent to an application, whatever the window shows. The neutral frame's
/// row ([`Row::Preparing`]) is not one: a start under way is getting ready,
/// never a preview.
fn nobody_reads(facts: &Facts, row: Row) -> bool {
    facts.readers == Readers::NoReader
        && !facts.reader_lately
        && matches!(
            row,
            Row::FaceCovered
                | Row::FaceNotFoundBlurred
                | Row::FaceNotFoundSolid
                | Row::FaceNotFoundFrozen
                | Row::NoPerson
        )
}

/// Rule 6 of [`tray_view`]: nothing wants a loop and none exists or starts.
fn resting_by_rule(facts: &Facts, wanted: bool) -> bool {
    !wanted
        && facts.liveness != Liveness::Live
        && !facts.loop_exists_or_starting
        && facts.capture_error != Some(CaptureErrorKind::Permission)
        && facts.readers != Readers::Reading
        && !facts.reader_lately
}

/// The glyph of each row (ui-spec section 3). No wildcard, so a new row
/// must be given one.
fn glyph_for(row: Row) -> Glyph {
    match row {
        Row::NormalCameraInUse
        | Row::BareFaceSent
        | Row::BareFaceLastSent
        | Row::BareFaceShownHere
        | Row::NotCoveringSent
        | Row::NotCoveringLastSent
        | Row::NotCoveringShownHere => Glyph::Camera,
        Row::CameraPermissionOff
        | Row::GarimCameraMissing
        | Row::NotFeeding
        | Row::Stopped
        | Row::OtherFeeder
        | Row::CameraCannotOpen
        | Row::ChosenCameraAbsent
        | Row::NoCamera
        | Row::CameraFormatUnusable
        | Row::CoverNotStarted
        | Row::InferenceUnavailable
        | Row::CameraNotReleased => Glyph::MaskWithDot,
        // A permission prompt still up stays hollow (ui-spec section 3): it
        // is a camera being started, not something gone wrong.
        Row::Starting
        | Row::CameraAccessAsking
        | Row::Preparing
        | Row::Resting
        | Row::Previewing
        | Row::ClosingCamera => Glyph::HollowMask,
        Row::FaceCovered
        | Row::FaceNotFoundBlurred
        | Row::FaceNotFoundSolid
        | Row::FaceNotFoundFrozen
        | Row::NoPerson => Glyph::SolidMask,
    }
}

/// Whether a quit would cut an app's video: true only while an app is
/// known to read the Garim Camera ([`Readers::Reading`]; ui-spec section 5)
/// and a loop exists or is starting (`loop_exists_or_starting`, from the
/// same view of the keeper as `readers`): with no loop a quit drops nothing
/// an app reads, and a reader's count is known with no loop where the
/// source reads it for the keeper. A quit while a loop is starting for a
/// reader would cut a call just being served. Where this is true Garim
/// asks before it quits.
///
/// An unknown count is not a cut, a deliberate exception to
/// [`Readers::Unknown`]'s "never treated as no reader": a question on every
/// quit would follow the user on systems that give no count, and a quit is
/// safe, since the driver then shows its "not running" frame (ADR-0012
/// rule 1). That reason holds where ADR-0012 rule 1 holds: settled for
/// macOS and Windows, while Linux's frame is still to be settled in that
/// ADR. On a system without that frame this rule is revisited with it.
pub fn quit_cuts_a_reader(readers: Readers, loop_exists_or_starting: bool) -> bool {
    readers == Readers::Reading && loop_exists_or_starting
}

/// Whether a tray is known to be there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayPresence {
    /// A tray icon is shown.
    Present,
    /// The system has no tray host.
    Absent,
    /// Garim cannot tell.
    Unknown,
}

/// What closing the window does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CloseAction {
    /// The window is hidden; the tray brings it back.
    Hide,
    /// Garim quits.
    Quit,
}

/// What closing the window does with `tray`: the window is hidden only when
/// a tray is known to be there to bring it back, so it is never left
/// unreachable.
pub fn close_action(tray: TrayPresence) -> CloseAction {
    match tray {
        TrayPresence::Present => CloseAction::Hide,
        TrayPresence::Absent | TrayPresence::Unknown => CloseAction::Quit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::{
        AppName, BackgroundFault, BackgroundNote, DriverStep, NoMatteOutput, Picture, StartFailure,
        StateView, Tone, failed_start_row, picture_for, row_for_policy,
        running_on_unavailable_camera, strip_can_close, tone_for, window_row,
    };
    use garim_capture::Access;
    use garim_core::{FaceLostSetting, PolicyOutput};
    use garim_vcam::SessionState;

    const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    const SOLID: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
    const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    const NOT_COVERING: PolicyOutput = PolicyOutput::NotCovering;
    const COVERED: Option<PolicyOutput> = Some(PolicyOutput::Covered);
    const READERS: [Readers; 3] = [Readers::NoReader, Readers::Reading, Readers::Unknown];
    const LIVENESS: [Liveness; 3] = [Liveness::NotStarted, Liveness::Stopped, Liveness::Live];
    const BARE_ROWS: [Row; 3] = [
        Row::BareFaceSent,
        Row::BareFaceLastSent,
        Row::BareFaceShownHere,
    ];
    const NOT_COVERING_ROWS: [Row; 3] = [
        Row::NotCoveringSent,
        Row::NotCoveringLastSent,
        Row::NotCoveringShownHere,
    ];
    const RESTING: &str = "state-badge-resting";
    const PREVIEWING: &str = "state-badge-previewing";
    const CLOSING: &str = "state-badge-closing-camera";
    const NOT_RELEASED: &str = "state-strip-camera-not-released";

    fn app(name: &str) -> AppName {
        AppName(name.to_owned())
    }

    /// A live loop whose covered picture an app reads, and nothing else
    /// going on.
    fn facts() -> Facts {
        Facts {
            liveness: Liveness::Live,
            picture: COVERED,
            composed: COVERED,
            published: COVERED,
            readers: Readers::Reading,
            reader_lately: false,
            session: SessionState::Owner,
            capture_error: None,
            inference_failed: false,
            start_failed: false,
            transport_start_failed: false,
            refused_long: false,
            normal_camera_in_use: false,
            garim_camera_app: Some(app("Zoom")),
            normal_camera_app: None,
            start_failure: None,
            stopped_on_detector: false,
            camera_unavailable: false,
            camera_silent: false,
            can_reopen: false,
            reopening: false,
            access: None,
            loop_exists_or_starting: true,
            cameras_listed: 0,
            chosen_camera_not_found: false,
            camera_outdated: false,
            mask_note: None,
            background_note: None,
            background_note_leads: false,
            guide: false,
            cannot_update: false,
            update_not_installed: false,
            own_note: None,
            update_notice: None,
            replaced: crate::keeper::Replaced::default(),
            tray_unconfirmed: false,
            camera_end: CameraEnd::NotAwaited,
        }
    }

    fn showing(policy: PolicyOutput) -> Facts {
        Facts {
            picture: Some(policy),
            composed: Some(policy),
            ..facts()
        }
    }

    /// No loop, nothing known of readers, nothing composed or sent: the
    /// keeper's report while nothing wants a loop.
    fn idle() -> Facts {
        Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            composed: None,
            published: None,
            readers: Readers::Unknown,
            // No loop runs, so the session is unknown.
            session: SessionState::Unknown,
            garim_camera_app: None,
            loop_exists_or_starting: false,
            ..facts()
        }
    }

    const ALL_ROWS: [Row; 30] = [
        Row::BareFaceSent,
        Row::BareFaceLastSent,
        Row::BareFaceShownHere,
        Row::NormalCameraInUse,
        Row::CameraPermissionOff,
        Row::Stopped,
        Row::Starting,
        Row::GarimCameraMissing,
        Row::NotFeeding,
        Row::OtherFeeder,
        Row::InferenceUnavailable,
        Row::Resting,
        Row::FaceCovered,
        Row::FaceNotFoundBlurred,
        Row::FaceNotFoundSolid,
        Row::NoPerson,
        Row::Preparing,
        Row::CameraCannotOpen,
        Row::CameraFormatUnusable,
        Row::CoverNotStarted,
        Row::FaceNotFoundFrozen,
        Row::CameraAccessAsking,
        Row::NoCamera,
        Row::ChosenCameraAbsent,
        Row::NotCoveringSent,
        Row::NotCoveringLastSent,
        Row::NotCoveringShownHere,
        Row::Previewing,
        Row::ClosingCamera,
        Row::CameraNotReleased,
    ];

    /// No wildcard: a new row breaks the build here until it is listed.
    fn index(row: Row) -> usize {
        match row {
            Row::BareFaceSent => 0,
            Row::BareFaceLastSent => 1,
            Row::BareFaceShownHere => 2,
            Row::NormalCameraInUse => 3,
            Row::CameraPermissionOff => 4,
            Row::Stopped => 5,
            Row::Starting => 6,
            Row::GarimCameraMissing => 7,
            Row::NotFeeding => 8,
            Row::OtherFeeder => 9,
            Row::InferenceUnavailable => 10,
            Row::Resting => 11,
            Row::FaceCovered => 12,
            Row::FaceNotFoundBlurred => 13,
            Row::FaceNotFoundSolid => 14,
            Row::NoPerson => 15,
            Row::Preparing => 16,
            Row::CameraCannotOpen => 17,
            Row::CameraFormatUnusable => 18,
            Row::CoverNotStarted => 19,
            Row::FaceNotFoundFrozen => 20,
            Row::CameraAccessAsking => 21,
            Row::NoCamera => 22,
            Row::ChosenCameraAbsent => 23,
            Row::NotCoveringSent => 24,
            Row::NotCoveringLastSent => 25,
            Row::NotCoveringShownHere => 26,
            Row::Previewing => 27,
            Row::ClosingCamera => 28,
            Row::CameraNotReleased => 29,
        }
    }

    #[test]
    fn every_row_is_listed_once() {
        for (position, row) in ALL_ROWS.iter().enumerate() {
            assert_eq!(index(*row), position, "{row:?}");
        }
    }

    /// Facts that `window_row` maps to `row`, with a live loop where the
    /// row allows one.
    fn facts_for(row: Row) -> Facts {
        match row {
            Row::BareFaceSent => Facts {
                published: Some(AS_IS),
                ..facts()
            },
            Row::BareFaceLastSent => Facts {
                liveness: Liveness::Stopped,
                published: Some(AS_IS),
                ..facts()
            },
            Row::BareFaceShownHere => showing(AS_IS),
            Row::NotCoveringSent => Facts {
                published: Some(NOT_COVERING),
                ..showing(NOT_COVERING)
            },
            Row::NotCoveringLastSent => Facts {
                liveness: Liveness::Stopped,
                published: Some(NOT_COVERING),
                ..facts()
            },
            Row::NotCoveringShownHere => Facts {
                readers: Readers::NoReader,
                ..showing(NOT_COVERING)
            },
            Row::NormalCameraInUse => Facts {
                normal_camera_in_use: true,
                ..facts()
            },
            Row::CameraPermissionOff => Facts {
                capture_error: Some(CaptureErrorKind::Permission),
                ..facts()
            },
            Row::CameraAccessAsking => pending_prompt(),
            Row::Stopped => Facts {
                liveness: Liveness::Stopped,
                ..facts()
            },
            Row::Starting => Facts {
                liveness: Liveness::NotStarted,
                ..facts()
            },
            Row::GarimCameraMissing => Facts {
                session: SessionState::DriverAbsent,
                ..facts()
            },
            Row::NotFeeding => Facts {
                session: SessionState::NotFeeding,
                transport_start_failed: true,
                ..facts()
            },
            Row::OtherFeeder => Facts {
                session: SessionState::NotOwner,
                ..facts()
            },
            Row::InferenceUnavailable => Facts {
                inference_failed: true,
                ..facts()
            },
            Row::Resting => idle(),
            Row::Previewing => Facts {
                readers: Readers::NoReader,
                ..facts()
            },
            Row::ClosingCamera => stopping(CameraEnd::Awaited),
            Row::CameraNotReleased => stopping(CameraEnd::Overdue),
            Row::FaceCovered => facts(),
            Row::FaceNotFoundBlurred => showing(BLUR),
            Row::FaceNotFoundSolid => showing(SOLID),
            Row::FaceNotFoundFrozen => showing(FREEZE),
            Row::NoPerson => showing(PolicyOutput::NoPerson),
            Row::Preparing => showing(PolicyOutput::Neutral),
            Row::CameraCannotOpen => failed_start(StartFailure::CameraUnavailable),
            Row::CameraFormatUnusable => failed_start(StartFailure::CameraFormat),
            Row::CoverNotStarted => failed_start(StartFailure::Detector),
            Row::NoCamera => failed_start(StartFailure::NoCamera),
            Row::ChosenCameraAbsent => Facts {
                chosen_camera_not_found: true,
                ..failed_start(StartFailure::CameraUnavailable)
            },
        }
    }

    /// ui-spec section 3's table, written out again.
    fn expected_glyph(row: Row) -> Glyph {
        match row {
            Row::BareFaceSent
            | Row::BareFaceLastSent
            | Row::BareFaceShownHere
            | Row::NotCoveringSent
            | Row::NotCoveringLastSent
            | Row::NotCoveringShownHere
            | Row::NormalCameraInUse => Glyph::Camera,
            Row::CameraPermissionOff
            | Row::GarimCameraMissing
            | Row::NotFeeding
            | Row::Stopped
            | Row::OtherFeeder
            | Row::CameraCannotOpen
            | Row::ChosenCameraAbsent
            | Row::NoCamera
            | Row::CameraFormatUnusable
            | Row::CoverNotStarted
            | Row::InferenceUnavailable
            | Row::CameraNotReleased => Glyph::MaskWithDot,
            Row::Starting
            | Row::CameraAccessAsking
            | Row::Preparing
            | Row::Resting
            | Row::Previewing
            | Row::ClosingCamera => Glyph::HollowMask,
            Row::FaceCovered
            | Row::FaceNotFoundBlurred
            | Row::FaceNotFoundSolid
            | Row::FaceNotFoundFrozen
            | Row::NoPerson => Glyph::SolidMask,
        }
    }

    /// A loop being stopped, its camera's end `end`: the facts the window
    /// builds from `Phase::Stopping` (shown liveness `Stopped`, no loop that
    /// exists or starts), with a reader known.
    fn stopping(end: CameraEnd) -> Facts {
        Facts {
            liveness: Liveness::Stopped,
            picture: None,
            loop_exists_or_starting: false,
            camera_end: end,
            ..facts()
        }
    }

    /// No loop after a start the system's prompt left pending, with a
    /// reader known.
    fn pending_prompt() -> Facts {
        Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            start_failed: true,
            capture_error: Some(CaptureErrorKind::Permission),
            access: Some(Access::Pending),
            ..facts()
        }
    }

    #[test]
    fn tray_shows_the_hollow_mask_while_access_is_pending() {
        let shown = tray_view(&pending_prompt(), true, None);
        assert_eq!(shown.glyph, Glyph::HollowMask);
        assert_eq!(shown.sentence, Message::plain("state-badge-preparing"));
    }

    #[test]
    fn tray_keeps_setup_needed_for_refused() {
        let refused = Facts {
            access: Some(Access::Refused),
            ..pending_prompt()
        };
        for wanted in [true, false] {
            let shown = tray_view(&refused, wanted, None);
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{wanted}");
            let setup = Message::plain("state-badge-setup-needed");
            assert_eq!(shown.sentence, setup, "{wanted}");
        }
        // While the window shows the Garim Camera step before the
        // permission panel, the tray agrees.
        let unlisted = crate::view_model::DriverFacts {
            state: garim_vcam::DriverSetup::NotRequested,
            listed: Some(false),
            may_open: true,
            replacing: false,
            listed_stays: false,
            in_place: false,
            ..crate::view_model::DriverFacts::NOT_APPLICABLE
        };
        let step = crate::view_model::setup_step(
            Access::Refused,
            unlisted,
            false,
            false,
            crate::view_model::Restart::No,
        );
        assert_eq!(step, Some(SetupStep::Driver(DriverStep::Install)));
        let shown = tray_view(&refused, true, step);
        assert_eq!(shown.glyph, Glyph::MaskWithDot);
        assert_eq!(shown.sentence, Message::plain("state-badge-setup-needed"));
    }

    /// Hidden, with nothing known of readers: the prompt is not resting,
    /// it reads as a camera being started.
    #[test]
    fn tray_while_hidden_with_a_pending_prompt_reads_as_starting() {
        let input = Facts {
            start_failed: true,
            capture_error: Some(CaptureErrorKind::Permission),
            access: Some(Access::Pending),
            ..idle()
        };
        let shown = tray_view(&input, false, None);
        assert_eq!(shown.glyph, Glyph::HollowMask);
        assert_eq!(shown.sentence, Message::plain("state-badge-preparing"));
    }

    /// No loop after a start that failed as `failure` says, with a reader
    /// known, so the resting rule does not apply.
    fn failed_start(failure: StartFailure) -> Facts {
        Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            start_failed: true,
            start_failure: Some(failure),
            ..facts()
        }
    }

    #[test]
    fn the_recovery_rows_show_the_dotted_mask_and_their_badge() {
        let rows = [
            (Row::CameraCannotOpen, "state-badge-check-camera"),
            (Row::ChosenCameraAbsent, "state-badge-chosen-camera-absent"),
            (Row::NoCamera, "state-badge-no-camera"),
            (Row::CameraFormatUnusable, "state-badge-check-camera"),
            (Row::CoverNotStarted, "state-badge-cannot-cover"),
        ];
        for (row, badge) in rows {
            for wanted in [true, false] {
                let shown = tray_view(&facts_for(row), wanted, None);
                assert_eq!(shown.glyph, Glyph::MaskWithDot, "{row:?} {wanted}");
                assert_eq!(shown.sentence, Message::plain(badge), "{row:?} {wanted}");
            }
        }
    }

    #[test]
    fn a_failed_start_with_the_window_hidden_reads_resting_in_the_tray() {
        for failure in [
            StartFailure::NoCamera,
            StartFailure::CameraUnavailable,
            StartFailure::CameraFormat,
            StartFailure::Detector,
            StartFailure::CaptureProcess,
        ] {
            let input = Facts {
                start_failed: true,
                start_failure: Some(failure),
                ..idle()
            };
            assert_eq!(tray_view(&input, true, None).glyph, Glyph::MaskWithDot);
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{failure:?}");
            assert_eq!(shown.sentence, Message::plain(RESTING), "{failure:?}");
        }
    }

    #[test]
    fn a_failed_start_while_a_bare_frame_may_be_held_keeps_the_trays_warning() {
        for failure in [
            StartFailure::NoCamera,
            StartFailure::CameraUnavailable,
            StartFailure::CameraFormat,
            StartFailure::Detector,
            StartFailure::CaptureProcess,
        ] {
            let input = Facts {
                published: Some(AS_IS),
                readers: Readers::Unknown,
                start_failed: true,
                start_failure: Some(failure),
                ..idle()
            };
            for wanted in [true, false] {
                let shown = tray_view(&input, wanted, None);
                assert_eq!(shown.glyph, Glyph::Camera, "{failure:?} {wanted}");
                let last_sent = Message::plain("state-strip-as-is-last-sent");
                assert_eq!(shown.sentence, last_sent, "{failure:?} {wanted}");
            }
        }
    }

    #[test]
    fn a_running_loop_on_a_busy_camera_kept_by_a_reader_shows_the_dotted_mask_and_camera_check_in_the_tray()
     {
        let input = Facts {
            camera_unavailable: true,
            ..showing(PolicyOutput::Neutral)
        };
        assert_eq!(input.readers, Readers::Reading);
        let shown = tray_view(&input, false, None);
        assert_eq!(shown.glyph, Glyph::MaskWithDot);
        assert_eq!(shown.sentence, Message::plain("state-badge-check-camera"));
    }

    /// A camera that gives no usable picture reads as a busy one in the
    /// tray, whether or not the window is shown: the tray shows the row's
    /// badge and glyph, not its strip.
    #[test]
    fn a_silent_camera_reads_camera_check_in_the_tray() {
        let input = Facts {
            camera_unavailable: true,
            camera_silent: true,
            ..showing(PolicyOutput::Neutral)
        };
        assert_eq!(window_row(&input), Row::CameraCannotOpen);
        for wanted in [true, false] {
            let shown = tray_view(&input, wanted, None);
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{wanted}");
            let check = Message::plain("state-badge-check-camera");
            assert_eq!(shown.sentence, check, "{wanted}");
        }
    }

    /// The tray maps the row: a reopen of a running loop's camera reads as
    /// any start does, whether or not the window is shown.
    #[test]
    fn the_tray_of_a_reopening_loop_reads_as_starting() {
        let input = Facts {
            camera_unavailable: true,
            can_reopen: true,
            reopening: true,
            ..showing(PolicyOutput::Neutral)
        };
        assert_eq!(window_row(&input), Row::Starting);
        for wanted in [true, false] {
            let shown = tray_view(&input, wanted, None);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{wanted}");
            let preparing = Message::plain("state-badge-preparing");
            assert_eq!(shown.sentence, preparing, "{wanted}");
        }
    }

    fn is_covered_row(row: Row) -> bool {
        matches!(
            row,
            Row::FaceCovered
                | Row::FaceNotFoundBlurred
                | Row::FaceNotFoundSolid
                | Row::FaceNotFoundFrozen
                | Row::NoPerson
        )
    }

    /// [`Row::Resting`] and [`Row::Previewing`] are no window rows: their
    /// facts (no loop and nothing wanted; a covered picture nobody reads)
    /// give the tray's resting and previewing readings.
    #[test]
    fn every_row_has_its_glyph() {
        for row in ALL_ROWS {
            let input = facts_for(row);
            let shown = tray_view(&input, true, None);
            if row == Row::Resting {
                let shown = tray_view(&input, false, None);
                assert_eq!(shown.glyph, Glyph::HollowMask);
                assert_eq!(shown.sentence, Message::plain(RESTING));
                continue;
            }
            if row == Row::Previewing {
                assert_eq!(shown.glyph, Glyph::HollowMask);
                assert_eq!(shown.sentence, Message::plain(PREVIEWING));
                continue;
            }
            assert_eq!(window_row(&input), row);
            assert_eq!(shown.glyph, expected_glyph(row), "{row:?}");
        }
    }

    /// Picks the next option of a mixed-radix index.
    fn pick<T: Clone>(options: &[T], index: &mut usize) -> T {
        let chosen = options[*index % options.len()].clone();
        *index /= options.len();
        chosen
    }

    /// Every value the whole sweep, `inputs_published(&PUBLISHED)`, gives
    /// the last published frame's policy.
    const PUBLISHED: [Option<PolicyOutput>; 4] = [None, COVERED, Some(AS_IS), Some(NOT_COVERING)];

    /// How many inputs `inputs_published` gives for one published value:
    /// `inputs_published(&PUBLISHED)` gives four times as many.
    const INPUTS_PER_PUBLISHED: usize = 3 * 9 * 9 * 3 * 6 * 3 * 512 * 3;

    /// Every combination of the facts that move a row, and of `wanted`,
    /// whose last published frame's policy is one of `published`: the
    /// picture and the last composed frame each take every policy, and
    /// whether the camera is unavailable and whether the guide may show are
    /// varied too, and the background note (none, or one per fault). The
    /// transport's failed start doubles the count.
    /// `inputs_published(&PUBLISHED)` is the whole sweep; the parts of a
    /// split sweep, one published value each, cover exactly that whole.
    fn inputs_published(published: &[Option<PolicyOutput>]) -> impl Iterator<Item = (Facts, bool)> {
        let pictures = [
            None,
            COVERED,
            Some(BLUR),
            Some(SOLID),
            Some(FREEZE),
            Some(AS_IS),
            Some(NOT_COVERING),
            Some(PolicyOutput::NoPerson),
            Some(PolicyOutput::Neutral),
        ];
        let sessions = [
            SessionState::Owner,
            SessionState::NotOwner,
            SessionState::DriverAbsent,
            SessionState::Unknown,
            SessionState::NotStarted,
            SessionState::NotFeeding,
        ];
        let errors = [
            None,
            Some(CaptureErrorKind::Permission),
            Some(CaptureErrorKind::Busy),
        ];
        let names = [(None, None), (Some(app("Zoom")), Some(app("Teams")))];
        // One note per fault: what is sent changes the sentence's id only,
        // which `the_tray_says_the_background_note_on_its_three_rows` pins.
        let notes = [None, Some(WAITING_NOTE), Some(CANNOT_RUN_NOTE)];
        let count = 3
            * pictures.len()
            * pictures.len()
            * published.len()
            * 3
            * sessions.len()
            * 3
            * 2_usize.pow(9)
            * notes.len();
        assert_eq!(count, published.len() * INPUTS_PER_PUBLISHED);
        (0..count).map(move |mut i| {
            let (garim_camera_app, normal_camera_app) = pick(&names, &mut i);
            let facts = Facts {
                liveness: pick(&LIVENESS, &mut i),
                picture: pick(&pictures, &mut i),
                composed: pick(&pictures, &mut i),
                published: pick(published, &mut i),
                readers: pick(&READERS, &mut i),
                reader_lately: pick(&[false, true], &mut i),
                session: pick(&sessions, &mut i),
                capture_error: pick(&errors, &mut i),
                inference_failed: pick(&[false, true], &mut i),
                start_failed: pick(&[false, true], &mut i),
                transport_start_failed: pick(&[false, true], &mut i),
                // Its row is one `transport_start_failed` already gives.
                refused_long: false,
                normal_camera_in_use: pick(&[false, true], &mut i),
                garim_camera_app,
                normal_camera_app,
                start_failure: None,
                stopped_on_detector: false,
                camera_unavailable: pick(&[false, true], &mut i),
                camera_silent: false,
                can_reopen: false,
                reopening: false,
                access: None,
                // No row reads it: fixed, so the sweep does not double.
                loop_exists_or_starting: false,
                cameras_listed: 0,
                chosen_camera_not_found: false,
                camera_outdated: false,
                mask_note: None,
                background_note: pick(&notes, &mut i),
                // The window's strip only, which the tray never reads:
                // fixed, so the sweep does not double.
                background_note_leads: false,
                guide: pick(&[false, true], &mut i),
                // The window's strip only, which the tray never reads
                // (`the_tray_never_shows_the_cannot_update_strip`,
                // `the_tray_never_shows_the_not_installed_strip`): fixed,
                // so the sweep does not double.
                cannot_update: false,
                update_not_installed: false,
                own_note: None,
                update_notice: None,
                replaced: crate::keeper::Replaced::default(),
                tray_unconfirmed: false,
                // Rule 4 is pinned by its own table
                // (`the_tray_rests_only_when_no_end_is_awaited_and_no_loop_exists_or_starts`).
                camera_end: CameraEnd::NotAwaited,
            };
            (facts, pick(&[false, true], &mut i))
        })
    }

    // Only covered rows get the solid mask. One sweep of
    // `inputs_published(&PUBLISHED)`, split by the published policy.

    #[test]
    fn only_covered_rows_get_the_solid_mask_published_none() {
        assert_only_covered_rows_get_the_solid_mask(PUBLISHED[0], 1_679_616, 9_600);
    }

    #[test]
    fn only_covered_rows_get_the_solid_mask_published_covered() {
        assert_only_covered_rows_get_the_solid_mask(PUBLISHED[1], 1_679_616, 9_600);
    }

    #[test]
    fn only_covered_rows_get_the_solid_mask_published_as_is() {
        assert_only_covered_rows_get_the_solid_mask(PUBLISHED[2], 1_679_616, 0);
    }

    #[test]
    fn only_covered_rows_get_the_solid_mask_published_not_covering() {
        assert_only_covered_rows_get_the_solid_mask(PUBLISHED[3], 1_679_616, 0);
    }

    /// The check of the four tests above over the inputs whose published
    /// policy is `published`; asserts that the whole part was walked, that
    /// exactly `seen_expected` of its inputs were checked and exactly
    /// `dotted_expected` had the dot. The counts are exact so that a part
    /// which skipped inputs fails instead of passing on the ones it kept.
    fn assert_only_covered_rows_get_the_solid_mask(
        published: Option<PolicyOutput>,
        seen_expected: usize,
        dotted_expected: usize,
    ) {
        let (mut walked, mut seen, mut dotted) = (0_usize, 0_usize, 0_usize);
        for (input, wanted) in inputs_published(&[published]) {
            assert_eq!(input.published, published, "{input:?}");
            walked += 1;
            let live = input.liveness == Liveness::Live && !input.start_failed;
            if !wanted || !live {
                continue;
            }
            let row = window_row(&input);
            let glyph = tray_view(&input, wanted, None).glyph;
            let solid = glyph == Glyph::SolidMask;
            // A covered picture nobody reads is a preview in the tray.
            let read = input.readers != Readers::NoReader || input.reader_lately;
            // A covered row whose background cannot run has the dot.
            let cannot_run = is_background_row(row)
                && input
                    .background_note
                    .is_some_and(|note| note.fault == BackgroundFault::CannotRun);
            assert_eq!(
                solid,
                is_covered_row(row) && read && !cannot_run,
                "{input:?}"
            );
            if is_covered_row(row) && read && cannot_run {
                assert_eq!(glyph, Glyph::MaskWithDot, "{input:?}");
                dotted += 1;
            }
            seen += 1;
        }
        assert_eq!(walked, INPUTS_PER_PUBLISHED, "{published:?}");
        assert_eq!(seen, seen_expected, "{published:?}");
        assert_eq!(dotted, dotted_expected, "{published:?}");
    }

    // The background effect's note.

    /// The three rows that say the background note.
    fn is_background_row(row: Row) -> bool {
        matches!(
            row,
            Row::FaceCovered | Row::NoPerson | Row::FaceNotFoundBlurred
        )
    }

    const WAITING_NOTE: BackgroundNote = BackgroundNote {
        fault: BackgroundFault::Waiting,
        sent: NoMatteOutput::Blurred,
    };
    const CANNOT_RUN_NOTE: BackgroundNote = BackgroundNote {
        fault: BackgroundFault::CannotRun,
        sent: NoMatteOutput::Blurred,
    };

    /// Every note, each kind of what is sent with each fault.
    fn every_note() -> Vec<BackgroundNote> {
        let mut notes = Vec::new();
        for fault in [BackgroundFault::Waiting, BackgroundFault::CannotRun] {
            for sent in [
                NoMatteOutput::Blurred,
                NoMatteOutput::Picture,
                NoMatteOutput::Solid,
            ] {
                notes.push(BackgroundNote { fault, sent });
            }
        }
        notes
    }

    #[test]
    fn the_tray_says_the_background_note_on_its_three_rows() {
        for row in [Row::FaceCovered, Row::NoPerson, Row::FaceNotFoundBlurred] {
            for note in every_note() {
                let input = Facts {
                    background_note: Some(note),
                    ..facts_for(row)
                };
                assert_eq!(window_row(&input), row);
                let glyph = match note.fault {
                    BackgroundFault::CannotRun => Glyph::MaskWithDot,
                    BackgroundFault::Waiting => Glyph::SolidMask,
                };
                let expected = TrayView {
                    glyph,
                    sentence: Message::plain(note.strip_id()),
                };
                for wanted in [false, true] {
                    let shown = tray_view(&input, wanted, None);
                    assert_eq!(shown, expected, "{row:?} {note:?} {wanted}");
                }
            }
        }
    }

    #[test]
    fn a_bare_face_tray_is_unchanged_by_a_background_note() {
        for row in BARE_ROWS.into_iter().chain(NOT_COVERING_ROWS) {
            let input = facts_for(row);
            for note in every_note() {
                let with = Facts {
                    background_note: Some(note),
                    ..input.clone()
                };
                for wanted in [false, true] {
                    let before = tray_view(&input, wanted, None);
                    assert_eq!(before.glyph, Glyph::Camera);
                    assert_eq!(tray_view(&with, wanted, None), before, "{row:?} {note:?}");
                }
            }
        }
    }

    #[test]
    fn a_setup_or_previewing_tray_is_unchanged_by_a_background_note() {
        let steps = [
            Some(SetupStep::Checking),
            Some(SetupStep::CameraAccess),
            Some(SetupStep::Driver(DriverStep::Finding)),
        ];
        let previewing = [nobody_reading(facts()), nobody_reading(showing(BLUR))];
        for note in every_note() {
            for row in [Row::FaceCovered, Row::NoPerson, Row::FaceNotFoundBlurred] {
                let input = facts_for(row);
                let with = Facts {
                    background_note: Some(note),
                    ..input.clone()
                };
                for setup in steps {
                    let before = tray_view(&input, true, setup);
                    assert_eq!(tray_view(&with, true, setup), before, "{setup:?}");
                }
            }
            for input in &previewing {
                let with = Facts {
                    background_note: Some(note),
                    ..input.clone()
                };
                for wanted in [false, true] {
                    let before = tray_view(input, wanted, None);
                    assert_eq!(before.sentence, Message::plain(PREVIEWING));
                    assert_eq!(tray_view(&with, wanted, None), before, "{note:?}");
                }
            }
        }
    }

    #[test]
    fn hidden_and_idle_reads_resting() {
        for readers in [Readers::Unknown, Readers::NoReader] {
            let input = Facts { readers, ..idle() };
            assert_eq!(window_row(&input), Row::Starting);
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{readers:?}");
            assert_eq!(shown.sentence, Message::plain(RESTING));
        }
    }

    #[test]
    fn a_failed_start_while_hidden_does_not_turn_the_tray_yellow_once_demand_ended() {
        for liveness in [Liveness::NotStarted, Liveness::Stopped] {
            let input = Facts {
                liveness,
                start_failed: true,
                capture_error: Some(CaptureErrorKind::Busy),
                ..idle()
            };
            assert_eq!(window_row(&input), Row::Stopped);
            assert_eq!(tray_view(&input, true, None).glyph, Glyph::MaskWithDot);
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{liveness:?}");
            assert_eq!(shown.sentence, Message::plain(RESTING));
        }
    }

    #[test]
    fn the_resting_rule_holds_for_stopped_and_starting_without_a_known_reader() {
        for (row, liveness) in [
            (Row::Stopped, Liveness::Stopped),
            (Row::Starting, Liveness::NotStarted),
        ] {
            for readers in [Readers::NoReader, Readers::Unknown] {
                // No loop exists or starts: a stopped or failed loop's facts.
                let input = Facts {
                    liveness,
                    readers,
                    capture_error: None,
                    loop_exists_or_starting: false,
                    ..facts()
                };
                assert_eq!(window_row(&input), row);
                let shown = tray_view(&input, false, None);
                assert_eq!(shown.glyph, Glyph::HollowMask, "{row:?} {readers:?}");
                assert_eq!(shown.sentence, Message::plain(RESTING));
            }
        }
    }

    // The resting rule overrides every other row when the window is hidden
    // and the picture unwanted. One sweep of `inputs_published(&PUBLISHED)`,
    // split by the published policy; each part asserts how many of its
    // inputs the rule applies to.

    #[test]
    fn the_resting_rule_overrides_every_other_row_when_hidden_and_unwanted_published_none() {
        assert_resting_overrides(PUBLISHED[0], 746_496);
    }

    #[test]
    fn the_resting_rule_overrides_every_other_row_when_hidden_and_unwanted_published_covered() {
        assert_resting_overrides(PUBLISHED[1], 746_496);
    }

    #[test]
    fn the_resting_rule_overrides_every_other_row_when_hidden_and_unwanted_published_as_is() {
        assert_resting_overrides(PUBLISHED[2], 373_248);
    }

    #[test]
    fn the_resting_rule_overrides_every_other_row_when_hidden_and_unwanted_published_not_covering()
    {
        assert_resting_overrides(PUBLISHED[3], 373_248);
    }

    /// The check of the four tests above over the inputs whose published
    /// policy is `published`; asserts that the whole part was walked and
    /// that the rule applied to exactly `applied` of its inputs.
    fn assert_resting_overrides(published: Option<PolicyOutput>, applied: usize) {
        let (mut walked, mut seen) = (0_usize, 0_usize);
        for (input, wanted) in inputs_published(&[published]) {
            assert_eq!(input.published, published, "{input:?}");
            walked += 1;
            let row = window_row(&input);
            let applies = !wanted
                && input.liveness != Liveness::Live
                && input.capture_error != Some(CaptureErrorKind::Permission)
                && input.readers != Readers::Reading
                && !input.reader_lately
                && !BARE_ROWS.contains(&row)
                && !NOT_COVERING_ROWS.contains(&row)
                && row != Row::NormalCameraInUse;
            if !applies {
                continue;
            }
            let shown = tray_view(&input, wanted, None);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{input:?}");
            assert_eq!(shown.sentence, Message::plain(RESTING), "{input:?}");
            seen += 1;
        }
        assert_eq!(walked, INPUTS_PER_PUBLISHED, "{published:?}");
        assert_eq!(seen, applied, "{published:?}");
    }

    // A known reader while the window is hidden never reads resting. One
    // sweep of `inputs_published(&PUBLISHED)`, split by the published policy.

    #[test]
    fn a_known_reader_while_hidden_never_reads_resting_published_none() {
        assert_a_known_reader_never_rests(PUBLISHED[0]);
    }

    #[test]
    fn a_known_reader_while_hidden_never_reads_resting_published_covered() {
        assert_a_known_reader_never_rests(PUBLISHED[1]);
    }

    #[test]
    fn a_known_reader_while_hidden_never_reads_resting_published_as_is() {
        assert_a_known_reader_never_rests(PUBLISHED[2]);
    }

    #[test]
    fn a_known_reader_while_hidden_never_reads_resting_published_not_covering() {
        assert_a_known_reader_never_rests(PUBLISHED[3]);
    }

    /// The check of the four tests above over the inputs whose published
    /// policy is `published`; asserts that the whole part was walked.
    fn assert_a_known_reader_never_rests(published: Option<PolicyOutput>) {
        let mut walked = 0_usize;
        for (input, wanted) in inputs_published(&[published]) {
            assert_eq!(input.published, published, "{input:?}");
            walked += 1;
            // A reader the keeper still waits for counts as one.
            if input.readers == Readers::Reading || input.reader_lately {
                let shown = tray_view(&input, wanted, None);
                assert_ne!(shown.sentence.id(), RESTING, "{input:?} {wanted}");
            }
        }
        assert_eq!(walked, INPUTS_PER_PUBLISHED, "{published:?}");
    }

    #[test]
    fn a_permission_error_kept_from_a_failed_start_shows_setup_needed_while_hidden() {
        let input = Facts {
            start_failed: true,
            capture_error: Some(CaptureErrorKind::Permission),
            ..idle()
        };
        let shown = tray_view(&input, false, None);
        assert_eq!(shown.glyph, Glyph::MaskWithDot);
        assert_eq!(shown.sentence, Message::plain("state-badge-setup-needed"));
    }

    #[test]
    fn a_known_reader_with_a_stopped_loop_while_hidden_shows_the_dot_and_stopped() {
        let stopped = Facts {
            liveness: Liveness::Stopped,
            ..facts()
        };
        let failed = Facts {
            liveness: Liveness::NotStarted,
            start_failed: true,
            ..facts()
        };
        for input in [stopped, failed] {
            assert_eq!(input.readers, Readers::Reading);
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{input:?}");
            assert_eq!(shown.sentence.id(), "state-badge-stopped");
        }
    }

    /// ui-spec section 3, row 5: a live loop whose transport cannot feed the
    /// Garim Camera has the dot, whatever the reader count, also hidden.
    #[test]
    fn a_not_feeding_loop_while_shown_is_the_dot() {
        for readers in READERS {
            let input = Facts {
                readers,
                session: SessionState::NotFeeding,
                transport_start_failed: true,
                ..facts()
            };
            assert_eq!(window_row(&input), Row::NotFeeding, "{readers:?}");
            for wanted in [true, false] {
                let shown = tray_view(&input, wanted, None);
                assert_eq!(shown.glyph, Glyph::MaskWithDot, "{readers:?} {wanted}");
                assert_eq!(shown.sentence, Message::plain("state-badge-not-connected"));
            }
        }
    }

    #[test]
    fn a_live_loop_while_hidden_is_shown_as_it_is() {
        for input in [facts(), showing(BLUR), showing(PolicyOutput::NoPerson)] {
            let shown = tray_view(&input, false, None);
            assert_eq!(shown, tray_view(&input, true, None));
            assert_eq!(shown.glyph, Glyph::SolidMask, "{input:?}");
            assert_eq!(shown.sentence, window_view(&input, false).badge);
        }
    }

    fn normal_camera(liveness: Liveness, name: Option<AppName>) -> Facts {
        Facts {
            liveness,
            normal_camera_in_use: true,
            normal_camera_app: name,
            ..idle()
        }
    }

    #[test]
    fn the_normal_camera_in_use_while_hidden_and_idle_shows_the_camera_glyph() {
        for liveness in LIVENESS {
            for name in [None, Some(app("Teams"))] {
                let input = normal_camera(liveness, name);
                let shown = tray_view(&input, false, None);
                assert_eq!(shown.glyph, Glyph::Camera, "{input:?}");
            }
        }
    }

    #[test]
    fn the_normal_camera_tooltip_is_the_strip_sentence() {
        let input = normal_camera(Liveness::Live, Some(app("Teams")));
        let strip = window_view(&input, false).strip().cloned();
        assert_eq!(
            strip,
            Some(Message::with_app(
                "state-strip-normal-camera",
                &app("Teams")
            ))
        );
        assert_eq!(Some(tray_view(&input, true, None).sentence), strip);
        // No name known: ui-spec gives no nameless strip, so the badge.
        let nameless = normal_camera(Liveness::Live, None);
        assert_eq!(
            tray_view(&nameless, true, None).sentence,
            Message::plain("state-badge-normal-camera")
        );
    }

    #[test]
    fn the_normal_camera_sentence_keeps_the_app_name_while_hidden_and_not_live() {
        for liveness in [Liveness::NotStarted, Liveness::Stopped] {
            let input = normal_camera(liveness, Some(app("Teams")));
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.sentence.id(), "state-strip-normal-camera");
            assert_eq!(shown.sentence.app(), Some(&app("Teams")), "{liveness:?}");
        }
    }

    #[test]
    fn a_bare_face_row_puts_its_warning_in_the_sentence() {
        let expected = [
            "state-strip-face-lost-as-is",
            "state-strip-as-is-last-sent",
            "state-strip-as-is-not-sent",
        ];
        for (row, id) in BARE_ROWS.into_iter().zip(expected) {
            let input = facts_for(row);
            let shown = tray_view(&input, true, None);
            assert_eq!(
                Some(&shown.sentence),
                window_view(&input, false).bare_output_warning()
            );
            assert_eq!(shown.sentence.id(), id, "{row:?}");
        }
    }

    /// The bare-face and the not-covering rows: a face may be seen
    /// uncovered.
    fn uncovered_row(row: Row) -> bool {
        BARE_ROWS.contains(&row) || NOT_COVERING_ROWS.contains(&row)
    }

    /// The uncovered rows the part of `inputs_published(&PUBLISHED)` whose
    /// published policy is `published` reaches: both shown-here rows in
    /// every part (a picture as is or not covering that nobody reads), and
    /// the sent and last-sent rows of the published policy.
    fn uncovered_rows_reached(published: Option<PolicyOutput>) -> Vec<Row> {
        let mut rows = vec![Row::BareFaceShownHere, Row::NotCoveringShownHere];
        match published {
            Some(AS_IS) => rows.extend([Row::BareFaceSent, Row::BareFaceLastSent]),
            Some(NOT_COVERING) => {
                rows.extend([Row::NotCoveringSent, Row::NotCoveringLastSent]);
            }
            _ => {}
        }
        rows.sort_by_key(|row| index(*row));
        rows
    }

    /// Walks the part of `inputs_published(&PUBLISHED)` whose published
    /// policy is `published`, calling `check` with each input on an
    /// uncovered row, its window view and its tray; asserts that the whole
    /// part was walked and that exactly the rows [`uncovered_rows_reached`]
    /// names were met.
    fn walk_uncovered(
        published: Option<PolicyOutput>,
        mut check: impl FnMut(&Facts, &StateView, &TrayView),
    ) {
        let (mut walked, mut seen) = (0_usize, Vec::new());
        for (input, wanted) in inputs_published(&[published]) {
            walked += 1;
            let view = window_view(&input, false);
            if !uncovered_row(view.row) {
                continue;
            }
            check(&input, &view, &tray_view(&input, wanted, None));
            if !seen.contains(&view.row) {
                seen.push(view.row);
            }
        }
        assert_eq!(walked, INPUTS_PER_PUBLISHED, "{published:?}");
        seen.sort_by_key(|row| index(*row));
        assert_eq!(seen, uncovered_rows_reached(published), "{published:?}");
    }

    // A bare-face or not-covering row never has a mask glyph. One sweep for
    // both kinds of row, split by the published policy.

    #[test]
    fn no_uncovered_row_has_a_mask_glyph_published_none() {
        assert_never_a_mask_glyph(PUBLISHED[0]);
    }

    #[test]
    fn no_uncovered_row_has_a_mask_glyph_published_covered() {
        assert_never_a_mask_glyph(PUBLISHED[1]);
    }

    #[test]
    fn no_uncovered_row_has_a_mask_glyph_published_as_is() {
        assert_never_a_mask_glyph(PUBLISHED[2]);
    }

    #[test]
    fn no_uncovered_row_has_a_mask_glyph_published_not_covering() {
        assert_never_a_mask_glyph(PUBLISHED[3]);
    }

    /// Every input of its part on an uncovered row gives the camera glyph.
    fn assert_never_a_mask_glyph(published: Option<PolicyOutput>) {
        walk_uncovered(published, |input, _, shown| {
            assert_eq!(shown.glyph, Glyph::Camera, "{input:?}");
        });
    }

    // A bare-face or not-covering row never reads covered or resting in the
    // tray. One sweep for both kinds of row, split by the published policy.

    #[test]
    fn no_uncovered_row_reads_covered_or_resting_published_none() {
        assert_never_covered_or_resting(PUBLISHED[0]);
    }

    #[test]
    fn no_uncovered_row_reads_covered_or_resting_published_covered() {
        assert_never_covered_or_resting(PUBLISHED[1]);
    }

    #[test]
    fn no_uncovered_row_reads_covered_or_resting_published_as_is() {
        assert_never_covered_or_resting(PUBLISHED[2]);
    }

    #[test]
    fn no_uncovered_row_reads_covered_or_resting_published_not_covering() {
        assert_never_covered_or_resting(PUBLISHED[3]);
    }

    /// Every input of its part on an uncovered row says the window's
    /// warning in the tray, never a covered, resting or face-lost sentence.
    fn assert_never_covered_or_resting(published: Option<PolicyOutput>) {
        let forbidden = [
            "state-badge-face-covered",
            "state-badge-face-covered-with-app",
            RESTING,
            "state-badge-looking-for-face",
            "state-badge-looking-for-face-with-app",
        ];
        walk_uncovered(published, |input, view, shown| {
            let warning = view.bare_output_warning();
            assert!(warning.is_some(), "{input:?}");
            assert_eq!(Some(&shown.sentence), warning, "{input:?}");
            assert!(!forbidden.contains(&shown.sentence.id()), "{input:?}");
        });
    }

    #[test]
    fn a_not_covering_row_puts_its_warning_in_the_sentence() {
        let expected = [
            "state-strip-not-covering-sent",
            "state-strip-as-is-last-sent",
            "state-strip-not-covering-not-sent",
        ];
        for (row, id) in NOT_COVERING_ROWS.into_iter().zip(expected) {
            let input = facts_for(row);
            for wanted in [false, true] {
                let shown = tray_view(&input, wanted, None);
                assert_eq!(shown.glyph, Glyph::Camera, "{row:?}");
                assert_eq!(shown.sentence.id(), id, "{row:?}");
            }
        }
    }

    /// With the window hidden the tray is the status line: a frame planned
    /// with covering off that a reader takes, or may still hold after the
    /// loop stopped, is said there.
    #[test]
    fn a_not_covering_frame_sent_while_hidden_is_said_by_the_tray() {
        let sent = Facts {
            published: Some(NOT_COVERING),
            ..showing(NOT_COVERING)
        };
        let last_sent = Facts {
            liveness: Liveness::Stopped,
            published: Some(NOT_COVERING),
            ..idle()
        };
        for (input, id) in [
            (sent, "state-strip-not-covering-sent"),
            (last_sent, "state-strip-as-is-last-sent"),
        ] {
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.glyph, Glyph::Camera, "{input:?}");
            assert_eq!(shown.sentence, Message::plain(id), "{input:?}");
        }
    }

    #[test]
    fn a_show_as_is_frame_keeps_the_bare_face_warning_while_hidden() {
        let input = Facts {
            liveness: Liveness::Stopped,
            published: Some(AS_IS),
            ..idle()
        };
        let shown = tray_view(&input, false, None);
        assert_eq!(shown.glyph, Glyph::Camera);
        assert_eq!(
            shown.sentence,
            Message::plain("state-strip-as-is-last-sent")
        );
    }

    /// The whole table: only a known reader with a loop (existing or
    /// starting) is cut; an unknown count and no reader are not, and with
    /// no loop a known reader loses nothing.
    #[test]
    fn quit_cuts_a_reader_only_with_a_known_reader_and_a_loop() {
        for readers in [Readers::Reading, Readers::NoReader, Readers::Unknown] {
            for loop_exists_or_starting in [false, true] {
                let expected = readers == Readers::Reading && loop_exists_or_starting;
                assert_eq!(
                    quit_cuts_a_reader(readers, loop_exists_or_starting),
                    expected,
                    "{readers:?}, loop {loop_exists_or_starting}"
                );
            }
        }
    }

    /// The bool is true from the keeper's `Starting` on, so a Quit in the
    /// second before a reader's loop sends its first frame would cut it.
    #[test]
    fn a_quit_while_a_loop_starts_for_a_reader_cuts_it() {
        let starting = Facts {
            liveness: Liveness::NotStarted,
            loop_exists_or_starting: true,
            ..idle()
        };
        let reading = Facts {
            readers: Readers::Reading,
            ..starting
        };
        assert!(quit_cuts_a_reader(
            reading.readers,
            reading.loop_exists_or_starting
        ));
    }

    /// A reader is known, no loop runs and a start failed (a reader's start,
    /// or a loop released for feeding nothing): the tray shows the failed
    /// start's row, not resting.
    #[test]
    fn a_failed_reader_start_shows_its_error_in_the_tray_not_resting() {
        let base = Facts {
            readers: Readers::Reading,
            start_failed: true,
            ..idle()
        };
        let busy = Facts {
            capture_error: Some(CaptureErrorKind::Busy),
            start_failure: Some(StartFailure::CameraUnavailable),
            ..base.clone()
        };
        // A reader's start that found no camera: its own row's badge.
        let no_camera = Facts {
            capture_error: Some(CaptureErrorKind::NoCamera),
            start_failure: Some(StartFailure::NoCamera),
            ..base.clone()
        };
        let shown = tray_view(&no_camera, false, None);
        assert_eq!(shown.glyph, Glyph::MaskWithDot);
        assert_eq!(shown.sentence.id(), "state-badge-no-camera");
        for input in [base, busy, no_camera] {
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{input:?}");
            assert_ne!(shown.sentence.id(), RESTING, "{input:?}");
        }
    }

    #[test]
    fn close_hides_only_with_a_known_tray() {
        assert_eq!(close_action(TrayPresence::Present), CloseAction::Hide);
        assert_eq!(close_action(TrayPresence::Absent), CloseAction::Quit);
        assert_eq!(close_action(TrayPresence::Unknown), CloseAction::Quit);
    }

    /// 마지막 장면에서 멈추기 sends a frame its cover drew covered: wherever
    /// the freeze is on screen, composed or published, under every liveness
    /// and reader count, no bare-face predicate holds: no bare-face row, no
    /// bare-face warning, no camera glyph (the tray's bare-face state), no
    /// warning tone on its own row, and its strip is a notice without a
    /// close, as the other face-lost notices are.
    #[test]
    fn the_freeze_is_never_a_bare_face_state() {
        let slots = [None, Some(FREEZE)];
        for liveness in LIVENESS {
            for readers in READERS {
                for (picture, composed, published) in slots
                    .iter()
                    .flat_map(|p| slots.iter().map(move |c| (*p, *c)))
                    .flat_map(|(p, c)| slots.iter().map(move |s| (p, c, *s)))
                {
                    let input = Facts {
                        liveness,
                        readers,
                        picture,
                        composed,
                        published,
                        ..facts()
                    };
                    let case = format!("{input:?}");
                    let shown = window_view(&input, false);
                    assert!(!BARE_ROWS.contains(&shown.row), "{case}");
                    assert_eq!(shown.bare_output_warning(), None, "{case}");
                    for wanted in [false, true] {
                        let tray = tray_view(&input, wanted, None);
                        assert_ne!(tray.glyph, Glyph::Camera, "{case}");
                    }
                    if shown.row == Row::FaceNotFoundFrozen {
                        assert_eq!(shown.tone, Tone::Neutral, "{case}");
                        assert!(!strip_can_close(shown.row), "{case}");
                    }
                }
            }
        }
        assert_eq!(
            strip_can_close(Row::FaceNotFoundFrozen),
            strip_can_close(Row::FaceNotFoundBlurred)
        );
    }

    /// While the keeper waits for a reader that left (a known zero) or
    /// cannot be counted (unknown), with the window not shown (no picture),
    /// the row and the tray say what they said while the reader was there,
    /// never "resting"; "show as is" and covering switched off still warn of
    /// the uncovered frame, and a loop another host feeds still reads as
    /// such.
    #[test]
    fn the_row_and_the_tray_during_the_wait_say_what_is_sent() {
        // `Stopped`: a running loop whose last composed frame is stale.
        let cases = [Liveness::Live, Liveness::Stopped]
            .into_iter()
            .flat_map(|liveness| {
                [SessionState::Owner, SessionState::NotOwner].map(|s| (liveness, s))
            });
        for (liveness, session) in cases {
            for policy in [
                PolicyOutput::Covered,
                BLUR,
                SOLID,
                FREEZE,
                AS_IS,
                NOT_COVERING,
            ] {
                let with_reader = Facts {
                    liveness,
                    picture: None,
                    composed: Some(policy),
                    published: Some(policy),
                    session,
                    ..facts()
                };
                for readers in [Readers::NoReader, Readers::Unknown] {
                    let waiting = Facts {
                        readers,
                        reader_lately: true,
                        ..with_reader.clone()
                    };
                    let case = format!("{waiting:?}");
                    let row = window_view(&waiting, false).row;
                    assert_eq!(row, window_view(&with_reader, false).row, "{case}");
                    assert_eq!(
                        tray_view(&waiting, false, None),
                        tray_view(&with_reader, false, None),
                        "{case}"
                    );
                }
                let gone = Facts {
                    readers: Readers::NoReader,
                    ..with_reader.clone()
                };
                if session == SessionState::Owner && liveness == Liveness::Live {
                    assert_gone_reader_reads_the_policy(&gone, policy);
                }
            }
        }
    }

    /// Once the reader is known to be gone, the window's row is the
    /// policy's, and the tray says previewing, but for "as is" and covering
    /// switched off, whose uncovered frame the tray still warns of.
    fn assert_gone_reader_reads_the_policy(gone: &Facts, policy: PolicyOutput) {
        assert_eq!(
            window_view(gone, false).row,
            row_of_policy(policy),
            "{policy:?}"
        );
        let tray = tray_view(gone, false, None);
        let warning = match policy {
            AS_IS => Some("state-strip-as-is-not-sent"),
            NOT_COVERING => Some("state-strip-not-covering-not-sent"),
            _ => None,
        };
        if let Some(warning) = warning {
            assert_eq!(tray.glyph, Glyph::Camera, "{policy:?}");
            assert_eq!(tray.sentence, Message::plain(warning), "{policy:?}");
        } else {
            assert_eq!(tray.glyph, Glyph::HollowMask, "{policy:?}");
            assert_eq!(tray.sentence, Message::plain(PREVIEWING), "{policy:?}");
        }
    }

    /// The window's row for a picture under `policy`, written out again.
    fn row_of_policy(policy: PolicyOutput) -> Row {
        match policy {
            PolicyOutput::Covered | PolicyOutput::Holding => Row::FaceCovered,
            BLUR => Row::FaceNotFoundBlurred,
            SOLID => Row::FaceNotFoundSolid,
            FREEZE => Row::FaceNotFoundFrozen,
            AS_IS => Row::BareFaceShownHere,
            NOT_COVERING => Row::NotCoveringShownHere,
            PolicyOutput::NoPerson => Row::NoPerson,
            PolicyOutput::Neutral => Row::Preparing,
        }
    }

    const STEP: Option<SetupStep> = Some(SetupStep::CameraAccess);
    const SETUP: &str = "state-badge-setup-needed";

    #[test]
    fn the_tray_reads_setup_needed_during_a_step_with_no_loop() {
        // Premise: with no step this would rest, or read as starting.
        assert_eq!(tray_view(&idle(), false, None).glyph, Glyph::HollowMask);
        assert_eq!(tray_view(&idle(), true, None).glyph, Glyph::HollowMask);
        for wanted in [true, false] {
            let shown = tray_view(&idle(), wanted, STEP);
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{wanted}");
            assert_eq!(shown.sentence, Message::plain(SETUP), "{wanted}");
        }
        // A start failure the keeper still holds reads as its own row, or
        // rests, without a step; with one, setup needed.
        let kept = Facts {
            start_failed: true,
            start_failure: Some(StartFailure::NoCamera),
            ..idle()
        };
        let no_camera = Message::plain("state-badge-no-camera");
        assert_eq!(tray_view(&kept, true, None).sentence, no_camera);
        assert_eq!(tray_view(&kept, false, None).glyph, Glyph::HollowMask);
        for wanted in [true, false] {
            let shown = tray_view(&kept, wanted, STEP);
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{wanted}");
            assert_eq!(shown.sentence, Message::plain(SETUP), "{wanted}");
        }
    }

    #[test]
    fn the_tray_reads_starting_while_checking_and_setup_needed_in_the_garim_camera_step() {
        let preparing = Message::plain("state-badge-preparing");
        for input in [idle(), facts()] {
            for wanted in [true, false] {
                let shown = tray_view(&input, wanted, Some(SetupStep::Checking));
                assert_eq!(shown.glyph, Glyph::HollowMask, "{wanted}");
                assert_eq!(shown.sentence, preparing, "{wanted}");
                for step in asking_driver_steps() {
                    let shown = tray_view(&input, wanted, Some(SetupStep::Driver(step)));
                    assert_eq!(shown.glyph, Glyph::MaskWithDot, "{step:?}");
                    assert_eq!(shown.sentence, Message::plain(SETUP), "{step:?}");
                }
            }
        }
    }

    /// Every Garim Camera screen, walked through an exhaustive match (no
    /// wildcard): a new variant does not compile until it is given its
    /// place in the chain, so the list cannot be left behind.
    fn every_driver_step() -> Vec<DriverStep> {
        use DriverStep as S;
        let after = |step| match step {
            S::Install => Some(S::SwitchOn),
            S::SwitchOn => Some(S::RestartGarim),
            S::RestartGarim => Some(S::RestartMac),
            S::RestartMac => Some(S::MoveToApplications),
            S::MoveToApplications => Some(S::Blocked),
            S::Blocked => Some(S::Failed),
            S::Failed => Some(S::Finding),
            S::Finding => Some(S::Unreadable),
            S::Unreadable => Some(S::StillMissing),
            S::StillMissing => Some(S::RestartFailed),
            S::RestartFailed => None,
        };
        std::iter::successors(Some(S::Install), |&step| after(step)).collect()
    }

    /// The Garim Camera screens that ask something of the user; the finding
    /// frame asks nothing and reads as getting ready.
    fn asking_driver_steps() -> Vec<DriverStep> {
        every_driver_step()
            .into_iter()
            .filter(|step| *step != DriverStep::Finding)
            .collect()
    }

    #[test]
    fn the_driver_steps_are_walked_once_each() {
        let steps = every_driver_step();
        for (index, step) in steps.iter().enumerate() {
            assert!(!steps[..index].contains(step), "{step:?} twice");
        }
        assert_eq!(steps.len(), 11);
    }

    #[test]
    fn finding_reads_getting_ready_in_the_tray() {
        let preparing = Message::plain("state-badge-preparing");
        let finding = Some(SetupStep::Driver(DriverStep::Finding));
        for input in [idle(), facts()] {
            for wanted in [true, false] {
                let shown = tray_view(&input, wanted, finding);
                assert_eq!(shown.glyph, Glyph::HollowMask, "{wanted}");
                assert_eq!(shown.sentence, preparing, "{wanted}");
            }
        }
    }

    #[test]
    fn normal_camera_in_use_during_the_garim_camera_step_keeps_the_camera_glyph() {
        let input = facts_for(Row::NormalCameraInUse);
        let steps = every_driver_step()
            .into_iter()
            .map(SetupStep::Driver)
            .chain([SetupStep::Checking]);
        for step in steps {
            let shown = tray_view(&input, true, Some(step));
            assert_eq!(shown, tray_view(&input, true, None), "{step:?}");
            assert_eq!(shown.glyph, Glyph::Camera, "{step:?}");
        }
    }

    #[test]
    fn a_bare_face_or_normal_camera_row_outranks_the_setup_step_in_the_tray() {
        let rows = BARE_ROWS.into_iter().chain(NOT_COVERING_ROWS);
        for row in rows.chain([Row::NormalCameraInUse]) {
            let input = facts_for(row);
            assert_eq!(window_row(&input), row, "premise");
            for wanted in [true, false] {
                let shown = tray_view(&input, wanted, STEP);
                assert_eq!(shown, tray_view(&input, wanted, None), "{row:?}");
                assert_eq!(shown.glyph, Glyph::Camera, "{row:?}");
            }
        }
    }

    #[test]
    fn without_a_step_the_tray_is_as_before() {
        // `Row::Resting` and `Row::Previewing` are no window rows;
        // `every_row_has_its_glyph` reads their facts.
        let window_rows = ALL_ROWS
            .into_iter()
            .filter(|row| !matches!(row, Row::Resting | Row::Previewing));
        for row in window_rows {
            let input = facts_for(row);
            assert_eq!(window_row(&input), row, "premise");
            let shown = tray_view(&input, true, None);
            assert_eq!(shown.glyph, expected_glyph(row), "{row:?}");
            // Only the rows whose own badge says so read setup needed.
            let own = window_view(&input, false).badge == Message::plain(SETUP);
            assert_eq!(shown.sentence == Message::plain(SETUP), own, "{row:?}");
        }
        let shown = tray_view(&idle(), false, None);
        assert_eq!(shown.glyph, Glyph::HollowMask);
        assert_eq!(shown.sentence, Message::plain(RESTING));
    }

    // Nobody reads: the tray rests whatever the window's own picture is.

    /// `facts` with a known count of none and none the keeper waits for.
    fn nobody_reading(facts: Facts) -> Facts {
        Facts {
            readers: Readers::NoReader,
            reader_lately: false,
            ..facts
        }
    }

    /// The seven rows by which a live loop's window says what its own
    /// picture is, each with facts that give it while nobody reads.
    fn pictures_nobody_reads() -> [(Row, Facts); 6] {
        [
            (Row::FaceCovered, nobody_reading(facts())),
            (Row::FaceNotFoundBlurred, nobody_reading(showing(BLUR))),
            (Row::FaceNotFoundSolid, nobody_reading(showing(SOLID))),
            (Row::FaceNotFoundFrozen, nobody_reading(showing(FREEZE))),
            (
                Row::NoPerson,
                nobody_reading(showing(PolicyOutput::NoPerson)),
            ),
            (
                Row::Preparing,
                nobody_reading(showing(PolicyOutput::Neutral)),
            ),
        ]
    }

    /// The rows of [`pictures_nobody_reads`] by which a live loop's window
    /// shows its own picture: all but the neutral frame's, which is a start
    /// under way.
    fn previews() -> impl Iterator<Item = (Row, Facts)> {
        pictures_nobody_reads()
            .into_iter()
            .filter(|(row, _)| *row != Row::Preparing)
    }

    /// The window shows a live picture nobody reads: the camera is on and
    /// nothing is sent to an application.
    #[test]
    fn the_tray_says_previewing_for_the_windows_own_preview() {
        for (row, input) in previews() {
            let view = window_view(&input, false);
            assert_eq!(view.row, row, "premise");
            assert!(matches!(view.picture, Picture::Preview { .. }));
            let shown = tray_view(&input, true, None);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{row:?}");
            assert_eq!(shown.sentence, Message::plain(PREVIEWING), "{row:?}");
        }
    }

    /// A pin: after the window stops asking, the loop lives on until the
    /// keeper's turn stops it, its camera on and its picture sent to no
    /// application: the tray says previewing, never that a face is covered
    /// for a reader, nor resting.
    #[test]
    fn previewing_holds_while_the_loop_outlives_the_windows_ask() {
        for (row, input) in previews() {
            assert_eq!(input.liveness, Liveness::Live, "premise");
            let shown = tray_view(&input, false, None);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{row:?}");
            assert_eq!(shown.sentence, Message::plain(PREVIEWING), "{row:?}");
        }
    }

    /// A start under way (the window's row "getting ready", from the
    /// neutral frame or before a loop runs) nobody reads is never rest and
    /// never a preview on the tray, whether or not anything wants it.
    #[test]
    fn a_start_under_way_is_never_rest_on_the_tray() {
        let neutral = nobody_reading(showing(PolicyOutput::Neutral));
        let starting = Facts {
            readers: Readers::NoReader,
            loop_exists_or_starting: true,
            ..idle()
        };
        for (row, input) in [(Row::Preparing, neutral), (Row::Starting, starting)] {
            assert_eq!(window_row(&input), row, "premise");
            for wanted in [false, true] {
                let shown = tray_view(&input, wanted, None);
                assert_eq!(shown.glyph, Glyph::HollowMask, "{row:?} {wanted}");
                let preparing = Message::plain("state-badge-preparing");
                assert_eq!(shown.sentence, preparing, "{row:?} {wanted}");
            }
        }
    }

    /// Rules 4 and 6 of [`tray_view`], by case: an end awaited or overdue,
    /// a start under way that nothing wants, no loop, and the join that
    /// follows the camera's end (nothing wanted, then the window asking).
    /// A count that is not known keeps a live picture's own glyph and badge.
    #[test]
    fn the_tray_rests_only_when_no_end_is_awaited_and_no_loop_exists_or_starts() {
        let joining = Facts {
            readers: Readers::Unknown,
            ..stopping(CameraEnd::NotAwaited)
        };
        let starting = Facts {
            loop_exists_or_starting: true,
            ..idle()
        };
        let unknown = Facts {
            readers: Readers::Unknown,
            ..facts()
        };
        let plain = Message::plain;
        // (case, facts, wanted, glyph, sentence)
        let table = [
            (
                "awaited",
                stopping(CameraEnd::Awaited),
                false,
                Glyph::HollowMask,
                plain(CLOSING),
            ),
            (
                "overdue",
                stopping(CameraEnd::Overdue),
                false,
                Glyph::MaskWithDot,
                plain(NOT_RELEASED),
            ),
            (
                "starting, unwanted",
                starting,
                false,
                Glyph::HollowMask,
                plain("state-badge-preparing"),
            ),
            ("no loop", idle(), false, Glyph::HollowMask, plain(RESTING)),
            (
                "the join",
                joining.clone(),
                false,
                Glyph::HollowMask,
                plain(RESTING),
            ),
            (
                "the join, wanted",
                joining,
                true,
                Glyph::MaskWithDot,
                plain("state-badge-stopped"),
            ),
            (
                "unknown count",
                unknown.clone(),
                true,
                Glyph::SolidMask,
                window_view(&unknown, false).badge,
            ),
        ];
        for (case, input, wanted, glyph, sentence) in table {
            let shown = tray_view(&input, wanted, None);
            assert_eq!((shown.glyph, shown.sentence), (glyph, sentence), "{case}");
        }
    }

    /// A frame a reader may hold that went out uncovered outranks the
    /// camera's end, on the window and the tray alike.
    #[test]
    fn the_bare_face_warnings_outrank_closing_and_not_released() {
        let last_sent = [
            (Row::BareFaceLastSent, AS_IS),
            (Row::NotCoveringLastSent, NOT_COVERING),
        ];
        for end in [CameraEnd::Awaited, CameraEnd::Overdue] {
            for (row, published) in last_sent {
                let input = Facts {
                    published: Some(published),
                    ..stopping(end)
                };
                assert_eq!(window_row(&input), row, "{end:?}");
                for wanted in [false, true] {
                    let shown = tray_view(&input, wanted, None);
                    assert_eq!(shown.glyph, Glyph::Camera, "{row:?} {end:?}");
                    let warning = Message::plain("state-strip-as-is-last-sent");
                    assert_eq!(shown.sentence, warning, "{row:?} {end:?}");
                }
            }
        }
    }

    /// Rules 2 and 3 of [`tray_view`] come before rule 4: a set-up step and
    /// the normal camera in use are said while a camera's end is awaited or
    /// overdue.
    #[test]
    fn a_setup_step_and_the_normal_camera_outrank_the_cameras_end() {
        let preparing = Message::plain("state-badge-preparing");
        for end in [CameraEnd::Awaited, CameraEnd::Overdue] {
            let input = stopping(end);
            let shown = tray_view(&input, false, STEP);
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{end:?}");
            assert_eq!(shown.sentence, Message::plain(SETUP), "{end:?}");
            let shown = tray_view(&input, false, Some(SetupStep::Checking));
            assert_eq!(shown.glyph, Glyph::HollowMask, "{end:?}");
            assert_eq!(shown.sentence, preparing, "{end:?}");
            let camera = Facts {
                normal_camera_in_use: true,
                ..stopping(end)
            };
            assert_eq!(
                tray_view(&camera, false, None).glyph,
                Glyph::Camera,
                "{end:?}"
            );
        }
    }

    /// A setup step outranks the tray's resting: with a picture nobody reads
    /// and the step shown, the tray says setup is needed.
    #[test]
    fn a_setup_step_outranks_nobody_reads() {
        for (row, input) in pictures_nobody_reads() {
            assert_eq!(window_row(&input), row, "premise");
            for wanted in [false, true] {
                let shown = tray_view(&input, wanted, STEP);
                assert_eq!(shown.glyph, Glyph::MaskWithDot, "{row:?} {wanted}");
                let setup = Message::plain(SETUP);
                assert_eq!(shown.sentence, setup, "{row:?} {wanted}");
            }
        }
    }

    /// A count that is not known never rests the tray by that rule (ui-spec
    /// section 3): a shown window with a covered picture gives the solid
    /// mask, each row its own glyph and badge.
    #[test]
    fn an_unknown_count_does_not_rest_the_tray() {
        for (row, input) in pictures_nobody_reads() {
            let input = Facts {
                readers: Readers::Unknown,
                ..input
            };
            assert_eq!(window_row(&input), row, "premise");
            let shown = tray_view(&input, true, None);
            assert_eq!(shown.glyph, expected_glyph(row), "{row:?}");
            let badge = window_view(&input, false).badge;
            assert_eq!(shown.sentence, badge, "{row:?}");
            assert_ne!(shown.sentence.id(), RESTING, "{row:?}");
        }
    }

    /// The one class of input whose tray is not the tray of the rule below:
    /// no picture held, a composed frame that goes as is (by "show as is" or
    /// with covering off), nobody reads.
    fn as_is_composed_with_no_picture_nobody_reads(f: &Facts) -> bool {
        f.picture.is_none()
            && (f.composed == Some(AS_IS) || f.composed == Some(NOT_COVERING))
            && f.readers == Readers::NoReader
            && !f.reader_lately
    }

    /// With no picture held, a composed frame that goes as is and nobody
    /// reading, the tray warns of the bare face as the window does, where
    /// the tray of a window that rested said 쉬는 중.
    #[test]
    fn a_composed_as_is_frame_with_no_picture_warns_in_the_tray() {
        let input = Facts {
            picture: None,
            composed: Some(AS_IS),
            published: None,
            ..nobody_reading(facts())
        };
        assert!(as_is_composed_with_no_picture_nobody_reads(&input));
        assert_eq!(window_row(&input), Row::BareFaceShownHere);
        assert_eq!(window_row_with_the_resting_rule(&input), Row::Resting);
        for wanted in [false, true] {
            let shown = tray_view(&input, wanted, None);
            assert_eq!(shown.glyph, Glyph::Camera, "{wanted}");
            let warning = Message::plain("state-strip-as-is-not-sent");
            assert_eq!(shown.sentence, warning, "{wanted}");
        }
    }

    /// The tray is the tray of `window_row` with its rule for no reader
    /// (the oracle below) for every input but three classes: a live picture
    /// nobody reads, where the oracle rested and the tray says previewing
    /// (the neutral frame's row, a start under way, its own badge); the one
    /// above,
    /// which `a_composed_as_is_frame_with_no_picture_warns_in_the_tray`
    /// pins; and a background note on one of its three rows once the first
    /// four rules of [`tray_view`] have passed it by (no bare face, no
    /// normal camera, no setup step in this sweep, not resting), which says
    /// the note with the dot for a fault that cannot run. Split in four by
    /// the published policy, each part over its whole slice of
    /// `inputs_published(&PUBLISHED)`, so no part runs near the runner's
    /// time limit.
    #[test]
    fn the_tray_equals_the_old_tray_but_the_as_is_composed_class_published_none() {
        assert_tray_equals_the_old_tray(PUBLISHED[0]);
    }

    #[test]
    fn the_tray_equals_the_old_tray_but_the_as_is_composed_class_published_covered() {
        assert_tray_equals_the_old_tray(PUBLISHED[1]);
    }

    #[test]
    fn the_tray_equals_the_old_tray_but_the_as_is_composed_class_published_as_is() {
        assert_tray_equals_the_old_tray(PUBLISHED[2]);
    }

    #[test]
    fn the_tray_equals_the_old_tray_but_the_as_is_composed_class_published_not_covering() {
        assert_tray_equals_the_old_tray(PUBLISHED[3]);
    }

    /// The four parts above cover `inputs_published(&PUBLISHED)` exactly:
    /// one part per published value, each asserting its own count. So do
    /// the four parts of
    /// `the_resting_rule_overrides_every_other_row_when_hidden_and_unwanted_*`
    /// and `a_known_reader_while_hidden_never_reads_resting_*`.
    const _: () =
        assert!(PUBLISHED.len() * INPUTS_PER_PUBLISHED == 3 * 9 * 9 * 4 * 3 * 6 * 3 * 512 * 3);

    /// The check of the four tests above over the inputs whose published
    /// policy is `published`; asserts that each of them was checked.
    fn assert_tray_equals_the_old_tray(published: Option<PolicyOutput>) {
        let (mut compared, mut exempt, mut noted) = (0_usize, 0_usize, 0_usize);
        let mut previewed = 0_usize;
        for (input, wanted) in inputs_published(&[published]) {
            let shown = tray_view(&input, wanted, None);
            let before = tray_with_the_resting_rule(&input, wanted, None);
            if as_is_composed_with_no_picture_nobody_reads(&input) && shown != before {
                assert_eq!(shown.glyph, Glyph::Camera, "{input:?} {wanted}");
                let warning = Message::plain(if input.composed == Some(AS_IS) {
                    "state-strip-as-is-not-sent"
                } else {
                    "state-strip-not-covering-not-sent"
                });
                assert_eq!(shown.sentence, warning, "{input:?} {wanted}");
                exempt += 1;
                continue;
            }
            let row = window_row(&input);
            // Where the old tray rested because nobody read a live picture,
            // the tray says previewing; the neutral frame's row, a start
            // under way, keeps its own badge.
            let nobody = input.readers == Readers::NoReader && !input.reader_lately;
            if nobody && (nobody_reads(&input, row) || row == Row::Preparing) {
                assert_eq!(before.sentence, Message::plain(RESTING), "{input:?}");
                let sentence = if row == Row::Preparing {
                    window_view(&input, false).badge
                } else {
                    Message::plain(PREVIEWING)
                };
                let expected = TrayView {
                    glyph: Glyph::HollowMask,
                    sentence,
                };
                assert_eq!(shown, expected, "{input:?} {wanted}");
                previewed += 1;
                continue;
            }
            let resting = resting_by_rule(&input, wanted);
            if let Some(note) = input.background_note.filter(|_| is_background_row(row))
                && !resting
            {
                let glyph = match note.fault {
                    BackgroundFault::CannotRun => Glyph::MaskWithDot,
                    BackgroundFault::Waiting => Glyph::SolidMask,
                };
                let expected = TrayView {
                    glyph,
                    sentence: Message::plain(note.strip_id()),
                };
                assert_eq!(shown, expected, "{input:?} {wanted}");
                assert_eq!(before.glyph, Glyph::SolidMask, "{input:?} {wanted}");
                noted += 1;
                continue;
            }
            assert_eq!(shown, before, "{input:?} {wanted}");
            compared += 1;
        }
        assert!(compared > 0 && exempt > 0 && previewed > 0, "{published:?}");
        // A frame published as is or not covering, with a possible reader,
        // is a bare-face or not-covering row, never one the note is said on.
        let uncovered = matches!(published, Some(AS_IS | NOT_COVERING));
        assert_eq!(noted > 0, !uncovered, "{published:?}");
        assert_eq!(
            compared + exempt + noted + previewed,
            INPUTS_PER_PUBLISHED,
            "{published:?}"
        );
    }

    /// The oracle: `window_row` with the rule it had between rules 15 and
    /// 16, by which a live loop that reached the policy's rule with no
    /// reader, and none the keeper waits for, read [`Row::Resting`].
    fn window_row_with_the_resting_rule(facts: &Facts) -> Row {
        let reader_may_hold = facts.readers != Readers::NoReader || facts.reader_lately;
        let live = facts.liveness == Liveness::Live;
        if facts.published == Some(AS_IS) && reader_may_hold {
            if live {
                Row::BareFaceSent
            } else {
                Row::BareFaceLastSent
            }
        } else if facts.published == Some(NOT_COVERING) && reader_may_hold {
            if live {
                Row::NotCoveringSent
            } else {
                Row::NotCoveringLastSent
            }
        } else if facts.picture == Some(AS_IS) && live {
            Row::BareFaceShownHere
        } else if facts.picture == Some(NOT_COVERING) && live {
            Row::NotCoveringShownHere
        } else if facts.normal_camera_in_use {
            Row::NormalCameraInUse
        } else if facts.capture_error == Some(CaptureErrorKind::Permission) {
            if facts.access == Some(Access::Pending) {
                Row::CameraAccessAsking
            } else {
                Row::CameraPermissionOff
            }
        } else if let Some(row) = failed_start_row(facts) {
            row
        } else if facts.liveness == Liveness::Stopped || facts.start_failed {
            Row::Stopped
        } else if facts.liveness == Liveness::NotStarted
            || facts.session == SessionState::NotStarted
            || (facts.session == SessionState::NotFeeding && !facts.transport_start_failed)
        {
            Row::Starting
        } else if facts.session == SessionState::DriverAbsent {
            Row::GarimCameraMissing
        } else if facts.session == SessionState::NotFeeding {
            Row::NotFeeding
        } else if facts.session == SessionState::NotOwner && reader_may_hold {
            Row::OtherFeeder
        } else if running_on_unavailable_camera(facts) {
            if facts.reopening {
                Row::Starting
            } else if facts.chosen_camera_not_found {
                Row::ChosenCameraAbsent
            } else {
                Row::CameraCannotOpen
            }
        } else if facts.inference_failed {
            Row::InferenceUnavailable
        } else if !reader_may_hold {
            Row::Resting
        } else {
            row_for_policy(facts.picture.or(facts.composed))
        }
    }

    /// The oracle: `tray_view` over [`window_row_with_the_resting_rule`].
    /// Its badge names the applications as `badge_for` named them before it
    /// asked whether a reader may hold frames (`reader_lately` set makes
    /// that question true); the tray reads no strip of the resting row, so
    /// `picture_for` serves as it is.
    fn tray_with_the_resting_rule(
        facts: &Facts,
        wanted: bool,
        setup: Option<SetupStep>,
    ) -> TrayView {
        let row = window_row_with_the_resting_rule(facts);
        let named = Facts {
            reader_lately: true,
            ..facts.clone()
        };
        let view = StateView {
            row,
            badge: badge_for(row, &named),
            tone: tone_for(row),
            picture: picture_for(row, facts),
            action: None,
        };
        let (glyph, sentence) = match view.row {
            Row::BareFaceSent
            | Row::BareFaceLastSent
            | Row::BareFaceShownHere
            | Row::NotCoveringSent
            | Row::NotCoveringLastSent
            | Row::NotCoveringShownHere => {
                let warning = view.bare_output_warning().unwrap_or(&view.badge);
                (Glyph::Camera, warning.clone())
            }
            Row::NormalCameraInUse => (Glyph::Camera, view.strip().unwrap_or(&view.badge).clone()),
            _ if setup.is_some() => (
                Glyph::MaskWithDot,
                Message::plain("state-badge-setup-needed"),
            ),
            _ if resting_by_rule(facts, wanted) => {
                (Glyph::HollowMask, badge_for(Row::Resting, facts))
            }
            row => (glyph_for(row), view.badge),
        };
        TrayView { glyph, sentence }
    }
}

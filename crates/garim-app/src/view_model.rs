// SPDX-License-Identifier: GPL-3.0-or-later
//! What the main window shows for the pipeline's state: the rows of the state
//! table in `docs/ui-spec.md` section 4, as badge, tone, picture and action.
//!
//! Invariants:
//! - Pure: no clock, no lock, no thread, no UI or Fluent call. The caller
//!   passes the status and the time in and draws the result.
//! - User-visible text is never here, only Fluent message identifiers, all
//!   listed in [`STATE_IDS`] (ui-spec section 8).
//! - While "show as is" sends a bare face to a reader, the window says so
//!   and no other row can hide it (`privacy-invariants.md`, ADR-0004).

use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, FaceLostSetting, PolicyOutput, WholeFrameFill};

use crate::pipeline::Status;

/// Every Fluent identifier this module returns, and only those, so the files
/// that hold the strings can be checked against it. The identifiers ending in
/// `-with-app`, and `state-strip-normal-camera`, take the argument `$app`;
/// a [`Message`] carrying one of them always has [`Message::app`] set.
pub const STATE_IDS: &[&str] = &[
    "state-badge-face-covered",
    "state-badge-face-covered-with-app",
    "state-badge-resting",
    "state-badge-setup-needed",
    "state-badge-normal-camera",
    "state-badge-normal-camera-with-app",
    "state-badge-looking-for-face",
    "state-badge-looking-for-face-with-app",
    "state-strip-normal-camera",
    "state-strip-face-lost-blurred",
    "state-strip-face-lost-solid",
    "state-strip-face-lost-image",
    "state-strip-face-lost-as-is",
    "state-panel-permission-title",
    "state-panel-permission-body",
    "state-action-open-camera-settings",
    "state-action-how-to-switch",
];

/// Who reads the Garim Camera.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Readers {
    /// No app reads it.
    NoReader,
    /// At least one app reads it.
    Reading,
    /// The platform cannot tell. Never treated as "no reader".
    Unknown,
}

/// An application's name as the system reports it; shown untranslated.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AppName(pub String);

/// The facts the state table is chosen from.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PipelineStatus {
    /// The policy of the last frame actually published (`Published::policy()`),
    /// not the plan's, so a frame that fell back reads as `Neutral`.
    pub policy: PolicyOutput,
    /// Why capture last failed, if it is failing now.
    pub capture_error: Option<CaptureErrorKind>,
    /// Who reads the Garim Camera.
    pub readers: Readers,
    /// A meeting app reads a camera other than the Garim Camera.
    pub normal_camera_in_use: bool,
    /// The app reading the Garim Camera, when known.
    pub garim_camera_app: Option<AppName>,
    /// The app using the normal camera, when known; may differ from
    /// `garim_camera_app`.
    pub normal_camera_app: Option<AppName>,
}

/// A row of the state table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    /// An app reads the Garim Camera and every face is covered (or held).
    FaceCovered,
    /// No app reads the Garim Camera.
    Resting,
    /// Camera permission is off.
    CameraPermissionOff,
    /// A meeting app uses the normal camera.
    NormalCameraInUse,
    /// Face not found; the whole frame is blurred.
    FaceNotFoundBlurred,
    /// Face not found; a solid frame is sent.
    FaceNotFoundSolid,
    /// Face not found; the chosen image is sent.
    FaceNotFoundImage,
    /// Face not found; the picture goes out as it is, bare face included.
    FaceNotFoundShownAsIs,
    /// A state whose row ui-spec has not decided yet.
    Undecided(Undecided),
}

/// States with no row in ui-spec yet; their content is still to be decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Undecided {
    /// The neutral frame is going out (start-up, device change, error).
    NeutralPicture,
    /// Nobody is in the picture.
    NoPerson,
}

/// A Fluent message to format. Only this module builds one, and it sets the
/// application name exactly for the identifiers that take `$app`, so a
/// caller never holds a message whose `$app` has no value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Message {
    id: &'static str,
    app: Option<AppName>,
}

impl Message {
    const fn plain(id: &'static str) -> Message {
        Message { id, app: None }
    }

    fn with_app(id: &'static str, app: &AppName) -> Message {
        Message {
            id,
            app: Some(app.clone()),
        }
    }

    /// The Fluent identifier; one of [`STATE_IDS`].
    pub const fn id(&self) -> &'static str {
        self.id
    }

    /// The value of `$app`: `Some` exactly when the identifier takes it.
    pub const fn app(&self) -> Option<&AppName> {
        self.app.as_ref()
    }
}

/// The badge's colour role; the window maps it to a design token.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    /// Green; used for "face covered" only (ADR-0005).
    Positive,
    /// Yellow.
    Warning,
    /// Dark grey.
    Neutral,
}

/// What fills the preview area.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Picture {
    /// The live processed picture, with an optional strip along its bottom.
    Preview {
        /// The strip's message, if any.
        strip: Option<Message>,
    },
    /// A panel in place of the picture.
    Panel {
        /// Fluent identifier of the headline.
        title: &'static str,
        /// Fluent identifier of the sentence.
        body: &'static str,
    },
}

/// The one action a row offers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Open the system's camera privacy settings.
    OpenCameraSettings,
    /// Explain how to switch the meeting app to the Garim Camera.
    HowToSwitch,
}

impl Action {
    /// The Fluent identifier of the action's label.
    pub const fn label_id(self) -> &'static str {
        match self {
            Action::OpenCameraSettings => "state-action-open-camera-settings",
            Action::HowToSwitch => "state-action-how-to-switch",
        }
    }
}

/// What the window shows for one row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StateView {
    /// The row shown.
    pub row: Row,
    /// The badge's text.
    pub badge: Message,
    /// The badge's colour role.
    pub tone: Tone,
    /// The preview area.
    pub picture: Picture,
    /// The action offered, if any.
    pub action: Option<Action>,
}

impl StateView {
    /// The text that says a bare face is going out: `Some` exactly for the
    /// row [`Row::FaceNotFoundShownAsIs`], and then its strip.
    /// It is also `None` for a view assembled by hand without that strip,
    /// since there is then no text to show.
    pub fn bare_output_warning(&self) -> Option<&Message> {
        match (self.row, &self.picture) {
            (Row::FaceNotFoundShownAsIs, Picture::Preview { strip }) => strip.as_ref(),
            _ => None,
        }
    }
}

/// The state-table row for `status`. Total over every input; the first
/// matching rule wins:
///
/// 1. "Show as is" while the Garim Camera may have a reader
///    ([`Readers::Reading`] or [`Readers::Unknown`]): a bare face may be
///    going out, and the privacy invariant says the window shows that while
///    it happens, so nothing outranks it. With no reader nothing goes out.
/// 2. A meeting app uses the normal camera.
/// 3. Camera permission is off. No frame is then captured, so a policy that
///    says "covered" is stale and must not win.
/// 4. No reader: resting.
/// 5. Otherwise by policy. `Holding` reads as covered (ui-spec sections 3
///    and 9); `Neutral` and `NoPerson` are [`Row::Undecided`].
///
/// Rules 2 to 4 follow ui-spec section 3's order.
pub fn state_row(status: &PipelineStatus) -> Row {
    let shown_as_is = status.policy == PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    if shown_as_is && status.readers != Readers::NoReader {
        Row::FaceNotFoundShownAsIs
    } else if status.normal_camera_in_use {
        Row::NormalCameraInUse
    } else if status.capture_error == Some(CaptureErrorKind::Permission) {
        Row::CameraPermissionOff
    } else if status.readers == Readers::NoReader {
        Row::Resting
    } else {
        row_for_policy(status.policy)
    }
}

/// The row for a policy once an app may read the Garim Camera and no other
/// rule applies.
fn row_for_policy(policy: PolicyOutput) -> Row {
    use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
    match policy {
        PolicyOutput::Covered | PolicyOutput::Holding => Row::FaceCovered,
        PolicyOutput::FaceNotFound(StrongBlur) => Row::FaceNotFoundBlurred,
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Solid)) => {
            Row::FaceNotFoundSolid
        }
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Image)) => {
            Row::FaceNotFoundImage
        }
        PolicyOutput::FaceNotFound(ShowAsIs) => Row::FaceNotFoundShownAsIs,
        PolicyOutput::NoPerson => Row::Undecided(Undecided::NoPerson),
        PolicyOutput::Neutral => Row::Undecided(Undecided::NeutralPicture),
    }
}

/// What the window shows for `status`, for the row [`state_row`] picks.
///
/// Returns `None` exactly when that row is [`Row::Undecided`], which ui-spec
/// gives no content yet. A caller given `None` must not keep showing the
/// previous view: it no longer describes what is being sent.
pub fn state_view(status: &PipelineStatus) -> Option<StateView> {
    let row = state_row(status);
    Some(StateView {
        row,
        badge: badge_for(row, status)?,
        tone: tone_for(row)?,
        picture: picture_for(row, status)?,
        action: action_for(row),
    })
}

/// `with_app` carrying the name when `app` is known, otherwise the nameless
/// `plain` (ui-spec section 3: the badge names the app "when known").
fn named(plain: &'static str, with_app: &'static str, app: Option<&AppName>) -> Message {
    match app {
        Some(app) => Message::with_app(with_app, app),
        None => Message::plain(plain),
    }
}

// The helpers below give `None` for `Undecided`, which is what makes
// `state_view` return `None` for it: an undecided row never gets content.

fn badge_for(row: Row, status: &PipelineStatus) -> Option<Message> {
    let garim_app = status.garim_camera_app.as_ref();
    let badge = match row {
        Row::FaceCovered => named(
            "state-badge-face-covered",
            "state-badge-face-covered-with-app",
            garim_app,
        ),
        Row::NormalCameraInUse => named(
            "state-badge-normal-camera",
            "state-badge-normal-camera-with-app",
            status.normal_camera_app.as_ref(),
        ),
        Row::CameraPermissionOff => Message::plain("state-badge-setup-needed"),
        Row::FaceNotFoundBlurred
        | Row::FaceNotFoundSolid
        | Row::FaceNotFoundImage
        | Row::FaceNotFoundShownAsIs => named(
            "state-badge-looking-for-face",
            "state-badge-looking-for-face-with-app",
            garim_app,
        ),
        Row::Resting => Message::plain("state-badge-resting"),
        Row::Undecided(_) => return None,
    };
    Some(badge)
}

/// Green means "face covered" and nothing else (ADR-0005). Yellow marks what
/// the user may need to act on, a bare face going out included (ui-spec 4).
fn tone_for(row: Row) -> Option<Tone> {
    match row {
        Row::FaceCovered => Some(Tone::Positive),
        Row::CameraPermissionOff | Row::NormalCameraInUse | Row::FaceNotFoundShownAsIs => {
            Some(Tone::Warning)
        }
        Row::Resting
        | Row::FaceNotFoundBlurred
        | Row::FaceNotFoundSolid
        | Row::FaceNotFoundImage => Some(Tone::Neutral),
        Row::Undecided(_) => None,
    }
}

fn picture_for(row: Row, status: &PipelineStatus) -> Option<Picture> {
    let strip = match row {
        Row::CameraPermissionOff => {
            return Some(Picture::Panel {
                title: "state-panel-permission-title",
                body: "state-panel-permission-body",
            });
        }
        // The only strip ui-spec gives this row names the app; a nameless
        // one is undecided, so without a name the row has no strip.
        Row::NormalCameraInUse => status
            .normal_camera_app
            .as_ref()
            .map(|app| Message::with_app("state-strip-normal-camera", app)),
        Row::FaceNotFoundBlurred => Some(Message::plain("state-strip-face-lost-blurred")),
        Row::FaceNotFoundSolid => Some(Message::plain("state-strip-face-lost-solid")),
        Row::FaceNotFoundImage => Some(Message::plain("state-strip-face-lost-image")),
        Row::FaceNotFoundShownAsIs => Some(Message::plain("state-strip-face-lost-as-is")),
        Row::FaceCovered | Row::Resting => None,
        Row::Undecided(_) => return None,
    };
    Some(Picture::Preview { strip })
}

fn action_for(row: Row) -> Option<Action> {
    match row {
        Row::CameraPermissionOff => Some(Action::OpenCameraSettings),
        Row::NormalCameraInUse => Some(Action::HowToSwitch),
        _ => None,
    }
}

/// How long [`Status::composed_frames`] may stand still under a picture
/// state before the window treats the loop as stopped. Unity Capture
/// considers sending stopped after the same second (`Timeout = 1000` in
/// `UnityCaptureSample/Assets/UnityCapture/UnityCapture.cs`); OBS's
/// Windows virtual camera gives up after ten frame intervals
/// (`shared-memory-queue.c`, `video_queue_read`), which would flicker on a
/// window that polls at its repaint interval rather than per frame.
pub const STALE_AFTER: Duration = Duration::from_secs(1);

/// What the window knows of the loop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Liveness {
    /// No loop exists.
    NotStarted,
    /// The loop ended, or its output thread has composed nothing for longer
    /// than [`STALE_AFTER`] under a picture state: the window shows neither
    /// the preview nor that state.
    Stopped,
    /// The loop runs; its status may be shown.
    Live,
}

/// When the window last saw [`Status::composed_frames`] change. Fed on every
/// poll; holds the time it is given and reads no clock. Meant as one clock
/// per [`crate::pipeline::Pipeline`]; a count lower than the last one seen
/// (a new loop counting from zero) restarts it as any change does.
#[derive(Clone, Copy, Debug, Default)]
pub struct StatusClock {
    last: Option<(u64, Instant)>,
}

impl StatusClock {
    /// Records `composed_frames` as seen at `now` and returns how long it
    /// has stood still: zero on the first call and whenever it changed.
    /// A `now` earlier than the last change counts as zero.
    pub fn seen(&mut self, composed_frames: u64, now: Instant) -> Duration {
        match self.last {
            Some((count, since)) if count == composed_frames => {
                now.saturating_duration_since(since)
            }
            _ => {
                self.last = Some((composed_frames, now));
                Duration::ZERO
            }
        }
    }
}

/// Whether the loop whose status is `status` is live, given that its
/// composed-frame count has stood still for `still_for` (from
/// [`StatusClock::seen`]). `None` is no loop. A loop whose last composed
/// frame was neutral, or that composed none yet, is live however long it
/// stands still: the neutral frame claims no picture, and it is what goes
/// out or what the driver's own placeholder looks like.
pub fn liveness(status: Option<&Status>, still_for: Duration) -> Liveness {
    let Some(status) = status else {
        return Liveness::NotStarted;
    };
    if !status.running {
        return Liveness::Stopped;
    }
    match status.composed {
        None | Some(PolicyOutput::Neutral) => Liveness::Live,
        Some(_) if still_for > STALE_AFTER => Liveness::Stopped,
        Some(_) => Liveness::Live,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    const SOLID: PolicyOutput =
        PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid));
    const IMAGE: PolicyOutput =
        PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image));

    fn app(name: &str) -> AppName {
        AppName(name.to_owned())
    }

    fn with_app(id: &'static str, name: &str) -> Message {
        Message::with_app(id, &app(name))
    }

    /// A status with an app reading the Garim Camera and nothing else going on.
    fn status(policy: PolicyOutput, readers: Readers) -> PipelineStatus {
        PipelineStatus {
            policy,
            capture_error: None,
            readers,
            normal_camera_in_use: false,
            garim_camera_app: Some(app("Zoom")),
            normal_camera_app: None,
        }
    }

    fn view(status: &PipelineStatus) -> StateView {
        state_view(status).expect("a decided row")
    }

    fn preview(strip: Option<Message>) -> Picture {
        Picture::Preview { strip }
    }

    #[test]
    fn face_covered_shows_green_badge_with_app_name() {
        let expected = StateView {
            row: Row::FaceCovered,
            badge: with_app("state-badge-face-covered-with-app", "Zoom"),
            tone: Tone::Positive,
            picture: preview(None),
            action: None,
        };
        assert_eq!(
            view(&status(PolicyOutput::Covered, Readers::Reading)),
            expected
        );
    }

    #[test]
    fn holding_reads_as_face_covered() {
        let held = view(&status(PolicyOutput::Holding, Readers::Reading));
        let covered = view(&status(PolicyOutput::Covered, Readers::Reading));
        assert_eq!(held, covered);
    }

    #[test]
    fn resting_shows_grey_badge_and_live_preview() {
        let expected = StateView {
            row: Row::Resting,
            badge: Message::plain("state-badge-resting"),
            tone: Tone::Neutral,
            picture: preview(None),
            action: None,
        };
        assert_eq!(
            view(&status(PolicyOutput::Covered, Readers::NoReader)),
            expected
        );
    }

    #[test]
    fn setup_needed_permission_shows_panel_and_action() {
        let mut input = status(PolicyOutput::Neutral, Readers::Reading);
        input.capture_error = Some(CaptureErrorKind::Permission);
        let expected = StateView {
            row: Row::CameraPermissionOff,
            badge: Message::plain("state-badge-setup-needed"),
            tone: Tone::Warning,
            picture: Picture::Panel {
                title: "state-panel-permission-title",
                body: "state-panel-permission-body",
            },
            action: Some(Action::OpenCameraSettings),
        };
        assert_eq!(view(&input), expected);
        assert_eq!(
            Action::OpenCameraSettings.label_id(),
            "state-action-open-camera-settings"
        );
    }

    #[test]
    fn normal_camera_in_use_shows_yellow_badge_and_strip() {
        let mut input = status(PolicyOutput::Covered, Readers::NoReader);
        input.normal_camera_in_use = true;
        input.normal_camera_app = Some(app("Teams"));
        let expected = StateView {
            row: Row::NormalCameraInUse,
            badge: with_app("state-badge-normal-camera-with-app", "Teams"),
            tone: Tone::Warning,
            picture: preview(Some(with_app("state-strip-normal-camera", "Teams"))),
            action: Some(Action::HowToSwitch),
        };
        assert_eq!(view(&input), expected);
        assert_eq!(Action::HowToSwitch.label_id(), "state-action-how-to-switch");
    }

    #[test]
    fn normal_camera_in_use_without_name_keeps_badge_and_action() {
        let mut input = status(PolicyOutput::Covered, Readers::NoReader);
        input.normal_camera_in_use = true;
        let expected = StateView {
            row: Row::NormalCameraInUse,
            badge: Message::plain("state-badge-normal-camera"),
            tone: Tone::Warning,
            picture: preview(None),
            action: Some(Action::HowToSwitch),
        };
        assert_eq!(view(&input), expected);
    }

    fn face_not_found(row: Row, tone: Tone, strip: &'static str) -> StateView {
        StateView {
            row,
            badge: with_app("state-badge-looking-for-face-with-app", "Zoom"),
            tone,
            picture: preview(Some(Message::plain(strip))),
            action: None,
        }
    }

    #[test]
    fn face_not_found_blur_strip() {
        let expected = face_not_found(
            Row::FaceNotFoundBlurred,
            Tone::Neutral,
            "state-strip-face-lost-blurred",
        );
        assert_eq!(view(&status(BLUR, Readers::Reading)), expected);
    }

    #[test]
    fn face_not_found_solid_cover_strip() {
        let expected = face_not_found(
            Row::FaceNotFoundSolid,
            Tone::Neutral,
            "state-strip-face-lost-solid",
        );
        assert_eq!(view(&status(SOLID, Readers::Reading)), expected);
    }

    #[test]
    fn face_not_found_image_cover_strip() {
        let expected = face_not_found(
            Row::FaceNotFoundImage,
            Tone::Neutral,
            "state-strip-face-lost-image",
        );
        assert_eq!(view(&status(IMAGE, Readers::Reading)), expected);
    }

    #[test]
    fn face_not_found_show_as_is_warns_uncovered_picture() {
        let expected = face_not_found(
            Row::FaceNotFoundShownAsIs,
            Tone::Warning,
            "state-strip-face-lost-as-is",
        );
        assert_eq!(view(&status(AS_IS, Readers::Reading)), expected);
    }

    #[test]
    fn face_not_found_without_app_name_uses_nameless_badge() {
        let mut input = status(BLUR, Readers::Reading);
        input.garim_camera_app = None;
        assert_eq!(
            view(&input).badge,
            Message::plain("state-badge-looking-for-face")
        );
    }

    #[test]
    fn face_covered_without_app_name_uses_nameless_badge() {
        let mut input = status(PolicyOutput::Covered, Readers::Reading);
        input.garim_camera_app = None;
        assert_eq!(
            view(&input).badge,
            Message::plain("state-badge-face-covered")
        );
    }

    #[test]
    fn normal_camera_badge_does_not_take_the_garim_camera_app() {
        let mut input = status(PolicyOutput::Covered, Readers::Reading);
        input.normal_camera_in_use = true;
        assert!(input.garim_camera_app.is_some());
        assert_eq!(
            view(&input).badge,
            Message::plain("state-badge-normal-camera")
        );
    }

    #[test]
    fn holding_without_reader_is_resting() {
        let input = status(PolicyOutput::Holding, Readers::NoReader);
        assert_eq!(state_row(&input), Row::Resting);
    }

    #[test]
    fn as_is_warning_text_is_the_strip() {
        let shown = view(&status(AS_IS, Readers::Reading));
        assert_eq!(
            shown.bare_output_warning(),
            Some(&Message::plain("state-strip-face-lost-as-is"))
        );
        let blurred = view(&status(BLUR, Readers::Reading));
        assert_eq!(blurred.bare_output_warning(), None);
    }

    #[test]
    fn show_as_is_warning_outranks_normal_camera_in_use() {
        let mut input = status(AS_IS, Readers::Reading);
        input.normal_camera_in_use = true;
        assert_eq!(state_row(&input), Row::FaceNotFoundShownAsIs);
    }

    #[test]
    fn show_as_is_warning_outranks_camera_permission_off() {
        let mut input = status(AS_IS, Readers::Reading);
        input.capture_error = Some(CaptureErrorKind::Permission);
        assert_eq!(state_row(&input), Row::FaceNotFoundShownAsIs);
    }

    #[test]
    fn show_as_is_with_unknown_readers_warns() {
        let input = status(AS_IS, Readers::Unknown);
        assert_eq!(state_row(&input), Row::FaceNotFoundShownAsIs);
    }

    #[test]
    fn show_as_is_with_no_reader_is_resting() {
        let input = status(AS_IS, Readers::NoReader);
        assert_eq!(state_row(&input), Row::Resting);
    }

    #[test]
    fn normal_camera_in_use_outranks_setup_needed() {
        let mut input = status(PolicyOutput::Neutral, Readers::Reading);
        input.capture_error = Some(CaptureErrorKind::Permission);
        input.normal_camera_in_use = true;
        assert_eq!(state_row(&input), Row::NormalCameraInUse);
    }

    #[test]
    fn normal_camera_in_use_outranks_resting() {
        let mut input = status(PolicyOutput::Covered, Readers::NoReader);
        input.normal_camera_in_use = true;
        assert_eq!(state_row(&input), Row::NormalCameraInUse);
    }

    #[test]
    fn normal_camera_in_use_outranks_face_covered() {
        let mut input = status(PolicyOutput::Covered, Readers::Reading);
        input.normal_camera_in_use = true;
        assert_eq!(state_row(&input), Row::NormalCameraInUse);
    }

    #[test]
    fn setup_needed_outranks_face_covered() {
        let mut input = status(PolicyOutput::Covered, Readers::Reading);
        input.capture_error = Some(CaptureErrorKind::Permission);
        assert_eq!(state_row(&input), Row::CameraPermissionOff);
    }

    #[test]
    fn setup_needed_outranks_resting() {
        let mut input = status(PolicyOutput::Covered, Readers::NoReader);
        input.capture_error = Some(CaptureErrorKind::Permission);
        assert_eq!(state_row(&input), Row::CameraPermissionOff);
    }

    #[test]
    fn face_not_found_without_a_reader_is_resting() {
        for policy in [BLUR, SOLID, IMAGE] {
            assert_eq!(state_row(&status(policy, Readers::NoReader)), Row::Resting);
        }
    }

    #[test]
    fn neutral_and_no_person_are_left_undecided() {
        let neutral = status(PolicyOutput::Neutral, Readers::Reading);
        let nobody = status(PolicyOutput::NoPerson, Readers::Reading);
        assert_eq!(
            state_row(&neutral),
            Row::Undecided(Undecided::NeutralPicture)
        );
        assert_eq!(state_row(&nobody), Row::Undecided(Undecided::NoPerson));
        assert_eq!(state_view(&neutral), None);
        assert_eq!(state_view(&nobody), None);
    }

    /// Every input the state table can see: 8 policies, 7 capture states,
    /// 3 reader states, 2 normal-camera states and 4 app-name combinations.
    fn every_status() -> Vec<PipelineStatus> {
        let policies = [
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            BLUR,
            SOLID,
            IMAGE,
            AS_IS,
            PolicyOutput::NoPerson,
            PolicyOutput::Neutral,
        ];
        let errors = [
            None,
            Some(CaptureErrorKind::Permission),
            Some(CaptureErrorKind::NotFound),
            Some(CaptureErrorKind::Busy),
            Some(CaptureErrorKind::FormatNotOffered),
            Some(CaptureErrorKind::Timeout),
            Some(CaptureErrorKind::Other),
        ];
        let readers = [Readers::NoReader, Readers::Reading, Readers::Unknown];
        let names = [None, Some(app("Zoom"))];
        let mut all = Vec::new();
        for policy in policies {
            for capture_error in errors {
                for readers in readers {
                    for normal_camera_in_use in [false, true] {
                        for garim_camera_app in &names {
                            for normal_camera_app in &names {
                                all.push(PipelineStatus {
                                    policy,
                                    capture_error,
                                    readers,
                                    normal_camera_in_use,
                                    garim_camera_app: garim_camera_app.clone(),
                                    normal_camera_app: normal_camera_app.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
        all
    }

    /// The design's five precedence rules, written out again as a table so
    /// a wrong order in `state_row` disagrees with it.
    fn expected_row(input: &PipelineStatus) -> Row {
        use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
        use PolicyOutput::{Covered, FaceNotFound, Holding, Neutral, NoPerson};
        let reader = matches!(input.readers, Readers::Reading | Readers::Unknown);
        let permission_off = input.capture_error == Some(CaptureErrorKind::Permission);
        match (
            input.policy,
            reader,
            input.normal_camera_in_use,
            permission_off,
        ) {
            (FaceNotFound(ShowAsIs), true, _, _) => Row::FaceNotFoundShownAsIs,
            (_, _, true, _) => Row::NormalCameraInUse,
            (_, _, _, true) => Row::CameraPermissionOff,
            (_, false, _, _) => Row::Resting,
            (Covered | Holding, ..) => Row::FaceCovered,
            (FaceNotFound(StrongBlur), ..) => Row::FaceNotFoundBlurred,
            (FaceNotFound(WholeFrameCover(WholeFrameFill::Solid)), ..) => Row::FaceNotFoundSolid,
            (FaceNotFound(WholeFrameCover(WholeFrameFill::Image)), ..) => Row::FaceNotFoundImage,
            (NoPerson, ..) => Row::Undecided(Undecided::NoPerson),
            (Neutral, ..) => Row::Undecided(Undecided::NeutralPicture),
        }
    }

    /// The badge's identifier and name a decided row must show: the
    /// `-with-app` form exactly when the relevant app's name is known.
    fn expected_badge(row: Row, input: &PipelineStatus) -> (String, Option<&AppName>) {
        let garim_app = input.garim_camera_app.as_ref();
        let (base, app) = match row {
            Row::FaceCovered => ("state-badge-face-covered", garim_app),
            Row::NormalCameraInUse => (
                "state-badge-normal-camera",
                input.normal_camera_app.as_ref(),
            ),
            Row::CameraPermissionOff => ("state-badge-setup-needed", None),
            Row::Resting => ("state-badge-resting", None),
            Row::FaceNotFoundBlurred
            | Row::FaceNotFoundSolid
            | Row::FaceNotFoundImage
            | Row::FaceNotFoundShownAsIs => ("state-badge-looking-for-face", garim_app),
            Row::Undecided(_) => unreachable!("an undecided row has no view"),
        };
        match app {
            Some(_) => (format!("{base}-with-app"), app),
            None => (base.to_owned(), None),
        }
    }

    /// Every identifier a view returns, split by whether it came with a name.
    #[derive(Default)]
    struct ReturnedIds {
        plain: HashSet<&'static str>,
        named: HashSet<&'static str>,
    }

    impl ReturnedIds {
        fn add_message(&mut self, message: &Message) {
            match message.app() {
                Some(_) => self.named.insert(message.id()),
                None => self.plain.insert(message.id()),
            };
        }

        fn add_view(&mut self, shown: &StateView) {
            self.add_message(&shown.badge);
            match &shown.picture {
                Picture::Preview { strip } => strip.iter().for_each(|m| self.add_message(m)),
                Picture::Panel { title, body } => {
                    self.plain.insert(title);
                    self.plain.insert(body);
                }
            }
            if let Some(action) = shown.action {
                self.plain.insert(action.label_id());
            }
        }
    }

    /// The checks on one decided view against the expected row.
    fn assert_view(shown: &StateView, row: Row, input: &PipelineStatus) {
        let as_is_strip = Message::plain("state-strip-face-lost-as-is");
        assert_eq!(shown.row, row, "{input:?}");
        let (badge_id, badge_app) = expected_badge(row, input);
        assert_eq!(shown.badge.id(), badge_id, "{input:?}");
        assert_eq!(shown.badge.app(), badge_app, "{input:?}");
        assert_eq!(shown.tone == Tone::Positive, row == Row::FaceCovered);
        if row == Row::FaceNotFoundShownAsIs {
            assert_eq!(shown.tone, Tone::Warning, "{input:?}");
            assert_eq!(shown.picture, preview(Some(as_is_strip.clone())));
            assert_eq!(shown.bare_output_warning(), Some(&as_is_strip));
        } else {
            assert_eq!(shown.bare_output_warning(), None, "{input:?}");
        }
    }

    /// A running loop whose last composed frame was under `composed`.
    fn running(composed: Option<PolicyOutput>) -> Status {
        Status {
            published: None,
            fallback: None,
            capture: None,
            inference: crate::pipeline::InferenceState::Running,
            output: None,
            running: true,
            sent: 0,
            neutral_sent: 0,
            not_sent: 0,
            dropped_pairs: 0,
            late: 0,
            composed,
            composed_frames: 0,
        }
    }

    const PICTURE_STATES: [PolicyOutput; 7] = [
        PolicyOutput::Covered,
        PolicyOutput::Holding,
        BLUR,
        SOLID,
        IMAGE,
        AS_IS,
        PolicyOutput::NoPerson,
    ];

    const LONG: Duration = Duration::from_secs(60);
    const OVER: Duration = Duration::from_millis(1001);

    #[test]
    fn no_loop_is_not_started() {
        assert_eq!(liveness(None, Duration::ZERO), Liveness::NotStarted);
        assert_eq!(liveness(None, LONG), Liveness::NotStarted);
    }

    #[test]
    fn a_loop_that_ended_is_stopped() {
        for composed in [
            None,
            Some(PolicyOutput::Neutral),
            Some(PolicyOutput::Covered),
        ] {
            let mut status = running(composed);
            status.running = false;
            assert_eq!(liveness(Some(&status), Duration::ZERO), Liveness::Stopped);
        }
    }

    #[test]
    fn before_the_first_frame_is_live() {
        assert_eq!(liveness(Some(&running(None)), LONG), Liveness::Live);
    }

    #[test]
    fn a_picture_state_older_than_a_second_is_stopped() {
        for policy in PICTURE_STATES {
            let status = running(Some(policy));
            assert_eq!(
                liveness(Some(&status), STALE_AFTER),
                Liveness::Live,
                "{policy:?}"
            );
            assert_eq!(
                liveness(Some(&status), OVER),
                Liveness::Stopped,
                "{policy:?}"
            );
        }
    }

    #[test]
    fn a_neutral_status_is_never_stale() {
        let status = running(Some(PolicyOutput::Neutral));
        assert_eq!(liveness(Some(&status), LONG), Liveness::Live);
    }

    #[test]
    fn the_status_clock_restarts_when_a_frame_is_composed() {
        let start = Instant::now();
        let mut clock = StatusClock::default();
        assert_eq!(clock.seen(5, start), Duration::ZERO);
        assert_eq!(clock.seen(5, start + OVER), OVER);
        assert_eq!(clock.seen(6, start + OVER), Duration::ZERO);
        assert_eq!(clock.seen(6, start + OVER + OVER), OVER);
    }

    #[test]
    fn the_status_clock_restarts_for_a_new_loop() {
        let start = Instant::now();
        let mut clock = StatusClock::default();
        clock.seen(40, start);
        assert_eq!(clock.seen(40, start + OVER), OVER);
        // A new loop counts from zero again.
        assert_eq!(clock.seen(1, start + OVER + OVER), Duration::ZERO);
        assert_eq!(clock.seen(1, start + OVER + OVER + OVER), OVER);
    }

    #[test]
    fn every_status_maps_to_one_row_and_bare_output_always_warns() {
        let all = every_status();
        assert_eq!(all.len(), 1_344);
        let mut returned = ReturnedIds::default();
        for input in &all {
            let row = state_row(input);
            assert_eq!(row, expected_row(input), "{input:?}");
            let bare_out = input.policy == AS_IS && input.readers != Readers::NoReader;
            assert_eq!(row == Row::FaceNotFoundShownAsIs, bare_out, "{input:?}");
            match state_view(input) {
                Some(shown) => {
                    assert_view(&shown, row, input);
                    returned.add_view(&shown);
                }
                None => assert!(matches!(row, Row::Undecided(_)), "{input:?}"),
            }
        }
        // No identifier comes both with and without a name, and the list
        // holds exactly the identifiers returned, each once.
        assert!(returned.plain.is_disjoint(&returned.named));
        let all_returned: HashSet<_> = returned.plain.union(&returned.named).copied().collect();
        let listed: HashSet<_> = STATE_IDS.iter().copied().collect();
        assert_eq!(listed.len(), STATE_IDS.len(), "STATE_IDS has a duplicate");
        assert_eq!(all_returned, listed);
    }
}

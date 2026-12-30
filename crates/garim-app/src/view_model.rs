// SPDX-License-Identifier: GPL-3.0-or-later
//! What the main window shows for the pipeline's state: the rows of the state
//! table in `docs/ui-spec.md` section 4, as badge, tone, picture and action.
//!
//! Invariants:
//! - Pure: no clock, no lock, no thread, no UI or Fluent call. The caller
//!   passes the facts and the time in and draws the result.
//! - Total: every [`Facts`] has one row and one view; the caller never holds
//!   a state it has nothing to show for.
//! - User-visible text is never here, only Fluent message identifiers, all
//!   listed in [`STATE_IDS`] (ui-spec section 8).
//! - While a bare face is on screen, or may be held by a reader of the Garim
//!   Camera, the window says so and no other row can hide it
//!   (`privacy-invariants.md`, ADR-0004). One exception, by the decision
//!   that only a face that counts is covered (ADR-0004's second amendment
//!   of 2026-12-20): a detected face that does not count yet, beside a
//!   covered face, is uncovered for as long as it does not count, and the
//!   row stays [`Row::FaceCovered`]; the row does not change for it.
//!
//! The window reads the policy of the picture on its screen; the tray will
//! read the policy of the last frame a reader took. For a frame they can
//! differ, because the preview also copies frames the driver did not take.

use std::time::{Duration, Instant};

use garim_capture::Access;
use garim_core::{CaptureErrorKind, FaceLostSetting, PolicyOutput};
use garim_render::BackgroundEffect;
use garim_vcam::{DriverSetup, LastRead, RefreshTicket, SessionState, SetupFailure};

use crate::keeper::{CameraChoice, CameraEnd, CameraEntry, CameraList, Phase};
use crate::own_cover::Refused;
use crate::pipeline::{BackgroundState, Status};
use crate::platform::Frontmost;
use crate::settings::MAX_CAMERA_BYTES;
use crate::updater::Extension;

pub mod tray;

/// A required step of first run, shown in place of the preview and the
/// controls (ui-spec section 4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupStep {
    /// The camera access step (step 2 where the Garim Camera step exists):
    /// camera access has not been decided, and no Garim Camera step
    /// remains.
    CameraAccess,
    /// The camera driver's state is not known yet, or is settling right
    /// after a step: a frame with one sentence, and no loop.
    Checking,
    /// Step 1: Garim Camera is not set up; what the user does next.
    Driver(DriverStep),
}

/// What the Garim Camera step shows: one per screen of ui-spec 4.1's
/// table of that step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverStep {
    /// Not installed yet: the button asks the system to install it.
    Install,
    /// Installed, switched off or awaiting approval: the button opens the
    /// switch in System Settings.
    SwitchOn,
    /// Switched on, but this process cannot see the camera: quit and open
    /// Garim again.
    RestartGarim,
    /// The install completes after a restart of the Mac; no button.
    RestartMac,
    /// Garim does not run from the Applications folder: quit and move it.
    MoveToApplications,
    /// An administrator's policy forbids it; no button.
    Blocked,
    /// Any other failure: the button asks again.
    Failed,
    /// Garim Camera came into place and Garim is finding it; no button.
    Finding,
    /// The extension's state could not be read: the button reads it again.
    Unreadable,
    /// A Garim that was started by a Garim restarting itself still cannot
    /// see the camera: quit and open Garim again.
    StillMissing,
    /// Garim could not restart itself: quit and open Garim again.
    RestartFailed,
}

/// The camera driver's facts as the window reads them on a pass: one
/// snapshot of `garim_vcam::DriverSetupHandle`, so the three agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DriverFacts {
    /// The folded state.
    pub(crate) state: DriverSetup,
    /// Whether Garim Camera's device was listed at the reader watch's last
    /// look; `None` before its first.
    pub(crate) listed: Option<bool>,
    /// Whether the driver lets the camera system be made. Before then no
    /// look for the camera is coming (the reader watch does not exist), so
    /// `listed` stays unknown and the state alone decides the screen. Once
    /// `true` it stays `true` in the system's driver.
    pub(crate) may_open: bool,
    /// An update's replacement of Garim Camera is not finished. It picks
    /// the checking frame's sentence, and [`extension`] reads it as not on.
    pub(crate) replacing: bool,
    /// The driver's `listed_stays`: Garim Camera is listed and the copy the
    /// system runs is this bundle's, with nothing of this run still able
    /// to replace it. Read only by the hold of readers after an update; a
    /// failed read leaves it as it was, so it does not say the state is
    /// readable. Always `false` where there is no camera extension.
    pub(crate) listed_stays: bool,
    /// The driver's `in_place`: a switched-on copy of the extension is
    /// known. `true` where there is no driver step, as the driver says.
    pub(crate) in_place: bool,
    /// The driver's `requests_at_rest`: "No activation request of this run
    /// is outstanding, and the driver will submit none by itself … a
    /// caller that acts on it must not call `request` in between." `true`
    /// where there is no driver step.
    pub(crate) requests_at_rest: bool,
    /// The driver's `refresh_served`: every ticket up to this one has been
    /// served by a read submitted after its call. `None` where there is no
    /// driver (no ticket is ever made up: none is handed out there either),
    /// so a ticket is served exactly when `refresh_served >= Some(ticket)`.
    pub(crate) refresh_served: Option<RefreshTicket>,
    /// How the driver's latest read of the extension's state ended.
    pub(crate) last_read: LastRead,
}

impl DriverFacts {
    /// A system without the driver step (Windows, Linux).
    pub(crate) const NOT_APPLICABLE: DriverFacts = DriverFacts {
        state: DriverSetup::NotApplicable,
        listed: None,
        may_open: true,
        replacing: false,
        listed_stays: false,
        in_place: true,
        requests_at_rest: true,
        refresh_served: None,
        last_read: LastRead::NothingRead,
    };
}

/// The camera extension for the update's install rows (the macOS lane's
/// fold): ON = `in_place && state == Approved && !replacing`; OFF =
/// `!in_place` and the state is `AwaitingApproval` or `NotRequested`;
/// everything else UNKNOWN, so that no install line stands on a fact that
/// is still being read.
pub(crate) fn extension(facts: DriverFacts) -> Extension {
    use DriverSetup as D;
    if facts.in_place && facts.state == D::Approved && !facts.replacing {
        Extension::On
    } else if !facts.in_place && matches!(facts.state, D::AwaitingApproval | D::NotRequested) {
        Extension::Off
    } else {
        Extension::Unknown
    }
}

/// The setup step for `access`, the system's answer now, and `driver`, the
/// camera driver's facts. Pure; the first rule that matches wins:
///
/// 1. The camera driver's step, if it has one (rules 2 to 6), whatever the
///    access: Garim Camera is set up first (it needs no camera access).
///    Checking and the finding frame give way when `unsettled_long` (the
///    facts have been unsettled for longer than the window waits,
///    [`driver_unsettled`]) and the camera system may open; under a held
///    gate nothing may start, so nothing gives way.
/// 2. No driver step on this system, or the camera listed: none, whatever
///    the state.
/// 3. `Finding` (the extension came into place and the camera is being
///    found): its frame, whatever `listed` and `may_open`.
/// 4. Not listed yet with a look on its way (`listed == None`, `may_open`):
///    checking.
/// 5. Otherwise (not listed, or no look is coming): the state's screen of
///    the Garim Camera step. `Unknown` is checking while the camera system
///    may not open (there is no main view to keep), when `after_step` (the
///    previous pass showed any setup kind: the driver settles after a step
///    the user just took, and no loop may start meanwhile) or access is
///    pending; none otherwise (a working preview keeps its picture through
///    a moment's unlisting). `Approved` is checking while the camera system
///    may not open, none otherwise.
/// 6. No driver step and access pending: the camera access step.
/// 7. Otherwise none (a refused access: the main view and its permission
///    panel).
///
/// Before all of these, in the restart state ([`restart_state`]),
/// `restart` (the pass's [`restart`] decision) picks the screen: the
/// waiting frame while the restart fires or holds (decided before the
/// give-way of rule 1, which does not apply to it: its own bounds are the
/// app's), screen 3 when it asks, and the two failure screens; `No` is
/// today's screen. Outside the restart state `restart` is ignored.
pub(crate) fn setup_step(
    access: Access,
    driver: DriverFacts,
    after_step: bool,
    unsettled_long: bool,
    restart: Restart,
) -> Option<SetupStep> {
    if let Some(step) = restart_step(driver, restart) {
        return Some(step);
    }
    let pending = access == Access::Pending;
    match driver_step(driver, after_step || pending) {
        Some(SetupStep::Checking | SetupStep::Driver(DriverStep::Finding))
            if unsettled_long && driver.may_open => {}
        Some(step) => return Some(step),
        None => {}
    }
    pending.then_some(SetupStep::CameraAccess)
}

/// Rules 2 to 5 of [`setup_step`].
fn driver_step(driver: DriverFacts, after_step: bool) -> Option<SetupStep> {
    use DriverSetup as D;
    use DriverStep as S;
    if driver.state == D::NotApplicable || driver.listed == Some(true) {
        return None;
    }
    let held = !driver.may_open;
    if driver.listed.is_none() && !held && driver.state != D::Finding {
        return Some(SetupStep::Checking);
    }
    let screen = match driver.state {
        D::Finding => S::Finding,
        D::NotRequested => S::Install,
        D::AwaitingApproval => S::SwitchOn,
        D::ApprovedNotVisible => S::RestartGarim,
        D::AfterRestart => S::RestartMac,
        D::Failed(SetupFailure::NotInstalledBundle) => S::MoveToApplications,
        D::Failed(SetupFailure::BlockedByPolicy) => S::Blocked,
        D::Failed(SetupFailure::InvalidBundle | SetupFailure::Other) => S::Failed,
        D::Failed(SetupFailure::StateUnreadable) => S::Unreadable,
        D::Unknown => return (held || after_step).then_some(SetupStep::Checking),
        D::Approved => return held.then_some(SetupStep::Checking),
        D::NotApplicable => return None,
    };
    Some(SetupStep::Driver(screen))
}

/// How far this process's restart of itself has come. Never goes back to
/// `None`: one attempt per process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Attempt {
    /// Nothing was launched.
    None,
    /// The lock was released and a new instance asked for; its answer, or
    /// the deadline, is awaited.
    Launching,
    /// The restart did not happen and this process holds the lock.
    Failed,
}

/// What a pass knows for [`restart`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RestartFacts {
    /// This process was started by a Garim that restarted itself.
    pub(crate) successor: bool,
    pub(crate) attempt: Attempt,
    /// The window shows its main screen to the user: not hidden to the
    /// tray, not reported invisible, not minimised, on the main screen.
    pub(crate) shown: bool,
    /// What is in front, read once per pass.
    pub(crate) frontmost: Frontmost,
    /// A quit would cut an app's video (`tray::quit_cuts_a_reader`).
    pub(crate) quit_cuts_a_reader: bool,
    /// The keeper's phase is anything but idle ([`loop_alive`]).
    pub(crate) loop_alive: bool,
    /// In the restart state with no attempt made, the keeper has not been
    /// idle for longer than the app's hold limit.
    pub(crate) held_long: bool,
    /// Nothing is unsaved in the settings and nothing owed by the guide.
    pub(crate) saved: bool,
    /// An unattended update start whose window has never been shown: the
    /// rule does not ask that the window be shown; every other guard
    /// stands (ADR-0029).
    pub(crate) unseen_update: bool,
    /// The update's install is in the machine's hands (sealed, past its
    /// hand-over, a job out or its answer waiting, or the last window): a
    /// restart then would release the lock over a worker still writing in
    /// the update directory, or cut the swap short.
    pub(crate) install_running: bool,
}

/// What the restart rule decides on a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restart {
    /// Not the restart state.
    No,
    /// Restart now.
    Fire,
    /// Wait on the waiting frame: a loop is stopping, or a launch is
    /// awaited.
    Hold,
    /// Screen 3: the automatic restart may not fire on this pass.
    Ask,
    /// Screen 4: a restarted Garim still cannot see the camera.
    StillMissing,
    /// Screen 5: the attempt failed.
    Failed,
    /// Screen 5: the loop did not stop in time; nothing is launched.
    GiveUp,
}

/// Whether `driver` is the restart state: the screen today's
/// [`setup_step`] gives is "restart Garim" (switched on, the camera not
/// listed to this process).
pub(crate) fn restart_state(driver: DriverFacts) -> bool {
    driver_step(driver, false) == Some(SetupStep::Driver(DriverStep::RestartGarim))
}

/// Whether a loop holds or may hold the camera: the keeper is starting,
/// running or still stopping one.
pub(crate) fn loop_alive(phase: Phase) -> bool {
    phase != Phase::Idle
}

/// Whether the facts say a loop exists in any phase: equal to
/// [`loop_alive`] of the phase the facts were made from. Starting and
/// Running set [`Facts::loop_exists_or_starting`]; Stopping, and a running
/// loop whose last frame has stood too long, are shown as
/// [`Liveness::Stopped`]; Idle gives neither. Any liveness but
/// `NotStarted` is read, not only `Stopped`: `Live` comes only from a
/// running loop, so it changes nothing on facts the window builds, and it
/// keeps every row that needs a live loop at the camera's pace whatever
/// the flag says.
fn loop_in_facts(facts: &Facts) -> bool {
    facts.loop_exists_or_starting || facts.liveness != Liveness::NotStarted
}

/// Whether a drawn screen asks for the camera's pace (`REPAINT`) or leaves
/// the next pass to the poll every pass asks for (`TRAY_POLL`). True while
/// a loop exists in any phase, an app reads the Garim Camera, a bare face
/// may be sent under the stored settings (`bare_may_be_sent`), the last
/// frame a reader took went out bare, or the update notice is drawn on
/// this pass (`notice_drawn`): every fact a row that says a bare frame is
/// or was sent can be chosen from keeps the camera's pace, so no such row
/// is shown later than the next camera-paced pass.
pub(crate) fn camera_pace(facts: &Facts, bare_may_be_sent: bool, notice_drawn: bool) -> bool {
    // The published patterns are those of `window_row`'s first two rules.
    let sent_bare =
        facts.published == Some(SHOW_AS_IS) || facts.published == Some(PolicyOutput::NotCovering);
    loop_in_facts(facts)
        || facts.readers == Readers::Reading
        || bare_may_be_sent
        || sent_bare
        || notice_drawn
}

/// The restart rule for one pass; `pressed`: screen 3's button was pressed
/// in this pass. `No` outside the restart state; else the first match:
/// a successor never restarts (`StillMissing`); a failed attempt stays
/// failed; a launch under way holds. With no attempt: unless pressed, a
/// window not shown (but for an unseen update start) or anything but a
/// clear front asks; a quit that would cut a reader
/// asks; a living loop holds, or gives up once held long; something
/// unsaved asks unless pressed; else fire. Pure; every pass applies the
/// guards again.
pub(crate) fn restart(driver: DriverFacts, facts: RestartFacts, pressed: bool) -> Restart {
    if !restart_state(driver) {
        return Restart::No;
    }
    if facts.successor {
        return Restart::StillMissing;
    }
    match facts.attempt {
        Attempt::Failed => return Restart::Failed,
        Attempt::Launching => return Restart::Hold,
        Attempt::None => {}
    }
    let hidden_matters = !facts.unseen_update;
    let guarded = (hidden_matters && !facts.shown) || facts.frontmost != Frontmost::Clear;
    if guarded && !pressed || facts.quit_cuts_a_reader {
        return Restart::Ask;
    }
    if facts.loop_alive {
        return if facts.held_long {
            Restart::GiveUp
        } else {
            Restart::Hold
        };
    }
    if !facts.saved && !pressed {
        return Restart::Ask;
    }
    // Last, so only a `Fire` becomes a wait: the install's own end (a
    // drain's answer, the swap's exit, the last window's close) lets it go.
    if facts.install_running {
        return Restart::Hold;
    }
    Restart::Fire
}

/// Whether the camera's set-up shows a screen that needs the user, for
/// which an unseen update start shows its window (ADR-0029): approval, a
/// restart of the Mac, or a failure (including "Garim is not in
/// Applications", a policy's refusal and an unreadable state). Not the
/// install screen (not expected after an unattended install), not
/// "restart Garim" (the restart rule's own) and not the checking or
/// finding frames.
pub(crate) fn driver_step_needs_the_user(driver: DriverFacts) -> bool {
    matches!(
        driver_step(driver, false),
        Some(SetupStep::Driver(
            DriverStep::SwitchOn
                | DriverStep::RestartMac
                | DriverStep::MoveToApplications
                | DriverStep::Blocked
                | DriverStep::Failed
                | DriverStep::Unreadable
        ))
    )
}

/// The setup step `restart` gives in the restart state; `None` outside it
/// and for `No`.
fn restart_step(driver: DriverFacts, restart: Restart) -> Option<SetupStep> {
    if !restart_state(driver) {
        return None;
    }
    let screen = match restart {
        Restart::No => return None,
        Restart::Fire | Restart::Hold => return Some(SetupStep::Checking),
        Restart::Ask => DriverStep::RestartGarim,
        Restart::StillMissing => DriverStep::StillMissing,
        Restart::Failed | Restart::GiveUp => DriverStep::RestartFailed,
    };
    Some(SetupStep::Driver(screen))
}

/// Whether `driver`'s facts are unsettled where the driver step exists:
/// the state is `Unknown` or `Finding`, or the camera has not been looked
/// for yet.
pub(crate) fn driver_unsettled(driver: DriverFacts) -> bool {
    driver.state != DriverSetup::NotApplicable
        && (matches!(driver.state, DriverSetup::Unknown | DriverSetup::Finding)
            || driver.listed.is_none())
}

/// Whether the main view holds the "Garim Camera missing" row back
/// ([`held`]): access is granted, the driver's state is `Unknown` or
/// `Finding`, and it has not been unsettled for too long
/// (`unsettled_long`).
pub(crate) fn driver_hold(
    access: Option<Access>,
    driver: DriverFacts,
    unsettled_long: bool,
) -> bool {
    access == Some(Access::Granted)
        && matches!(driver.state, DriverSetup::Unknown | DriverSetup::Finding)
        && !unsettled_long
}

/// `facts` as the window reads them while `hold` applies: a driver
/// reported absent reads as "feeding, not judged yet", so the row is the
/// picture's own with its live preview, and with that rewrite neither the
/// guide's sentence nor the one that this copy cannot update itself is
/// shown (neither is ever shown on "Garim Camera missing", and the hold is
/// a missing camera not yet called missing). Any other session
/// keeps its facts, its first-run sentence included; so does every
/// session without `hold`. Nor are refusals shown under the hold
/// ([`Facts::refused_long`]): the hold reads as not judged yet. The one
/// place both the drawn and the unseen facts pass.
pub(crate) fn held(facts: Facts, hold: bool) -> Facts {
    if !hold || facts.session != SessionState::DriverAbsent {
        return facts;
    }
    Facts {
        session: SessionState::Unknown,
        guide: false,
        cannot_update: false,
        update_not_installed: false,
        refused_long: false,
        ..facts
    }
}

/// The progress bar of `step`: (reached, total), never one segment, and
/// none where the driver step does not exist on this system. Step 1 (a
/// Garim Camera screen) shows (1, 2) while the camera is not listed; step 2
/// (camera access) shows (2, 2) only once the camera is listed, so a step
/// reached because the wait for Garim Camera ran out shows none; checking
/// shows none.
pub(crate) fn setup_progress(step: SetupStep, driver: DriverFacts) -> Option<(u8, u8)> {
    if driver.state == DriverSetup::NotApplicable {
        return None;
    }
    let listed = driver.listed == Some(true);
    match step {
        SetupStep::Driver(_) => (!listed).then_some((1, 2)),
        SetupStep::CameraAccess => listed.then_some((2, 2)),
        SetupStep::Checking => None,
    }
}

/// Every Fluent identifier this module returns, and only those, so the files
/// that hold the strings can be checked against it. The identifiers ending in
/// `-with-app`, and `state-strip-normal-camera`, take the argument `$app`;
/// a [`Message`] carrying one of them always has [`Message::app`] set.
pub const STATE_IDS: &[&str] = &[
    "state-badge-face-covered",
    "state-badge-face-covered-with-app",
    "state-badge-resting",
    "state-badge-previewing",
    "state-badge-closing-camera",
    "state-badge-camera-not-released",
    "state-badge-setup-needed",
    "state-badge-normal-camera",
    "state-badge-normal-camera-with-app",
    "state-badge-looking-for-face",
    "state-badge-looking-for-face-with-app",
    "state-badge-stopped",
    "state-badge-preparing",
    "state-badge-preparing-with-app",
    "state-badge-no-person",
    "state-badge-no-person-with-app",
    "state-badge-cannot-cover",
    "state-badge-other-feeder",
    "state-badge-not-connected",
    "state-badge-check-camera",
    "state-badge-no-camera",
    "state-badge-chosen-camera-absent",
    "state-badge-not-covering",
    "state-badge-not-covering-with-app",
    "state-strip-normal-camera",
    "state-strip-face-lost-blurred",
    BLURRED_KEPT_STRIP_ID,
    "state-strip-face-lost-solid",
    "state-strip-face-lost-frozen",
    "state-strip-face-lost-as-is",
    "state-strip-mask-standing",
    "state-strip-mask-blurred",
    "state-strip-mask-unavailable",
    "state-strip-mask-unmasked",
    OFF_NOT_IN_EFFECT_STRIP_ID,
    "state-strip-background-waiting-blur",
    "state-strip-background-waiting-image",
    "state-strip-background-waiting-solid",
    "state-strip-background-unavailable-blur",
    "state-strip-background-unavailable-image",
    "state-strip-background-unavailable-solid",
    "state-strip-own-too-large",
    "state-strip-own-too-wide",
    "state-strip-own-unreadable",
    "state-strip-own-empty",
    "state-strip-own-not-kept",
    "state-strip-own-not-removed",
    "state-strip-own-missing",
    "state-strip-own-covers-little",
    "state-strip-as-is-not-sent",
    "state-strip-as-is-last-sent",
    "state-strip-not-covering-sent",
    "state-strip-not-covering-not-sent",
    "state-strip-stopped",
    "state-strip-stopped-cannot-cover",
    "state-strip-stopped-not-started",
    "state-strip-cannot-cover",
    "state-strip-other-feeder",
    "state-strip-not-feeding",
    "state-strip-cannot-open-camera",
    "state-strip-camera-silent",
    "state-strip-no-camera",
    "state-strip-camera-format",
    "state-strip-cover-not-started",
    "state-strip-camera-access-asking",
    "state-strip-chosen-camera-absent",
    "state-strip-camera-not-released",
    GUIDE_STRIP_ID,
    CANNOT_UPDATE_STRIP_ID,
    UPDATE_NOT_INSTALLED_STRIP_ID,
    STRIP_CLOSE_ID,
    "state-panel-permission-title",
    "state-panel-permission-body",
    "state-action-open-camera-settings",
    "state-action-how-to-switch",
    "state-action-try-again",
    "state-action-choose-camera",
];

/// The Fluent identifier of the strip's close button's label, for a strip
/// [`strip_can_close`] allows to close. Takes no argument.
pub const STRIP_CLOSE_ID: &str = "state-strip-close";

/// The Fluent identifier of the guide's sentence, which says where Garim
/// Camera is chosen (ui-spec section 4.1). Takes no argument.
pub const GUIDE_STRIP_ID: &str = "state-strip-guide";

/// The Fluent identifier of the sentence that this copy of Garim cannot
/// update itself, which names the screen that says what to do. Takes no
/// argument.
pub const CANNOT_UPDATE_STRIP_ID: &str = "state-strip-cannot-update";

/// The Fluent identifier of the sentence that an update Garim announced
/// was not installed, which names the screen that says what to do. Takes
/// no argument.
pub(crate) const UPDATE_NOT_INSTALLED_STRIP_ID: &str = "state-strip-update-not-installed";

/// The Fluent identifier of the sentence that the cover style Off is not
/// in effect while Garim cannot confirm its tray icon, on the face-covered
/// row. Takes no argument.
pub(crate) const OFF_NOT_IN_EFFECT_STRIP_ID: &str = "state-strip-off-not-in-effect-no-tray";

/// The Fluent identifier of the sentence that the picture stays blurred
/// while Garim cannot confirm its tray icon, on the blurred face-lost row.
/// Takes no argument.
pub(crate) const BLURRED_KEPT_STRIP_ID: &str = "state-strip-face-lost-blurred-no-tray";

const SHOW_AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);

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

/// What the window knows on one pass; the state table is chosen from it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Facts {
    /// Whether a loop runs and sends (from [`liveness`]).
    pub liveness: Liveness,
    /// The policy of the picture on screen now, if one is: each preview
    /// picture carries its own frame's policy. The window passes the policy
    /// of the very texture it draws on that pass, and draws no other. It
    /// passes `None` when the loop is not live, because it then draws no
    /// picture.
    pub picture: Option<PolicyOutput>,
    /// The policy of the last composed frame, used when no picture is on
    /// screen.
    pub composed: Option<PolicyOutput>,
    /// The policy of the last frame a reader took, of this loop or an
    /// earlier one (`Published::policy()`, so a frame that fell back reads
    /// as `Neutral`).
    pub published: Option<PolicyOutput>,
    /// Who reads the Garim Camera.
    pub readers: Readers,
    /// The loop runs for a reader that read the Garim Camera until a moment
    /// ago, with the window not shown (`LoopView::reader_lately`):
    /// the keeper waits for it to return, and the loop goes on sending. The
    /// rows treat it as a reader that may hold what is sent.
    pub reader_lately: bool,
    /// Whether the driver takes this host's frames.
    pub session: SessionState,
    /// Why capture fails now, from the running loop or from a start that
    /// failed.
    pub capture_error: Option<CaptureErrorKind>,
    /// Face covering could not start (ONNX Runtime unavailable, ADR-0007).
    pub inference_failed: bool,
    /// The last start of a loop failed and none has succeeded since. It is
    /// cleared when a start succeeds, so it is never true together with a
    /// live loop of that start; the rules still let it override a live
    /// loop, on the safe side.
    pub start_failed: bool,
    /// The transport's last start failed and none has succeeded since
    /// (`Status::transport_start.is_some()`); `false` with no status. It
    /// tells a start in flight (session `NotFeeding`, `false` here) from a
    /// Garim Camera that cannot be fed (`NotFeeding`, `true`; ADR-0023).
    pub transport_start_failed: bool,
    /// The driver has refused the running loop's sends for want of room in
    /// one unbroken run for longer than [`REFUSED_AFTER`] by the window's
    /// clock, and was still refusing them within [`STALE_AFTER`]
    /// ([`RefusedClock`]): Garim's frames are not reaching the Garim Camera.
    /// `false` with no status.
    pub refused_long: bool,
    /// A meeting app reads a camera other than the Garim Camera.
    pub normal_camera_in_use: bool,
    /// The app reading the Garim Camera, when known.
    pub garim_camera_app: Option<AppName>,
    /// The app using the normal camera, when known; may differ from
    /// `garim_camera_app`.
    pub normal_camera_app: Option<AppName>,
    /// What the last failed start says about itself, when it is one of the
    /// cases the window has words for; `None` for every other failed start
    /// and for a loop that ended by itself.
    pub start_failure: Option<StartFailure>,
    /// The last loop ended by itself with an error of the detector's stage:
    /// the keeper stopped it because its detector was given up (or its
    /// output ended while the detector was failing), so faces could not be
    /// covered and the camera is off.
    pub stopped_on_detector: bool,
    /// The running loop's standing capture error is one the camera row
    /// names: busy, not found, or no usable picture
    /// ([`Facts::camera_silent`]); or no error stands and its camera has
    /// answered only timeouts for [`crate::pipeline::SILENT_RUN`] waits.
    pub camera_unavailable: bool,
    /// The running loop's standing capture error is of kind `Other` or
    /// `FormatNotOffered`: the camera gives no picture Garim can use (it
    /// reported a fault, its stream stopped, its buffers cannot be read, or
    /// its pictures are of a size with no centred crop to the output); or
    /// no error stands and its camera has answered only timeouts for
    /// [`crate::pipeline::SILENT_RUN`] waits. A standing kind decides
    /// whatever that run; the strip of [`Row::CameraCannotOpen`]
    /// reads it on a live loop with no failed start, and picks its own
    /// sentence then. True only where `camera_unavailable` is.
    pub camera_silent: bool,
    /// The running loop can be asked to reopen its camera
    /// (`LoopView::can_reopen`); false with no loop and while one stops.
    pub can_reopen: bool,
    /// A reopen asked of the running loop's camera is still unanswered
    /// (`LoopView::reopening`, read live from the capture side); false with
    /// no loop and while one stops. It may stay true without a bound while
    /// the system is still starting the device.
    pub reopening: bool,
    /// What the source said about camera access when its last start
    /// returned (`LoopView::access`); `None` before any start and from a
    /// source that cannot tell. Read only together with a permission
    /// error: `Pending` then means the system's prompt is still up.
    pub access: Option<Access>,
    /// A loop exists or is starting: the keeper's phase is `Starting` or
    /// `Running`; `Stopping` and `Idle` give false. Read from the same
    /// keeper view as `readers`, so the tray's Quit never pairs a count of
    /// one turn with a phase of another. No row reads it; the tray's Quit
    /// does (`tray::quit_cuts_a_reader`), and so does the window's pace
    /// ([`camera_pace`]).
    pub loop_exists_or_starting: bool,
    /// How many lists of cameras the keeper has made
    /// (`LoopView::cameras_listed`), whatever they held; 0 before the first.
    pub cameras_listed: u64,
    /// The camera was not found, and it is a chosen camera that is still
    /// the stored choice (`LoopView::camera_chosen`): a failed start that
    /// did not end by itself, at the capture stage, with "not found", or a
    /// running loop whose standing capture error is "not found". Read by
    /// rules 5 and 14 of [`window_row`] only where the row would otherwise
    /// be [`Row::CameraCannotOpen`].
    pub chosen_camera_not_found: bool,
    /// The loop that runs, or the failed start that stands, was started on
    /// a choice that is no longer the stored one (`LoopView::camera_outdated`).
    /// No row reads it; Settings' note under the camera group does.
    pub camera_outdated: bool,
    /// What the strip of [`Row::FaceCovered`] says about the picture on
    /// screen. Set by the window's pass from that picture's own facts once
    /// its [`MaskNoteClock`] lets the strip show; `None` with no picture,
    /// while the clock holds the strip back, and on every row but
    /// [`Row::FaceCovered`], which is the only row that reads it.
    pub mask_note: Option<MaskNote>,
    /// What the strip says while the background effect is on and no
    /// person-matte applies. Set by the window's passes from the loop's
    /// status and from what the stored settings send without a matte
    /// ([`background_condition`], through a [`BackgroundNoteClock`]); read
    /// only on [`Row::FaceCovered`], [`Row::NoPerson`] and
    /// [`Row::FaceNotFoundBlurred`].
    pub background_note: Option<BackgroundNote>,
    /// The background note has the strip over the note for a face shown
    /// without its mask: its reason held, for the last frame SENT, after
    /// the picture last showed such a face. As old as that last sent frame
    /// while frames are dropped or not fed. Set by the window's drawn pass;
    /// false on every other facts. Read only by the strip of
    /// [`Row::FaceCovered`].
    pub background_note_leads: bool,
    /// The guide's sentence may be shown: no application has been seen
    /// reading Garim Camera yet, and the user did not close the sentence in
    /// this run. Set by the window's pass, as `mask_note` is; no row reads
    /// it, only the strip of the two rows that have no sentence of their
    /// own, face covered and nobody ([`GUIDE_STRIP_ID`]).
    pub guide: bool,
    /// This copy of Garim cannot update itself because of where it runs,
    /// and the user did not close the sentence that says so in this run.
    /// Set by the window's drawn pass, as `guide` is; read only by the strip
    /// of the face-covered and nobody rows, after the picture's notes and
    /// before the guide ([`CANNOT_UPDATE_STRIP_ID`]).
    pub cannot_update: bool,
    /// An update Garim announced by its notice and started by itself was not
    /// installed, and the user has not been told yet (the window's
    /// [`crate::updater::setup::Setup::untold`]). Set by the window's drawn
    /// pass, as `cannot_update` is; read only by the same strip, in the same
    /// place, just before `cannot_update` ([`UPDATE_NOT_INSTALLED_STRIP_ID`]).
    pub update_not_installed: bool,
    /// What the strip says about the user's own picture as the face cover
    /// (ADR-0030). Set by the window's pass from the stored settings, the
    /// slot and the last act's answer ([`own_note`]), so `None` under every
    /// style but 이모지. Read on [`Row::FaceCovered`] (every note) and
    /// [`Row::NoPerson`] (all but [`OwnNote::CoversLittle`]), after the
    /// background note and before the guide.
    pub own_note: Option<OwnNote>,
    /// The version Garim is about to install by itself on Windows, while
    /// the Setup machine's notice is up (`updater::setup::Phase::Notice`):
    /// the main screen's row over the preview says so. Set by the window's
    /// drawn pass of the main screen; `None` everywhere else. No row reads
    /// it.
    pub update_notice: Option<crate::updater::Version>,
    /// Which of the user's settings the loop holds in replaced form
    /// (`LoopView::replaced`), from the same keeper view as the rest. Read
    /// by the strip of [`Row::FaceCovered`] and [`Row::FaceNotFoundBlurred`]
    /// together with `tray_unconfirmed`, and by the slot under 가리는 방식.
    pub replaced: crate::keeper::Replaced,
    /// Garim has had no confirmation that its tray icon is there for at
    /// least [`MASK_NOTE_SHOW_DELAY`] ([`HeldClock`]): the reason the
    /// settings are replaced while the window is shown. Set by the window's
    /// drawn pass; false on facts of a pass that is not drawn.
    pub tray_unconfirmed: bool,
    /// Whether a stop still waits for its camera to be ended, or a start
    /// that gave no loop for a capture process it left behind
    /// (`LoopView::camera_end`), from the same keeper view as the rest. Read
    /// by rule 3a of [`window_row`] and rule 4 of [`tray::tray_view`].
    pub camera_end: CameraEnd,
}

/// Why a pick of the user's own picture was not taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OwnFailure {
    /// The reader refused the file, or it is not a regular file, or it
    /// could not be opened or read.
    Refused(Refused),
    /// The picture was read but its copy could not be kept (a failed save,
    /// or no settings directory): nothing was installed.
    NotKept,
}

/// The strip's sentence about the user's own picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OwnNote {
    /// The last pick was not taken; until the next act on the row.
    Refused(OwnFailure),
    /// The last remove could not delete the picture's copy, so it would
    /// load again at the next start.
    NotRemoved,
    /// The own picture is chosen and none is held: its face is blurred.
    Missing,
    /// The held own picture is chosen and covers less than the face.
    CoversLittle,
}

impl OwnNote {
    /// The Fluent identifier of the strip that says this note; takes no
    /// argument. Unreadable and not-a-picture share one sentence.
    pub const fn strip_id(self) -> &'static str {
        match self {
            OwnNote::Refused(OwnFailure::Refused(Refused::TooLarge)) => "state-strip-own-too-large",
            OwnNote::Refused(OwnFailure::Refused(Refused::TooWide)) => "state-strip-own-too-wide",
            OwnNote::Refused(OwnFailure::Refused(Refused::Unreadable | Refused::NotAPicture)) => {
                "state-strip-own-unreadable"
            }
            OwnNote::Refused(OwnFailure::Refused(Refused::Empty)) => "state-strip-own-empty",
            OwnNote::Refused(OwnFailure::NotKept) => "state-strip-own-not-kept",
            OwnNote::NotRemoved => "state-strip-own-not-removed",
            OwnNote::Missing => "state-strip-own-missing",
            OwnNote::CoversLittle => "state-strip-own-covers-little",
        }
    }
}

/// The own picture's note for one pass: `None` unless the style is 이모지
/// (`emoji`). Then, in this order: `answer`, the note of the user's last
/// act on the row ([`OwnNote::Refused`] or [`OwnNote::NotRemoved`]), which
/// the window clears at the next pick, remove, tile or style; `Missing`
/// when the own picture is chosen (`own_chosen`) and none is `held`;
/// `CoversLittle` when it is chosen and the held picture `covers_little`.
/// The answer to an act comes first, then a state that blurs the face,
/// then one that covers less.
pub const fn own_note(
    emoji: bool,
    answer: Option<OwnNote>,
    own_chosen: bool,
    held: bool,
    covers_little: bool,
) -> Option<OwnNote> {
    if !emoji {
        None
    } else if answer.is_some() {
        answer
    } else if own_chosen && !held {
        Some(OwnNote::Missing)
    } else if own_chosen && covers_little {
        Some(OwnNote::CoversLittle)
    } else {
        None
    }
}

/// Why the picture on screen, under the face-covered row, is not the live
/// masked picture. None changes the row, its badge or the tray: in such a
/// picture every face that counted in that frame was masked or blurred, or,
/// under [`MaskNote::Unmasked`], is shown without its mask (ADR-0004's
/// amendment of 2026-12-21); a face that did not count was not (ADR-0004's
/// second amendment of 2026-12-20).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MaskNote {
    /// The picture is a kept frame the cover sends again while the mask
    /// cannot be placed.
    Standing,
    /// A face region of the picture is drawn as a blur under the mask
    /// style while the landmark stage works: not masked yet.
    Blurred,
    /// A face region of the picture is drawn as a blur under the mask
    /// style and the landmark stage is closed: the mask style cannot be
    /// used until it is switched off and on or the camera starts again.
    Unavailable,
    /// A face of the picture is shown as it is under the mask style while
    /// the landmark stage works: its mask cannot be placed (yet), live or
    /// in a kept frame the cover sends again.
    Unmasked,
}

impl MaskNote {
    /// The Fluent identifier of the strip that says this note; takes no
    /// argument.
    pub const fn strip_id(self) -> &'static str {
        match self {
            MaskNote::Standing => "state-strip-mask-standing",
            MaskNote::Blurred => "state-strip-mask-blurred",
            MaskNote::Unavailable => "state-strip-mask-unavailable",
            MaskNote::Unmasked => "state-strip-mask-unmasked",
        }
    }
}

/// What is sent while the background effect is on and no person-matte
/// applies to the frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoMatteOutput {
    /// 흐림: the whole frame blurred, with the covers over it.
    Blurred,
    /// 이미지 with a whole-frame picture installed: that picture alone.
    Picture,
    /// 이미지 without one: the mask colour alone.
    Solid,
}

/// Why no person-matte applies while the background effect is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackgroundFault {
    /// The effect is starting, running or waiting to retry, and no frame
    /// with a matte has been sent for longer than the status's bound.
    Waiting,
    /// The effect is closed by its rule, or does not answer.
    CannotRun,
}

/// The strip's sentence about the background effect: why no matte applies,
/// and what is sent instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BackgroundNote {
    /// Why no matte applies.
    pub fault: BackgroundFault,
    /// What is sent instead.
    pub sent: NoMatteOutput,
}

impl BackgroundNote {
    /// The Fluent identifier of the strip that says this note; takes no
    /// argument.
    pub const fn strip_id(self) -> &'static str {
        use BackgroundFault::{CannotRun, Waiting};
        use NoMatteOutput::{Blurred, Picture, Solid};
        match (self.fault, self.sent) {
            (Waiting, Blurred) => "state-strip-background-waiting-blur",
            (Waiting, Picture) => "state-strip-background-waiting-image",
            (Waiting, Solid) => "state-strip-background-waiting-solid",
            (CannotRun, Blurred) => "state-strip-background-unavailable-blur",
            (CannotRun, Picture) => "state-strip-background-unavailable-image",
            (CannotRun, Solid) => "state-strip-background-unavailable-solid",
        }
    }
}

/// What the stored `background` sends with no matte; `None` while the
/// effect is off. `whole_frame_picture`: whether the installation has a
/// whole-frame picture for 이미지.
pub(crate) const fn no_matte_output(
    background: BackgroundEffect,
    whole_frame_picture: bool,
) -> Option<NoMatteOutput> {
    match background {
        BackgroundEffect::None => None,
        BackgroundEffect::Blur => Some(NoMatteOutput::Blurred),
        BackgroundEffect::Picture if whole_frame_picture => Some(NoMatteOutput::Picture),
        BackgroundEffect::Picture => Some(NoMatteOutput::Solid),
    }
}

/// The background note the loop's `status` calls for (pure), for an effect
/// that sends `sent` with no matte (`None`: the effect is off). `matte`:
/// whether a matte was usable for the frame the note stands under (the
/// picture held, else the last frame the driver took); the status's own
/// matte flag is not read. A closed effect says so when that frame had no
/// matte or the wait is past its bound; an open one only once the wait is
/// past its bound ([`Status::background_waiting`]). A stand is the caller's
/// to handle (`Preview::background_note`): while a kept frame is sent, this
/// note does not describe what goes out.
pub(crate) fn background_condition(
    status: &Status,
    matte: bool,
    sent: Option<NoMatteOutput>,
) -> Option<BackgroundNote> {
    let sent = sent?;
    let fault = match status.background {
        BackgroundState::Off => None,
        BackgroundState::CannotRun | BackgroundState::NotAnswering => {
            (!matte || status.background_waiting).then_some(BackgroundFault::CannotRun)
        }
        BackgroundState::Starting | BackgroundState::Running | BackgroundState::WaitingToRetry => {
            status
                .background_waiting
                .then_some(BackgroundFault::Waiting)
        }
    };
    fault.map(|fault| BackgroundNote { fault, sent })
}

/// What a failed start, not a loop that ended by itself, says about why
/// no loop runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartFailure {
    /// No camera is listed.
    NoCamera,
    /// The camera could not be opened: busy or not found.
    CameraUnavailable,
    /// The camera offers no picture format Garim can use.
    CameraFormat,
    /// Face detection could not start, so the camera was not opened.
    Detector,
    /// The capture process could not be started or asked to open the
    /// camera (ADR-0032): the camera was not opened. It has no row of its
    /// own: the stopped row says so in its strip.
    CaptureProcess,
}

/// A row of the state table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    /// "Show as is" frames go to a reader of the running loop.
    BareFaceSent,
    /// The loop is not live, and a reader may still hold its last frame,
    /// which went out as it is.
    BareFaceLastSent,
    /// The picture on screen, or the last composed one when none is, goes
    /// as it is, but no reader takes it.
    BareFaceShownHere,
    /// Covering is off by the user's choice and the frames go to a reader of
    /// the running loop.
    NotCoveringSent,
    /// The loop is not live, and a reader may still hold its last frame,
    /// which went out with covering off.
    NotCoveringLastSent,
    /// Covering is off by the user's choice; the picture on screen, or the
    /// last composed one when none is, goes as it is, but no reader takes it.
    NotCoveringShownHere,
    /// A meeting app uses the normal camera.
    NormalCameraInUse,
    /// A stop waits for its camera's end, for less than the keeper's bound
    /// (`CameraEnd::Awaited`): a window row and a tray row.
    ClosingCamera,
    /// A stop has waited for its camera's end for the keeper's bound or
    /// longer (`CameraEnd::Overdue`): a window row and a tray row.
    CameraNotReleased,
    /// Camera permission is off.
    CameraPermissionOff,
    /// The system is asking the user for camera access, and has not been
    /// answered (rule 4 of [`window_row`]).
    CameraAccessAsking,
    /// The loop ended, went silent, or could not start.
    Stopped,
    /// No loop has started yet, or a running loop's camera is being
    /// reopened (rule 14 of [`window_row`]).
    Starting,
    /// The Garim Camera is not installed, approved or alive.
    GarimCameraMissing,
    /// The Garim Camera is listed, but the transport's start failed, so no
    /// frame reaches it (ui-spec section 4, "Garim Camera cannot be fed";
    /// ADR-0023); or the driver has refused every frame for a while
    /// ([`Facts::refused_long`]). The live picture is still shown here.
    NotFeeding,
    /// Another program's frames are what the Garim Camera's readers see
    /// (ADR-0011).
    OtherFeeder,
    /// The camera cannot be opened (busy or not found): a start failed on
    /// it, or the running loop stands on that error and sends the neutral
    /// frame.
    CameraCannotOpen,
    /// The camera the user chose is not found: a start failed on it, or the
    /// running loop stands on that error. In place of
    /// [`Row::CameraCannotOpen`] when [`Facts::chosen_camera_not_found`]
    /// holds; a camera that is only busy keeps that row. Every way a chosen
    /// camera stops matching leads here: unplugged, moved to another port
    /// (where its id can change), renamed, or listed under another name
    /// after the system's language changed; choosing again is the way back.
    ChosenCameraAbsent,
    /// A start found no camera listed.
    NoCamera,
    /// A start failed because the camera offers no picture format Garim
    /// can use.
    CameraFormatUnusable,
    /// A start failed because face detection could not start; the camera
    /// was not opened.
    CoverNotStarted,
    /// Face covering could not start, so the neutral frame goes out.
    InferenceUnavailable,
    /// Nothing is sent to anyone: the tray's reading when no application
    /// reads Garim Camera. The window never shows it.
    Resting,
    /// The camera is on and nothing is sent to an application: the tray's
    /// reading while a live loop's picture goes to no reader. The window
    /// never shows it.
    Previewing,
    /// Every face that counts is covered (or held); a detected face that
    /// does not count yet, beside it, is not, and this row does not change
    /// for it (ADR-0004's second amendment of 2026-12-20).
    FaceCovered,
    /// Face not found; the whole frame is blurred.
    FaceNotFoundBlurred,
    /// Face not found; a black frame is sent.
    FaceNotFoundSolid,
    /// Face not found; the last frame the cover drew covered is sent again
    /// as a still (마지막 장면에서 멈추기). Past its bound the frame is
    /// published as the black cover, which is [`Row::FaceNotFoundSolid`].
    FaceNotFoundFrozen,
    /// Nobody is in the picture.
    NoPerson,
    /// The neutral frame is shown (start-up, device change, an error), or
    /// nothing was composed yet.
    Preparing,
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
    /// Given only for a live loop, so a stopped loop's last frame never
    /// stays on screen.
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
    /// No picture is shown: a placeholder, with an optional strip along its
    /// bottom.
    Nothing {
        /// The strip's message, if any.
        strip: Option<Message>,
    },
}

/// The one action a row offers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Open the system's camera privacy settings.
    OpenCameraSettings,
    /// Explain how to switch the meeting app to the Garim Camera.
    HowToSwitch,
    /// Start the loop again after a start that failed or a loop that ended
    /// by itself, or ask a running loop to reopen its camera
    /// (`Keeper::retry` with the user's cause).
    TryAgain,
    /// Open Settings at the camera group, with that group focused.
    ChooseCamera,
}

impl Action {
    /// The Fluent identifier of the action's label.
    pub const fn label_id(self) -> &'static str {
        match self {
            Action::OpenCameraSettings => "state-action-open-camera-settings",
            Action::HowToSwitch => "state-action-how-to-switch",
            Action::TryAgain => "state-action-try-again",
            Action::ChooseCamera => "state-action-choose-camera",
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
    /// The text that says a bare face, or a frame planned with covering off,
    /// is shown or may be held by a reader: for the rows
    /// [`Row::BareFaceSent`], [`Row::BareFaceLastSent`],
    /// [`Row::BareFaceShownHere`], [`Row::NotCoveringSent`],
    /// [`Row::NotCoveringLastSent`] and [`Row::NotCoveringShownHere`] their
    /// strip, otherwise `None`. It is also `None` for a view assembled by
    /// hand without a strip, since there is then no text to show.
    pub fn bare_output_warning(&self) -> Option<&Message> {
        match self.row {
            Row::BareFaceSent
            | Row::BareFaceLastSent
            | Row::BareFaceShownHere
            | Row::NotCoveringSent
            | Row::NotCoveringLastSent
            | Row::NotCoveringShownHere => self.strip(),
            _ => None,
        }
    }

    /// The strip along the bottom of the preview area, whether a picture is
    /// shown or not; `None` for a panel or a row without one. The window
    /// draws it unless [`Dismissed::strip_shown`] says it was closed.
    pub fn strip(&self) -> Option<&Message> {
        match &self.picture {
            Picture::Preview { strip } | Picture::Nothing { strip } => strip.as_ref(),
            Picture::Panel { .. } => None,
        }
    }

    /// Whether the strip is the guide's sentence ([`GUIDE_STRIP_ID`]). That
    /// strip may be closed for the rest of the run (ui-spec section 4.1),
    /// beside the two of [`strip_can_close`]; the window keeps that close
    /// itself, not in [`Dismissed`].
    pub fn guide_strip(&self) -> bool {
        self.strip().is_some_and(|strip| strip.id == GUIDE_STRIP_ID)
    }

    /// Whether the strip is the sentence that this copy cannot update
    /// itself ([`CANNOT_UPDATE_STRIP_ID`]). Closed for the rest of the run
    /// as the guide's is, and kept by the window in the same way.
    pub fn cannot_update_strip(&self) -> bool {
        self.strip()
            .is_some_and(|strip| strip.id == CANNOT_UPDATE_STRIP_ID)
    }

    /// Whether the strip is the sentence that an announced update was not
    /// installed ([`UPDATE_NOT_INSTALLED_STRIP_ID`]). Its close ends the
    /// fact itself (the window tells [`crate::updater::setup::Setup`]), not
    /// a dismissal in [`Dismissed`].
    pub fn update_not_installed_strip(&self) -> bool {
        self.strip()
            .is_some_and(|strip| strip.id == UPDATE_NOT_INSTALLED_STRIP_ID)
    }
}

/// The state-table row for `facts`. Total over every input; the first
/// matching rule wins:
///
/// 1. The last frame a reader took went "as is", and the Garim Camera may
///    have a reader ([`Readers::Reading`] or [`Readers::Unknown`], or one
///    the keeper still waits for, [`Facts::reader_lately`]):
///    [`Row::BareFaceSent`] while the loop is live, else
///    [`Row::BareFaceLastSent`]. It also holds for a frame an earlier loop
///    sent and under `SessionState::NotOwner`, where it may overstate for a
///    moment, which is the safe side. Else, the same for a last frame
///    planned with covering off (`PolicyOutput::NotCovering`):
///    [`Row::NotCoveringSent`] or [`Row::NotCoveringLastSent`].
/// 2. The picture on screen of a live loop is "as is":
///    [`Row::BareFaceShownHere`]; else it was planned with covering off:
///    [`Row::NotCoveringShownHere`]. A loop that is not live shows no
///    picture, so it falls through to the rules below and says that Garim
///    stopped.
/// 3. A meeting app uses the normal camera.
///
///    3a. A stop waits for its camera's end, or a start that gave no loop
///    for a capture process it left behind ([`Facts::camera_end`]):
///    [`Row::CameraNotReleased`] once the wait is overdue, else
///    [`Row::ClosingCamera`]; for a failed start it stands above that
///    start's error row. When the end returns, the row is what it would be
///    anyway ("getting ready" as soon as a start begins, "stopped" for a
///    loop that died, the failed start's own row). Rule 3a stands ahead of
///    the failed-start rows, so while a capture process left by a failed
///    start has not exited, and for good when it never exits, the start's
///    own error is not shown.
/// 4. Camera permission is off. No frame is then captured, so a policy that
///    says "covered" is stale and must not win. While the system's prompt
///    is still up ([`Facts::access`] is `Access::Pending`) the row is
///    [`Row::CameraAccessAsking`]; with any other access (refused, granted,
///    or unknown) it is [`Row::CameraPermissionOff`].
/// 5. A start failed on a camera that is busy or was not found, and no
///    loop is live: [`Row::CameraCannotOpen`], or
///    [`Row::ChosenCameraAbsent`] when it was not found and it is the
///    user's chosen camera ([`Facts::chosen_camera_not_found`]).
/// 6. A start found no camera listed, and no loop is live:
///    [`Row::NoCamera`].
/// 7. A start failed on a camera with no usable picture format and no loop
///    is live: [`Row::CameraFormatUnusable`].
/// 8. A start failed because face detection could not start and no loop is
///    live: [`Row::CoverNotStarted`].
/// 9. The loop is stopped, or the last start failed.
/// 10. No loop has started, its transport's start has not returned, or a
///     start of the transport is in flight (`SessionState::NotFeeding` with
///     no failed transport start): [`Row::Starting`], which rule 14 also
///     gives while a running loop's camera is being reopened.
/// 11. The Garim Camera is missing.
/// 12. The Garim Camera cannot be fed: `SessionState::NotFeeding` after the
///     transport's start failed, whatever the reader count.
/// 13. Another program feeds the Garim Camera while it has a reader, or one
///     the keeper still waits for ([`Facts::reader_lately`]).
/// 14. A live loop's picture on screen, or its last composed frame when
///     none is, is nothing or the neutral frame while its camera is busy,
///     gone, or gives no usable picture, a long run of timeouts with no
///     error standing included ([`Facts::camera_unavailable`]; the
///     last has its own strip, [`Facts::camera_silent`]): [`Row::Starting`]
///     while a reopen of that camera is unanswered ([`Facts::reopening`]), else
///     [`Row::ChosenCameraAbsent`] when the standing error is "not found"
///     on the user's chosen camera ([`Facts::chosen_camera_not_found`]),
///     else [`Row::CameraCannotOpen`].
/// 15. Face covering could not start.
/// 16. The driver has refused the loop's frames for want of room for
///     longer than [`REFUSED_AFTER`] ([`Facts::refused_long`]) while the
///     Garim Camera may have a reader, as in rule 13: [`Row::NotFeeding`].
/// 17. Otherwise by the policy of the picture on screen, or of the last
///     composed frame when none is, whether or not an application reads
///     the Garim Camera. `Holding` reads as covered (ui-spec sections 3 and
///     9); `Neutral` and nothing composed yet are [`Row::Preparing`].
///
/// No rule gives [`Row::Resting`]: it is the tray's reading
/// ([`tray::tray_view`]), not a window row.
///
/// Why this order:
/// - Rules 1 and 2 come first because a bare face that may be held by a
///   reader, or that is on screen, must be said while it happens and
///   nothing outranks it (ADR-0004). Rule 1 depends on neither liveness nor
///   session: a reader may still hold the last frame it took after the loop
///   stopped. It has no time limit either: no transport promises on every
///   system that a reader's last frame is replaced within a time, so the
///   warning stays until a newer frame is sent or the reader count is known
///   to be zero. With `Readers::Unknown` that can be a lasting false alarm,
///   which is the safe side.
/// - Covering switched off has rows of its own beside the bare-face rows,
///   decided in the same two rules: both say that a face goes out
///   uncovered, for different reasons. Inside each rule "as is" is read
///   first, and both published checks come before both picture checks,
///   since what a reader holds outranks what is only shown. The rows read
///   the published and shown policy, never the window's switch, so after
///   covering is switched on again they stay until a covered frame has
///   been published.
/// - Rules 3 and 4 follow ui-spec section 3's order ("Normal camera in use
///   > Setup needed").
/// - Rule 3a sits below the bare-face rows and the normal camera, which
///   say what a viewer may see now, and above every row of a loop or a
///   start: while an end is awaited the keeper starts nothing, so the
///   present fact is the camera being ended. A camera-permission error the
///   stopping loop stood on is hidden by these two rows while they stand.
/// - Inside rule 4, a prompt still up reads 준비 중 with one sentence and no
///   button rather than the refused panel: the user has refused nothing
///   yet, and the system's own alert is what to answer, so nothing here
///   competes with it (Chromium's waiting view for a system permission
///   prompt has no buttons either). The sub-case sits inside rule 4 only,
///   so it never hides a bare face or the normal camera, and a permission
///   error with any other access state reads the panel: Windows and Linux
///   answer granted, so they keep it. The access is copied when a start
///   returns, so after the user answers, the answer's retry starts again
///   and the row follows that start.
/// - Rules 5 to 8 sit with the stopped row, just above it: a failed start
///   has no loop, and they say why more exactly than "stopped". They need
///   a loop that is not live, unlike rule 9, which lets a failed start
///   override a live loop on the safe side: only a failed start may say
///   "the camera was not turned on", never a running loop, and a loop that
///   ended by itself had opened its camera, so it reads stopped (its facts
///   carry no start failure). They come after rules 1 to 4, so nothing here
///   hides a bare face, the normal camera or the permission panel.
/// - Rules 9 and 10 come before the session rules because without a running
///   loop the session is unknown, and a stopped loop never shows a
///   policy's badge.
/// - Rule 12 sits below stopped and starting, and above every row that says
///   something is sent or covered: "inference unavailable"'s strip says an
///   empty picture is being sent, untrue while nothing is fed (ADR-0023).
///   Its place leaves these accepted oddities:
///   - a start in flight reads "준비 중" by rule 10, not this row;
///   - if a start succeeded but no send is ever judged (a fault), the row
///     stays "준비 중";
///   - while a loop ends on its own, its camera's drop writes `NotFeeding`,
///     and the row is "준비 중" until `running` goes false;
///   - while the Garim Camera is missing on macOS each pass writes
///     `NotFeeding` then `DriverAbsent`, so a window pass between them can
///     draw "연결 안 됨" for one frame (or "준비 중" before the first failed
///     start);
///   - a Garim Camera that went away and is back before the next try opens
///     without any failed start, so the window reads "준비 중" without a
///     picture for the length of that open (ADR-0023's measured open)
///     before the picture returns;
///   - after a start that succeeds, the first frame handed over is the
///     neutral one, and for one window pass the strip may still say nothing
///     is going out while that frame is.
/// - Rule 13: another program's picture is what the reader sees
///   (ADR-0011), so then the row is never "face covered". With no reader,
///   and none the keeper waits for, no one holds that program's frames,
///   and the window says what its own picture is (rule 17).
/// - Rule 14 needs a live loop (a silent or stopping one reads stopped by
///   rule 9) that shows nothing or the neutral frame, read as rule 17 reads
///   it, the picture on screen first: a standing error can outlive frames,
///   and the row must not sit over a covered picture, not even for one
///   pass. It comes after the Garim Camera rows, which name a nearer cause
///   for a picture that reaches nobody, and before rule 15, because with
///   both the camera is the cause the user can act on; once frames return
///   the row becomes rule 15's. A frame of another size does not clear the
///   standing error either, so the camera row stays above rule 15 then too.
/// - Rule 14 shows a standing "no usable picture" at once, as it does busy
///   and not found: the error is explicit, and Chromium's capture likewise
///   puts its device in the error state on the error with no grace
///   (`onVideoError` → `SetErrorState`). That row has its own strip, which
///   names no cause the code does not know and gives no advice: where the
///   loop can reopen, the button is the advice.
/// - Inside rule 14, an unanswered reopen wins over the standing error: by
///   the capture side's contract that error is either the silence the
///   reopen was asked about or a receiver's own timeout while the new
///   session warms up, so "cannot open" is not known to be true while the
///   system opens the camera, and a button then would say the press did
///   nothing. Signal Desktop's network row and Telegram Desktop's
///   connecting widget likewise replace a retry link by a connecting state
///   while it runs (Firefox's error page instead keeps the text and
///   disables the button). When the fact turns false with the error still
///   standing (the warm-up bound passed, or the backend posted an error),
///   the camera row and its button return at once. The sub-case sits
///   inside rule 14 only, so it never hides a row above it, and it is never
///   reached over a covered picture.
///
///   Rule 14 leaves these accepted oddities:
///   - a one-off `Other` (a single bad buffer, a caught panic) or a one-off
///     picture with no centred crop to the output stands until the next
///     good frame: the row and its strip show for about the
///     inference pause plus a frame period, over the grey frame the loop
///     sends meanwhile. The camera row goes with the next good frame, and
///     the row then follows the picture (it may read "준비 중" until a
///     covered frame is drawn). The tray shows it at once
///     while the window is drawn (it is told on every pass), and at its
///     poll while the window is hidden, where a flash is either missed or
///     kept until the next poll;
///   - a camera arriving reopens only a standing "not found" or "no
///     camera"; a camera that gives no usable picture is reopened by the
///     button only. Reconnecting it helps only once the unplug has turned
///     the standing kind into "not found", after which the arrival reopens;
///   - 다시 시도 while the loop's camera choice is no longer the stored one
///     and the window is shown replaces the loop (a new start on the stored
///     choice), rather than reopening its camera;
///   - on Windows a press does nothing inside the capture backend's
///     warm-up after a reopen that acted and has had neither a frame nor an
///     error since, so with a camera that gives only unreadable samples a
///     press acts at most once per warm-up. A reopen whose drain never
///     ended is final there: every receiver is closed and only a new loop
///     recovers;
///   - on Windows pictures with no centred crop to the output size arrive
///     during the stream by a driver's own change of type. A refused
///     picture is an error, so it ends the warm-up after a reopen and a
///     press acts again. A rebuild whose set-and-read-back fails gives one
///     error of this kind and then silence: the standing kind stays, and a
///     press acts. A first open that fails with this kind is a failed
///     start's row ([`Row::CameraFormatUnusable`]);
///   - while a reopen is queued or the system is still starting the device
///     (a camera another program holds, for one), the row reads "준비 중",
///     neutral and with no button, for as long as that takes: the capture
///     side bounds a reopen only once it has acted. Every other control
///     works meanwhile, and the loop keeps sending the neutral frame;
///   - a press that races returning frames can show "준비 중" for a pass or
///     two between the camera row and the picture;
///   - a reopen that is not the user's (a camera arriving) while the
///     session is only interrupted reads true while it is queued, until the
///     capture side decides it is not needed, so the camera row's button is
///     gone for a pass or two without a press; a click aimed at it then is
///     lost, and the next press acts.
/// - Rule 6 leaves one accepted oddity: on a system that hid its cameras
///   until camera access is given, the row would say none is connected. An
///   access answer the system reports starts again by itself (the keeper
///   re-arms a "no camera" start on it); a change made where no answer is
///   reported needs the button. Rule 14 keeps "no camera" beside "not
///   found" in [`Facts::camera_unavailable`]: a running loop never carries
///   that kind, and if one ever did, its camera went away under it, which
///   the camera row says.
/// - Rule 16 sits below rule 13, so where the session names another feeder
///   (ADR-0011) that row stays; it is for refusals the session does not
///   name, as with a reader count the system does not give. It sits below
///   rules 14 and 15, which name a cause the user can act on, and above
///   the picture's own rows, which would say the face is covered while
///   nothing reaches a reader. Only the macOS transport refuses for want of
///   room; its extension takes frames whether or not anyone reads, so a
///   full queue means the extension is not taking Garim's frames. With the
///   reader count known to be zero nobody misses a frame, so the rule does
///   not apply. Accepted limits: a stalled extension with a counted reader
///   reads rule 13's row after the driver's own two seconds; a reader count
///   that changes mid-stall can show this row for a pass before rule 13's;
///   samples the extension takes and then discards are not refusals, so
///   they are not seen here.
/// - Rule 17 reads the picture's own policy first, because the state shown
///   must be the state of the frame on screen. It holds whether or not an
///   application reads the Garim Camera: the window says what its own
///   picture is, and the tray says what is sent to others.
pub fn window_row(facts: &Facts) -> Row {
    // A reader the keeper waits for may come back to what is being sent.
    let reader_may_hold = facts.readers != Readers::NoReader || facts.reader_lately;
    let live = facts.liveness == Liveness::Live;
    let not_covering = Some(PolicyOutput::NotCovering);
    if facts.published == Some(SHOW_AS_IS) && reader_may_hold {
        if live {
            Row::BareFaceSent
        } else {
            Row::BareFaceLastSent
        }
    } else if facts.published == not_covering && reader_may_hold {
        if live {
            Row::NotCoveringSent
        } else {
            Row::NotCoveringLastSent
        }
    } else if facts.picture == Some(SHOW_AS_IS) && live {
        Row::BareFaceShownHere
    } else if facts.picture == not_covering && live {
        Row::NotCoveringShownHere
    } else if facts.normal_camera_in_use {
        Row::NormalCameraInUse
    } else if facts.camera_end == CameraEnd::Overdue {
        Row::CameraNotReleased
    } else if facts.camera_end == CameraEnd::Awaited {
        Row::ClosingCamera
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
    } else {
        live_row(facts, reader_may_hold)
    }
}

/// Rules 14 to 17 of [`window_row`], once no Garim Camera row above them
/// applies; `reader_may_hold` as rule 13 reads it.
fn live_row(facts: &Facts, reader_may_hold: bool) -> Row {
    if running_on_unavailable_camera(facts) {
        if facts.reopening {
            Row::Starting
        } else if facts.chosen_camera_not_found {
            Row::ChosenCameraAbsent
        } else {
            Row::CameraCannotOpen
        }
    } else if facts.inference_failed {
        Row::InferenceUnavailable
    } else if facts.refused_long && reader_may_hold {
        Row::NotFeeding
    } else {
        row_for_policy(facts.picture.or(facts.composed))
    }
}

/// Rules 5 to 8 of [`window_row`]: the row a failed start names, with no
/// live loop, or the stopped row that the next rule gives such a start
/// anyway. Their order among themselves does not matter: one start has one
/// failure.
fn failed_start_row(facts: &Facts) -> Option<Row> {
    if !facts.start_failed || facts.liveness == Liveness::Live {
        return None;
    }
    facts.start_failure.map(|failure| match failure {
        StartFailure::NoCamera => Row::NoCamera,
        StartFailure::CameraUnavailable if facts.chosen_camera_not_found => Row::ChosenCameraAbsent,
        StartFailure::CameraUnavailable => Row::CameraCannotOpen,
        StartFailure::CameraFormat => Row::CameraFormatUnusable,
        StartFailure::Detector => Row::CoverNotStarted,
        // The row the next rule gives a failed start; only its strip
        // differs, chosen by `stopped_strip`.
        StartFailure::CaptureProcess => Row::Stopped,
    })
}

/// Rule 14 of [`window_row`]: a live loop shows nothing or the neutral
/// frame while its camera is busy, gone, or gives no usable picture. The
/// picture on screen is read first, as rule 17 reads it, so the strip
/// never sits over a covered picture, not even for one pass.
fn running_on_unavailable_camera(facts: &Facts) -> bool {
    facts.camera_unavailable
        && facts.liveness == Liveness::Live
        && matches!(
            facts.picture.or(facts.composed),
            None | Some(PolicyOutput::Neutral)
        )
}

/// The row for a policy once no other rule applies.
fn row_for_policy(policy: Option<PolicyOutput>) -> Row {
    use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
    match policy {
        Some(PolicyOutput::Covered | PolicyOutput::Holding) => Row::FaceCovered,
        Some(PolicyOutput::FaceNotFound(StrongBlur)) => Row::FaceNotFoundBlurred,
        Some(PolicyOutput::FaceNotFound(WholeFrameCover)) => Row::FaceNotFoundSolid,
        Some(PolicyOutput::FaceNotFound(ShowAsIs)) => Row::BareFaceShownHere,
        Some(PolicyOutput::NotCovering) => Row::NotCoveringShownHere,
        Some(PolicyOutput::FaceNotFound(FaceLostSetting::Freeze)) => Row::FaceNotFoundFrozen,
        Some(PolicyOutput::NoPerson) => Row::NoPerson,
        Some(PolicyOutput::Neutral) | None => Row::Preparing,
    }
}

/// What the window shows for `facts`, for the row [`window_row`] picks.
/// Total: every row has a view. A preview is asked for only while the loop
/// is live (`Liveness::Live` and no failed start); otherwise the row's strip
/// goes on [`Picture::Nothing`].
///
/// `camera_group` says whether Settings would show its camera group
/// ([`camera_group`]); it decides only whether the camera-format row offers
/// [`Action::ChooseCamera`]. A caller that reads no action may pass `false`.
pub fn window_view(facts: &Facts, camera_group: bool) -> StateView {
    let row = window_row(facts);
    StateView {
        row,
        badge: badge_for(row, facts),
        tone: tone_for(row),
        picture: picture_for(row, facts),
        action: action_for(row, facts, camera_group),
    }
}

/// `with_app` carrying the name when `app` is known, otherwise the nameless
/// `plain` (ui-spec section 3: the badge names the app "when known").
fn named(plain: &'static str, with_app: &'static str, app: Option<&AppName>) -> Message {
    match app {
        Some(app) => Message::with_app(with_app, app),
        None => Message::plain(plain),
    }
}

/// The badge of `row`. The application that read the Garim Camera is named
/// only while a reader may hold frames (the table's `reader_may_hold`): with
/// a known count of none, and none the keeper waits for, no badge names it.
fn badge_for(row: Row, facts: &Facts) -> Message {
    let reader_may_hold = facts.readers != Readers::NoReader || facts.reader_lately;
    let garim_app = facts.garim_camera_app.as_ref().filter(|_| reader_may_hold);
    let looking = "state-badge-looking-for-face";
    match row {
        Row::FaceCovered => named(
            "state-badge-face-covered",
            "state-badge-face-covered-with-app",
            garim_app,
        ),
        Row::NormalCameraInUse => named(
            "state-badge-normal-camera",
            "state-badge-normal-camera-with-app",
            facts.normal_camera_app.as_ref(),
        ),
        Row::FaceNotFoundBlurred
        | Row::FaceNotFoundSolid
        | Row::FaceNotFoundFrozen
        | Row::BareFaceSent => named(looking, "state-badge-looking-for-face-with-app", garim_app),
        // No app takes this loop's frames, so no app is named.
        Row::BareFaceShownHere => Message::plain(looking),
        Row::NotCoveringSent => named(
            "state-badge-not-covering",
            "state-badge-not-covering-with-app",
            garim_app,
        ),
        // No app takes this loop's frames, so no app is named.
        Row::NotCoveringShownHere => Message::plain("state-badge-not-covering"),
        Row::NoPerson => named(
            "state-badge-no-person",
            "state-badge-no-person-with-app",
            garim_app,
        ),
        Row::Preparing => named(
            "state-badge-preparing",
            "state-badge-preparing-with-app",
            garim_app,
        ),
        Row::Starting | Row::CameraAccessAsking => Message::plain("state-badge-preparing"),
        Row::CameraPermissionOff | Row::GarimCameraMissing => {
            Message::plain("state-badge-setup-needed")
        }
        Row::Stopped | Row::BareFaceLastSent | Row::NotCoveringLastSent => {
            Message::plain("state-badge-stopped")
        }
        Row::OtherFeeder => Message::plain("state-badge-other-feeder"),
        // Nothing is connected, so no app is named.
        Row::NotFeeding => Message::plain("state-badge-not-connected"),
        Row::CameraCannotOpen | Row::CameraFormatUnusable => {
            Message::plain("state-badge-check-camera")
        }
        Row::NoCamera => Message::plain("state-badge-no-camera"),
        Row::ChosenCameraAbsent => Message::plain("state-badge-chosen-camera-absent"),
        Row::InferenceUnavailable | Row::CoverNotStarted => {
            Message::plain("state-badge-cannot-cover")
        }
        Row::Resting => Message::plain("state-badge-resting"),
        Row::Previewing => Message::plain("state-badge-previewing"),
        Row::ClosingCamera => Message::plain("state-badge-closing-camera"),
        Row::CameraNotReleased => Message::plain("state-badge-camera-not-released"),
    }
}

/// Green means "face covered" and nothing else (ADR-0005). Yellow marks what
/// the user may need to act on, a bare face shown or sent included (ui-spec
/// section 4).
fn tone_for(row: Row) -> Tone {
    match row {
        Row::FaceCovered => Tone::Positive,
        Row::BareFaceSent
        | Row::BareFaceLastSent
        | Row::BareFaceShownHere
        | Row::NotCoveringSent
        | Row::NotCoveringLastSent
        | Row::NotCoveringShownHere
        | Row::NormalCameraInUse
        | Row::CameraPermissionOff
        | Row::Stopped
        | Row::GarimCameraMissing
        | Row::NotFeeding
        | Row::OtherFeeder
        | Row::CameraCannotOpen
        | Row::ChosenCameraAbsent
        | Row::NoCamera
        | Row::CameraFormatUnusable
        | Row::CoverNotStarted
        | Row::InferenceUnavailable
        | Row::CameraNotReleased => Tone::Warning,
        Row::Resting
        | Row::Previewing
        | Row::ClosingCamera
        | Row::Starting
        | Row::CameraAccessAsking
        | Row::FaceNotFoundBlurred
        | Row::FaceNotFoundSolid
        | Row::FaceNotFoundFrozen
        | Row::NoPerson
        | Row::Preparing => Tone::Neutral,
    }
}

/// A start failed and no loop runs: the condition under which
/// [`action_for`] offers 다시 시도. [`stopped_strip`] reads it too, because
/// the capture process's sentence says "Try again" and must never stand
/// without that button.
fn failed_with_no_loop(facts: &Facts) -> bool {
    facts.start_failed && facts.liveness != Liveness::Live
}

/// The stopped row's strip. The detector's sentence comes first; the
/// capture process's stands only where [`failed_with_no_loop`] holds.
fn stopped_strip(facts: &Facts) -> &'static str {
    if facts.stopped_on_detector {
        "state-strip-stopped-cannot-cover"
    } else if failed_with_no_loop(facts)
        && facts.start_failure == Some(StartFailure::CaptureProcess)
    {
        "state-strip-stopped-not-started"
    } else {
        "state-strip-stopped"
    }
}

fn picture_for(row: Row, facts: &Facts) -> Picture {
    let plain = |id| Some(Message::plain(id));
    match row {
        Row::CameraPermissionOff => Picture::Panel {
            title: "state-panel-permission-title",
            body: "state-panel-permission-body",
        },
        // The sentence holds for a frame sent with covering off too: Garim
        // stopped, and the app may still show the face uncovered.
        Row::BareFaceLastSent | Row::NotCoveringLastSent => Picture::Nothing {
            strip: plain("state-strip-as-is-last-sent"),
        },
        Row::Stopped => Picture::Nothing {
            strip: plain(stopped_strip(facts)),
        },
        Row::Starting => Picture::Nothing { strip: None },
        // No frame is captured while the system asks, so no picture.
        Row::CameraAccessAsking => Picture::Nothing {
            strip: plain("state-strip-camera-access-asking"),
        },
        Row::BareFaceShownHere if facts.picture.is_none() => Picture::Nothing {
            strip: plain("state-strip-as-is-not-sent"),
        },
        Row::NotCoveringShownHere if facts.picture.is_none() => Picture::Nothing {
            strip: plain("state-strip-not-covering-not-sent"),
        },
        // A loop that is not live has no picture to show: its last frame
        // must not stay on screen. The strip's text stays.
        _ if facts.liveness != Liveness::Live || facts.start_failed => Picture::Nothing {
            strip: preview_strip(row, facts),
        },
        _ => Picture::Preview {
            strip: preview_strip(row, facts),
        },
    }
}

/// The strip of every row `picture_for` does not draw itself: on the live
/// picture, or on no picture when the loop is not live or its start failed.
/// The guide's sentence goes only on the two rows that have no sentence of
/// their own, [`Row::FaceCovered`] and [`Row::NoPerson`] (a mask note wins
/// on the first), and never on facts that read a reader: that pass is the
/// one that ends the guide. The background note ([`Facts::background_note`])
/// comes first on the three rows whose picture it describes,
/// [`Row::FaceCovered`], [`Row::NoPerson`] and [`Row::FaceNotFoundBlurred`],
/// and on no other: a bare-face or not-covering row keeps its warning. On
/// the face-covered row [`MaskNote::Unmasked`] comes before it, unless the
/// background note leads ([`Facts::background_note_leads`]): its reason was
/// seen after the picture last showed a face without its mask.
/// The own picture's note ([`Facts::own_note`]) comes after it and before
/// the guide, on the face-covered row (every note) and the nobody row (all
/// but [`OwnNote::CoversLittle`], which is said only while it covers); the
/// face-lost row keeps its own sentence. The sentence that this copy cannot
/// update itself ([`Facts::cannot_update`]) comes after the own note and
/// before the guide, on the guide's two rows and under the guide's reader
/// rule: a sentence about the picture matters more than one about the
/// copy, and during a call the picture's own notes matter more still. The
/// sentence that an announced update was not installed
/// ([`Facts::update_not_installed`]) stands in the same place, just before
/// it. While Garim cannot confirm its tray icon ([`Facts::tray_unconfirmed`])
/// and the loop holds covering on in place of the user's Off
/// ([`Facts::replaced`]), the face-covered row says so after the mask note
/// and the own notes [`OwnNote::CoversLittle`] and [`OwnNote::Missing`], and
/// before every other own note: those two say what the cover on screen
/// leaves bare, which matters more than a setting not in effect. While it
/// holds the blur in place of "show as is", the blurred face-lost row says
/// so in place of its own sentence. The background note stays first on
/// both.
fn preview_strip(row: Row, facts: &Facts) -> Option<Message> {
    let plain = |id| Some(Message::plain(id));
    let no_reader = facts.readers != Readers::Reading;
    let guide = || (facts.guide && no_reader).then(|| Message::plain(GUIDE_STRIP_ID));
    let update = || update_sentence(facts, no_reader);
    let own = |row| {
        facts
            .own_note
            .filter(|note| row == Row::FaceCovered || *note != OwnNote::CoversLittle)
            .map(|note| Message::plain(note.strip_id()))
    };
    // Of the note for a face shown without its mask and the background note,
    // the sentence true of the picture now has the line, and of two that
    // only linger, the one last true (`Facts::background_note_leads`): a
    // picture that shows such a face, frozen or not, always gives the line
    // to the unmasked sentence; a frame without a matte after it gives the
    // line to the background note for as long as that note lingers. What is
    // shown is decided from the live state, as Jitsi Meet's connection
    // indicator does. A newer notice takes the place of a lingering one, as
    // in Material's `SnackbarManager`, Chromium's exclusive-access bubble and
    // VS Code's status-bar messages; a notice on the line is not displaced by
    // a waiting one, as in Jitsi Meet's notification queue and GNOME Shell's
    // message tray. Severity orders only what waits there (Jitsi, GNOME), and
    // here nothing waits: the unmasked sentence has the line whenever the
    // picture shows such a face.
    let unmasked_first = row == Row::FaceCovered
        && facts.mask_note == Some(MaskNote::Unmasked)
        && !facts.background_note_leads;
    let background = facts
        .background_note
        .filter(|_| !unmasked_first)
        .map(|note| Message::plain(note.strip_id()));
    match row {
        Row::FaceCovered | Row::NoPerson | Row::FaceNotFoundBlurred if background.is_some() => {
            background
        }
        // The only strip ui-spec gives this row names the app; a nameless
        // one is undecided, so without a name the row has no strip.
        Row::NormalCameraInUse => facts
            .normal_camera_app
            .as_ref()
            .map(|app| Message::with_app("state-strip-normal-camera", app)),
        // Speaks of the picture, so only on the row whose picture is the
        // blurred one; the face-lost setting is replaced only from "show as
        // is" (`keeper::effective`).
        Row::FaceNotFoundBlurred if facts.tray_unconfirmed && facts.replaced.show_as_is => {
            plain(BLURRED_KEPT_STRIP_ID)
        }
        Row::FaceNotFoundBlurred => plain("state-strip-face-lost-blurred"),
        Row::FaceNotFoundSolid => plain("state-strip-face-lost-solid"),
        Row::FaceNotFoundFrozen => plain("state-strip-face-lost-frozen"),
        Row::BareFaceSent => plain("state-strip-face-lost-as-is"),
        Row::BareFaceShownHere => plain("state-strip-as-is-not-sent"),
        Row::NotCoveringSent => plain("state-strip-not-covering-sent"),
        Row::NotCoveringShownHere => plain("state-strip-not-covering-not-sent"),
        Row::OtherFeeder => plain("state-strip-other-feeder"),
        Row::NotFeeding => plain("state-strip-not-feeding"),
        Row::InferenceUnavailable => plain("state-strip-cannot-cover"),
        // The same `live` condition `action_for` reads: a failed start's row
        // keeps its own strip whatever the last loop stood on.
        Row::CameraCannotOpen
            if facts.camera_silent && facts.liveness == Liveness::Live && !facts.start_failed =>
        {
            plain("state-strip-camera-silent")
        }
        Row::CameraCannotOpen => plain("state-strip-cannot-open-camera"),
        Row::ChosenCameraAbsent => plain("state-strip-chosen-camera-absent"),
        Row::NoCamera => plain("state-strip-no-camera"),
        Row::CameraFormatUnusable => plain("state-strip-camera-format"),
        Row::CoverNotStarted => plain("state-strip-cover-not-started"),
        Row::CameraNotReleased => plain("state-strip-camera-not-released"),
        Row::FaceCovered => facts
            .mask_note
            .map(|note| Message::plain(note.strip_id()))
            .or_else(|| {
                own(row).filter(|_| {
                    matches!(
                        facts.own_note,
                        Some(OwnNote::CoversLittle | OwnNote::Missing)
                    )
                })
            })
            .or_else(|| {
                (facts.tray_unconfirmed && facts.replaced.covering_off)
                    .then(|| Message::plain(OFF_NOT_IN_EFFECT_STRIP_ID))
            })
            .or_else(|| own(row))
            .or_else(update)
            .or_else(guide),
        Row::NoPerson => own(row).or_else(update).or_else(guide),
        // `Resting` and `Previewing` are the tray's words; the window never
        // shows them.
        Row::GarimCameraMissing
        | Row::Preparing
        | Row::Resting
        | Row::Previewing
        | Row::ClosingCamera => None,
        // Drawn without a live picture by `picture_for`.
        Row::CameraPermissionOff
        | Row::CameraAccessAsking
        | Row::BareFaceLastSent
        | Row::NotCoveringLastSent
        | Row::Stopped
        | Row::Starting => None,
    }
}

/// The strip's sentence about updating this copy, while no program reads
/// Garim Camera (`no_reader`): what happened (an announced update was not
/// installed) before what holds (this copy cannot update itself); in
/// practice never both.
fn update_sentence(facts: &Facts, no_reader: bool) -> Option<Message> {
    let not_installed = facts
        .update_not_installed
        .then_some(UPDATE_NOT_INSTALLED_STRIP_ID);
    let cannot = facts.cannot_update.then_some(CANNOT_UPDATE_STRIP_ID);
    not_installed
        .or(cannot)
        .filter(|_| no_reader)
        .map(Message::plain)
}

/// The action `row` offers under `facts`. [`Action::TryAgain`] after a
/// failed start (or a loop that ended by itself) with no live loop, on the
/// six rows that say so; a stopping loop, or one whose output has handed
/// nothing on for long ([`Liveness::Stopped`]), is excluded by that
/// condition, since it has no failed start. It
/// is also on a live loop's camera row, a camera silent for long included,
/// when that loop can reopen its camera ([`Facts::can_reopen`]);
/// a loop that cannot has no button there, since a press would do nothing.
/// While a reopen is unanswered the row is [`Row::Starting`], which offers
/// nothing. The camera-format row has no 다시 시도 (a retry fails the same
/// way); it offers [`Action::ChooseCamera`] when `camera_group` says
/// Settings would show the camera group, else nothing.
/// [`Row::ChosenCameraAbsent`] offers [`Action::ChooseCamera`] only.
/// [`Row::CameraAccessAsking`] has none: the system's prompt is the one
/// thing to answer. [`Row::CameraNotReleased`] has none either: the keeper
/// is inside the camera's end and could not act on a press.
fn action_for(row: Row, facts: &Facts, camera_group: bool) -> Option<Action> {
    let live = facts.liveness == Liveness::Live && !facts.start_failed;
    match row {
        Row::CameraPermissionOff => Some(Action::OpenCameraSettings),
        Row::NormalCameraInUse => Some(Action::HowToSwitch),
        Row::CameraCannotOpen
        | Row::NoCamera
        | Row::CoverNotStarted
        | Row::Stopped
        | Row::BareFaceLastSent
        | Row::NotCoveringLastSent
            if failed_with_no_loop(facts) =>
        {
            Some(Action::TryAgain)
        }
        Row::CameraCannotOpen if live && facts.can_reopen => Some(Action::TryAgain),
        Row::ChosenCameraAbsent => Some(Action::ChooseCamera),
        Row::CameraFormatUnusable if camera_group => Some(Action::ChooseCamera),
        _ => None,
    }
}

/// Whether the strip of `row` may be closed: [`Row::NormalCameraInUse`]
/// and [`Row::OtherFeeder`] only (ui-spec section 6). A strip that says a
/// bare face is shown or sent, or that describes the picture, has no close.
pub fn strip_can_close(row: Row) -> bool {
    matches!(row, Row::NormalCameraInUse | Row::OtherFeeder)
}

/// Whether Settings shows its camera group: the `list` holds more than one
/// camera, or a chosen camera is `stored` and a listing was made (`listed`,
/// [`Facts::cameras_listed`] above zero), whatever the list holds, so a user
/// whose one camera is the chosen one, or whose chosen camera is gone, can
/// always go back to the default camera. Hidden before any listing.
pub fn camera_group(list: Option<&CameraList>, listed: bool, stored: &CameraChoice) -> bool {
    list.is_some_and(|list| list.entries.len() > 1)
        || (listed && matches!(stored, CameraChoice::Chosen { .. }))
}

/// The items of Settings' camera group, in the order drawn; `labels` and
/// `choices` have the same length, and `choices[i]` is what choosing item
/// `i` stores. No `Debug`: the labels are made from cameras' names.
pub struct CameraItems {
    /// What each item says.
    pub labels: Vec<String>,
    /// The index of the item whose choice is the stored one.
    pub chosen: usize,
    /// What choosing each item stores.
    pub choices: Vec<CameraChoice>,
}

/// The camera group's items for `list` (none when no list was made or the
/// source listed none) and the `stored` choice. A camera's label is made
/// here from its NAME: cut to [`LABEL_CHARS`] characters, `unnamed` (the
/// window's word for a camera with no name) in place of a cut that draws
/// nothing, then numbered over the whole list so that no two are equal
/// (a name that occurs again labelled " (2)", " (3)" …). First the default
/// camera ([`CameraChoice::Automatic`]), labelled by `default_label` with
/// the label of the camera the default resolves to, when the list says;
/// then one item per listed camera, labelled by its label and choosing
/// its id and its name as LISTED ([`CameraEntry::name`](crate::keeper::CameraEntry::name),
/// an empty one included, never a label: the source compares the name
/// exactly); then, when `stored` is a chosen camera that no entry
/// matches by both id and name, that choice itself, labelled by
/// `absent_label` with its stored name cut as labels are (or `unnamed`).
/// The stored choice's item is the chosen one. A listed camera whose id or
/// name is longer than [`MAX_CAMERA_BYTES`] is not offered, nor named in
/// the default item: the settings file could not keep it. The two closures
/// are where the window's strings format their one argument, and `unnamed`
/// is only put in a name's place; nothing here formats text.
pub fn camera_items(
    list: Option<&CameraList>,
    stored: &CameraChoice,
    unnamed: &str,
    default_label: impl FnOnce(Option<&str>) -> String,
    absent_label: impl FnOnce(&str) -> String,
) -> CameraItems {
    let entries = list.map_or(&[][..], |list| &list.entries[..]);
    // A camera whose id or name the settings file would refuse to read back
    // is not offered: chosen, it would open for this run only and silently
    // fall back to the default at the next start. The default is looked up
    // by the list's own index, before anything is left out.
    let keepable = |entry: &CameraEntry| {
        entry.id.0.len() <= MAX_CAMERA_BYTES && entry.name.len() <= MAX_CAMERA_BYTES
    };
    let shown = listed_labels(entries, unnamed);
    let resolved = list
        .and_then(|list| list.default)
        .filter(|index| entries.get(*index).is_some_and(keepable));
    let mut labels = vec![default_label(resolved.map(|index| shown[index].as_str()))];
    let mut choices = vec![CameraChoice::Automatic];
    for (entry, label) in entries.iter().zip(shown) {
        if keepable(entry) {
            labels.push(label);
            choices.push(CameraChoice::Chosen {
                id: entry.id.clone(),
                name: entry.name.clone(),
            });
        }
    }
    if let CameraChoice::Chosen { name, .. } = stored
        && !choices.contains(stored)
    {
        let cut = shown_name(name.chars().take(LABEL_CHARS).collect(), unnamed);
        labels.push(absent_label(&cut));
        choices.push(stored.clone());
    }
    let chosen = choices
        .iter()
        .position(|choice| choice == stored)
        .unwrap_or(0);
    CameraItems {
        labels,
        chosen,
        choices,
    }
}

/// The most characters of a camera's name a label keeps.
pub const LABEL_CHARS: usize = 64;

/// The label of each of `entries`, in order: its name cut to
/// [`LABEL_CHARS`] characters on a character boundary, `unnamed` where
/// that draws nothing, then numbered so that no two are equal
/// ([`numbered_labels`]).
fn listed_labels(entries: &[CameraEntry], unnamed: &str) -> Vec<String> {
    let names = entries
        .iter()
        .map(|entry| shown_name(entry.name.chars().take(LABEL_CHARS).collect(), unnamed))
        .collect();
    numbered_labels(names)
}

/// Labels for `names` in order: each as it is, and a name that occurs
/// again labelled " (2)", " (3)" … (the first keeps the bare name); where
/// that label equals one already given, the counter goes on up until it
/// does not. No two labels are equal.
fn numbered_labels(names: Vec<String>) -> Vec<String> {
    let mut labels: Vec<String> = Vec::with_capacity(names.len());
    for (at, name) in names.iter().enumerate() {
        // ponytail: quadratic in the number of cameras, which is a handful.
        let mut counter = 1 + names[..at]
            .iter()
            .filter(|earlier| *earlier == name)
            .count();
        let label = loop {
            let label = match counter {
                1 => name.clone(),
                n => format!("{name} ({n})"),
            };
            if !labels.contains(&label) {
                break label;
            }
            counter += 1;
        };
        labels.push(label);
    }
    labels
}

/// `cut` (a camera's name cut as labels are), or `unnamed` when it is
/// [`blank`].
fn shown_name(cut: String, unnamed: &str) -> String {
    if blank(&cut) { unnamed.to_owned() } else { cut }
}

/// Whether a camera's name, cut as labels are, draws nothing: empty, or
/// only whitespace and control characters (the select draws a control
/// character as a space). Format characters and other characters that
/// draw nothing without being whitespace (U+200B, U+FEFF, U+00AD, U+3164,
/// U+2800, a lone combining mark) are not examined: a name of only those
/// keeps its own label.
fn blank(cut: &str) -> bool {
    cut.chars().all(|c| c.is_whitespace() || c.is_control())
}

/// What choosing item `index` of `items` stores; `None` for an index the
/// items do not hold.
pub fn choice_at(index: usize, items: &CameraItems) -> Option<CameraChoice> {
    items.choices.get(index).cloned()
}

/// What the user closed: the row and the app its strip names.
///
/// A close lasts one occurrence and never removes the state: the badge and
/// tone stay, and the strip is back once the row or the app changes, so
/// the next time that application uses the normal camera it is said again.
/// OverSight's "Allow (once)" silences one activation and only "Allow
/// (always)" stores a rule (`Application/Application/AVMonitor.m`);
/// Chromium's screen-capture bar's "Hide" minimises the bar while the
/// capture goes on
/// (`chrome/browser/ui/views/screen_capture_notification_ui_views.cc`).
///
/// The app is the one the strip's [`Message`] names: the normal camera's
/// app for [`Row::NormalCameraInUse`], none for [`Row::OtherFeeder`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Dismissed(Option<(Row, Option<AppName>)>);

impl Dismissed {
    /// The user closed the strip of `view`. No effect for a view without a
    /// strip, or whose strip cannot be closed ([`strip_can_close`]).
    pub fn close(&mut self, view: &StateView) {
        if strip_can_close(view.row) && view.strip().is_some() {
            self.0 = Some(Dismissed::key(view));
        }
    }

    /// Forgets the dismissal once `view`'s row or its strip's app differs
    /// from the one closed. Called on every pass with the view shown, so
    /// a row that goes away and comes back shows its strip again.
    pub fn update(&mut self, view: &StateView) {
        if self.0.as_ref() != Some(&Dismissed::key(view)) {
            self.0 = None;
        }
    }

    /// Whether `view`'s strip is shown: it has one, and it was not closed
    /// for this row and app.
    pub fn strip_shown(&self, view: &StateView) -> bool {
        view.strip().is_some() && self.0.as_ref() != Some(&Dismissed::key(view))
    }

    fn key(view: &StateView) -> (Row, Option<AppName>) {
        (view.row, view.strip().and_then(Message::app).cloned())
    }
}

/// A view of every row, with and without app names, for the tests that
/// format every message (`i18n`, `theme::fonts`).
#[cfg(test)]
pub(crate) fn one_view_per_row() -> Vec<StateView> {
    tests::one_view_per_row()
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
    /// The loop ended, or its output thread has handed nothing to the
    /// transport (no frame, and no frame sent again) for longer than
    /// [`STALE_AFTER`] under a picture state: the window shows neither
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

/// How long the window must have seen one unbroken run of sends the driver
/// refused for want of room ([`RefusedClock`]) before it says that nothing
/// reaches the Garim Camera ([`Facts::refused_long`]). The same two seconds
/// as the macOS driver's own judgement of "nothing removed" (`garim-vcam`'s
/// `taken` module), which follows rosylilly/ugoe's virtual camera: it counts
/// 2 s (`CONSUMER_TIMEOUT`) from the last frame taken before it tells its
/// user that no app takes the camera, judging over that long because a
/// slower receiver skips frames and a shorter notice would flicker.
/// CarGuo's iOS-Simulator-Camera-Extend also gives a sink 2 s without an
/// acknowledgement; Unity Capture's receiver gives a sender 1 s; OBS's
/// macOS camera does not look at a full queue at all. Garim's clock starts
/// at the first refusal the window sees, later than the driver's judge, so
/// that with a counted reader the driver's "another feeder" judgement comes
/// first.
pub const REFUSED_AFTER: Duration = Duration::from_secs(2);

/// When the window first saw the current run of refused sends
/// ([`Status::refused_runs`], [`Status::refused_in_run`]) and when it last
/// saw that run grow. Fed on every pass, drawn or not; holds the time it is
/// given and reads no clock. Meant as one clock per
/// [`crate::pipeline::Pipeline`]. It starts again only when the counts say
/// that a new run began: `refused_runs` changed (a run ended and another
/// began between two passes, whatever its length now) or `refused_in_run`
/// went down. A gap between passes does not start it again, since the counts
/// prove the run unbroken across it.
#[derive(Clone, Copy, Debug, Default)]
pub struct RefusedClock {
    run: Option<RefusedRun>,
}

/// The counts last seen, when the run was first seen and when it last grew.
#[derive(Clone, Copy, Debug)]
struct RefusedRun {
    runs: u64,
    in_run: u64,
    first_seen: Instant,
    last_grew: Instant,
}

impl RefusedClock {
    /// Records the counts as seen at `now` and returns
    /// [`Facts::refused_long`]: a run is under way, it was first seen more
    /// than [`REFUSED_AFTER`] ago, and it grew within [`STALE_AFTER`] (a run
    /// that stopped growing is a loop that stopped sending, not a driver
    /// that refuses). A `now` earlier than the instant the run last grew (or
    /// began) counts as that instant, so neither instant kept moves back.
    pub fn seen(&mut self, refused_runs: u64, refused_in_run: u64, now: Instant) -> bool {
        // Neither instant kept ever moves back.
        let now = self.run.map_or(now, |run| now.max(run.last_grew));
        let run = match self.run {
            Some(run) if run.runs == refused_runs && refused_in_run >= run.in_run => RefusedRun {
                in_run: refused_in_run,
                last_grew: if refused_in_run > run.in_run {
                    now
                } else {
                    run.last_grew
                },
                ..run
            },
            _ => RefusedRun {
                runs: refused_runs,
                in_run: refused_in_run,
                first_seen: now,
                last_grew: now,
            },
        };
        self.run = Some(run);
        refused_in_run > 0
            && now.saturating_duration_since(run.first_seen) > REFUSED_AFTER
            && now.saturating_duration_since(run.last_grew) <= STALE_AFTER
    }
}

/// How long the picture must have stood or been blurred under the mask
/// style, with gaps shorter than [`MASK_NOTE_HIDE_DELAY`] merged, before
/// [`Row::FaceCovered`] carries its strip. A 0.3 s still is ordinary under
/// this style and must not raise a strip. AndroidX's
/// `ContentLoadingProgressBar` waits 500 ms (`MIN_DELAY`) before it shows,
/// for an action the user started; for a status Garim waits the 1 s that
/// [`STALE_AFTER`] also uses (Nielsen's one-second limit).
pub const MASK_NOTE_SHOW_DELAY: Duration = Duration::from_secs(1);

/// How long the strip of [`Row::FaceCovered`] stays, with its last text,
/// after the picture last stood or was blurred; a picture that stands or
/// is blurred again within it cancels the hide. It bridges one-frame
/// breaks inside a long episode, which the window, sampling the picture
/// every 33 ms, sees or misses by chance; and it bounds how long a
/// sentence about the picture may be stale. Jitsi Meet's connection
/// indicator hides on a timer a relapse cancels, after 5 s; Garim takes
/// 1 s because the sentence describes the current picture. The episode
/// ends at the instant the strip is hidden: a gap in the condition of this
/// long or longer ends it, so a picture that stands or is blurred again at
/// that instant or later starts a new episode with its own show delay.
pub const MASK_NOTE_HIDE_DELAY: Duration = Duration::from_secs(1);

/// How long the time a face was shown without its mask is remembered
/// between two showings: a showing that begins within it adds to the time
/// already counted, and one that begins after it starts from nothing. So a
/// face that shows in runs shorter than [`MASK_NOTE_SHOW_DELAY`], a second
/// or more apart, is said once the runs add up to that delay.
///
/// The sum is an integrator, as in Kenneth Kuhn's `debounce.c`
/// (kennethkuhn.com/electronics/debounce.c), which counts true samples up
/// and false ones down, and as in Google Analytics 4's engagement time,
/// which adds separate stretches in focus and starts over after a silence
/// (support.google.com/analytics/answer/11109416, answer/9191807). Garim
/// starts over after a silence, as GA4 does, and does not count down: with
/// a decay, runs that fill a tenth of the time never reach the limit, and
/// a decay rate would be a number with no source. Pauses shorter than
/// [`MASK_NOTE_HIDE_DELAY`] are counted, as the episode's merge rule
/// counts them.
///
/// Ten seconds: RFC 2558 declares a failure after 2.5 s of a defect and
/// clears it only after 10 s without it, the one numeric source found for
/// a clear time of this kind. A measurement over sixty paced replays of
/// ten ordinary clips found no bare run shorter than a second, so it gave
/// nothing to move the figure by.
pub(crate) const MASK_NOTE_MEMORY: Duration = Duration::from_secs(10);

/// When the strip of [`Row::FaceCovered`] shows, from the picture's facts
/// on each pass. Fed the time; reads no clock. One clock per loop and per
/// picture: the window replaces it when the loop changes and when its
/// picture is cleared.
#[derive(Clone, Debug, Default)]
pub struct MaskNoteClock {
    episode: Option<MaskEpisode>,
    bare: Bare,
}

/// The time a face was shown without its mask, summed over showings less
/// than [`MASK_NOTE_MEMORY`] apart. The sum stops at
/// [`MASK_NOTE_SHOW_DELAY`], which is all it is compared with.
#[derive(Clone, Copy, Debug, Default)]
struct Bare {
    total: Duration,
    last: Option<Instant>,
}

impl Bare {
    /// A pass whose picture holds such a face, at `now`. A `now` earlier
    /// than the last showing counts as that showing.
    fn seen(&mut self, now: Instant) {
        let now = self.last.map_or(now, |last| now.max(last));
        match self.last.map(|last| now.saturating_duration_since(last)) {
            Some(pause) if pause < MASK_NOTE_HIDE_DELAY => {
                self.total = (self.total + pause).min(MASK_NOTE_SHOW_DELAY);
            }
            Some(pause) if pause < MASK_NOTE_MEMORY => {}
            _ => self.total = Duration::ZERO,
        }
        self.last = Some(now);
    }

    /// Whether the sentence is due at `now` by the memory alone: a second
    /// in all, and such a face seen less than the hide delay ago.
    fn due(&self, now: Instant) -> bool {
        self.total >= MASK_NOTE_SHOW_DELAY
            && self
                .last
                .is_some_and(|last| now.saturating_duration_since(last) < MASK_NOTE_HIDE_DELAY)
    }
}

/// One episode of the condition: when it began, when it last held, and
/// what it said then.
#[derive(Clone, Copy, Debug)]
struct MaskEpisode {
    start: Instant,
    last_true: Instant,
    note: MaskNote,
}

impl MaskNoteClock {
    /// Records what the picture drawn at `now` under `row` says (`None`:
    /// it neither stands nor is blurred) and returns the note to show: the
    /// latest condition's, once the condition, gaps shorter than
    /// [`MASK_NOTE_HIDE_DELAY`] merged, has held for
    /// [`MASK_NOTE_SHOW_DELAY`], and until [`MASK_NOTE_HIDE_DELAY`] after
    /// it last held. A condition that returns [`MASK_NOTE_HIDE_DELAY`] or
    /// more after it last held starts a new episode. Any row but [`Row::FaceCovered`] clears the clock and
    /// shows none. A `now` earlier than an instant already seen counts as
    /// that instant.
    ///
    /// Beside the episode, the clock sums the time a face was shown without
    /// its mask (`MASK_NOTE_MEMORY`): once that is a second, each further
    /// showing says [`MaskNote::Unmasked`] at once and keeps it for
    /// [`MASK_NOTE_HIDE_DELAY`], over whatever follows, where the episode
    /// gives no note. A note the episode gives is never replaced. Stated
    /// limits: a showing of a single pass has no length and adds nothing,
    /// so single bare frames a second or more apart never make up the sum;
    /// with the sum reached, such showings each say the sentence for the
    /// hide delay, so the strip can come and go with them; and a row other
    /// than the face-covered one between two showings (a face lost past its
    /// grace) forgets the sum.
    pub fn seen(
        &mut self,
        row: Row,
        condition: Option<MaskNote>,
        now: Instant,
    ) -> Option<MaskNote> {
        if row != Row::FaceCovered {
            self.episode = None;
            self.bare = Bare::default();
            return None;
        }
        if let Some(note) = condition {
            match &mut self.episode {
                Some(episode)
                    if now.saturating_duration_since(episode.last_true) < MASK_NOTE_HIDE_DELAY =>
                {
                    episode.last_true = now;
                    episode.note = note;
                }
                _ => {
                    self.episode = Some(MaskEpisode {
                        start: now,
                        last_true: now,
                        note,
                    });
                }
            }
        }
        if condition == Some(MaskNote::Unmasked) {
            self.bare.seen(now);
        }
        // Counted to the last time the condition held, not to `now`: an
        // episode that ended before the delay ran out raises no strip in
        // the gap after it.
        let note = self.episode.and_then(|episode| {
            let lasted =
                episode.last_true.saturating_duration_since(episode.start) >= MASK_NOTE_SHOW_DELAY;
            let fresh = now.saturating_duration_since(episode.last_true) < MASK_NOTE_HIDE_DELAY;
            (lasted && fresh).then_some(episode.note)
        });
        note.or_else(|| self.bare.due(now).then_some(MaskNote::Unmasked))
    }
}

/// When the background note shows, from the condition on each pass
/// ([`background_condition`]). Fed the time; reads no clock. It has no show
/// delay, since [`Status::background_waiting`] already waits its bound and
/// a closed effect is said at once; it keeps the last note for
/// [`MASK_NOTE_HIDE_DELAY`] after the condition last held, so one frame with
/// a matte does not flash the strip off and on.
#[derive(Clone, Debug, Default)]
pub(crate) struct BackgroundNoteClock {
    last: Option<(Instant, BackgroundNote)>,
}

impl BackgroundNoteClock {
    /// Records the condition at `now` and returns the note to show: a
    /// condition that holds is shown at once; with none, the last note is
    /// shown until [`MASK_NOTE_HIDE_DELAY`] after it last held, then the
    /// clock is cleared. A `now` earlier than the instant stored counts as
    /// that instant.
    pub(crate) fn seen(
        &mut self,
        condition: Option<BackgroundNote>,
        now: Instant,
    ) -> Option<BackgroundNote> {
        if let Some(note) = condition {
            let at = self.last.map_or(now, |(last, _)| now.max(last));
            self.last = Some((at, note));
            return Some(note);
        }
        let (last, note) = self.last?;
        if now.saturating_duration_since(last) < MASK_NOTE_HIDE_DELAY {
            return Some(note);
        }
        self.last = None;
        None
    }

    /// Drops the note: the next pass shows one only if its condition holds.
    pub(crate) fn clear(&mut self) {
        self.last = None;
    }
}

/// Since when a condition has held without a break. Fed the time; reads no
/// clock. Not bound to a row or a loop: the tray is the app's, not a loop's.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HeldClock {
    since: Option<Instant>,
    last: Option<Instant>,
}

impl HeldClock {
    /// Whether `condition` has held, as far as the calls can tell, since at
    /// least [`MASK_NOTE_SHOW_DELAY`] before `now`. A call with it false
    /// forgets. A call that comes more than [`MASK_NOTE_SHOW_DELAY`] after
    /// the one before counts as a break (nothing was seen in between: a
    /// window that was not drawn) and starts anew at `now`. A `now` earlier
    /// than an instant already seen counts as that instant.
    pub(crate) fn seen(&mut self, condition: bool, now: Instant) -> bool {
        let now = self.last.map_or(now, |last| now.max(last));
        let gap = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) > MASK_NOTE_SHOW_DELAY);
        self.last = Some(now);
        if !condition {
            self.since = None;
            return false;
        }
        let since = match self.since {
            Some(since) if !gap => since,
            _ => now,
        };
        self.since = Some(since);
        now.saturating_duration_since(since) >= MASK_NOTE_SHOW_DELAY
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
    use crate::pipeline::{NeutralCounts, Timing};
    use std::collections::HashSet;

    const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    const SOLID: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
    const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    const NOT_COVERING: PolicyOutput = PolicyOutput::NotCovering;
    const COVERED: Option<PolicyOutput> = Some(PolicyOutput::Covered);
    const READERS: [Readers; 3] = [Readers::NoReader, Readers::Reading, Readers::Unknown];

    fn app(name: &str) -> AppName {
        AppName(name.to_owned())
    }

    fn with_app(id: &'static str, name: &str) -> Message {
        Message::with_app(id, &app(name))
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

    /// `facts()` with the picture on screen, and the last composed frame,
    /// under `policy`.
    fn showing(policy: PolicyOutput) -> Facts {
        Facts {
            picture: Some(policy),
            composed: Some(policy),
            ..facts()
        }
    }

    fn view(facts: &Facts) -> StateView {
        window_view(facts, false)
    }

    fn preview(strip: Option<&'static str>) -> Picture {
        Picture::Preview {
            strip: strip.map(Message::plain),
        }
    }

    fn nothing(strip: Option<&'static str>) -> Picture {
        Picture::Nothing {
            strip: strip.map(Message::plain),
        }
    }

    fn plain_view(row: Row, badge: &'static str, tone: Tone, picture: Picture) -> StateView {
        StateView {
            row,
            badge: Message::plain(badge),
            tone,
            picture,
            action: None,
        }
    }

    /// The views of [`one_facts_per_row`]; the i18n and font tests format
    /// them. The last two views are the tray's resting and previewing
    /// readings, built as the tray builds them, not window rows: so their
    /// badges are formatted and measured too.
    pub(super) fn one_view_per_row() -> Vec<StateView> {
        let mut views: Vec<StateView> = one_facts_per_row()
            .iter()
            .map(|(facts, camera_group)| window_view(facts, *camera_group))
            .collect();
        // Each background note on each row that says it, so the files, the
        // pseudo-locale and the fit of strips are checked for its sentence.
        // Added here rather than to `one_facts_per_row`, whose sweeps pin
        // the mask notes' strips on the face-covered row.
        for (_, input) in background_rows() {
            for (note, _) in BACKGROUND_NOTES {
                let with = Facts {
                    background_note: Some(note),
                    ..input.clone()
                };
                views.push(window_view(&with, false));
            }
        }
        // Each own picture's note on the face-covered row, which says all
        // of them, for the same checks.
        for (note, _) in every_own_note() {
            views.push(window_view(&owned(note, facts()), false));
        }
        // The sentence that this copy cannot update itself, on its two
        // rows, for the same checks.
        let nobody = showing(PolicyOutput::NoPerson);
        for input in [facts(), nobody] {
            views.push(window_view(
                &cannot_update(reader_less(input.clone())),
                false,
            ));
            // And the one that an announced update was not installed.
            views.push(window_view(&not_installed(reader_less(input)), false));
        }
        // The two sentences said while a setting is replaced and the tray
        // is not confirmed, on their rows, for the same checks.
        views.push(window_view(&replaced(facts(), true, false, true), false));
        views.push(window_view(
            &replaced(showing(BLUR), false, true, true),
            false,
        ));
        for row in [Row::Resting, Row::Previewing] {
            views.push(StateView {
                row,
                badge: badge_for(row, &facts()),
                tone: tone_for(row),
                picture: Picture::Nothing { strip: None },
                action: None,
            });
        }
        views
    }

    /// Facts that reach every row, with and without app names, each with
    /// whether Settings' camera group is shown; a face-covered picture also
    /// with each mask note, so every strip is reached.
    fn one_facts_per_row() -> Vec<(Facts, bool)> {
        let mut views = Vec::new();
        for name in [None, Some(app("Zoom"))] {
            let base = Facts {
                garim_camera_app: name.clone(),
                normal_camera_app: name.clone(),
                ..facts()
            };
            let mut all = vec![
                base.clone(),
                Facts {
                    published: Some(AS_IS),
                    ..base.clone()
                },
                Facts {
                    published: Some(AS_IS),
                    liveness: Liveness::Stopped,
                    ..base.clone()
                },
                Facts {
                    picture: None,
                    composed: Some(AS_IS),
                    ..base.clone()
                },
                Facts {
                    published: Some(NOT_COVERING),
                    ..base.clone()
                },
                Facts {
                    published: Some(NOT_COVERING),
                    liveness: Liveness::Stopped,
                    ..base.clone()
                },
                Facts {
                    picture: Some(NOT_COVERING),
                    composed: Some(NOT_COVERING),
                    readers: Readers::NoReader,
                    ..base.clone()
                },
                Facts {
                    normal_camera_in_use: true,
                    ..base.clone()
                },
                Facts {
                    capture_error: Some(CaptureErrorKind::Permission),
                    ..base.clone()
                },
                Facts {
                    capture_error: Some(CaptureErrorKind::Permission),
                    access: Some(Access::Pending),
                    ..base.clone()
                },
                Facts {
                    liveness: Liveness::Stopped,
                    ..base.clone()
                },
                Facts {
                    liveness: Liveness::Stopped,
                    stopped_on_detector: true,
                    ..base.clone()
                },
                Facts {
                    liveness: Liveness::NotStarted,
                    ..base.clone()
                },
                Facts {
                    session: SessionState::DriverAbsent,
                    ..base.clone()
                },
                Facts {
                    session: SessionState::NotFeeding,
                    transport_start_failed: true,
                    ..base.clone()
                },
                Facts {
                    session: SessionState::NotOwner,
                    ..base.clone()
                },
                Facts {
                    inference_failed: true,
                    ..base.clone()
                },
                Facts {
                    readers: Readers::NoReader,
                    ..base.clone()
                },
                // A failed start under the stopped row and under the last
                // bare frame sent: with the recovery facts below, each row
                // that offers 다시 시도 is swept with its label.
                Facts {
                    start_failed: true,
                    ..no_loop(&base)
                },
                Facts {
                    published: Some(AS_IS),
                    start_failed: true,
                    ..no_loop(&base)
                },
                stopping(&base, CameraEnd::Awaited),
                stopping(&base, CameraEnd::Overdue),
            ];
            for policy in [AS_IS, BLUR, SOLID, FREEZE, PolicyOutput::NoPerson] {
                all.push(Facts {
                    picture: Some(policy),
                    ..base.clone()
                });
            }
            all.push(Facts {
                picture: Some(PolicyOutput::Neutral),
                ..base.clone()
            });
            for note in MASK_NOTES {
                all.push(Facts {
                    mask_note: Some(note),
                    ..base.clone()
                });
            }
            // A covered picture nobody reads, with the guide's sentence, so
            // every sweep of the views measures and formats it too.
            all.push(Facts {
                readers: Readers::NoReader,
                guide: true,
                ..base.clone()
            });
            all.extend(recovery_facts(&base));
            views.extend(all.into_iter().map(|facts| (facts, false)));
            // The camera-format row with the camera group shown offers
            // 카메라 선택.
            let format = names_of(&base, failed_start(StartFailure::CameraFormat));
            views.push((format, true));
        }
        views
    }

    /// `facts` with `base`'s application names.
    fn names_of(base: &Facts, facts: Facts) -> Facts {
        Facts {
            garim_camera_app: base.garim_camera_app.clone(),
            normal_camera_app: base.normal_camera_app.clone(),
            ..facts
        }
    }

    /// `base` as the window builds it from a loop being stopped (shown
    /// liveness `Stopped`, no picture, no loop that exists or starts), its
    /// camera's end `end`.
    fn stopping(base: &Facts, end: CameraEnd) -> Facts {
        Facts {
            liveness: Liveness::Stopped,
            picture: None,
            loop_exists_or_starting: false,
            camera_end: end,
            ..base.clone()
        }
    }

    /// `base` with no loop and so no picture.
    fn no_loop(base: &Facts) -> Facts {
        Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            ..base.clone()
        }
    }

    /// No loop after a start that failed as `failure` says.
    fn failed_start(failure: StartFailure) -> Facts {
        Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            start_failed: true,
            start_failure: Some(failure),
            ..facts()
        }
    }

    /// A live loop sending the neutral frame on a busy or missing camera.
    fn camera_unavailable() -> Facts {
        Facts {
            camera_unavailable: true,
            ..showing(PolicyOutput::Neutral)
        }
    }

    /// A live loop sending the neutral frame on a camera that gives no
    /// usable picture.
    fn camera_silent() -> Facts {
        Facts {
            camera_silent: true,
            ..camera_unavailable()
        }
    }

    const FAILURES: [StartFailure; 5] = [
        StartFailure::NoCamera,
        StartFailure::CameraUnavailable,
        StartFailure::CameraFormat,
        StartFailure::Detector,
        StartFailure::CaptureProcess,
    ];

    /// Facts that reach each recovery row, on `base`'s names: the five
    /// failed starts (the capture process's on the stopped row), a live
    /// loop on an unavailable camera and on one that gives no usable
    /// picture, and the chosen camera not found, after a failed start and
    /// under a live loop.
    fn recovery_facts(base: &Facts) -> Vec<Facts> {
        let names = |facts: Facts| names_of(base, facts);
        let mut all: Vec<Facts> = FAILURES.map(failed_start).into_iter().map(names).collect();
        all.push(names(camera_unavailable()));
        all.push(names(camera_silent()));
        all.push(names(chosen_absent_start()));
        all.push(names(chosen_absent_live()));
        all
    }

    /// No loop after a start on the chosen camera that was not found.
    fn chosen_absent_start() -> Facts {
        Facts {
            chosen_camera_not_found: true,
            ..failed_start(StartFailure::CameraUnavailable)
        }
    }

    /// A live loop sending the neutral frame while its chosen camera stands
    /// not found.
    fn chosen_absent_live() -> Facts {
        Facts {
            chosen_camera_not_found: true,
            ..camera_unavailable()
        }
    }

    // One view per row.

    #[test]
    fn face_covered_shows_green_badge_with_app_name() {
        let expected = StateView {
            row: Row::FaceCovered,
            badge: with_app("state-badge-face-covered-with-app", "Zoom"),
            tone: Tone::Positive,
            picture: preview(None),
            action: None,
        };
        assert_eq!(view(&facts()), expected);
    }

    #[test]
    fn holding_reads_as_face_covered() {
        let held = view(&showing(PolicyOutput::Holding));
        assert_eq!(held, view(&facts()));
    }

    /// The window says what its own picture is whether or not anything
    /// reads Garim Camera; with no reader no application is named.
    #[test]
    fn a_reader_less_covered_picture_reads_face_covered_in_green() {
        let input = Facts {
            readers: Readers::NoReader,
            ..facts()
        };
        assert!(input.garim_camera_app.is_some() && !input.reader_lately);
        let expected = plain_view(
            Row::FaceCovered,
            "state-badge-face-covered",
            Tone::Positive,
            preview(None),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn setup_needed_permission_shows_panel_and_action() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            ..showing(PolicyOutput::Neutral)
        };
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
        let input = Facts {
            readers: Readers::NoReader,
            normal_camera_in_use: true,
            normal_camera_app: Some(app("Teams")),
            ..facts()
        };
        let expected = StateView {
            row: Row::NormalCameraInUse,
            badge: with_app("state-badge-normal-camera-with-app", "Teams"),
            tone: Tone::Warning,
            picture: Picture::Preview {
                strip: Some(with_app("state-strip-normal-camera", "Teams")),
            },
            action: Some(Action::HowToSwitch),
        };
        assert_eq!(view(&input), expected);
        assert_eq!(Action::HowToSwitch.label_id(), "state-action-how-to-switch");
    }

    #[test]
    fn normal_camera_in_use_without_name_keeps_badge_and_action() {
        let input = Facts {
            readers: Readers::NoReader,
            normal_camera_in_use: true,
            ..facts()
        };
        let expected = StateView {
            action: Some(Action::HowToSwitch),
            ..plain_view(
                Row::NormalCameraInUse,
                "state-badge-normal-camera",
                Tone::Warning,
                preview(None),
            )
        };
        assert_eq!(view(&input), expected);
    }

    fn face_not_found(row: Row, tone: Tone, strip: &'static str) -> StateView {
        StateView {
            row,
            badge: with_app("state-badge-looking-for-face-with-app", "Zoom"),
            tone,
            picture: preview(Some(strip)),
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
        assert_eq!(view(&showing(BLUR)), expected);
    }

    #[test]
    fn face_not_found_solid_cover_strip() {
        let expected = face_not_found(
            Row::FaceNotFoundSolid,
            Tone::Neutral,
            "state-strip-face-lost-solid",
        );
        assert_eq!(view(&showing(SOLID)), expected);
    }

    /// A notice, as the blur's and the black cover's: neutral, the live picture,
    /// no close.
    #[test]
    fn face_not_found_freeze_strip() {
        let expected = face_not_found(
            Row::FaceNotFoundFrozen,
            Tone::Neutral,
            "state-strip-face-lost-frozen",
        );
        assert_eq!(view(&showing(FREEZE)), expected);
        assert!(!strip_can_close(Row::FaceNotFoundFrozen));
    }

    #[test]
    fn show_as_is_sent_to_a_reader_warns_over_the_live_picture() {
        let input = Facts {
            published: Some(AS_IS),
            ..showing(AS_IS)
        };
        let expected = face_not_found(
            Row::BareFaceSent,
            Tone::Warning,
            "state-strip-face-lost-as-is",
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn show_as_is_last_sent_by_a_stopped_loop_warns_without_a_picture() {
        let input = Facts {
            liveness: Liveness::Stopped,
            published: Some(AS_IS),
            ..facts()
        };
        let expected = plain_view(
            Row::BareFaceLastSent,
            "state-badge-stopped",
            Tone::Warning,
            nothing(Some("state-strip-as-is-last-sent")),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn show_as_is_in_the_preview_with_no_reader_is_warned() {
        let input = Facts {
            readers: Readers::NoReader,
            ..showing(AS_IS)
        };
        let expected = plain_view(
            Row::BareFaceShownHere,
            "state-badge-looking-for-face",
            Tone::Warning,
            preview(Some("state-strip-as-is-not-sent")),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn composed_as_is_with_no_picture_warns_without_a_picture() {
        let input = Facts {
            picture: None,
            composed: Some(AS_IS),
            ..facts()
        };
        let expected = plain_view(
            Row::BareFaceShownHere,
            "state-badge-looking-for-face",
            Tone::Warning,
            nothing(Some("state-strip-as-is-not-sent")),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn stopped_shows_a_yellow_badge_and_no_picture() {
        let input = Facts {
            liveness: Liveness::Stopped,
            ..facts()
        };
        let expected = plain_view(
            Row::Stopped,
            "state-badge-stopped",
            Tone::Warning,
            nothing(Some("state-strip-stopped")),
        );
        assert_eq!(view(&input), expected);
    }

    /// Only the strip changes: the row, its badge, tone and action are the
    /// stopped row's.
    #[test]
    fn the_stopped_row_names_the_detector_when_it_stopped_the_loop() {
        let stopped = Facts {
            liveness: Liveness::Stopped,
            ..facts()
        };
        let on_detector = Facts {
            stopped_on_detector: true,
            ..stopped.clone()
        };
        let expected = StateView {
            picture: nothing(Some("state-strip-stopped-cannot-cover")),
            ..view(&stopped)
        };
        assert_eq!(view(&on_detector), expected);
        assert_eq!(expected.row, Row::Stopped);
    }

    #[test]
    fn the_stopped_row_keeps_its_strip_for_other_ends() {
        let stopped = Facts {
            liveness: Liveness::Stopped,
            ..facts()
        };
        assert_eq!(view(&stopped).picture, nothing(Some("state-strip-stopped")));
        // A detector that fails a start is not this: that start opened no
        // camera, and the facts say so elsewhere.
        let failed_start = Facts {
            start_failed: true,
            start_failure: Some(StartFailure::Detector),
            ..stopped
        };
        let named = nothing(Some("state-strip-stopped-cannot-cover"));
        assert_ne!(view(&failed_start).picture, named);
    }

    /// Only the strip changes: the row, its badge, tone and 다시 시도 are a
    /// failed start's that has no row of its own.
    #[test]
    fn the_stopped_row_says_when_garim_could_not_get_ready_to_open_the_camera() {
        let plain_failure = Facts {
            start_failed: true,
            ..no_loop(&facts())
        };
        let expected = StateView {
            picture: nothing(Some("state-strip-stopped-not-started")),
            ..view(&plain_failure)
        };
        assert_eq!(view(&failed_start(StartFailure::CaptureProcess)), expected);
        assert_eq!(expected.row, Row::Stopped);
        assert_eq!(expected.action, Some(Action::TryAgain));
    }

    /// The sentence says "Try again", so it stands only where the button
    /// does: a failed start with no live loop.
    #[test]
    fn the_not_started_strip_never_stands_without_its_button() {
        let live = Facts {
            liveness: Liveness::Live,
            start_failed: true,
            start_failure: Some(StartFailure::CaptureProcess),
            ..facts()
        };
        let not_failed = Facts {
            liveness: Liveness::Stopped,
            start_failed: false,
            start_failure: Some(StartFailure::CaptureProcess),
            ..facts()
        };
        for input in [live, not_failed] {
            let shown = view(&input);
            assert_eq!(shown.row, Row::Stopped, "{input:?}");
            assert_eq!(
                shown.picture,
                nothing(Some("state-strip-stopped")),
                "{input:?}"
            );
            assert_eq!(shown.action, None, "{input:?}");
        }
    }

    /// A loop that stopped is not live either: the sentence and its button
    /// stand together there too, not only before any loop was started.
    #[test]
    fn the_not_started_strip_stands_on_a_stopped_loop_after_a_failed_start() {
        let stopped = Facts {
            liveness: Liveness::Stopped,
            ..failed_start(StartFailure::CaptureProcess)
        };
        let shown = view(&stopped);
        assert_eq!(shown.row, Row::Stopped);
        let named = nothing(Some("state-strip-stopped-not-started"));
        assert_eq!(shown.picture, named);
        assert_eq!(shown.action, Some(Action::TryAgain));
    }

    /// The keeper's facts cannot set both; facts made by hand that do keep
    /// the detector's sentence.
    #[test]
    fn the_detector_s_strip_wins_over_the_not_started_one() {
        let both = Facts {
            stopped_on_detector: true,
            ..failed_start(StartFailure::CaptureProcess)
        };
        let shown = view(&both);
        assert_eq!(shown.row, Row::Stopped);
        let named = nothing(Some("state-strip-stopped-cannot-cover"));
        assert_eq!(shown.picture, named);
    }

    /// What the app may still be showing matters more than why the start
    /// failed: the bare last frame's row and sentence stand, with 다시 시도.
    #[test]
    fn a_bare_last_frame_outranks_the_not_started_strip() {
        let input = Facts {
            published: Some(AS_IS),
            ..failed_start(StartFailure::CaptureProcess)
        };
        assert_eq!(input.readers, Readers::Reading);
        let shown = view(&input);
        assert_eq!(shown.row, Row::BareFaceLastSent);
        let warning = nothing(Some("state-strip-as-is-last-sent"));
        assert_eq!(shown.picture, warning);
        assert_eq!(shown.action, Some(Action::TryAgain));
    }

    #[test]
    fn starting_shows_a_grey_badge_and_no_picture() {
        let input = Facts {
            liveness: Liveness::NotStarted,
            ..facts()
        };
        let expected = plain_view(
            Row::Starting,
            "state-badge-preparing",
            Tone::Neutral,
            nothing(None),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn a_missing_garim_camera_is_setup_needed() {
        let input = Facts {
            session: SessionState::DriverAbsent,
            ..facts()
        };
        let expected = plain_view(
            Row::GarimCameraMissing,
            "state-badge-setup-needed",
            Tone::Warning,
            preview(None),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn another_feeder_shows_its_strip() {
        let input = Facts {
            session: SessionState::NotOwner,
            ..facts()
        };
        let expected = plain_view(
            Row::OtherFeeder,
            "state-badge-other-feeder",
            Tone::Warning,
            preview(Some("state-strip-other-feeder")),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn inference_unavailable_says_it_cannot_cover() {
        let input = Facts {
            inference_failed: true,
            ..showing(PolicyOutput::Neutral)
        };
        let expected = plain_view(
            Row::InferenceUnavailable,
            "state-badge-cannot-cover",
            Tone::Warning,
            preview(Some("state-strip-cannot-cover")),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn nobody_in_the_picture_shows_a_grey_badge_with_app_name() {
        let expected = StateView {
            row: Row::NoPerson,
            badge: with_app("state-badge-no-person-with-app", "Zoom"),
            tone: Tone::Neutral,
            picture: preview(None),
            action: None,
        };
        assert_eq!(view(&showing(PolicyOutput::NoPerson)), expected);
    }

    #[test]
    fn a_neutral_picture_is_preparing_with_app_name() {
        let expected = StateView {
            row: Row::Preparing,
            badge: with_app("state-badge-preparing-with-app", "Zoom"),
            tone: Tone::Neutral,
            picture: preview(None),
            action: None,
        };
        assert_eq!(view(&showing(PolicyOutput::Neutral)), expected);
        let nothing_yet = Facts {
            picture: None,
            composed: None,
            ..facts()
        };
        assert_eq!(view(&nothing_yet), expected);
    }

    // App names.

    #[test]
    fn face_not_found_without_app_name_uses_nameless_badge() {
        let input = Facts {
            garim_camera_app: None,
            ..showing(BLUR)
        };
        assert_eq!(
            view(&input).badge,
            Message::plain("state-badge-looking-for-face")
        );
    }

    #[test]
    fn face_covered_without_app_name_uses_nameless_badge() {
        let input = Facts {
            garim_camera_app: None,
            ..facts()
        };
        assert_eq!(
            view(&input).badge,
            Message::plain("state-badge-face-covered")
        );
    }

    /// A known count of none, and none the keeper waits for: no badge names
    /// the application that read Garim Camera, over every facts table with
    /// the names set.
    #[test]
    fn no_badge_names_an_application_when_the_count_is_zero() {
        let mut seen = 0_u64;
        let tables = every_facts().chain(recovery_sweep());
        for input in tables.filter(|f| f.readers == Readers::NoReader && !f.reader_lately) {
            let input = Facts {
                garim_camera_app: Some(app("Zoom")),
                ..input
            };
            // The normal camera's own application ("Teams" in the tables)
            // is another matter: it is in use whatever Garim Camera's count.
            assert_ne!(view(&input).badge.app(), Some(&app("Zoom")), "{input:?}");
            seen += 1;
        }
        assert!(seen > 0);
    }

    /// Another program feeds Garim Camera and nothing reads it: no reader
    /// holds that program's frames, so the window says what its own picture
    /// is, and the tray says previewing.
    #[test]
    fn another_feeder_without_a_reader_reads_the_pictures_row_and_the_tray_previews() {
        let input = Facts {
            session: SessionState::NotOwner,
            readers: Readers::NoReader,
            reader_lately: false,
            ..facts()
        };
        assert_eq!(input.picture, COVERED);
        assert_eq!(window_row(&input), Row::FaceCovered);
        for wanted in [false, true] {
            let shown = tray::tray_view(&input, wanted, None);
            assert_eq!(shown.glyph, tray::Glyph::HollowMask, "{wanted}");
            assert_eq!(shown.sentence, Message::plain("state-badge-previewing"));
        }
    }

    #[test]
    fn normal_camera_badge_does_not_take_the_garim_camera_app() {
        let input = Facts {
            normal_camera_in_use: true,
            ..facts()
        };
        assert!(input.garim_camera_app.is_some());
        assert_eq!(
            view(&input).badge,
            Message::plain("state-badge-normal-camera")
        );
    }

    // The bare-face rows.

    #[test]
    fn published_as_is_with_a_reader_warns_whatever_was_composed() {
        for composed in [None, COVERED, Some(BLUR), Some(PolicyOutput::Neutral)] {
            let input = Facts {
                picture: composed,
                composed,
                published: Some(AS_IS),
                ..facts()
            };
            assert_eq!(window_row(&input), Row::BareFaceSent, "{composed:?}");
            assert!(view(&input).bare_output_warning().is_some());
        }
    }

    #[test]
    fn a_stopped_loop_whose_last_published_frame_was_as_is_still_warns_while_a_reader_may_hold_it()
    {
        for readers in [Readers::Reading, Readers::Unknown] {
            let input = Facts {
                liveness: Liveness::Stopped,
                picture: None,
                published: Some(AS_IS),
                readers,
                ..facts()
            };
            let shown = view(&input);
            assert_eq!(shown.row, Row::BareFaceLastSent, "{readers:?}");
            assert_eq!(
                shown.bare_output_warning(),
                Some(&Message::plain("state-strip-as-is-last-sent"))
            );
        }
    }

    #[test]
    fn known_zero_readers_end_the_sent_warning() {
        let input = Facts {
            liveness: Liveness::Stopped,
            published: Some(AS_IS),
            readers: Readers::NoReader,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::Stopped);
        assert_eq!(view(&input).bare_output_warning(), None);
    }

    // The not-covering rows: covering switched off by the user.

    #[test]
    fn a_not_covering_frame_published_to_a_reader_is_the_yellow_sent_row() {
        let input = Facts {
            published: Some(NOT_COVERING),
            ..showing(NOT_COVERING)
        };
        let expected = StateView {
            row: Row::NotCoveringSent,
            badge: with_app("state-badge-not-covering-with-app", "Zoom"),
            tone: Tone::Warning,
            picture: preview(Some("state-strip-not-covering-sent")),
            action: None,
        };
        assert_eq!(view(&input), expected);
        let nameless = Facts {
            garim_camera_app: None,
            ..input
        };
        assert_eq!(
            view(&nameless).badge,
            Message::plain("state-badge-not-covering")
        );
        assert_eq!(
            view(&nameless).bare_output_warning(),
            Some(&Message::plain("state-strip-not-covering-sent"))
        );
    }

    #[test]
    fn a_not_covering_frame_last_sent_by_a_stopped_loop_is_the_yellow_last_sent_row() {
        for readers in [Readers::Reading, Readers::Unknown] {
            let input = Facts {
                liveness: Liveness::Stopped,
                picture: None,
                published: Some(NOT_COVERING),
                readers,
                ..facts()
            };
            let expected = plain_view(
                Row::NotCoveringLastSent,
                "state-badge-stopped",
                Tone::Warning,
                nothing(Some("state-strip-as-is-last-sent")),
            );
            let shown = view(&input);
            assert_eq!(shown, expected, "{readers:?}");
            assert!(shown.bare_output_warning().is_some(), "{readers:?}");
        }
    }

    #[test]
    fn a_not_covering_picture_shown_here_with_no_reader_is_the_yellow_shown_here_row() {
        let input = Facts {
            readers: Readers::NoReader,
            ..showing(NOT_COVERING)
        };
        let expected = plain_view(
            Row::NotCoveringShownHere,
            "state-badge-not-covering",
            Tone::Warning,
            preview(Some("state-strip-not-covering-not-sent")),
        );
        assert_eq!(view(&input), expected);
        assert!(view(&input).bare_output_warning().is_some());
        assert_eq!(
            row_for_policy(Some(NOT_COVERING)),
            Row::NotCoveringShownHere
        );
        // No picture on screen, the last composed frame not covering: the
        // row's strip on no picture, as the as-is case has it.
        let composed_only = Facts {
            picture: None,
            composed: Some(NOT_COVERING),
            ..input
        };
        let expected = StateView {
            picture: nothing(Some("state-strip-not-covering-not-sent")),
            ..expected
        };
        assert_eq!(view(&composed_only), expected);
    }

    /// The window never reads the switch: a frame published with covering
    /// off keeps the row yellow whatever the picture on screen is, and a
    /// covered frame published ends it.
    #[test]
    fn the_row_follows_the_published_policy_not_the_switch() {
        let mut seen = 0_u64;
        for input in every_facts() {
            let reader = input.readers != Readers::NoReader || input.reader_lately;
            if input.published != Some(NOT_COVERING) || !reader {
                continue;
            }
            let expected = if input.liveness == Liveness::Live {
                Row::NotCoveringSent
            } else {
                Row::NotCoveringLastSent
            };
            assert_eq!(window_row(&input), expected, "{input:?}");
            seen += 1;
        }
        assert!(seen > 0);
        let covered_again = Facts {
            published: COVERED,
            ..facts()
        };
        assert_eq!(window_row(&covered_again), Row::FaceCovered);
    }

    /// Covering switched on again: the picture on screen is covered at
    /// once, but the last frame a reader took was planned with covering
    /// off, so the row stays yellow; the first covered frame published
    /// turns it green.
    #[test]
    fn switching_back_on_stays_yellow_until_a_covered_frame_is_published() {
        let off = Facts {
            published: Some(NOT_COVERING),
            ..showing(NOT_COVERING)
        };
        assert_eq!(view(&off).tone, Tone::Warning);
        let on_not_yet_published = Facts {
            published: Some(NOT_COVERING),
            ..facts()
        };
        let shown = view(&on_not_yet_published);
        assert_eq!(shown.row, Row::NotCoveringSent);
        assert_eq!(shown.tone, Tone::Warning);
        let covered_published = facts();
        assert_eq!(view(&covered_published).row, Row::FaceCovered);
        assert_eq!(view(&covered_published).tone, Tone::Positive);
    }

    /// "Show as is" and covering switched off say different things, so the
    /// one never reads as the other's row.
    #[test]
    fn as_is_and_not_covering_never_swap_rows() {
        let sent = |policy| Facts {
            published: Some(policy),
            ..facts()
        };
        let last_sent = |policy| Facts {
            published: Some(policy),
            liveness: Liveness::Stopped,
            ..facts()
        };
        let shown_here = |policy| Facts {
            readers: Readers::NoReader,
            ..showing(policy)
        };
        let rows =
            |policy| [sent(policy), last_sent(policy), shown_here(policy)].map(|f| window_row(&f));
        let bare = [
            Row::BareFaceSent,
            Row::BareFaceLastSent,
            Row::BareFaceShownHere,
        ];
        let not_covering = [
            Row::NotCoveringSent,
            Row::NotCoveringLastSent,
            Row::NotCoveringShownHere,
        ];
        assert_eq!(rows(AS_IS), bare);
        assert_eq!(rows(NOT_COVERING), not_covering);
        // What a reader may hold outranks what is only shown.
        let both = Facts {
            published: Some(AS_IS),
            ..showing(NOT_COVERING)
        };
        assert_eq!(window_row(&both), Row::BareFaceSent);
        let both = Facts {
            published: Some(NOT_COVERING),
            ..showing(AS_IS)
        };
        assert_eq!(window_row(&both), Row::NotCoveringSent);
    }

    #[test]
    fn an_unknown_reader_counts_as_reading_for_the_warning() {
        let input = Facts {
            published: Some(AS_IS),
            readers: Readers::Unknown,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::BareFaceSent);
    }

    #[test]
    fn the_badge_never_says_covered_over_an_as_is_picture() {
        for readers in READERS {
            let input = Facts {
                picture: Some(AS_IS),
                readers,
                ..facts()
            };
            let shown = view(&input);
            assert_eq!(shown.row, Row::BareFaceShownHere, "{readers:?}");
            assert_ne!(shown.tone, Tone::Positive);
        }
    }

    #[test]
    fn show_as_is_warning_outranks_normal_camera_in_use() {
        let input = Facts {
            published: Some(AS_IS),
            normal_camera_in_use: true,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::BareFaceSent);
    }

    #[test]
    fn show_as_is_warning_outranks_camera_permission_off() {
        let input = Facts {
            published: Some(AS_IS),
            capture_error: Some(CaptureErrorKind::Permission),
            ..facts()
        };
        assert_eq!(window_row(&input), Row::BareFaceSent);
    }

    /// An as-is frame taken earlier by a reader that has gone warns no more:
    /// the row is the picture's own.
    #[test]
    fn no_reader_and_no_as_is_picture_reads_the_pictures_row() {
        let input = Facts {
            published: Some(AS_IS),
            readers: Readers::NoReader,
            ..facts()
        };
        assert_eq!(input.picture, COVERED);
        assert_eq!(window_row(&input), Row::FaceCovered);
        assert_eq!(view(&input).bare_output_warning(), None);
    }

    #[test]
    fn as_is_warning_text_is_the_strip() {
        let shown = view(&Facts {
            published: Some(AS_IS),
            ..facts()
        });
        assert_eq!(
            shown.bare_output_warning(),
            Some(&Message::plain("state-strip-face-lost-as-is"))
        );
        assert_eq!(view(&showing(BLUR)).bare_output_warning(), None);
    }

    // The other rules.

    #[test]
    fn a_stopped_loop_never_asks_for_the_preview() {
        let input = Facts {
            liveness: Liveness::Stopped,
            readers: Readers::NoReader,
            ..showing(AS_IS)
        };
        let expected = plain_view(
            Row::Stopped,
            "state-badge-stopped",
            Tone::Warning,
            nothing(Some("state-strip-stopped")),
        );
        assert_eq!(view(&input), expected);
        let not_started = Facts {
            liveness: Liveness::NotStarted,
            ..input
        };
        let expected = plain_view(
            Row::Starting,
            "state-badge-preparing",
            Tone::Neutral,
            nothing(None),
        );
        assert_eq!(view(&not_started), expected);
    }

    /// Every session value a start of the transport writes before a frame
    /// is handed to the driver, with a covered picture on screen, every
    /// reader count, the status with and without the failed start's error,
    /// and with and without the transport's failed start: never green,
    /// never a policy's row (ADR-0023).
    #[test]
    fn not_started_not_feeding_and_driver_absent_are_never_green() {
        use crate::pipeline::InferenceState;
        let start_failed = garim_core::StageError {
            stage: garim_core::Stage::Output,
            recovery: garim_core::Recovery::Restart,
        };
        let policy_rows = [
            Row::FaceCovered,
            Row::FaceNotFoundBlurred,
            Row::FaceNotFoundSolid,
            Row::FaceNotFoundFrozen,
            Row::NoPerson,
            Row::Preparing,
        ];
        for output in [None, Some(start_failed)] {
            let status = Status {
                published: None,
                fallback: None,
                published_stood: false,
                published_mask_blurred: false,
                published_unmasked: false,
                background: crate::pipeline::BackgroundState::Off,
                matte_available: false,
                background_waiting: false,
                capture: None,
                capture_standing: None,
                inference: InferenceState::Running,
                detector_gone: None,
                output,
                running: true,
                sent: 0,
                neutral_sent: 0,
                neutral_cause: None,
                neutral_at: 0,
                neutral_causes: NeutralCounts::ZERO,
                not_sent: 3,
                refused_runs: 0,
                refused_in_run: 0,
                dropped_pairs: 0,
                capture_timeouts: 0,
                capture_silent_run: 0,
                late: 0,
                composed: COVERED,
                composed_frames: 3,
                transport_start: None,
                timing: Timing::ZERO,
            };
            let live = liveness(Some(&status), Duration::ZERO);
            assert_eq!(live, Liveness::Live);
            for session in [
                SessionState::NotStarted,
                SessionState::NotFeeding,
                SessionState::DriverAbsent,
            ] {
                for (readers, transport_start_failed) in
                    READERS.into_iter().flat_map(|r| [(r, false), (r, true)])
                {
                    let input = Facts {
                        liveness: live,
                        published: None,
                        readers,
                        session,
                        transport_start_failed,
                        ..facts()
                    };
                    let shown = view(&input);
                    let case =
                        format!("{session:?} {readers:?} {output:?} {transport_start_failed}");
                    assert_ne!(shown.tone, Tone::Positive, "{case}");
                    assert!(!policy_rows.contains(&shown.row), "{case}: {:?}", shown.row);
                }
            }
        }
    }

    /// A live loop whose transport session is `NotFeeding`, with
    /// `transport_start_failed` as given and nothing else going on.
    fn not_feeding(transport_start_failed: bool) -> Facts {
        Facts {
            session: SessionState::NotFeeding,
            transport_start_failed,
            ..facts()
        }
    }

    /// A start in flight: the transport has not failed, it just has not
    /// judged a send yet (ADR-0023).
    #[test]
    fn a_not_feeding_session_without_a_failed_start_reads_starting() {
        let busy = Some(CaptureErrorKind::Busy);
        let cases = [
            Facts {
                picture: None,
                composed: None,
                published: None,
                ..not_feeding(false)
            },
            Facts {
                picture: None,
                ..showing(PolicyOutput::Neutral)
            },
            Facts {
                capture_error: busy,
                ..not_feeding(false)
            },
            Facts {
                readers: Readers::Reading,
                ..showing(PolicyOutput::Covered)
            },
        ];
        for input in cases {
            let input = Facts {
                session: SessionState::NotFeeding,
                ..input
            };
            let expected = plain_view(
                Row::Starting,
                "state-badge-preparing",
                Tone::Neutral,
                nothing(None),
            );
            assert_eq!(view(&input), expected, "{input:?}");
        }
    }

    #[test]
    fn a_not_feeding_session_after_a_failed_start_is_not_connected() {
        let mut cases = Vec::new();
        for readers in READERS {
            cases.push(Facts {
                readers,
                ..not_feeding(true)
            });
        }
        cases.extend([
            Facts {
                picture: None,
                composed: None,
                published: None,
                ..not_feeding(true)
            },
            Facts {
                session: SessionState::NotFeeding,
                transport_start_failed: true,
                ..showing(PolicyOutput::Neutral)
            },
            Facts {
                inference_failed: true,
                ..not_feeding(true)
            },
            Facts {
                capture_error: Some(CaptureErrorKind::Busy),
                ..not_feeding(true)
            },
        ]);
        let expected = plain_view(
            Row::NotFeeding,
            "state-badge-not-connected",
            Tone::Warning,
            preview(Some("state-strip-not-feeding")),
        );
        for input in cases {
            assert_eq!(view(&input), expected, "{input:?}");
        }
        assert!(!strip_can_close(Row::NotFeeding));
    }

    #[test]
    fn not_feeding_ranks_below_stopped_and_starting_and_above_what_claims_to_send() {
        let failed_start = Facts {
            start_failed: true,
            ..not_feeding(true)
        };
        assert_eq!(window_row(&failed_start), Row::Stopped);
        let not_started = Facts {
            liveness: Liveness::NotStarted,
            ..not_feeding(true)
        };
        assert_eq!(window_row(&not_started), Row::Starting);
        let stopped = Facts {
            liveness: Liveness::Stopped,
            ..not_feeding(true)
        };
        assert_eq!(window_row(&stopped), Row::Stopped);
        let no_inference = Facts {
            inference_failed: true,
            ..not_feeding(true)
        };
        assert_eq!(window_row(&no_inference), Row::NotFeeding);
    }

    /// Rule 1 is not changed by the transport: a frame a reader may hold
    /// was published as is, so it is said first.
    #[test]
    fn a_published_bare_face_outranks_not_connected() {
        for transport_start_failed in [false, true] {
            for readers in [Readers::Reading, Readers::Unknown] {
                let input = Facts {
                    published: Some(AS_IS),
                    readers,
                    ..not_feeding(transport_start_failed)
                };
                let shown = view(&input);
                let case = format!("{transport_start_failed} {readers:?}");
                assert_eq!(shown.row, Row::BareFaceSent, "{case}");
                assert_eq!(shown.picture, preview(Some("state-strip-face-lost-as-is")));
                assert!(shown.bare_output_warning().is_some(), "{case}");
            }
        }
    }

    #[test]
    fn an_as_is_picture_while_not_feeding_is_the_shown_here_row() {
        let input = Facts {
            published: None,
            session: SessionState::NotFeeding,
            transport_start_failed: true,
            ..showing(AS_IS)
        };
        let expected = plain_view(
            Row::BareFaceShownHere,
            "state-badge-looking-for-face",
            Tone::Warning,
            preview(Some("state-strip-as-is-not-sent")),
        );
        assert_eq!(view(&input), expected);
    }

    /// The real source's first frames: the camera warms up for longer than
    /// the capture timeout, so the running loop's status carries a capture
    /// `Timeout` until the first frame, with nothing composed yet or only
    /// neutral frames. Under every session and reader value a start can
    /// show, the row is neither a capture error's row nor "face covered".
    #[test]
    fn no_capture_error_row_and_no_face_covered_before_the_first_frame() {
        use crate::pipeline::InferenceState;
        for composed in [None, Some(PolicyOutput::Neutral)] {
            let status = Status {
                published: None,
                fallback: None,
                published_stood: false,
                published_mask_blurred: false,
                published_unmasked: false,
                background: crate::pipeline::BackgroundState::Off,
                matte_available: false,
                background_waiting: false,
                capture: Some(garim_core::StageError::capture(CaptureErrorKind::Timeout)),
                capture_standing: None,
                inference: InferenceState::Unavailable,
                detector_gone: None,
                output: None,
                running: true,
                sent: 0,
                neutral_sent: 0,
                neutral_cause: None,
                neutral_at: 0,
                neutral_causes: NeutralCounts::ZERO,
                not_sent: 0,
                refused_runs: 0,
                refused_in_run: 0,
                dropped_pairs: 0,
                capture_timeouts: 0,
                capture_silent_run: 0,
                late: 0,
                composed,
                composed_frames: u64::from(composed.is_some()),
                transport_start: None,
                timing: Timing::ZERO,
            };
            let live = liveness(Some(&status), Duration::ZERO);
            assert_eq!(live, Liveness::Live);
            for session in [
                SessionState::NotStarted,
                SessionState::NotFeeding,
                SessionState::DriverAbsent,
                SessionState::Unknown,
                SessionState::Owner,
            ] {
                for readers in READERS {
                    let input = Facts {
                        liveness: live,
                        picture: composed,
                        composed,
                        published: None,
                        readers,
                        session,
                        capture_error: Some(CaptureErrorKind::Timeout),
                        ..facts()
                    };
                    let row = window_row(&input);
                    let case = format!("{composed:?} {session:?} {readers:?}");
                    assert_ne!(row, Row::CameraPermissionOff, "{case}");
                    assert_ne!(row, Row::FaceCovered, "{case}");
                }
            }
        }
    }

    #[test]
    fn the_normal_camera_notice_of_a_stopped_loop_has_no_picture() {
        for (liveness, start_failed) in [(Liveness::Stopped, false), (Liveness::Live, true)] {
            let input = Facts {
                liveness,
                start_failed,
                ..teams_facts()
            };
            let shown = view(&input);
            assert_eq!(shown.row, Row::NormalCameraInUse);
            assert_eq!(
                shown.picture,
                Picture::Nothing {
                    strip: Some(with_app("state-strip-normal-camera", "Teams")),
                },
                "{liveness:?} {start_failed}"
            );
        }
    }

    /// A busy camera as a running loop reports it: the last error says busy
    /// and the standing error makes the camera row's fact. Over the neutral
    /// frame that reads the camera row. Over a covered picture still drawn
    /// (a standing error can outlive the frames composed before it) it
    /// reads the picture's row, because the camera row never sits over a
    /// covered picture. Neither reads the permission row: only a permission
    /// error asks for access.
    #[test]
    fn a_busy_camera_is_not_a_permission_problem() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Busy),
            ..camera_unavailable()
        };
        assert_eq!(window_row(&input), Row::CameraCannotOpen);
        let covered_still_drawn = Facts {
            capture_error: Some(CaptureErrorKind::Busy),
            camera_unavailable: true,
            ..facts()
        };
        assert_eq!(window_row(&covered_still_drawn), Row::FaceCovered);
    }

    #[test]
    fn a_stopped_loop_never_shows_face_covered() {
        let input = Facts {
            liveness: Liveness::Stopped,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::Stopped);
    }

    #[test]
    fn a_failed_start_keeps_the_stopped_row() {
        for liveness in [Liveness::NotStarted, Liveness::Stopped, Liveness::Live] {
            let input = Facts {
                liveness,
                start_failed: true,
                ..facts()
            };
            assert_eq!(window_row(&input), Row::Stopped, "{liveness:?}");
        }
    }

    #[test]
    fn not_owner_never_shows_face_covered() {
        for readers in [Readers::Reading, Readers::Unknown] {
            let input = Facts {
                session: SessionState::NotOwner,
                readers,
                ..facts()
            };
            assert_eq!(window_row(&input), Row::OtherFeeder, "{readers:?}");
        }
    }

    /// [`Row::Resting`] is the tray's reading, never a window row: over
    /// every generated input, with the guide off and on.
    #[test]
    fn an_open_window_never_reads_resting() {
        let mut no_reader = 0_u64;
        for input in every_facts().chain(recovery_sweep()) {
            no_reader += u64::from(input.readers == Readers::NoReader && !input.reader_lately);
            for guide in [false, true] {
                let input = Facts {
                    guide,
                    ..input.clone()
                };
                assert_ne!(window_row(&input), Row::Resting, "{input:?}");
            }
        }
        assert!(no_reader > 0);
    }

    /// A transport nobody reads (session `Owner`, no reader, nothing
    /// published) whose loop composed nothing yet reads 준비 중, and a bare
    /// face in the preview still outranks it.
    #[test]
    fn a_fed_loop_with_nothing_composed_yet_is_preparing() {
        let unread = Facts {
            readers: Readers::NoReader,
            published: None,
            picture: None,
            composed: None,
            ..facts()
        };
        assert_eq!(window_row(&unread), Row::Preparing);
        let shown_here = Facts {
            picture: Some(AS_IS),
            ..unread
        };
        assert_eq!(window_row(&shown_here), Row::BareFaceShownHere);
    }

    #[test]
    fn holding_without_a_reader_reads_face_covered() {
        let input = Facts {
            readers: Readers::NoReader,
            ..showing(PolicyOutput::Holding)
        };
        assert_eq!(window_row(&input), Row::FaceCovered);
    }

    #[test]
    fn normal_camera_in_use_outranks_setup_needed() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            normal_camera_in_use: true,
            ..showing(PolicyOutput::Neutral)
        };
        assert_eq!(window_row(&input), Row::NormalCameraInUse);
    }

    #[test]
    fn normal_camera_in_use_outranks_resting() {
        let input = Facts {
            readers: Readers::NoReader,
            normal_camera_in_use: true,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::NormalCameraInUse);
    }

    #[test]
    fn normal_camera_in_use_outranks_face_covered() {
        let input = Facts {
            normal_camera_in_use: true,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::NormalCameraInUse);
    }

    #[test]
    fn setup_needed_outranks_face_covered() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            ..facts()
        };
        assert_eq!(window_row(&input), Row::CameraPermissionOff);
    }

    #[test]
    fn setup_needed_outranks_resting() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            readers: Readers::NoReader,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::CameraPermissionOff);
    }

    #[test]
    fn face_not_found_without_a_reader_reads_looking_for_a_face_with_its_strip() {
        let settings = [
            (
                BLUR,
                Row::FaceNotFoundBlurred,
                "state-strip-face-lost-blurred",
            ),
            (SOLID, Row::FaceNotFoundSolid, "state-strip-face-lost-solid"),
            (
                FREEZE,
                Row::FaceNotFoundFrozen,
                "state-strip-face-lost-frozen",
            ),
        ];
        for (policy, row, strip) in settings {
            let input = Facts {
                readers: Readers::NoReader,
                ..showing(policy)
            };
            let expected = plain_view(
                row,
                "state-badge-looking-for-face",
                Tone::Neutral,
                preview(Some(strip)),
            );
            assert_eq!(view(&input), expected, "{policy:?}");
        }
    }

    #[test]
    fn the_picture_on_screen_outranks_the_last_composed_frame() {
        let input = Facts {
            composed: Some(BLUR),
            ..facts()
        };
        assert_eq!(window_row(&input), Row::FaceCovered);
    }

    // The system's camera-access prompt, still up or answered.

    const ASKING: &str = "state-strip-camera-access-asking";

    /// A start that failed for permission, with the source's `access`.
    fn permission_failed(access: Option<Access>) -> Facts {
        Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            access,
            ..failed_start_without_a_row()
        }
    }

    /// No loop after a failed start that names no row of its own.
    fn failed_start_without_a_row() -> Facts {
        Facts {
            start_failed: true,
            ..no_loop(&facts())
        }
    }

    fn refused_panel() -> StateView {
        StateView {
            row: Row::CameraPermissionOff,
            badge: Message::plain("state-badge-setup-needed"),
            tone: Tone::Warning,
            picture: Picture::Panel {
                title: "state-panel-permission-title",
                body: "state-panel-permission-body",
            },
            action: Some(Action::OpenCameraSettings),
        }
    }

    #[test]
    fn a_pending_prompt_reads_asking_not_refused() {
        let expected = plain_view(
            Row::CameraAccessAsking,
            "state-badge-preparing",
            Tone::Neutral,
            nothing(Some(ASKING)),
        );
        assert_eq!(view(&permission_failed(Some(Access::Pending))), expected);
        // A live loop standing on a permission error draws no picture
        // under the sentence either.
        let live = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            access: Some(Access::Pending),
            ..showing(PolicyOutput::Neutral)
        };
        assert_eq!(view(&live), expected);
    }

    #[test]
    fn a_refusal_reads_the_panel() {
        let refused = permission_failed(Some(Access::Refused));
        assert_eq!(view(&refused), refused_panel());
    }

    #[test]
    fn a_permission_error_without_an_access_state_reads_the_panel() {
        assert_eq!(view(&permission_failed(None)), refused_panel());
    }

    /// Windows and Linux answer granted and still report a permission
    /// error when the system's own switch is off: the panel, as before.
    #[test]
    fn a_windows_permission_error_with_granted_access_reads_the_panel() {
        let granted = permission_failed(Some(Access::Granted));
        assert_eq!(view(&granted), refused_panel());
    }

    /// The sweep covers only unknown and pending access; a running loop
    /// standing on a permission error with access granted reads the panel.
    #[test]
    fn a_live_loop_with_granted_access_and_a_permission_error_reads_the_panel() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            access: Some(Access::Granted),
            ..showing(PolicyOutput::Neutral)
        };
        assert_eq!(input.liveness, Liveness::Live);
        assert_eq!(window_row(&input), Row::CameraPermissionOff);
        assert_eq!(view(&input), refused_panel());
    }

    #[test]
    fn pending_access_without_a_permission_error_changes_nothing() {
        let mut seen = 0;
        for input in every_facts() {
            if input.access != Some(Access::Pending)
                || input.capture_error == Some(CaptureErrorKind::Permission)
            {
                continue;
            }
            let unknown = Facts {
                access: None,
                ..input.clone()
            };
            assert_eq!(view(&input), view(&unknown), "{input:?}");
            seen += 1;
        }
        assert!(seen > 0);
    }

    #[test]
    fn pending_access_does_not_hide_the_bare_face_rows() {
        let pending = |facts: Facts| Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            access: Some(Access::Pending),
            ..facts
        };
        let cases = [
            (
                Facts {
                    published: Some(AS_IS),
                    ..facts()
                },
                Row::BareFaceSent,
            ),
            (
                Facts {
                    published: Some(AS_IS),
                    ..failed_start_without_a_row()
                },
                Row::BareFaceLastSent,
            ),
            (showing(AS_IS), Row::BareFaceShownHere),
        ];
        for (input, row) in cases {
            let shown = view(&pending(input));
            assert_eq!(shown.row, row);
            assert!(shown.bare_output_warning().is_some(), "{row:?}");
        }
    }

    #[test]
    fn pending_access_does_not_hide_normal_camera_in_use() {
        let input = Facts {
            normal_camera_in_use: true,
            ..permission_failed(Some(Access::Pending))
        };
        assert_eq!(window_row(&input), Row::NormalCameraInUse);
    }

    #[test]
    fn the_asking_row_has_no_action_and_its_strip_cannot_be_closed() {
        let shown = view(&permission_failed(Some(Access::Pending)));
        assert_eq!(shown.action, None);
        assert!(!strip_can_close(Row::CameraAccessAsking));
        let mut dismissed = Dismissed::default();
        dismissed.close(&shown);
        assert!(dismissed.strip_shown(&shown));
    }

    #[test]
    fn badge_reads_preparing_while_access_is_pending() {
        let asking = view(&permission_failed(Some(Access::Pending)));
        let starting = view(&no_loop(&facts()));
        assert_eq!(starting.row, Row::Starting);
        assert_eq!(asking.badge, starting.badge);
        assert_eq!(asking.tone, starting.tone);
    }

    // The strip's close button.

    fn normal_camera(name: &str) -> StateView {
        view(&Facts {
            normal_camera_in_use: true,
            normal_camera_app: Some(app(name)),
            ..facts()
        })
    }

    fn other_feeder() -> StateView {
        view(&Facts {
            session: SessionState::NotOwner,
            ..facts()
        })
    }

    #[test]
    fn only_the_notice_strips_can_close() {
        let mut closable: Vec<Row> = Vec::new();
        for shown in one_view_per_row() {
            if strip_can_close(shown.row) && !closable.contains(&shown.row) {
                closable.push(shown.row);
            }
        }
        assert_eq!(closable.len(), 2, "{closable:?}");
        assert!(strip_can_close(Row::NormalCameraInUse));
        assert!(strip_can_close(Row::OtherFeeder));
    }

    #[test]
    fn the_bare_face_strips_have_no_close() {
        for row in [
            Row::BareFaceSent,
            Row::BareFaceLastSent,
            Row::BareFaceShownHere,
        ] {
            assert!(!strip_can_close(row), "{row:?}");
        }
    }

    #[test]
    fn the_not_covering_strips_have_no_close() {
        for row in [
            Row::NotCoveringSent,
            Row::NotCoveringLastSent,
            Row::NotCoveringShownHere,
        ] {
            assert!(!strip_can_close(row), "{row:?}");
        }
    }

    #[test]
    fn a_closed_strip_returns_after_another_app_used_the_camera() {
        let mut dismissed = Dismissed::default();
        let teams = normal_camera("Teams");
        dismissed.close(&teams);
        dismissed.update(&normal_camera("Zoom"));
        dismissed.update(&teams);
        assert!(dismissed.strip_shown(&teams));
    }

    #[test]
    fn a_closed_strip_returns_when_the_row_or_app_changes() {
        let mut dismissed = Dismissed::default();
        let teams = normal_camera("Teams");
        dismissed.update(&teams);
        dismissed.close(&teams);
        dismissed.update(&teams);
        assert!(!dismissed.strip_shown(&teams));
        // Another application on the normal camera.
        let zoom = normal_camera("Zoom");
        dismissed.update(&zoom);
        assert!(dismissed.strip_shown(&zoom));
        // The same application stops and starts again.
        dismissed.close(&zoom);
        let covered = view(&facts());
        dismissed.update(&covered);
        dismissed.update(&zoom);
        assert!(dismissed.strip_shown(&zoom));
        // The other feeder's strip, closed and back.
        let feeder = other_feeder();
        dismissed.close(&feeder);
        assert!(!dismissed.strip_shown(&feeder));
        dismissed.update(&covered);
        assert!(dismissed.strip_shown(&feeder));
    }

    #[test]
    fn closing_the_strip_keeps_the_badge() {
        let mut dismissed = Dismissed::default();
        let teams = normal_camera("Teams");
        let before = teams.clone();
        dismissed.close(&teams);
        assert!(!dismissed.strip_shown(&teams));
        assert_eq!(teams, before);
        assert_eq!(view(&teams_facts()), before);
    }

    fn teams_facts() -> Facts {
        Facts {
            normal_camera_in_use: true,
            normal_camera_app: Some(app("Teams")),
            ..facts()
        }
    }

    #[test]
    fn a_strip_that_cannot_close_ignores_close() {
        let mut dismissed = Dismissed::default();
        for shown in one_view_per_row() {
            if strip_can_close(shown.row) {
                continue;
            }
            dismissed.close(&shown);
            assert_eq!(dismissed, Dismissed::default(), "{:?}", shown.row);
            assert_eq!(dismissed.strip_shown(&shown), shown.strip().is_some());
        }
    }

    // The sentences said while a chosen setting is replaced.

    #[test]
    fn the_held_clock_says_yes_only_after_a_second_without_a_break() {
        let start = Instant::now();
        let mut clock = HeldClock::default();
        assert!(!clock.seen(true, start));
        assert!(!clock.seen(true, start + ms(500)));
        assert!(!clock.seen(true, start + ms(990)));
        assert!(clock.seen(true, start + ms(1000)));
        assert!(clock.seen(true, start + ms(1500)));
        // A false call forgets.
        assert!(!clock.seen(false, start + ms(1600)));
        assert!(!clock.seen(true, start + ms(1700)));
        assert!(!clock.seen(true, start + ms(2690)));
        assert!(clock.seen(true, start + ms(2700)));
        // Time going backwards counts as the latest instant seen.
        assert!(clock.seen(true, start + ms(100)));
        let mut fresh = HeldClock::default();
        assert!(!fresh.seen(true, start + ms(2000)));
        assert!(!fresh.seen(true, start), "earlier counts as 2000 ms");
        assert!(fresh.seen(true, start + ms(3000)));
    }

    #[test]
    fn a_long_gap_between_calls_restarts_the_held_clock() {
        let start = Instant::now();
        let mut exact = HeldClock::default();
        assert!(!exact.seen(true, start));
        assert!(
            exact.seen(true, start + MASK_NOTE_SHOW_DELAY),
            "a gap of exactly the delay is no break"
        );
        let mut longer = HeldClock::default();
        assert!(!longer.seen(true, start));
        let after = start + MASK_NOTE_SHOW_DELAY + Duration::from_millis(1);
        assert!(!longer.seen(true, after), "one millisecond more is");
        assert!(!longer.seen(true, after + Duration::from_millis(999)));
        assert!(longer.seen(true, after + MASK_NOTE_SHOW_DELAY));
    }

    const NOT_IN_EFFECT: Option<&str> = Some(OFF_NOT_IN_EFFECT_STRIP_ID);
    const BLURRED_KEPT: Option<&str> = Some(BLURRED_KEPT_STRIP_ID);

    /// `facts` with the given bits and the tray unconfirmed or not.
    fn replaced(
        facts: Facts,
        covering_off: bool,
        show_as_is: bool,
        tray_unconfirmed: bool,
    ) -> Facts {
        Facts {
            replaced: crate::keeper::Replaced {
                covering_off,
                show_as_is,
            },
            tray_unconfirmed,
            ..facts
        }
    }

    #[test]
    fn the_not_in_effect_strip_stands_after_the_mask_note_and_before_the_own_note() {
        for readers in READERS {
            let base = replaced(Facts { readers, ..facts() }, true, false, true);
            for note in MASK_NOTES {
                let noted = Facts {
                    mask_note: Some(note),
                    ..base.clone()
                };
                let strip = strip_id(Row::FaceCovered, &noted);
                assert_eq!(strip, Some(note.strip_id()), "{note:?} {readers:?}");
            }
            let below = Facts {
                own_note: Some(OwnNote::NotRemoved),
                cannot_update: true,
                update_not_installed: true,
                guide: true,
                ..base.clone()
            };
            assert_eq!(
                strip_id(Row::FaceCovered, &below),
                NOT_IN_EFFECT,
                "{readers:?}"
            );
            assert_eq!(strip_id(Row::FaceCovered, &base), NOT_IN_EFFECT);
            assert_eq!(view(&base).picture, preview(NOT_IN_EFFECT), "{readers:?}");
        }
    }

    /// Whether an own note stands ahead of the not-in-effect strip: those
    /// that say what the cover on screen leaves bare. An exhaustive match,
    /// so a new note must be placed here.
    fn own_note_about_the_cover(note: OwnNote) -> bool {
        match note {
            OwnNote::CoversLittle | OwnNote::Missing => true,
            OwnNote::Refused(_) | OwnNote::NotRemoved => false,
        }
    }

    #[test]
    fn the_own_picture_notes_about_the_cover_win_over_the_not_in_effect_strip() {
        let mut ahead = 0;
        for (note, id) in every_own_note() {
            let input = owned(note, replaced(facts(), true, false, true));
            let want = if own_note_about_the_cover(note) {
                ahead += 1;
                Some(id)
            } else {
                NOT_IN_EFFECT
            };
            assert_eq!(strip_id(Row::FaceCovered, &input), want, "{note:?}");
        }
        assert_eq!(ahead, 2, "CoversLittle and Missing were both reached");
    }

    #[test]
    fn a_background_note_still_wins_over_the_not_in_effect_strip() {
        for (note, id) in BACKGROUND_NOTES {
            let input = Facts {
                background_note: Some(note),
                ..replaced(facts(), true, true, true)
            };
            for row in [Row::FaceCovered, Row::FaceNotFoundBlurred] {
                assert_eq!(strip_id(row, &input), Some(id), "{note:?} {row:?}");
            }
        }
    }

    #[test]
    fn the_blurred_row_says_why_only_when_the_face_lost_setting_was_replaced() {
        let own = Some("state-strip-face-lost-blurred");
        let cases = [
            ((false, true, true), BLURRED_KEPT),
            ((true, true, true), BLURRED_KEPT),
            ((true, false, true), own),
            ((false, true, false), own),
            ((false, false, true), own),
            ((false, false, false), own),
        ];
        for ((covering, face_lost, tray), want) in cases {
            let input = replaced(showing(BLUR), covering, face_lost, tray);
            assert_eq!(view(&input).row, Row::FaceNotFoundBlurred);
            assert_eq!(
                strip_id(Row::FaceNotFoundBlurred, &input),
                want,
                "{covering} {face_lost} {tray}"
            );
        }
    }

    #[test]
    fn no_new_strip_without_the_reason_or_without_the_bit() {
        let guide = guided(reader_less(facts()));
        for (covering, tray) in [(true, false), (false, true), (false, false)] {
            let input = replaced(guide.clone(), covering, true, tray);
            assert_eq!(
                strip_id(Row::FaceCovered, &input),
                GUIDE,
                "{covering} {tray}"
            );
            let blurred = replaced(showing(BLUR), covering, false, tray);
            assert_eq!(
                strip_id(Row::FaceNotFoundBlurred, &blurred),
                Some("state-strip-face-lost-blurred"),
                "{covering} {tray}"
            );
        }
    }

    #[test]
    fn solid_and_frozen_rows_and_every_bare_row_keep_their_strips() {
        let kept = ROWS
            .into_iter()
            .filter(|row| !matches!(row, Row::FaceCovered | Row::FaceNotFoundBlurred));
        for row in kept {
            for base in [facts(), guided(reader_less(facts()))] {
                let without = strip_id(row, &base);
                let with = strip_id(row, &replaced(base.clone(), true, true, true));
                assert_eq!(with, without, "{row:?}");
            }
        }
    }

    // The guide's sentence.

    const GUIDE: Option<&str> = Some(GUIDE_STRIP_ID);

    /// The two rows that have no sentence of their own on a live picture.
    const GUIDED_ROWS: [Row; 2] = [Row::NoPerson, Row::FaceCovered];

    fn guided(facts: Facts) -> Facts {
        Facts {
            guide: true,
            ..facts
        }
    }

    fn strip_id(row: Row, facts: &Facts) -> Option<&'static str> {
        preview_strip(row, facts).map(|message| message.id())
    }

    #[test]
    fn the_guide_strip_is_given_only_to_nobody_and_face_covered_without_a_note() {
        let input = guided(Facts {
            readers: Readers::NoReader,
            ..facts()
        });
        assert!(input.guide && input.mask_note.is_none());
        for row in ROWS {
            let given = strip_id(row, &input) == GUIDE;
            assert_eq!(given, GUIDED_ROWS.contains(&row), "{row:?}");
        }
        for note in MASK_NOTES {
            let noted = Facts {
                mask_note: Some(note),
                ..input.clone()
            };
            let strip = strip_id(Row::FaceCovered, &noted);
            assert_eq!(strip, Some(note.strip_id()), "{note:?}");
        }
    }

    #[test]
    fn no_guide_strip_when_the_guide_is_not_shown() {
        for readers in READERS {
            let input = Facts { readers, ..facts() };
            assert!(!input.guide);
            for row in ROWS {
                assert_ne!(strip_id(row, &input), GUIDE, "{row:?} {readers:?}");
            }
        }
        for shown in one_view_per_row() {
            let carries = shown.strip().map(Message::id) == GUIDE;
            assert_eq!(carries, shown.guide_strip(), "{:?}", shown.row);
        }
        for (input, camera_group) in one_facts_per_row() {
            if !input.guide {
                let shown = window_view(&input, camera_group);
                assert!(!shown.guide_strip(), "{input:?}");
            }
        }
    }

    /// A pass whose facts read a reader is the pass that ends the guide: it
    /// carries no sentence, so none is shown for that one pass.
    #[test]
    fn a_reader_in_the_facts_takes_the_guide_strip_away() {
        let input = guided(facts());
        assert_eq!(input.readers, Readers::Reading);
        for row in ROWS {
            assert_ne!(strip_id(row, &input), GUIDE, "{row:?}");
        }
        assert!(!view(&input).guide_strip());
    }

    /// A live loop nobody reads.
    fn reader_less(facts: Facts) -> Facts {
        Facts {
            readers: Readers::NoReader,
            reader_lately: false,
            ..facts
        }
    }

    #[test]
    fn a_reader_less_covered_picture_carries_the_guide() {
        let input = guided(reader_less(facts()));
        assert_eq!(input.liveness, Liveness::Live);
        assert_eq!(input.session, SessionState::Owner);
        assert_eq!(input.picture, COVERED);
        let shown = view(&input);
        assert_eq!(shown.row, Row::FaceCovered);
        assert_eq!(shown.badge, Message::plain("state-badge-face-covered"));
        assert_eq!(shown.picture, preview(GUIDE));
        assert!(shown.guide_strip());
    }

    /// The face-not-found rows have a sentence of their own, which the guide
    /// does not replace.
    #[test]
    fn a_reader_less_face_not_found_picture_keeps_its_own_strip() {
        for (policy, strip) in [
            (BLUR, "state-strip-face-lost-blurred"),
            (SOLID, "state-strip-face-lost-solid"),
            (FREEZE, "state-strip-face-lost-frozen"),
        ] {
            let input = guided(reader_less(showing(policy)));
            let shown = view(&input);
            assert_eq!(shown.picture, preview(Some(strip)), "{policy:?}");
            assert!(!shown.guide_strip(), "{policy:?}");
        }
    }

    /// The window's stood picture says so on the face-covered row with no
    /// reader too: the clock's note wins over the guide.
    #[test]
    fn a_reader_less_stood_picture_shows_its_mask_note() {
        let input = Facts {
            mask_note: Some(MaskNote::Standing),
            ..guided(reader_less(facts()))
        };
        let shown = view(&input);
        assert_eq!(shown.row, Row::FaceCovered);
        assert_eq!(shown.picture, preview(Some("state-strip-mask-standing")));
    }

    /// What a first run goes through with no reader known to be there:
    /// 준비 중 with no loop, then a live loop with nothing composed, then
    /// the neutral frame, then a blurred picture, then a covered one. None
    /// reads 쉬는 중; the guide is on the covered picture only.
    #[test]
    fn the_first_run_sequence_without_a_reader_never_reads_resting() {
        let covered = guided(reader_less(facts()));
        let nothing = Facts {
            picture: None,
            composed: None,
            published: None,
            ..covered.clone()
        };
        let neutral = Facts {
            picture: Some(PolicyOutput::Neutral),
            composed: Some(PolicyOutput::Neutral),
            ..nothing.clone()
        };
        let blurred = Facts {
            picture: Some(BLUR),
            composed: Some(BLUR),
            ..nothing.clone()
        };
        let steps = [no_loop(&nothing), nothing, neutral, blurred, covered];
        let shown: Vec<StateView> = steps.iter().map(view).collect();
        let rows: Vec<Row> = shown.iter().map(|shown| shown.row).collect();
        let expected = [
            Row::Starting,
            Row::Preparing,
            Row::Preparing,
            Row::FaceNotFoundBlurred,
            Row::FaceCovered,
        ];
        assert_eq!(rows, expected);
        let guides: Vec<bool> = shown.iter().map(StateView::guide_strip).collect();
        assert_eq!(guides, [false, false, false, false, true]);
    }

    #[test]
    fn an_unknown_count_puts_the_guide_on_the_face_covered_row() {
        let input = guided(Facts {
            readers: Readers::Unknown,
            ..facts()
        });
        let shown = view(&input);
        assert_eq!(shown.row, Row::FaceCovered);
        assert_eq!(shown.picture, preview(GUIDE));
        let nobody = view(&guided(Facts {
            readers: Readers::Unknown,
            ..showing(PolicyOutput::NoPerson)
        }));
        assert_eq!(nobody.row, Row::NoPerson);
        assert_eq!(nobody.picture, preview(GUIDE));
    }

    /// What a first run goes through before the covered picture: 준비 중
    /// with no loop, then with the neutral frame; or Garim Camera missing.
    #[test]
    fn starting_and_garim_camera_missing_never_carry_the_guide() {
        let first_run = guided(Facts {
            readers: Readers::Unknown,
            garim_camera_app: None,
            ..facts()
        });
        let starting = view(&no_loop(&first_run));
        let preparing = view(&Facts {
            picture: Some(PolicyOutput::Neutral),
            composed: Some(PolicyOutput::Neutral),
            ..first_run.clone()
        });
        let covered = view(&first_run);
        let rows = [starting.row, preparing.row, covered.row];
        assert_eq!(rows, [Row::Starting, Row::Preparing, Row::FaceCovered]);
        assert!(!starting.guide_strip() && !preparing.guide_strip());
        assert!(covered.guide_strip());
        let missing = view(&Facts {
            session: SessionState::DriverAbsent,
            ..first_run.clone()
        });
        assert_eq!(missing.row, Row::GarimCameraMissing);
        assert!(!missing.guide_strip());
        assert!(strip_id(Row::Starting, &first_run).is_none());
        assert!(strip_id(Row::GarimCameraMissing, &first_run).is_none());
        assert!(strip_id(Row::Preparing, &first_run).is_none());
    }

    #[test]
    fn only_notice_strips_the_guide_and_the_cannot_update_strip_can_be_closed() {
        let (mut guides, mut cannot_update) = (0, 0);
        for shown in one_view_per_row() {
            let own_close = shown.guide_strip()
                || shown.cannot_update_strip()
                || shown.update_not_installed_strip();
            let closable = strip_can_close(shown.row) || own_close;
            let notice = matches!(shown.row, Row::NormalCameraInUse | Row::OtherFeeder);
            assert_eq!(closable, notice || own_close, "{:?}", shown.row);
            assert!(
                !(shown.guide_strip() && shown.cannot_update_strip()),
                "{shown:?}"
            );
            if own_close {
                assert!(!notice, "{:?}", shown.row);
            }
            guides += usize::from(shown.guide_strip());
            cannot_update += usize::from(shown.cannot_update_strip());
        }
        assert!(guides > 0, "no view carried the guide");
        assert!(cannot_update > 0, "no view carried the cannot-update strip");
    }

    fn guide_view() -> StateView {
        view(&guided(Facts {
            readers: Readers::NoReader,
            ..facts()
        }))
    }

    #[test]
    fn closing_the_guide_strip_sets_no_dismissal() {
        let guide = guide_view();
        assert!(guide.guide_strip());
        let mut dismissed = Dismissed::default();
        dismissed.update(&guide);
        dismissed.close(&guide);
        assert_eq!(dismissed, Dismissed::default());
        dismissed.update(&guide);
        assert!(dismissed.strip_shown(&guide));
    }

    #[test]
    fn a_notice_dismissal_does_not_hide_the_guide() {
        let mut dismissed = Dismissed::default();
        let feeder = other_feeder();
        dismissed.close(&feeder);
        assert!(!dismissed.strip_shown(&feeder));
        let guide = guide_view();
        dismissed.update(&guide);
        assert!(dismissed.strip_shown(&guide));
        let teams = normal_camera("Teams");
        dismissed.close(&teams);
        assert!(dismissed.strip_shown(&guide));
    }

    /// The two rows are reached only with a live loop and no failed
    /// start, so the guide's sentence is always on the live picture, never
    /// on [`Picture::Nothing`].
    #[test]
    fn a_view_with_the_guide_strip_always_has_the_live_picture() {
        let mut carried = 0_u64;
        for input in every_facts().chain(recovery_sweep()).map(guided) {
            let shown = view(&input);
            if shown.guide_strip() {
                carried += 1;
                assert!(GUIDED_ROWS.contains(&shown.row), "{input:?}");
                assert!(
                    matches!(shown.picture, Picture::Preview { .. }),
                    "{input:?}"
                );
            }
        }
        assert!(carried > 0);
    }

    // The sentence that this copy cannot update itself.

    const CANNOT_UPDATE: Option<&str> = Some(CANNOT_UPDATE_STRIP_ID);

    fn cannot_update(facts: Facts) -> Facts {
        Facts {
            cannot_update: true,
            ..facts
        }
    }

    /// As the guide's: the two rows are reached only with a live loop and
    /// no failed start, so this sentence is always on the live picture.
    #[test]
    fn a_view_with_the_cannot_update_strip_always_has_the_live_picture() {
        let mut carried = 0_u64;
        for input in every_facts().chain(recovery_sweep()).map(cannot_update) {
            let shown = view(&input);
            if shown.cannot_update_strip() {
                carried += 1;
                assert!(GUIDED_ROWS.contains(&shown.row), "{input:?}");
                assert!(
                    matches!(shown.picture, Picture::Preview { .. }),
                    "{input:?}"
                );
            }
        }
        assert!(carried > 0);
    }

    #[test]
    fn the_cannot_update_strip_is_given_to_nobody_and_face_covered_without_a_note() {
        let input = cannot_update(reader_less(facts()));
        assert!(input.mask_note.is_none() && input.own_note.is_none());
        assert!(input.background_note.is_none() && !input.guide);
        for row in ROWS {
            let given = strip_id(row, &input) == CANNOT_UPDATE;
            assert_eq!(given, GUIDED_ROWS.contains(&row), "{row:?}");
        }
        let shown = view(&input);
        assert_eq!(shown.row, Row::FaceCovered);
        assert_eq!(shown.picture, preview(CANNOT_UPDATE));
        assert!(shown.cannot_update_strip() && !shown.guide_strip());
        let nobody = view(&cannot_update(reader_less(showing(PolicyOutput::NoPerson))));
        assert_eq!(nobody.row, Row::NoPerson);
        assert!(nobody.cannot_update_strip());
    }

    /// As with the guide: while a program reads Garim Camera the picture's
    /// own sentences matter more, so this one is not given. A count that is
    /// not known does not count as a reader here, as for the guide.
    #[test]
    fn a_reader_takes_the_cannot_update_strip_away() {
        let input = cannot_update(facts());
        assert_eq!(input.readers, Readers::Reading);
        for row in ROWS {
            assert_ne!(strip_id(row, &input), CANNOT_UPDATE, "{row:?}");
        }
        assert!(!view(&input).cannot_update_strip());
        let unknown = Facts {
            readers: Readers::Unknown,
            ..input
        };
        assert!(view(&unknown).cannot_update_strip());
    }

    /// Each note of the picture alone, on both rows, wins; with none of
    /// them this strip wins over the guide. The mask note is read on the
    /// face-covered row only, and the covers-little note is said on that row
    /// only, so on the nobody row those two leave this strip in place.
    #[test]
    fn the_cannot_update_strip_comes_before_the_guide_and_after_the_notes() {
        let base = guided(cannot_update(reader_less(facts())));
        for row in GUIDED_ROWS {
            for (note, id) in BACKGROUND_NOTES {
                let with = Facts {
                    background_note: Some(note),
                    ..base.clone()
                };
                assert_eq!(strip_id(row, &with), Some(id), "{row:?} {note:?}");
            }
            for note in MASK_NOTES {
                let with = Facts {
                    mask_note: Some(note),
                    ..base.clone()
                };
                let expected = match row {
                    Row::FaceCovered => Some(note.strip_id()),
                    _ => CANNOT_UPDATE,
                };
                assert_eq!(strip_id(row, &with), expected, "{row:?} {note:?}");
            }
            for (note, id) in every_own_note() {
                let with = owned(note, base.clone());
                let expected = if row == Row::NoPerson && note == OwnNote::CoversLittle {
                    CANNOT_UPDATE
                } else {
                    Some(id)
                };
                assert_eq!(strip_id(row, &with), expected, "{row:?} {note:?}");
            }
            assert_eq!(strip_id(row, &base), CANNOT_UPDATE, "{row:?}");
            let without = Facts {
                cannot_update: false,
                ..base.clone()
            };
            assert_eq!(strip_id(row, &without), GUIDE, "{row:?}");
        }
    }

    #[test]
    fn nobody_with_a_covers_little_note_shows_the_cannot_update_strip() {
        let (note, _) = COVERS_LITTLE;
        let input = owned(
            note,
            cannot_update(reader_less(showing(PolicyOutput::NoPerson))),
        );
        let shown = view(&input);
        assert_eq!(shown.row, Row::NoPerson);
        assert_eq!(shown.picture, preview(CANNOT_UPDATE));
    }

    #[test]
    fn no_other_row_carries_the_cannot_update_strip() {
        let mut carried = 0_u64;
        for (input, camera_group) in one_facts_per_row() {
            for readers in READERS {
                let with = cannot_update(Facts {
                    readers,
                    ..input.clone()
                });
                let shown = window_view(&with, camera_group);
                let carries = shown.strip().map(Message::id) == CANNOT_UPDATE;
                assert_eq!(carries, shown.cannot_update_strip(), "{with:?}");
                if carries {
                    carried += 1;
                    assert!(GUIDED_ROWS.contains(&shown.row), "{with:?}");
                    assert_ne!(readers, Readers::Reading, "{with:?}");
                    assert!(matches!(shown.picture, Picture::Preview { .. }), "{with:?}");
                }
                let without = window_view(&input, camera_group);
                assert!(!without.cannot_update_strip(), "{input:?}");
            }
        }
        assert!(carried > 0);
    }

    /// The tray says the normal camera's strip and nothing of the others:
    /// this sentence is the window's alone.
    #[test]
    fn the_tray_never_shows_the_cannot_update_strip() {
        let mut checked = 0_u64;
        for (input, _) in one_facts_per_row() {
            for readers in READERS {
                let with = cannot_update(Facts {
                    readers,
                    ..input.clone()
                });
                for wanted in [false, true] {
                    let tray = tray::tray_view(&with, wanted, None);
                    assert_ne!(tray.sentence.id(), CANNOT_UPDATE_STRIP_ID, "{with:?}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 0);
    }

    // The sentence that an update Garim announced was not installed.

    const NOT_INSTALLED: Option<&str> = Some(UPDATE_NOT_INSTALLED_STRIP_ID);

    fn not_installed(facts: Facts) -> Facts {
        Facts {
            update_not_installed: true,
            ..facts
        }
    }

    /// The sibling's place: the guide's two rows, no reader, after the
    /// picture's notes and before the guide; no other row carries it.
    #[test]
    fn the_not_installed_sentence_stands_where_the_cannot_update_one_does() {
        let base = guided(not_installed(reader_less(facts())));
        for row in ROWS {
            let given = strip_id(row, &base) == NOT_INSTALLED;
            assert_eq!(given, GUIDED_ROWS.contains(&row), "{row:?}");
        }
        let shown = view(&base);
        assert_eq!(shown.row, Row::FaceCovered);
        assert!(shown.update_not_installed_strip() && !shown.guide_strip());
        let read = not_installed(guided(facts()));
        assert_eq!(read.readers, Readers::Reading);
        for row in ROWS {
            assert_ne!(strip_id(row, &read), NOT_INSTALLED, "{row:?}");
        }
        let without = Facts {
            update_not_installed: false,
            ..base.clone()
        };
        assert_eq!(strip_id(Row::FaceCovered, &without), GUIDE);
        let mut carried = 0_u64;
        for (input, camera_group) in one_facts_per_row() {
            for readers in READERS {
                let with = not_installed(Facts {
                    readers,
                    ..input.clone()
                });
                let shown = window_view(&with, camera_group);
                let carries = shown.strip().map(Message::id) == NOT_INSTALLED;
                assert_eq!(carries, shown.update_not_installed_strip(), "{with:?}");
                if carries {
                    carried += 1;
                    assert!(GUIDED_ROWS.contains(&shown.row), "{with:?}");
                    assert_ne!(readers, Readers::Reading, "{with:?}");
                }
            }
        }
        assert!(carried > 0);
    }

    /// Both facts cannot hold in practice; if they did, the sentence about
    /// what happened comes first.
    #[test]
    fn it_comes_before_the_cannot_update_sentence() {
        let both = not_installed(cannot_update(reader_less(facts())));
        for row in GUIDED_ROWS {
            assert_eq!(strip_id(row, &both), NOT_INSTALLED, "{row:?}");
        }
        assert!(!view(&both).cannot_update_strip());
    }

    /// A stated limit: a note of the picture that lasts keeps the sentence
    /// off the strip for as long as it stands.
    #[test]
    fn a_lasting_note_keeps_it_off_the_strip() {
        let base = not_installed(reader_less(facts()));
        for (note, id) in BACKGROUND_NOTES {
            let with = Facts {
                background_note: Some(note),
                ..base.clone()
            };
            assert_eq!(strip_id(Row::FaceCovered, &with), Some(id), "{note:?}");
        }
        for note in MASK_NOTES {
            let with = Facts {
                mask_note: Some(note),
                ..base.clone()
            };
            let expected = Some(note.strip_id());
            assert_eq!(strip_id(Row::FaceCovered, &with), expected, "{note:?}");
        }
        for (note, id) in every_own_note() {
            let with = owned(note, base.clone());
            assert_eq!(strip_id(Row::FaceCovered, &with), Some(id), "{note:?}");
        }
    }

    #[test]
    fn the_driver_hold_clears_it() {
        let input = not_installed(Facts {
            readers: Readers::Unknown,
            ..driver_absent()
        });
        let shown = view(&held(input.clone(), true));
        assert!(!shown.update_not_installed_strip(), "{shown:?}");
        assert!(!held(input.clone(), true).update_not_installed);
        // Premise: the same picture without the absent driver carries it.
        let present = Facts {
            session: SessionState::Owner,
            ..input
        };
        assert!(view(&present).update_not_installed_strip());
    }

    /// This sentence is the window's alone, as the sibling's.
    #[test]
    fn the_tray_never_shows_the_not_installed_strip() {
        let mut checked = 0_u64;
        for (input, _) in one_facts_per_row() {
            for readers in READERS {
                let with = not_installed(Facts {
                    readers,
                    ..input.clone()
                });
                for wanted in [false, true] {
                    let tray = tray::tray_view(&with, wanted, None);
                    let id = tray.sentence.id();
                    assert_ne!(id, UPDATE_NOT_INSTALLED_STRIP_ID, "{with:?}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 0);
    }

    // Every input.

    /// Picks the next option of a mixed-radix index.
    fn pick<T: Clone>(options: &[T], index: &mut usize) -> T {
        let chosen = options[*index % options.len()].clone();
        *index /= options.len();
        chosen
    }

    const POLICIES: [Option<PolicyOutput>; 10] = [
        None,
        COVERED,
        Some(PolicyOutput::Holding),
        Some(BLUR),
        Some(SOLID),
        Some(FREEZE),
        Some(AS_IS),
        Some(NOT_COVERING),
        Some(PolicyOutput::NoPerson),
        Some(PolicyOutput::Neutral),
    ];

    /// The (picture, composed) pairs: every composed policy when no picture
    /// is shown; under a shown picture, a composed frame of none, covered
    /// and as-is only, which is what tells a rule that reads the composed
    /// frame before the picture apart. The full 81 pairs took the run over
    /// four seconds in a debug build.
    fn picture_pairs() -> Vec<(Option<PolicyOutput>, Option<PolicyOutput>)> {
        let mut pairs: Vec<_> = POLICIES.iter().map(|&composed| (None, composed)).collect();
        for picture in POLICIES.into_iter().flatten() {
            for composed in [None, COVERED, Some(AS_IS)] {
                pairs.push((Some(picture), composed));
            }
        }
        pairs
    }

    /// The inputs of the exhaustive test: 3 liveness x 37 (picture,
    /// composed) pairs x 4 published x 3 readers x 2 waited-for reader
    /// (`reader_lately`) x 6 sessions x 3 capture
    /// errors (none, permission, busy) x 2 inference x 2 start x 2 transport
    /// start x 2 normal camera x 2 name pairs. The transport's failed start
    /// doubles the count.
    /// The names vary together (none, or two different ones) rather than
    /// apart, which still tells the two apps apart and keeps the run short.
    /// No start failure is named and no camera is unavailable here; those
    /// two facts are swept by
    /// `new_rows_never_outrank_bare_face_normal_camera_or_permission`.
    /// Whether the loop can reopen and is reopening is swept here too
    /// (x 4): without an unavailable camera neither may move a row. So is
    /// whether the system's prompt is still up (x 2: unknown or pending).
    /// Refused and granted read as unknown does; the named tests
    /// `a_refusal_reads_the_panel` and
    /// `a_windows_permission_error_with_granted_access_reads_the_panel` pin
    /// them, which keeps the sweep smaller; a test that walks it all with
    /// several views per fact is split by [`facts_published`].
    ///
    /// The camera's end is swept only with nothing published, after the
    /// rest: with an end awaited or overdue, the rows above rule 3a read
    /// only the published policy, the picture, the liveness, the reader
    /// count and the normal camera, and the other published values are
    /// pinned against both ends by
    /// `an_awaited_or_overdue_end_against_each_published_value`.
    fn every_facts() -> impl Iterator<Item = Facts> {
        facts_published(&PUBLISHED).chain(facts_with_an_end())
    }

    /// The facts of `facts_published(&[None])` with the camera's end awaited,
    /// then overdue: the part of `every_facts` that sweeps rule 3a.
    fn facts_with_an_end() -> impl Iterator<Item = Facts> {
        [CameraEnd::Awaited, CameraEnd::Overdue]
            .into_iter()
            .flat_map(|camera_end| {
                facts_published(&[None]).map(move |facts| Facts {
                    camera_end,
                    ..facts
                })
            })
    }

    /// How many facts `every_facts` gives: each published value once, and
    /// nothing published twice more, once per end awaited or overdue.
    const EVERY_FACTS: usize = (PUBLISHED.len() + 2) * FACTS_PER_PUBLISHED;

    /// Every value `every_facts` gives the last published frame's policy.
    const PUBLISHED: [Option<PolicyOutput>; 4] = [None, COVERED, Some(AS_IS), Some(NOT_COVERING)];

    /// How many facts `facts_published` gives for one published value:
    /// `every_facts` gives six times as many ([`EVERY_FACTS`]).
    const FACTS_PER_PUBLISHED: usize = 2 * 2 * 2 * 383_616;

    /// The part of `every_facts` whose published policy is one of
    /// `published`: the same facts in the same order, so the parts of a
    /// split sweep cover exactly the whole.
    fn facts_published(published: &[Option<PolicyOutput>]) -> impl Iterator<Item = Facts> {
        let pairs = picture_pairs();
        let liveness = [Liveness::NotStarted, Liveness::Stopped, Liveness::Live];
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
        let access = [None, Some(Access::Pending)];
        let count = 3
            * pairs.len()
            * published.len()
            * 3
            * sessions.len()
            * 3
            * 2
            * 2
            * 2
            * 2
            * 2
            * 4
            * 2
            * 2;
        assert_eq!(count, published.len() * FACTS_PER_PUBLISHED);
        (0..count).map(move |mut i| {
            let (garim_camera_app, normal_camera_app) = pick(&names, &mut i);
            let (picture, composed) = pick(&pairs, &mut i);
            let (can_reopen, reopening) = pick(&REOPEN_FACTS, &mut i);
            let access = pick(&access, &mut i);
            Facts {
                liveness: pick(&liveness, &mut i),
                picture,
                composed,
                published: pick(published, &mut i),
                readers: pick(&READERS, &mut i),
                reader_lately: pick(&[false, true], &mut i),
                session: pick(&sessions, &mut i),
                capture_error: pick(&errors, &mut i),
                inference_failed: pick(&[false, true], &mut i),
                start_failed: pick(&[false, true], &mut i),
                transport_start_failed: pick(&[false, true], &mut i),
                refused_long: false,
                normal_camera_in_use: pick(&[false, true], &mut i),
                garim_camera_app,
                normal_camera_app,
                start_failure: None,
                // Changes the stopped row's strip only; added on its own.
                stopped_on_detector: false,
                camera_unavailable: false,
                // Swept with the camera rows in `recovery_sweep`.
                camera_silent: false,
                can_reopen,
                reopening,
                access,
                // No row reads it: fixed, so the sweep does not double.
                loop_exists_or_starting: false,
                cameras_listed: 0,
                // Swept with the camera rows in `recovery_sweep`.
                chosen_camera_not_found: false,
                camera_outdated: false,
                // Changes the face-covered strip only; swept on its own.
                mask_note: None,
                // Changes three rows' strips only; swept on its own.
                background_note: None,
                // Changes the face-covered strip only; swept on its own.
                background_note_leads: false,
                // Changes two rows' strips only; swept on its own.
                guide: false,
                // Changes two rows' strips only; swept on its own.
                cannot_update: false,
                // Changes two rows' strips only; swept on its own.
                update_not_installed: false,
                // Changes two rows' strips only; swept on its own.
                own_note: None,
                update_notice: None,
                replaced: crate::keeper::Replaced::default(),
                tray_unconfirmed: false,
                // Swept by `every_facts` with nothing published only.
                camera_end: CameraEnd::NotAwaited,
            }
        })
    }

    /// Every (`can_reopen`, `reopening`) pair.
    const REOPEN_FACTS: [(bool, bool); 4] =
        [(false, false), (true, false), (false, true), (true, true)];

    /// The design's decision table, written out again so a wrong order in
    /// `window_row` disagrees with it.
    fn expected_row(f: &Facts) -> Row {
        let reader = f.readers != Readers::NoReader || f.reader_lately;
        let live = f.liveness == Liveness::Live;
        if f.published == Some(NOT_COVERING) && reader {
            return if live {
                Row::NotCoveringSent
            } else {
                Row::NotCoveringLastSent
            };
        }
        let sent_as_is = f.published == Some(AS_IS) && reader;
        if !sent_as_is && f.picture == Some(NOT_COVERING) && live {
            return Row::NotCoveringShownHere;
        }
        let permission_off = f.capture_error == Some(CaptureErrorKind::Permission);
        match (
            sent_as_is,
            f.liveness,
            f.picture == Some(AS_IS),
            f.normal_camera_in_use,
            permission_off,
            f.start_failed,
            f.session,
            f.transport_start_failed,
            reader,
            f.inference_failed,
        ) {
            (true, Liveness::Live, ..) => Row::BareFaceSent,
            (true, ..) => Row::BareFaceLastSent,
            (_, Liveness::Live, true, ..) => Row::BareFaceShownHere,
            (_, _, _, true, ..) => Row::NormalCameraInUse,
            _ if f.camera_end == CameraEnd::Overdue => Row::CameraNotReleased,
            _ if f.camera_end == CameraEnd::Awaited => Row::ClosingCamera,
            (_, _, _, _, true, ..) if f.access == Some(Access::Pending) => Row::CameraAccessAsking,
            (_, _, _, _, true, ..) => Row::CameraPermissionOff,
            (_, Liveness::Stopped, ..) | (_, _, _, _, _, true, ..) => Row::Stopped,
            (_, Liveness::NotStarted, ..)
            | (.., SessionState::NotStarted, _, _, _)
            | (.., SessionState::NotFeeding, false, _, _) => Row::Starting,
            (.., SessionState::DriverAbsent, _, _, _) => Row::GarimCameraMissing,
            (.., SessionState::NotFeeding, true, _, _) => Row::NotFeeding,
            (.., SessionState::NotOwner, _, true, _) => Row::OtherFeeder,
            (.., true) => Row::InferenceUnavailable,
            _ => expected_policy_row(f.picture.or(f.composed)),
        }
    }

    fn expected_policy_row(policy: Option<PolicyOutput>) -> Row {
        use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
        use PolicyOutput::{Covered, FaceNotFound, Holding, Neutral, NoPerson};
        match policy {
            Some(Covered | Holding) => Row::FaceCovered,
            Some(FaceNotFound(StrongBlur)) => Row::FaceNotFoundBlurred,
            Some(FaceNotFound(WholeFrameCover)) => Row::FaceNotFoundSolid,
            Some(FaceNotFound(ShowAsIs)) => Row::BareFaceShownHere,
            Some(PolicyOutput::NotCovering) => Row::NotCoveringShownHere,
            Some(FaceNotFound(FaceLostSetting::Freeze)) => Row::FaceNotFoundFrozen,
            Some(NoPerson) => Row::NoPerson,
            Some(Neutral) | None => Row::Preparing,
        }
    }

    /// The badge's nameless identifier and the name a row must show; the
    /// `-with-app` form is shown exactly when that name is known. The Garim
    /// Camera application is named only while a reader may hold frames.
    fn expected_badge(row: Row, input: &Facts) -> (&'static str, Option<&AppName>) {
        let reader = input.readers != Readers::NoReader || input.reader_lately;
        let garim_app = input.garim_camera_app.as_ref().filter(|_| reader);
        let (base, app) = match row {
            Row::FaceCovered => ("state-badge-face-covered", garim_app),
            Row::NormalCameraInUse => (
                "state-badge-normal-camera",
                input.normal_camera_app.as_ref(),
            ),
            Row::CameraPermissionOff | Row::GarimCameraMissing => {
                ("state-badge-setup-needed", None)
            }
            Row::Resting => ("state-badge-resting", None),
            Row::Previewing => ("state-badge-previewing", None),
            Row::ClosingCamera => ("state-badge-closing-camera", None),
            Row::CameraNotReleased => ("state-badge-camera-not-released", None),
            Row::FaceNotFoundBlurred
            | Row::FaceNotFoundSolid
            | Row::FaceNotFoundFrozen
            | Row::BareFaceSent => ("state-badge-looking-for-face", garim_app),
            Row::BareFaceShownHere => ("state-badge-looking-for-face", None),
            Row::NotCoveringSent => ("state-badge-not-covering", garim_app),
            Row::NotCoveringShownHere => ("state-badge-not-covering", None),
            Row::BareFaceLastSent | Row::NotCoveringLastSent | Row::Stopped => {
                ("state-badge-stopped", None)
            }
            Row::Starting | Row::CameraAccessAsking => ("state-badge-preparing", None),
            Row::Preparing => ("state-badge-preparing", garim_app),
            Row::NoPerson => ("state-badge-no-person", garim_app),
            Row::OtherFeeder => ("state-badge-other-feeder", None),
            Row::NotFeeding => ("state-badge-not-connected", None),
            Row::InferenceUnavailable | Row::CoverNotStarted => ("state-badge-cannot-cover", None),
            Row::CameraCannotOpen | Row::CameraFormatUnusable => ("state-badge-check-camera", None),
            Row::ChosenCameraAbsent => ("state-badge-chosen-camera-absent", None),
            Row::NoCamera => ("state-badge-no-camera", None),
        };
        (base, app)
    }

    /// Every identifier a view returns, split by whether it came with a name.
    /// Short lists rather than hash sets: hashing on every one of the
    /// exhaustive test's inputs takes seconds in a debug build.
    #[derive(Default)]
    struct ReturnedIds {
        plain: Vec<&'static str>,
        named: Vec<&'static str>,
    }

    fn note(ids: &mut Vec<&'static str>, id: &'static str) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }

    impl ReturnedIds {
        fn add_message(&mut self, message: &Message) {
            let id = message.id();
            let takes_app = id.ends_with("-with-app") || id == "state-strip-normal-camera";
            assert_eq!(message.app().is_some(), takes_app, "{id}");
            match message.app() {
                Some(_) => note(&mut self.named, message.id()),
                None => note(&mut self.plain, message.id()),
            }
        }

        fn add_view(&mut self, shown: &StateView) {
            self.add_message(&shown.badge);
            match &shown.picture {
                Picture::Preview { strip } | Picture::Nothing { strip } => {
                    strip.iter().for_each(|m| self.add_message(m));
                }
                Picture::Panel { title, body } => {
                    note(&mut self.plain, title);
                    note(&mut self.plain, body);
                }
            }
            if let Some(action) = shown.action {
                note(&mut self.plain, action.label_id());
            }
        }
    }

    /// A bare face, or a frame planned with covering off, is on screen or
    /// may be held by a reader.
    fn bare_face(input: &Facts, row: Row) -> bool {
        let reader = input.readers != Readers::NoReader || input.reader_lately;
        let rule_16_reached = expected_policy_row(input.composed) == row;
        let uncovered =
            |policy: Option<PolicyOutput>| policy == Some(AS_IS) || policy == Some(NOT_COVERING);
        (uncovered(input.published) && reader)
            || (uncovered(input.picture) && input.liveness == Liveness::Live)
            || (input.picture.is_none() && uncovered(input.composed) && rule_16_reached)
    }

    /// The action the design gives `row` under `input`, written out again:
    /// the permission row's and the normal camera's own, and 다시 시도 on
    /// the six rows of a failed start with no live loop, and on a live
    /// loop's camera row when the loop can reopen its camera.
    fn expected_action(row: Row, input: &Facts) -> Option<Action> {
        let failed_with_no_loop = input.start_failed && input.liveness != Liveness::Live;
        let live = input.liveness == Liveness::Live && !input.start_failed;
        match row {
            Row::CameraPermissionOff => Some(Action::OpenCameraSettings),
            Row::NormalCameraInUse => Some(Action::HowToSwitch),
            Row::CameraCannotOpen
            | Row::NoCamera
            | Row::CoverNotStarted
            | Row::Stopped
            | Row::BareFaceLastSent
            | Row::NotCoveringLastSent
                if failed_with_no_loop =>
            {
                Some(Action::TryAgain)
            }
            Row::CameraCannotOpen if live && input.can_reopen => Some(Action::TryAgain),
            Row::ChosenCameraAbsent => Some(Action::ChooseCamera),
            _ => None,
        }
    }

    /// The view's picture and action, from facts outside the row table: a
    /// preview only for a live loop, a panel only for the permission row.
    fn assert_layout(shown: &StateView, row: Row, input: &Facts) {
        let live = input.liveness == Liveness::Live && !input.start_failed;
        assert_eq!(shown.action, expected_action(row, input), "{input:?}");
        let panel = matches!(shown.picture, Picture::Panel { .. });
        assert_eq!(panel, row == Row::CameraPermissionOff, "{input:?}");
        let nothing = matches!(shown.picture, Picture::Nothing { .. });
        let expect_nothing = !panel
            && (matches!(
                row,
                Row::BareFaceLastSent
                    | Row::NotCoveringLastSent
                    | Row::Stopped
                    | Row::Starting
                    | Row::CameraAccessAsking
            ) || !live
                || (matches!(row, Row::BareFaceShownHere | Row::NotCoveringShownHere)
                    && input.picture.is_none()));
        assert_eq!(nothing, expect_nothing, "{input:?}");
        if row == Row::CameraAccessAsking {
            let asking = Some(Message::plain(ASKING));
            assert_eq!(
                shown.picture,
                Picture::Nothing { strip: asking },
                "{input:?}"
            );
        }
        if matches!(shown.picture, Picture::Preview { .. }) {
            assert!(live, "{input:?}");
        }
        if row == Row::NotFeeding {
            let strip = Message::plain("state-strip-not-feeding");
            assert_eq!(shown.strip(), Some(&strip), "{input:?}");
        }
    }

    /// The checks on one view against the expected row.
    fn assert_view(shown: &StateView, row: Row, input: &Facts) {
        assert_eq!(shown.row, row, "{input:?}");
        assert_layout(shown, row, input);
        let (badge_base, badge_app) = expected_badge(row, input);
        let badge_id = shown.badge.id();
        match badge_app {
            Some(_) => assert_eq!(badge_id.strip_suffix("-with-app"), Some(badge_base)),
            None => assert_eq!(badge_id, badge_base, "{input:?}"),
        }
        assert_eq!(shown.badge.app(), badge_app, "{input:?}");
        let bare_rows = [
            Row::BareFaceSent,
            Row::BareFaceLastSent,
            Row::BareFaceShownHere,
            Row::NotCoveringSent,
            Row::NotCoveringLastSent,
            Row::NotCoveringShownHere,
        ];
        let warned = shown.bare_output_warning().is_some();
        assert_eq!(warned, bare_rows.contains(&row), "{input:?}");
        if bare_face(input, row) {
            assert!(warned, "{input:?}");
            assert_eq!(shown.tone, Tone::Warning, "{input:?}");
        }
        assert_eq!(shown.tone == Tone::Positive, row == Row::FaceCovered);
        if row == Row::FaceCovered {
            assert_eq!(input.liveness, Liveness::Live, "{input:?}");
            // Another program's frames reach a reader; with none, the
            // window says what its own picture is.
            let nobody_reads = input.readers == Readers::NoReader && !input.reader_lately;
            assert!(
                matches!(input.session, SessionState::Owner | SessionState::Unknown)
                    || (input.session == SessionState::NotOwner && nobody_reads),
                "{input:?}"
            );
            assert!(!input.start_failed && !input.inference_failed, "{input:?}");
            assert!(!bare_face(input, row), "{input:?}");
        }
    }

    /// Rule 3a: an awaited end reads "closing the camera" with no strip, an
    /// overdue one reads "camera not released" with its strip in the
    /// caution tone; neither draws a picture. A permission error the
    /// stopping loop stood on is hidden while they stand.
    #[test]
    fn the_window_shows_closing_the_camera_behind_an_awaited_end_and_not_released_when_overdue() {
        let closing = plain_view(
            Row::ClosingCamera,
            "state-badge-closing-camera",
            Tone::Neutral,
            nothing(None),
        );
        let not_released = plain_view(
            Row::CameraNotReleased,
            "state-badge-camera-not-released",
            Tone::Warning,
            nothing(Some("state-strip-camera-not-released")),
        );
        for capture_error in [None, Some(CaptureErrorKind::Permission)] {
            let base = Facts {
                capture_error,
                ..facts()
            };
            assert_eq!(view(&stopping(&base, CameraEnd::Awaited)), closing);
            assert_eq!(view(&stopping(&base, CameraEnd::Overdue)), not_released);
        }
        assert_eq!(
            window_row(&stopping(&facts(), CameraEnd::NotAwaited)),
            Row::Stopped
        );
    }

    /// The keeper is inside the camera's end and could not act on a press,
    /// so neither row offers anything, whatever else the facts say.
    #[test]
    fn the_not_released_row_offers_no_action() {
        for end in [CameraEnd::Awaited, CameraEnd::Overdue] {
            for start_failed in [false, true] {
                let input = Facts {
                    start_failed,
                    can_reopen: true,
                    ..stopping(&facts(), end)
                };
                for camera_group in [false, true] {
                    let shown = window_view(&input, camera_group);
                    assert_eq!(shown.action, None, "{end:?} {start_failed} {camera_group}");
                }
            }
        }
    }

    /// The sweep reads the camera's end with nothing published only: here
    /// each published value against both ends. Only a frame a reader may
    /// hold that went out uncovered outranks rule 3a.
    #[test]
    fn an_awaited_or_overdue_end_against_each_published_value() {
        use CameraEnd::{Awaited, Overdue};
        let (closing, not_released) = (Row::ClosingCamera, Row::CameraNotReleased);
        let (last_as_is, last_off) = (Row::BareFaceLastSent, Row::NotCoveringLastSent);
        // (published, readers, end, row)
        let table = [
            (None, Readers::Reading, Awaited, closing),
            (None, Readers::Reading, Overdue, not_released),
            (COVERED, Readers::Reading, Awaited, closing),
            (COVERED, Readers::Reading, Overdue, not_released),
            (Some(AS_IS), Readers::Reading, Awaited, last_as_is),
            (Some(AS_IS), Readers::Reading, Overdue, last_as_is),
            (Some(AS_IS), Readers::Unknown, Overdue, last_as_is),
            (Some(AS_IS), Readers::NoReader, Awaited, closing),
            (Some(AS_IS), Readers::NoReader, Overdue, not_released),
            (Some(NOT_COVERING), Readers::Reading, Awaited, last_off),
            (Some(NOT_COVERING), Readers::Reading, Overdue, last_off),
            (Some(NOT_COVERING), Readers::NoReader, Awaited, closing),
            (Some(NOT_COVERING), Readers::NoReader, Overdue, not_released),
        ];
        for (published, readers, end, row) in table {
            let input = Facts {
                published,
                readers,
                ..stopping(&facts(), end)
            };
            assert_eq!(window_row(&input), row, "{input:?}");
            assert_eq!(expected_row(&input), row, "{input:?}");
        }
    }

    #[test]
    fn every_fact_maps_to_one_row_and_bare_output_always_warns() {
        let mut returned = ReturnedIds::default();
        let mut count = 0;
        for input in every_facts() {
            let row = window_row(&input);
            assert_eq!(row, expected_row(&input), "{input:?}");
            let shown = view(&input);
            assert_view(&shown, row, &input);
            returned.add_view(&shown);
            count += 1;
        }
        assert_eq!(count, EVERY_FACTS);
        // The recovery rows' facts are swept on their own, below, with and
        // without the camera group shown.
        for input in recovery_facts(&facts()) {
            for camera_group in [false, true] {
                returned.add_view(&window_view(&input, camera_group));
            }
        }
        // The mask notes are set by the window's clock, not swept above.
        for note in MASK_NOTES {
            let input = Facts {
                mask_note: Some(note),
                ..facts()
            };
            returned.add_view(&window_view(&input, false));
        }
        // The background notes are set by the window's pass, not swept above.
        for (note, _) in BACKGROUND_NOTES {
            let input = Facts {
                background_note: Some(note),
                ..facts()
            };
            returned.add_view(&window_view(&input, false));
        }
        // The guide's sentence is set by the window's pass, not swept above.
        let guided = Facts {
            readers: Readers::NoReader,
            guide: true,
            ..facts()
        };
        returned.add_view(&window_view(&guided, false));
        // So is the sentence that this copy cannot update itself.
        returned.add_view(&window_view(&cannot_update(guided.clone()), false));
        // And the sentence that an announced update was not installed.
        returned.add_view(&window_view(&not_installed(guided), false));
        // The own picture's notes are set by the window's pass too.
        for (note, _) in every_own_note() {
            returned.add_view(&window_view(&owned(note, facts()), false));
        }
        // So is the reason a replaced setting is not in effect.
        returned.add_view(&window_view(&replaced(facts(), true, false, true), false));
        let blurred = replaced(showing(BLUR), false, true, true);
        returned.add_view(&window_view(&blurred, false));
        // The detector's stop changes the stopped row's strip only.
        let on_detector = Facts {
            liveness: Liveness::Stopped,
            stopped_on_detector: true,
            ..facts()
        };
        returned.add_view(&window_view(&on_detector, false));
        // The resting and previewing badges are the tray's words, never a
        // window's.
        returned.add_message(&badge_for(Row::Resting, &facts()));
        returned.add_message(&badge_for(Row::Previewing, &facts()));
        // No identifier comes both with and without a name, and the list
        // holds exactly the identifiers returned and the close label, each
        // once.
        let plain: HashSet<_> = returned.plain.into_iter().collect();
        let named: HashSet<_> = returned.named.into_iter().collect();
        assert!(plain.is_disjoint(&named));
        let mut all_returned: HashSet<_> = plain.union(&named).copied().collect();
        assert!(all_returned.insert(STRIP_CLOSE_ID));
        let listed: HashSet<_> = STATE_IDS.iter().copied().collect();
        assert_eq!(listed.len(), STATE_IDS.len(), "STATE_IDS has a duplicate");
        assert_eq!(all_returned, listed);
    }

    // The recovery rows.

    const CANNOT_OPEN: &str = "state-strip-cannot-open-camera";

    #[test]
    fn a_start_that_could_not_open_the_camera_says_check_camera_without_a_picture() {
        let expected = StateView {
            action: Some(Action::TryAgain),
            ..plain_view(
                Row::CameraCannotOpen,
                "state-badge-check-camera",
                Tone::Warning,
                nothing(Some(CANNOT_OPEN)),
            )
        };
        assert_eq!(
            view(&failed_start(StartFailure::CameraUnavailable)),
            expected
        );
    }

    #[test]
    fn a_running_loop_on_an_unavailable_camera_says_check_camera_over_its_picture() {
        let expected = plain_view(
            Row::CameraCannotOpen,
            "state-badge-check-camera",
            Tone::Warning,
            preview(Some(CANNOT_OPEN)),
        );
        assert_eq!(view(&camera_unavailable()), expected);
    }

    #[test]
    fn a_start_on_an_unusable_format_says_check_camera_without_a_picture() {
        let expected = plain_view(
            Row::CameraFormatUnusable,
            "state-badge-check-camera",
            Tone::Warning,
            nothing(Some("state-strip-camera-format")),
        );
        assert_eq!(view(&failed_start(StartFailure::CameraFormat)), expected);
    }

    #[test]
    fn a_start_whose_detector_failed_says_it_cannot_cover_without_a_picture() {
        let expected = StateView {
            action: Some(Action::TryAgain),
            ..plain_view(
                Row::CoverNotStarted,
                "state-badge-cannot-cover",
                Tone::Warning,
                nothing(Some("state-strip-cover-not-started")),
            )
        };
        assert_eq!(view(&failed_start(StartFailure::Detector)), expected);
    }

    #[test]
    fn a_start_that_found_no_camera_shows_the_no_camera_row() {
        let expected = StateView {
            action: Some(Action::TryAgain),
            ..plain_view(
                Row::NoCamera,
                "state-badge-no-camera",
                Tone::Warning,
                nothing(Some("state-strip-no-camera")),
            )
        };
        assert_eq!(view(&failed_start(StartFailure::NoCamera)), expected);
    }

    /// A running loop never carries a "no camera" start failure; were one
    /// left standing, the live loop's rules still decide, and a camera that
    /// went away under it reads the camera row.
    #[test]
    fn a_live_loop_never_shows_the_no_camera_row() {
        assert_eq!(window_row(&camera_unavailable()), Row::CameraCannotOpen);
        let stale = Facts {
            start_failure: Some(StartFailure::NoCamera),
            ..camera_unavailable()
        };
        assert_eq!(window_row(&stale), Row::CameraCannotOpen);
        let stale_failed = Facts {
            start_failed: true,
            ..stale
        };
        assert_eq!(window_row(&stale_failed), Row::Stopped);
    }

    #[test]
    fn a_bare_face_frame_outranks_the_no_camera_row() {
        for readers in [Readers::Reading, Readers::Unknown] {
            let input = Facts {
                published: Some(AS_IS),
                readers,
                ..failed_start(StartFailure::NoCamera)
            };
            let shown = view(&input);
            assert_eq!(shown.row, Row::BareFaceLastSent, "{readers:?}");
            assert!(shown.bare_output_warning().is_some(), "{readers:?}");
        }
    }

    /// The recovery facts are five failed starts with no loop, two live
    /// loops on an unavailable camera (busy, and no usable picture), none
    /// of which can reopen, and the chosen camera not found with
    /// and without a loop: 다시 시도 is offered on the failed starts except
    /// the format's and the chosen camera's, 카메라 선택 on the chosen
    /// camera's rows, and nothing else.
    #[test]
    fn the_recovery_rows_cannot_be_closed_and_warn_of_no_bare_face() {
        for input in recovery_facts(&facts()) {
            let shown = view(&input);
            assert!(!strip_can_close(shown.row), "{:?}", shown.row);
            assert_eq!(shown.bare_output_warning(), None, "{:?}", shown.row);
            let expected = if shown.row == Row::ChosenCameraAbsent {
                Some(Action::ChooseCamera)
            } else {
                let offered = input.start_failed
                    && input.liveness != Liveness::Live
                    && shown.row != Row::CameraFormatUnusable;
                offered.then_some(Action::TryAgain)
            };
            assert_eq!(shown.action, expected, "{:?}", shown.row);
        }
        let rows: Vec<Row> = recovery_facts(&facts()).iter().map(window_row).collect();
        assert_eq!(
            rows.iter()
                .filter(|row| **row == Row::ChosenCameraAbsent)
                .count(),
            2
        );
    }

    // The chosen camera.

    const CHOSEN_ABSENT: &str = "state-strip-chosen-camera-absent";

    #[test]
    fn chosen_camera_absent_row_offers_only_choose_camera() {
        let expected = |picture| StateView {
            action: Some(Action::ChooseCamera),
            ..plain_view(
                Row::ChosenCameraAbsent,
                "state-badge-chosen-camera-absent",
                Tone::Warning,
                picture,
            )
        };
        for camera_group in [false, true] {
            let failed = window_view(&chosen_absent_start(), camera_group);
            assert_eq!(failed, expected(nothing(Some(CHOSEN_ABSENT))));
            let live = window_view(&chosen_absent_live(), camera_group);
            assert_eq!(live, expected(preview(Some(CHOSEN_ABSENT))));
            let reopenable = Facts {
                can_reopen: true,
                ..chosen_absent_live()
            };
            let shown = window_view(&reopenable, camera_group);
            assert_eq!(shown.action, Some(Action::ChooseCamera));
        }
        assert_eq!(
            Action::ChooseCamera.label_id(),
            "state-action-choose-camera"
        );
    }

    /// The fact is false for the default camera, so a start that found no
    /// camera to open there keeps the general row and its 다시 시도.
    #[test]
    fn a_not_found_start_on_the_default_camera_keeps_the_cannot_open_row() {
        let shown = view(&failed_start(StartFailure::CameraUnavailable));
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.action, Some(Action::TryAgain));
    }

    #[test]
    fn the_format_row_offers_choose_camera_only_when_the_group_would_show() {
        let format = failed_start(StartFailure::CameraFormat);
        assert_eq!(window_view(&format, false).action, None);
        let shown = window_view(&format, true);
        assert_eq!(shown.row, Row::CameraFormatUnusable);
        assert_eq!(shown.action, Some(Action::ChooseCamera));
    }

    /// Rule 14's new row never sits over a covered picture: the policy's
    /// row stands, as without the fact.
    #[test]
    fn a_live_chosen_camera_not_found_under_a_covered_picture_keeps_the_policy_row() {
        for picture in [COVERED, Some(BLUR), Some(PolicyOutput::NoPerson)] {
            let input = Facts {
                picture,
                composed: Some(PolicyOutput::Neutral),
                ..chosen_absent_live()
            };
            let without = Facts {
                chosen_camera_not_found: false,
                camera_unavailable: false,
                ..input.clone()
            };
            assert_eq!(window_row(&input), window_row(&without), "{input:?}");
            assert_ne!(window_row(&input), Row::ChosenCameraAbsent);
        }
    }

    #[test]
    fn a_chosen_camera_not_found_while_reopening_reads_starting() {
        let input = Facts {
            can_reopen: true,
            reopening: true,
            ..chosen_absent_live()
        };
        assert_eq!(window_row(&input), Row::Starting);
        assert_eq!(view(&input).action, None);
    }

    #[test]
    fn a_chosen_camera_not_found_with_the_driver_absent_reads_garim_camera_missing() {
        let input = Facts {
            session: SessionState::DriverAbsent,
            ..chosen_absent_live()
        };
        assert_eq!(window_row(&input), Row::GarimCameraMissing);
    }

    /// The rules above the failed-start rows still win: a bare face sent,
    /// the normal camera, the permission panel.
    #[test]
    fn a_chosen_camera_not_found_never_outranks_a_rule_above_it() {
        let sent = Facts {
            published: Some(AS_IS),
            ..chosen_absent_start()
        };
        assert_eq!(window_row(&sent), Row::BareFaceLastSent);
        let normal = Facts {
            normal_camera_in_use: true,
            ..chosen_absent_start()
        };
        assert_eq!(window_row(&normal), Row::NormalCameraInUse);
    }

    // The camera group.

    use crate::keeper::{CameraEntry, Listing, camera_list};
    use garim_capture::{Device, DeviceId};

    fn device(id: &str, name: &str) -> Device {
        Device {
            id: DeviceId(id.to_owned()),
            name: name.to_owned(),
        }
    }

    fn list_of(devices: &[(&str, &str)], default: Option<&str>) -> CameraList {
        camera_list(Listing {
            entries: devices.iter().map(|(id, name)| device(id, name)).collect(),
            default: default.map(|id| DeviceId(id.to_owned())),
        })
    }

    fn chosen(id: &str, name: &str) -> CameraChoice {
        CameraChoice::Chosen {
            id: DeviceId(id.to_owned()),
            name: name.to_owned(),
        }
    }

    /// The window's word for a camera with no name, as in English.
    const UNNAMED: &str = "Unnamed camera";

    /// The window's strings as `Strings` would give them, in English.
    fn items(list: Option<&CameraList>, stored: &CameraChoice) -> CameraItems {
        camera_items(
            list,
            stored,
            UNNAMED,
            |resolved| match resolved {
                Some(name) => format!("Default camera ({name})"),
                None => "Default camera".to_owned(),
            },
            |name| format!("{name} · not connected"),
        )
    }

    #[test]
    fn the_camera_group_shows_for_two_cameras_or_any_stored_choice() {
        let one = list_of(&[("a", "Desk")], None);
        let two = list_of(&[("a", "Desk"), ("b", "Room")], Some("a"));
        let auto = CameraChoice::Automatic;
        assert!(!camera_group(None, false, &auto), "no list");
        assert!(
            !camera_group(None, false, &chosen("a", "Desk")),
            "no listing yet"
        );
        assert!(
            !camera_group(Some(&one), true, &auto),
            "one camera, default"
        );
        assert!(camera_group(Some(&two), true, &auto), "two cameras");
        assert!(
            camera_group(Some(&one), true, &chosen("z", "Gone")),
            "absent"
        );
        // The id matches, the name does not: absent too.
        assert!(camera_group(Some(&one), true, &chosen("a", "Other")));
    }

    #[test]
    fn a_stored_chosen_camera_that_is_the_only_one_listed_still_shows_the_group() {
        let one = list_of(&[("a", "Desk")], None);
        assert!(camera_group(Some(&one), true, &chosen("a", "Desk")));
        let shown = items(Some(&one), &chosen("a", "Desk"));
        assert_eq!(shown.labels, ["Default camera", "Desk"]);
        assert_eq!(shown.chosen, 1);
    }

    /// A listing was made and gave no list (none connected, or no access):
    /// the user can still go back to the default camera.
    #[test]
    fn a_stored_chosen_camera_with_no_camera_listed_still_shows_the_group() {
        let stored = chosen("a", "Desk");
        assert!(camera_group(None, true, &stored));
        let shown = items(None, &stored);
        assert_eq!(shown.labels, ["Default camera", "Desk · not connected"]);
        assert_eq!(shown.chosen, 1);
        assert_eq!(shown.choices, [CameraChoice::Automatic, stored]);
    }

    #[test]
    fn the_default_item_names_the_resolved_camera() {
        let two = list_of(&[("a", "Desk"), ("b", "Room")], Some("b"));
        let shown = items(Some(&two), &CameraChoice::Automatic);
        assert_eq!(shown.labels, ["Default camera (Room)", "Desk", "Room"]);
        assert_eq!(shown.chosen, 0);
        let unresolved = list_of(&[("a", "Desk"), ("b", "Room")], None);
        let shown = items(Some(&unresolved), &CameraChoice::Automatic);
        assert_eq!(shown.labels[0], "Default camera");
    }

    #[test]
    fn repeated_names_get_counters_in_the_group() {
        let twins = list_of(&[("a", "Cam"), ("b", "Cam")], None);
        let shown = items(Some(&twins), &CameraChoice::Automatic);
        assert_eq!(shown.labels, ["Default camera", "Cam", "Cam (2)"]);
    }

    /// The B2 round trip, by value: the source opens a chosen camera only
    /// when an entry of its listing has both that id and that name
    /// (`tests/source.rs`, `chosen_opens_only_when_id_and_name_both_match_the_listing`),
    /// so every choice the group makes must carry the device's name as
    /// listed, never the cut or numbered label.
    #[test]
    fn a_choice_made_from_a_long_or_repeated_name_carries_the_listed_name() {
        let long = "L".repeat(LABEL_CHARS + 10);
        let devices = [("a", long.as_str()), ("b", "Cam"), ("c", "Cam")];
        let listing: Vec<Device> = devices.iter().map(|(id, name)| device(id, name)).collect();
        let list = list_of(&devices, None);
        let shown = items(Some(&list), &CameraChoice::Automatic);
        assert_eq!(shown.labels[1], "L".repeat(LABEL_CHARS), "the label is cut");
        assert_eq!(shown.labels[3], "Cam (2)");
        for (index, listed) in listing.iter().enumerate() {
            let choice = choice_at(index + 1, &shown).expect("an item per camera");
            let accepted = matches!(
                &choice,
                CameraChoice::Chosen { id, name } if *id == listed.id && *name == listed.name
            );
            assert!(accepted, "item {index} does not match its listed device");
            // Stored again, it is that camera's item, not an absent one.
            let again = items(Some(&list), &choice);
            assert_eq!(again.chosen, index + 1);
            assert_eq!(again.labels.len(), 4);
        }
    }

    #[test]
    fn an_absent_chosen_camera_is_listed_last_and_selected() {
        let two = list_of(&[("a", "Desk"), ("b", "Room")], Some("a"));
        let long = "G".repeat(LABEL_CHARS + 5);
        let stored = chosen("z", &long);
        let shown = items(Some(&two), &stored);
        let cut: String = long.chars().take(LABEL_CHARS).collect();
        assert_eq!(
            shown.labels,
            [
                "Default camera (Desk)".to_owned(),
                "Desk".to_owned(),
                "Room".to_owned(),
                format!("{cut} · not connected"),
            ]
        );
        assert_eq!(shown.chosen, 3);
        assert_eq!(choice_at(3, &shown), Some(stored));
        assert_eq!(choice_at(4, &shown), None);
        assert_eq!(choice_at(0, &shown), Some(CameraChoice::Automatic));
    }

    /// A camera whose id or name the settings file could not keep is not
    /// offered: chosen, it would work for this run only. The default still
    /// names the camera it resolves to when an entry before it was left out.
    #[test]
    fn a_camera_over_the_stored_bound_is_not_offered() {
        let bound = crate::settings::MAX_CAMERA_BYTES;
        let long_name = "N".repeat(bound + 1);
        let long_id = "i".repeat(bound + 1);
        let devices = [
            ("a", long_name.as_str()),
            (long_id.as_str(), "Long id"),
            ("b", "Desk"),
            ("c", "Room"),
        ];
        let list = list_of(&devices, Some("c"));
        let shown = items(Some(&list), &CameraChoice::Automatic);
        assert_eq!(shown.labels, ["Default camera (Room)", "Desk", "Room"]);
        assert_eq!(
            shown.choices[1..],
            [chosen("b", "Desk"), chosen("c", "Room")]
        );
        // The default itself over the bound: not named, as not offered.
        let list = list_of(&devices, Some("a"));
        let shown = items(Some(&list), &CameraChoice::Automatic);
        assert_eq!(shown.labels, ["Default camera", "Desk", "Room"]);
        // At the bound exactly: offered.
        let at = "M".repeat(bound);
        let list = list_of(&[("a", at.as_str()), ("b", "Desk")], None);
        assert_eq!(items(Some(&list), &CameraChoice::Automatic).labels.len(), 3);
    }

    /// An entry built by hand: the item is labelled from its name and
    /// chooses that name.
    #[test]
    fn an_item_is_labelled_from_the_entrys_name_and_chooses_it() {
        let list = CameraList {
            entries: vec![CameraEntry {
                id: DeviceId("a".to_owned()),
                name: "Listed name".to_owned(),
            }]
            .into_boxed_slice(),
            default: None,
        };
        let shown = items(Some(&list), &CameraChoice::Automatic);
        assert_eq!(shown.labels[1], "Listed name");
        assert_eq!(choice_at(1, &shown), Some(chosen("a", "Listed name")));
    }

    /// The labels of the listed cameras, after the default item.
    fn listed(devices: &[(&str, &str)]) -> Vec<String> {
        let list = list_of(devices, None);
        items(Some(&list), &CameraChoice::Automatic).labels[1..].to_vec()
    }

    #[test]
    fn an_unnamed_camera_reads_the_unnamed_label() {
        assert_eq!(listed(&[("a", "")]), [UNNAMED]);
    }

    #[test]
    fn two_unnamed_cameras_get_the_label_and_the_label_with_two() {
        let second = format!("{UNNAMED} (2)");
        assert_eq!(listed(&[("a", ""), ("b", "")]), [UNNAMED, &second]);
    }

    #[test]
    fn a_camera_named_like_the_unnamed_label_beside_an_unnamed_one_gets_a_distinct_label() {
        let second = format!("{UNNAMED} (2)");
        assert_eq!(listed(&[("a", UNNAMED), ("b", "")]), [UNNAMED, &second]);
        assert_eq!(listed(&[("a", ""), ("b", UNNAMED)]), [UNNAMED, &second]);
    }

    /// The select draws a control character as a space.
    #[test]
    fn a_name_of_only_spaces_or_control_characters_reads_the_unnamed_label() {
        for name in ["   ", "\u{1}", "\u{a0}", " \t\u{7f}"] {
            assert_eq!(listed(&[("a", name)]), [UNNAMED], "{name:?}");
        }
    }

    /// A stated limit: format characters are not examined.
    #[test]
    fn a_name_with_a_zero_width_character_keeps_its_own_label() {
        assert_eq!(listed(&[("a", "\u{200b}")]), ["\u{200b}"]);
    }

    #[test]
    fn a_name_blank_after_the_cut_reads_the_unnamed_label() {
        let name = format!("{}X", " ".repeat(LABEL_CHARS));
        assert_eq!(listed(&[("a", &name)]), [UNNAMED]);
    }

    #[test]
    fn the_default_item_names_an_unnamed_camera_by_its_label() {
        let list = list_of(&[("a", ""), ("b", "")], Some("b"));
        let shown = items(Some(&list), &CameraChoice::Automatic);
        assert_eq!(shown.labels[0], format!("Default camera ({UNNAMED} (2))"));
    }

    #[test]
    fn a_stored_unnamed_camera_that_is_not_listed_reads_the_label_in_the_absent_row() {
        let two = list_of(&[("a", "Desk"), ("b", "Room")], None);
        let blank_cut = format!("{}X", " ".repeat(LABEL_CHARS));
        for name in ["", blank_cut.as_str()] {
            let stored = chosen("z", name);
            let shown = items(Some(&two), &stored);
            assert_eq!(shown.labels[3], format!("{UNNAMED} · not connected"));
            assert_eq!(shown.choices[3], stored, "the stored name is kept");
        }
    }

    /// The absent row stands outside the listed cameras' numbering: beside
    /// a listed unnamed camera it reads the plain label, not "(2)".
    #[test]
    fn the_absent_row_is_not_numbered_against_the_listed_labels() {
        let list = list_of(&[("b", "")], None);
        let shown = items(Some(&list), &chosen("z", ""));
        assert_eq!(shown.labels[1], UNNAMED);
        assert_eq!(shown.labels[2], format!("{UNNAMED} · not connected"));
    }

    #[test]
    fn an_unnamed_cameras_choice_keeps_its_own_empty_name() {
        let list = list_of(&[("a", "Desk"), ("b", "")], None);
        let shown = items(Some(&list), &CameraChoice::Automatic);
        assert_eq!(choice_at(2, &shown), Some(chosen("b", "")));
        let again = items(Some(&list), &chosen("b", ""));
        assert_eq!(again.chosen, 2);
        assert_eq!(again.labels.len(), 3, "not an absent row");
    }

    /// `run` on devices with the ids "0", "1", … and `names`.
    fn with_indexed_ids<T>(names: &[&str], run: impl FnOnce(&[(&str, &str)]) -> T) -> T {
        let ids: Vec<String> = (0..names.len()).map(|index| index.to_string()).collect();
        let devices: Vec<(&str, &str)> = ids
            .iter()
            .map(String::as_str)
            .zip(names.iter().copied())
            .collect();
        run(&devices)
    }

    #[test]
    fn the_listed_labels_repeat_names_with_counters_and_cut_long_ones() {
        let long = "é".repeat(LABEL_CHARS + 6);
        let cut = "é".repeat(LABEL_CHARS);
        let long_other = format!("{cut}xyz");
        // A short name, and one that is that name's " (2)" label once cut.
        let short = "é".repeat(LABEL_CHARS - 4);
        let short_second = format!("{short} (2)");
        let cut_to_second = format!("{short_second}zzz");
        // (names, labels)
        let rows: [(&[&str], &[&str]); 11] = [
            (&[], &[]),
            (&["A", "B"], &["A", "B"]),
            (&["A", "B", "A", "A"], &["A", "B", "A (2)", "A (3)"]),
            (&["A"], &["A"]),
            (&[&long], &[&cut]),
            // Names equal once cut count as repeats.
            (&[&long, &long_other], &[&cut, &format!("{cut} (2)")]),
            (&[&long, &long], &[&cut, &format!("{cut} (2)")]),
            (&["A", "a"], &["A", "a"]),
            // A real "Cam (2)": the counter goes on until the label is new.
            (&["Cam (2)", "Cam", "Cam"], &["Cam (2)", "Cam", "Cam (3)"]),
            (
                &["Cam", "Cam", "Cam (2)"],
                &["Cam", "Cam (2)", "Cam (2) (2)"],
            ),
            // A name that equals a label already given only once it is cut.
            (
                &[&short, &short, &cut_to_second],
                &[&short, &short_second, &format!("{short_second} (2)")],
            ),
        ];
        for (names, labels) in rows {
            assert_eq!(with_indexed_ids(names, listed), labels, "{names:?}");
        }
    }

    /// The default item names the label of the camera the default's id
    /// resolves to, and no camera when that id is not listed.
    #[test]
    fn the_default_item_names_the_label_at_the_resolved_index() {
        let long = "é".repeat(LABEL_CHARS + 6);
        let cut = "é".repeat(LABEL_CHARS);
        // (names, default id, the default item's label)
        let rows: [(&[&str], &str, &str); 3] = [
            (&["A", "B"], "1", "Default camera (B)"),
            (&[&long], "0", &format!("Default camera ({cut})")),
            (&["A"], "9", "Default camera"),
        ];
        for (names, default, label) in rows {
            let shown = with_indexed_ids(names, |devices| {
                let list = list_of(devices, Some(default));
                items(Some(&list), &CameraChoice::Automatic)
            });
            assert_eq!(shown.labels[0], label, "{names:?}");
        }
    }

    /// The numbering rule alone, on the list's own fixtures.
    #[test]
    fn repeated_names_are_numbered_and_no_two_labels_are_equal() {
        let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        let rows: [(&[&str], &[&str]); 5] = [
            (&[], &[]),
            (&["A", "B"], &["A", "B"]),
            (&["A", "B", "A", "A"], &["A", "B", "A (2)", "A (3)"]),
            (&["Cam (2)", "Cam", "Cam"], &["Cam (2)", "Cam", "Cam (3)"]),
            (
                &["Cam", "Cam", "Cam (2)"],
                &["Cam", "Cam (2)", "Cam (2) (2)"],
            ),
        ];
        for (names, labels) in rows {
            let expected: Vec<String> = owned(labels);
            assert_eq!(numbered_labels(owned(names)), expected, "{names:?}");
        }
    }

    /// Every row, in the order of [`Row`]'s declaration.
    const ROWS: [Row; 29] = [
        Row::BareFaceSent,
        Row::BareFaceLastSent,
        Row::BareFaceShownHere,
        Row::NotCoveringSent,
        Row::NotCoveringLastSent,
        Row::NotCoveringShownHere,
        Row::NormalCameraInUse,
        Row::ClosingCamera,
        Row::CameraNotReleased,
        Row::CameraPermissionOff,
        Row::CameraAccessAsking,
        Row::Stopped,
        Row::Starting,
        Row::GarimCameraMissing,
        Row::NotFeeding,
        Row::OtherFeeder,
        Row::CameraCannotOpen,
        Row::ChosenCameraAbsent,
        Row::NoCamera,
        Row::CameraFormatUnusable,
        Row::CoverNotStarted,
        Row::InferenceUnavailable,
        Row::Resting,
        Row::Previewing,
        Row::FaceCovered,
        Row::FaceNotFoundBlurred,
        Row::FaceNotFoundSolid,
        Row::NoPerson,
        Row::Preparing,
    ];

    const LIVENESS: [Liveness; 3] = [Liveness::NotStarted, Liveness::Stopped, Liveness::Live];

    /// The rows 다시 시도 may be offered on after a failed start; the
    /// camera-format row is not one (retrying fails the same way). A live
    /// loop's camera row has its own rule, which needs `can_reopen`.
    const TRY_AGAIN_ROWS: [Row; 6] = [
        Row::CameraCannotOpen,
        Row::NoCamera,
        Row::CoverNotStarted,
        Row::Stopped,
        Row::BareFaceLastSent,
        Row::NotCoveringLastSent,
    ];

    #[test]
    fn try_again_is_offered_exactly_on_a_failed_start_of_the_six_rows() {
        for row in ROWS {
            for start_failed in [false, true] {
                for liveness in LIVENESS {
                    let input = Facts {
                        liveness,
                        start_failed,
                        ..facts()
                    };
                    let offered = action_for(row, &input, true) == Some(Action::TryAgain);
                    let expected =
                        TRY_AGAIN_ROWS.contains(&row) && start_failed && liveness != Liveness::Live;
                    assert_eq!(offered, expected, "{row:?} {start_failed} {liveness:?}");
                }
            }
        }
        assert_eq!(Action::TryAgain.label_id(), "state-action-try-again");
    }

    /// The same rule read through the views the facts give: the cases the
    /// design names one by one.
    #[test]
    fn try_again_follows_the_facts_of_each_named_case() {
        let stopping = Facts {
            liveness: Liveness::Stopped,
            ..facts()
        };
        let as_is_last_sent = |start_failed| Facts {
            published: Some(AS_IS),
            start_failed,
            ..no_loop(&facts())
        };
        let cases = [
            (failed_start(StartFailure::NoCamera), true),
            (failed_start(StartFailure::CameraUnavailable), true),
            (failed_start(StartFailure::Detector), true),
            (failed_start(StartFailure::CameraFormat), false),
            (camera_unavailable(), false),
            (stopping.clone(), false),
            (
                Facts {
                    start_failed: true,
                    ..stopping
                },
                true,
            ),
            (as_is_last_sent(false), false),
            (as_is_last_sent(true), true),
        ];
        for (input, offered) in cases {
            let shown = view(&input);
            let case = format!("{:?} {input:?}", shown.row);
            assert_eq!(shown.action == Some(Action::TryAgain), offered, "{case}");
        }
    }

    #[test]
    fn the_existing_actions_keep_their_rows() {
        let permission = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            ..facts()
        };
        let normal = teams_facts();
        for (base, row, action) in [
            (
                permission,
                Row::CameraPermissionOff,
                Action::OpenCameraSettings,
            ),
            (normal, Row::NormalCameraInUse, Action::HowToSwitch),
        ] {
            for start_failed in [false, true] {
                for liveness in LIVENESS {
                    let input = Facts {
                        liveness,
                        start_failed,
                        ..base.clone()
                    };
                    let shown = view(&input);
                    assert_eq!(shown.row, row, "{input:?}");
                    assert_eq!(shown.action, Some(action), "{input:?}");
                }
            }
        }
    }

    #[test]
    fn a_silent_loop_with_a_standing_capture_error_reads_stopped() {
        let input = Facts {
            liveness: Liveness::Stopped,
            camera_unavailable: true,
            ..facts()
        };
        assert_eq!(window_row(&input), Row::Stopped);
    }

    #[test]
    fn a_stopping_loop_with_a_standing_capture_error_reads_stopped() {
        let input = Facts {
            liveness: Liveness::Stopped,
            picture: None,
            ..camera_unavailable()
        };
        assert_eq!(window_row(&input), Row::Stopped);
    }

    #[test]
    fn a_live_loop_on_a_busy_camera_with_a_failed_detector_shows_cannot_open() {
        let input = Facts {
            inference_failed: true,
            ..camera_unavailable()
        };
        assert_eq!(window_row(&input), Row::CameraCannotOpen);
        let nothing_composed = Facts {
            picture: None,
            composed: None,
            ..input
        };
        assert_eq!(window_row(&nothing_composed), Row::CameraCannotOpen);
    }

    /// A standing error can outlive frames (a frame of another size does
    /// not clear it), so the row needs the neutral frame or none.
    #[test]
    fn a_live_loop_composing_covered_frames_does_not_show_cannot_open_whatever_stands() {
        let policies = [
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            BLUR,
            SOLID,
            FREEZE,
            PolicyOutput::NoPerson,
        ];
        for policy in policies {
            for picture in [None, Some(policy)] {
                let input = Facts {
                    picture,
                    composed: Some(policy),
                    camera_unavailable: true,
                    ..facts()
                };
                let without = Facts {
                    camera_unavailable: false,
                    ..input.clone()
                };
                assert_ne!(window_row(&input), Row::CameraCannotOpen, "{input:?}");
                assert_eq!(window_row(&input), window_row(&without), "{input:?}");
            }
            // A covered picture on screen while the newest composed frame
            // is already neutral: the row is the picture's for that pass.
            let input = Facts {
                picture: Some(policy),
                composed: Some(PolicyOutput::Neutral),
                camera_unavailable: true,
                ..facts()
            };
            assert_ne!(window_row(&input), Row::CameraCannotOpen, "{input:?}");
        }
    }

    /// The keeper cannot produce a failed start under a live loop; the
    /// rules still never say "the camera was not turned on" over one.
    #[test]
    fn a_live_loop_with_a_stale_failed_start_does_not_say_the_camera_was_not_turned_on() {
        for failure in FAILURES {
            let input = Facts {
                start_failed: true,
                start_failure: Some(failure),
                ..facts()
            };
            assert_eq!(window_row(&input), Row::Stopped, "{failure:?}");
        }
    }

    #[test]
    fn a_failed_start_under_a_last_sent_bare_face_keeps_the_warning() {
        for failure in FAILURES {
            let input = Facts {
                published: Some(AS_IS),
                ..failed_start(failure)
            };
            let shown = view(&input);
            assert_eq!(shown.row, Row::BareFaceLastSent, "{failure:?}");
            assert_eq!(
                shown.bare_output_warning(),
                Some(&Message::plain("state-strip-as-is-last-sent"))
            );
        }
    }

    /// The not-covering last-sent row outranks the rows that offer 다시 시도,
    /// so after a failed start it offers the button itself, beside its
    /// warning, which cannot be closed.
    #[test]
    fn a_failed_start_under_a_last_sent_not_covering_frame_keeps_the_warning_and_try_again() {
        for failure in FAILURES {
            let input = Facts {
                published: Some(NOT_COVERING),
                ..failed_start(failure)
            };
            let shown = view(&input);
            assert_eq!(shown.row, Row::NotCoveringLastSent, "{failure:?}");
            assert_eq!(
                shown.bare_output_warning(),
                Some(&Message::plain("state-strip-as-is-last-sent"))
            );
            assert_eq!(shown.action, Some(Action::TryAgain), "{failure:?}");
            assert!(!strip_can_close(shown.row));
        }
    }

    // 다시 시도 on a running loop's camera row, and the row while a reopen of
    // that camera is unanswered.

    /// `camera_unavailable()` on a loop that can reopen its camera, with
    /// `reopening` as given.
    fn reopen(reopening: bool) -> Facts {
        Facts {
            can_reopen: true,
            reopening,
            ..camera_unavailable()
        }
    }

    /// The (picture, composed) pairs the running camera row's rule takes:
    /// nothing or the neutral frame.
    const NOTHING_OR_NEUTRAL: [(Option<PolicyOutput>, Option<PolicyOutput>); 3] = [
        (None, None),
        (None, Some(PolicyOutput::Neutral)),
        (Some(PolicyOutput::Neutral), Some(PolicyOutput::Neutral)),
    ];

    #[test]
    fn a_reopening_loop_reads_starting_with_no_button() {
        let expected = plain_view(
            Row::Starting,
            "state-badge-preparing",
            Tone::Neutral,
            nothing(None),
        );
        for (picture, composed) in NOTHING_OR_NEUTRAL {
            let input = Facts {
                picture,
                composed,
                ..reopen(true)
            };
            let shown = view(&input);
            assert_eq!(shown, expected, "{input:?}");
            assert_eq!(shown.strip(), None, "{input:?}");
        }
    }

    #[test]
    fn the_running_camera_row_returns_when_reopening_ends() {
        let expected = StateView {
            action: Some(Action::TryAgain),
            ..plain_view(
                Row::CameraCannotOpen,
                "state-badge-check-camera",
                Tone::Warning,
                preview(Some(CANNOT_OPEN)),
            )
        };
        assert_eq!(view(&reopen(true)).row, Row::Starting);
        assert_eq!(view(&reopen(false)), expected);
    }

    /// A backend that cannot reopen inside a running loop (no
    /// `Started::reopen`) gets no button there: a press would do nothing.
    #[test]
    fn the_running_camera_row_has_no_button_when_the_loop_cannot_reopen() {
        for (picture, composed) in NOTHING_OR_NEUTRAL {
            let input = Facts {
                picture,
                composed,
                ..camera_unavailable()
            };
            assert!(!input.can_reopen);
            let shown = view(&input);
            assert_eq!(shown.row, Row::CameraCannotOpen, "{input:?}");
            assert_eq!(shown.action, None, "{input:?}");
        }
    }

    #[test]
    fn try_again_is_not_offered_while_reopening() {
        for can_reopen in [false, true] {
            let input = Facts {
                can_reopen,
                ..reopen(true)
            };
            assert_eq!(view(&input).action, None, "{can_reopen}");
            assert_eq!(
                action_for(Row::Starting, &input, true),
                None,
                "{can_reopen}"
            );
        }
    }

    /// Over the recovery sweep, which crosses `can_reopen`, `reopening` and
    /// `start_failed`: 다시 시도 is on a live loop's camera row exactly when
    /// the loop can reopen, and elsewhere only on a failed start's rows.
    #[test]
    fn try_again_on_a_live_loop_is_only_for_the_camera_row() {
        let mut live_offers = 0;
        for f in recovery_sweep() {
            let shown = view(&f);
            let failed_with_no_loop = f.start_failed && f.liveness != Liveness::Live;
            let on_failed_start = failed_with_no_loop && TRY_AGAIN_ROWS.contains(&shown.row);
            let on_live_camera_row = shown.row == Row::CameraCannotOpen
                && f.liveness == Liveness::Live
                && !f.start_failed
                && f.can_reopen;
            let offered = shown.action == Some(Action::TryAgain);
            assert_eq!(offered, on_failed_start || on_live_camera_row, "{f:?}");
            if on_live_camera_row {
                assert!(!f.reopening, "{f:?}");
                live_offers += 1;
            }
        }
        assert!(live_offers > 0);
    }

    #[test]
    fn a_bare_face_row_wins_over_a_reopening_loop() {
        let sent = Facts {
            published: Some(AS_IS),
            ..reopen(true)
        };
        assert_eq!(window_row(&sent), Row::BareFaceSent);
        let shown_here = Facts {
            picture: Some(AS_IS),
            ..reopen(true)
        };
        assert_eq!(window_row(&shown_here), Row::BareFaceShownHere);
        let composed_here = Facts {
            picture: None,
            composed: Some(AS_IS),
            ..reopen(true)
        };
        assert_eq!(window_row(&composed_here), Row::BareFaceShownHere);
    }

    #[test]
    fn reopening_does_not_hide_the_garim_camera_rows() {
        let cases = [
            (SessionState::DriverAbsent, false, Row::GarimCameraMissing),
            (SessionState::NotFeeding, true, Row::NotFeeding),
            (SessionState::NotOwner, false, Row::OtherFeeder),
        ];
        for (session, transport_start_failed, row) in cases {
            let input = Facts {
                session,
                transport_start_failed,
                ..reopen(true)
            };
            assert_eq!(window_row(&input), row, "{session:?}");
        }
    }

    #[test]
    fn reopening_does_not_hide_the_permission_panel() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            ..reopen(true)
        };
        assert_eq!(window_row(&input), Row::CameraPermissionOff);
        let normal = Facts {
            normal_camera_in_use: true,
            ..reopen(true)
        };
        assert_eq!(window_row(&normal), Row::NormalCameraInUse);
    }

    /// Frames flow again while the fact may still read true for a moment
    /// (until the capture side sees the frame handed over): the row is the
    /// picture's, never 준비 중.
    #[test]
    fn a_reopening_loop_over_a_covered_picture_reads_its_policy() {
        let policies = [
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            BLUR,
            SOLID,
            FREEZE,
            PolicyOutput::NoPerson,
        ];
        for policy in policies {
            for composed in [Some(policy), Some(PolicyOutput::Neutral)] {
                let input = Facts {
                    picture: Some(policy),
                    composed,
                    ..reopen(true)
                };
                let settled = Facts {
                    camera_unavailable: false,
                    reopening: false,
                    ..input.clone()
                };
                assert_ne!(window_row(&input), Row::Starting, "{input:?}");
                assert_eq!(view(&input), view(&settled), "{input:?}");
            }
        }
    }

    #[test]
    fn reopening_on_a_stopped_loop_reads_stopped() {
        let stopping = Facts {
            liveness: Liveness::Stopped,
            ..reopen(true)
        };
        assert_eq!(window_row(&stopping), Row::Stopped);
        let stale_failed_start = Facts {
            start_failed: true,
            ..reopen(true)
        };
        assert_eq!(window_row(&stale_failed_start), Row::Stopped);
    }

    /// The reduced domains of the sweep below: liveness, published,
    /// picture, last composed frame, readers, a waited-for reader
    /// (`reader_lately`), session, capture error,
    /// normal camera, failed start, start failure, camera unavailable (and
    /// with it whether the camera gives no usable picture), and whether the
    /// loop can reopen and is reopening.
    fn recovery_sweep() -> impl Iterator<Item = Facts> {
        let liveness = [Liveness::NotStarted, Liveness::Stopped, Liveness::Live];
        let policies = [
            None,
            Some(AS_IS),
            Some(NOT_COVERING),
            COVERED,
            Some(PolicyOutput::Neutral),
        ];
        let sessions = [
            SessionState::Owner,
            SessionState::NotOwner,
            SessionState::DriverAbsent,
            SessionState::NotFeeding,
        ];
        let errors = [
            None,
            Some(CaptureErrorKind::Permission),
            Some(CaptureErrorKind::Busy),
        ];
        let failures = [
            None,
            Some(FAILURES[0]),
            Some(FAILURES[1]),
            Some(FAILURES[2]),
            Some(FAILURES[3]),
            Some(FAILURES[4]),
        ];
        // (`camera_unavailable`, `camera_silent`): the second only with the
        // first, as `window::pass::facts` sets them.
        let camera = [(false, false), (true, false), (true, true)];
        let count = 3 * 5 * 5 * 5 * 3 * 4 * 3 * 2 * 2 * 6 * 3 * 4 * 2 * 2;
        (0..count).map(move |mut i| {
            let session = pick(&sessions, &mut i);
            let (can_reopen, reopening) = pick(&REOPEN_FACTS, &mut i);
            let chosen_camera_not_found = pick(&[false, true], &mut i);
            let (camera_unavailable, camera_silent) = pick(&camera, &mut i);
            Facts {
                liveness: pick(&liveness, &mut i),
                picture: pick(&policies, &mut i),
                composed: pick(&policies, &mut i),
                published: pick(&policies, &mut i),
                readers: pick(&READERS, &mut i),
                reader_lately: pick(&[false, true], &mut i),
                session,
                capture_error: pick(&errors, &mut i),
                inference_failed: false,
                start_failed: pick(&[false, true], &mut i),
                transport_start_failed: session == SessionState::NotFeeding,
                refused_long: false,
                normal_camera_in_use: pick(&[false, true], &mut i),
                garim_camera_app: None,
                normal_camera_app: None,
                start_failure: pick(&failures, &mut i),
                stopped_on_detector: false,
                camera_unavailable,
                camera_silent,
                can_reopen,
                reopening,
                access: None,
                // No row reads it: fixed, so the sweep does not double.
                loop_exists_or_starting: false,
                cameras_listed: 0,
                chosen_camera_not_found,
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
                // Swept by `every_facts`, above every row of this sweep.
                camera_end: CameraEnd::NotAwaited,
            }
        })
    }

    /// The row the rules above the recovery rows give, from their own
    /// conditions: the bare-face and not-covering rows, the normal camera,
    /// the permission; and the two shown-here rows a rule below them gives.
    fn row_above_recovery(f: &Facts) -> Option<Row> {
        let live = f.liveness == Liveness::Live;
        let reader = f.readers != Readers::NoReader || f.reader_lately;
        if f.published == Some(AS_IS) && reader {
            Some(if live {
                Row::BareFaceSent
            } else {
                Row::BareFaceLastSent
            })
        } else if f.published == Some(NOT_COVERING) && reader {
            Some(if live {
                Row::NotCoveringSent
            } else {
                Row::NotCoveringLastSent
            })
        } else if f.picture == Some(AS_IS) && live {
            Some(Row::BareFaceShownHere)
        } else if f.picture == Some(NOT_COVERING) && live {
            Some(Row::NotCoveringShownHere)
        } else if f.normal_camera_in_use {
            Some(Row::NormalCameraInUse)
        } else if f.capture_error == Some(CaptureErrorKind::Permission) {
            Some(Row::CameraPermissionOff)
        } else if f.picture.is_none() && f.composed == Some(AS_IS) && reaches_rule_16(f) {
            // Rule 17: no picture on screen, the last composed frame as is.
            Some(Row::BareFaceShownHere)
        } else if f.picture.is_none() && f.composed == Some(NOT_COVERING) && reaches_rule_16(f) {
            // Rule 17 again, the last composed frame planned without covering.
            Some(Row::NotCoveringShownHere)
        } else {
            None
        }
    }

    /// Whether the sweep's facts pass rules 5 to 15 (the sweep never sets
    /// `inference_failed`): a live loop, no failed start, and the Garim
    /// Camera fed by Garim, or by another program while nothing reads it.
    /// Rule 14 cannot apply here, since it is asked only with an as-is or
    /// not-covering composed frame.
    fn reaches_rule_16(f: &Facts) -> bool {
        let nobody_reads = f.readers == Readers::NoReader && !f.reader_lately;
        f.liveness == Liveness::Live
            && !f.start_failed
            && (f.session == SessionState::Owner
                || (f.session == SessionState::NotOwner && nobody_reads))
    }

    /// The start row a failure names, with the chosen camera's fact.
    fn start_row(failure: StartFailure, chosen_camera_not_found: bool) -> Row {
        match failure {
            StartFailure::NoCamera => Row::NoCamera,
            StartFailure::CameraUnavailable if chosen_camera_not_found => Row::ChosenCameraAbsent,
            StartFailure::CameraUnavailable => Row::CameraCannotOpen,
            StartFailure::CameraFormat => Row::CameraFormatUnusable,
            StartFailure::Detector => Row::CoverNotStarted,
            StartFailure::CaptureProcess => Row::Stopped,
        }
    }

    /// The facts of the running camera row's rule, written out again: a
    /// live loop with no failed start, on an unavailable camera, showing
    /// nothing or the neutral frame.
    fn running_camera_row_facts(f: &Facts) -> bool {
        let shown = f.picture.or(f.composed);
        let neutral = matches!(shown, None | Some(PolicyOutput::Neutral));
        f.liveness == Liveness::Live && !f.start_failed && f.camera_unavailable && neutral
    }

    fn assert_recovery_row(f: &Facts, row: Row) {
        let live = f.liveness == Liveness::Live;
        match row {
            Row::NoCamera | Row::CameraFormatUnusable | Row::CoverNotStarted => {
                assert!(!live && f.start_failed, "{f:?}");
                let named = f
                    .start_failure
                    .map(|failure| start_row(failure, f.chosen_camera_not_found));
                assert_eq!(Some(row), named, "{f:?}");
            }
            Row::CameraCannotOpen | Row::ChosenCameraAbsent if live => {
                assert!(running_camera_row_facts(f) && !f.reopening, "{f:?}");
                let chosen = row == Row::ChosenCameraAbsent;
                assert_eq!(f.chosen_camera_not_found, chosen, "{f:?}");
            }
            // The sweep has no other way to a live loop's 준비 중.
            Row::Starting if live => {
                assert!(running_camera_row_facts(f) && f.reopening, "{f:?}");
            }
            Row::CameraCannotOpen | Row::ChosenCameraAbsent => {
                assert!(f.start_failed, "{f:?}");
                assert_eq!(f.start_failure, Some(StartFailure::CameraUnavailable));
                let chosen = row == Row::ChosenCameraAbsent;
                assert_eq!(f.chosen_camera_not_found, chosen, "{f:?}");
            }
            _ => {}
        }
    }

    #[test]
    fn new_rows_never_outrank_bare_face_normal_camera_or_permission() {
        let above = [
            Row::BareFaceSent,
            Row::BareFaceLastSent,
            Row::BareFaceShownHere,
            Row::NotCoveringSent,
            Row::NotCoveringLastSent,
            Row::NotCoveringShownHere,
            Row::NormalCameraInUse,
            Row::CameraPermissionOff,
        ];
        let mut count = 0;
        for f in recovery_sweep() {
            let shown = view(&f);
            let row = shown.row;
            assert_silent_strip_only_on_a_live_camera_row(&f, &shown);
            match row_above_recovery(&f) {
                Some(expected) => assert_eq!(row, expected, "{f:?}"),
                None => assert!(!above.contains(&row), "{f:?}: {row:?}"),
            }
            assert_recovery_row(&f, row);
            // A failed start with no loop and nothing above says its row.
            let no_loop = f.liveness != Liveness::Live && f.start_failed;
            if let (None, true, Some(failure)) = (row_above_recovery(&f), no_loop, f.start_failure)
            {
                assert_eq!(row, start_row(failure, f.chosen_camera_not_found), "{f:?}");
            }
            assert_running_camera_row_is_reached(&f, row);
            // The sweep never sets `stopped_on_detector`, so this is exact.
            let not_started = row == Row::Stopped
                && f.start_failed
                && f.liveness != Liveness::Live
                && f.start_failure == Some(StartFailure::CaptureProcess);
            let strip = shown.strip().map(Message::id);
            let named = strip == Some("state-strip-stopped-not-started");
            assert_eq!(named, not_started, "{f:?}");
            count += 1;
        }
        assert_eq!(count, 3 * 4 * 2 * 648_000);
    }

    /// The strip of a camera that gives no usable picture shows exactly on
    /// the camera row of a live loop with no failed start that stands on
    /// that kind; never on a failed start's row or any other.
    fn assert_silent_strip_only_on_a_live_camera_row(f: &Facts, shown: &StateView) {
        let silent_strip = shown.strip().map(Message::id) == Some(SILENT);
        let expected = shown.row == Row::CameraCannotOpen
            && f.liveness == Liveness::Live
            && !f.start_failed
            && f.camera_silent;
        assert_eq!(silent_strip, expected, "{f:?}");
    }

    /// Whether the rows between the recovery rows and the running camera
    /// row's rule apply to `f`, from their own conditions as `window_row`
    /// writes them: a transport start in flight (rule 10's session part),
    /// the Garim Camera missing, not fed after a failed transport start, or
    /// fed by another program while a reader may hold it.
    fn session_row_applies(f: &Facts) -> bool {
        let reader_may_hold = f.readers != Readers::NoReader || f.reader_lately;
        f.session == SessionState::NotStarted
            || (f.session == SessionState::NotFeeding && !f.transport_start_failed)
            || f.session == SessionState::DriverAbsent
            || (f.session == SessionState::NotFeeding && f.transport_start_failed)
            || (f.session == SessionState::NotOwner && reader_may_hold)
    }

    /// The reverse of [`assert_recovery_row`]'s check on a live loop: when
    /// nothing above applies and the running camera row's facts hold, the
    /// row is that rule's, 준비 중 while reopening.
    fn assert_running_camera_row_is_reached(f: &Facts, row: Row) {
        if row_above_recovery(f).is_none() && running_camera_row_facts(f) && !session_row_applies(f)
        {
            let expected = if f.reopening {
                Row::Starting
            } else if f.chosen_camera_not_found {
                Row::ChosenCameraAbsent
            } else {
                Row::CameraCannotOpen
            };
            assert_eq!(row, expected, "{f:?}");
        }
    }

    /// The new English lines are drafts, and of the Korean only the format
    /// sentence, which is not the maintainer's. Meant to change when the
    /// maintainer confirms these strings: whoever removes a mark updates
    /// this test.
    #[test]
    fn the_recovery_strings_carry_their_draft_marks() {
        let english = include_str!("../../../i18n/en/state.ftl");
        let korean = include_str!("../../../i18n/ko/state.ftl");
        let mark = "# draft (A4-7): not yet confirmed by the maintainer";
        let marked = |source: &str, id: &str| {
            let lines: Vec<&str> = source.lines().collect();
            let at = lines
                .iter()
                .position(|line| line.starts_with(&format!("{id} =")))
                .unwrap_or_else(|| panic!("{id} missing"));
            at > 0 && lines[at - 1] == mark
        };
        let ids = [
            "state-badge-check-camera",
            CANNOT_OPEN,
            "state-strip-camera-format",
            "state-strip-cover-not-started",
            "state-action-try-again",
        ];
        for id in ids {
            assert!(marked(english, id), "en {id}");
            assert_eq!(
                marked(korean, id),
                id == "state-strip-camera-format",
                "ko {id}"
            );
        }
    }

    /// The Korean sentence is the maintainer's accepted text (2026-12-02),
    /// so it carries no mark; the English is a draft. Whoever confirms the
    /// English removes its mark and updates this test.
    #[test]
    fn the_asking_sentence_is_accepted_in_korean_and_a_draft_in_english() {
        let english = include_str!("../../../i18n/en/state.ftl");
        let korean = include_str!("../../../i18n/ko/state.ftl");
        let entry = |source: &'static str| {
            let lines: Vec<&str> = source.lines().collect();
            let at = lines
                .iter()
                .position(|line| line.starts_with(&format!("{ASKING} =")))
                .unwrap_or_else(|| panic!("{ASKING} missing"));
            let marked = at > 0 && lines[at - 1].starts_with("# draft");
            (lines[at], marked)
        };
        let (line, marked) = entry(korean);
        assert_eq!(
            line,
            format!("{ASKING} = 카메라 사용을 허용하면 바로 시작해요")
        );
        assert!(!marked);
        assert!(entry(english).1);
    }

    // A running loop's camera that gives no usable picture.

    const SILENT: &str = "state-strip-camera-silent";

    #[test]
    fn a_silent_camera_shows_its_own_strip_on_the_camera_row() {
        let expected = plain_view(
            Row::CameraCannotOpen,
            "state-badge-check-camera",
            Tone::Warning,
            preview(Some(SILENT)),
        );
        for (picture, composed) in NOTHING_OR_NEUTRAL {
            let input = Facts {
                picture,
                composed,
                ..camera_silent()
            };
            assert_eq!(view(&input), expected, "{input:?}");
        }
    }

    #[test]
    fn a_busy_or_missing_camera_keeps_its_strip() {
        let shown = view(&camera_unavailable());
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.strip().map(Message::id), Some(CANNOT_OPEN));
        let chosen = view(&chosen_absent_live());
        assert_eq!(chosen.strip().map(Message::id), Some(CHOSEN_ABSENT));
    }

    /// The fact is the standing kind only; a failed start's row keeps its
    /// own strip whatever the last loop stood on.
    #[test]
    fn a_failed_start_keeps_the_cannot_open_strip_even_with_the_silent_fact() {
        let input = Facts {
            camera_silent: true,
            camera_unavailable: true,
            ..failed_start(StartFailure::CameraUnavailable)
        };
        let shown = view(&input);
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.picture, nothing(Some(CANNOT_OPEN)));
        assert_eq!(shown.action, Some(Action::TryAgain));
    }

    #[test]
    fn a_silent_camera_offers_try_again_only_when_the_loop_can_reopen() {
        assert_eq!(view(&camera_silent()).action, None);
        let reopenable = Facts {
            can_reopen: true,
            ..camera_silent()
        };
        let shown = view(&reopenable);
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.action, Some(Action::TryAgain));
        assert_eq!(shown.strip().map(Message::id), Some(SILENT));
    }

    #[test]
    fn a_silent_camera_that_is_reopening_reads_starting() {
        let input = Facts {
            can_reopen: true,
            reopening: true,
            ..camera_silent()
        };
        let expected = plain_view(
            Row::Starting,
            "state-badge-preparing",
            Tone::Neutral,
            nothing(None),
        );
        assert_eq!(view(&input), expected);
    }

    #[test]
    fn a_silent_camera_never_puts_its_strip_over_a_covered_picture() {
        let policies = [
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            BLUR,
            SOLID,
            FREEZE,
            PolicyOutput::NoPerson,
        ];
        for policy in policies {
            for composed in [Some(policy), Some(PolicyOutput::Neutral)] {
                let input = Facts {
                    picture: Some(policy),
                    composed,
                    ..camera_silent()
                };
                let without = Facts {
                    camera_unavailable: false,
                    camera_silent: false,
                    ..input.clone()
                };
                let shown = view(&input);
                assert_ne!(shown.row, Row::CameraCannotOpen, "{input:?}");
                assert_ne!(shown.strip().map(Message::id), Some(SILENT), "{input:?}");
                assert_eq!(shown, view(&without), "{input:?}");
            }
        }
    }

    #[test]
    fn a_bare_face_being_sent_outranks_a_silent_camera() {
        for readers in [Readers::Reading, Readers::Unknown] {
            let input = Facts {
                published: Some(AS_IS),
                readers,
                ..camera_silent()
            };
            let shown = view(&input);
            assert_eq!(shown.row, Row::BareFaceSent, "{readers:?}");
            assert!(shown.bare_output_warning().is_some(), "{readers:?}");
        }
    }

    #[test]
    fn a_permission_error_outranks_a_silent_camera() {
        let input = Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            ..camera_silent()
        };
        assert_eq!(window_row(&input), Row::CameraPermissionOff);
    }

    /// A frame of another size does not clear the standing error: the
    /// camera row stays above the row for a detector that failed.
    #[test]
    fn a_frame_of_another_size_under_a_silent_camera_keeps_the_camera_row() {
        let input = Facts {
            inference_failed: true,
            ..camera_silent()
        };
        let shown = view(&input);
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.strip().map(Message::id), Some(SILENT));
    }

    // Liveness.

    /// A running loop whose last composed frame was under `composed`.
    fn running(composed: Option<PolicyOutput>) -> Status {
        Status {
            published: None,
            fallback: None,
            published_stood: false,
            published_mask_blurred: false,
            published_unmasked: false,
            background: crate::pipeline::BackgroundState::Off,
            matte_available: false,
            background_waiting: false,
            capture: None,
            capture_standing: None,
            inference: crate::pipeline::InferenceState::Running,
            detector_gone: None,
            output: None,
            running: true,
            sent: 0,
            neutral_sent: 0,
            neutral_cause: None,
            neutral_at: 0,
            neutral_causes: NeutralCounts::ZERO,
            not_sent: 0,
            refused_runs: 0,
            refused_in_run: 0,
            dropped_pairs: 0,
            capture_timeouts: 0,
            capture_silent_run: 0,
            late: 0,
            composed,
            composed_frames: 0,
            transport_start: None,
            timing: Timing::ZERO,
        }
    }

    const PICTURE_STATES: [PolicyOutput; 7] = [
        PolicyOutput::Covered,
        PolicyOutput::Holding,
        BLUR,
        SOLID,
        FREEZE,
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

    // The refusal clock and its rule (rule 16).

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn the_refused_clock_restarts_on_a_new_run_and_not_on_a_gap() {
        let start = Instant::now();
        let mut clock = RefusedClock::default();
        assert!(!clock.seen(1, 1, start));
        assert!(clock.seen(1, 30, start + ms(2500)));
        // Minutes between two feeds of one unbroken run: no restart.
        assert!(clock.seen(1, 9000, start + Duration::from_secs(300)));
        let later = start + Duration::from_secs(301);
        assert!(!clock.seen(2, 1, later), "a new run restarted it");
        assert!(clock.seen(2, 50, later + ms(2500)));
        assert!(!clock.seen(2, 3, later + ms(3000)), "a shorter run is new");
    }

    /// Two seconds of refusals, then none for 1.5 s: the loop stopped
    /// sending, which the driver did not refuse.
    #[test]
    fn a_run_that_stopped_is_not_a_refusal() {
        let start = Instant::now();
        let mut clock = RefusedClock::default();
        clock.seen(1, 1, start);
        clock.seen(1, 5, start + ms(1000));
        assert!(!clock.seen(1, 5, start + ms(2500)));
        assert!(clock.seen(1, 6, start + ms(3000)), "growing again");
    }

    #[test]
    fn refusals_under_two_seconds_change_nothing() {
        let start = Instant::now();
        let mut clock = RefusedClock::default();
        for millis in (0..=2000).step_by(100) {
            assert!(!clock.seen(1, millis + 1, start + ms(millis)), "{millis}");
        }
        assert!(clock.seen(1, 2002, start + ms(2001)));
    }

    #[test]
    fn a_now_that_goes_back_counts_as_the_latest_instant_seen() {
        let start = Instant::now();
        let mut clock = RefusedClock::default();
        clock.seen(1, 1, start);
        assert!(clock.seen(1, 5, start + ms(3000)));
        assert!(clock.seen(1, 6, start + ms(1000)));
    }

    /// The counts of the second feed are no lower than the first's, so only
    /// the run counter tells that the run broke between the two.
    #[test]
    fn a_run_that_breaks_and_regrows_between_two_feeds_is_a_new_run() {
        let start = Instant::now();
        let mut clock = RefusedClock::default();
        clock.seen(1, 10, start);
        clock.seen(1, 20, start + ms(1500));
        assert!(!clock.seen(2, 25, start + ms(2500)));
        assert!(!clock.seen(2, 40, start + ms(4400)));
        assert!(clock.seen(2, 45, start + ms(4600)));
    }

    fn refused(facts: Facts) -> Facts {
        Facts {
            refused_long: true,
            ..facts
        }
    }

    /// An unknown count, a counted reader with no other feeder named, and a
    /// reader the keeper still waits for.
    #[test]
    fn refusals_for_two_seconds_read_not_connected_when_a_reader_may_hold() {
        for (readers, reader_lately) in [
            (Readers::Unknown, false),
            (Readers::Reading, false),
            (Readers::NoReader, true),
        ] {
            let input = refused(Facts {
                readers,
                reader_lately,
                ..facts()
            });
            assert_eq!(window_row(&input), Row::NotFeeding, "{readers:?}");
            let badge = Message::plain("state-badge-not-connected");
            assert_eq!(view(&input).badge, badge, "{readers:?}");
        }
    }

    #[test]
    fn not_owner_keeps_its_row_over_refusals() {
        for readers in [Readers::Reading, Readers::Unknown] {
            let input = refused(Facts {
                session: SessionState::NotOwner,
                readers,
                ..facts()
            });
            assert_eq!(window_row(&input), Row::OtherFeeder, "{readers:?}");
        }
    }

    #[test]
    fn the_camera_and_inference_rows_win_over_refusals() {
        let cases = [
            (reopen(false), Row::CameraCannotOpen),
            (reopen(true), Row::Starting),
            (
                Facts {
                    chosen_camera_not_found: true,
                    ..camera_unavailable()
                },
                Row::ChosenCameraAbsent,
            ),
            (
                Facts {
                    inference_failed: true,
                    ..facts()
                },
                Row::InferenceUnavailable,
            ),
        ];
        for (input, row) in cases {
            assert_ne!(input.readers, Readers::NoReader);
            assert_eq!(window_row(&refused(input)), row);
        }
    }

    #[test]
    fn refusals_with_no_reader_change_nothing() {
        let input = refused(Facts {
            readers: Readers::NoReader,
            reader_lately: false,
            ..facts()
        });
        assert_eq!(window_row(&input), Row::FaceCovered);
    }

    #[test]
    fn the_bare_face_driver_absent_not_started_and_held_rows_win_over_refusals() {
        let cases = [
            (
                Facts {
                    published: Some(AS_IS),
                    ..facts()
                },
                Row::BareFaceSent,
            ),
            (
                Facts {
                    picture: Some(AS_IS),
                    readers: Readers::Unknown,
                    ..facts()
                },
                Row::BareFaceShownHere,
            ),
            (
                Facts {
                    session: SessionState::DriverAbsent,
                    ..facts()
                },
                Row::GarimCameraMissing,
            ),
            (
                Facts {
                    session: SessionState::NotStarted,
                    ..facts()
                },
                Row::Starting,
            ),
        ];
        for (input, row) in cases {
            assert_eq!(window_row(&refused(input)), row);
        }
        let absent = refused(Facts {
            session: SessionState::DriverAbsent,
            readers: Readers::Unknown,
            ..facts()
        });
        assert_eq!(window_row(&held(absent, true)), Row::FaceCovered, "held");
    }

    // The mask note's strip clock.

    const STANDING: Option<MaskNote> = Some(MaskNote::Standing);
    const BLURRED: Option<MaskNote> = Some(MaskNote::Blurred);

    /// A clock and the instant its milliseconds count from.
    fn note_clock() -> (MaskNoteClock, Instant) {
        (MaskNoteClock::default(), Instant::now())
    }

    /// Feeds `condition` under the face-covered row at each of `millis`
    /// after `start`, and returns what the last one showed.
    fn feed(
        clock: &mut MaskNoteClock,
        start: Instant,
        condition: Option<MaskNote>,
        millis: impl IntoIterator<Item = u64>,
    ) -> Option<MaskNote> {
        let mut shown = None;
        for ms in millis {
            let now = start + Duration::from_millis(ms);
            shown = clock.seen(Row::FaceCovered, condition, now);
        }
        shown
    }

    #[test]
    fn no_strip_before_the_episode_has_lasted_one_second() {
        let (mut clock, start) = note_clock();
        assert_eq!(feed(&mut clock, start, STANDING, [0, 500, 999]), None);
        assert_eq!(feed(&mut clock, start, STANDING, [1000]), STANDING);
    }

    #[test]
    fn a_switch_between_standing_and_blurred_does_not_restart_the_show_delay() {
        let (mut clock, start) = note_clock();
        assert_eq!(
            feed(&mut clock, start, STANDING, (0..=600).step_by(100)),
            None
        );
        assert_eq!(
            feed(&mut clock, start, BLURRED, (700..=999).step_by(100)),
            None
        );
        assert_eq!(feed(&mut clock, start, BLURRED, [999]), None);
        assert_eq!(feed(&mut clock, start, BLURRED, [1000]), BLURRED);
    }

    #[test]
    fn gaps_under_one_second_are_merged_before_the_strip_shows() {
        let (mut clock, start) = note_clock();
        // 0.3 s on, 0.1 s off, sampled every 0.1 s.
        let mut last = None;
        for ms in (0..=900).step_by(100) {
            let condition = if ms % 400 == 300 { None } else { STANDING };
            last = feed(&mut clock, start, condition, [ms]);
        }
        assert_eq!(last, None);
        assert_eq!(feed(&mut clock, start, STANDING, [1000]), STANDING);
    }

    #[test]
    fn a_gap_of_one_second_or_more_starts_a_new_episode() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, STANDING, (0..=500).step_by(100));
        feed(&mut clock, start, None, [1000, 1499]);
        // Exactly one second after the condition last held: a new episode.
        assert_eq!(feed(&mut clock, start, STANDING, [1500]), None);
        assert_eq!(feed(&mut clock, start, STANDING, [2499]), None);
        assert_eq!(feed(&mut clock, start, STANDING, [2500]), STANDING);
        // A gap of 999 ms is merged into the episode.
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, STANDING, (0..=500).step_by(100));
        assert_eq!(feed(&mut clock, start, STANDING, [1499]), STANDING);
    }

    #[test]
    fn a_sample_at_the_hide_instant_does_not_bring_the_strip_back() {
        let (mut clock, start) = note_clock();
        assert_eq!(
            feed(&mut clock, start, STANDING, (0..=2000).step_by(100)),
            STANDING
        );
        assert_eq!(feed(&mut clock, start, None, [2500, 2999]), STANDING);
        // At exactly the hide instant: hidden, and a true sample at that
        // same instant starts a new episode instead of reviving the old.
        let mut hidden = clock.clone();
        assert_eq!(feed(&mut hidden, start, None, [3000]), None);
        assert_eq!(feed(&mut hidden, start, STANDING, [3000]), None);
        assert_eq!(feed(&mut clock, start, STANDING, [3000]), None);
        assert_eq!(feed(&mut clock, start, STANDING, [3500, 3999]), None);
        assert_eq!(feed(&mut clock, start, STANDING, [4000]), STANDING);
    }

    #[test]
    fn strip_stays_until_one_second_after_the_condition_last_held() {
        let (mut clock, start) = note_clock();
        assert_eq!(
            feed(&mut clock, start, STANDING, (0..=900).step_by(100)),
            None
        );
        for ms in (1000..=5000).step_by(100) {
            assert_eq!(feed(&mut clock, start, STANDING, [ms]), STANDING, "{ms}");
        }
        assert_eq!(feed(&mut clock, start, None, [5100, 5500, 5900]), STANDING);
        assert_eq!(feed(&mut clock, start, None, [6000]), None);
    }

    #[test]
    fn a_relapse_within_the_hide_delay_keeps_the_strip() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, STANDING, (0..=2000).step_by(100));
        assert_eq!(feed(&mut clock, start, None, [2500, 2900]), STANDING);
        assert_eq!(feed(&mut clock, start, BLURRED, [2950]), BLURRED);
        assert_eq!(feed(&mut clock, start, None, [3500, 3949]), BLURRED);
        assert_eq!(feed(&mut clock, start, None, [3950]), None);
    }

    #[test]
    fn strip_goes_at_once_when_the_row_leaves_face_covered() {
        let (mut clock, start) = note_clock();
        assert_eq!(
            feed(&mut clock, start, STANDING, (0..=1500).step_by(100)),
            STANDING
        );
        let now = start + Duration::from_millis(1533);
        for row in ROWS.into_iter().filter(|row| *row != Row::FaceCovered) {
            let mut left = clock.clone();
            assert_eq!(left.seen(row, STANDING, now), None, "{row:?}");
        }
    }

    #[test]
    fn the_strip_clock_restarts_when_the_row_returns_to_face_covered() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, STANDING, (0..=1500).step_by(100));
        let away = start + Duration::from_millis(1533);
        assert_eq!(clock.seen(Row::NoPerson, None, away), None);
        assert_eq!(feed(&mut clock, start, STANDING, [1566, 2000, 2565]), None);
        assert_eq!(feed(&mut clock, start, STANDING, [2566]), STANDING);
    }

    #[test]
    fn the_text_changes_from_standing_to_blurred_in_place_at_the_bound() {
        let (mut clock, start) = note_clock();
        assert_eq!(
            feed(&mut clock, start, STANDING, (0..=999).step_by(111)),
            None
        );
        assert_eq!(feed(&mut clock, start, BLURRED, [1000]), BLURRED);
        assert_eq!(feed(&mut clock, start, STANDING, [1033]), STANDING);
        assert_eq!(feed(&mut clock, start, BLURRED, [1066]), BLURRED);
        // During the hide the last text stays.
        assert_eq!(feed(&mut clock, start, None, [2065]), BLURRED);
        assert_eq!(feed(&mut clock, start, None, [2066]), None);
    }

    #[test]
    fn a_stand_shorter_than_one_second_shows_no_strip() {
        let (mut clock, start) = note_clock();
        assert_eq!(
            feed(&mut clock, start, STANDING, (0..=900).step_by(100)),
            None
        );
        for ms in [1000, 1500, 1900, 2500] {
            assert_eq!(feed(&mut clock, start, None, [ms]), None, "{ms}");
        }
    }

    // The time a face was shown without its mask, summed across showings.

    const UNMASKED: Option<MaskNote> = Some(MaskNote::Unmasked);

    /// Feeds `condition` at each of `millis` and asserts that each pass
    /// shows `expected`.
    fn feed_each(
        clock: &mut MaskNoteClock,
        start: Instant,
        condition: Option<MaskNote>,
        millis: impl IntoIterator<Item = u64>,
        expected: Option<MaskNote>,
    ) {
        for ms in millis {
            assert_eq!(feed(clock, start, condition, [ms]), expected, "{ms}");
        }
    }

    #[test]
    fn runs_of_unmasked_passes_a_second_or_more_apart_are_said_once_they_add_up_to_a_second() {
        let (mut clock, start) = note_clock();
        // 0.2 s on, 1.8 s off: four runs make 0.8 s in all.
        for run in 0..4_u64 {
            let from = run * 2000;
            feed_each(
                &mut clock,
                start,
                UNMASKED,
                (from..=from + 200).step_by(100),
                None,
            );
            let off = (from + 300..=from + 1900).step_by(100);
            feed_each(&mut clock, start, None, off, None);
        }
        // The fifth run reaches a second at its last pass.
        feed_each(&mut clock, start, UNMASKED, [8000, 8100], None);
        assert_eq!(feed(&mut clock, start, UNMASKED, [8200]), UNMASKED);
        // The tail is counted from the run's last pass.
        feed_each(
            &mut clock,
            start,
            None,
            (8300..=9100).step_by(100),
            UNMASKED,
        );
        assert_eq!(feed(&mut clock, start, None, [9199]), UNMASKED);
        assert_eq!(feed(&mut clock, start, None, [9200]), None);
        feed_each(&mut clock, start, None, (9300..=9900).step_by(100), None);
        // From then on every run is said at its first pass.
        for run in 5..8_u64 {
            let from = run * 2000;
            assert_eq!(
                feed(&mut clock, start, UNMASKED, [from]),
                UNMASKED,
                "{from}"
            );
            feed_each(
                &mut clock,
                start,
                UNMASKED,
                [from + 100, from + 200],
                UNMASKED,
            );
            assert_eq!(feed(&mut clock, start, None, [from + 1199]), UNMASKED);
            assert_eq!(feed(&mut clock, start, None, [from + 1200]), None);
        }
    }

    #[test]
    fn three_runs_of_three_tenths_are_not_yet_a_second_and_the_fourth_is() {
        let (mut clock, start) = note_clock();
        for from in [0, 5000, 10_000] {
            feed_each(
                &mut clock,
                start,
                UNMASKED,
                (from..=from + 300).step_by(100),
                None,
            );
        }
        // 0.9 s in all: the pauses between the runs are not counted.
        assert_eq!(feed(&mut clock, start, UNMASKED, [15_000]), None);
        assert_eq!(feed(&mut clock, start, UNMASKED, [15_100]), UNMASKED);
    }

    /// A pin: a single short showing is not said.
    #[test]
    fn a_single_showing_under_a_second_not_repeated_within_the_memory_says_nothing() {
        let (mut clock, start) = note_clock();
        feed_each(&mut clock, start, UNMASKED, (0..=500).step_by(100), None);
        feed_each(&mut clock, start, None, (600..=10_500).step_by(100), None);
        // 10.1 s after the first showing: it is forgotten.
        let again = (10_600..=11_100).step_by(100);
        feed_each(&mut clock, start, UNMASKED, again, None);
    }

    #[test]
    fn a_pause_of_exactly_the_memory_forgets_and_a_millisecond_less_keeps() {
        let (mut clock, start) = note_clock();
        assert_eq!(
            feed(&mut clock, start, UNMASKED, (0..=1500).step_by(100)),
            UNMASKED
        );
        let mut forgets = clock.clone();
        let at_memory = start + Duration::from_millis(1500) + MASK_NOTE_MEMORY;
        assert_eq!(forgets.seen(Row::FaceCovered, UNMASKED, at_memory), None);
        let just_before = at_memory - Duration::from_millis(1);
        assert_eq!(
            clock.seen(Row::FaceCovered, UNMASKED, just_before),
            UNMASKED
        );
    }

    #[test]
    fn a_bare_pass_within_the_memory_after_a_second_in_all_is_said_at_once_and_keeps_its_tail() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=2000).step_by(100));
        // Nine seconds of masked pictures.
        assert_eq!(
            feed(&mut clock, start, None, (2100..=10_900).step_by(100)),
            None
        );
        assert_eq!(feed(&mut clock, start, UNMASKED, [11_000]), UNMASKED);
        feed_each(
            &mut clock,
            start,
            None,
            (11_100..=11_900).step_by(100),
            UNMASKED,
        );
        assert_eq!(feed(&mut clock, start, None, [11_999]), UNMASKED);
        assert_eq!(feed(&mut clock, start, None, [12_000]), None);
    }

    #[test]
    fn bare_time_does_not_hasten_a_standing_or_blurred_note() {
        // A bare pass after a second in all: said at once, and the stood
        // pictures after it say nothing of their own before their second.
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=1500).step_by(100));
        feed(&mut clock, start, None, (1600..=3400).step_by(100));
        assert_eq!(feed(&mut clock, start, UNMASKED, [3500]), UNMASKED);
        feed_each(&mut clock, start, STANDING, [3600, 3700], UNMASKED);
        // A pin: blurred pictures with no bare pass after the same start
        // are not said, by the memory or by their own episode.
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=1500).step_by(100));
        feed(&mut clock, start, None, (1600..=3400).step_by(100));
        feed_each(&mut clock, start, BLURRED, (3500..=3900).step_by(100), None);
    }

    #[test]
    fn the_bare_sentence_keeps_its_tail_when_another_condition_follows() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=1500).step_by(100));
        feed(&mut clock, start, None, (1600..=3400).step_by(100));
        assert_eq!(feed(&mut clock, start, UNMASKED, [3500]), UNMASKED);
        // The episode that began at 3.5 s has lasted a second at 4.5 s.
        feed_each(
            &mut clock,
            start,
            STANDING,
            (3600..=4400).step_by(100),
            UNMASKED,
        );
        assert_eq!(feed(&mut clock, start, STANDING, [4500]), STANDING);
    }

    /// A pin: a note the episode gives is never replaced by the memory's.
    #[test]
    fn another_note_that_is_due_is_never_replaced() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=1500).step_by(100));
        feed(&mut clock, start, None, (1600..=2900).step_by(100));
        feed(&mut clock, start, BLURRED, (3000..=4500).step_by(100));
        feed(&mut clock, start, UNMASKED, [4600]);
        // Half a second after a bare pass, with a second in all.
        feed_each(
            &mut clock,
            start,
            BLURRED,
            (4700..=5100).step_by(100),
            BLURRED,
        );
    }

    #[test]
    fn bare_time_is_kept_through_a_stood_or_blurred_pass_at_either_end() {
        // 0.5 s bare, then one stood pass, every 2.1 s.
        let (mut clock, start) = note_clock();
        feed_each(&mut clock, start, UNMASKED, (0..=500).step_by(100), None);
        assert_eq!(feed(&mut clock, start, STANDING, [600]), None);
        feed_each(
            &mut clock,
            start,
            UNMASKED,
            (2100..=2500).step_by(100),
            None,
        );
        assert_eq!(feed(&mut clock, start, UNMASKED, [2600]), UNMASKED);
        assert_eq!(feed(&mut clock, start, STANDING, [2700]), UNMASKED);
        assert_eq!(feed(&mut clock, start, UNMASKED, [4200]), UNMASKED);
        // 2 s bare, a gap of 3 s, one blurred pass, then a bare one.
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=2000).step_by(100));
        assert_eq!(feed(&mut clock, start, BLURRED, [5000]), None);
        assert_eq!(feed(&mut clock, start, UNMASKED, [5100]), UNMASKED);
    }

    /// A pin: blurred pictures before a face first shows bare add nothing.
    #[test]
    fn time_under_another_note_before_the_first_bare_pass_is_not_bare_time() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, BLURRED, (0..=1900).step_by(100));
        assert_eq!(feed(&mut clock, start, UNMASKED, [2000]), UNMASKED);
        assert_eq!(feed(&mut clock, start, UNMASKED, [11_000]), None);
    }

    /// A pin: a pause under a second is counted, whatever fills it.
    #[test]
    fn a_pause_under_a_second_under_another_note_counts_as_the_episode_s_merge_does() {
        let (mut clock, start) = note_clock();
        feed_each(&mut clock, start, UNMASKED, [0, 100], None);
        feed_each(&mut clock, start, BLURRED, (200..=900).step_by(100), None);
        assert_eq!(feed(&mut clock, start, UNMASKED, [1000]), UNMASKED);
    }

    /// A pin.
    #[test]
    fn a_matte_every_other_pass_is_still_said_after_one_second() {
        let (mut clock, start) = note_clock();
        for ms in (0..=900).step_by(100) {
            let condition = if ms % 200 == 0 { UNMASKED } else { None };
            assert_eq!(feed(&mut clock, start, condition, [ms]), None, "{ms}");
        }
        assert_eq!(feed(&mut clock, start, UNMASKED, [1000]), UNMASKED);
    }

    /// A pin of the stated limit: a showing of a single pass has no length.
    #[test]
    fn a_showing_of_one_pass_adds_nothing() {
        let (mut clock, start) = note_clock();
        feed_each(
            &mut clock,
            start,
            UNMASKED,
            (0..=30_000).step_by(3000),
            None,
        );
    }

    #[test]
    fn an_earlier_now_counts_as_the_instant_already_seen_for_the_bare_time() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=1500).step_by(100));
        assert_eq!(feed(&mut clock, start, UNMASKED, [5000]), UNMASKED);
        // An instant earlier than the last showing is that showing.
        assert_eq!(feed(&mut clock, start, UNMASKED, [4200]), UNMASKED);
        assert_eq!(feed(&mut clock, start, None, [5500, 5999]), UNMASKED);
        assert_eq!(feed(&mut clock, start, None, [6000]), None);
    }

    #[test]
    fn a_pause_of_exactly_the_hide_delay_stands_and_does_not_add() {
        let (mut clock, start) = note_clock();
        feed_each(&mut clock, start, UNMASKED, (0..=500).step_by(100), None);
        // A pause of exactly one second adds nothing: 0.9 s at 1.9 s.
        feed_each(
            &mut clock,
            start,
            UNMASKED,
            (1500..=1900).step_by(100),
            None,
        );
        assert_eq!(feed(&mut clock, start, UNMASKED, [2000]), UNMASKED);
    }

    #[test]
    fn a_row_other_than_face_covered_forgets_the_bare_time() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=1200).step_by(100));
        let away = start + Duration::from_millis(1300);
        assert_eq!(clock.seen(Row::FaceNotFoundBlurred, None, away), None);
        assert_eq!(feed(&mut clock, start, UNMASKED, [2300]), None);
    }

    #[test]
    fn a_pass_under_another_note_does_not_clear_the_bare_time() {
        let (mut clock, start) = note_clock();
        feed(&mut clock, start, UNMASKED, (0..=500).step_by(100));
        feed(&mut clock, start, None, (600..=2900).step_by(100));
        assert_eq!(
            feed(&mut clock, start, UNMASKED, (3000..=3500).step_by(100)),
            UNMASKED
        );
        feed(&mut clock, start, None, (3600..=4900).step_by(100));
        assert_eq!(feed(&mut clock, start, UNMASKED, [5000]), UNMASKED);
        let mut left = clock.clone();
        assert_eq!(feed(&mut clock, start, BLURRED, [5100]), UNMASKED);
        assert_eq!(feed(&mut clock, start, UNMASKED, [5200]), UNMASKED);
        // A row other than face-covered in its place forgets.
        let away = start + Duration::from_millis(5100);
        assert_eq!(left.seen(Row::FaceNotFoundBlurred, None, away), None);
        assert_eq!(feed(&mut left, start, UNMASKED, [5200]), None);
    }

    /// Every mask note, for the sweeps below. A new variant must be given
    /// its place in the exhaustive `match` of [`mask_note_index`], which the
    /// compiler enforces; the test beside them checks that the list and the
    /// match agree. A variant given an index and left out of the list still
    /// passes, so the list is kept by hand beside the match.
    const MASK_NOTES: [MaskNote; 4] = [
        MaskNote::Standing,
        MaskNote::Blurred,
        MaskNote::Unavailable,
        MaskNote::Unmasked,
    ];

    fn mask_note_index(note: MaskNote) -> usize {
        match note {
            MaskNote::Standing => 0,
            MaskNote::Blurred => 1,
            MaskNote::Unavailable => 2,
            MaskNote::Unmasked => 3,
        }
    }

    #[test]
    fn the_list_of_mask_notes_holds_each_note_at_its_index() {
        for note in MASK_NOTES {
            assert_eq!(MASK_NOTES[mask_note_index(note)], note);
        }
    }

    /// Over every row and every mask note, the unavailable one included.
    #[test]
    fn badge_and_tray_are_unchanged_by_an_unavailable_picture() {
        let mut rows = Vec::new();
        for (input, camera_group) in one_facts_per_row() {
            let without = window_view(&input, camera_group);
            rows.push(without.row);
            for note in MASK_NOTES {
                let with = Facts {
                    mask_note: Some(note),
                    ..input.clone()
                };
                let shown = window_view(&with, camera_group);
                assert_eq!(shown.row, without.row, "{input:?}");
                assert_eq!(shown.badge, without.badge, "{input:?}");
                assert_eq!(shown.tone, without.tone, "{input:?}");
                assert_eq!(shown.action, without.action, "{input:?}");
                for wanted in [false, true] {
                    let tray = tray::tray_view(&with, wanted, None);
                    assert_eq!(tray, tray::tray_view(&input, wanted, None), "{input:?}");
                }
                if without.row == Row::FaceCovered {
                    let strip = Message::plain(note.strip_id());
                    assert_eq!(shown.picture, Picture::Preview { strip: Some(strip) });
                    assert!(!strip_can_close(shown.row));
                } else {
                    assert_eq!(shown.picture, without.picture, "{input:?}");
                }
            }
        }
        // `Row::Resting` and `Row::Previewing` are the tray's readings,
        // which no window view gives.
        let window_rows = ROWS
            .into_iter()
            .filter(|row| !matches!(row, Row::Resting | Row::Previewing));
        for row in window_rows {
            assert!(rows.contains(&row), "{row:?} is not reached");
        }
    }

    // The background effect's note.

    const SENT: [NoMatteOutput; 3] = [
        NoMatteOutput::Blurred,
        NoMatteOutput::Picture,
        NoMatteOutput::Solid,
    ];

    /// The six notes, each with the identifier its strip must carry.
    const BACKGROUND_NOTES: [(BackgroundNote, &str); 6] = [
        (
            waiting(NoMatteOutput::Blurred),
            "state-strip-background-waiting-blur",
        ),
        (
            waiting(NoMatteOutput::Picture),
            "state-strip-background-waiting-image",
        ),
        (
            waiting(NoMatteOutput::Solid),
            "state-strip-background-waiting-solid",
        ),
        (
            cannot_run(NoMatteOutput::Blurred),
            "state-strip-background-unavailable-blur",
        ),
        (
            cannot_run(NoMatteOutput::Picture),
            "state-strip-background-unavailable-image",
        ),
        (
            cannot_run(NoMatteOutput::Solid),
            "state-strip-background-unavailable-solid",
        ),
    ];

    const fn waiting(sent: NoMatteOutput) -> BackgroundNote {
        BackgroundNote {
            fault: BackgroundFault::Waiting,
            sent,
        }
    }

    const fn cannot_run(sent: NoMatteOutput) -> BackgroundNote {
        BackgroundNote {
            fault: BackgroundFault::CannotRun,
            sent,
        }
    }

    #[test]
    fn no_matte_output_follows_the_effect_and_the_picture() {
        use BackgroundEffect::{Blur, None as Off, Picture as Image};
        let table = [
            (Off, false, None),
            (Off, true, None),
            (Blur, false, Some(NoMatteOutput::Blurred)),
            (Blur, true, Some(NoMatteOutput::Blurred)),
            (Image, false, Some(NoMatteOutput::Solid)),
            (Image, true, Some(NoMatteOutput::Picture)),
        ];
        for (effect, picture, expected) in table {
            assert_eq!(
                no_matte_output(effect, picture),
                expected,
                "{effect:?} {picture}"
            );
        }
    }

    #[test]
    fn the_background_note_ids_are_six_distinct_listed_ids() {
        let mut seen = HashSet::new();
        for (note, id) in BACKGROUND_NOTES {
            assert_eq!(note.strip_id(), id, "{note:?}");
            assert!(STATE_IDS.contains(&id), "{id}");
            assert!(seen.insert(id), "{id}");
        }
    }

    const BACKGROUND_STATES: [BackgroundState; 6] = [
        BackgroundState::Off,
        BackgroundState::Starting,
        BackgroundState::Running,
        BackgroundState::WaitingToRetry,
        BackgroundState::CannotRun,
        BackgroundState::NotAnswering,
    ];

    /// The fault the rule gives each state, written out by hand:
    /// (state, matte available, waiting) to the fault, for a stored effect
    /// that is on.
    const FAULTS: [(BackgroundState, bool, bool, Option<BackgroundFault>); 24] = {
        use BackgroundFault::{CannotRun as C, Waiting as W};
        use BackgroundState as S;
        [
            (S::Off, false, false, None),
            (S::Off, false, true, None),
            (S::Off, true, false, None),
            (S::Off, true, true, None),
            (S::Starting, false, false, None),
            (S::Starting, false, true, Some(W)),
            (S::Starting, true, false, None),
            (S::Starting, true, true, Some(W)),
            (S::Running, false, false, None),
            (S::Running, false, true, Some(W)),
            (S::Running, true, false, None),
            (S::Running, true, true, Some(W)),
            (S::WaitingToRetry, false, false, None),
            (S::WaitingToRetry, false, true, Some(W)),
            (S::WaitingToRetry, true, false, None),
            (S::WaitingToRetry, true, true, Some(W)),
            (S::CannotRun, false, false, Some(C)),
            (S::CannotRun, false, true, Some(C)),
            (S::CannotRun, true, false, None),
            (S::CannotRun, true, true, Some(C)),
            (S::NotAnswering, false, false, Some(C)),
            (S::NotAnswering, false, true, Some(C)),
            (S::NotAnswering, true, false, None),
            (S::NotAnswering, true, true, Some(C)),
        ]
    };

    /// A status in `state` whose own matte flag is the OPPOSITE of `matte`,
    /// so a condition that reads the status in place of its parameter
    /// fails the table.
    fn background_status(state: BackgroundState, matte: bool, waiting: bool) -> Status {
        Status {
            background: state,
            matte_available: !matte,
            background_waiting: waiting,
            ..running(COVERED)
        }
    }

    #[test]
    fn the_background_condition_table() {
        let mut checked = 0;
        for (state, matte, waiting, fault) in FAULTS {
            let status = background_status(state, matte, waiting);
            for sent in [None, Some(SENT[0]), Some(SENT[1]), Some(SENT[2])] {
                let expected = match (sent, fault) {
                    (Some(sent), Some(fault)) => Some(BackgroundNote { fault, sent }),
                    _ => None,
                };
                let got = background_condition(&status, matte, sent);
                assert_eq!(got, expected, "{state:?} {matte} {waiting} {sent:?}");
                checked += 1;
            }
        }
        // Every state, each with every pair of flags, is in the table.
        for state in BACKGROUND_STATES {
            assert_eq!(FAULTS.iter().filter(|row| row.0 == state).count(), 4);
        }
        assert_eq!(checked, 6 * 4 * 4);
    }

    const WAITING_BLUR: Option<BackgroundNote> = Some(waiting(NoMatteOutput::Blurred));
    const CANNOT_RUN_BLUR: Option<BackgroundNote> = Some(cannot_run(NoMatteOutput::Blurred));

    /// Feeds `condition` at each of `millis` after `start`; what the last
    /// one showed.
    fn feed_background(
        clock: &mut BackgroundNoteClock,
        start: Instant,
        condition: Option<BackgroundNote>,
        millis: impl IntoIterator<Item = u64>,
    ) -> Option<BackgroundNote> {
        let mut shown = None;
        for ms in millis {
            shown = clock.seen(condition, start + Duration::from_millis(ms));
        }
        shown
    }

    #[test]
    fn a_single_matte_frame_does_not_flash_the_note_off() {
        let (mut clock, start) = (BackgroundNoteClock::default(), Instant::now());
        assert_eq!(
            feed_background(&mut clock, start, WAITING_BLUR, [0, 33]),
            WAITING_BLUR
        );
        assert_eq!(feed_background(&mut clock, start, None, [66]), WAITING_BLUR);
        assert_eq!(
            feed_background(&mut clock, start, WAITING_BLUR, [99]),
            WAITING_BLUR
        );
    }

    #[test]
    fn the_note_goes_after_the_hide_delay() {
        let (mut clock, start) = (BackgroundNoteClock::default(), Instant::now());
        feed_background(&mut clock, start, WAITING_BLUR, [0, 500]);
        assert_eq!(
            feed_background(&mut clock, start, None, [600, 1499]),
            WAITING_BLUR
        );
        assert_eq!(feed_background(&mut clock, start, None, [1500]), None);
        // Gone for good: a later `None` does not bring it back.
        assert_eq!(feed_background(&mut clock, start, None, [1600]), None);
    }

    #[test]
    fn a_cannot_run_note_shows_at_once() {
        let (mut clock, start) = (BackgroundNoteClock::default(), Instant::now());
        assert_eq!(
            feed_background(&mut clock, start, CANNOT_RUN_BLUR, [0]),
            CANNOT_RUN_BLUR
        );
    }

    #[test]
    fn the_latest_condition_replaces_the_note() {
        let (mut clock, start) = (BackgroundNoteClock::default(), Instant::now());
        feed_background(&mut clock, start, WAITING_BLUR, [0]);
        assert_eq!(
            feed_background(&mut clock, start, CANNOT_RUN_BLUR, [33]),
            CANNOT_RUN_BLUR
        );
        assert_eq!(
            feed_background(&mut clock, start, None, [500]),
            CANNOT_RUN_BLUR
        );
        let image = Some(cannot_run(NoMatteOutput::Picture));
        assert_eq!(feed_background(&mut clock, start, image, [600]), image);
    }

    #[test]
    fn an_earlier_now_counts_as_the_instant_seen() {
        let (mut clock, start) = (BackgroundNoteClock::default(), Instant::now());
        let later = start + Duration::from_secs(5);
        assert_eq!(clock.seen(WAITING_BLUR, later), WAITING_BLUR);
        // An earlier instant than the one stored is no time after it.
        assert_eq!(clock.seen(None, start), WAITING_BLUR);
        assert_eq!(clock.seen(None, later + MASK_NOTE_HIDE_DELAY), None);
    }

    #[test]
    fn feeding_the_background_clock_twice_at_one_instant_changes_nothing() {
        let start = Instant::now();
        for condition in [None, WAITING_BLUR, CANNOT_RUN_BLUR] {
            let mut once = BackgroundNoteClock::default();
            let mut twice = BackgroundNoteClock::default();
            feed_background(&mut once, start, WAITING_BLUR, [0]);
            feed_background(&mut twice, start, WAITING_BLUR, [0]);
            let first = feed_background(&mut once, start, condition, [700]);
            feed_background(&mut twice, start, condition, [700]);
            assert_eq!(feed_background(&mut twice, start, condition, [700]), first);
            for ms in [1000, 1699, 1700, 2000] {
                assert_eq!(
                    feed_background(&mut once, start, None, [ms]),
                    feed_background(&mut twice, start, None, [ms]),
                    "{condition:?} {ms}"
                );
            }
        }
    }

    #[test]
    fn clearing_the_clock_drops_the_note() {
        let (mut clock, start) = (BackgroundNoteClock::default(), Instant::now());
        feed_background(&mut clock, start, CANNOT_RUN_BLUR, [0]);
        clock.clear();
        assert_eq!(feed_background(&mut clock, start, None, [1]), None);
    }

    /// The three rows that say what is sent with no matte, with facts that
    /// reach each.
    fn background_rows() -> [(Row, Facts); 3] {
        [
            (Row::FaceCovered, facts()),
            (Row::NoPerson, showing(PolicyOutput::NoPerson)),
            (Row::FaceNotFoundBlurred, showing(BLUR)),
        ]
    }

    #[test]
    fn the_background_note_replaces_the_strip_on_its_three_rows() {
        for (row, input) in background_rows() {
            for (note, id) in BACKGROUND_NOTES {
                let with = Facts {
                    background_note: Some(note),
                    ..input.clone()
                };
                let shown = view(&with);
                assert_eq!(shown.row, row, "{note:?}");
                assert_eq!(shown.picture, preview(Some(id)), "{row:?} {note:?}");
            }
        }
        // On the face-covered row the note wins over the guide and every
        // mask note but the unmasked one, which is said first
        // (`a_face_without_its_mask_is_said_before_the_background_note`).
        let guided = Facts {
            readers: Readers::NoReader,
            guide: true,
            ..facts()
        };
        for (note, id) in BACKGROUND_NOTES {
            for mask_note in [None, STANDING, BLURRED, Some(MaskNote::Unavailable)] {
                let with = Facts {
                    background_note: Some(note),
                    mask_note,
                    ..guided.clone()
                };
                let shown = view(&with);
                assert_eq!(shown.row, Row::FaceCovered);
                assert_eq!(shown.picture, preview(Some(id)), "{mask_note:?}");
            }
        }
    }

    #[test]
    fn a_face_without_its_mask_is_said_before_the_background_note() {
        let unmasked_id = MaskNote::Unmasked.strip_id();
        for (note, id) in BACKGROUND_NOTES {
            let with = Facts {
                background_note: Some(note),
                mask_note: Some(MaskNote::Unmasked),
                ..facts()
            };
            let shown = view(&with);
            assert_eq!(shown.row, Row::FaceCovered);
            assert_eq!(shown.picture, preview(Some(unmasked_id)), "{note:?}");
            // The tray still says the background note.
            let tray = tray::tray_view(&with, true, None);
            assert_eq!(tray.sentence, Message::plain(note.strip_id()), "{note:?}");
            // On the other two rows the background note still leads.
            for row in [Row::NoPerson, Row::FaceNotFoundBlurred] {
                assert_eq!(strip_id(row, &with), Some(id), "{note:?} {row:?}");
            }
            // Also before the strip of a setting not in effect.
            let not_in_effect = Facts {
                background_note: Some(note),
                mask_note: Some(MaskNote::Unmasked),
                ..replaced(facts(), true, true, true)
            };
            assert_eq!(
                strip_id(Row::FaceCovered, &not_in_effect),
                Some(unmasked_id),
                "{note:?}"
            );
            // A pin: under any other mask note the background note leads.
            for mask_note in [STANDING, BLURRED, Some(MaskNote::Unavailable)] {
                let other = Facts {
                    mask_note,
                    ..with.clone()
                };
                assert_eq!(view(&other).picture, preview(Some(id)), "{mask_note:?}");
            }
        }
    }

    #[test]
    fn the_background_note_keeps_the_line_while_it_leads() {
        let unmasked_id = MaskNote::Unmasked.strip_id();
        for (note, id) in BACKGROUND_NOTES {
            let cases = [
                (Some(MaskNote::Unmasked), true, id),
                (Some(MaskNote::Unmasked), false, unmasked_id),
                (None, false, id),
                (None, true, id),
            ];
            for (mask_note, leads, expected) in cases {
                let with = Facts {
                    background_note: Some(note),
                    mask_note,
                    background_note_leads: leads,
                    ..facts()
                };
                let shown = view(&with);
                assert_eq!(shown.row, Row::FaceCovered);
                let case = format!("{note:?} {mask_note:?} {leads}");
                assert_eq!(shown.picture, preview(Some(expected)), "{case}");
                // The other two rows and the tray say the background note.
                for row in [Row::NoPerson, Row::FaceNotFoundBlurred] {
                    assert_eq!(strip_id(row, &with), Some(id), "{case} {row:?}");
                }
                let tray = tray::tray_view(&with, true, None);
                assert_eq!(tray.sentence, Message::plain(id), "{case}");
            }
        }
    }

    #[test]
    fn a_background_note_never_replaces_a_bare_face_row() {
        let bare = [
            (
                Row::BareFaceSent,
                Facts {
                    published: Some(AS_IS),
                    ..facts()
                },
            ),
            (
                Row::BareFaceLastSent,
                Facts {
                    published: Some(AS_IS),
                    liveness: Liveness::Stopped,
                    ..facts()
                },
            ),
            (Row::BareFaceShownHere, showing(AS_IS)),
        ];
        assert_background_note_changes_nothing(bare);
    }

    #[test]
    fn a_background_note_never_replaces_a_not_covering_row() {
        let not_covering = [
            (
                Row::NotCoveringSent,
                Facts {
                    published: Some(NOT_COVERING),
                    ..showing(NOT_COVERING)
                },
            ),
            (
                Row::NotCoveringLastSent,
                Facts {
                    published: Some(NOT_COVERING),
                    liveness: Liveness::Stopped,
                    ..facts()
                },
            ),
            (
                Row::NotCoveringShownHere,
                Facts {
                    readers: Readers::NoReader,
                    ..showing(NOT_COVERING)
                },
            ),
        ];
        assert_background_note_changes_nothing(not_covering);
    }

    /// Each background note, and each own picture's note, leaves each
    /// `(row, facts)` view, its warning included, as it is without the note.
    fn assert_background_note_changes_nothing(cases: [(Row, Facts); 3]) {
        for (row, input) in cases {
            let without = view(&input);
            assert_eq!(without.row, row);
            for (note, _) in every_own_note() {
                let shown = view(&owned(note, input.clone()));
                assert_eq!(shown, without, "{row:?} {note:?}");
                assert_eq!(
                    shown.bare_output_warning(),
                    without.bare_output_warning(),
                    "{row:?} {note:?}"
                );
            }
            for (note, _) in BACKGROUND_NOTES {
                let with = Facts {
                    background_note: Some(note),
                    ..input.clone()
                };
                let shown = view(&with);
                assert_eq!(shown, without, "{row:?} {note:?}");
                assert_eq!(
                    shown.bare_output_warning(),
                    without.bare_output_warning(),
                    "{row:?} {note:?}"
                );
            }
        }
    }

    // A background note changes no row but its three, and on those only the
    // strip. One sweep of `every_facts`, split by the published policy; each
    // part asserts how many (fact, note) pairs fell on the three rows.

    #[test]
    fn a_background_note_changes_no_other_row_published_none() {
        assert_a_background_note_changes_no_other_row(PUBLISHED[0], 79_872);
    }

    #[test]
    fn a_background_note_changes_no_other_row_published_covered() {
        assert_a_background_note_changes_no_other_row(PUBLISHED[1], 79_872);
    }

    #[test]
    fn a_background_note_changes_no_other_row_published_as_is() {
        assert_a_background_note_changes_no_other_row(PUBLISHED[2], 18_432);
    }

    #[test]
    fn a_background_note_changes_no_other_row_published_not_covering() {
        assert_a_background_note_changes_no_other_row(PUBLISHED[3], 18_432);
    }

    /// The four parts above cover `facts_published(&PUBLISHED)` exactly: one
    /// part per published value, each asserting its own count; a fifth value
    /// changes `PUBLISHED`'s length and fails this. The rest of
    /// `every_facts`, its camera's end awaited or overdue, reaches none of
    /// the three rows (rule 3a of `window_row` outranks them).
    const _: () = assert!(PUBLISHED.len() * FACTS_PER_PUBLISHED == 2 * 2 * 4 * 2 * 383_616);

    /// A part of `facts_published` is the whole's facts of that value, in
    /// the whole's order: a part that decoded its value's digit with the
    /// whole's radix would walk a quarter of itself four times, which no
    /// count sees. The first 10,000 reach past the first block of the
    /// published digit (1,776 facts). The whole is `facts_published` over
    /// all four values, so this catches a wrong radix for the published
    /// digit but not that digit moved to another position in the decoding
    /// (part and whole would move together); its position is pinned by
    /// nothing but reading.
    #[test]
    fn a_part_of_every_facts_is_the_wholes_facts_of_its_value() {
        for value in PUBLISHED {
            let whole = every_facts().filter(|facts| facts.published == value);
            assert!(
                facts_published(&[value])
                    .take(10_000)
                    .eq(whole.take(10_000)),
                "{value:?}"
            );
        }
    }

    /// The check of the four tests above over the facts whose published
    /// policy is `published`; asserts that the whole part was walked and
    /// that exactly `on_rows` (fact, note) pairs fell on the three rows.
    fn assert_a_background_note_changes_no_other_row(
        published: Option<PolicyOutput>,
        on_rows: usize,
    ) {
        let three = [Row::FaceCovered, Row::NoPerson, Row::FaceNotFoundBlurred];
        let (mut walked, mut on_three) = (0_usize, 0_usize);
        for input in facts_published(&[published]) {
            assert_eq!(input.published, published, "{input:?}");
            walked += 1;
            let without = view(&input);
            for (note, id) in BACKGROUND_NOTES {
                let with = view(&Facts {
                    background_note: Some(note),
                    ..input.clone()
                });
                if three.contains(&without.row) {
                    assert_eq!(
                        StateView {
                            picture: without.picture.clone(),
                            ..with.clone()
                        },
                        without,
                        "{input:?} {note:?}"
                    );
                    assert_eq!(with.strip(), Some(&Message::plain(id)), "{note:?}");
                    on_three += 1;
                } else {
                    assert_eq!(with, without, "{input:?} {note:?}");
                }
            }
        }
        assert_eq!(walked, FACTS_PER_PUBLISHED, "{published:?}");
        assert_eq!(on_three, on_rows, "{published:?}");
    }

    // The own picture's notes.

    const OWN_NOTES: [(OwnNote, &str); 8] = [
        (
            OwnNote::Refused(OwnFailure::Refused(Refused::TooLarge)),
            "state-strip-own-too-large",
        ),
        (
            OwnNote::Refused(OwnFailure::Refused(Refused::TooWide)),
            "state-strip-own-too-wide",
        ),
        (
            OwnNote::Refused(OwnFailure::Refused(Refused::Unreadable)),
            "state-strip-own-unreadable",
        ),
        (
            OwnNote::Refused(OwnFailure::Refused(Refused::NotAPicture)),
            "state-strip-own-unreadable",
        ),
        (
            OwnNote::Refused(OwnFailure::Refused(Refused::Empty)),
            "state-strip-own-empty",
        ),
        (
            OwnNote::Refused(OwnFailure::NotKept),
            "state-strip-own-not-kept",
        ),
        (OwnNote::NotRemoved, "state-strip-own-not-removed"),
        (OwnNote::Missing, "state-strip-own-missing"),
    ];

    const COVERS_LITTLE: (OwnNote, &str) = (OwnNote::CoversLittle, "state-strip-own-covers-little");

    /// Every own note with its strip's identifier: the answers to an act
    /// and `Missing` ([`OWN_NOTES`]), then `CoversLittle`.
    fn every_own_note() -> impl Iterator<Item = (OwnNote, &'static str)> {
        OWN_NOTES.into_iter().chain([COVERS_LITTLE])
    }

    fn owned(note: OwnNote, facts: Facts) -> Facts {
        Facts {
            own_note: Some(note),
            ..facts
        }
    }

    /// The number of `Refused` kinds, pinned by an exhaustive match, so a
    /// new kind fails here until [`OWN_NOTES`] lists it.
    fn refused_kinds(kind: Refused) -> usize {
        match kind {
            Refused::Unreadable
            | Refused::TooLarge
            | Refused::TooWide
            | Refused::NotAPicture
            | Refused::Empty => 5,
        }
    }

    #[test]
    fn the_new_strip_ids_are_listed() {
        let refusals = OWN_NOTES
            .iter()
            .filter(|(note, _)| matches!(note, OwnNote::Refused(OwnFailure::Refused(_))))
            .count();
        assert_eq!(refusals, refused_kinds(Refused::Empty));
        for (note, id) in every_own_note() {
            assert_eq!(note.strip_id(), id, "{note:?}");
            assert!(id.starts_with("state-strip-own-"), "{id}");
            assert!(STATE_IDS.contains(&id), "{id}");
        }
        let ids: HashSet<_> = every_own_note().map(|(_, id)| id).collect();
        assert_eq!(ids.len(), 8);
    }

    #[test]
    fn covers_little_only_on_face_covered() {
        let (note, id) = COVERS_LITTLE;
        let input = owned(note, facts());
        for row in ROWS {
            let given = strip_id(row, &input) == Some(id);
            assert_eq!(given, row == Row::FaceCovered, "{row:?}");
        }
        assert_eq!(view(&input).picture, preview(Some(id)));
    }

    #[test]
    fn refused_and_missing_on_face_covered_and_no_person() {
        for (note, id) in OWN_NOTES {
            let input = owned(note, facts());
            for row in ROWS {
                let given = strip_id(row, &input) == Some(id);
                let expected = matches!(row, Row::FaceCovered | Row::NoPerson);
                assert_eq!(given, expected, "{row:?} {note:?}");
            }
            let nobody = owned(note, showing(PolicyOutput::NoPerson));
            assert_eq!(view(&nobody).picture, preview(Some(id)), "{note:?}");
        }
    }

    #[test]
    fn the_face_lost_blurred_row_keeps_its_own_sentence() {
        for (note, _) in every_own_note() {
            let input = owned(note, showing(BLUR));
            let shown = view(&input);
            assert_eq!(shown.row, Row::FaceNotFoundBlurred);
            let strip = Some("state-strip-face-lost-blurred");
            assert_eq!(shown.picture, preview(strip), "{note:?}");
        }
    }

    #[test]
    fn the_own_note_comes_before_the_guide() {
        for (note, id) in every_own_note() {
            let input = owned(note, guided(reader_less(facts())));
            assert_eq!(strip_id(Row::FaceCovered, &input), Some(id), "{note:?}");
            let on_nobody = if note == OwnNote::CoversLittle {
                GUIDE
            } else {
                Some(id)
            };
            assert_eq!(strip_id(Row::NoPerson, &input), on_nobody, "{note:?}");
        }
    }

    #[test]
    fn the_background_note_wins_over_an_own_note() {
        for (row, input) in background_rows() {
            for (background, id) in BACKGROUND_NOTES {
                for (note, _) in every_own_note() {
                    let with = Facts {
                        background_note: Some(background),
                        ..owned(note, input.clone())
                    };
                    assert_eq!(view(&with).picture, preview(Some(id)), "{row:?} {note:?}");
                }
            }
        }
    }

    /// Swept with one note of each rule `preview_strip` applies (said on
    /// both rows; said on the face-covered row only): all nine over every
    /// fact take minutes, and the notes of one rule differ only by id.
    #[test]
    fn an_own_note_changes_no_other_row_and_nothing_but_the_strip() {
        let two = [Row::FaceCovered, Row::NoPerson];
        let mut on_two = 0_u64;
        for input in every_facts() {
            let without = view(&input);
            for (note, id) in [(OwnNote::Missing, "state-strip-own-missing"), COVERS_LITTLE] {
                let with = view(&owned(note, input.clone()));
                if two.contains(&without.row) {
                    let picture = without.picture.clone();
                    assert_eq!(
                        StateView {
                            picture,
                            ..with.clone()
                        },
                        without
                    );
                    if with.strip() == Some(&Message::plain(id)) {
                        on_two += 1;
                    }
                } else {
                    assert_eq!(with, without, "{input:?} {note:?}");
                }
            }
        }
        assert!(on_two > 0);
    }

    #[test]
    fn the_own_notes_follow_their_precedence_and_the_emoji_style() {
        let refused = OwnNote::Refused(OwnFailure::NotKept);
        for answer in [Some(refused), Some(OwnNote::NotRemoved)] {
            for (own, held, little) in [(true, false, false), (true, true, true)] {
                assert_eq!(own_note(true, answer, own, held, little), answer);
            }
        }
        assert_eq!(
            own_note(true, None, true, false, false),
            Some(OwnNote::Missing)
        );
        assert_eq!(
            own_note(true, None, true, true, true),
            Some(OwnNote::CoversLittle)
        );
        assert_eq!(own_note(true, None, true, true, false), None);
        // A bundled choice: the held picture's measure says nothing.
        assert_eq!(own_note(true, None, false, true, true), None);
        assert_eq!(own_note(true, None, false, false, false), None);
        // Under another style nothing is said, not even an answer.
        for answer in [None, Some(refused), Some(OwnNote::NotRemoved)] {
            assert_eq!(own_note(false, answer, true, false, true), None);
        }
    }

    /// Whether `sentence` names the reader's byte limit (`MAX_BYTES` in
    /// megabytes) with `locale`'s unit, compared with its whitespace
    /// removed, so a language may write a space or a no-break space between
    /// the number and the unit (German writes „15 MB“, English "15MB").
    fn names_the_byte_limit(locale: crate::i18n::Locale, sentence: &str) -> bool {
        use crate::i18n::Locale;
        let unit = match locale {
            // French systems show megabytes as "Mo" (mégaoctet).
            Locale::Fr => "Mo",
            // Russian and Ukrainian write the unit in Cyrillic: М (U+041C)
            // and Б (U+0411), "МБ".
            Locale::Ru | Locale::Uk => "\u{41C}\u{411}",
            Locale::En
            | Locale::Ko
            | Locale::De
            | Locale::Es
            | Locale::PtBr
            | Locale::Pl
            | Locale::Tr
            | Locale::Id
            | Locale::Ja
            | Locale::Pseudo => "MB",
        };
        let megabytes = format!("{}{unit}", crate::own_cover::MAX_BYTES / (1024 * 1024));
        // `char::is_whitespace` covers U+00A0 and U+202F too.
        let packed: String = sentence.chars().filter(|c| !c.is_whitespace()).collect();
        packed.contains(&megabytes)
    }

    /// The byte and side limits the refusal sentences name are the
    /// reader's own (`MAX_BYTES` as megabytes in each language's unit,
    /// `MAX_SIDE`), in every shipped language; a sentence in another
    /// language's unit does not count.
    #[test]
    fn the_refusal_sentences_name_the_readers_limits() {
        use crate::i18n::{Locale, Strings};
        let side = crate::own_cover::MAX_SIDE.to_string();
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            let strings = Strings::new(locale);
            let large = strings.label("state-strip-own-too-large");
            if !names_the_byte_limit(locale, &large) {
                problems.push(format!("{locale:?} state-strip-own-too-large: {large}"));
            }
            let wide = strings.label("state-strip-own-too-wide");
            if !wide.contains(&side) {
                problems.push(format!("{locale:?} state-strip-own-too-wide: {wide}"));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
        let french = "Les images de plus de 15\u{a0}Mo ne peuvent pas être utilisées";
        assert!(names_the_byte_limit(Locale::Fr, french));
        assert!(!names_the_byte_limit(
            Locale::Fr,
            "Les images de plus de 15 MB"
        ));
        assert!(!names_the_byte_limit(Locale::Fr, "Les images trop lourdes"));
        assert!(!names_the_byte_limit(
            Locale::En,
            "Pictures larger than 15 Mo"
        ));
    }

    // The setup steps (ui-spec 4.1).

    const ACCESSES: [Access; 3] = [Access::Granted, Access::Pending, Access::Refused];
    const LISTED: [Option<bool>; 3] = [None, Some(false), Some(true)];

    fn driver_states() -> [DriverSetup; 13] {
        [
            DriverSetup::NotApplicable,
            DriverSetup::Unknown,
            DriverSetup::NotRequested,
            DriverSetup::AwaitingApproval,
            DriverSetup::Approved,
            DriverSetup::ApprovedNotVisible,
            DriverSetup::AfterRestart,
            DriverSetup::Failed(SetupFailure::NotInstalledBundle),
            DriverSetup::Failed(SetupFailure::BlockedByPolicy),
            DriverSetup::Failed(SetupFailure::InvalidBundle),
            DriverSetup::Failed(SetupFailure::Other),
            DriverSetup::Failed(SetupFailure::StateUnreadable),
            DriverSetup::Finding,
        ]
    }

    /// `state` and `listed` with the camera system free to open, as on
    /// every launch once the extension is in place.
    fn driver(state: DriverSetup, listed: Option<bool>) -> DriverFacts {
        gated(state, listed, true)
    }

    fn gated(state: DriverSetup, listed: Option<bool>, may_open: bool) -> DriverFacts {
        DriverFacts {
            state,
            listed,
            may_open,
            replacing: false,
            listed_stays: false,
            in_place: true,
            ..DriverFacts::NOT_APPLICABLE
        }
    }

    /// Every input of [`setup_step`], with the two flags.
    fn every_setup_input() -> Vec<(Access, DriverFacts, bool, bool)> {
        let mut all = Vec::new();
        for access in ACCESSES {
            for state in driver_states() {
                for (listed, may_open) in LISTED.into_iter().flat_map(|l| [(l, false), (l, true)]) {
                    for (after, long) in
                        [(false, false), (false, true), (true, false), (true, true)]
                    {
                        all.push((access, gated(state, listed, may_open), after, long));
                    }
                }
            }
        }
        all
    }

    /// The driver's half of the rule written out as a table, row by row:
    /// the Garim Camera step, whatever the access. Checking and the finding
    /// frame give way past the wait only while the camera system may open.
    fn expected_driver_step(facts: DriverFacts, after_step: bool, long: bool) -> Option<SetupStep> {
        use DriverSetup as D;
        use DriverStep as S;
        use SetupFailure as F;
        let screen = |step| Some(SetupStep::Driver(step));
        let gives_way = long && facts.may_open;
        let checking = (!gives_way).then_some(SetupStep::Checking);
        match (facts.state, facts.listed, facts.may_open) {
            (D::NotApplicable, ..) | (_, Some(true), _) => None,
            (D::Finding, ..) => (!gives_way).then_some(SetupStep::Driver(S::Finding)),
            (_, None, true) => checking,
            (D::NotRequested, ..) => screen(S::Install),
            (D::AwaitingApproval, ..) => screen(S::SwitchOn),
            (D::ApprovedNotVisible, ..) => screen(S::RestartGarim),
            (D::AfterRestart, ..) => screen(S::RestartMac),
            (D::Failed(F::NotInstalledBundle), ..) => screen(S::MoveToApplications),
            (D::Failed(F::BlockedByPolicy), ..) => screen(S::Blocked),
            (D::Failed(F::InvalidBundle | F::Other), ..) => screen(S::Failed),
            (D::Failed(F::StateUnreadable), ..) => screen(S::Unreadable),
            (D::Unknown | D::Approved, _, false) => checking,
            (D::Unknown, _, true) => checking.filter(|_| after_step),
            (D::Approved, _, true) => None,
        }
    }

    /// The rule written out as a table: the Garim Camera step first, for
    /// every access (a pending access has no main view to keep, so it
    /// counts as after a step); then a pending access's step; else none.
    fn expected_step(
        access: Access,
        facts: DriverFacts,
        after_step: bool,
        long: bool,
    ) -> Option<SetupStep> {
        let pending = access == Access::Pending;
        expected_driver_step(facts, after_step || pending, long)
            .or(pending.then_some(SetupStep::CameraAccess))
    }

    #[test]
    fn the_setup_step_table() {
        for (access, facts, after, long) in every_setup_input() {
            assert_eq!(
                setup_step(access, facts, after, long, Restart::No),
                expected_step(access, facts, after, long),
                "{access:?} {facts:?} after {after} long {long}"
            );
        }
        // With a look on its way, a state before the look lands on
        // checking, and a settled one on the main view or (access pending)
        // the access step, never a Garim Camera screen.
        for access in ACCESSES {
            let step = |state, listed| {
                setup_step(access, driver(state, listed), false, false, Restart::No)
            };
            let settled = (access == Access::Pending).then_some(SetupStep::CameraAccess);
            assert_eq!(
                step(DriverSetup::NotRequested, None),
                Some(SetupStep::Checking),
                "{access:?}"
            );
            assert_eq!(
                step(DriverSetup::Approved, None),
                Some(SetupStep::Checking),
                "{access:?}"
            );
            assert_eq!(
                step(DriverSetup::Approved, Some(false)),
                settled,
                "{access:?}"
            );
            assert_eq!(
                step(DriverSetup::Unknown, Some(true)),
                settled,
                "{access:?}"
            );
        }
        // A pending access has no main view to keep its picture for: an
        // unknown state is the checking frame, not the access step.
        assert_eq!(
            setup_step(
                Access::Pending,
                driver(DriverSetup::Unknown, Some(false)),
                false,
                false,
                Restart::No
            ),
            Some(SetupStep::Checking)
        );
    }

    /// The rows that tell the Garim Camera first order from the access
    /// first one.
    #[test]
    fn a_pending_access_waits_for_the_garim_camera_step() {
        let pending = |state, listed| {
            setup_step(
                Access::Pending,
                driver(state, listed),
                false,
                false,
                Restart::No,
            )
        };
        assert_eq!(
            pending(DriverSetup::NotRequested, Some(false)),
            Some(SetupStep::Driver(DriverStep::Install))
        );
        assert_eq!(
            pending(DriverSetup::Approved, None),
            Some(SetupStep::Checking)
        );
        // A wait that ran out gives way to the access step.
        assert_eq!(
            setup_step(
                Access::Pending,
                driver(DriverSetup::Unknown, None),
                true,
                true,
                Restart::No
            ),
            Some(SetupStep::CameraAccess)
        );
    }

    #[test]
    fn pending_access_never_reaches_the_main_view() {
        for (access, facts, after, long) in every_setup_input() {
            if access == Access::Pending {
                assert!(
                    setup_step(access, facts, after, long, Restart::No).is_some(),
                    "{facts:?} after {after} long {long}"
                );
            }
        }
    }

    #[test]
    fn a_listed_camera_never_shows_a_driver_step() {
        for (access, facts, after, long) in every_setup_input() {
            if facts.listed == Some(true) {
                let expected = (access == Access::Pending).then_some(SetupStep::CameraAccess);
                assert_eq!(
                    setup_step(access, facts, after, long, Restart::No),
                    expected,
                    "{access:?} {facts:?}"
                );
            }
        }
    }

    #[test]
    fn an_unsettled_state_after_the_first_look_keeps_the_main_view() {
        let unsettled = driver(DriverSetup::Unknown, Some(false));
        assert!(driver_unsettled(unsettled));
        assert_eq!(
            setup_step(Access::Granted, unsettled, false, false, Restart::No),
            None
        );
        // Right after a step the window waits on the checking frame.
        assert_eq!(
            setup_step(Access::Granted, unsettled, true, false, Restart::No),
            Some(SetupStep::Checking)
        );
        // Not looked for yet is unsettled too; a settled state is not, and
        // a system without the step never is.
        assert!(driver_unsettled(driver(DriverSetup::NotRequested, None)));
        assert!(!driver_unsettled(driver(
            DriverSetup::NotRequested,
            Some(false)
        )));
        assert!(!driver_unsettled(DriverFacts::NOT_APPLICABLE));
    }

    /// A refused access shows the Garim Camera step as a granted one does,
    /// and none once no such step remains (the main view and its
    /// permission panel).
    #[test]
    fn a_refused_access_shows_the_extension_step_before_the_panel() {
        for (access, facts, after, long) in every_setup_input() {
            if access == Access::Refused {
                assert_eq!(
                    setup_step(access, facts, after, long, Restart::No),
                    expected_driver_step(facts, after, long),
                    "{facts:?} after {after} long {long}"
                );
            }
        }
        let refused = |state, listed| {
            setup_step(
                Access::Refused,
                driver(state, listed),
                false,
                false,
                Restart::No,
            )
        };
        assert_eq!(
            refused(DriverSetup::NotRequested, Some(false)),
            Some(SetupStep::Driver(DriverStep::Install))
        );
        assert_eq!(refused(DriverSetup::Approved, Some(true)), None);
    }

    /// While the camera system may not open, nothing can start: every
    /// state of a system with the step, the camera not listed, keeps a
    /// setup frame, whatever the access and the two flags.
    #[test]
    fn no_main_view_under_a_held_gate_while_the_state_has_a_step() {
        for (access, facts, after, long) in every_setup_input() {
            let held = !facts.may_open
                && facts.listed != Some(true)
                && facts.state != DriverSetup::NotApplicable;
            if held {
                assert!(
                    setup_step(access, facts, after, long, Restart::No).is_some(),
                    "{access:?} {facts:?} after {after} long {long}"
                );
            }
        }
    }

    /// "Not listed yet" means checking only while a look is on its way;
    /// under a held gate no look is coming and the state's own screen shows.
    #[test]
    fn listed_unknown_is_checking_only_when_a_look_is_coming() {
        let step = |state, may_open| {
            setup_step(
                Access::Granted,
                gated(state, None, may_open),
                false,
                false,
                Restart::No,
            )
        };
        let install = Some(SetupStep::Driver(DriverStep::Install));
        assert_eq!(
            step(DriverSetup::NotRequested, true),
            Some(SetupStep::Checking)
        );
        assert_eq!(step(DriverSetup::NotRequested, false), install);
        assert_eq!(
            step(DriverSetup::AwaitingApproval, false),
            Some(SetupStep::Driver(DriverStep::SwitchOn))
        );
        // Nothing may start under a held gate: no main view to keep.
        assert_eq!(step(DriverSetup::Unknown, false), Some(SetupStep::Checking));
        assert_eq!(
            step(DriverSetup::Approved, false),
            Some(SetupStep::Checking)
        );
        // Under a held gate the wait does not give way.
        let held = gated(DriverSetup::Unknown, None, false);
        assert_eq!(
            setup_step(Access::Granted, held, true, true, Restart::No),
            Some(SetupStep::Checking)
        );
    }

    #[test]
    fn finding_is_its_frame_until_listed_whatever_the_gate() {
        let finding = Some(SetupStep::Driver(DriverStep::Finding));
        for access in ACCESSES {
            for listed in [None, Some(false)] {
                for may_open in [false, true] {
                    let facts = gated(DriverSetup::Finding, listed, may_open);
                    assert_eq!(
                        setup_step(access, facts, false, false, Restart::No),
                        finding,
                        "{facts:?}"
                    );
                    assert!(driver_unsettled(facts), "{facts:?}");
                }
            }
            let listed = driver(DriverSetup::Finding, Some(true));
            let settled = (access == Access::Pending).then_some(SetupStep::CameraAccess);
            assert_eq!(
                setup_step(access, listed, false, false, Restart::No),
                settled
            );
        }
        // It gives way past its wait, as checking does.
        let open = driver(DriverSetup::Finding, None);
        assert_eq!(
            setup_step(Access::Granted, open, true, true, Restart::No),
            None
        );
        assert!(driver_hold(Some(Access::Granted), open, false));
        assert!(!driver_hold(Some(Access::Granted), open, true));
    }

    #[test]
    fn an_unreadable_state_has_its_screen_once_not_listed() {
        let unreadable = DriverSetup::Failed(SetupFailure::StateUnreadable);
        let screen = Some(SetupStep::Driver(DriverStep::Unreadable));
        for may_open in [false, true] {
            let facts = gated(unreadable, Some(false), may_open);
            assert_eq!(
                setup_step(Access::Granted, facts, false, false, Restart::No),
                screen
            );
        }
        assert_eq!(
            setup_step(
                Access::Granted,
                gated(unreadable, None, false),
                false,
                false,
                Restart::No
            ),
            screen
        );
        // A look on its way: checking; listed: none.
        let coming = driver(unreadable, None);
        assert_eq!(
            setup_step(Access::Granted, coming, false, false, Restart::No),
            Some(SetupStep::Checking)
        );
        let listed = driver(unreadable, Some(true));
        assert_eq!(
            setup_step(Access::Granted, listed, false, false, Restart::No),
            None
        );
    }

    /// Walks `snapshots` as the window reads them, one per pass, under
    /// `access`, never past the wait; each with the step expected.
    fn walk(access: Access, snapshots: &[(DriverFacts, Option<SetupStep>)]) {
        let mut after = false;
        for (index, (facts, expected)) in snapshots.iter().enumerate() {
            let step = setup_step(access, *facts, after, false, Restart::No);
            assert_eq!(step, *expected, "{access:?} #{index} {facts:?}");
            after = step.is_some();
        }
    }

    const CHECKING_STEP: Option<SetupStep> = Some(SetupStep::Checking);

    fn screen(step: DriverStep) -> Option<SetupStep> {
        Some(SetupStep::Driver(step))
    }

    /// The end of a walk: the main view with access granted, the access
    /// step with access pending.
    fn the_end(access: Access) -> Option<SetupStep> {
        (access == Access::Pending).then_some(SetupStep::CameraAccess)
    }

    /// (i) a first install: the gate held through Install and SwitchOn,
    /// opened when the extension comes into place.
    #[test]
    fn the_first_install_sequence_draws_install_switch_on_finding_then_none() {
        use DriverSetup as D;
        for access in [Access::Granted, Access::Pending] {
            walk(
                access,
                &[
                    (gated(D::Unknown, None, false), CHECKING_STEP),
                    (
                        gated(D::NotRequested, None, false),
                        screen(DriverStep::Install),
                    ),
                    (
                        gated(D::AwaitingApproval, None, false),
                        screen(DriverStep::SwitchOn),
                    ),
                    (gated(D::Finding, None, true), screen(DriverStep::Finding)),
                    (
                        gated(D::Finding, Some(false), true),
                        screen(DriverStep::Finding),
                    ),
                    (gated(D::Approved, Some(true), true), the_end(access)),
                ],
            );
            // Found too late for this process: reopen Garim.
            walk(
                access,
                &[
                    (
                        gated(D::AwaitingApproval, None, false),
                        screen(DriverStep::SwitchOn),
                    ),
                    (
                        gated(D::Finding, Some(false), true),
                        screen(DriverStep::Finding),
                    ),
                    (
                        gated(D::ApprovedNotVisible, Some(false), true),
                        screen(DriverStep::RestartGarim),
                    ),
                ],
            );
        }
    }

    /// (ii) an ordinary launch and (iii) a launch after an update: checking
    /// until listed, never a Garim Camera screen.
    #[test]
    fn an_ordinary_launch_draws_checking_then_none() {
        use DriverSetup as D;
        for access in [Access::Granted, Access::Pending] {
            walk(
                access,
                &[
                    (gated(D::Unknown, None, false), CHECKING_STEP),
                    (gated(D::Unknown, None, false), CHECKING_STEP),
                    (gated(D::Unknown, None, true), CHECKING_STEP),
                    (gated(D::Approved, Some(true), true), the_end(access)),
                ],
            );
        }
    }

    /// (iv) switched off and on under a running host: no finding frame.
    #[test]
    fn off_and_on_under_a_running_host_never_draws_finding() {
        use DriverSetup as D;
        walk(
            Access::Granted,
            &[
                (gated(D::Approved, Some(true), true), None),
                (
                    gated(D::AwaitingApproval, Some(false), true),
                    screen(DriverStep::SwitchOn),
                ),
                (
                    gated(D::ApprovedNotVisible, Some(false), true),
                    screen(DriverStep::RestartGarim),
                ),
            ],
        );
        // A moment's unknown keeps the picture.
        walk(
            Access::Granted,
            &[
                (gated(D::Approved, Some(true), true), None),
                (gated(D::Unknown, Some(false), true), None),
                (gated(D::Approved, Some(true), true), None),
            ],
        );
    }

    /// A launch whose reads of the extension's state fail: the driver
    /// opens the gate when it gives that value; checking until the first
    /// look, then its screen.
    #[test]
    fn an_unreadable_launch_draws_checking_then_its_screen() {
        use DriverSetup as D;
        let unreadable = D::Failed(SetupFailure::StateUnreadable);
        for access in [Access::Granted, Access::Pending] {
            walk(
                access,
                &[
                    (gated(D::Unknown, None, false), CHECKING_STEP),
                    (gated(unreadable, None, true), CHECKING_STEP),
                    (
                        gated(unreadable, Some(false), true),
                        screen(DriverStep::Unreadable),
                    ),
                ],
            );
        }
    }

    /// A launch after an update that needs approval: checking until the
    /// first look; then none if the camera is listed, the switch otherwise.
    #[test]
    fn an_update_that_needs_approval_draws_checking_then_none_or_switch_on() {
        use DriverSetup as D;
        for access in [Access::Granted, Access::Pending] {
            let start = [
                (gated(D::Unknown, None, false), CHECKING_STEP),
                (gated(D::AwaitingApproval, None, true), CHECKING_STEP),
            ];
            let listed = (
                gated(D::AwaitingApproval, Some(true), true),
                the_end(access),
            );
            let unlisted = (
                gated(D::AwaitingApproval, Some(false), true),
                screen(DriverStep::SwitchOn),
            );
            for last in [listed, unlisted] {
                walk(access, &[start[0], start[1], last]);
            }
        }
    }

    /// Switched on under a running host: the completion settles on the
    /// checking frame after the step, then "reopen Garim".
    #[test]
    fn a_completion_under_a_running_host_settles_on_checking_then_restart_garim() {
        use DriverSetup as D;
        walk(
            Access::Granted,
            &[
                (
                    gated(D::AwaitingApproval, Some(false), true),
                    screen(DriverStep::SwitchOn),
                ),
                (gated(D::Unknown, Some(false), true), CHECKING_STEP),
                (
                    gated(D::ApprovedNotVisible, Some(false), true),
                    screen(DriverStep::RestartGarim),
                ),
            ],
        );
    }

    /// (iv') switched off before the launch, on later.
    #[test]
    fn off_before_the_launch_and_on_later_draws_switch_on_then_finding() {
        use DriverSetup as D;
        for access in [Access::Granted, Access::Pending] {
            walk(
                access,
                &[
                    (gated(D::Unknown, None, false), CHECKING_STEP),
                    (
                        gated(D::AwaitingApproval, None, false),
                        screen(DriverStep::SwitchOn),
                    ),
                    (gated(D::Finding, None, true), screen(DriverStep::Finding)),
                    (gated(D::Approved, Some(true), true), the_end(access)),
                ],
            );
        }
    }

    /// A live covered picture an app reads, with Garim Camera reported
    /// absent.
    fn driver_absent() -> Facts {
        Facts {
            session: SessionState::DriverAbsent,
            ..facts()
        }
    }

    #[test]
    fn the_driver_missing_row_is_held_back_while_checking() {
        let unknown = driver(DriverSetup::Unknown, Some(false));
        let granted = Some(Access::Granted);
        assert!(driver_hold(granted, unknown, false));
        assert!(!driver_hold(granted, unknown, true), "past the limit");
        for access in [None, Some(Access::Pending), Some(Access::Refused)] {
            assert!(!driver_hold(access, unknown, false), "{access:?}");
        }
        for state in driver_states() {
            let facts = driver(state, Some(false));
            let unsettled = matches!(state, DriverSetup::Unknown | DriverSetup::Finding);
            assert_eq!(driver_hold(granted, facts, false), unsettled, "{state:?}");
        }
        assert_eq!(view(&driver_absent()).row, Row::GarimCameraMissing);
        assert_ne!(
            view(&held(driver_absent(), true)).row,
            Row::GarimCameraMissing
        );
    }

    #[test]
    fn the_held_row_keeps_a_live_preview() {
        let shown = view(&held(driver_absent(), true));
        assert!(
            matches!(shown.picture, Picture::Preview { .. }),
            "{shown:?}"
        );
        assert_ne!(shown.row, Row::GarimCameraMissing);
        assert_eq!(shown.row, Row::FaceCovered);
        // Only an absent driver is read otherwise.
        let other = Facts {
            session: SessionState::NotOwner,
            ..facts()
        };
        assert_eq!(held(other.clone(), true), other);
    }

    #[test]
    fn the_hold_ends_with_the_missing_row() {
        assert_eq!(held(driver_absent(), false), driver_absent());
        let shown = view(&held(driver_absent(), false));
        assert_eq!(shown.row, Row::GarimCameraMissing);
    }

    #[test]
    fn the_hold_shows_no_guide_sentence() {
        let input = guided(Facts {
            readers: Readers::Unknown,
            ..driver_absent()
        });
        let shown = view(&held(input.clone(), true));
        assert_eq!(shown.row, Row::FaceCovered);
        assert!(!shown.guide_strip(), "{shown:?}");
        assert!(!held(input.clone(), true).guide);
        // Premise: the same picture without the absent driver carries it.
        let present = Facts {
            session: SessionState::Owner,
            ..input
        };
        assert!(view(&present).guide_strip());
    }

    #[test]
    fn the_hold_shows_no_cannot_update_sentence() {
        let input = cannot_update(Facts {
            readers: Readers::Unknown,
            ..driver_absent()
        });
        let shown = view(&held(input.clone(), true));
        assert_eq!(shown.row, Row::FaceCovered);
        assert!(!shown.cannot_update_strip(), "{shown:?}");
        assert!(!held(input.clone(), true).cannot_update);
        // Premise: the same picture without the absent driver carries it.
        let present = Facts {
            session: SessionState::Owner,
            ..input.clone()
        };
        assert!(view(&present).cannot_update_strip());
        // A session the hold does not rewrite keeps it.
        assert_eq!(held(present.clone(), true), present);
    }

    /// A working preview whose driver state is briefly unknown keeps its
    /// first-run sentence: only a session the hold rewrites loses it.
    #[test]
    fn the_hold_leaves_the_guide_on_a_session_that_is_not_absent() {
        let input = guided(Facts {
            readers: Readers::Unknown,
            ..facts()
        });
        let held_facts = held(input.clone(), true);
        assert_eq!(held_facts, input);
        assert!(held_facts.guide);
        assert!(view(&held_facts).guide_strip());
    }

    #[test]
    fn progress_is_two_segments_or_none() {
        let unlisted = driver(DriverSetup::NotRequested, Some(false));
        let unknown = driver(DriverSetup::Unknown, None);
        let install = SetupStep::Driver(DriverStep::Install);
        for facts in [unlisted, unknown] {
            assert_eq!(setup_progress(install, facts), Some((1, 2)));
            assert_eq!(setup_progress(SetupStep::Checking, facts), None);
            // The access step shows its place only once Garim Camera is
            // listed: a wait that ran out is not step 1 done.
            assert_eq!(setup_progress(SetupStep::CameraAccess, facts), None);
        }
        let listed = driver(DriverSetup::Approved, Some(true));
        assert_eq!(
            setup_progress(SetupStep::CameraAccess, listed),
            Some((2, 2))
        );
        assert_eq!(setup_progress(install, listed), None);
        assert_eq!(setup_progress(SetupStep::Checking, listed), None);
        assert_eq!(
            setup_progress(
                SetupStep::CameraAccess,
                driver(DriverSetup::Approved, Some(false))
            ),
            None
        );
        let none = DriverFacts::NOT_APPLICABLE;
        for step in [SetupStep::CameraAccess, install, SetupStep::Checking] {
            assert_eq!(setup_progress(step, none), None, "{step:?}");
        }
        // Never one segment.
        for (access, facts, after, long) in every_setup_input() {
            if let Some(step) = setup_step(access, facts, after, long, Restart::No) {
                let progress = setup_progress(step, facts);
                assert!(progress.is_none_or(|(_, total)| total == 2), "{step:?}");
            }
        }
    }

    /// The restart state: switched on, this process cannot see the camera.
    fn restart_driver() -> DriverFacts {
        driver(DriverSetup::ApprovedNotVisible, Some(false))
    }

    /// Facts under which the rule fires: shown, nothing in front, no
    /// reader a quit would cut, no loop, nothing unsaved.
    fn restart_facts() -> RestartFacts {
        RestartFacts {
            successor: false,
            attempt: Attempt::None,
            shown: true,
            frontmost: Frontmost::Clear,
            quit_cuts_a_reader: false,
            loop_alive: false,
            held_long: false,
            saved: true,
            unseen_update: false,
            install_running: false,
        }
    }

    /// The facts of an unattended update start whose window was never
    /// shown: hidden, otherwise as [`restart_facts`].
    fn unseen_facts() -> RestartFacts {
        RestartFacts {
            shown: false,
            unseen_update: true,
            ..restart_facts()
        }
    }

    #[test]
    fn an_unseen_update_start_fires_while_hidden() {
        assert_eq!(
            restart(restart_driver(), unseen_facts(), false),
            Restart::Fire
        );
        // An ordinary hidden start asks.
        let hidden = RestartFacts {
            unseen_update: false,
            ..unseen_facts()
        };
        assert_eq!(restart(restart_driver(), hidden, false), Restart::Ask);
    }

    #[test]
    fn an_unseen_update_start_does_not_fire_with_system_settings_in_front() {
        for frontmost in [Frontmost::Busy, Frontmost::Unknown] {
            let facts = RestartFacts {
                frontmost,
                ..unseen_facts()
            };
            assert_eq!(
                restart(restart_driver(), facts, false),
                Restart::Ask,
                "{frontmost:?}"
            );
        }
    }

    /// A reader the keeper holds back starts no loop: with none alive the
    /// rule fires (a quit that would cut a reader is the tray's, below).
    #[test]
    fn an_unseen_update_start_fires_with_a_held_reader_and_no_loop() {
        let facts = RestartFacts {
            loop_alive: false,
            quit_cuts_a_reader: false,
            ..unseen_facts()
        };
        assert_eq!(restart(restart_driver(), facts, false), Restart::Fire);
    }

    /// Once the hold has ended a reader's loop may run: the rule holds for
    /// it, gives up when held long, and asks when a quit would cut the
    /// reader, as for every start.
    #[test]
    fn an_unseen_update_start_does_not_fire_with_a_reader_and_a_loop() {
        let alive = RestartFacts {
            loop_alive: true,
            ..unseen_facts()
        };
        assert_eq!(restart(restart_driver(), alive, false), Restart::Hold);
        let long = RestartFacts {
            held_long: true,
            ..alive
        };
        assert_eq!(restart(restart_driver(), long, false), Restart::GiveUp);
        let cuts = RestartFacts {
            quit_cuts_a_reader: true,
            ..alive
        };
        assert_eq!(restart(restart_driver(), cuts, false), Restart::Ask);
    }

    /// The guide's owed "done" counts as unsaved: a fresh update start
    /// whose write failed asks (and so shows its window).
    #[test]
    fn an_unseen_update_start_does_not_fire_with_an_unsaved_choice() {
        let unsaved = RestartFacts {
            saved: false,
            ..unseen_facts()
        };
        assert_eq!(restart(restart_driver(), unsaved, false), Restart::Ask);
    }

    /// `unseen_update` lifts the "window shown" guard and nothing else:
    /// over every input the rule answers as for a shown window.
    #[test]
    fn the_rule_over_every_input_differs_only_by_the_shown_guard() {
        let mut lifted = 0;
        for facts in every_restart_facts() {
            for pressed in [false, true] {
                let unseen = RestartFacts {
                    unseen_update: true,
                    ..facts
                };
                let shown = RestartFacts {
                    shown: true,
                    ..facts
                };
                let rule = restart(restart_driver(), unseen, pressed);
                assert_eq!(
                    rule,
                    restart(restart_driver(), shown, pressed),
                    "{facts:?} {pressed}"
                );
                if rule != restart(restart_driver(), facts, pressed) {
                    assert!(!facts.shown, "{facts:?} {pressed}");
                    lifted += 1;
                }
            }
        }
        assert!(lifted > 0, "the guard was never lifted");
    }

    /// An install the machine has in hand holds the restart: over every
    /// input, each answer that was `Fire` is `Hold` with it, and no other
    /// answer changes.
    #[test]
    fn an_install_in_hand_turns_every_fire_into_a_hold_and_nothing_else() {
        let mut held = 0;
        for facts in every_restart_facts() {
            for unseen_update in [false, true] {
                for pressed in [false, true] {
                    let facts = RestartFacts {
                        unseen_update,
                        ..facts
                    };
                    let running = RestartFacts {
                        install_running: true,
                        ..facts
                    };
                    let before = restart(restart_driver(), facts, pressed);
                    let with = restart(restart_driver(), running, pressed);
                    if before == Restart::Fire {
                        assert_eq!(with, Restart::Hold, "{facts:?} {pressed}");
                        held += 1;
                    } else {
                        assert_eq!(with, before, "{facts:?} {pressed}");
                    }
                }
            }
        }
        assert!(held > 0, "no answer was Fire");
    }

    /// Every [`RestartFacts`] with `unseen_update` false.
    fn every_restart_facts() -> Vec<RestartFacts> {
        let flags = [false, true];
        let mut all = Vec::new();
        for (successor, attempt, shown) in flags.into_iter().flat_map(|s| {
            ATTEMPTS
                .into_iter()
                .flat_map(move |a| flags.map(|v| (s, a, v)))
        }) {
            for frontmost in [Frontmost::Clear, Frontmost::Busy, Frontmost::Unknown] {
                for bits in 0..16_u8 {
                    all.push(RestartFacts {
                        successor,
                        attempt,
                        shown,
                        frontmost,
                        quit_cuts_a_reader: bits & 1 != 0,
                        loop_alive: bits & 2 != 0,
                        held_long: bits & 4 != 0,
                        saved: bits & 8 != 0,
                        unseen_update: false,
                        install_running: false,
                    });
                }
            }
        }
        all
    }

    /// Whether the set-up's `step` is one an unseen start shows its window
    /// for: approval, a restart of the Mac, a failure (ADR-0029, the
    /// amendment's item 2). Exhaustive, so a new screen must be placed.
    fn needs_the_user(step: DriverStep) -> bool {
        match step {
            DriverStep::SwitchOn
            | DriverStep::RestartMac
            | DriverStep::MoveToApplications
            | DriverStep::Blocked
            | DriverStep::Failed
            | DriverStep::Unreadable => true,
            // Not requested is not expected after an unattended install;
            // restart Garim is the restart rule's own; finding settles.
            DriverStep::Install | DriverStep::RestartGarim | DriverStep::Finding => false,
            // Never from the set-up's facts: the restart rule's screens.
            DriverStep::StillMissing | DriverStep::RestartFailed => false,
        }
    }

    /// A listed camera in `state`, with the two facts the fold reads besides
    /// the state.
    fn extension_facts(state: DriverSetup, in_place: bool, replacing: bool) -> DriverFacts {
        DriverFacts {
            in_place,
            replacing,
            ..driver(state, Some(true))
        }
    }

    #[test]
    fn the_extension_is_on_only_when_in_place_approved_and_not_replacing() {
        for state in driver_states() {
            for in_place in [false, true] {
                for replacing in [false, true] {
                    let on = in_place && state == DriverSetup::Approved && !replacing;
                    let read = extension(extension_facts(state, in_place, replacing));
                    assert_eq!(
                        read == Extension::On,
                        on,
                        "{state:?} in_place {in_place} replacing {replacing}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_other_setup_state_is_unknown() {
        use DriverSetup as D;
        for state in driver_states() {
            for in_place in [false, true] {
                for replacing in [false, true] {
                    let read = extension(extension_facts(state, in_place, replacing));
                    let off = !in_place && matches!(state, D::AwaitingApproval | D::NotRequested);
                    let on = in_place && state == D::Approved && !replacing;
                    let expected = match (on, off) {
                        (true, _) => Extension::On,
                        (false, true) => Extension::Off,
                        (false, false) => Extension::Unknown,
                    };
                    assert_eq!(
                        read, expected,
                        "{state:?} in_place {in_place} replacing {replacing}"
                    );
                }
            }
        }
    }

    #[test]
    fn driver_step_needs_the_user_for_each_set_up_screen() {
        use DriverSetup as D;
        let unlisted = |state| driver(state, Some(false));
        for (state, step) in [
            (D::NotRequested, DriverStep::Install),
            (D::AwaitingApproval, DriverStep::SwitchOn),
            (D::ApprovedNotVisible, DriverStep::RestartGarim),
            (D::AfterRestart, DriverStep::RestartMac),
            (
                D::Failed(SetupFailure::NotInstalledBundle),
                DriverStep::MoveToApplications,
            ),
            (
                D::Failed(SetupFailure::BlockedByPolicy),
                DriverStep::Blocked,
            ),
            (D::Failed(SetupFailure::InvalidBundle), DriverStep::Failed),
            (D::Failed(SetupFailure::Other), DriverStep::Failed),
            (
                D::Failed(SetupFailure::StateUnreadable),
                DriverStep::Unreadable,
            ),
            (D::Finding, DriverStep::Finding),
        ] {
            assert_eq!(
                driver_step(unlisted(state), false),
                screen(step),
                "{state:?}"
            );
            assert_eq!(
                driver_step_needs_the_user(unlisted(state)),
                needs_the_user(step),
                "{state:?}"
            );
        }
        // Every input: true exactly where the screen is one of those.
        for state in driver_states() {
            for listed in LISTED {
                for may_open in [false, true] {
                    let facts = gated(state, listed, may_open);
                    let expected = match driver_step(facts, false) {
                        Some(SetupStep::Driver(step)) => needs_the_user(step),
                        Some(SetupStep::Checking | SetupStep::CameraAccess) | None => false,
                    };
                    assert_eq!(driver_step_needs_the_user(facts), expected, "{facts:?}");
                }
            }
        }
    }

    const ATTEMPTS: [Attempt; 3] = [Attempt::None, Attempt::Launching, Attempt::Failed];
    const EVERY_RESTART: [Restart; 7] = [
        Restart::No,
        Restart::Fire,
        Restart::Hold,
        Restart::Ask,
        Restart::StillMissing,
        Restart::Failed,
        Restart::GiveUp,
    ];

    fn restart_step_of(rule: Restart) -> Option<SetupStep> {
        setup_step(Access::Granted, restart_driver(), false, false, rule)
    }

    #[test]
    fn restart_fires_when_shown_clear_and_idle() {
        for pressed in [false, true] {
            assert_eq!(
                restart(restart_driver(), restart_facts(), pressed),
                Restart::Fire
            );
        }
        // Not shown: asks (the window's own reading of "shown" is the
        // app's tests').
        let unseen = RestartFacts {
            shown: false,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), unseen, false), Restart::Ask);
    }

    #[test]
    fn restart_asks_while_system_settings_or_the_password_dialog_is_frontmost() {
        let busy = RestartFacts {
            frontmost: Frontmost::Busy,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), busy, false), Restart::Ask);
        // The guard comes before the loop's: a loop held too long does
        // not fail the attempt while System Settings is in front.
        let held = RestartFacts {
            loop_alive: true,
            held_long: true,
            ..busy
        };
        assert_eq!(restart(restart_driver(), held, false), Restart::Ask);
    }

    #[test]
    fn restart_does_not_fire_with_frontmost_unknown() {
        let unknown = RestartFacts {
            frontmost: Frontmost::Unknown,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), unknown, false), Restart::Ask);
    }

    #[test]
    fn restart_holds_while_a_loop_runs() {
        let alive = RestartFacts {
            loop_alive: true,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), alive, false), Restart::Hold);
        assert_eq!(restart(restart_driver(), alive, true), Restart::Hold);
        for phase in [Phase::Starting, Phase::Running] {
            assert!(loop_alive(phase), "{phase:?}");
        }
    }

    /// A loop that is still closing the camera counts as alive, unlike
    /// [`Facts::loop_exists_or_starting`].
    #[test]
    fn restart_holds_while_the_loop_is_stopping() {
        assert!(loop_alive(Phase::Stopping));
        assert!(!loop_alive(Phase::Idle));
        let stopping = RestartFacts {
            loop_alive: loop_alive(Phase::Stopping),
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), stopping, false), Restart::Hold);
    }

    #[test]
    fn restart_gives_up_when_held_long() {
        let long = RestartFacts {
            loop_alive: true,
            held_long: true,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), long, false), Restart::GiveUp);
        assert_eq!(restart(restart_driver(), long, true), Restart::GiveUp);
        assert_eq!(
            restart_step_of(Restart::GiveUp),
            screen(DriverStep::RestartFailed)
        );
        // With no loop the clock means nothing.
        let idle = RestartFacts {
            held_long: true,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), idle, false), Restart::Fire);
    }

    #[test]
    fn restart_not_requested_when_quit_refused() {
        let refused = RestartFacts {
            quit_cuts_a_reader: true,
            ..restart_facts()
        };
        for pressed in [false, true] {
            assert_eq!(restart(restart_driver(), refused, pressed), Restart::Ask);
        }
    }

    #[test]
    fn a_successor_never_restarts_and_shows_still_missing() {
        for attempt in ATTEMPTS {
            for pressed in [false, true] {
                let facts = RestartFacts {
                    successor: true,
                    attempt,
                    ..restart_facts()
                };
                let rule = restart(restart_driver(), facts, pressed);
                assert_eq!(rule, Restart::StillMissing, "{attempt:?} {pressed}");
            }
        }
        assert_eq!(
            restart_step_of(Restart::StillMissing),
            screen(DriverStep::StillMissing)
        );
    }

    #[test]
    fn a_failed_attempt_shows_its_screen_only_in_the_restart_state() {
        let failed = RestartFacts {
            attempt: Attempt::Failed,
            ..restart_facts()
        };
        for pressed in [false, true] {
            assert_eq!(restart(restart_driver(), failed, pressed), Restart::Failed);
        }
        assert_eq!(
            restart_step_of(Restart::Failed),
            screen(DriverStep::RestartFailed)
        );
        // The camera listed in the meantime: the main view.
        let listed = driver(DriverSetup::ApprovedNotVisible, Some(true));
        assert_eq!(restart(listed, failed, false), Restart::No);
        for rule in EVERY_RESTART {
            assert_eq!(
                setup_step(Access::Granted, listed, false, false, rule),
                None
            );
        }
        // A launch under way holds the waiting frame in the state.
        let launching = RestartFacts {
            attempt: Attempt::Launching,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), launching, false), Restart::Hold);
    }

    #[test]
    fn a_press_fires_without_the_shown_and_frontmost_guards() {
        for frontmost in [Frontmost::Busy, Frontmost::Unknown, Frontmost::Clear] {
            let facts = RestartFacts {
                shown: false,
                frontmost,
                ..restart_facts()
            };
            assert_eq!(restart(restart_driver(), facts, true), Restart::Fire);
            assert_eq!(restart(restart_driver(), facts, false), Restart::Ask);
        }
    }

    #[test]
    fn an_unsaved_choice_asks_instead_of_firing() {
        let unsaved = RestartFacts {
            saved: false,
            ..restart_facts()
        };
        assert_eq!(restart(restart_driver(), unsaved, false), Restart::Ask);
        assert_eq!(restart(restart_driver(), unsaved, true), Restart::Fire);
    }

    /// Everywhere but the restart state the rule says nothing and the
    /// setup step is today's, whatever the facts and the rule given.
    #[test]
    fn the_rule_applies_only_to_approved_not_visible_unlisted() {
        for (access, facts, after, long) in every_setup_input() {
            let state = expected_driver_step(facts, false, false)
                == screen(DriverStep::RestartGarim)
                && facts.state == DriverSetup::ApprovedNotVisible;
            let rule = restart(facts, restart_facts(), false);
            assert_eq!(rule == Restart::Fire, state, "{facts:?}");
            if !state {
                assert_eq!(rule, Restart::No, "{facts:?}");
                for given in EVERY_RESTART {
                    assert_eq!(
                        setup_step(access, facts, after, long, given),
                        expected_step(access, facts, after, long),
                        "{access:?} {facts:?} {given:?}"
                    );
                }
            }
        }
        // In the state, "no" is today's screen.
        assert_eq!(
            restart_step_of(Restart::No),
            screen(DriverStep::RestartGarim)
        );
        assert_eq!(
            restart_step_of(Restart::Ask),
            screen(DriverStep::RestartGarim)
        );
    }

    #[test]
    fn fire_and_hold_read_the_waiting_frame_and_the_tray_says_preparing() {
        use tray::{Glyph, tray_view};
        for rule in [Restart::Fire, Restart::Hold] {
            let step = restart_step_of(rule);
            assert_eq!(step, CHECKING_STEP, "{rule:?}");
            let shown = tray_view(&facts(), false, step);
            assert_eq!(shown.glyph, Glyph::HollowMask, "{rule:?}");
            assert_eq!(shown.sentence, Message::plain("state-badge-preparing"));
        }
        for rule in [
            Restart::No,
            Restart::Ask,
            Restart::StillMissing,
            Restart::Failed,
            Restart::GiveUp,
        ] {
            let shown = tray_view(&facts(), false, restart_step_of(rule));
            assert_eq!(shown.glyph, Glyph::MaskWithDot, "{rule:?}");
            assert_eq!(shown.sentence, Message::plain("state-badge-setup-needed"));
        }
    }

    /// The waiting frame of a restart has its own bounds and stays past
    /// the unsettled wait, under any access.
    #[test]
    fn hold_is_not_given_way_by_unsettled_long() {
        for access in ACCESSES {
            for rule in [Restart::Fire, Restart::Hold] {
                for (after, long) in [(false, true), (true, true)] {
                    assert_eq!(
                        setup_step(access, restart_driver(), after, long, rule),
                        CHECKING_STEP,
                        "{access:?} {rule:?}"
                    );
                }
            }
        }
    }

    // The camera's pace.

    /// Nothing that asks for the camera's pace: no loop, no reader, a
    /// covered last frame.
    fn still() -> Facts {
        Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            composed: None,
            published: COVERED,
            readers: Readers::NoReader,
            loop_exists_or_starting: false,
            ..facts()
        }
    }

    #[test]
    fn camera_pace_is_for_a_loop_a_reader_a_bare_frame_or_the_notice() {
        let base = still();
        let table: [(&str, Facts, bool, bool, bool); 10] = [
            (
                "a loop is shown as live",
                Facts {
                    liveness: Liveness::Live,
                    ..base.clone()
                },
                false,
                false,
                true,
            ),
            ("nothing", base.clone(), false, false, false),
            (
                "a loop exists or starts",
                Facts {
                    loop_exists_or_starting: true,
                    ..base.clone()
                },
                false,
                false,
                true,
            ),
            (
                "a loop is shown as stopped",
                Facts {
                    liveness: Liveness::Stopped,
                    ..base.clone()
                },
                false,
                false,
                true,
            ),
            (
                "an app reads",
                Facts {
                    readers: Readers::Reading,
                    ..base.clone()
                },
                false,
                false,
                true,
            ),
            (
                "readers unknown",
                Facts {
                    readers: Readers::Unknown,
                    ..base.clone()
                },
                false,
                false,
                false,
            ),
            ("a bare face may be sent", base.clone(), true, false, true),
            (
                "the last frame went as it is",
                Facts {
                    published: Some(AS_IS),
                    ..base.clone()
                },
                false,
                false,
                true,
            ),
            (
                "the last frame went with covering off",
                Facts {
                    published: Some(NOT_COVERING),
                    ..base.clone()
                },
                false,
                false,
                true,
            ),
            ("the notice is drawn", base.clone(), false, true, true),
        ];
        for (name, input, bare, notice, expected) in table {
            assert_eq!(camera_pace(&input, bare, notice), expected, "{name}");
        }
    }

    /// For every phase, with a fresh and a stale last frame, the facts
    /// built by the window's own functions say a loop exists exactly when
    /// [`loop_alive`] does.
    #[test]
    fn the_facts_say_a_loop_exists_exactly_when_the_phase_is_not_idle() {
        use crate::keeper::LoopView;
        use crate::window::pass;
        use garim_vcam::ReaderCount;
        let phases = [
            Phase::Idle,
            Phase::Starting,
            Phase::Running,
            Phase::Stopping,
        ];
        for phase in phases {
            for status in [None, Some(running(COVERED))] {
                for still_for in [Duration::ZERO, LONG] {
                    let view = LoopView {
                        phase,
                        generation: 1,
                        status,
                        readers: ReaderCount::Known(0),
                        session: SessionState::Owner,
                        published: COVERED,
                        start_error: None,
                        can_reopen: false,
                        reopening: false,
                        access: None,
                        camera_chosen: false,
                        camera_outdated: false,
                        cameras_listed: 0,
                        reader_lately: false,
                        replaced: crate::keeper::Replaced::default(),
                        camera_end: crate::keeper::CameraEnd::NotAwaited,
                    };
                    let liveness = pass::shown_liveness(&view, still_for);
                    let built = pass::facts(&view, liveness, None, false);
                    assert_eq!(
                        loop_in_facts(&built),
                        loop_alive(phase),
                        "{phase:?} {status:?} {still_for:?}"
                    );
                }
            }
        }
    }

    /// Whether a row tells the user that a bare frame is being, or was,
    /// sent or shown. No wildcard arm: a new row must be classified here.
    fn names_a_bare_frame(row: Row) -> bool {
        match row {
            Row::BareFaceSent
            | Row::BareFaceLastSent
            | Row::BareFaceShownHere
            | Row::NotCoveringSent
            | Row::NotCoveringLastSent
            | Row::NotCoveringShownHere => true,
            Row::NormalCameraInUse
            | Row::CameraPermissionOff
            | Row::CameraAccessAsking
            | Row::Stopped
            | Row::Starting
            | Row::GarimCameraMissing
            | Row::NotFeeding
            | Row::OtherFeeder
            | Row::CameraCannotOpen
            | Row::ChosenCameraAbsent
            | Row::NoCamera
            | Row::CameraFormatUnusable
            | Row::CoverNotStarted
            | Row::InferenceUnavailable
            | Row::Resting
            | Row::Previewing
            | Row::ClosingCamera
            | Row::CameraNotReleased
            | Row::FaceCovered
            | Row::FaceNotFoundBlurred
            | Row::FaceNotFoundSolid
            | Row::FaceNotFoundFrozen
            | Row::NoPerson
            | Row::Preparing => false,
        }
    }

    /// Over the window rows' sweep, whose loop flag is always false: the
    /// liveness alone must keep the camera's pace where a row names a bare
    /// frame.
    #[test]
    fn no_bare_frame_row_is_ever_at_the_still_pace() {
        // Every row `names_a_bare_frame` answers true for: the sweep must reach
        // each, or a row could keep a still pace unseen.
        const BARE_ROWS: [Row; 6] = [
            Row::BareFaceSent,
            Row::BareFaceShownHere,
            Row::BareFaceLastSent,
            Row::NotCoveringSent,
            Row::NotCoveringShownHere,
            Row::NotCoveringLastSent,
        ];
        let mut seen: Vec<Row> = Vec::new();
        for input in every_facts() {
            let row = window_row(&input);
            if names_a_bare_frame(row) {
                if !seen.contains(&row) {
                    seen.push(row);
                }
                assert!(camera_pace(&input, false, false), "{input:?}");
            }
        }
        let missed: Vec<Row> = BARE_ROWS
            .into_iter()
            .filter(|row| !seen.contains(row))
            .collect();
        assert!(missed.is_empty(), "the sweep never reached {missed:?}");
        assert!(
            seen.iter().all(|row| BARE_ROWS.contains(row)),
            "a bare row outside the list: {seen:?}"
        );
    }
}

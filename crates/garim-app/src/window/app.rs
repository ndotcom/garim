// SPDX-License-Identifier: GPL-3.0-or-later
//! The eframe app: the window's frame and top bar ([`super::chrome`]) around
//! the preview block ([`super::main_view`]), fed by the keeper thread, the
//! tray ([`super::tray`]) that keeps Garim reachable while the window is
//! closed, and [`run`], which opens the window.
//!
//! Invariants:
//! - [`Preview::pass`] runs only on a full pass (`eframe::App::ui`) of a
//!   window that is not hidden, never from `eframe::App::logic`, which
//!   eframe also calls while the window is hidden: the keeper's lease
//!   ([`crate::keeper::PASS_LEASE`]) must lapse when full passes stop, so a
//!   hidden window releases the camera (ADR-0012 rule 3).
//! - `logic` tells the keeper at its start that a pass of the interface
//!   thread began ([`Keeper::alive`]), drawn or not. The keeper is spawned
//!   with this system's stall bound (`platform::stall_bound`): on Windows a
//!   thread stalled in the system's own loop (a menu held open) keeps a
//!   shown window's camera for up to that bound, while passes that draw
//!   nothing for a lease still release it.
//! - The window is painted from that very pass's [`PassOutput`]: [`paint`]
//!   gets the output and neither the keeper nor the preview, so it cannot
//!   run a pass of its own, and the state shown is the state of the
//!   picture drawn. The tray is told the same pass's facts.
//! - Closing the window hides it only when a tray was built to bring it
//!   back ([`close_action`]); otherwise it quits, so the window is never
//!   left unreachable (`docs/ui-spec.md` 4.3). Hiding tells the keeper in
//!   the same pass, so the camera's demand ends at once. A quit the tray
//!   allowed is never turned into hiding. Nothing the app owns joins a
//!   thread on drop.
//! - `logic` asks for the next pass every time, so the tray follows the
//!   keeper while no `ui` runs (hidden or minimised).
//! - Nothing of eframe's is stored: its `persistence` feature is off, so
//!   eframe makes no storage (`create_storage` returns `None` without it,
//!   `eframe-0.37.0/src/native/epi_integration.rs`), and `persist_window`
//!   is off as well. Nothing here logs a sentence or an application's name.
//! - A choice in the controls reaches the keeper in the pass it is made.
//!   The settings file ([`crate::settings::save`]) is written once a
//!   choice has stood for [`SAVE_AFTER`], once when the window is hidden
//!   to the tray, and once in `on_exit`, which every orderly end reaches.
//!   A failed write is not retried on a timer: it waits for the next
//!   choice, hide or exit, and one warning (the error's kind, never the
//!   path) is logged per run of failures. A camera chosen in Settings goes
//!   the same way ([`Keeper::set_camera`], then the file's `camera` key).
//!   The file's `guide` key goes its own way ([`GuideState`]): tried once
//!   when a pass first sees an application read Garim Camera, then again
//!   only at hide and exit while it is owed; the keeper is told nothing.
//! - The keeper's list of cameras is read once per listing it made, and
//!   asked for only when Settings is entered and on a failed start while
//!   no listing was made, never on a timer. In a Settings pass the list is
//!   read and the camera group's items built once, at the top, and the
//!   items drawn are the ones a click is mapped over. No camera's id, name
//!   or label is logged.
//! - Settings and its sub-screens replace the main view in the same window
//!   ([`Screen`]); only [`App::set_screen`] changes the screen. While one
//!   of them is shown, the window asks the keeper for no loop, as a
//!   hidden window does: its first drawn pass ends the demand
//!   ([`Preview::idle`]), and no pass of theirs runs [`Preview::pass`]. A
//!   reader still keeps its loop; the tray, the quit question and
//!   a bare-face warning follow the keeper's facts as on the main screen.
//! - Escape goes back one screen only when nothing else takes it: no
//!   dialog is open, the language select's list is not open, and no
//!   widget had the focus at the end of the last drawn pass (egui drops
//!   the focus on Escape before any app code runs, so the focus has to be
//!   read one pass earlier). Nothing navigates
//!   and nothing is chosen under a dialog (the quit question or the
//!   confirmation below), by the app's own state.
//! - An address is handed to the system only through [`Desktop::open`],
//!   from three places (the rows of 만든이 and 버전 in [`App::draw_sub`], the permission
//!   panel's 카메라 설정 열기 in [`App::draw`], the Garim Camera step's 시스템 설정 열기
//!   in [`App::draw_setup`]), and never under a dialog.
//! - 그대로 보여주기, the one setting that sends a bare face (ADR-0004), is
//!   stored only by its confirmation's 그대로 보여주기 button. Every other
//!   way the confirmation closes (its other button, Escape, the backdrop,
//!   hiding the window, the window losing focus, leaving Settings, the
//!   quit question taking its place) keeps the cover. The two dialogs are never open together.
//! - The camera driver's facts choose the checking frame or a screen of
//!   the Garim Camera step (step 1) in place of the preview and the
//!   controls ([`view_model::setup_step`]), whatever the camera access:
//!   Garim Camera is set up first. They are read once per pass at the
//!   start of `logic`, drawn or not, in one snapshot, and kept for the
//!   pass. While the driver holds the camera system back (`may_open`
//!   false) no look for the camera is coming and nothing may start: the
//!   state's own screen, or checking, is shown with no clock running, and
//!   the driver is asked to read the extension's state again every
//!   [`REREAD_EVERY`] while that frame shows. While the driver is
//!   unsettled after its first look and access is granted, the main view
//!   holds the "Garim Camera missing" row back through one function,
//!   [`view_model::held`], on the drawn pass ([`Preview::set_hold`]) and
//!   on the unseen facts alike ([`App::unseen`]); past [`UNSETTLED_LIMIT`]
//!   ([`FINDING_LIMIT`] for the finding frame) nothing is held back and no
//!   checking or finding frame is shown.
//! - Once no Garim Camera step remains and camera access reads pending,
//!   the main screen shows the camera access step (step 2) the same way;
//!   a refused access shows the main view and its permission panel. The
//!   access step's button only asks the system ([`CameraAccess`]). The
//!   status is read on the first pass, on the pass after the access's
//!   wake, right after the step's own request, and, after a wake whose
//!   read still says pending, on each pass until it is decided; never
//!   otherwise. Towards the keeper a pass of any setup step is a hidden
//!   window's, as Settings' is: no loop is asked for and nothing is
//!   started. The tray reads "setup needed" while a step other than
//!   checking and the finding frame is, or would be, shown.

use std::cell::{Cell, RefCell};
use std::io;
use std::num::{NonZeroU8, NonZeroU32};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant, SystemTime};

use egui::{Event, Id, Key, Margin, Modal, Ui, ViewportCommand, WindowLevel};
use garim_capture::Access;
use garim_core::CoverStyle;
use garim_core::{Covering, FrameSize};
use garim_render::{BackgroundEffect, EmojiChoice, OwnPick};
use garim_vcam::{
    DriverSetup, DriverSetupHandle, LAUNCH_STEP_LIMIT, NOT_LISTED_VERDICT_WITHIN, RefreshTicket,
};

use crate::artwork::{
    self, BackgroundPicture, Backgrounds, Decoded, Installed, OwnCovers, PickFailed,
};
use crate::i18n::Strings;
use crate::instance::{Refusal as LockRefusal, SharedLock};
use crate::keeper::{
    self, CameraChoice, CameraEnd, CameraList, Keeper, LoopSource, QuitOutcome, RetryCause, Timing,
};
use crate::log_file::LogSlot;
use crate::own_cover;
use crate::platform::{
    self, Address, Frontmost, Handed, Launch, LockWatch, NoTray, PickDone, ReopenHook,
    RestartMarker, SettingsLayout, Settled, SpawnFn, SweepHandle, System, TrayLabels, UpdateStart,
};
use crate::settings::{self, AutoUpdate, FaceLost, UserSettings};
use crate::source::AccessHandle;
use crate::start::Token;
use crate::theme::tokens::{size, space};
use crate::theme::{self, tokens};
use crate::updater::schedule::{self, CheckSchedule, Gaps};
use crate::updater::setup::{self, Setup, SetupLine, TriedThis};
use crate::updater::{
    Asked, DownloadError, Fetched, Found, GetBody, Host, Install, InstallRetry, InstallShown,
    Place, RunFacts, SelfVerdict, Stop, Trigger, Unasked, UpdateFile, UpdateHandle, UpdateState,
    download_update, extension_decides, state_shown, update_file,
};
use crate::view_model::tray::{
    CloseAction, TrayPresence, close_action, quit_cuts_a_reader, tray_view,
};
use crate::view_model::{
    self, Attempt, CameraItems, DriverFacts, DriverStep, Facts, OwnFailure, OwnNote, Readers,
    Restart, RestartFacts, SetupStep, window_view,
};
use crate::window::chrome::{self, Bar, BarOutput};
use crate::window::controls::{self, ControlsOutput, EmojiPictures, OwnAsk, OwnRow, controls};
use crate::window::help_view::{self, help_view};
use crate::window::info_view::{self, AboutAction, ResultShown, UpdateLook, UpdateNote};
use crate::window::licence_text;
use crate::window::licences_view;
use crate::window::main_view::{MainOutput, main_view};
use crate::window::pass::{PassOutput, Preview};
use crate::window::picker_view::{self, BackgroundThumbs};
use crate::window::select;
use crate::window::settings_view::{
    self, CameraSection, InfoRow, SettingsOutput, StartLanguage, settings_view,
};
use crate::window::setup_view::{
    Ring, SetupOutput, StillMissingStep, Waiting, setup_view, still_missing_step, waiting_frame,
};
use crate::window::tray::{Shown, TRAY_POLL, TrayEvent, TrayHandle, TrayState};
use camera_start::CameraIdle;

/// How often a shown window asks for a pass while the camera's pace is
/// needed (`view_model::camera_pace`: a loop exists, an app reads, a bare
/// face may be or was sent, or the update notice is drawn): about one
/// camera frame at 30 fps, well inside the keeper's lease. Otherwise the
/// screen is still and is drawn at the tray's poll ([`TRAY_POLL`]).
/// LinuxBroadcast polls its loop the same way
/// (`crates/app/src/ui/mod.rs`, `request_repaint_after`).
const REPAINT: Duration = Duration::from_millis(33);

/// How long a waiting frame (checking, finding) stands before its ring
/// shows. An ordinary start is under a second and shows no ring; one
/// second is Nielsen's limit for the user's flow of thought to stay
/// uninterrupted, and Primer's spinner `delay` takes the same second.
const RING_AFTER: Duration = Duration::from_secs(1);

/// How long the quit waits for the keeper to stop the loop
/// ([`Keeper::quit_and_wait`]) before the process exits. Measured on macOS
/// (an M1, a real camera streaming, a release build): 24 of 25 stops took
/// 0.1 to 0.3 s, one took 1.86 s on a heavily loaded machine; three
/// seconds covers that by more than a second. Windows' own code bounds a
/// stop at about 1.3 s and a frame (the camera's close bound and twice the
/// capture timeout). A wait that runs out is no worse than not waiting:
/// the process exits and the driver's "not running" picture covers the
/// loop (ADR-0012 rule 1). The one-instance lock's retries are tied to it
/// (`instance::ATTEMPTS`, a test there).
pub(crate) const EXIT_WAIT: Duration = Duration::from_secs(3);

/// The widest a dialog (the quit question, the show-as-is confirmation)
/// grows; its sentence wraps inside.
const DIALOG_WIDTH: f32 = size::WINDOW_WIDTH - 4.0 * space::X4;

/// How long, from the first pass in which the confirmation is shown in a
/// focused window, its 그대로 보여주기 button is disabled, as Firefox holds
/// the accept button of its security-sensitive prompts for a delay and
/// restarts it when the window regains focus, while Cancel stays enabled.
/// Where the system does not report the window's focus, a drawn pass
/// without focus starts the wait again ([`App::on_logic`] closes the
/// confirmation instead where it does). The button can
/// appear under a pointer that is still clicking the row that asked, and a
/// second click slower than egui's 300 ms double click but within the
/// system's double-click time would otherwise store a bare face. A double
/// click is defined by when its second press comes, and egui attributes a
/// press from the previous pass's widgets, in which a disabled widget
/// senses nothing (`hit_test`): so a click can only come from a press
/// made after the button was enabled, however late it is released.
/// Chromium's dialogs ignore mouse and touch input on their buttons for
/// one double-click interval after the dialog becomes visible: the
/// system's double-click time on Windows, and a fixed 500 ms on the
/// systems where it does not ask for the value; 500 ms is also the default
/// double-click time Microsoft documents. The keyboard and accessibility
/// clients wait too: a disabled egui widget takes no focus and no action.
const CONFIRM_ARMS_AFTER: Duration = Duration::from_millis(500);

/// How long, in seconds of egui's input time, a pointer press on an
/// information screen's body does nothing after the screen was opened by
/// the pointer: the second click of a double click on a row in Settings
/// lands on whatever lies there on the new screen (버전's 지금 확인, an
/// address row). Chromium's views ignore pointer input for the system's
/// double-click interval after they are shown
/// (`ui/views/input_event_activation_protector.cc`); egui exposes no
/// system interval and its own 0.3 s is shorter than the systems'
/// defaults, so the fixed 500 ms of [`CONFIRM_ARMS_AFTER`] is used, as for
/// the camera select. The press is what is judged, so a press inside the
/// interval presses nothing however late it is released; keys, assistive
/// clients and the bar's Back are not held back.
const POINTER_GUARD: f64 = 0.5;

/// How long a choice must stand before the settings file is written, so a
/// held arrow key writes once, not once per repeat: Firefox's delay for
/// coalescing preference writes (`modules/libpref/Preferences.cpp`,
/// `PREF_DELAY_MS`), counted from the last change, as LinuxBroadcast saves
/// a slider only on release. The save syncs and renames on this thread.
const SAVE_AFTER: Duration = Duration::from_millis(500);

/// The longest the window waits for the camera driver's facts to settle
/// (ui-spec 4.1: the checking frame, and the "Garim Camera missing" row
/// held back), counted from the first pass that finds them unsettled while
/// the driver lets the camera system open. Before then no look for the
/// camera is coming and nothing may start, so the clock does not run: the
/// state's own screen, or checking, stays for as long as the gate is held
/// (the driver bounds that itself). Derived from the driver's own bounds
/// on macOS (`garim-vcam`'s camera-extension setup): one read of the
/// extension's state is bounded at 5 s, a request's first answer is
/// capped at 5 s, and a switched-on copy seen unlisted settles for 15 s,
/// 25 s together; the reader watch's first look comes within its own
/// interval after it is followed. 30 s leaves a margin. Past it the main
/// view takes over and its start says what it finds; a settle whose
/// re-reads keep failing stays unknown for as long as they fail, and a
/// later answer of the driver can still bring the Garim Camera step back.
/// The finding frame has its own limit, [`FINDING_LIMIT`].
const UNSETTLED_LIMIT: Duration = Duration::from_secs(30);

/// The longest the window shows the finding frame (the driver's
/// `Finding`) before the main view takes over, counted from the pass that
/// first finds the state `Finding`. The longest ordinary wait for the
/// camera to be listed after the extension came into place is twice the
/// driver's settle (`SETTLE`, 15 s; the confirm timer of a completed
/// request uses the same), plus the reader watch's look interval
/// (`BACKSTOP`, 5 s), plus one read's bound (`READ_BOUND`, 5 s): 40 s;
/// 45 s leaves a margin. The driver bounds `Finding` itself at 30 s, so
/// this is the second line, for a driver whose reads all fail or whose
/// watch never looks.
const FINDING_LIMIT: Duration = Duration::from_secs(45);

/// The allowance from the driver's "may open" to the answer of the reader
/// watch's first look: the keeper asks the source for its readers every
/// `TICK` (100 ms) whatever else it does, and that call makes the source
/// and its watch, which looks once it starts. Two seconds are twenty ticks
/// and the watch's first look; Garim's own allowance, not measured in a
/// start with no window.
const FIRST_LOOK_ALLOWANCE: Duration = Duration::from_secs(2);

/// The bound of the hold of readers' starts after an update, built from
/// `verdict`, the driver's bound from its first look to its latest
/// ordinary verdict (`NOT_LISTED_VERDICT_WITHIN`): the launch step's limit
/// (counted from the driver object's making), [`FIRST_LOOK_ALLOWANCE`],
/// `verdict`, and a margin of a quarter of that sum. The margin is Garim's
/// own, for what the driver's bound does not cover: a read asked from
/// outside the driver's schedule that is still in flight at its verdict
/// (one read's bound, 5 s, on macOS), a set-up queue that runs late, and a
/// read that misses its own bound. The hold's clock starts at the window's
/// first logic pass, after the driver object exists: later than the
/// launch step's own origin, the safe direction. `None` where there is no
/// such verdict: then there is no hold (ADR-0029).
const fn reader_hold_bound(verdict: Option<Duration>) -> Option<Duration> {
    let Some(verdict) = verdict else {
        return None;
    };
    let sum = LAUNCH_STEP_LIMIT
        .saturating_add(FIRST_LOOK_ALLOWANCE)
        .saturating_add(verdict);
    match sum.checked_div(4) {
        Some(quarter) => Some(sum.saturating_add(quarter)),
        None => Some(sum),
    }
}

/// [`reader_hold_bound`] of this system's driver: 60 s on macOS, `None`
/// where there is no camera extension's set-up.
pub(crate) const READER_HOLD_BOUND: Option<Duration> = reader_hold_bound(NOT_LISTED_VERDICT_WITHIN);

/// The hold of readers' starts after an update (ADR-0029): no reader may
/// start a loop from an update start's first logic pass until the driver
/// says the listed camera is the one that stays, a restart was tried, or
/// the bound passed. Never goes back from `Ended`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReaderHold {
    /// Not begun: not an update start, or no bound on this system.
    Off,
    /// Holding since the first logic pass of the update start.
    Holding { since: Instant },
    /// Over for the rest of the process.
    Ended,
}

/// What ended the hold of readers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldEnd {
    /// No camera extension, the listed camera stays, or a restart was
    /// tried.
    Fact,
    /// The bound passed first.
    Bound,
}

/// How often the window asks the driver to read the extension's state
/// again while the camera system may not open and the main screen shows
/// a setup frame. The same spacing as the driver's own retry of a failed
/// read (its read's bound), so one number says how stale the guide can
/// be. The common path does not wait for it: coming back from System
/// Settings re-reads at once ([`App::refresh_on_show`]), and on macOS 15.1
/// and later the system tells the driver of a change; this is for a window
/// that stays visible without the focus. LemurCam re-reads every 2.5 s
/// while its setup window is open (`SetupView.swift` at 575040b3).
const REREAD_EVERY: Duration = Duration::from_secs(5);

/// How long after the user's install or try-again the window may still
/// open System Settings by itself when the Garim Camera step turns to
/// "approval awaited"
/// (ui-spec 4.1). The driver answers a request within its 5 s cap, and the
/// read of the extension's state that shows that answer is bounded at 5 s
/// (`garim-vcam`'s camera-extension setup): 10 s together. A change to
/// "awaiting approval" after that is not the answer to this click, and the
/// remembered open is forgotten.
const OPEN_AFTER_REQUEST_LIMIT: Duration = Duration::from_secs(10);

/// How long a Garim that restarted itself waits for the system's answer
/// to its launch before it tries the lock anyway. Measured on macOS 26
/// through Launch Services: a living successor's answer came within
/// 0.19 s, a missing bundle's within 0.01 s; 5 s is about 25 times the
/// slowest living answer, and a missed deadline costs only one try of the
/// lock, never a second launch.
const LAUNCH_DEADLINE: Duration = Duration::from_secs(5);

/// The longest the restart waits for this process's loop to stop before
/// it gives up and shows its failure: the keeper's pass lease (1 s, after
/// which the window's demand has lapsed), plus the quit's own bound for a
/// stop ([`EXIT_WAIT`]), plus 1 s. Measured stops on macOS took 0.1 to
/// 0.3 s. Nothing is launched while the camera may still be held.
const HOLD_LIMIT: Duration = Duration::from_secs(5);

/// What the window needs to start.
pub struct Parts {
    /// The window's strings, in the locale chosen at start-up.
    pub strings: Strings,
    /// The system's languages as read for choosing that locale; Settings
    /// compares a stored 언어 with them, so they are not read again.
    pub system_languages: Vec<String>,
    /// Where the frame loop comes from.
    pub source: Box<dyn LoopSource>,
    /// The user's settings: the first loop starts with them, and the
    /// controls show and change them.
    pub user: UserSettings,
    /// The camera chosen in an earlier run ([`crate::settings::load_camera`]):
    /// the keeper is spawned with it, so the first start opens it, and the
    /// window keeps it so a save of another choice writes it back.
    pub camera: CameraChoice,
    /// Where a choice is saved; `None` saves nothing (no configuration
    /// directory, or a run that must not write).
    pub save_path: Option<PathBuf>,
    /// The theme used only when the system reports none and none is forced;
    /// where the system reports one (macOS and Windows, through winit), the
    /// system's theme wins unless [`Parts::forced_theme`] is set.
    pub fallback_theme: egui::Theme,
    /// A theme the window is drawn in whatever the system's is. The product
    /// passes `None` (the system's theme); the development example sets it
    /// to show the other theme without changing the system's.
    pub forced_theme: Option<egui::Theme>,
    /// The screen the window opens on. The product passes
    /// [`StartScreen::Main`]; the development example names another.
    pub start: StartScreen,
    /// Whether the source's covers can draw the background picture at
    /// start (`Source::has_whole_frame_picture`): the stored picture is
    /// then the ready one, which every `UserSettings::pipeline_with` call is
    /// given.
    pub whole_frame_picture: bool,
    /// The background pictures the source's covers draw, shared with it
    /// (`artwork::BundledArtwork::backgrounds`): a picture picked in the
    /// window is installed there. `None` when the artwork did not load: no
    /// picture is offered.
    pub backgrounds: Option<Backgrounds>,
    /// The slot of the user's own picture the source's covers read, shared
    /// with it (`artwork::BundledArtwork::own`): a picture picked in the
    /// window is installed there. `None` when the artwork did not load: the
    /// window then keeps an empty slot of its own (the loop is neutral then
    /// anyway).
    pub own: Option<OwnCovers>,
    /// The note of a refused pick of the own picture the window opens with.
    /// The product passes `None`; the development example sets it to show
    /// the sentence without a file.
    pub own_refused: Option<OwnFailure>,
    /// Whether the background model's file was found usable at start
    /// (`install::has_segmenter`): only then may the 배경 row offer 흐림
    /// and 이미지. `false` refuses them; a stored effect stays in force.
    pub has_segmenter: bool,
    /// Whether the guide's sentence may still be shown
    /// ([`crate::settings::load_guide`]); [`settings::Guide::Pending`] when
    /// there is no save path.
    pub guide: settings::Guide,
    /// Camera access as the window reads and asks it: the source's handle
    /// ([`CameraAccess::of`]), taken before the source moves into the
    /// keeper, or [`CameraAccess::granted`] where nothing asks.
    pub access: CameraAccess,
    /// The camera driver's setup as the window reads and asks it: the
    /// gate's handle ([`DriverSetupSeam::of`]), taken before the source
    /// moves into the keeper, or [`DriverSetupSeam::not_applicable`].
    pub driver: DriverSetupSeam,
    /// The update check as 버전 reads and asks it (ADR-0026): the
    /// product's handle ([`UpdateSeam::of`]), [`UpdateSeam::unavailable`],
    /// or an example's [`UpdateSeam::answering`].
    pub updates: UpdateSeam,
    /// Whether this copy runs from where the installer puts it
    /// (`platform::installed_place`), read once by `main`, which gives the
    /// update handle's guard the same answer. The examples pass `false`.
    pub in_place: bool,
    /// What 버전 shows of a newer version's install (ADR-0029): `None`, as
    /// the product passes, computes it from the checks on every logic
    /// pass; `Some(state)`, as the development example passes, shows that
    /// state as given and never computes one.
    pub install_shown: Option<InstallShown>,
    /// How Garim restarts itself when it cannot see Garim Camera: over the
    /// one-instance lock ([`RestartSeam::of`]), or [`RestartSeam::never`].
    pub restart: RestartSeam,
    /// What eframe runs while it builds the event loop
    /// (`platform::event_loop_hook`); `None` leaves eframe's default.
    pub event_loop_hook: Option<eframe::EventLoopBuilderHook>,
    /// This process is the successor of an unattended update start whose
    /// window was never shown (the restart marker's `back-silent`). It, or
    /// an unattended [`Parts::update_start`], makes a silent start, which
    /// the window opens unseen where a tray reaches Garim (ADR-0029).
    pub silent_successor: bool,
    /// Which update start this is, from the restart marker; `None` for
    /// every other start. An update start holds the starts of readers
    /// for at most [`READER_HOLD_BOUND`] (ADR-0029).
    pub update_start: Option<UpdateStart>,
    /// What the Windows installer said became of the update, when it
    /// started this Garim with `--update-outcome`: 버전 says it once.
    /// `None` for every other start.
    pub outcome: Option<Token>,
    /// This start's sweep of the update directory
    /// ([`platform::clear_update_leftovers`]'s handle, or
    /// [`SweepHandle::none`]): no download starts before it reads clean
    /// (ADR-0029).
    pub sweep: SweepHandle,
    /// This run was started for a camera reader: the window starts hidden
    /// and stays so until the user opens it (ADR-0012 item 2). `false` for
    /// every other start.
    pub camera_start: bool,
    /// The sweep of the update directory, called when the user first opens
    /// the window of a run started for a camera reader
    /// ([`platform::clear_update_leftovers`]); never called otherwise.
    pub clear_leftovers: fn() -> SweepHandle,
    /// A picture of the window to hand on once ([`Shot`]). The product
    /// passes `None`; the development example sets it to save the window's
    /// picture.
    pub shot: Option<Shot>,
}

/// One picture of the window's own drawing, for a development tool that
/// makes pictures of the window. The product passes `None`
/// ([`Parts::shot`]): the window's picture holds the preview, which there
/// is the camera's picture, and nothing may persist that. The window hands
/// the pixels to [`Shot::take`] and itself writes and encodes nothing.
///
/// The picture is asked of eframe at the [`Shot::after`]-th drawn frame of
/// a shown window, and eframe pictures the frame after it: physical
/// pixels, premultiplied alpha. `take` is called once, on the window's
/// thread, and not at all when the window drew nothing or was reported
/// unseen at the pictured frame (hidden to the tray, launching, minimised,
/// wholly covered or on another Space): such a picture would be blank or
/// stale, so it is dropped, though eframe itself would deliver it. Once
/// the picture is delivered, handed on or dropped, the window quits as
/// "Quit anyway" at a quit question does, whatever it shows.
///
/// Nothing guarantees that it fires: a window that is not on screen draws
/// no frames to count, so the run then does not end by itself.
pub struct Shot {
    /// The drawn frame, counted from the first, at which the picture is
    /// asked.
    pub after: NonZeroU32,
    /// Given the picture of the frame after [`Shot::after`].
    pub take: Box<dyn FnOnce(Arc<egui::ColorImage>) + Send>,
}

/// Where the window is with its [`Shot`].
enum ShotState {
    /// No picture is wanted, or it was delivered and the quit begun.
    None,
    /// `left` drawn frames remain until the picture is asked, counting the
    /// one that asks; `last_frame` is the last frame counted, so a frame
    /// whose `ui` egui runs twice counts once.
    Waiting {
        left: NonZeroU32,
        last_frame: Option<u64>,
        take: Box<dyn FnOnce(Arc<egui::ColorImage>) + Send>,
    },
    /// The picture is asked: eframe sets `delivered` when it calls back,
    /// and the window sets `spoiled` when a pass after the ask is hidden,
    /// launching, the last window's, or reported unseen.
    Asked {
        delivered: Arc<AtomicBool>,
        spoiled: Arc<AtomicBool>,
    },
}

impl From<Option<Shot>> for ShotState {
    fn from(shot: Option<Shot>) -> ShotState {
        match shot {
            Some(shot) => ShotState::Waiting {
                left: shot.after,
                last_frame: None,
                take: shot.take,
            },
            None => ShotState::None,
        }
    }
}

/// The screen the window opens on. The product opens on the main screen;
/// the development example names another to show it without a click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartScreen {
    /// The preview and the controls.
    Main,
    /// Settings, as the title bar's Settings button opens it.
    Settings,
    /// The background picker, as the main screen's link opens it: its
    /// Back returns to the main screen.
    Picker,
    /// 가림을 만든 이유, as Settings' list opens it: its Back returns to
    /// Settings.
    Story,
    /// 만든이, as Settings' list opens it: its Back returns to Settings.
    Maker,
    /// 버전, as Settings' list opens it: its Back returns to Settings.
    Version,
    /// 오픈소스 라이선스, as Settings' list opens it: its Back returns to
    /// Settings.
    Licences,
    /// The licence's full text, as 오픈소스 라이선스' link opens it: its
    /// Back returns to 오픈소스 라이선스.
    LicenceText,
    /// Help, as the title bar's Help button opens it.
    Help,
    /// Settings, as the title bar's Settings button opens it, scrolled to
    /// the language group with its select's list open: for the example's
    /// pictures of the list.
    LanguageList,
    /// Settings, as the title bar's Settings button opens it, with the
    /// language group brought into view, its list closed and nothing
    /// focused: for the example's pictures of the group's heading and field.
    LanguageRow,
    /// Settings, as the title bar's Settings button opens it, scrolled to
    /// its end, nothing focused: for the example's pictures of the
    /// information rows, the licence note and the copyright line.
    SettingsEnd,
    /// Settings, as the title bar's Settings button opens it, with the
    /// camera select's list open once a listing shows the group: for the
    /// example's pictures of the camera list.
    CameraList,
    /// Settings, as the title bar's Settings button opens it: the camera
    /// group stands first, so once a listing shows it its heading and field
    /// are in view, the list closed and nothing focused.
    CameraRow,
}

/// Camera access as the window reads and asks it. A seam, so the window's
/// tests script the system's answer.
pub struct CameraAccess {
    /// The system's answer now; never prompts ([`AccessHandle::status`]).
    pub(crate) status: Box<dyn Fn() -> Access>,
    /// Asks the system ([`AccessHandle::request`]).
    pub(crate) request: Box<dyn Fn()>,
    /// Gives the hook to call after the answer ([`AccessHandle::set_wake`]).
    pub(crate) set_wake: Box<dyn Fn(Wake)>,
    /// Lets a loop start ask the system again
    /// ([`AccessHandle::allow_asking_at_start`]).
    pub(crate) allow_asking_at_start: Box<dyn Fn()>,
}

/// The hook [`CameraAccess::set_wake`] gives: called after the system's
/// answer, from any thread.
type Wake = Arc<dyn Fn() + Send + Sync>;

impl CameraAccess {
    /// A system that never asks: always granted; a request and a wake do
    /// nothing. Never fails.
    pub fn granted() -> CameraAccess {
        CameraAccess {
            status: Box::new(|| Access::Granted),
            request: Box::new(|| {}),
            set_wake: Box::new(drop),
            allow_asking_at_start: Box::new(|| {}),
        }
    }

    /// Over the source's handle (`Source::access_handle`). Never fails.
    pub fn of(handle: AccessHandle) -> CameraAccess {
        let (asker, waker, allower) = (handle.clone(), handle.clone(), handle.clone());
        CameraAccess {
            status: Box::new(move || handle.status()),
            request: Box::new(move || asker.request()),
            set_wake: Box::new(move |wake| waker.set_wake(wake)),
            allow_asking_at_start: Box::new(move || allower.allow_asking_at_start()),
        }
    }
}

/// The camera driver's setup as the window reads and asks it. A seam, as
/// [`CameraAccess`] is. Every call returns at once (the handle's contract:
/// atomic loads and a short lock; a request and a refresh are queued).
pub struct DriverSetupSeam {
    /// The driver's facts now: its state, whether its camera is listed,
    /// whether the camera system may open; one snapshot.
    pub(crate) facts: Box<dyn Fn() -> DriverFacts>,
    /// The user's button: one activation request.
    pub(crate) request: Box<dyn Fn()>,
    /// A new read of the extension's state; never prompts. The driver's
    /// ticket for it, or `None` where there is no driver and nothing can
    /// be read: no ticket is ever made up.
    pub(crate) refresh: Box<dyn Fn() -> Option<RefreshTicket>>,
    /// Gives the hook to call after a change of the facts.
    pub(crate) set_wake: Box<dyn Fn(Wake)>,
    /// Tells the driver set-up that the user asked to see the window
    /// (`DriverSetupHandle::user_opened_window`); called at the user's own
    /// acts only, never when the window shows unasked.
    pub(crate) user_opened: Box<dyn Fn()>,
}

impl DriverSetupSeam {
    /// A system without the driver step: [`DriverFacts::NOT_APPLICABLE`];
    /// the calls do nothing. Never fails.
    pub fn not_applicable() -> DriverSetupSeam {
        DriverSetupSeam {
            facts: Box::new(|| DriverFacts::NOT_APPLICABLE),
            request: Box::new(|| {}),
            refresh: Box::new(|| None),
            set_wake: Box::new(drop),
            user_opened: Box::new(|| {}),
        }
    }

    /// Over the process's driver setup (`Gate::driver_setup`). Never fails.
    pub fn of(handle: DriverSetupHandle) -> DriverSetupSeam {
        let (asker, refresher, waker, opener) = (
            handle.clone(),
            handle.clone(),
            handle.clone(),
            handle.clone(),
        );
        DriverSetupSeam {
            facts: Box::new(move || {
                let snapshot = handle.snapshot();
                DriverFacts {
                    state: snapshot.state,
                    listed: snapshot.listed,
                    may_open: snapshot.may_open,
                    replacing: snapshot.replacing,
                    listed_stays: snapshot.listed_stays,
                    in_place: snapshot.in_place,
                    requests_at_rest: snapshot.requests_at_rest,
                    refresh_served: Some(snapshot.refresh_served),
                    last_read: snapshot.last_read,
                }
            }),
            request: Box::new(move || asker.request()),
            refresh: Box::new(move || Some(refresher.refresh())),
            set_wake: Box::new(move |wake| waker.set_wake(wake)),
            user_opened: Box::new(move || opener.user_opened_window()),
        }
    }
}

/// What one try of the one-instance lock found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Retake {
    /// This process holds the lock again.
    Taken,
    /// Another process holds it: a Garim runs.
    Held,
    /// The lock could not be tried.
    Unavailable,
}

/// The restart of a Garim that cannot see Garim Camera as the window
/// reads and asks it. A seam, as [`CameraAccess`] is, so the window's
/// tests script every call and start nothing. Every call returns at once;
/// the launch's answer arrives later through the wake it is given.
pub struct RestartSeam {
    /// This process was started by a Garim that restarted itself.
    pub(crate) successor: bool,
    /// What is in front now.
    pub(crate) frontmost: Box<dyn Fn() -> Frontmost>,
    /// Lets the one-instance lock go; whether that succeeded. After a
    /// failure the lock's state is not known.
    pub(crate) release: Box<dyn FnMut() -> bool>,
    /// One try of the lock.
    pub(crate) retake: Box<dyn FnMut() -> Retake>,
    /// Starts a new instance with the word it is handed, taking the front
    /// when that word activates; the wake is called when the system
    /// answers.
    pub(crate) launch: Box<dyn FnMut(Handed, Wake)>,
    /// The system's first answer to the launch, once it came.
    pub(crate) result: Box<dyn Fn() -> Option<Launch>>,
    /// Whether the user asked the system to reduce motion; read on each
    /// drawn pass of a waiting frame, whose ring then turns at half speed.
    pub(crate) reduce_motion: Box<dyn Fn() -> bool>,
}

impl RestartSeam {
    /// No restart, for examples and tests: nothing in front is ever read
    /// as clear, so the rule never fires by itself; a press finds the lock
    /// not released, keeps it and fails the attempt. Starts nothing.
    /// Never fails.
    pub fn never() -> RestartSeam {
        RestartSeam {
            successor: false,
            frontmost: Box::new(|| Frontmost::Unknown),
            release: Box::new(|| false),
            retake: Box::new(|| Retake::Taken),
            launch: Box::new(|_, _| {}),
            result: Box::new(|| None),
            reduce_motion: Box::new(|| false),
        }
    }

    /// [`RestartSeam::never`] for a process started by a Garim that
    /// restarted itself, for examples and tests: the same inert calls, so
    /// in the restart state the window shows the screen of a restarted
    /// Garim that still does not list Garim Camera and restarts nothing.
    /// Holds no lock and reads no marker. Never fails.
    pub fn never_as_successor() -> RestartSeam {
        RestartSeam {
            successor: true,
            ..RestartSeam::never()
        }
    }

    /// Over `platform`'s calls and `lock`, on every system (`platform`'s
    /// calls do nothing where Garim does not restart itself); `marker` is
    /// what this process was started with. The launch's answer is kept
    /// (the first, if the system gives more) for `result`, and the wake is
    /// called; the handler runs on a system thread and does nothing else.
    /// `log` is emptied before the lock is let go, so a successor never
    /// shares the log file with this process, and filled again after a
    /// retake that took the lock (`start::note_fill`). Never fails.
    pub fn of(lock: SharedLock, marker: RestartMarker, log: LogSlot) -> RestartSeam {
        let answer: Arc<Mutex<Option<Launch>>> = Arc::default();
        let (given, read) = (Arc::clone(&answer), answer);
        let retaken = Rc::clone(&lock);
        let emptied = log.clone();
        RestartSeam {
            successor: marker.successor,
            frontmost: Box::new(platform::frontmost),
            release: Box::new(move || {
                // The app logs the failure; the error's kind decides nothing.
                // The slot is emptied only once the lock is in hand, so a
                // borrow that fails leaves this process writing the file it
                // still owns.
                lock.try_borrow_mut().is_ok_and(|mut held| {
                    emptied.empty();
                    held.release().is_ok()
                })
            }),
            retake: Box::new(move || match retaken.try_borrow_mut() {
                Ok(mut held) => match held.retake() {
                    Ok(()) => {
                        crate::start::note_fill(&log);
                        Retake::Taken
                    }
                    Err(LockRefusal::Held) => Retake::Held,
                    Err(LockRefusal::Unavailable(_) | LockRefusal::BelowMedium) => {
                        Retake::Unavailable
                    }
                },
                Err(_) => Retake::Unavailable,
            }),
            launch: Box::new(move |handed, wake| {
                let slot = Arc::clone(&given);
                let done = move |launch| {
                    if let Ok(mut kept) = slot.lock() {
                        kept.get_or_insert(launch);
                    }
                    wake();
                };
                platform::launch_new_instance(handed, Box::new(done));
            }),
            result: Box::new(move || read.lock().ok().and_then(|kept| *kept)),
            reduce_motion: Box::new(platform::reduce_motion),
        }
    }
}

/// The update check as 버전 reads and asks it (ADR-0026). A seam, as
/// [`CameraAccess`] is, so the window's tests script the check. Every call
/// returns at once. The window asks for a check from two places only:
/// where a press of 버전's 지금 확인 is handled, and the schedule's logic
/// pass (`App::pass_schedule`, ADR-0029); nothing else (a drawn pass, the
/// focus, the wake, the start) asks.
pub struct UpdateSeam {
    /// The check's state now, how many checks have ended in this run (only
    /// a final answer counts; `Checking` does not) and what the last
    /// verified check found, read together in one call: a short lock and a
    /// clone, once per logic pass.
    pub(crate) snapshot: Box<dyn Fn() -> (UpdateState, u64, Option<Found>)>,
    /// Asks for one check with the trigger given and the user's setting
    /// 자동 업데이트 as it stands, and says what became of the ask.
    pub(crate) ask_update: Box<dyn Fn(Trigger, bool) -> Asked>,
    /// The check at start's verdict as it stands: the holder the handle's
    /// gate reads.
    pub(crate) verdict: Box<dyn Fn() -> SelfVerdict>,
    /// Gives the hook to call after a change of the state; the window's
    /// only asks for a pass.
    pub(crate) set_wake: Box<dyn Fn(Wake)>,
    /// Whether this copy may check unasked, when that is fixed for the run
    /// (`Some`, [`Unasked::Fixed`]); `None` when the verdict decides it
    /// ([`Unasked::BySelfCheck`]).
    pub(crate) unasked_fixed: Box<dyn Fn() -> Option<bool>>,
}

impl UpdateSeam {
    /// No update check: for examples and tests, and what a key that does
    /// not decode gives. Always [`UpdateState::Unavailable`] with no check
    /// ended, so 버전 draws no update row; an ask answers
    /// [`Asked::Unavailable`], the verdict is pending, nothing is checked
    /// unasked, and a wake does nothing. Never fails.
    pub fn unavailable() -> UpdateSeam {
        UpdateSeam {
            snapshot: Box::new(|| (UpdateState::Unavailable, 0, None)),
            ask_update: Box::new(|_, _| Asked::Unavailable),
            verdict: Box::new(SelfVerdict::default),
            set_wake: Box::new(drop),
            unasked_fixed: Box::new(|| Some(false)),
        }
    }

    /// Over the product's handle: reads its state with what it found
    /// (`UpdateHandle::found`), forwards an ask to
    /// [`UpdateHandle::check`] (whose gate refuses what may not start, and
    /// which refuses while a check runs or when no key decoded), reads the
    /// verdict from the handle's own holder ([`UpdateHandle::self_check`])
    /// and gives it the wake. Opens nothing itself. Never fails.
    pub fn of(handle: UpdateHandle) -> UpdateSeam {
        let (asker, waker, holder) = (handle.clone(), handle.clone(), handle.self_check());
        let fixed = match handle.unasked() {
            Unasked::BySelfCheck => None,
            Unasked::Fixed(allowed) => Some(allowed),
        };
        UpdateSeam {
            snapshot: Box::new(move || handle.found()),
            ask_update: Box::new(move |trigger, setting_on| asker.check(trigger, setting_on)),
            verdict: Box::new(move || holder.verdict()),
            set_wake: Box::new(move |wake| waker.set_wake(wake)),
            unasked_fixed: Box::new(move || fixed),
        }
    }

    /// For the examples, which show each look of the row without a key or
    /// a network: `Idle` (or `Checking` when `answer` is `Checking`) until
    /// asked, then `answer` at once, with the wake called; each ask counts
    /// as a check that ended unless `answer` is `Checking`. Only a press is
    /// answered: an ask of the schedule is refused and changes nothing, so
    /// no window over this seam ever checks by itself; the verdict is
    /// pending. Opens nothing and asks nothing by itself. Never fails.
    pub fn answering(answer: UpdateState) -> UpdateSeam {
        UpdateSeam::scripted(answer)
    }

    /// For the examples: [`UpdateSeam::answering`] with a newer release,
    /// `version` read as the update manifest's `x.y.z` is, and `released`
    /// taken as given (an example's own text; the product's dates come
    /// from the signed manifest, whose reader holds them to `YYYY-MM-DD`).
    /// `None` when `version` does not parse.
    pub fn answering_newer(version: &str, released: &str) -> Option<UpdateSeam> {
        let version = crate::updater::Version::parse(version)?;
        let released = released.to_owned();
        Some(UpdateSeam::scripted(UpdateState::Newer {
            version,
            released,
        }))
    }

    /// The examples' seams' body, named apart from them so that the
    /// repository's check finds their names only where they are defined
    /// and in the examples.
    fn scripted(answer: UpdateState) -> UpdateSeam {
        let first = if answer == UpdateState::Checking {
            UpdateState::Checking
        } else {
            UpdateState::Idle
        };
        // The state and the count in one cell, as the handle keeps them.
        let now = Rc::new(RefCell::new((first, 0)));
        let wake: Rc<RefCell<Option<Wake>>> = Rc::default();
        let (shown, given, kept) = (Rc::clone(&now), Rc::clone(&wake), wake);
        let ends = u64::from(answer != UpdateState::Checking);
        UpdateSeam {
            snapshot: Box::new(move || {
                let (state, finished) = shown.borrow().clone();
                (state, finished, None)
            }),
            ask_update: Box::new(move |trigger, _| {
                // These seams never check by themselves: only a press.
                if !trigger.is_press() {
                    return Asked::Refused;
                }
                {
                    let mut now = now.borrow_mut();
                    now.0 = answer.clone();
                    now.1 = now.1.wrapping_add(ends);
                }
                let wake = kept.borrow().clone();
                if let Some(wake) = wake {
                    wake();
                }
                Asked::Started
            }),
            verdict: Box::new(SelfVerdict::default),
            set_wake: Box::new(move |wake| *given.borrow_mut() = Some(wake)),
            // By the (pending) verdict, as the product's macOS handle: the
            // note reads as it does there; the schedule is refused above.
            unasked_fixed: Box::new(|| None),
        }
    }
}

/// The kind of look the update row has, without its contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LookKind {
    Idle,
    Checking,
    UpToDate,
    Newer,
    Failed,
    CannotRead,
}

impl LookKind {
    fn of(look: &UpdateLook) -> LookKind {
        match look {
            UpdateLook::Idle => LookKind::Idle,
            UpdateLook::Checking => LookKind::Checking,
            UpdateLook::UpToDate => LookKind::UpToDate,
            UpdateLook::Newer { .. } => LookKind::Newer,
            UpdateLook::Failed => LookKind::Failed,
            UpdateLook::CannotRead => LookKind::CannotRead,
        }
    }
}

/// What names the result 버전 shows: its kind, the presses of 지금 확인
/// handled and the checks that have ended. Within one visit both counts
/// only rise, so once the key has moved off the key the visit began with
/// it never returns to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ResultKey {
    kind: LookKind,
    presses: u64,
    finished: u64,
}

/// What names an install state's line on 버전: the state, how many times
/// it changed, and the presses of 지금 설치 and of 지금 확인 handled. All
/// but the state only rise, so a state that comes back, a press that
/// leaves the state as it was, and a pressed check under a state each give
/// a key the visit has not had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InstallKey {
    shown: InstallShown,
    changes: u64,
    presses: u64,
    checks: u64,
}

/// What the window asks of the system it runs on: which system it is, for
/// layout and wording, and the opener of an address. A seam, so the
/// window's tests record what would be opened instead of opening it.
pub(crate) struct Desktop {
    /// The system the window lays itself out for.
    pub(crate) system: System,
    /// Hands an address to the system's handler ([`platform::open`]).
    pub(crate) open: Box<dyn Fn(Address)>,
    /// Opens the system's file panel for the user's own picture
    /// ([`platform::pick_picture`]), on `parent` when given, with the file
    /// type named as given, waiting on a thread started through the given
    /// spawn function; the answer goes to the `done` it is handed, exactly
    /// once.
    pub(crate) pick_picture: PickPicture,
}

/// [`Desktop::pick_picture`]'s type.
pub(crate) type PickPicture = Box<dyn Fn(Option<&eframe::Frame>, &str, SpawnFn<'_>, PickDone)>;

/// Opens the window and the tray and runs them until Garim quits. Takes the
/// settled start environment, which only `platform::settle_start_environment`
/// makes, so no window can open before the start-up check (ADR-0010).
///
/// # Errors
///
/// Every error eframe reports (the window, its GL context, the event loop),
/// `eframe::Error::AppCreation` among them when the keeper thread cannot be
/// spawned. [`Failed::opened`] tells a window that could not be made
/// (`false`) from a failure after it was open (`true`: a lost context, a
/// failed swap, the creator's own error). A tray that cannot be built is
/// not an error: closing the window then quits.
pub fn run(settled: &Settled, mut parts: Parts) -> Result<(), Failed> {
    // Taking it is the proof of order; what it holds is not used yet.
    let _ = settled;
    let mut options = native_options(platform::SYSTEM, &parts.strings);
    // eframe runs it while it builds the event loop, before the creator.
    options.event_loop_builder = parts.event_loop_hook.take();
    let opened = Cell::new(false);
    let seen = &opened;
    eframe::run_native(
        chrome::APP_ID,
        options,
        Box::new(move |cc| {
            // eframe calls the creator once its drawing surface exists, so
            // this is the first moment the window is known to be open.
            mark_opened(seen);
            install_theme(&cc.egui_ctx, &parts);
            // Among the creator's first steps, before any that can fail (see
            // the function for why the flag must go).
            platform::clear_undecorated_shadow(cc);
            let timing = Timing {
                stall_bound: platform::stall_bound(platform::SYSTEM),
                reader_gone_after: platform::reader_gone_after(platform::SYSTEM),
                reader_unknown_after: platform::reader_unknown_after(platform::SYSTEM),
                needs_shown: platform::needs_shown(platform::SYSTEM),
                ..Timing::default()
            };
            // The window counts the notice row's drawn time on the keeper's
            // own lease.
            let pass_lease = timing.pass_lease;
            let stored = (parts.source, parts.user, parts.camera, parts.save_path);
            let (keeper, saved) = keeper_and_saved(stored, parts.whole_frame_picture, timing)?;
            // Started before the window's first pass; it does not wait for
            // its first look (`platform::watch_lock`).
            let lock = keeper.lock_handle();
            let lock_watch = platform::watch_lock(Box::new(move |locked| lock.set_locked(locked)));
            // Here, on the main thread with the event loop running, as the
            // macOS status item needs.
            let labels = tray_labels(&parts.strings);
            let tray = tray_from(platform::build_tray(labels, waker(&cc.egui_ctx)));
            // Also here: the macOS hook wants the main thread once launching
            // has finished (`platform::on_reopen`).
            let (opened, opened_again) = mpsc::channel();
            let wake = waker(&cc.egui_ctx);
            let reopen_hook = platform::on_reopen(Box::new(move || {
                // The receiver goes with the app; a send after that is moot.
                let _ = opened.send(());
                wake();
            }));
            let desktop = Desktop {
                system: platform::SYSTEM,
                open: Box::new(platform::open),
                pick_picture: Box::new(platform::pick_picture),
            };
            let language = StartLanguage {
                running: parts.strings.locale(),
                system: parts.system_languages,
            };
            let start = parts.start;
            let mut app = App::new(
                keeper,
                parts.strings,
                language,
                desktop,
                tray,
                saved,
                parts.whole_frame_picture,
            );
            app.lock_watch = lock_watch;
            app.pass_lease = pass_lease;
            app.guide = GuideState::from(parts.guide);
            app.has_segmenter = parts.has_segmenter;
            app.backgrounds = parts.backgrounds;
            app.own = parts.own.unwrap_or_default();
            app.own_answer = parts.own_refused.map(OwnNote::Refused);
            app.pick_wake = Arc::from(waker(&cc.egui_ctx));
            app.access = parts.access;
            app.set_access_wake(waker(&cc.egui_ctx));
            app.driver = parts.driver;
            // The driver's facts are read on every pass: its wake only
            // asks for one.
            (app.driver.set_wake)(Arc::from(waker(&cc.egui_ctx)));
            // Before the check's schedule is made, which reads it, and
            // before the hide decision.
            app.unopened_camera_start = parts.camera_start;
            app.clear_leftovers = parts.clear_leftovers;
            app.shot = ShotState::from(parts.shot);
            // The check's state is read once in every logic pass: its wake
            // only asks for one.
            app.take_updates(parts.updates, Arc::from(waker(&cc.egui_ctx)));
            app.take_sweep(parts.sweep, Arc::from(waker(&cc.egui_ctx)));
            // A still screen is drawn at the tray's poll: a change of the
            // loop's phase asks for a pass at once.
            app.keeper.set_wake(Arc::from(waker(&cc.egui_ctx)));
            match parts.install_shown {
                Some(state) => app.set_install_shown(state),
                None => app.install_follows = true,
            }
            app.opened_again = opened_again;
            app.reopen_hook = reopen_hook;
            app.restart_seam = parts.restart;
            app.update_start = parts.update_start;
            app.silent_successor = parts.silent_successor;
            app.outcome = parts.outcome;
            // The two facts the Windows install asks of the build and the
            // copy; tests set their own.
            app.release = !cfg!(debug_assertions);
            app.in_place = parts.in_place;
            // What Garim's own download and start on Windows read; nothing
            // is read elsewhere.
            app.reload_tried();
            app.animate_window = Box::new(platform::window_animation);
            app.window_opaque = Box::new(platform::window_opaque);
            // Last but for the hide decision, which needs the screen and
            // every seam in place, as a user's click would find them.
            app.open_on(&cc.egui_ctx, start);
            app.start_unseen(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| Failed {
        error,
        opened: opened.get(),
    })
}

/// Why [`run`] returned without the window having closed normally.
pub struct Failed {
    /// eframe's error (window system, drawing surface, event loop).
    pub error: eframe::Error,
    /// Whether the window had been opened: eframe had made its drawing
    /// surface and called the app's creator. `false` means the window
    /// never existed for the user.
    pub opened: bool,
}

impl Failed {
    /// Whether the user should be told the window could not be opened:
    /// only when it never opened, and only for a failure to make the
    /// drawing surface.
    ///
    /// Every variant is named, with no `_` arm, so a renderer feature that
    /// adds one breaks the build until it is placed. `Winit` is not told:
    /// on Windows glutin-winit makes the first window while it looks for a
    /// GL configuration, and any failure there arrives as `NoGlutinConfigs`
    /// (eframe 0.37, `native/glow_integration.rs:1256`); `Winit` comes from
    /// a window made after that (`create_window_for_viewport`, `:218`), and the event loop and the app's creator
    /// are not the drawing surface.
    pub fn drawing_surface_could_not_be_made(&self) -> bool {
        if self.opened {
            return false;
        }
        match self.error {
            eframe::Error::OpenGL(_)
            | eframe::Error::Glutin(_)
            | eframe::Error::NoGlutinConfigs(..) => true,
            eframe::Error::Winit(_)
            | eframe::Error::WinitEventLoop(_)
            | eframe::Error::AppCreation(_) => false,
        }
    }

    /// The kind the failure is logged as, chosen here: eframe's text is
    /// another library's and may name a system library. Every variant is
    /// named, with no `_` arm, as in
    /// [`Failed::drawing_surface_could_not_be_made`].
    pub fn error_kind(&self) -> &'static str {
        match self.error {
            eframe::Error::OpenGL(_) => "opengl",
            eframe::Error::Glutin(_) => "glutin",
            eframe::Error::NoGlutinConfigs(..) => "no-glutin-configs",
            eframe::Error::Winit(_) => "winit",
            eframe::Error::WinitEventLoop(_) => "winit-event-loop",
            eframe::Error::AppCreation(_) => "app-creation",
        }
    }
}

/// The keeper spawned on `source` with `user`'s settings and the stored
/// `camera`, so the first start opens it, and the settings' way to the
/// file at `path` holding that same camera, so a save of another choice
/// writes it back. Fails as [`Keeper::spawn_with`] does.
fn keeper_and_saved(
    (source, user, camera, path): (
        Box<dyn LoopSource>,
        UserSettings,
        CameraChoice,
        Option<PathBuf>,
    ),
    whole_frame_picture: bool,
    timing: Timing,
) -> Result<(Keeper, Saved), garim_core::StageError> {
    let settings = user.pipeline(whole_frame_picture);
    let keeper = Keeper::spawn_with(source, settings, camera.clone(), timing)?;
    Ok((keeper, Saved::new(user, camera, path)))
}

/// The creator's first step: the window is open from here on.
fn mark_opened(opened: &Cell<bool>) {
    opened.set(true);
}

/// Installs Garim's theme into the window's context, with the fallback
/// and forced themes `parts` carries.
fn install_theme(ctx: &egui::Context, parts: &Parts) {
    theme::apply(ctx, parts.fallback_theme, parts.forced_theme);
}

/// eframe's options for the window on `system`.
fn native_options(system: System, strings: &Strings) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: chrome::viewport(system, strings),
        persist_window: false,
        // eframe's fallback logs the first character no bundled font has,
        // and an application's name shown in the window could be one.
        system_font_fallback: false,
        ..eframe::NativeOptions::default()
    }
}

fn tray_labels(strings: &Strings) -> TrayLabels {
    TrayLabels {
        open: strings.label("tray-open"),
        settings: strings.label("tray-settings"),
        help: strings.label("tray-help"),
        quit: strings.label("tray-quit"),
    }
}

/// Asks the window for a pass from any thread, so a tray event reaches a
/// hidden window at once (LinuxBroadcast and Mister Download Manager wake
/// their context from the tray's handler the same way).
fn waker(ctx: &egui::Context) -> Box<dyn Fn() + Send + Sync> {
    let ctx = ctx.clone();
    Box::new(move || ctx.request_repaint())
}

/// How a picked background picture is decoded and fitted
/// ([`artwork::decode_for_pick`] in the product; a test's own otherwise).
type Decode =
    Arc<dyn Fn(BackgroundPicture, Option<FrameSize>) -> Result<Decoded, PickFailed> + Send + Sync>;

/// How the pick worker's thread is started ([`spawn_pick_thread`] in the
/// product; a test's may fail).
type Spawn = fn(Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// The name of the file type the open panel offers for the own picture.
pub(crate) const OWN_FILTER_ID: &str = "controls-own-filter";

/// Starts the pick worker's thread under its name; also every thread of
/// the user's own picture (the panel's wait, each reading).
fn spawn_pick_thread(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    std::thread::Builder::new()
        .name("garim-picture".to_owned())
        .spawn(job)
        .map(drop)
}

/// Starts the thread that reads where this copy is installed.
fn spawn_place_thread(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    std::thread::Builder::new()
        .name("garim-install-place".to_owned())
        .spawn(job)
        .map(drop)
}

/// How the place of this copy is read ([`platform::place_of_this_copy`]
/// in the product; a test's own otherwise).
type ReadPlace = Arc<dyn Fn() -> Option<Place> + Send + Sync>;

/// The place of this copy, as the window knows it: asked for at most once
/// per run.
enum PlaceRead {
    /// Not asked yet.
    NotAsked,
    /// Its thread runs; the answer comes through the channel.
    Reading(mpsc::Receiver<Option<Place>>),
    Read(Place),
    /// Its thread could not start, the reader answered nothing, or the
    /// thread ended without an answer: nothing is asked again in this run.
    Unread,
}

/// The place's thread: reads and sends the answer. The wake's guard is
/// declared before the sender is rebound, so the sender drops first: the
/// woken pass finds the channel closed, after an answer or after a reader
/// that panicked, and never waits on a channel nothing will fill.
fn place_job(read: ReadPlace, sender: mpsc::Sender<Option<Place>>, wake: Wake) {
    let _ended = WakeOnDrop(wake);
    let sender = sender;
    let _ = sender.send(read());
}

/// Starts the thread that downloads the found version's file.
fn spawn_download_thread(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    std::thread::Builder::new()
        .name("garim-update-download".to_owned())
        .spawn(job)
        .map(drop)
}

/// What a download's thread reports: the finished file's path, or why not.
type DownloadVerdict = Result<PathBuf, DownloadError>;

/// Which machine this is for the update, from the system, the build's
/// architecture and whether macOS offers the install here
/// (`platform::update_offered`): Windows where its target has a table in
/// the manifest is [`Host::WindowsOffered`].
fn host_for(system: System, arch: platform::Arch, mac_offered: bool) -> Host {
    match system {
        System::Macos if mac_offered => Host::MacOffered,
        System::Macos => Host::MacNotOffered,
        System::Windows if platform::manifest_target(system, arch).is_some() => {
            Host::WindowsOffered
        }
        System::Windows | System::Linux => Host::Other,
    }
}

/// No time on either clock: the first pass's measure, and what a pass that
/// measured nothing gives the idle count.
const NO_GAPS: Gaps = Gaps {
    monotonic: Duration::ZERO,
    wall: Duration::ZERO,
};

/// The run's download of the found version's file (ADR-0029); in memory
/// only. At most one runs, started by a press or, with 자동 업데이트 on, by
/// Garim when a check finds a newer version.
enum Download {
    /// None was started, or the last was refused or stopped.
    None,
    /// Its thread runs; the verdict comes through the channel.
    Running {
        file: UpdateFile,
        verdict: mpsc::Receiver<DownloadVerdict>,
        stop: Stop,
    },
    /// The file is verified and in the update directory.
    Ready { file: UpdateFile, path: PathBuf },
    /// It failed in passing: a press may fetch it again.
    FailedPassing { file: UpdateFile },
}

/// What a download's thread needs, as parameters: the thread's start, the
/// update directory, the client's maker and the clock.
#[derive(Clone)]
struct DownloadSeam {
    /// [`spawn_download_thread`] unless a test replaces it.
    spawn: Spawn,
    /// [`platform::update_dir`] unless a test replaces it.
    dir: Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    /// The product's client (`updater::make_get_body`), made on the
    /// download's thread, unless a test replaces it.
    get: Arc<dyn Fn() -> Box<dyn GetBody> + Send + Sync>,
    /// `Instant::now` unless a test replaces it.
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
}

impl DownloadSeam {
    fn product() -> DownloadSeam {
        DownloadSeam {
            spawn: spawn_download_thread,
            dir: Arc::new(platform::update_dir),
            get: Arc::new(crate::updater::make_get_body),
            now: Arc::new(Instant::now),
        }
    }
}

/// A download's thread: one attempt, then its verdict. The wake's guard is
/// declared before the sender is rebound, as in [`place_job`], so a woken
/// pass finds the channel closed after a verdict or after a panic.
fn download_job(
    wake: Wake,
    sender: mpsc::Sender<DownloadVerdict>,
    seam: DownloadSeam,
    file: UpdateFile,
    stop: Stop,
) {
    let _ended = WakeOnDrop(wake);
    let sender = sender;
    let result = match (seam.dir)() {
        None => Err(DownloadError::Directory),
        Some(dir) => {
            let mut get = (seam.get)();
            download_update(&dir, &file, get.as_mut(), &*seam.now, &stop)
        }
    };
    let _ = sender.send(result);
}

/// What the pick worker hands back for one picture.
struct Picked {
    picture: BackgroundPicture,
    result: Result<Decoded, PickFailed>,
}

/// The worker's one-slot mailbox: the picture waiting to be decoded (a new
/// pick replaces it), and whether the app has let the worker go.
type Mailbox = Arc<(Mutex<(Option<BackgroundPicture>, bool)>, Condvar)>;

/// One named thread that decodes and fits the picture last posted, off the
/// window's thread and the loop's, and sends each result back with a wake.
/// Dropping it lets the thread end after the decode it is in; nothing joins
/// it.
struct PickWorker {
    mailbox: Mailbox,
    results: mpsc::Receiver<Picked>,
}

impl PickWorker {
    /// Starts the thread, which fits to the size `backgrounds` last
    /// recorded. Fails only when the thread cannot be started.
    fn start(
        backgrounds: Backgrounds,
        decode: Decode,
        spawn: Spawn,
        wake: Wake,
    ) -> io::Result<Self> {
        let mailbox = Mailbox::default();
        let (sender, results) = mpsc::channel();
        let shared = Arc::clone(&mailbox);
        spawn(Box::new(move || {
            // Declared before the sender, so dropped after it: when the
            // thread ends for any reason (a decode that panics among them)
            // the window is woken with the channel already closed, and
            // [`App::drain_picks`] sees the worker gone at that pass.
            let _ended = WakeOnDrop(Arc::clone(&wake));
            let sender = sender;
            while let Some(picture) = next_pick(&shared) {
                let result = decode(picture, backgrounds.size());
                if sender.send(Picked { picture, result }).is_err() {
                    return;
                }
                wake();
            }
        }))?;
        Ok(PickWorker { mailbox, results })
    }

    /// Posts `picture`, replacing one that waits.
    fn post(&self, picture: BackgroundPicture) {
        let (slot, ready) = &*self.mailbox;
        slot.lock().unwrap_or_else(PoisonError::into_inner).0 = Some(picture);
        ready.notify_one();
    }
}

impl Drop for PickWorker {
    fn drop(&mut self) {
        let (slot, ready) = &*self.mailbox;
        slot.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
        ready.notify_one();
    }
}

/// Calls its wake when dropped: the pick worker's thread holds one so that
/// its end, normal or by a panic, is seen by the window.
struct WakeOnDrop(Wake);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// The next picture posted to `mailbox`, waiting for one; `None` once the
/// worker is let go.
fn next_pick(mailbox: &Mailbox) -> Option<BackgroundPicture> {
    let (slot, ready) = &**mailbox;
    let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if held.1 {
            return None;
        }
        if let Some(picture) = held.0.take() {
            return Some(picture);
        }
        held = ready.wait(held).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The app's tray: `None` when none was built, whatever the reason, so
/// closing the window quits.
fn tray_from(built: Result<Box<dyn TrayHandle>, NoTray>) -> Option<TrayState> {
    built.ok().map(TrayState::new)
}

/// Which way out raised the quit question (not the updater's `Asked`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum QuitAsked {
    /// The tray's Quit.
    Tray,
    /// The window's close (the red button, ⌘W) where it quits.
    Close,
    /// A button of a set-up screen that quits ("Restart Garim" or "Quit
    /// Garim" while an app reads).
    Setup,
}

/// The question asked before a quit that would cut an app's video, while
/// it is open. No `Debug`: it can carry an application's name.
struct QuitQuestion {
    /// The sentence: which app reads, and what quitting does to it.
    text: String,
    /// Which way out raised it; "Quit anyway" goes on that way.
    asked: QuitAsked,
    /// "Keep using Garim" has yet to take keyboard focus: it takes it
    /// once, so an Enter pressed by habit keeps Garim running, and the
    /// user may then Tab away.
    focus_pending: bool,
    /// How far "Quit anyway" is from being enabled ([`armed`]), set back
    /// when the window loses focus.
    arming: Arming,
}

/// The question asked before 그대로 보여주기 is stored, while it is open.
/// Every way to close it but its 그대로 보여주기 button keeps the cover.
struct Confirm {
    /// 가린 채로 두기 has yet to take keyboard focus: it takes it once, so
    /// an Enter pressed by habit keeps the cover, and the user may then Tab
    /// away.
    focus_pending: bool,
    /// How far 그대로 보여주기 is from being enabled ([`armed`]), set back
    /// by a pass without focus.
    arming: Arming,
}

/// How far a dialog's risky button is from being enabled ([`armed`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Arming {
    /// Not yet drawn in a focused window (not counting egui's measuring
    /// pass), or the window lost focus since.
    NotShown,
    /// First drawn in a focused window in frame `frame` (egui's frame
    /// number); that frame's paint may still be to come.
    Drawn { frame: u64 },
    /// A later frame began at this instant, so the first one has been
    /// painted: the button is enabled [`CONFIRM_ARMS_AFTER`] after it.
    Since(Instant),
}

/// Where the user is on the way through the system's camera settings that
/// the permission panel's button opened. Only where a grant reaches a
/// running Garim ([`platform::camera_grant_reaches_running`]) is it ever
/// more than `Idle`: there the window tries the camera once on the return.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SettingsTrip {
    /// No press is waiting for a return.
    Idle,
    /// The button was pressed and the address handed to the opener; the
    /// window has not been seen without the focus since.
    Armed,
    /// Armed, and a later pass found the window without the focus.
    Left,
}

/// What the window shows under its top bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Screen {
    /// The preview and the controls.
    #[default]
    Main,
    /// Settings, reached from the main screen's Settings button.
    Settings,
    /// 가림을 만든 이유, reached from Settings.
    Story,
    /// 만든이, reached from Settings.
    Maker,
    /// 버전, reached from Settings.
    Version,
    /// 오픈소스 라이선스, reached from Settings.
    Licences,
    /// The licence's full text, reached from 오픈소스 라이선스' link.
    LicenceText,
    /// Help, reached from the main screen's Help button and the tray.
    Help,
    /// The background picker: the preview and the pictures, reached from
    /// the link 이미지 바꾸기 on the 배경 row.
    Picker,
}

impl Screen {
    /// The screen back goes to; `None` on the main screen, and on the
    /// picker, for which the app answers ([`App::back_target`]).
    fn back(self) -> Option<Screen> {
        match self {
            Screen::Main | Screen::Picker => None,
            Screen::Settings | Screen::Help => Some(Screen::Main),
            Screen::Story | Screen::Maker | Screen::Version | Screen::Licences => {
                Some(Screen::Settings)
            }
            Screen::LicenceText => Some(Screen::Licences),
        }
    }

    /// Whether a move from this screen to `next` keeps how the information
    /// screen under them was opened: only between 오픈소스 라이선스 and the
    /// full text, in either direction.
    fn keeps_info_opening(self, next: Screen) -> bool {
        matches!(
            (self, next),
            (Screen::Licences, Screen::LicenceText) | (Screen::LicenceText, Screen::Licences)
        )
    }

    /// The screen Settings' information `row` opens.
    fn of(row: InfoRow) -> Screen {
        match row {
            InfoRow::Story => Screen::Story,
            InfoRow::Maker => Screen::Maker,
            InfoRow::Version => Screen::Version,
            InfoRow::Licences => Screen::Licences,
        }
    }

    /// The row of Settings that opens this screen, for an information
    /// screen.
    fn info_row(self) -> Option<InfoRow> {
        match self {
            Screen::Story => Some(InfoRow::Story),
            Screen::Maker => Some(InfoRow::Maker),
            Screen::Version => Some(InfoRow::Version),
            Screen::Licences => Some(InfoRow::Licences),
            Screen::Main
            | Screen::Settings
            | Screen::LicenceText
            | Screen::Help
            | Screen::Picker => None,
        }
    }

    /// Whether the screen shows the live preview, and so counts as the
    /// main view for the loop's demand: the main screen and the picker.
    fn main_like(self) -> bool {
        matches!(self, Screen::Main | Screen::Picker)
    }
}

/// A return asks the focus for the control that opened the screen left, as
/// focus returns to the control that opened a view (WAI-ARIA's dialog
/// pattern). `AdwNavigationView` gives the focus back to the page shown
/// again only when the focus was inside the page being left
/// (`adw-navigation-view.c`, `switch_page`). From the picker the main
/// screen's link always takes it. From an information screen its row takes
/// it only when the screen was opened without the pointer and Back came
/// without it: in egui a click focuses nothing, so only then was the focus
/// on the row, and only then would its ring be right. From the licence's
/// full text, 오픈소스 라이선스' link takes it by the same rule.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ReturnWish {
    /// The return was not made with the pointer, so the focus shows its
    /// ring: the ring follows the last input (Chromium's `:focus-visible`,
    /// Windows' programmatic focus), and is kept for keyboard focus only.
    ring: bool,
    /// The control that takes the focus.
    to: ReturnTo,
}

/// Where a [`ReturnWish`] gives the focus.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ReturnTo {
    /// The main screen's link to the picker.
    MainLink,
    /// Settings' row of an information screen.
    InfoRow(InfoRow),
    /// 오픈소스 라이선스' link to the full text.
    LicenceLink,
}

/// The drawn passes of Settings in which [`StartScreen::LanguageList`] or
/// [`StartScreen::CameraList`] may still try to open the list (a window the system has not focused yet
/// lets no control act), or [`StartScreen::LanguageRow`] may still try to
/// bring the language group into view; after them the wish is dropped.
const LIST_WISH_PASSES: u32 = 120;

/// The step of [`StartScreen::LanguageList`], [`StartScreen::CameraList`]
/// or [`StartScreen::LanguageRow`] the next drawn pass of Settings carries
/// out ([`App::carry_list_wish`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ListWish {
    /// The select `select` takes the focus and brings itself into view.
    Focus { select: Id },
    /// The select's list opens; `passes` drawn passes of the wish, its
    /// focus step included, have passed so far.
    Open { select: Id, passes: u32 },
    /// [`StartScreen::LanguageRow`]: the language group scrolls into view,
    /// nothing focused and the list closed; `passes` drawn passes of the
    /// wish have passed so far.
    Reveal { passes: u32 },
    /// [`StartScreen::SettingsEnd`]: the list scrolls to its end, nothing
    /// focused; `passes` drawn passes of the wish have passed so far.
    End { passes: u32 },
}

/// The user's settings and their way to the settings file.
struct Saved {
    user: UserSettings,
    /// The chosen camera, kept beside `user` and written with it
    /// ([`settings::save`]); the keeper has its own copy.
    camera: CameraChoice,
    path: Option<PathBuf>,
    /// A choice is not yet in the file.
    unsaved: bool,
    /// When a write is owed; `None` once one was tried, failed or not.
    due: Option<Instant>,
    /// The last write failed: the next failure logs nothing.
    failing: bool,
    /// The missing path was reported once.
    no_path_told: bool,
    /// The lock is released for a restart: another Garim may own the file,
    /// so nothing is written, and what is owed stays owed.
    sealed: bool,
}

impl Saved {
    fn new(user: UserSettings, camera: CameraChoice, path: Option<PathBuf>) -> Saved {
        Saved {
            user,
            camera,
            path,
            unsaved: false,
            due: None,
            failing: false,
            no_path_told: false,
            sealed: false,
        }
    }

    /// Takes `next` as the user's choice at `now`; whether it differs from
    /// the settings held. Choosing what is already held marks nothing.
    fn choose(&mut self, next: UserSettings, now: Instant) -> bool {
        if next == self.user {
            return false;
        }
        self.user = next;
        self.owe_write(now);
        true
    }

    /// Takes `next` as the user's camera at `now`, as [`Saved::choose`]
    /// takes settings; whether it differs from the camera held.
    fn choose_camera(&mut self, next: &CameraChoice, now: Instant) -> bool {
        if *next == self.camera {
            return false;
        }
        self.camera = next.clone();
        self.owe_write(now);
        true
    }

    /// A choice changed at `now`: a write is owed once it has stood.
    fn owe_write(&mut self, now: Instant) {
        self.unsaved = true;
        self.due = Some(now + SAVE_AFTER);
        if self.path.is_none() && !self.no_path_told {
            self.no_path_told = true;
            tracing::warn!("no configuration directory; choices are not saved");
        }
    }

    /// Writes when a choice has stood for [`SAVE_AFTER`] at `now`.
    fn write_if_due(&mut self, now: Instant) {
        if self.due.is_some_and(|due| now >= due) {
            self.write();
        }
    }

    /// Writes a choice not yet in the file, at once.
    fn flush(&mut self) {
        if self.unsaved {
            self.write();
        }
    }

    /// One write attempt. A failure keeps the choice unsaved and owes no
    /// further write: the next choice, hide or exit tries again. Sealed, it
    /// touches nothing, so what is owed, and when, is kept.
    fn write(&mut self) {
        if self.sealed {
            return;
        }
        self.due = None;
        let Some(path) = self.path.as_deref() else {
            return;
        };
        match settings::save(path, &self.user, &self.camera) {
            Ok(()) => {
                self.unsaved = false;
                self.failing = false;
            }
            Err(error) => {
                if !self.failing {
                    warn_not_saved(&error, "choices");
                }
                self.failing = true;
            }
        }
    }
}

/// The guide's sentence for this run (ui-spec section 4.1): shown in the
/// preview's strip until an application is first seen reading Garim
/// Camera, which is written once to the settings file
/// ([`settings::save_guide_done`]), or until the user closes it, which
/// lasts for this run only and is written nowhere. Nothing about the
/// application is kept or logged.
#[derive(Default)]
struct GuideState {
    /// The file said so, or a reader was seen in this run.
    done: bool,
    /// The sentence was closed in this run.
    closed: bool,
    /// `done` was reached in this run and the file does not hold it yet.
    owed: bool,
    /// The last write failed: the next failure logs nothing.
    failing: bool,
    /// As [`Saved`]'s: nothing is written while the lock is released.
    sealed: bool,
}

impl From<settings::Guide> for GuideState {
    fn from(stored: settings::Guide) -> GuideState {
        GuideState {
            done: stored == settings::Guide::Done,
            ..GuideState::default()
        }
    }
}

impl GuideState {
    /// The sentence may be shown.
    fn shown(&self) -> bool {
        !self.done && !self.closed
    }

    /// The strip's close was pressed; ignored under a dialog, where nothing
    /// is chosen (as in [`App::draw`]).
    fn close(&mut self, dialog_open: bool) {
        if !dialog_open {
            self.closed = true;
        }
    }

    /// A pass's facts read `readers`: on the first [`Readers::Reading`] of
    /// the run the guide is done, and the write to `path` is tried once.
    /// No other pass tries it; [`GuideState::flush`] does, at hide and exit.
    fn seen(&mut self, readers: Readers, path: Option<&Path>) {
        if self.done || readers != Readers::Reading {
            return;
        }
        self.done = true;
        self.owed = true;
        self.write(path);
    }

    /// One more try of a write still owed; called where the settings' own
    /// pending write is flushed (hiding and exit).
    fn flush(&mut self, path: Option<&Path>) {
        if self.owed {
            self.write(path);
        }
    }

    /// One write attempt, by [`Saved::write`]'s rule: with no path nothing
    /// can be written in this run and nothing stays owed; a failure stays
    /// owed and logs one warning (the error's kind, never the path) per run
    /// of failures. Sealed, it touches nothing and stays owed.
    fn write(&mut self, path: Option<&Path>) {
        if self.sealed {
            return;
        }
        let Some(path) = path else {
            self.owed = false;
            return;
        };
        match settings::save_guide_done(path) {
            Ok(()) => {
                self.owed = false;
                self.failing = false;
            }
            Err(error) => {
                if !self.failing {
                    warn_not_saved(&error, "guide");
                }
                self.failing = true;
            }
        }
    }
}

/// Logs that a write of the settings file failed: `what` says which write
/// (`choices` or `guide`), and of the error only its kind, since its text
/// can carry the path.
fn warn_not_saved(error: &std::io::Error, what: &'static str) {
    let kind = error.kind();
    tracing::warn!(?kind, what, "the settings could not be saved");
}

/// The window's state on the user interface thread.
struct App {
    keeper: Keeper,
    preview: Preview,
    strings: Strings,
    /// This run's locale and the system's languages at start, for the 언어
    /// note.
    language: StartLanguage,
    system: System,
    /// [`Desktop::open`].
    open: Box<dyn Fn(Address)>,
    /// Switches the system's animation of the window on or off
    /// ([`platform::window_animation`] in [`run`]; nothing in [`App::new`]).
    animate_window: Box<dyn Fn(bool)>,
    /// Makes the window opaque (`true`) or clear and answers how many
    /// windows it set ([`platform::window_opaque`] in [`run`]; nothing in
    /// [`App::new`]).
    window_opaque: Box<dyn Fn(bool) -> usize>,
    /// A window of this process was made clear by the hide decision at
    /// start ([`App::start_unseen`]) and no show has made one opaque since.
    cleared: bool,
    saved: Saved,
    /// Whether faces are covered: on at every start and switched only by
    /// the 가리는 방식 control's 비활성 segment. It lasts for this run only
    /// and is written nowhere (as [`GuideState`]'s close): a start never
    /// begins with covering off. Every snapshot sent to the keeper carries
    /// it ([`App::pipeline_settings`]).
    covering: Covering,
    /// Told every settings snapshot the app sends to the keeper: only the
    /// window's tests set it, to count the sends; `None` otherwise.
    told_settings: Option<Box<dyn Fn(crate::pipeline::Settings)>>,
    /// The guide's sentence in the preview's strip; done until [`run`]
    /// gives it what the settings file says.
    guide: GuideState,
    /// The user closed the sentence that this copy cannot update itself
    /// ([`App::cannot_update_here`]): for this run only, written nowhere,
    /// since a stored "never again" would hide an update that still cannot
    /// happen. The Version screen's line is not affected.
    cannot_update_closed: bool,
    pictures: EmojiPictures,
    /// The picker's thumbnails, made one per picker pass.
    thumbs: BackgroundThumbs,
    /// `Some` exactly when a tray was built; closing then hides.
    tray: Option<TrayState>,
    /// What [`Keeper::allow_reader_starts`] was last told; `None` before
    /// the first pass.
    reader_starts_sent: Option<bool>,
    /// What [`Keeper::set_tray_present`] was last told; `None` before the
    /// first pass.
    tray_present_sent: Option<bool>,
    /// [`Parts::backgrounds`]; `None` until [`run`] gives the parts'.
    backgrounds: Option<Backgrounds>,
    /// The id of the picture the covers can draw: the stored one at start
    /// when [`Parts::whole_frame_picture`], then each picked picture once
    /// it is installed. The settings sent name it, never a picture still
    /// being prepared.
    ready: Option<NonZeroU8>,
    /// The thread that prepares picked pictures, started at the first pick.
    picks: Option<PickWorker>,
    /// What that thread decodes with; [`artwork::decode_for_pick`] unless a
    /// test replaces it before the first pick.
    decode: Decode,
    /// How that thread is started; [`spawn_pick_thread`] unless a test
    /// replaces it before the first pick.
    spawn: Spawn,
    /// Called by that thread after each result; [`run`] gives it the
    /// window's wake, a no-op until then. Also the wake of the own
    /// picture's panel answer and reading results.
    pick_wake: Wake,
    /// The slot of the user's own picture: [`Parts::own`], or an empty one
    /// of the window's own.
    own: OwnCovers,
    /// [`Desktop::pick_picture`].
    pick_picture: PickPicture,
    /// How a picked file is read ([`own::read_own`] unless a test scripts
    /// it).
    read_own: own::ReadOwn,
    /// The number of the newest act on the own picture's row: a pick, a
    /// remove or a tile choice bumps it under its lock, and a read lands
    /// only while its number is still the newest ([`own::land`]).
    own_newest: Arc<Mutex<u64>>,
    /// The reading threads' results, and the sender each one is given.
    own_results: (mpsc::Sender<own::Landed>, mpsc::Receiver<own::Landed>),
    /// The open panel's answers, and the sender each panel is given.
    panel_answers: (
        mpsc::Sender<Option<PathBuf>>,
        mpsc::Receiver<Option<PathBuf>>,
    ),
    /// A panel is open: until its answer arrives a press asks nothing.
    panel_open: bool,
    /// The add link was pressed in this pass: the panel is asked at the
    /// pass's end ([`App::ask_panel`]), where the window is at hand.
    panel_wanted: bool,
    /// The note of the user's last act on the row ([`OwnNote::Refused`] or
    /// [`OwnNote::NotRemoved`]); cleared by the next pick's path, a
    /// remove, a tile choice or a change of style.
    own_answer: Option<OwnNote>,
    /// [`Parts::has_segmenter`]; `false` until [`run`] gives it, so an app
    /// nobody told about the model refuses the background effects.
    has_segmenter: bool,
    /// The user closed the window to the tray, or a start with no window
    /// hid it ([`App::start_unseen`]). Only the tray's Open, the quit
    /// question, on macOS and Windows opening Garim again while it runs
    /// ([`App::drain_opened_again`]), or for a start with no window the
    /// restart rule ([`App::show_unasked`]) shows it again. winit 0.30 reports no
    /// Dock reopen on macOS (ui-spec 4.3), so Garim takes the system's
    /// reopen event itself ([`platform::on_reopen`]).
    hidden: bool,
    /// A quit is going ahead (the tray's Quit, or a close that went ahead):
    /// the close request it causes must not hide, and nothing shows the
    /// window again.
    quitting: bool,
    /// How long `on_exit` waits for the loop to stop: [`EXIT_WAIT`].
    exit_wait: Duration,
    /// Whether a drawn `ui` ran since the last `logic`; when not, `logic`
    /// tells the tray, so a pass without `ui` never leaves it behind.
    ui_ran: bool,
    /// The quit question, while it is open.
    quit_question: Option<QuitQuestion>,
    /// The window's level was last asked to be above other windows: true
    /// from the raise for a quit question until the fall. The level is
    /// asked again only when what is wanted differs from this.
    raised: bool,
    /// The confirmation before 그대로 보여주기, on Settings only; never open
    /// together with `quit_question`.
    confirm: Option<Confirm>,
    /// The confirmation closed by its own buttons, Escape or the backdrop:
    /// the next Settings pass gives its group the focus back.
    refocus_face_lost: bool,
    /// What the window shows; changed only by [`App::set_screen`]. Hiding
    /// keeps it.
    screen: Screen,
    /// Back from the picker, or from an information screen opened and left
    /// without the pointer: the control that opened it takes the keyboard
    /// focus in the first pass that would draw its screen, and the wish is
    /// dropped by that pass whether or not the control was drawn. Cleared
    /// on any screen change and on hiding.
    return_wish: Option<ReturnWish>,
    /// How each level of screens was opened, true when without the pointer
    /// (Enter, Space or an assistive client's click): index 0, an
    /// information screen from Settings' row; index 1, the licence's full
    /// text from 오픈소스 라이선스' link. [`App::set_screen`] always clears
    /// index 1 (the caller that opens the text sets it afterwards) and
    /// keeps index 0 only for a move between 오픈소스 라이선스 and the full
    /// text; [`App::go_back`] reads the level it leaves; hiding clears
    /// both. So the tray's Help or a hidden window leaves no return.
    opened_by_keyboard: [bool; 2],
    /// The input time (egui's `InputState::time`) until which a pointer
    /// press on an information screen's body does nothing, set when the
    /// screen is opened by the pointer ([`POINTER_GUARD`]). Cleared on any
    /// screen change and on hiding.
    guard_until: Option<f64>,
    /// A primary press that began before [`App::guard_until`] is down: its
    /// release acts on nothing. Cleared by the primary release, and with the
    /// guard's end on any screen change and on hiding: egui itself never
    /// turns a press held across a screen change into a click (it drops its
    /// click candidate once the pressed widget is gone from a pass), and a
    /// mark kept longer would only drop a later, wanted click.
    guarded_press: bool,
    /// The link that holds a focus this App gave it after a return made
    /// with the pointer: its ring is not drawn until that link loses the
    /// focus or a key is pressed ([`App::restore_ring`]). Cleared on any
    /// screen change and on hiding.
    ring_withheld: Option<Id>,
    /// The screen left [`Screen::Main`] and the window's demand has not
    /// been ended since: the next drawn pass of a sub-screen ends it.
    left_main: bool,
    /// The screen changed to the picker and no pass has drawn it since:
    /// that pass puts the chosen picture in view.
    picker_opening: bool,
    /// The widget that had the keyboard focus at the end of the last drawn
    /// pass; Escape goes back only when it is `None`.
    focused_at_end: Option<Id>,
    /// The keeper's list of cameras as last read.
    cameras: Cameras,
    /// 카메라 선택 opened Settings: the camera select's field takes the
    /// keyboard focus once a pass has drawn it. Cleared on leaving Settings and on
    /// hiding.
    focus_camera_group: bool,
    /// The example's start on the open language list or on the language
    /// group ([`StartScreen::LanguageList`], [`StartScreen::LanguageRow`]),
    /// still to be carried out over the next drawn passes of Settings.
    /// Cleared on leaving Settings and on hiding.
    list_wish: Option<ListWish>,
    /// The last facts said a start failed: a list is asked on the edge
    /// into a failed start, while none was made.
    start_failed_seen: bool,
    /// The warning that the camera's end has not returned was given for
    /// the end now overdue; cleared by a pass that reads no end awaited or
    /// an end only awaited (a new stop).
    end_overdue_logged: bool,
    /// The platform's lock watch ([`platform::watch_lock`]), held only so
    /// that it runs for the app's life: dropping it at quit stops it
    /// without waiting. `None` off Windows, in tests, and when its thread
    /// could not be started. It must stay declared after `keeper`: fields
    /// drop in declaration order, so the keeper's drop sets quit before the
    /// watch's last "not locked" can arrive; reversed, that unlock could
    /// reach a live keeper.
    lock_watch: Option<LockWatch>,
    /// One notice each time the user opened Garim again while it runs,
    /// sent by the hook's callback. Without a hook (other systems, tests
    /// that give none) its sender is already gone and it yields nothing.
    opened_again: mpsc::Receiver<()>,
    /// The platform's reopen hook ([`platform::on_reopen`]), held so that
    /// it stays wired for the app's life; dropping it unwires it. `None`
    /// on Linux, in tests, and when the hook could not be made.
    reopen_hook: Option<ReopenHook>,
    /// [`Parts::access`]; granted until [`run`] gives the parts'.
    access: CameraAccess,
    /// The status as last read ([`App::read_access`]); `None` before the
    /// first pass.
    access_now: Option<Access>,
    /// Set by the access's wake, from any thread, when the system has
    /// answered; the next pass reads the status again.
    access_woken: Arc<AtomicBool>,
    /// The last drawn main-screen pass drew the setup step.
    setup_shown: bool,
    /// [`Parts::driver`]; not applicable until [`run`] gives the parts'.
    driver: DriverSetupSeam,
    /// The driver's facts as read at the start of this pass's `logic`
    /// ([`App::read_driver`]), kept for the pass so `logic` and `ui` agree.
    driver_now: DriverFacts,
    /// The previous pass showed a setup kind (a Garim Camera screen,
    /// checking or the camera access step):
    /// [`view_model::setup_step`]'s `after_step`.
    after_step: bool,
    /// Since when the driver's facts have been unsettled
    /// ([`view_model::driver_unsettled`]), counted only while the camera
    /// system may open, and again from the pass that enters or leaves
    /// `Finding`; `None` while they are settled or the gate is held.
    unsettled_since: Option<Instant>,
    /// They have been unsettled for longer than [`UNSETTLED_LIMIT`] (for
    /// `Finding`, [`FINDING_LIMIT`]); stays set until they settle, the gate
    /// is held, or the state enters or leaves `Finding`.
    unsettled_long: bool,
    /// Since when the main screen has shown a setup frame under a held
    /// gate with the window not hidden: the start of the current
    /// [`REREAD_EVERY`] ([`App::reread_under_a_held_gate`]).
    reread_since: Option<Instant>,
    /// The last drawn main-screen pass drew the checking frame or the Garim
    /// Camera step.
    driver_shown: bool,
    /// The window's focus as this pass's `logic` read it (`None`: the
    /// system cannot tell).
    focused_now: Option<bool>,
    /// Where the user is on the way through the system's camera settings
    /// that the permission panel's button opened.
    settings_trip: SettingsTrip,
    /// Some pass since the last drawn pass of checking or the Garim Camera
    /// step read the
    /// window without focus, or could not tell: a drawn pass of those that
    /// reads it focused has regained it.
    focus_lost: bool,
    /// When Install or Try again asked the system to install Garim Camera:
    /// the switch's pane in System Settings is opened once the Garim Camera
    /// step shows
    /// that approval is awaited, within [`OPEN_AFTER_REQUEST_LIMIT`] of it
    /// (ui-spec 4.1).
    open_after_request: Option<Instant>,
    /// System Settings' layout on this system, read once.
    layout: SettingsLayout,
    /// [`Parts::updates`]; unavailable until [`run`] gives the parts'.
    updates: UpdateSeam,
    /// The key of the result the visit to 버전 began with (read in the
    /// visit's first drawn pass of 버전); `None` while 버전 is not being
    /// visited. A result with this key is not announced; any other is.
    /// Cleared when 버전 is left and when the window is hidden; a dialog
    /// over 버전 does not clear it, as 버전 stays drawn under it.
    update_at_entry: Option<ResultKey>,
    /// How many presses of 지금 확인 the window has handled. The result
    /// line's node carries it, so the same result after another press is a
    /// new node, which screen readers announce again.
    update_presses: u64,
    /// What 버전 shows of a newer version's install ([`App::set_install_shown`]).
    install_shown: InstallShown,
    /// How many times [`App::install_shown`] changed: a state that comes
    /// back is a new line, announced again.
    install_changes: u64,
    /// The Windows install's sentence in place of the state's own line
    /// ([`setup::shown`]); `None` elsewhere. A change of it alone counts
    /// in [`App::install_changes`].
    setup_line: Option<SetupLine>,
    /// What the Windows installer said became of the update
    /// ([`Parts::outcome`]); said on 버전 until [`App::end_outcome`].
    outcome: Option<Token>,
    /// [`App::outcome`] was drawn at least once.
    outcome_seen: bool,
    /// The pressed install on Windows ([`setup`]): its phase and how the
    /// last start ended.
    windows_install: Setup,
    /// While a Setup was started and has not ended: its event, the
    /// thread's channels and its stop ([`install::SetupRun`]).
    setup_run: Option<install::SetupRun>,
    /// A press of 지금 설치 for the Windows machine, taken by the next
    /// [`App::pass_setup`].
    setup_pressed: bool,
    /// A release build (`!cfg!(debug_assertions)`), set by [`run`]; a
    /// development build is never installed over.
    release: bool,
    /// This copy runs from where the installer puts it
    /// (`platform::installed_place`), set by [`run`].
    in_place: bool,
    /// What the Windows install runs through; tests replace each part.
    setup_seam: install::SetupSeam,
    /// A Windows download that waits for a sweep of the update directory
    /// before it starts ([`App::pass_download_sweep`]).
    download_sweep: install::DownloadSweep,
    /// The version last stored as tried (`settings::load_update_tried`),
    /// read at start and after each store ([`App::reload_tried`]);
    /// unreadable with no settings path and off Windows.
    tried: settings::Tried,
    /// A version whose store, or its read-back, failed at Garim's own start
    /// or at a skip in this run: it is not downloaded or started by itself
    /// again in this run. Never written.
    unattended_refused: Option<crate::updater::Version>,
    /// The window went from hidden to shown since the last
    /// [`App::pass_setup`] took it ([`App::set_hidden`]); a run whose
    /// window starts shown begins with it set.
    showing_began: bool,
    /// The window went from shown to hidden since the last
    /// [`App::pass_setup`] took it.
    showing_ended: bool,
    /// The keeper's pass lease, the same [`run`] gives the keeper's
    /// `Timing`: the longest gap between two drawings of the notice row
    /// that still counts as drawn time.
    pass_lease: Duration,
    /// What the last `ui` that drew the main screen measured of the
    /// preview; `None` when the last `ui` drew another screen.
    main_seen: Option<MainSeen>,
    /// The gap the last `ui` counts for the notice row it drew, taken by the
    /// next [`App::pass_setup`]; `None` when no `ui` drew the row since.
    notice_drawn: Option<Duration>,
    /// When a `ui` last drew the notice row; `None` once one did not.
    notice_drawn_at: Option<Instant>,
    /// The notice row's "Skip this version" was pressed, taken by the next
    /// [`App::pass_setup`].
    setup_skip: bool,
    /// How many presses of 지금 설치 the window has handled.
    install_presses: u64,
    /// The install key of the visit's first drawn pass of 버전, kept
    /// beside [`App::update_at_entry`] and cleared at the same places; a
    /// state's line with this key is not announced, any other is.
    install_at_entry: Option<InstallKey>,
    /// This logic pass's one read of the check's state, count and find
    /// ([`App::read_updates`]); the schedule, the row and the install state
    /// all use it.
    seen: (UpdateState, u64, Option<Found>),
    /// This logic pass's one read of the check at start's verdict.
    verdict_seen: SelfVerdict,
    /// This logic pass's read of [`UpdateSeam::unasked_fixed`], beside the
    /// verdict: `None` when the verdict decides the unasked check.
    unasked_seen: Option<bool>,
    /// The install state is computed from the checks on every logic pass
    /// ([`App::pass_install`]); set by [`run`] when the parts plant none.
    install_follows: bool,
    /// Which machine this is for the update, fixed in [`App::new`].
    host: Host,
    /// Where this copy is installed, read once per run.
    place: PlaceRead,
    /// How the place is read; [`platform::place_of_this_copy`] unless a
    /// test replaces it.
    read_place: ReadPlace,
    /// How the place's thread is started; [`spawn_place_thread`] unless a
    /// test replaces it.
    place_spawn: Spawn,
    /// The found version whose missing file was last logged, so each is
    /// logged once.
    no_file_logged: Option<crate::updater::Version>,
    /// This start's sweep of the update directory, read on every pass.
    sweep: SweepHandle,
    /// This run was started for a camera reader and the user has not caused
    /// its window to be shown. While it holds the window is never shown by
    /// itself, no update is asked about or fetched, the update directory is
    /// not swept, no restart is fired, and the run ends itself when it has
    /// had nothing to do for [`camera_start::CAMERA_IDLE`]. Cleared for good
    /// by the first show the user causes ([`App::open_camera_start`]).
    unopened_camera_start: bool,
    /// The idle clock of [`App::unopened_camera_start`].
    camera_idle: CameraIdle,
    /// The keeper's count of finished turns as read at the last pass that
    /// reached the idle clock; 0 before any. Never taken from the keeper
    /// at the start: a pass before the keeper's first turn must read as
    /// stale.
    camera_turns: u64,
    /// The sweep of the update directory that the first show of a run
    /// started for a camera reader takes ([`Parts::clear_leftovers`]).
    clear_leftovers: fn() -> SweepHandle,
    /// The picture of the window a development tool asked for
    /// ([`Parts::shot`]); [`ShotState::None`] until [`run`] gives it.
    shot: ShotState,
    /// The run's download of the found version's file.
    download: Download,
    /// A download was stopped in this run with no verdict taken: nothing is
    /// offered for the rest of the run.
    download_stopped: bool,
    /// The files refused in this run, by version, name, size and hash.
    refused: Vec<UpdateFile>,
    /// How a download's thread is started and what it uses.
    download_seam: DownloadSeam,
    /// The install of this run, pressed or unattended ([`install`]).
    installing: install::Installing,
    /// What the install runs through.
    install_seam: install::InstallSeam,
    /// The toolkit's visibility report as this pass's `logic` read it.
    reported_now: Option<bool>,
    /// The instant this pass's `logic` was given; `None` before the first.
    /// For what a press in a drawn pass does, which has no `now` of its own.
    now_of_pass: Option<Instant>,
    /// The schedule's rule said the machine slept since the last pass;
    /// set before `logic` runs and taken by it.
    woke_now: bool,
    /// This pass's one measure of the gaps, for the idle count; set before
    /// `logic` runs and taken by it, so a pass that measured nothing
    /// counts nothing.
    gaps_now: Gaps,
    /// When 버전 last asked the driver for a new read of the extension;
    /// `None` while it is not watching ([`App::reread_on_version`]).
    version_reread: Option<Instant>,
    /// When the automatic update check is due (ADR-0029, section 6): one
    /// for the run, made by [`App::take_updates`] only where the system
    /// offers the check and the seam can check at all; `None` elsewhere.
    schedule: Option<CheckSchedule>,
    /// Both clocks as the last logic pass read them; `None` before the
    /// first.
    clocks: Option<(Instant, SystemTime)>,
    /// The seam's count of checks ended as the last logic pass read it.
    finished_seen: u64,
    /// A check ended since the pass before this one: set only by
    /// [`App::read_updates`], so the automatic download and the schedule
    /// read the same answer in one pass.
    check_ended: bool,
    /// One automatic download is owed (ADR-0029, the unattended update):
    /// a check ended with a newer version for this system while the
    /// setting was on, and nothing has used it up yet. A second end before
    /// it is used still owes one.
    download_owed: bool,
    /// Where in its window the next check falls, drawn afresh each time a
    /// check is taken ([`day_fraction`]; the tests give their own).
    fraction: Box<dyn FnMut() -> f64>,
    /// [`Parts::restart`]; [`RestartSeam::never`] until [`run`] gives the
    /// parts'.
    restart_seam: RestartSeam,
    /// This process's one attempt to restart itself.
    attempt: Attempt,
    /// When the launch's answer stops being waited for; `Some` while
    /// launching.
    launch_deadline: Option<Instant>,
    /// Since when, in the restart state with no attempt made, the keeper
    /// has not been idle; cleared by an idle keeper, by leaving the state
    /// and by a change of the attempt.
    hold_since: Option<Instant>,
    /// The window had the focus when the restart fired: the successor
    /// takes the front, and a failure focuses this window again.
    was_active: bool,
    /// This pass's restart rule ([`view_model::restart`]), read by
    /// [`App::setup`].
    restart: Restart,
    /// What is in front, read once per pass, and only in the restart state
    /// with no attempt made.
    frontmost_now: Frontmost,
    /// The previous pass was in the restart state.
    in_restart_state: bool,
    /// A main-view pass renewed the window's demand for a loop since the
    /// restart last ended it.
    window_asked: bool,
    /// This pass ended that demand: the restart holds for it.
    demand_just_ended: bool,
    /// No reader may start a loop: from the first pass of the restart
    /// state and while launching ([`App::block_reader_starts`]).
    blocks_reader_starts: bool,
    /// Told every change of [`Keeper::allow_reader_starts`] the app makes:
    /// only the window's tests set it, to put those changes in order with
    /// the restart's calls; `None` otherwise.
    told_reader_starts: Option<Box<dyn Fn(bool)>>,
    /// Which update start this process is, from the restart marker; `None`
    /// for every other start.
    update_start: Option<UpdateStart>,
    /// The window has been shown in this process: at start for every start
    /// that opens shown, then by [`App::show_window`], the way back after a
    /// failed launch and [`App::show_unasked`]. Cleared only by the hide
    /// decision at start ([`App::start_unseen`]): once shown, an update
    /// start is an ordinary one (ADR-0029).
    ever_shown: bool,
    /// This process is the successor of an unattended update start whose
    /// window was never shown (the marker's `back-silent`): it shows its
    /// window when the restart rule has something to tell. Set from
    /// [`Parts::silent_successor`] in [`run`].
    silent_successor: bool,
    /// The hold of readers' starts after an update ([`App::pass_reader_hold`]).
    reader_hold: ReaderHold,
    /// The hold's bound, [`READER_HOLD_BOUND`]; the window's tests assign
    /// another. `None`: no hold.
    reader_hold_bound: Option<Duration>,
    /// Since when the setup step has been a waiting frame (checking or
    /// finding), set on the first such pass, drawn or not; kept through a
    /// flip between the two and a change of sentence; `None` on a pass
    /// with any other step ([`App::track_waiting`]).
    waiting_since: Option<Instant>,
    /// The name of the setup frame last logged ([`frame_name`]); `None`
    /// before the first.
    frame_logged: Option<&'static str>,
    /// The first step of the still-missing screen was drawn; cleared with
    /// [`App::seen_off`].
    step_one_drawn: bool,
    /// After the first step of the still-missing screen was drawn, a read
    /// of the driver found the extension switched off: that screen is at
    /// its second step ([`still_missing_step`]). Cleared by a read that
    /// finds Garim Camera listed ([`App::note_switch_off`]); a hidden
    /// window and the other screens keep it.
    seen_off: bool,
    /// The one warning that a restarted Garim still does not list Garim
    /// Camera was logged in this process ([`App::log_frame`]).
    still_missing_logged: bool,
}

/// What a `ui` that drew the main screen measured of its preview, for the
/// Setup machine's rows of the next logic pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MainSeen {
    /// The preview showed no panel of its own.
    place_free: bool,
    /// The notice row had room between the badge and the strip.
    room: bool,
}

/// The keeper's list of cameras as the window last read it, and the
/// [`LoopView::cameras_listed`](crate::keeper::LoopView::cameras_listed)
/// count it was read at. No `Debug`: the list holds ids and names.
#[derive(Default)]
struct Cameras {
    list: Option<Arc<CameraList>>,
    seen: u64,
    /// The listing count when the camera system could first open; `None`
    /// before then. A listing made while it was held back lists none of
    /// the system's cameras, and a chosen camera would read "not
    /// connected" from it, so only one made since counts.
    listed_at_open: Option<u64>,
}

impl Cameras {
    /// Reads the keeper's list when `listed` says a new one was made since
    /// the last read: once per listing, not once per pass (a short lock).
    fn refresh(&mut self, keeper: &Keeper, listed: u64) {
        if listed != self.seen {
            self.list = keeper.cameras();
            self.seen = listed;
        }
    }

    /// The camera system may open from now on, `listed` listings in: the
    /// list read so far is dropped, and only a later listing is read.
    fn open_at(&mut self, listed: u64) {
        self.listed_at_open = Some(listed);
        self.list = None;
        self.seen = listed;
    }

    /// Whether a listing was made since the camera system could open, by
    /// the count `listed`.
    fn listed_since_open(&self, listed: u64) -> bool {
        self.listed_at_open.is_some_and(|at| listed > at)
    }

    /// Whether Settings shows its camera group for `stored`
    /// ([`view_model::camera_group`]): never before the camera system
    /// could open (nothing can be chosen before it may start).
    fn group_shown(&self, stored: &CameraChoice) -> bool {
        self.listed_at_open.is_some()
            && view_model::camera_group(
                self.list.as_deref(),
                self.listed_since_open(self.seen),
                stored,
            )
    }
}

impl App {
    fn new(
        keeper: Keeper,
        strings: Strings,
        language: StartLanguage,
        desktop: Desktop,
        tray: Option<TrayState>,
        saved: Saved,
        whole_frame_picture: bool,
    ) -> App {
        let Desktop {
            system,
            open,
            pick_picture,
        } = desktop;
        let mut preview = Preview::new();
        preview.set_background_sent(view_model::no_matte_output(
            saved.user.background,
            whole_frame_picture,
        ));
        let ready = whole_frame_picture.then(|| saved.user.background_picture.id());
        let host = host_for(system, platform::ARCH, platform::update_offered(system));
        App {
            keeper,
            preview,
            strings,
            language,
            system,
            open,
            animate_window: Box::new(|_| {}),
            window_opaque: Box::new(|_| 0),
            cleared: false,
            saved,
            covering: Covering::On,
            told_settings: None,
            guide: GuideState::from(settings::Guide::Done),
            cannot_update_closed: false,
            pictures: EmojiPictures::new(),
            thumbs: BackgroundThumbs::new(),
            tray,
            reader_starts_sent: None,
            tray_present_sent: None,
            backgrounds: None,
            ready,
            picks: None,
            decode: Arc::new(artwork::decode_for_pick),
            spawn: spawn_pick_thread,
            pick_wake: Arc::new(|| {}),
            own: OwnCovers::default(),
            pick_picture,
            read_own: Arc::new(own::read_own),
            own_newest: Arc::default(),
            own_results: mpsc::channel(),
            panel_answers: mpsc::channel(),
            panel_open: false,
            panel_wanted: false,
            own_answer: None,
            has_segmenter: false,
            hidden: false,
            quitting: false,
            exit_wait: EXIT_WAIT,
            ui_ran: false,
            quit_question: None,
            raised: false,
            confirm: None,
            refocus_face_lost: false,
            screen: Screen::Main,
            return_wish: None,
            opened_by_keyboard: [false; 2],
            guard_until: None,
            guarded_press: false,
            ring_withheld: None,
            left_main: false,
            picker_opening: false,
            focused_at_end: None,
            cameras: Cameras::default(),
            focus_camera_group: false,
            list_wish: None,
            start_failed_seen: false,
            end_overdue_logged: false,
            lock_watch: None,
            opened_again: mpsc::channel().1,
            reopen_hook: None,
            access: CameraAccess::granted(),
            access_now: None,
            access_woken: Arc::default(),
            setup_shown: false,
            driver: DriverSetupSeam::not_applicable(),
            driver_now: DriverFacts::NOT_APPLICABLE,
            after_step: false,
            unsettled_since: None,
            unsettled_long: false,
            reread_since: None,
            driver_shown: false,
            focused_now: None,
            settings_trip: SettingsTrip::Idle,
            focus_lost: false,
            open_after_request: None,
            layout: platform::settings_layout(),
            updates: UpdateSeam::unavailable(),
            update_at_entry: None,
            update_presses: 0,
            install_shown: InstallShown::Nothing,
            install_changes: 0,
            setup_line: None,
            outcome: None,
            outcome_seen: false,
            windows_install: Setup::default(),
            setup_run: None,
            setup_pressed: false,
            release: false,
            in_place: false,
            setup_seam: install::SetupSeam::product(),
            download_sweep: install::DownloadSweep::None,
            tried: settings::Tried::Unreadable,
            unattended_refused: None,
            // The window starts shown (`hidden` false): that is a showing.
            showing_began: true,
            showing_ended: false,
            pass_lease: crate::keeper::PASS_LEASE,
            main_seen: None,
            notice_drawn: None,
            notice_drawn_at: None,
            setup_skip: false,
            install_presses: 0,
            install_at_entry: None,
            seen: (UpdateState::Unavailable, 0, None),
            verdict_seen: SelfVerdict::Pending,
            unasked_seen: None,
            install_follows: false,
            host,
            place: PlaceRead::NotAsked,
            read_place: Arc::new(platform::place_of_this_copy),
            place_spawn: spawn_place_thread,
            no_file_logged: None,
            sweep: SweepHandle::none(),
            unopened_camera_start: false,
            camera_idle: CameraIdle::default(),
            camera_turns: 0,
            clear_leftovers: SweepHandle::none,
            shot: ShotState::None,
            download: Download::None,
            download_stopped: false,
            refused: Vec::new(),
            download_seam: DownloadSeam::product(),
            installing: install::Installing::new(),
            install_seam: install::InstallSeam::product(),
            reported_now: None,
            now_of_pass: None,
            woke_now: false,
            gaps_now: NO_GAPS,
            version_reread: None,
            schedule: None,
            clocks: None,
            finished_seen: 0,
            check_ended: false,
            download_owed: false,
            fraction: Box::new(day_fraction),
            restart_seam: RestartSeam::never(),
            attempt: Attempt::None,
            launch_deadline: None,
            hold_since: None,
            was_active: false,
            restart: Restart::No,
            frontmost_now: Frontmost::Unknown,
            in_restart_state: false,
            window_asked: false,
            demand_just_ended: false,
            blocks_reader_starts: false,
            told_reader_starts: None,
            update_start: None,
            ever_shown: true,
            silent_successor: false,
            reader_hold: ReaderHold::Off,
            reader_hold_bound: READER_HOLD_BOUND,
            waiting_since: None,
            frame_logged: None,
            step_one_drawn: false,
            seen_off: false,
            still_missing_logged: false,
        }
    }

    /// Gives the access its wake, once: it marks that the system answered
    /// and calls `repaint`, so the next pass reads the status again. It runs
    /// on the capture's answer thread and does nothing else.
    fn set_access_wake(&mut self, repaint: Box<dyn Fn() + Send + Sync>) {
        let woken = Arc::clone(&self.access_woken);
        (self.access.set_wake)(Arc::new(move || {
            woken.store(true, Ordering::SeqCst);
            repaint();
        }));
    }

    /// Installs `updates`, gives it `wake`, and makes the run's one
    /// schedule: only where the system offers the automatic check and the
    /// seam's first state is not [`UpdateState::Unavailable`] (a seam
    /// without keys never leaves that state, so nothing would ever be
    /// asked). The checks already ended are counted as seen.
    fn take_updates(&mut self, updates: UpdateSeam, wake: Wake) {
        (updates.set_wake)(wake);
        self.seen = (updates.snapshot)();
        self.verdict_seen = (updates.verdict)();
        self.unasked_seen = (updates.unasked_fixed)();
        self.finished_seen = self.seen.1;
        self.schedule = self.check_schedule_now();
        self.updates = updates;
    }

    /// The run's one schedule as made now: only where the system offers the
    /// automatic check and the check's last read state is not
    /// [`UpdateState::Unavailable`]; none while a run started for a camera
    /// reader has not been opened, so no check goes out from a Garim
    /// nobody opened ([`App::open_camera_start`] makes it then).
    fn check_schedule_now(&self) -> Option<CheckSchedule> {
        let checks = self.seen.0 != UpdateState::Unavailable;
        (platform::auto_update(self.system) && checks && !self.unopened_camera_start)
            .then(CheckSchedule::new)
    }

    /// The user caused the window to be shown: a run started for a camera
    /// reader is an ordinary one from here on. Camera access may be asked
    /// at a loop start again; the update directory is swept now, before
    /// the update's first act; the first check is due as at a start.
    fn open_camera_start(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.unopened_camera_start) {
            return;
        }
        (self.access.allow_asking_at_start)();
        self.camera_idle = CameraIdle::default();
        self.take_sweep((self.clear_leftovers)(), Arc::from(waker(ctx)));
        self.schedule = self.check_schedule_now();
        tracing::info!(
            "a start by a camera reader: its window was opened; an ordinary run from here"
        );
    }

    /// Whether a run started for a camera reader has something to do: its
    /// window is not hidden; a loop exists, starts or stops; a reader is
    /// counted that the keeper may start a loop for; or a quit is in hand.
    /// (No restart and no install can be in hand while the state holds.)
    fn camera_busy(&self, view: &keeper::LoopView) -> bool {
        !self.hidden
            || view.phase != keeper::Phase::Idle
            || (self.reader_starts_sent == Some(true) && keeper::reader_wants(view.readers))
            || self.quitting
    }

    /// Ends a run started for a camera reader that has had nothing to do
    /// for [`camera_start::CAMERA_IDLE`]; `gaps`: this pass's measured gaps.
    fn quit_if_camera_idle(&mut self, ctx: &egui::Context, gaps: Gaps) {
        if !self.unopened_camera_start {
            return;
        }
        // Read before the view: a turn that finishes between the two reads
        // then makes this pass look staler than it is, never fresher.
        let turns = self.keeper.turns_finished();
        // A keeper whose thread has ended finishes no more turns and what
        // it wrote is final, so the pass counts as fresh. In the product
        // that is a keeper that panicked with its phase at idle: one that
        // ended with a loop phase reads busy and does not end by this rule.
        let fresh = turns != self.camera_turns || self.keeper.thread_ended();
        self.camera_turns = turns;
        let busy = self.camera_busy(&self.keeper.view());
        if self
            .camera_idle
            .pass(busy, gaps, schedule::woke(gaps), fresh)
        {
            tracing::info!("a start by a camera reader had nothing to do; it ends");
            self.quit_now(ctx);
        }
    }

    /// Installs this start's sweep and gives it `wake`: its end changes what
    /// 버전 may offer, and the wake only asks for a pass.
    fn take_sweep(&mut self, sweep: SweepHandle, wake: Wake) {
        sweep.set_wake(wake);
        self.sweep = sweep;
    }

    /// This pass's one read of the check and of the verdict, which the
    /// schedule, the row, its note and the install state use: once per
    /// logic pass, at its top.
    fn read_updates(&mut self) {
        self.seen = (self.updates.snapshot)();
        self.verdict_seen = (self.updates.verdict)();
        self.unasked_seen = (self.updates.unasked_fixed)();
        self.check_ended = self.seen.1 != self.finished_seen;
        self.finished_seen = self.seen.1;
        if self.check_ended {
            self.owe_by_end();
        }
    }

    /// What a check's end does to the owed download. A failed end owes
    /// nothing and takes nothing away (the found version still stands);
    /// an end with nothing to fetch here clears it, so an older find's
    /// download is not left standing; a found file owes one, unless the
    /// setting is off or that version's download already runs.
    fn owe_by_end(&mut self) {
        match &self.seen.0 {
            UpdateState::Newer { .. } => {}
            UpdateState::UpToDate => {
                self.download_owed = false;
                return;
            }
            _ => return,
        }
        let Some(file) = self.seen.2.as_ref().and_then(update_file) else {
            self.download_owed = false;
            return;
        };
        let running = matches!(&self.download, Download::Running { file: running, .. }
            if running.version == file.version);
        self.download_owed = self.auto_on() && !running;
    }

    /// What 버전 shows of a found version's install (ADR-0029), from this
    /// pass's reads: (1) the place is asked for once, where updates are
    /// offered and the check at start has passed, so that it is known
    /// before a find; (2) the state is computed ([`App::show_install`]).
    fn pass_install(&mut self) {
        self.pass_place();
        self.show_install();
    }

    /// The state from this pass's reads and the run's download, with the
    /// install's own states laid over it ([`App::install_over_table`]), and
    /// a found version with no file for this Mac logged once, by kind.
    fn show_install(&mut self) {
        let line = if self.host == Host::WindowsOffered {
            self.windows_shown().line
        } else {
            None
        };
        if line != self.setup_line {
            self.setup_line = line;
            self.install_changes = self.install_changes.wrapping_add(1);
        }
        self.set_install_shown(self.install_state());
        self.log_missing_file();
    }

    /// The install row from this pass's reads: the one table the screen,
    /// the automatic download and the idle count all ask, so what is shown
    /// and what Garim does by itself agree. On Windows the Setup machine's
    /// own table ([`setup::shown`]).
    fn install_state(&self) -> InstallShown {
        if self.host == Host::WindowsOffered {
            return self.windows_shown().install;
        }
        self.install_over_table(state_shown(
            self.seen.2.as_ref(),
            self.host,
            &self.verdict_seen,
            self.place_read(),
            &self.run_of(),
        ))
    }

    /// What 버전 shows of the Windows install, from this pass's reads.
    fn windows_shown(&self) -> setup::Shown {
        let run = self.run_of();
        setup::shown(&setup::Facts {
            found: self.seen.2.as_ref(),
            in_place: self.in_place,
            release: self.release,
            run: &run,
            phase: self.windows_install.phase(),
            last: self.windows_install.last(),
            readers_now: self.setup_readers_now(),
            stored: &self.tried,
            refused: self.unattended_refused.as_ref(),
            auto_on: self.auto_on(),
        })
    }

    /// The count a press reads (`Rows::readers_now`): `Known` only when
    /// [`App::readers_known`] answers at this pass's clock, so a count
    /// copied longer ago than the watch's bound does not hold a press.
    /// Before the first pass, and where no bound is published (Linux),
    /// `Unknown`.
    fn setup_readers_now(&self) -> garim_vcam::ReaderCount {
        self.now_of_pass
            .and_then(|now| self.readers_known(now))
            .map_or(
                garim_vcam::ReaderCount::Unknown,
                garim_vcam::ReaderCount::Known,
            )
    }

    /// The count Setup's signal reads (`Rows::readers_last`): the keeper's
    /// last copy, whatever its age.
    fn setup_readers_last(&self) -> garim_vcam::ReaderCount {
        (self.install_seam.readers)(&self.keeper).0
    }

    /// The owed automatic download, started in the first pass in which the
    /// setting is on, nothing of an install is pending or current, no
    /// restart is launching, no download runs or rests ready, and the
    /// table offers the found version or shows its download failed in
    /// passing: the button a person would see and the download Garim
    /// starts agree. Starting uses the owed download up, whatever its end;
    /// it is never marked for the going-on, which belongs to a press. The
    /// setting turned off drops what is owed: only a later check's end
    /// owes again. A run the machine has spent fetches nothing, whatever
    /// failure the window recorded. On Windows the download waits for a
    /// sweep of the update directory, as a pressed one does
    /// ([`App::owe_windows_download`]).
    fn pass_auto_download(&mut self) {
        if !self.auto_on() {
            self.download_owed = false;
            self.download_sweep.drop_unpressed();
            return;
        }
        if !self.download_owed || !self.install_follows || self.windows_install.busy() {
            return;
        }
        let spent = self.installing.machine.as_ref().is_some_and(Install::spent);
        if spent || self.launching() || self.installing.current() {
            return;
        }
        if matches!(
            self.download,
            Download::Running { .. } | Download::Ready { .. }
        ) {
            return;
        }
        if !matches!(
            self.install_state(),
            InstallShown::Offered(_) | InstallShown::FetchFailed(InstallRetry::Again, _)
        ) {
            return;
        }
        if self.host == Host::WindowsOffered {
            return self.owe_windows_download();
        }
        self.download_owed = false;
        if self.start_download() {
            tracing::info!("the update's download was started by Garim");
        }
    }

    /// Garim's own download on Windows, once every guard above held: a
    /// pending sweep, pressed or not, is never replaced (it is tried again
    /// next pass); a found version already tried, or one whose tried state
    /// cannot be read, uses the owed download up and starts nothing; else
    /// an unpressed download waits for its sweep
    /// ([`App::pass_download_sweep`]).
    fn owe_windows_download(&mut self) {
        // The handle's own answer: a copy that may not check unasked does
        // not download unasked either, and owes nothing.
        if !self.unasked_allowed() {
            self.download_owed = false;
            return;
        }
        if !matches!(self.download_sweep, install::DownloadSweep::None) {
            return;
        }
        self.download_owed = false;
        let tried = self.seen.2.as_ref().map_or(TriedThis::Unreadable, |found| {
            self.tried_this(&found.version)
        });
        if tried != TriedThis::No {
            tracing::debug!("the update's download was not started by Garim: tried");
            return;
        }
        self.download_sweep = install::DownloadSweep::AwaitStart { pressed: false };
    }

    /// Whether `version` counts as tried for Garim's own download and
    /// start ([`setup::tried_this`]).
    fn tried_this(&self, version: &crate::updater::Version) -> TriedThis {
        setup::tried_this(&self.tried, version, self.unattended_refused.as_ref())
    }

    /// Reads the stored tried version again (at start and after each
    /// store): on Windows from the settings file, through the seam; with no
    /// settings path, and on every other system, unreadable (nothing is
    /// read there).
    pub(super) fn reload_tried(&mut self) {
        self.tried = match &self.saved.path {
            Some(path) if self.host == Host::WindowsOffered => (self.setup_seam.load_tried)(path),
            _ => settings::Tried::Unreadable,
        };
    }

    /// The place, once read.
    fn place_read(&self) -> Option<&Place> {
        match &self.place {
            PlaceRead::Read(place) => Some(place),
            PlaceRead::NotAsked | PlaceRead::Reading(_) | PlaceRead::Unread => None,
        }
    }

    /// Whether this copy cannot update itself because of where it runs: the
    /// place was read and it is not `/Applications/Garim.app`. The place is
    /// read only on a Mac offered the update whose check at start passed, so
    /// a bare executable, an unsigned build, an Intel Mac and every other
    /// system never say so. Every install passes the same place rule, so
    /// the sentence is true whatever else holds.
    fn cannot_update_here(&self) -> bool {
        self.place_read()
            .is_some_and(|place| !place.runs_from_applications())
    }

    /// What of this run decides the install rows: the extension as this
    /// pass read it, the sweep, the download, a stop, and whether the found
    /// file was refused.
    fn run_of(&self) -> RunFacts<'_> {
        let fetched = match &self.download {
            Download::None => Fetched::None,
            Download::Running { file, .. } => Fetched::Running(&file.version),
            Download::Ready { file, .. } => Fetched::Ready(&file.version),
            Download::FailedPassing { file } => Fetched::FailedPassing(&file.version),
        };
        let found_refused = self
            .seen
            .2
            .as_ref()
            .and_then(update_file)
            .is_some_and(|file| self.refused.contains(&file));
        RunFacts {
            extension: view_model::extension(self.driver_now),
            sweep: self.sweep.read(),
            fetched,
            stopped: self.download_stopped,
            found_refused,
        }
    }

    /// Takes a running download's verdict when it came. Never blocks.
    /// Whether one was settled in this pass, and whether it left a ready
    /// file.
    fn pass_download(&mut self) -> Option<bool> {
        let Download::Running { verdict, .. } = &self.download else {
            return None;
        };
        let taken = match verdict.try_recv() {
            Ok(verdict) => Some(verdict),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        if let Download::Running { file, .. } =
            std::mem::replace(&mut self.download, Download::None)
        {
            self.settle_download(file, taken);
        }
        Some(matches!(self.download, Download::Ready { .. }))
    }

    /// A verdict, or none from a thread that ended without one.
    fn settle_download(&mut self, file: UpdateFile, verdict: Option<DownloadVerdict>) {
        match verdict {
            Some(Ok(path)) => self.download = Download::Ready { file, path },
            Some(Err(error)) => self.fail_download(file, Some(error)),
            None => self.fail_download(file, None),
        }
    }

    /// One line by the error's kind (no path, no address); a refused file
    /// is not fetched again in this run, every other failure may be
    /// pressed again (a `Stopped` the window did not ask for among them).
    fn fail_download(&mut self, file: UpdateFile, error: Option<DownloadError>) {
        match error {
            Some(error) => tracing::warn!(kind = ?error, "the update's download failed"),
            None => tracing::warn!("the update's download ended without a verdict"),
        }
        if error.is_some_and(|error| error.refuses_file()) {
            self.refused.push(file);
            self.download = Download::None;
        } else {
            self.download = Download::FailedPassing { file };
        }
    }

    /// Starts the found version's download on a thread of its own; whether
    /// one was started. Not while a restart is launching (the lock is
    /// released or being released, and the update directory may be a
    /// successor's), and never over a running download: a press and
    /// Garim's own start in one pass fetch once.
    fn start_download(&mut self) -> bool {
        if self.launching() || matches!(self.download, Download::Running { .. }) {
            return false;
        }
        // A started Setup holds the update directory's file: nothing new
        // is fetched beside it.
        if self.windows_install.busy() {
            return false;
        }
        let Some(file) = self.seen.2.as_ref().and_then(update_file) else {
            return false;
        };
        let (sender, verdict) = mpsc::channel();
        let stop = Stop::new();
        let seam = self.download_seam.clone();
        let spawn = seam.spawn;
        let (wake, job_file, job_stop) = (Arc::clone(&self.pick_wake), file.clone(), stop.clone());
        match spawn(Box::new(move || {
            download_job(wake, sender, seam, job_file, job_stop)
        })) {
            Ok(()) => {
                self.download = Download::Running {
                    file,
                    verdict,
                    stop,
                };
                true
            }
            Err(_) => {
                tracing::warn!("the update's download could not be started: no thread");
                self.download = Download::FailedPassing { file };
                false
            }
        }
    }

    /// Ends a running download's use of the update directory, before a
    /// restart releases the lock and at exit (ADR-0029). A verdict already
    /// in the channel is kept; with none, the download counts as stopped
    /// for the rest of the run, whatever its thread reports afterwards.
    fn stop_download(&mut self) {
        let Download::Running { verdict, .. } = &self.download else {
            return;
        };
        let found = verdict.try_recv().ok();
        let Download::Running { file, stop, .. } =
            std::mem::replace(&mut self.download, Download::None)
        else {
            return;
        };
        // A verdict read on the stop path never hands on.
        self.installing.pressed_download = false;
        match found {
            Some(verdict) => self.settle_download(file, Some(verdict)),
            None => self.download_stopped = true,
        }
        stop.stop();
    }

    /// While 버전 is visible (not hidden to the tray; minimised or covered
    /// reads on) and the extension decides what it shows, the driver is
    /// asked for a new read at once and then every [`REREAD_EVERY`]: below
    /// macOS 15.1 no change notice comes, and a line or a button must not
    /// stand on a stale answer.
    fn reread_on_version(&mut self, now: Instant) {
        // An install current asks the driver nothing: the press asked its
        // own read, and from the seal on the driver is left alone. Windows'
        // install reads no extension: its rows are `setup::shown`'s.
        let watching = !self.hidden
            && self.screen == Screen::Version
            && self.install_follows
            && self.host != Host::WindowsOffered
            && !self.installing.current()
            && extension_decides(
                self.seen.2.as_ref(),
                self.host,
                &self.verdict_seen,
                self.place_read(),
                &self.run_of(),
            );
        if !watching {
            self.version_reread = None;
            return;
        }
        let due = self
            .version_reread
            .is_none_or(|since| now.saturating_duration_since(since) >= REREAD_EVERY);
        if due {
            (self.driver.refresh)();
            self.version_reread = Some(now);
        }
    }

    /// One step of the place's read per pass: start its thread, or take
    /// its answer when it came. Never blocks.
    fn pass_place(&mut self) {
        let next = match &self.place {
            PlaceRead::NotAsked => {
                let passed = matches!(self.verdict_seen, SelfVerdict::Passed { .. });
                if self.host != Host::MacOffered || !passed {
                    return;
                }
                let (sender, receiver) = mpsc::channel();
                // The window's wake: given to the picker's threads too.
                let (read, wake) = (Arc::clone(&self.read_place), Arc::clone(&self.pick_wake));
                match (self.place_spawn)(Box::new(move || place_job(read, sender, wake))) {
                    Ok(()) => PlaceRead::Reading(receiver),
                    Err(_) => {
                        tracing::warn!("the install place could not be read: no thread");
                        PlaceRead::Unread
                    }
                }
            }
            PlaceRead::Reading(receiver) => match receiver.try_recv() {
                Ok(Some(place)) => PlaceRead::Read(place),
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => PlaceRead::Unread,
                Err(mpsc::TryRecvError::Empty) => return,
            },
            PlaceRead::Read(_) | PlaceRead::Unread => return,
        };
        self.place = next;
    }

    /// Logs once per found version, where updates are offered, that it has
    /// no file this Mac can install: the kind only, never the version.
    fn log_missing_file(&mut self) {
        if self.host != Host::MacOffered {
            return;
        }
        let Some(found) = &self.seen.2 else {
            return;
        };
        let Some(kind) = found.no_file() else {
            return;
        };
        if self.no_file_logged != Some(found.version) {
            tracing::info!(kind, "the newer version has no file this Mac can install");
            self.no_file_logged = Some(found.version);
        }
    }

    /// Whether this copy may check unasked, by this pass's reads: the
    /// seam's fixed answer, or else whether the verdict passed (as the
    /// handle's own gate decides, `UpdateHandle::unasked_allowed`).
    fn unasked_allowed(&self) -> bool {
        self.unasked_seen
            .unwrap_or(matches!(self.verdict_seen, SelfVerdict::Passed { .. }))
    }

    /// Whether the automatic check is in effect: offered on this system and
    /// the user's setting on.
    fn auto_on(&self) -> bool {
        platform::auto_update(self.system) && self.saved.user.auto_update == AutoUpdate::On
    }

    /// The gaps since the last logic pass by both clocks, measured once per
    /// pass (zero before the first): the schedule and the install's wake
    /// read the same measure, so no pass is counted twice.
    fn measure_gaps(&mut self, now: (Instant, SystemTime)) -> Gaps {
        match self.clocks.replace(now) {
            None => NO_GAPS,
            Some(before) => Gaps {
                monotonic: now.0.saturating_duration_since(before.0),
                wall: now.1.duration_since(before.1).unwrap_or_default(),
            },
        }
    }

    /// The one place a scheduled check is asked for, once per logic pass
    /// with that pass's `gaps`, from that pass's read ([`App::read_updates`]): an ask made
    /// here shows `Checking` from the next pass, which the check's wake
    /// asks for at once. The schedule counts every pass, the setting on or off, so time
    /// spent off counts and an overdue check is asked in the first pass
    /// after the setting is turned on (as Sparkle and WinSparkle do; ADR-0029).
    /// A check that ended while the day's check is due takes it, whoever
    /// asked. Nothing is asked while the setting is off or the check at
    /// start has not passed; an ask the seam does not start stays due.
    fn pass_schedule(&mut self, gaps: Gaps) {
        let ended = self.check_ended;
        let on = self.auto_on();
        let passed = self.unasked_allowed();
        let Some(schedule) = self.schedule.as_mut() else {
            return;
        };
        schedule.tick(gaps);
        if !schedule.due() {
            return;
        }
        if ended {
            schedule.taken((self.fraction)());
            return;
        }
        if !on || !passed {
            return;
        }
        if (self.updates.ask_update)(Trigger::Schedule, on) == Asked::Started {
            schedule.taken((self.fraction)());
        }
    }

    /// Shows `next`. Nothing keeps the keyboard focus across the change (no
    /// source says where it should land after a navigation inside one
    /// window, so the first Tab enters from the top), and leaving the main
    /// screen marks the window's demand to be ended on the next drawn pass.
    /// Leaving Settings closes its confirmation as "keep the cover"; leaving
    /// the main screen forgets a remembered "open System Settings"; leaving
    /// 버전 ends its visit for the update check's result.
    fn set_screen(&mut self, ctx: &egui::Context, next: Screen) {
        // First: a sealed install is ended and unsealed before the screen
        // it would not let work is shown (ADR-0029, R2).
        if next != self.screen {
            self.demand_now(ctx);
        }
        if self.screen.main_like() && !next.main_like() {
            self.left_main = true;
            self.open_after_request = None;
        }
        if self.screen == Screen::Version && next != Screen::Version {
            self.update_at_entry = None;
            self.install_at_entry = None;
            self.end_outcome(false);
        }
        if next != Screen::Settings {
            self.confirm = None;
        }
        // Settings shows the camera group from a list: one is asked for
        // whenever Settings is entered, never on a timer.
        if next == Screen::Settings && self.screen != Screen::Settings {
            self.keeper.list_cameras();
        }
        self.refocus_face_lost = false;
        self.focus_camera_group = false;
        self.list_wish = None;
        self.return_wish = None;
        self.ring_withheld = None;
        // The opener of the full text sets its level after this call; the
        // information screen's level survives only the moves between it
        // and the full text, so that Back to Settings still finds it.
        self.opened_by_keyboard = [
            self.opened_by_keyboard[0] && self.screen.keeps_info_opening(next),
            false,
        ];
        self.guard_until = None;
        self.guarded_press = false;
        // Only a change to the picker is an opening; a pass that draws
        // nothing leaves it for the first that draws the picker.
        if next == Screen::Picker && self.screen != Screen::Picker {
            self.picker_opening = true;
        }
        self.screen = next;
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        self.focused_at_end = None;
    }

    /// Opens the window on `start` by what the user's own way there runs:
    /// nothing for the main screen (a change to it would give up the focus
    /// and clear the focus wishes), the title bar's button for Settings and
    /// Help, the main screen's link for the picker, and Settings' list
    /// after Settings for an information screen, so each Back goes where
    /// the user's would.
    fn open_on(&mut self, ctx: &egui::Context, start: StartScreen) {
        match start {
            StartScreen::Main => {}
            StartScreen::Settings => self.set_screen(ctx, Screen::Settings),
            StartScreen::Picker => self.set_screen(ctx, Screen::Picker),
            StartScreen::Help => self.set_screen(ctx, Screen::Help),
            StartScreen::LanguageList => {
                self.set_screen(ctx, Screen::Settings);
                // After `set_screen`, which clears the focus wishes.
                let select = settings_view::language_select();
                self.list_wish = Some(ListWish::Focus { select });
            }
            StartScreen::LanguageRow => {
                self.set_screen(ctx, Screen::Settings);
                self.list_wish = Some(ListWish::Reveal { passes: 0 });
            }
            StartScreen::CameraList => {
                self.set_screen(ctx, Screen::Settings);
                let select = settings_view::camera_group();
                self.list_wish = Some(ListWish::Focus { select });
            }
            // The camera group stands first in the list: Settings opened
            // shows it as soon as a listing does.
            StartScreen::CameraRow => self.set_screen(ctx, Screen::Settings),
            StartScreen::SettingsEnd => {
                self.set_screen(ctx, Screen::Settings);
                self.list_wish = Some(ListWish::End { passes: 0 });
            }
            StartScreen::Story => self.open_from_settings(ctx, InfoRow::Story),
            StartScreen::Maker => self.open_from_settings(ctx, InfoRow::Maker),
            StartScreen::Version => self.open_from_settings(ctx, InfoRow::Version),
            StartScreen::Licences => self.open_from_settings(ctx, InfoRow::Licences),
            StartScreen::LicenceText => {
                self.open_from_settings(ctx, InfoRow::Licences);
                self.set_screen(ctx, Screen::LicenceText);
            }
        }
    }

    /// Settings, then the screen its information `row` opens, as the list
    /// opens it.
    fn open_from_settings(&mut self, ctx: &egui::Context, row: InfoRow) {
        self.set_screen(ctx, Screen::Settings);
        self.set_screen(ctx, Screen::of(row));
    }

    /// One full pass at `now`: the preview's pass, the window painted from
    /// its output, then what the user did. Returns the output painted.
    /// `count_shown` false: the keeper is not told the window is shown and
    /// no picture is taken ([`Preview::pass_with`]).
    fn draw(&mut self, ui: &mut Ui, now: (Instant, SystemTime), count_shown: bool) -> PassOutput {
        self.feed_preview();
        let (keeper, cameras, stored) = (&self.keeper, &mut self.cameras, &self.saved.camera);
        // The camera-format row offers 카메라 선택 only where Settings would
        // show the group, read from this pass's view of the keeper.
        let mut shown = self
            .preview
            .pass_with(ui.ctx(), keeper, now, count_shown, |view| {
                cameras.refresh(keeper, view.cameras_listed);
                cameras.group_shown(stored)
            });
        shown.facts.update_notice = self.notice_version();
        // The two main-like screens share this pass and differ only in what
        // is painted under the preview and what is done with it.
        let main = if self.screen == Screen::Picker {
            self.draw_picker(ui, &shown, now.0)
        } else {
            self.draw_controls(ui, &shown, now.0)
        };
        self.note_main(&main, now.0);
        if main.strip_closed {
            self.take_strip_close();
        }
        // Not under a dialog, for the reason `draw_controls` gives. One
        // press is one retry: after a failed start it starts the loop again, and on a
        // running loop's camera row it asks that loop to reopen its camera.
        // Either way the row and its button leave while that runs.
        if main.try_again && !self.dialog_open() {
            self.keeper.retry(RetryCause::User);
        }
        self.follow_settings_trip(&shown, &main);
        if main.choose_camera && !self.dialog_open() {
            self.open_camera_group(ui.ctx());
        }
        shown
    }

    /// What a pass's `reported` visibility and `focused` focus do to the way
    /// through the camera settings. A minimised window drops it: showing it
    /// again is a demand of its own, which starts the camera once. A loss of
    /// focus while armed is the leaving that a return needs; `None` (the
    /// system cannot tell) is not, because here a wrong guess starts the
    /// camera after a press with no visit to Settings.
    fn leave_settings_trip(&mut self, reported: Option<bool>, focused: Option<bool>) {
        if reported == Some(false) {
            self.settings_trip = SettingsTrip::Idle;
        }
        if focused == Some(false) && self.settings_trip == SettingsTrip::Armed {
            self.settings_trip = SettingsTrip::Left;
        }
    }

    /// The way through the system's camera settings, after a drawn pass of
    /// the main screen or the picker (both draw the same preview block, the
    /// panel and its button included) that drew `shown` and gave `main`. The
    /// return is looked at before the press, so a click that brings the
    /// window back onto the button sends the retry and arms again. Over a
    /// row that is neither the permission panel nor a start that runs, the
    /// trip is dropped. It is kept while a start runs because a reader's
    /// start can be refused while the user is still in Settings, and the
    /// panel then comes back for the return.
    fn follow_settings_trip(&mut self, shown: &PassOutput, main: &MainOutput) {
        let panel = shown.view.action == Some(view_model::Action::OpenCameraSettings);
        if panel
            && self.settings_trip == SettingsTrip::Left
            && self.focused_now == Some(true)
            && !self.dialog_open()
        {
            self.keeper.retry(RetryCause::Permission);
            self.settings_trip = SettingsTrip::Idle;
        }
        if main.open_camera_settings && !self.dialog_open() {
            (self.open)(Address::CameraSettings);
            if platform::camera_grant_reaches_running(self.system) {
                self.settings_trip = SettingsTrip::Armed;
            }
        }
        // The keeper's `Starting` reads as no loop, and a start clears the
        // failure as it begins.
        let in_flight =
            shown.facts.liveness == view_model::Liveness::NotStarted && !shown.facts.start_failed;
        if !panel && !in_flight {
            self.settings_trip = SettingsTrip::Idle;
        }
    }

    /// Hands the preview what the window decides before its pass.
    fn feed_preview(&mut self) {
        self.preview.set_guide(self.guide.shown());
        self.preview
            .set_cannot_update(self.cannot_update_here() && !self.cannot_update_closed);
        self.preview
            .set_update_not_installed(self.update_not_installed());
        self.preview.set_own_note(self.own_note());
        self.preview.set_hold(self.hold());
        self.preview
            .set_tray_confirmed(self.presence() == TrayPresence::Present);
    }

    /// Whether the strip may say that an announced update was not installed:
    /// the Setup machine holds an untold version, and no ready file of
    /// another version stands (that version's notice is the next word, and
    /// the sentence must not take its room).
    fn update_not_installed(&self) -> bool {
        let ready = match &self.download {
            Download::Ready { file, .. } => Some(file.version),
            _ => None,
        };
        self.windows_install
            .untold()
            .is_some_and(|untold| ready.is_none_or(|ready| ready == untold))
    }

    /// The version the notice row names in this drawn pass: the Setup
    /// machine's notice, on the main screen of a window the viewport does
    /// not report invisible; `None` elsewhere, so the row is drawn nowhere
    /// else. The viewport says invisible for a minimised window and, where
    /// the system reports it, a covered one; on Windows no occlusion is
    /// reported, so there `visible()` is `Some(false)` only when minimised
    /// and `None` otherwise, and `None` counts as visible so that a system
    /// that reports nothing still installs. What keeps the notice from
    /// counting in a window nobody sees on Windows is the input focus,
    /// asked at every step of the notice (`Rows::focused`).
    fn notice_version(&self) -> Option<crate::updater::Version> {
        let main = self.screen == Screen::Main && self.reported_now != Some(false);
        match self.windows_install.phase() {
            setup::Phase::Notice { file, .. } if main => Some(file.version),
            _ => None,
        }
    }

    /// What this drawn pass of a main-like screen measured, for the next
    /// logic pass's Setup rows: on the main screen the preview's answers;
    /// the notice row's drawn gap at `now` (the time since the last
    /// drawing within the keeper's lease, else nothing, so a stall or a
    /// first drawing counts zero); and a press of its button, not under a
    /// dialog.
    fn note_main(&mut self, main: &MainOutput, now: Instant) {
        self.main_seen = (self.screen == Screen::Main).then_some(MainSeen {
            place_free: main.picture_place_free,
            room: main.notice_room,
        });
        if main.notice_drawn {
            let gap = self
                .notice_drawn_at
                .map(|at| now.saturating_duration_since(at))
                .filter(|gap| *gap <= self.pass_lease)
                .unwrap_or_default();
            self.notice_drawn = Some(gap);
            self.notice_drawn_at = Some(now);
        } else {
            self.notice_drawn_at = None;
        }
        if main.skip_pressed && !self.dialog_open() {
            self.setup_skip = true;
        }
    }

    /// The main screen's paint of `shown` at `now`: the bar, the preview
    /// block and the controls; what the user did there is acted on, and the
    /// strip's buttons are returned to [`App::draw`].
    fn draw_controls(&mut self, ui: &mut Ui, shown: &PassOutput, now: Instant) -> MainOutput {
        let can_pick = self.backgrounds.is_some();
        // Nothing is chosen, and nothing navigates, under the quit
        // question. egui blocks a modal's underlay only from the pass
        // after the one that opened it (the top modal layer is set at the
        // end of a pass), and the tray's Quit opens it in this pass's
        // `logic`, so the app's own state decides.
        let free = self.quit_question.is_none();
        // Before the paint, so the link gains the focus in this very pass.
        self.grant_main_return(ui.ctx(), can_pick, free);
        let ring = self.ring_withheld != Some(controls::background_link());
        let own_row = self.own_row();
        let choices = (
            (&self.saved.user, self.covering),
            (&mut self.pictures, &own_row),
        );
        let flags = (self.has_segmenter, can_pick, ring);
        let (bar, main, output) = paint(ui, self.system, &self.strings, shown, choices, flags);
        if bar.close_clicked {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        // This pass's own effect: the link acts only while it is painted.
        let effect = output
            .chosen
            .map_or(self.saved.user.background, |next| next.background);
        if free {
            self.apply_controls(output, now);
            if let Some(ask) = output.own {
                self.take_own_ask(ui, ask, now);
            }
        }
        if output.change_picture && free && effect == BackgroundEffect::Picture {
            self.set_screen(ui.ctx(), Screen::Picker);
        }
        if bar.settings_clicked && free {
            self.set_screen(ui.ctx(), Screen::Settings);
        }
        if bar.help_clicked && free {
            self.set_screen(ui.ctx(), Screen::Help);
        }
        main
    }

    /// The picker's paint of `shown` at `now`: the bar, the preview block
    /// and the grid. A picture activated is chosen as the controls' choices
    /// are (not under the quit question); Back and the close button
    /// act as on the other sub-screens. Another pass is asked for while a
    /// thumbnail is still to be made.
    fn draw_picker(&mut self, ui: &mut Ui, shown: &PassOutput, now: Instant) -> MainOutput {
        let opening = std::mem::take(&mut self.picker_opening);
        let choices = (&self.saved.user, &mut self.thumbs, opening);
        let (bar, main, picked) = paint_picker(ui, self.system, &self.strings, shown, choices);
        if bar.close_clicked {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if let Some(picture) = picked.filter(|_| self.quit_question.is_none()) {
            let next = UserSettings {
                background_picture: picture,
                ..self.saved.user
            };
            self.choose(next, now);
        }
        if bar.back_clicked && !self.dialog_open() {
            self.go_back(ui.ctx(), bar.back_by_pointer);
        }
        if self.thumbs.pending() {
            ui.ctx().request_repaint();
        }
        main
    }

    /// The strip's close button was pressed in this pass. The strip closed
    /// is the one drawn: the guide's, and the sentence that this copy cannot
    /// update itself, are put away for this run (not under a dialog, as the
    /// strip's actions in [`App::draw`]); the sentence that an announced
    /// update was not installed has told the user (so a later failure is
    /// said again); a notice's is dismissed for its occurrence.
    fn take_strip_close(&mut self) {
        if self.preview.last_strip_is_guide() {
            self.guide.close(self.dialog_open());
        } else if self.preview.last_strip_is_cannot_update() {
            if !self.dialog_open() {
                self.cannot_update_closed = true;
            }
        } else if self.preview.last_strip_is_update_not_installed() {
            if !self.dialog_open() {
                self.windows_install.told();
            }
        } else {
            self.preview.close_strip();
        }
    }

    /// What the controls did in one pass, applied at `now` (the caller
    /// checks that no dialog is open). Covering is set before the choice is
    /// taken, so a style pressed while covering is off reaches the keeper
    /// in one snapshot with covering on; a covering change with no stored
    /// change is sent on its own. Nothing is owed to the settings file for
    /// covering: it is not stored.
    fn apply_controls(&mut self, output: ControlsOutput, now: Instant) {
        if let Some(covering) = output.covering {
            self.covering = covering;
        }
        if let Some(next) = output.chosen {
            let user = &self.saved.user;
            // A tile choice supersedes a read under way; a change of style
            // does not (a pick that lands under another style changes
            // nothing seen). Either clears the last act's note.
            if next.emoji != user.emoji {
                self.bump_own();
            }
            if next.emoji != user.emoji || next.style != user.style {
                self.own_answer = None;
            }
        }
        let sent = output.chosen.is_some_and(|next| self.choose(next, now));
        if output.covering.is_some() && !sent {
            self.send_settings();
        }
    }

    /// The pipeline's settings as the window holds them now: the stored
    /// choices, the own picture named by the slot's pick (the stored name
    /// while the slot is empty), and the covering switch, which is this
    /// run's and is not stored.
    fn pipeline_settings(&self) -> crate::pipeline::Settings {
        crate::pipeline::Settings {
            covering: self.covering,
            ..self
                .saved
                .user
                .pipeline_with(self.ready, self.own.current().map(|(pick, _)| pick))
        }
    }

    /// Sends [`App::pipeline_settings`] to the keeper: the one way the app
    /// sends settings once it runs.
    fn send_settings(&self) {
        let settings = self.pipeline_settings();
        self.keeper.set_settings(settings);
        if let Some(told) = &self.told_settings {
            told(settings);
        }
    }

    /// The user chose `next` at `now`: the keeper has it in this pass, and
    /// the file once it has stood; whether it differed from the stored
    /// settings (and so was sent). The preview's background note follows
    /// what `next` sends without a matte from this pass on. The settings
    /// sent name the ready picture; a change of picture to one that is not
    /// ready is posted to the pick worker, and the settings name it only
    /// once it is installed ([`App::drain_picks`]).
    fn choose(&mut self, next: UserSettings, now: Instant) -> bool {
        let stored = self.saved.user.background_picture;
        let changed = self.saved.choose(next, now);
        if changed {
            self.send_settings();
            self.send_background_note();
            let picture = next.background_picture;
            if picture != stored && Some(picture.id()) != self.ready {
                self.post_pick(picture, now);
            }
        }
        changed
    }

    /// Tells the preview what the stored settings send without a matte.
    fn send_background_note(&mut self) {
        self.preview
            .set_background_sent(view_model::no_matte_output(
                self.saved.user.background,
                self.ready.is_some(),
            ));
    }

    /// Hands `picture` to the pick worker, starting it on the first pick;
    /// nothing without pictures. A worker that cannot start is a failed
    /// pick ([`App::pick_failed`]).
    fn post_pick(&mut self, picture: BackgroundPicture, now: Instant) {
        let Some(backgrounds) = self.backgrounds.clone() else {
            return;
        };
        if self.picks.is_none() {
            let (decode, wake) = (Arc::clone(&self.decode), Arc::clone(&self.pick_wake));
            match PickWorker::start(backgrounds, decode, self.spawn, wake) {
                Ok(worker) => self.picks = Some(worker),
                Err(_) => {
                    self.pick_failed(picture, now);
                    return;
                }
            }
        }
        if let Some(worker) = &self.picks {
            worker.post(picture);
        }
    }

    /// Takes the pick worker's results, in order ([`App::take_pick`]). A
    /// worker whose thread ended (a decode that panicked) is dropped, so the
    /// next pick starts a fresh one, and a chosen picture it left unready is
    /// a failed pick ([`App::pick_failed`]).
    fn drain_picks(&mut self, now: Instant) {
        while let Some(worker) = &self.picks {
            match worker.results.try_recv() {
                Ok(picked) => self.take_pick(picked, now),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.picks = None;
                    let stored = self.saved.user.background_picture;
                    if Some(stored.id()) != self.ready {
                        self.pick_failed(stored, now);
                    }
                }
            }
        }
    }

    /// One result: dropped unless its picture is still the chosen one and
    /// not ready yet. A prepared picture is installed, then the settings
    /// name it; one whose fit is for a size no loop runs at any more is
    /// posted again; a failure is [`App::pick_failed`].
    fn take_pick(&mut self, Picked { picture, result }: Picked, now: Instant) {
        let id = picture.id();
        let chosen = self.saved.user.background_picture == picture;
        let Some(backgrounds) = self.backgrounds.clone().filter(|_| chosen) else {
            return;
        };
        if self.ready == Some(id) {
            return;
        }
        match result {
            Ok((decoded, fitted)) => match backgrounds.install(id, decoded, fitted) {
                Installed::Fitted => {
                    self.ready = Some(id);
                    self.send_settings();
                    self.send_background_note();
                }
                Installed::NeedsFit(_) => self.post_pick(picture, now),
            },
            Err(_) => self.pick_failed(picture, now),
        }
    }

    /// `picture` could not be prepared: one warning naming it, and the
    /// chosen picture is put back to the ready one (equal settings, so the
    /// keeper is told nothing). With none ready the choice stays.
    fn pick_failed(&mut self, picture: BackgroundPicture, now: Instant) {
        tracing::warn!(
            picture = picture.name(),
            "a chosen background picture could not be prepared"
        );
        if let Some(back) = self.ready.and_then(BackgroundPicture::from_id) {
            let next = UserSettings {
                background_picture: back,
                ..self.saved.user
            };
            self.saved.choose(next, now);
        }
    }

    /// What the 이모지 row shows of the own picture in this pass: the slot's
    /// tile, and the add link where the system has a file panel.
    fn own_row(&self) -> OwnRow {
        OwnRow {
            tile: self.own.tile(),
            panel: platform::file_panel(self.system),
        }
    }

    /// One of the own picture's links asked for `ask` in this pass of `ui`,
    /// at `now` (the caller checks that no dialog is open): the add link
    /// asks for the panel at the pass's end unless one is open; 지우기
    /// removes, and moves the focus when it was not the pointer's (Enter,
    /// Space or an assistive client's click).
    fn take_own_ask(&mut self, ui: &Ui, ask: OwnAsk, now: Instant) {
        match ask {
            OwnAsk::Pick => self.panel_wanted = !self.panel_open,
            OwnAsk::Remove => {
                let by_keyboard = !ui.input(|input| input.pointer.any_click());
                self.remove_own(ui.ctx(), by_keyboard, now);
            }
        }
    }

    /// At the end of a drawn pass, with the window as `parent` (`None` in
    /// tests): asks the system's file panel once when this pass's add link
    /// asked for it. The answer arrives with the window's wake
    /// ([`App::drain_own`]); the panel is open until then.
    fn ask_panel(&mut self, parent: Option<&eframe::Frame>) {
        if !std::mem::take(&mut self.panel_wanted) || self.panel_open {
            return;
        }
        self.panel_open = true;
        let sender = self.panel_answers.0.clone();
        let wake = Arc::clone(&self.pick_wake);
        let done: PickDone = Box::new(move |answer| {
            // The receiver goes with the app; an answer after that is moot.
            let _ = sender.send(answer);
            wake();
        });
        // Read when the panel is asked, from the strings the window shows.
        let filter = self.strings.label(OWN_FILTER_ID);
        (self.pick_picture)(parent, &filter, &self.spawn, done);
    }

    /// Bumps the number of the newest act on the own picture's row, under
    /// its lock; the new number.
    fn bump_own(&self) -> u64 {
        let mut newest = self
            .own_newest
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *newest += 1;
        *newest
    }

    /// The settings' directory, where the own picture's copy is kept, as
    /// `main` takes it; `None` without a save path.
    fn own_dir(&self) -> Option<PathBuf> {
        let path = self.saved.path.as_deref()?;
        path.parent().map(Path::to_path_buf)
    }

    /// Takes the panel's answers (a path starts a read) and the reading
    /// threads' results at `now`; a result that is not the newest act's is
    /// dropped, but one that landed still has its settings sent: its
    /// picture is installed and saved, and the newer act may land nothing.
    fn drain_own(&mut self, now: Instant) {
        while let Ok(answer) = self.panel_answers.1.try_recv() {
            self.panel_open = false;
            if let Some(path) = answer {
                self.read_picked(path);
            }
        }
        while let Ok((n, outcome)) = self.own_results.1.try_recv() {
            let newest = *self
                .own_newest
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if n == newest {
                self.take_landed(outcome, now);
            } else if outcome.is_ok() {
                self.send_settings();
            }
        }
    }

    /// Starts the read of the picked `path` as the newest act; the last
    /// act's note goes.
    fn read_picked(&mut self, path: PathBuf) {
        let n = self.bump_own();
        self.own_answer = None;
        let reading = own::Reading {
            newest: Arc::clone(&self.own_newest),
            dir: self.own_dir(),
            own: self.own.clone(),
            read: Arc::clone(&self.read_own),
            results: self.own_results.0.clone(),
            wake: Arc::clone(&self.pick_wake),
        };
        own::start_read(reading, n, path, self.spawn);
    }

    /// The newest read ended at `now`: a landed picture becomes the stored
    /// choice and the settings naming its pick are sent, on every landing
    /// (the slot already holds it); a failure is the row's note.
    fn take_landed(&mut self, outcome: Result<OwnPick, OwnFailure>, now: Instant) {
        match outcome {
            Ok(_) => {
                let next = UserSettings {
                    emoji: EmojiChoice::Own(OwnPick::STORED),
                    ..self.saved.user
                };
                if !self.choose(next, now) {
                    self.send_settings();
                }
            }
            Err(failure) => self.own_answer = Some(OwnNote::Refused(failure)),
        }
    }

    /// 지우기 at `now`: under the newest number's lock (so a read under
    /// way lands nothing, and one landing finishes first) the copy is
    /// removed and the slot cleared; the own choice becomes the row's first
    /// emoji (a bundled choice stays, as GNOME's Background panel keeps the
    /// current background when another custom picture is removed), and the
    /// settings are sent. A copy that cannot be removed is warned of by its
    /// kind and said; the slot and the choice change all the same. Done by
    /// keyboard, the focus goes to the add link that remains.
    fn remove_own(&mut self, ctx: &egui::Context, by_keyboard: bool, now: Instant) {
        let removed = {
            let mut newest = self
                .own_newest
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *newest += 1;
            let removed = self.own_dir().map_or(Ok(()), |dir| own_cover::remove(&dir));
            self.own.clear();
            removed
        };
        self.own_answer = removed.err().map(|error| {
            let kind = error.kind();
            tracing::warn!(?kind, "the own picture's copy could not be removed");
            OwnNote::NotRemoved
        });
        let mut next = self.saved.user;
        if matches!(next.emoji, EmojiChoice::Own(_)) {
            next.emoji = EmojiChoice::Grinning;
        }
        if !self.choose(next, now) {
            self.send_settings();
        }
        if by_keyboard && platform::file_panel(self.system) {
            ctx.memory_mut(|memory| memory.request_focus(controls::own_add_link()));
        }
    }

    /// The strip's note on the own picture for this pass
    /// ([`view_model::own_note`]).
    fn own_note(&self) -> Option<OwnNote> {
        let user = &self.saved.user;
        view_model::own_note(
            user.style == CoverStyle::Emoji,
            self.own_answer,
            matches!(user.emoji, EmojiChoice::Own(_)),
            self.own.tile().is_some(),
            self.own.covers_little(),
        )
    }

    /// The user chose the camera `next` at `now`, as [`App::choose`]: the
    /// keeper has it in this pass ([`Keeper::set_camera`]), the file once
    /// it has stood.
    fn choose_camera(&mut self, next: CameraChoice, now: Instant) {
        if self.saved.choose_camera(&next, now) {
            self.keeper.set_camera(next);
        }
    }

    /// 카메라 선택: Settings, with the camera select's field to take the
    /// keyboard focus (which also brings it into view) once a pass has
    /// drawn it.
    fn open_camera_group(&mut self, ctx: &egui::Context) {
        self.set_screen(ctx, Screen::Settings);
        self.focus_camera_group = true;
    }

    /// What `logic` does at `now`, with and without a window: the keeper is
    /// told a pass of the interface thread began ([`Keeper::alive`]), the tray is
    /// told when no `ui` ran since the last call, a close request hides or
    /// lets Garim quit, the tray's events are handled, a window that is not
    /// visible ends its demand, and the next pass is asked for.
    fn on_logic(&mut self, ctx: &egui::Context, now: Instant) {
        // First, so "alive, then not shown" is the order within a pass.
        self.keeper.alive(now);
        self.now_of_pass = Some(now);
        self.read_updates();
        let (reported, close_requested, focused) = ctx.input(|input| {
            let viewport = input.viewport();
            (
                viewport.visible(),
                viewport.close_requested(),
                viewport.focused,
            )
        });
        self.focused_now = focused;
        self.reported_now = reported;
        self.focus_lost |= focused != Some(true);
        self.leave_settings_trip(reported, focused);
        self.read_setup(now);
        // After the driver's read, so the install state uses this pass's
        // extension; the download's end first, so it is shown in the pass
        // it is read.
        let settled = self.pass_download();
        self.pass_installing(ctx, now, settled);
        // After the install's part, so a pending hand-on is seen; before the
        // screen is built, so it never shows an offer this pass fetches.
        if self.install_follows {
            // Windows only: Setup's press, signal and end, then a download
            // that waits for its sweep; each starts nothing elsewhere.
            if self.host == Host::WindowsOffered {
                self.pass_setup(ctx);
                self.pass_download_sweep();
            }
            self.pass_auto_download();
            self.pass_install();
        }
        self.reread_on_version(now);
        self.pass_restart(ctx, now, reported);
        self.track_waiting(now);
        self.reread_under_a_held_gate(now);
        if !self.ui_ran {
            self.tell_tray_unseen(now, reported);
        }
        self.ui_ran = false;
        // Before the close: the shot's own quit is then the one a close
        // request in this pass finds under way.
        self.shot_end(ctx);
        if close_requested {
            self.on_close_request(ctx, now);
        }
        // The window lost focus: the confirmation closes as "keep the cover",
        // so the click that brings the window back finds no button to press,
        // even when no drawn pass ran while it was unfocused (minimised,
        // covered, on another Space). `None` (the system cannot tell)
        // closes nothing; `armed` then disables the button instead. The
        // quit question stays (the user still has to answer it), but its
        // "Quit anyway" is disarmed, for the same click.
        if focused == Some(false) {
            self.confirm = None;
            self.refocus_face_lost = false;
            if let Some(question) = self.quit_question.as_mut() {
                question.arming = Arming::NotShown;
            }
        }
        self.drain_tray(ctx, now);
        self.drain_opened_again(ctx, close_requested);
        self.drain_picks(now);
        self.drain_own(now);
        self.settle_window_level(ctx);
        self.saved.write_if_due(now);
        // `None` (the toolkit cannot tell) and `Some(true)` leave it to the
        // full pass that follows, or to the lease. A launch under way asks
        // for no loop: the lock is released.
        if self.launching() || self.visible(reported) == Some(false) {
            self.preview.idle(&self.keeper, Some(false));
        }
        ctx.request_repaint_after(TRAY_POLL);
    }

    /// What a pass reads at its start at `now` for the setup view: whether
    /// the previous pass showed a setup kind (`after_step`), the access
    /// ([`App::read_access`]) and the driver's facts ([`App::read_driver`],
    /// then [`App::note_switch_off`]).
    /// A remembered "open System Settings" is forgotten on a pass whose
    /// setup is none of the screens that lead to it (install, try again,
    /// still off), and on the first pass past [`OPEN_AFTER_REQUEST_LIMIT`]
    /// after its request.
    fn read_setup(&mut self, now: Instant) {
        let shown_before = self.setup().is_some();
        self.read_access();
        self.after_step = shown_before;
        self.read_driver(now);
        self.note_switch_off();
        let leads_to_open = matches!(
            self.setup(),
            Some(SetupStep::Driver(
                DriverStep::Install | DriverStep::Failed | DriverStep::SwitchOn
            ))
        );
        let expired = self
            .open_after_request
            .is_some_and(|asked| now.saturating_duration_since(asked) > OPEN_AFTER_REQUEST_LIMIT);
        if !leads_to_open || expired {
            self.open_after_request = None;
        }
    }

    /// Moves the still-missing screen's step by the driver's facts as this
    /// pass read them, drawn or logic-only: a read that finds the
    /// extension switched off (the driver's `AwaitingApproval`, the guide's
    /// still-off screen) after the first step was drawn marks the second
    /// step; a read that finds Garim Camera listed clears the mark,
    /// whatever the guide shows next. The step moves only on a state of the
    /// extension Garim observed, never on a press or on the window
    /// regaining focus: neither says the user switched anything. The mark
    /// needs step 1 drawn first because only a user who was shown step 1
    /// was asked to switch the camera off; a switch-off read before that
    /// says nothing about the advice.
    fn note_switch_off(&mut self) {
        if self.driver_now.listed == Some(true) {
            self.seen_off = false;
            self.step_one_drawn = false;
        } else if self.driver_now.state == DriverSetup::NotRequested {
            // The camera was removed: the still-off screen that follows is
            // the new install's own approval, not the user switching off.
            self.step_one_drawn = false;
        } else if self.step_one_drawn && self.driver_now.state == DriverSetup::AwaitingApproval {
            self.seen_off = true;
        }
    }

    /// The still-missing screen's step now ([`still_missing_step`]): the
    /// view, its button and the log all read this.
    fn still_missing(&self) -> StillMissingStep {
        still_missing_step(self.layout, self.seen_off)
    }

    /// Reads the system's camera access when it may have changed: on the
    /// first pass, and on the passes after the access's wake until a read
    /// says decided ([`App::read_access_now`]). A decided status is not read again in this run. From pending
    /// it changes in a living process only by an answer to this process's
    /// request, which wakes the window; a change made outside Garim (a
    /// reset, a management profile) is seen at the next launch. OBS's
    /// permission dialog reads the status when it is built and again only
    /// from its own request's result (`frontend/dialogs/OBSPermissions.cpp`).
    fn read_access(&mut self) {
        if self.access_now.is_none() || self.access_woken.load(Ordering::SeqCst) {
            self.read_access_now();
        }
    }

    /// Reads the status now. A decided answer clears the wake's mark; a
    /// pending one leaves it set, so a read made in the moment before the
    /// system's status catches up with its answer is made again on the
    /// next pass.
    fn read_access_now(&mut self) {
        let access = (self.access.status)();
        self.access_now = Some(access);
        if access != Access::Pending {
            self.access_woken.store(false, Ordering::SeqCst);
        }
    }

    /// The setup step the main screen shows instead of the preview and
    /// the controls, from the access as last read and the driver's facts as
    /// read at this pass's start.
    fn setup(&self) -> Option<SetupStep> {
        let (driver, after, long) = (self.driver_now, self.after_step, self.unsettled_long);
        let restart = self.restart;
        self.access_now
            .and_then(|access| view_model::setup_step(access, driver, after, long, restart))
    }

    /// A launch for a restart is under way.
    fn launching(&self) -> bool {
        self.attempt == Attempt::Launching
    }

    /// Moves the waiting frames' clock at `now`, after this pass's step is
    /// decided: it starts on the first pass whose step is checking or the
    /// finding frame, runs on while it is either, and is cleared by any
    /// other step.
    fn track_waiting(&mut self, now: Instant) {
        if self.setup().is_some_and(waiting_frame) {
            self.waiting_since.get_or_insert(now);
        } else {
            self.waiting_since = None;
        }
    }

    /// What the waiting frame `step` shows at `now` beyond its step, and
    /// the pass it asks for. Before the ring is due, one pass at the moment
    /// it is, so the ring comes on time though nothing else wakes the
    /// window; while it turns, the window's pace (never egui's every-frame
    /// request). "Reduce motion" is read here, on drawn passes of a waiting
    /// frame only. Any other step: the driver's `replacing`, no ring.
    fn waiting(&self, ctx: &egui::Context, step: SetupStep, now: Instant) -> Waiting {
        let replacing = self.driver_now.replacing;
        let Some(since) = self.waiting_since.filter(|_| waiting_frame(step)) else {
            return Waiting {
                replacing,
                ring: None,
            };
        };
        let reduce_motion = (self.restart_seam.reduce_motion)();
        let elapsed = now.saturating_duration_since(since);
        let ring = if elapsed >= RING_AFTER {
            ctx.request_repaint_after(REPAINT);
            Some(Ring {
                elapsed,
                reduce_motion,
            })
        } else {
            ctx.request_repaint_after(RING_AFTER - elapsed);
            None
        };
        Waiting { replacing, ring }
    }

    /// The restart's part of `logic` at `now`, right after the driver's
    /// facts are read, on every pass, drawn or not: on entering the
    /// restart state both writers are flushed; the hold clock moves; the
    /// keeper is told whether a reader may start a loop before anything
    /// else happens (a release included); what is in front is read once;
    /// a launch under way is awaited ([`App::await_launch`]), so a failure
    /// shows its screen on the pass that finds it; the rule runs
    /// ([`App::decide_restart`]).
    fn pass_restart(&mut self, ctx: &egui::Context, now: Instant, reported: Option<bool>) {
        let state = view_model::restart_state(self.driver_now);
        let entered = state && !self.in_restart_state;
        self.in_restart_state = state;
        // A main-view pass asked the keeper for a loop: that demand is
        // ended here, before the keeper's phase is read. The keeper copies
        // what it looks at under its lock and marks a start under the lock
        // again only later, so an idle phase read now does not prove that
        // no start follows: the rule holds for this pass.
        let asked = state && self.attempt == Attempt::None && self.window_asked;
        if asked {
            self.preview.idle(&self.keeper, Some(false));
            self.window_asked = false;
        }
        self.demand_just_ended = asked;
        let alive = view_model::loop_alive(self.keeper.view().phase);
        let counts = state && alive && self.attempt == Attempt::None;
        if !counts {
            self.hold_since = None;
        } else if self.hold_since.is_none() {
            self.hold_since = Some(now);
        }
        self.pass_reader_hold(ctx, now);
        self.block_reader_starts();
        if entered {
            self.flush_writers();
        }
        let asks = state && self.attempt == Attempt::None && !self.restart_seam.successor;
        self.frontmost_now = if asks {
            (self.restart_seam.frontmost)()
        } else {
            Frontmost::Unknown
        };
        self.await_launch(ctx, now);
        self.decide_restart(ctx, now, reported, false);
        self.show_if_there_is_something_to_tell(ctx);
    }

    /// Moves the hold of readers' starts after an update at `now`: it
    /// begins on the first pass of an update start, and ends at the first
    /// of these, for good: no camera extension, the driver's
    /// `listed_stays`, a restart attempt, the bound. While it holds, a pass
    /// is asked for at the bound, which nothing else would make exact.
    /// `None` for the bound: no hold.
    fn pass_reader_hold(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(bound) = self.reader_hold_bound else {
            self.reader_hold = ReaderHold::Off;
            return;
        };
        let since = match self.reader_hold {
            ReaderHold::Off if self.update_start.is_some() => now,
            ReaderHold::Holding { since } => since,
            ReaderHold::Off | ReaderHold::Ended => return,
        };
        let waited = now.saturating_duration_since(since);
        match self.hold_end(waited >= bound) {
            Some(HoldEnd::Bound) => {
                tracing::info!("the hold of readers after an update ended at its bound");
                self.reader_hold = ReaderHold::Ended;
            }
            Some(HoldEnd::Fact) => self.reader_hold = ReaderHold::Ended,
            None => {
                self.reader_hold = ReaderHold::Holding { since };
                ctx.request_repaint_after(bound.saturating_sub(waited));
            }
        }
    }

    /// What ends the hold of readers on this pass, if anything;
    /// `bound_passed`: the hold has lasted its bound.
    fn hold_end(&self, bound_passed: bool) -> Option<HoldEnd> {
        let facts = self.driver_now;
        if facts.state == DriverSetup::NotApplicable
            || facts.listed_stays
            || self.attempt != Attempt::None
        {
            Some(HoldEnd::Fact)
        } else if bound_passed {
            Some(HoldEnd::Bound)
        } else {
            None
        }
    }

    /// For a start that shows its window only when it has something to
    /// tell, and has never shown it: shows it, without the focus, when the
    /// restart rule asks, gives up, has failed or finds the camera still
    /// missing, or when the camera's set-up draws a screen that needs the
    /// user (ADR-0029). Not while quitting or launching.
    fn show_if_there_is_something_to_tell(&mut self, ctx: &egui::Context) {
        if self.ever_shown || !self.silent_start() || self.quitting || self.launching() {
            return;
        }
        let rule = matches!(
            self.restart,
            Restart::Ask | Restart::StillMissing | Restart::Failed
        ) || self.attempt == Attempt::Failed;
        // Only while the window would draw that screen: the step it shows
        // is the driver's (no other rule of the set-up's took its place).
        let setup = view_model::driver_step_needs_the_user(self.driver_now)
            && matches!(self.setup(), Some(SetupStep::Driver(_)));
        if rule || setup {
            self.show_unasked(ctx);
        }
    }

    /// Shows the window that nobody asked to see: it comes back, and the
    /// focus stays where it is (System Settings may be in front exactly
    /// because the rule asks); a show the user asked for focuses.
    fn show_unasked(&mut self, ctx: &egui::Context) {
        // A start by a camera reader is shown only by the user.
        if self.unopened_camera_start {
            return;
        }
        self.set_hidden(false);
        self.ever_shown = true;
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        self.set_window_visible(ctx, true);
        ctx.request_repaint();
    }

    /// Runs the rule at `now`; `pressed`: screen 3's button was pressed in
    /// this pass. Fires, or fails the attempt when the loop did not stop in
    /// time.
    fn decide_restart(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        reported: Option<bool>,
        pressed: bool,
    ) {
        self.restart = if view_model::restart_state(self.driver_now) {
            let facts = self.restart_facts(now, reported);
            view_model::restart(self.driver_now, facts, pressed)
        } else {
            Restart::No
        };
        match self.restart {
            Restart::Fire => self.fire(ctx, now),
            Restart::GiveUp => {
                tracing::warn!("restart: the loop did not stop in time; nothing is launched");
                self.set_attempt(Attempt::Failed);
            }
            Restart::No
            | Restart::Hold
            | Restart::Ask
            | Restart::StillMissing
            | Restart::Failed => {}
        }
    }

    /// The rule's facts at `now`, read fresh: the keeper's phase, the
    /// tray's Quit, and whether anything is unsaved.
    fn restart_facts(&mut self, now: Instant, reported: Option<bool>) -> RestartFacts {
        let facts = self.unseen(now);
        RestartFacts {
            successor: self.restart_seam.successor,
            attempt: self.attempt,
            shown: self.visible(reported) != Some(false) && self.screen.main_like(),
            frontmost: self.frontmost_now,
            quit_cuts_a_reader: quit_cuts_a_reader(facts.readers, facts.loop_exists_or_starting),
            loop_alive: view_model::loop_alive(self.keeper.view().phase) || self.demand_just_ended,
            held_long: self
                .hold_since
                .is_some_and(|since| now.saturating_duration_since(since) > HOLD_LIMIT),
            // With no settings path nothing can be written, now or later.
            saved: (!self.saved.unsaved || self.saved.path.is_none()) && !self.guide.owed,
            unseen_update: self.unseen_update(),
            install_running: self.installing.running(),
        }
    }

    /// An unattended update start whose window has never been shown.
    fn unseen_update(&self) -> bool {
        self.update_start == Some(UpdateStart::Unattended) && !self.ever_shown
    }

    /// A start that shows its window only when it has something to tell:
    /// an unattended update start, or the successor of one that was never
    /// shown; and a start by a camera reader whose window the user has not
    /// opened, which shows it only when the user does.
    fn silent_start(&self) -> bool {
        self.update_start == Some(UpdateStart::Unattended)
            || self.silent_successor
            || self.unopened_camera_start
    }

    /// The hide decision, made once by [`run`]'s creator before eframe's
    /// first show. For a silent start with a tray to reach Garim by (macOS,
    /// where the tray answers present): the window is made clear, marked
    /// hidden and never shown, and hidden; the command is taken by the
    /// first pass, after eframe has shown the window, and the clear keeps
    /// that moment from being seen (ADR-0029). Without such a tray, or on
    /// another system, the window opens as at any start, with one log
    /// line; a start by a camera reader is hidden with or without a tray
    /// (it is set only on macOS, and the user's open of Garim reaches it).
    /// Not through [`App::hide`]: at start there is nothing to clear
    /// or flush, and `hidden` alone ends the window's demand.
    ///
    /// A start that is not silent and not a restart's successor tells the
    /// driver set-up that the user asked to see the window
    /// ([`DriverSetupSeam`]'s `user_opened`); a silent start never does,
    /// also when it opens its window for want of a tray.
    fn start_unseen(&mut self, ctx: &egui::Context) {
        if !self.silent_start() {
            // A start that opens its window shown is the user's own act (a
            // plain start, or the one a pressed install makes). A restart's
            // successor is left out: it may follow the user's press of the
            // restart button, or the restart that fires by itself when
            // nothing is in the way, with nobody acting, and one start kind
            // cannot tell the two apart.
            if !self.restart_seam.successor {
                (self.driver.user_opened)();
            }
            return;
        }
        if self.system != System::Macos
            || (self.presence() != TrayPresence::Present && !self.unopened_camera_start)
        {
            tracing::info!("a silent start opens its window: nothing else reaches Garim here");
            return;
        }
        let cleared = (self.window_opaque)(false);
        if cleared == 0 {
            tracing::warn!("a start with no window: no window was made clear");
        } else {
            tracing::info!(cleared, "a start with no window");
        }
        self.cleared = cleared > 0;
        self.set_hidden(true);
        self.ever_shown = false;
        self.set_window_visible(ctx, false);
    }

    /// The restart, in this order: the attempt is recorded with its
    /// deadline at `now`; the writers are sealed; a running download is
    /// stopped (the update directory may be the successor's once the lock
    /// is released, ADR-0029); the lock is released (on
    /// a failure it is tried once: kept, the attempt fails, nothing is
    /// launched and the window stays; not kept, the window is hidden and
    /// Garim quits); after a release that succeeded, the window is hidden;
    /// the launch.
    fn fire(&mut self, ctx: &egui::Context, now: Instant) {
        // A guard: by the restart rule a pending press cannot meet a
        // restart (leaving 버전 drops it); none may begin after the release,
        // and no unattended read either.
        self.installing.pending = None;
        self.installing.unattended_read = None;
        self.set_attempt(Attempt::Launching);
        self.launch_deadline = Some(now + LAUNCH_DEADLINE);
        self.seal_writers(true);
        self.stop_download();
        if !(self.restart_seam.release)() {
            match (self.restart_seam.retake)() {
                Retake::Taken => {
                    tracing::warn!("restart: the lock was not released; nothing is launched");
                    self.fail_attempt();
                }
                Retake::Held | Retake::Unavailable => {
                    tracing::warn!("restart: the lock was not released and is not held; quitting");
                    self.quit_for_successor(ctx);
                }
            }
            return;
        }
        self.was_active = self.focused_now == Some(true);
        self.set_window_visible(ctx, false);
        tracing::info!(
            front = self.was_active,
            "restart: the lock is released; a new Garim is asked for"
        );
        let handed = if self.unseen_update() {
            Handed::BackSilent
        } else if self.was_active {
            Handed::Front
        } else {
            Handed::Back
        };
        (self.restart_seam.launch)(handed, Arc::from(waker(ctx)));
    }

    /// The window after a launch that failed with the lock retaken. A
    /// close during the launch hid it to the tray: it comes back drawing,
    /// with the focus only when it had it (not `show_window`, which always
    /// focuses). A window never shown comes back as nobody asked for it
    /// ([`App::show_unasked`]).
    fn show_after_failed_launch(&mut self, ctx: &egui::Context) {
        if !self.ever_shown {
            self.show_unasked(ctx);
            return;
        }
        self.set_hidden(false);
        self.set_window_visible(ctx, true);
        if self.was_active {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        ctx.request_repaint();
    }

    /// While launching at `now`: on the system's answer, or at the
    /// deadline, the lock is tried once. Held: a new Garim runs, and this
    /// one quits. Taken: the attempt fails and the window comes back.
    /// Unavailable: this one quits, as a start does on the same error.
    /// Before either, a pass is asked for.
    fn await_launch(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.launching() || self.quitting {
            return;
        }
        let answer = (self.restart_seam.result)();
        let late = self.launch_deadline.is_none_or(|deadline| now >= deadline);
        if answer.is_none() && !late {
            ctx.request_repaint_after(REPAINT);
            return;
        }
        let answer = match answer {
            Some(Launch::Launched) => "launched",
            Some(Launch::Refused) => "refused",
            None => "none by the deadline",
        };
        match (self.restart_seam.retake)() {
            Retake::Held => {
                tracing::info!(answer, "restart: a new Garim holds the lock; quitting");
                self.quit_for_successor(ctx);
            }
            Retake::Taken => {
                tracing::warn!(answer, "restart: no new Garim took the lock");
                self.fail_attempt();
                self.show_after_failed_launch(ctx);
            }
            Retake::Unavailable => {
                tracing::warn!(answer, "restart: the lock could not be tried; quitting");
                self.quit_for_successor(ctx);
            }
        }
    }

    /// Screen 3's button, pressed at `now`: the writers are flushed and
    /// the rule runs again in this pass, without the guards of the window
    /// and of what is in front.
    fn press_restart(&mut self, ctx: &egui::Context, now: Instant) {
        self.flush_writers();
        let reported = ctx.input(|input| input.viewport().visible());
        self.decide_restart(ctx, now, reported, true);
        // An answer given inside the launch call is acted on now, and the
        // screen follows the attempt in this same pass.
        let before = self.attempt;
        self.await_launch(ctx, now);
        if self.attempt != before {
            self.decide_restart(ctx, now, reported, false);
        }
    }

    /// The attempt becomes `next`: the hold clock starts again, an attempt
    /// ends the hold of readers after an update (in this pass, not at the
    /// next one), and the keeper is told at once what a reader may start.
    fn set_attempt(&mut self, next: Attempt) {
        self.attempt = next;
        self.hold_since = None;
        if next != Attempt::None && matches!(self.reader_hold, ReaderHold::Holding { .. }) {
            self.reader_hold = ReaderHold::Ended;
        }
        self.block_reader_starts();
    }

    /// The attempt failed and this process holds the lock: the writers may
    /// write again.
    fn fail_attempt(&mut self) {
        self.set_attempt(Attempt::Failed);
        self.launch_deadline = None;
        self.seal_writers(false);
    }

    /// Quits for good: another Garim holds, or may hold, the lock. The
    /// window is hidden in this pass, which draws nothing while launching.
    fn quit_for_successor(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        self.set_window_visible(ctx, false);
        ctx.send_viewport_cmd(ViewportCommand::Close);
        ctx.request_repaint();
    }

    /// Writes a pending choice and the guide's owed "done", once.
    fn flush_writers(&mut self) {
        self.saved.flush();
        self.guide.flush(self.saved.path.as_deref());
    }

    fn seal_writers(&mut self, sealed: bool) {
        self.saved.sealed = sealed;
        self.guide.sealed = sealed;
    }

    /// No reader may start a loop in the restart state with no attempt
    /// made, nor while launching, nor while the hold after an update
    /// stands, nor while an install is sealed; after a failure (the lock held again) and outside the
    /// state, the ordinary rule. On a change the keeper is
    /// told at once ([`App::sync_reader_starts`]), before anything else the
    /// pass does; otherwise `after_facts` tells it, and a drawn pass before
    /// it draws, each after the tray's refresh, so a tray that leaves in a
    /// pass never gives a "yes" first.
    fn block_reader_starts(&mut self) {
        let restart_block = match self.attempt {
            Attempt::None => view_model::restart_state(self.driver_now),
            Attempt::Launching => true,
            Attempt::Failed => false,
        };
        let block = restart_block
            || matches!(self.reader_hold, ReaderHold::Holding { .. })
            || self.installing.sealed;
        if block != self.blocks_reader_starts {
            self.blocks_reader_starts = block;
            self.sync_reader_starts();
        }
    }

    /// Tells the keeper the one rule for reader starts: only while a tray
    /// is present, the surface that then says what the loop sends, and
    /// nothing blocks them for a restart. First it tells the keeper whether
    /// the tray is present ([`Keeper::set_tray_present`]), on a change
    /// only, so no pass takes the keeper's lock for it otherwise; that word
    /// does not depend on whether reader starts are blocked, since it also
    /// decides the settings a loop the window keeps is handed.
    fn sync_reader_starts(&mut self) {
        let present = self.presence() == TrayPresence::Present;
        if self.tray_present_sent != Some(present) {
            self.keeper.set_tray_present(present);
            self.tray_present_sent = Some(present);
        }
        self.allow_reader_starts(present && !self.blocks_reader_starts);
    }

    /// Reads the driver's facts at `now`, once per pass, at the start of
    /// `logic` (one snapshot; on macOS before the gate opens a few loads
    /// and a clock read; never blocks or prompts), and moves the unsettled
    /// clock: it runs only while the camera system may open (under a held
    /// gate nothing may start and no look is coming, so it is cleared),
    /// starts again when the state enters or leaves `Finding`, and stops
    /// when the facts settle. Its limit is [`FINDING_LIMIT`] for `Finding`,
    /// [`UNSETTLED_LIMIT`] otherwise. The first pass that may open marks
    /// the listing count ([`App::mark_the_open`]).
    fn read_driver(&mut self, now: Instant) {
        let before = self.driver_now;
        let facts = (self.driver.facts)();
        self.driver_now = facts;
        let finding = |facts: DriverFacts| facts.state == DriverSetup::Finding;
        let unsettled = view_model::driver_unsettled(facts);
        if !unsettled || !facts.may_open || finding(before) != finding(facts) {
            self.unsettled_since = None;
            self.unsettled_long = false;
        }
        if unsettled && facts.may_open {
            let limit = if finding(facts) {
                FINDING_LIMIT
            } else {
                UNSETTLED_LIMIT
            };
            let since = *self.unsettled_since.get_or_insert(now);
            self.unsettled_long |= now.saturating_duration_since(since) > limit;
        }
        if self.cameras.listed_at_open.is_none() && facts.may_open {
            self.mark_the_open(before.may_open);
        }
    }

    /// The first pass on which the camera system may open. Where it was
    /// open from the window's first pass (Windows, Linux, an installed Mac)
    /// no listing can have been made under a held gate, and nothing has
    /// listed cameras yet: the keeper lists only when the window asks
    /// (entering Settings, a failed start), and the window has not asked
    /// before its first pass. So the count there is 0, and every listing
    /// counts. Where this pass sees the gate open after a held one, the
    /// keeper's listing count is marked, the list read so far is dropped,
    /// and, with Settings shown, a new list is asked: one asked before
    /// found the camera system held back.
    fn mark_the_open(&mut self, open_before: bool) {
        if open_before {
            self.cameras.listed_at_open = Some(0);
            return;
        }
        self.cameras.open_at(self.keeper.view().cameras_listed);
        if self.screen == Screen::Settings {
            self.keeper.list_cameras();
        }
    }

    /// Asks the driver to read the extension's state again every
    /// [`REREAD_EVERY`] at `now` while the window is not hidden, the main
    /// screen shows a setup frame and the camera system may not open
    /// (nothing else re-reads then while the window keeps no focus);
    /// otherwise the spacing starts again.
    fn reread_under_a_held_gate(&mut self, now: Instant) {
        let waiting = !self.hidden
            && self.screen == Screen::Main
            && !self.driver_now.may_open
            && self.setup().is_some();
        if !waiting {
            self.reread_since = None;
            return;
        }
        let since = *self.reread_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= REREAD_EVERY {
            (self.driver.refresh)();
            self.reread_since = Some(now);
        }
    }

    /// Whether this pass holds the "Garim Camera missing" row back
    /// ([`view_model::driver_hold`]).
    fn hold(&self) -> bool {
        view_model::driver_hold(self.access_now, self.driver_now, self.unsettled_long)
    }

    /// The facts at `now` with no picture drawn ([`Preview::unseen_facts`]),
    /// read through the hold ([`view_model::held`]) as the drawn pass's
    /// are, so the tray and the window agree on a logic-only pass.
    fn unseen(&mut self, now: Instant) -> Facts {
        let hold = self.hold();
        view_model::held(self.preview.unseen_facts(&self.keeper, now), hold)
    }

    /// What `ui` does: a hidden window draws nothing and never runs the
    /// preview's pass (no lease renewal); a shown one draws, tells the tray
    /// the facts it drew, and shows the quit question.
    ///
    /// Only a drawn pass sets `ui_ran`: a hidden one tells the tray from the
    /// same unseen facts `logic` uses, so the next `logic` may tell it again
    /// (an unchanged view is not passed on) and no poll is skipped.
    fn on_ui(&mut self, ui: &mut Ui, now: (Instant, SystemTime)) {
        // No screen is drawn once no app is left at the path.
        if let Some(at_path) = self.installing.last_window {
            self.shot_unseen();
            self.draw_last_window(ui, at_path);
            return;
        }
        let reported = ui.ctx().input(|input| input.viewport().visible());
        // While launching the window is out of sight and the lock is
        // released: no preview's pass may ask for the camera.
        if self.hidden || self.launching() {
            self.shot_unseen();
            self.preview.idle(&self.keeper, Some(false));
            self.tell_tray_unseen(now.0, reported);
        } else {
            // The rect `chrome::frame` fills, read before anything is
            // allocated: the root ui's rect grows with its content.
            let window = ui.max_rect();
            // First: before ⌘W is taken out of the input, and before this
            // pass can withhold a ring, so a click's own pass never undoes it.
            self.restore_ring(ui);
            // ⌘W does what the window's close button does, on every screen.
            // Under a dialog it does nothing, as a window showing a sheet
            // cannot be closed (the system's rule for a sheet; the red
            // button is the system's and a dialog does not hold it back);
            // the key is then left in the input.
            if self.system == System::Macos && !self.dialog_open() && take_command_w(ui) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            // Read before anything is painted, against the focus of the
            // last pass: this pass's Escape has already dropped it. An open
            // list, the language's or the camera's, takes the Escape that
            // closes it. The check on the lists is defensive: while a list
            // is open some widget holds the focus, so `focused_at_end`
            // alone keeps this Escape from going back.
            let list_open = [
                settings_view::language_select(),
                settings_view::camera_group(),
            ]
            .into_iter()
            .any(|id| select::is_open(ui.ctx(), id));
            if first_escape(ui)
                && !self.dialog_open()
                && !list_open
                && self.focused_at_end.is_none()
            {
                self.go_back(ui.ctx(), false);
            }
            // Only where it acts is the shortcut taken from the widgets. As
            // in `draw`, the app's own state keeps it from acting under a
            // dialog.
            let main = self.screen == Screen::Main && !self.dialog_open();
            if self.system == System::Macos && main && take_command_comma(ui) {
                self.set_screen(ui.ctx(), Screen::Settings);
            }
            // Set again only by a drawing of the main screen in this pass.
            self.main_seen = None;
            match (self.screen, self.setup()) {
                // A setup step shows on the main screen; the picker leaves
                // for it, so it never holds the preview then.
                (Screen::Main | Screen::Picker, Some(step)) => {
                    if self.screen == Screen::Picker {
                        self.set_screen(ui.ctx(), Screen::Main);
                    }
                    // The first pass that would have drawn the link drops
                    // the wish, so it never focuses the link when the step
                    // ends later.
                    self.return_wish = None;
                    self.settings_trip = SettingsTrip::Idle;
                    self.draw_setup(ui, step, now.0);
                }
                (Screen::Main | Screen::Picker, None) => {
                    self.setup_shown = false;
                    self.driver_shown = false;
                    self.draw_main(ui, now, reported);
                }
                (
                    Screen::Settings
                    | Screen::Story
                    | Screen::Maker
                    | Screen::Version
                    | Screen::Licences
                    | Screen::LicenceText
                    | Screen::Help,
                    _,
                ) => {
                    self.settings_trip = SettingsTrip::Idle;
                    self.draw_sub(ui, now.0);
                }
            }
            // Over everything the screen painted: the bar and the blocks
            // cover the base to the window's sides.
            chrome::edge(ui, window, self.system);
            self.ui_ran = true;
            self.focused_at_end = ui.ctx().memory(|memory| memory.focused());
            // After the screen is drawn. Unseen first: a frame that asks
            // is not the one pictured, so only a later unseen pass spoils.
            if reported == Some(false) {
                self.shot_unseen();
            }
            self.shot_pass(ui.ctx());
        }
    }

    /// Goes back one screen ([`App::back_target`]); nothing on the main
    /// screen. Back from the picker asks the focus for the link that opened
    /// it ([`ReturnWish`]), its ring withheld when `by_pointer`. Back from an
    /// information screen asks the focus, with its ring, for its row in
    /// Settings, and Back from the licence's full text for 오픈소스
    /// 라이선스' link, each only when that level was opened without the
    /// pointer and `by_pointer` is false. The level is read before
    /// [`App::set_screen`], which clears it, and the wish is set after it,
    /// which clears wishes.
    fn go_back(&mut self, ctx: &egui::Context, by_pointer: bool) {
        let left = self.screen;
        let level = usize::from(left == Screen::LicenceText);
        let by_keyboard = std::mem::take(&mut self.opened_by_keyboard[level]);
        if let Some(back) = self.back_target() {
            self.set_screen(ctx, back);
            self.return_wish = if left == Screen::Picker {
                Some(ReturnWish {
                    ring: !by_pointer,
                    to: ReturnTo::MainLink,
                })
            } else if left == Screen::LicenceText {
                (by_keyboard && !by_pointer).then_some(ReturnWish {
                    ring: true,
                    to: ReturnTo::LicenceLink,
                })
            } else {
                left.info_row()
                    .filter(|_| by_keyboard && !by_pointer)
                    .map(|row| ReturnWish {
                        ring: true,
                        to: ReturnTo::InfoRow(row),
                    })
            };
        }
    }

    /// Takes the wish; when it is for `to` and `drawn`, gives `id` the
    /// focus and records whether its ring is withheld. The wish is dropped
    /// either way, so it cannot outlive the first pass that would draw its
    /// control. Called before the paint: asked after it, egui would count
    /// the control focused from the pass before and it would never gain the
    /// focus.
    fn grant_return(&mut self, ctx: &egui::Context, to: ReturnTo, id: Id, drawn: bool) {
        let Some(wish) = self.return_wish.take() else {
            return;
        };
        if drawn && wish.to == to {
            ctx.memory_mut(|memory| memory.request_focus(id));
            self.ring_withheld = (!wish.ring).then_some(id);
        }
    }

    /// [`App::grant_return`] for the main screen's link, drawn as the
    /// controls draw it from the stored effect (what the link's node is
    /// made from) with `can_pick`, and only when `free` (no dialog open).
    fn grant_main_return(&mut self, ctx: &egui::Context, can_pick: bool, free: bool) {
        let background = self.saved.user.background;
        let drawn = controls::link_drawn(background, self.has_segmenter, can_pick) && free;
        let link = controls::background_link();
        self.grant_return(ctx, ReturnTo::MainLink, link, drawn);
    }

    /// [`App::grant_return`] for Settings' information row a return asks
    /// for, before Settings' paint; dropped under a dialog, as the main
    /// link's is.
    fn grant_info_return(&mut self, ctx: &egui::Context) {
        let Some(ReturnWish {
            to: ReturnTo::InfoRow(row),
            ..
        }) = self.return_wish
        else {
            return;
        };
        let free = self.screen == Screen::Settings && !self.dialog_open();
        let id = settings_view::info_row(row);
        self.grant_return(ctx, ReturnTo::InfoRow(row), id, free);
    }

    /// [`App::grant_return`] for 오픈소스 라이선스' link, before that
    /// screen's paint; dropped under a dialog, as the rows' is.
    fn grant_licence_return(&mut self, ctx: &egui::Context) {
        if self.return_wish.map(|wish| wish.to) != Some(ReturnTo::LicenceLink) {
            return;
        }
        let free = self.screen == Screen::Licences && !self.dialog_open();
        let id = licences_view::full_text_link();
        self.grant_return(ctx, ReturnTo::LicenceLink, id, free);
    }

    /// Shows a withheld ring again once its link has lost the focus or
    /// this pass carries a key press or typed text: a keyboard event
    /// restores the focus appearance (Chromium's `:focus-visible`). Read at
    /// the start of a drawn pass, before anything takes events from the
    /// input. A key pressed in the very pass that grants a pointer return
    /// is not seen; the ring then comes back at the next key.
    fn restore_ring(&mut self, ui: &Ui) {
        let Some(id) = self.ring_withheld else {
            return;
        };
        let focused = ui.ctx().memory(|memory| memory.focused()) == Some(id);
        let keyed = ui.input(|input| {
            let key =
                |event: &Event| matches!(event, Event::Key { pressed: true, .. } | Event::Text(_));
            input.events.iter().any(key)
        });
        if !focused || keyed {
            self.ring_withheld = None;
        }
    }

    /// The screen back goes to: the picker returns to the main screen, the
    /// only one that opens it; every other screen as [`Screen::back`] says.
    fn back_target(&self) -> Option<Screen> {
        match self.screen {
            Screen::Picker => Some(Screen::Main),
            screen => screen.back(),
        }
    }

    /// A drawn pass of the main screen: the preview's pass, the tray told
    /// what it drew, the quit question, and a pass asked for at the
    /// camera's pace.
    fn draw_main(&mut self, ui: &mut Ui, now: (Instant, SystemTime), reported: Option<bool>) {
        // Taken before `draw`, whose Settings button may change the screen:
        // this pass did run the preview's pass, so its tray says so.
        let wanted = self.wanted(reported);
        self.window_asked = true;
        // Where a setting needs the window shown (`platform::needs_shown`),
        // a pass drawn while the toolkit reports the window not visible does
        // not count as shown: the logic pass before it said "not shown", and
        // the last call would otherwise flip the loop's settings back twice
        // a frame. With no switch on, such a pass counts as shown, so a
        // wrong report of the toolkit's cannot take the camera away.
        let needs = platform::needs_shown(self.system);
        let gated = needs.as_is || needs.covering_off;
        let count_shown = !(gated && self.visible(reported) == Some(false));
        // The drawing tells the keeper the window is shown, which hands a
        // loop its settings: the tray's word of this pass goes first,
        // because it may be that no logic-only pass has told it since the
        // window's demand ended. `after_facts` refreshes and tells again:
        // the refresh is throttled and the keeper is told only of a change.
        if let Some(tray) = self.tray.as_mut() {
            tray.refresh(now.0);
        }
        self.sync_reader_starts();
        let shown = self.draw(ui, now, count_shown);
        self.after_facts(&shown.facts, wanted, now.0, self.setup());
        self.quit_question_dialog(ui.ctx(), now.0);
        // `notice_drawn_at` was set by this pass's drawing (`note_main`).
        let notice = self.notice_drawn_at.is_some();
        if view_model::camera_pace(&shown.facts, self.bare_may_be_sent(), notice) {
            ui.ctx().request_repaint_after(REPAINT);
        }
    }

    /// Whether the settings the window holds now let a bare face be sent:
    /// "show as is", or covering off ([`keeper::bare_may_be_sent`]). Either
    /// can bring a bare-frame status with the next frame, so the screen keeps
    /// the camera's pace.
    fn bare_may_be_sent(&self) -> bool {
        keeper::bare_may_be_sent(&self.pipeline_settings())
    }

    /// A drawn pass of the main screen showing `step` at `now`, which
    /// towards the keeper is a hidden window's, as Settings' is: the first
    /// such pass after a main view ends the window's demand, no pass runs
    /// [`Preview::pass`], and the tray is told the unseen facts with the
    /// window asking for no loop. The driver is asked for a new read on
    /// the first pass of checking or the Garim Camera step and on a regained focus
    /// ([`App::refresh_on_show`]). The step's button acts as
    /// [`App::take_step_button`] says, and a remembered "open System
    /// Settings" is acted on ([`App::open_when_approval_is_awaited`]),
    /// neither under a dialog (by the app's own state, as in
    /// [`App::draw`]). Only a waiting frame asks for a pass, for its ring
    /// ([`App::waiting`]); otherwise nothing moves here, and `on_logic`'s
    /// poll and the wakes of the access and the driver bring the next.
    fn draw_setup(&mut self, ui: &mut Ui, step: SetupStep, now: Instant) {
        if !std::mem::replace(&mut self.setup_shown, true) {
            self.preview.idle(&self.keeper, Some(false));
        }
        self.refresh_on_show(step);
        let facts = self.unseen(now);
        let progress = view_model::setup_progress(step, self.driver_now);
        let shown = (step, progress, self.layout);
        let waiting = self.waiting(ui.ctx(), step, now);
        let still_missing = self.still_missing();
        if step == SetupStep::Driver(DriverStep::StillMissing)
            && still_missing == StillMissingStep::FixFirst
        {
            self.step_one_drawn = true;
        }
        let (bar, step_output) = paint_setup(
            ui,
            self.system,
            &self.strings,
            shown,
            still_missing,
            waiting,
        );
        if bar.close_clicked {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if bar.settings_clicked && self.quit_question.is_none() {
            self.set_screen(ui.ctx(), Screen::Settings);
        }
        if bar.help_clicked && self.quit_question.is_none() {
            self.set_screen(ui.ctx(), Screen::Help);
        }
        if !self.dialog_open() {
            if step_output.primary_clicked {
                self.take_step_button(ui.ctx(), step, now);
            }
            self.open_when_approval_is_awaited(step, now);
        }
        self.after_facts(&facts, false, now, self.setup());
        self.quit_question_dialog(ui.ctx(), now);
    }

    /// Asks the driver for a new read of the extension's state when this
    /// drawn pass of `step` is the first to show checking or the Garim
    /// Camera step (from the main view or the camera access step), or when
    /// it finds the window focused after
    /// some pass since the last such drawn pass, drawn or logic-only, found
    /// it unfocused or could not tell (the user may come back from System
    /// Settings). A hidden window and a logic-only pass never come here.
    fn refresh_on_show(&mut self, step: SetupStep) {
        let driver_kind = step != SetupStep::CameraAccess;
        let shown_before = std::mem::replace(&mut self.driver_shown, driver_kind);
        let focused = self.focused_now == Some(true);
        let regained = self.focus_lost && focused;
        self.focus_lost = !focused;
        if driver_kind && (!shown_before || regained) {
            (self.driver.refresh)();
        }
    }

    /// The step's button was pressed at `now` on `step`: the camera access
    /// step asks for camera access and reads the status at once, so an answer given
    /// inside the request, which wakes nobody, is seen; install and try
    /// again ask the driver to install Garim Camera and remember to open
    /// System Settings once approval is awaited; still off opens the
    /// switch's pane; the unreadable screen's try again asks the driver
    /// only for a new read of the extension's state; restart Garim and
    /// move to Applications quit, and ask the quit question first while
    /// an application is known to read Garim Camera; the
    /// still-missing screen opens the switch's pane at its first step and
    /// quits at its second ([`App::still_missing`]).
    fn take_step_button(&mut self, ctx: &egui::Context, step: SetupStep, now: Instant) {
        match step {
            SetupStep::CameraAccess => {
                (self.access.request)();
                self.read_access_now();
            }
            SetupStep::Driver(DriverStep::Install | DriverStep::Failed) => {
                (self.driver.request)();
                self.open_after_request = Some(now);
            }
            SetupStep::Driver(DriverStep::SwitchOn) => {
                (self.open)(Address::CameraExtensionSettings);
            }
            SetupStep::Driver(DriverStep::Unreadable) => {
                (self.driver.refresh)();
            }
            // A restart quits this Garim: where a quit would cut an app's
            // video, the press asks the quit question instead, and "Quit
            // anyway" then quits without a restart.
            SetupStep::Driver(DriverStep::RestartGarim) => {
                let facts = self.unseen(now);
                if quit_cuts_a_reader(facts.readers, facts.loop_exists_or_starting) {
                    self.quit_from_tray(ctx, now);
                } else {
                    self.press_restart(ctx, now);
                }
            }
            SetupStep::Driver(DriverStep::StillMissing) => match self.still_missing() {
                StillMissingStep::FixFirst => (self.open)(Address::CameraExtensionSettings),
                StillMissingStep::Reopen => self.quit_from_tray(ctx, now),
            },
            SetupStep::Driver(DriverStep::MoveToApplications | DriverStep::RestartFailed) => {
                self.quit_from_tray(ctx, now);
            }
            SetupStep::Checking
            | SetupStep::Driver(
                DriverStep::RestartMac | DriverStep::Blocked | DriverStep::Finding,
            ) => {}
        }
    }

    /// Opens the switch's pane once, on the first drawn pass of the still-off
    /// screen at `now` within [`OPEN_AFTER_REQUEST_LIMIT`] of the request
    /// that install or try again made (the system reports that approval is
    /// awaited about a tenth of a second after it, ui-spec 4.1). Nothing is
    /// opened for a request whose screen turned to still-off only after
    /// that limit, after the window was hidden, or after it left the main
    /// screen: the remembered open is forgotten then
    /// ([`App::read_setup`], [`App::hide`], [`App::set_screen`]). A
    /// request that failed at once keeps it until the limit, so an
    /// approval awaited within it still opens the pane.
    fn open_when_approval_is_awaited(&mut self, step: SetupStep, now: Instant) {
        let within = self
            .open_after_request
            .is_some_and(|asked| now.saturating_duration_since(asked) <= OPEN_AFTER_REQUEST_LIMIT);
        if step == SetupStep::Driver(DriverStep::SwitchOn) && within {
            self.open_after_request = None;
            (self.open)(Address::CameraExtensionSettings);
        }
    }

    /// A drawn pass of Settings, an information screen or Help at `now`, which towards the keeper
    /// is a hidden window's: the first such pass after the main screen
    /// ends the window's demand, and every pass paints from the facts with
    /// no picture. The tray is told those facts with the window asking for
    /// no loop. A pass is asked for at the camera's pace while an
    /// application reads Garim Camera or a loop is live: a frame, a bare
    /// one included, can be sent only while a loop is live, and a reader
    /// may hold the last one, so the warning must not wait. With no loop
    /// and no reader, `on_logic`'s poll is enough.
    ///
    /// What the user did in the list, and what was asked on 만든이, 버전 or
    /// 오픈소스 라이선스, is taken only when no dialog was open as the pass
    /// began (as in `draw`, the app's own state decides: egui blocks the
    /// layer under a modal only from the pass after the one that first
    /// shows it). Those screens' action is taken before the bar's Back
    /// ([`App::take_about`]); the list's after the dialogs ran, so a
    /// confirmation asked for here is first shown in the next pass. Those
    /// screens' action is also dropped in the pass that releases a press
    /// the pointer guard marked ([`App::pointer_guard`]). A return's focus
    /// for Settings' row, and for 오픈소스 라이선스' link to the full text,
    /// is granted before the paint ([`App::grant_info_return`],
    /// [`App::grant_licence_return`]).
    fn draw_sub(&mut self, ui: &mut Ui, now: Instant) {
        if std::mem::take(&mut self.left_main) {
            self.preview.idle(&self.keeper, Some(false));
        }
        let guarded = self.pointer_guard(ui);
        self.grant_info_return(ui.ctx());
        // Before the paint: a focus asked for after it is not gained in
        // this pass.
        self.grant_licence_return(ui.ctx());
        let facts = self.unseen(now);
        // The list is read, and the group's items built, once in this pass:
        // the view draws them and a click is mapped over the very same
        // items, so a list landing between the two cannot shift a pick.
        self.cameras.refresh(&self.keeper, facts.cameras_listed);
        let items = (self.screen == Screen::Settings
            && self.cameras.group_shown(&self.saved.camera))
        .then(|| {
            let list = self.cameras.list.as_deref();
            settings_view::camera_items(&self.strings, list, &self.saved.camera)
        });
        // The loop that runs was started on another choice than the stored
        // one. `loop_exists_or_starting` stands for the keeper's
        // `Phase::Running` here: while a start runs, nothing is outdated.
        let note = facts.loop_exists_or_starting && facts.camera_outdated;
        let camera = items.as_ref().map(|items| CameraSection { items, note });
        let update = self.update_look();
        self.carry_list_wish(ui.ctx());
        let user = self.saved.user;
        let strings = (&self.strings, &self.language);
        let enabled = !self.dialog_open();
        // How Garim updates by itself is said under 자동 업데이트 only where
        // it is true: the system calls for it and this copy may check
        // unasked (an installed release build).
        let note = (platform::auto_update_note(self.system) && self.unasked_seen == Some(true))
            .then_some(settings_view::AUTO_UPDATE_NOTE_ID);
        let shown = (&user, camera, enabled, note, self.covering);
        let screen = self.screen;
        let (bar, list, asked) = paint_sub(
            ui,
            self.system,
            strings,
            screen,
            &facts,
            shown,
            update.as_ref(),
        );
        self.take_focus_wishes(ui.ctx(), items.is_some());
        let blocked = self.dialog_open();
        if bar.close_clicked {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if let Some(action) = asked.filter(|_| !blocked && !guarded) {
            self.take_about(ui.ctx(), action);
        }
        if bar.back_clicked && !blocked {
            self.go_back(ui.ctx(), bar.back_by_pointer);
        }
        self.after_facts(&facts, false, now, self.setup());
        self.quit_question_dialog(ui.ctx(), now);
        self.confirm_dialog(ui.ctx(), now);
        if !blocked {
            self.take_settings(ui.ctx(), list, items.as_ref(), now);
        }
        if view_model::camera_pace(&facts, self.bare_may_be_sent(), false) {
            ui.ctx().request_repaint_after(REPAINT);
        }
    }

    /// Before Settings' paint, one step of [`StartScreen::LanguageList`] or
    /// [`StartScreen::CameraList`] per drawn pass: first the wish's select
    /// takes the focus (it brings itself into view, which the list lands in
    /// the next pass; the camera's is drawn only once a listing shows its
    /// group, and the clicks below wait for it within the bound); then, in
    /// each pass while the window has the system's focus (the select acts
    /// only then) and the list is not open, it is clicked as an
    /// accessibility Click clicks it. The wish ends once the list is open,
    /// after [`LIST_WISH_PASSES`] passes, or under a dialog, where the
    /// select would refuse. [`StartScreen::LanguageRow`]'s wish asks, in
    /// each pass, the language group to scroll itself into view, and ends
    /// once a pass found it wholly in view, at the same bound, or under a
    /// dialog.
    fn carry_list_wish(&mut self, ctx: &egui::Context) {
        self.list_wish = match self.list_wish.take() {
            _ if self.dialog_open() => None,
            Some(ListWish::Focus { select }) => {
                ctx.memory_mut(|memory| memory.request_focus(select));
                Some(ListWish::Open { select, passes: 1 })
            }
            Some(ListWish::Open { select, .. }) if select::is_open(ctx, select) => None,
            Some(ListWish::Open { passes, .. }) if passes >= LIST_WISH_PASSES => None,
            Some(ListWish::Reveal { passes })
                if passes > 0 && settings_view::language_group_shown(ctx) =>
            {
                None
            }
            Some(ListWish::Reveal { passes }) if passes >= LIST_WISH_PASSES => None,
            Some(ListWish::Reveal { passes }) => {
                settings_view::reveal_language_group(ctx);
                Some(ListWish::Reveal { passes: passes + 1 })
            }
            Some(ListWish::End { passes }) if passes > 0 && settings_view::end_shown(ctx) => None,
            Some(ListWish::End { passes }) if passes >= LIST_WISH_PASSES => None,
            Some(ListWish::End { passes }) => {
                settings_view::reveal_end(ctx);
                Some(ListWish::End { passes: passes + 1 })
            }
            Some(ListWish::Open { select, passes }) => {
                if ctx.input(|input| input.focused) {
                    let click = egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Click,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        target_node: select.accesskit_id(),
                        data: None,
                    };
                    let event = egui::Event::AccessKitActionRequest(click);
                    ctx.input_mut(|input| input.events.push(event));
                }
                Some(ListWish::Open {
                    select,
                    passes: passes + 1,
                })
            }
            None => None,
        };
    }

    /// After a sub-screen's paint: the camera select's field takes the
    /// focus asked for by 카메라 선택 once it is drawn (`camera_shown`); it
    /// brings itself into view in the next pass, as a control the keyboard
    /// focuses does, and its list stays closed. On Settings, a listing that
    /// shows no group ends the wish there, so a later listing that shows
    /// one does not take the focus from wherever the user has gone.
    fn take_focus_wishes(&mut self, ctx: &egui::Context, camera_shown: bool) {
        if camera_shown && std::mem::take(&mut self.focus_camera_group) {
            let field = settings_view::camera_group();
            ctx.memory_mut(|memory| memory.request_focus(field));
        }
        let listed = self.cameras.listed_since_open(self.cameras.seen);
        if self.screen == Screen::Settings && listed && !camera_shown {
            self.focus_camera_group = false;
        }
    }

    /// Takes what was asked on 만든이, 버전 or 오픈소스 라이선스: an address
    /// goes to the opener; a press of 지금 확인 is counted and asks for one
    /// check; a press of 지금 설치 goes to [`App::ask_install`]; the link to
    /// the licence's full text opens it, recording how
    /// (the second level of [`App::go_back`]'s return) and, when by the
    /// pointer, arming the guard as a row of Settings does. Taken before
    /// the bar's Back in the same pass, so a press in the pass that goes
    /// back is not lost; a link press and a Back in one pass open the text
    /// and leave it at once, which is harmless.
    fn take_about(&mut self, ctx: &egui::Context, action: AboutAction) {
        match action {
            AboutAction::Open(address) => (self.open)(address),
            // The place a press of 지금 확인 asks; it carries the setting
            // as it stands, which a press does not need to pass the gate.
            AboutAction::CheckForUpdates => {
                self.end_outcome(true);
                self.update_presses = self.update_presses.wrapping_add(1);
                (self.updates.ask_update)(Trigger::Press, self.auto_on());
            }
            AboutAction::InstallNow => {
                self.end_outcome(true);
                self.ask_install();
            }
            AboutAction::OpenLicenceText { by_pointer } => {
                self.set_screen(ctx, Screen::LicenceText);
                // After `set_screen`, which clears both.
                self.opened_by_keyboard[1] = !by_pointer;
                if by_pointer {
                    let time = ctx.input(|input| input.time);
                    self.guard_until = Some(time + POINTER_GUARD);
                }
            }
        }
    }

    /// One pass of the pointer guard ([`POINTER_GUARD`]), in every drawn
    /// pass of a sub-screen: a primary press made, by this pass's input
    /// time, before the guard's end marks the press; the pass that carries
    /// its release drops the body's action (it is the click), and the
    /// release clears the mark after it was read. A press and its release
    /// in one pass are marked and dropped in that pass. Whether this pass's
    /// action is dropped.
    fn pointer_guard(&mut self, ui: &Ui) -> bool {
        let (time, down, up) = ui.input(|input| {
            let pointer = &input.pointer;
            (
                input.time,
                pointer.primary_pressed(),
                pointer.primary_released(),
            )
        });
        if down && self.guard_until.is_some_and(|end| time < end) {
            self.guarded_press = true;
        }
        let dropped = self.guarded_press && up;
        if up {
            self.guarded_press = false;
        }
        dropped
    }

    /// The update row for this pass of 버전, from the logic pass's read of
    /// the check: the look of this run's last check, whatever visit it came
    /// in, and whether its result node is live. `None` (no row) off 버전
    /// and while the state is [`UpdateState::Unavailable`], which never
    /// changes once the handle is built.
    /// The first pass of a visit keeps the key of what it shows; a result
    /// with that key is not announced, any other is.
    fn update_look(&mut self) -> Option<ResultShown> {
        if self.screen != Screen::Version {
            return None;
        }
        let (state, finished) = (self.seen.0.clone(), self.seen.1);
        let look = match state {
            UpdateState::Unavailable => return None,
            UpdateState::Idle => UpdateLook::Idle,
            UpdateState::Checking => UpdateLook::Checking,
            UpdateState::UpToDate => UpdateLook::UpToDate,
            UpdateState::Newer { version, released } => UpdateLook::Newer { version, released },
            // A file a compiled-in key verified and this version cannot
            // read: the two kinds only the reader's verified half returns.
            UpdateState::Failed(
                crate::updater::FailureKind::Format | crate::updater::FailureKind::TooOldToRead,
            ) => UpdateLook::CannotRead,
            UpdateState::Failed(_) => UpdateLook::Failed,
        };
        let key = ResultKey {
            kind: LookKind::of(&look),
            presses: self.update_presses,
            finished,
        };
        let entry = *self.update_at_entry.get_or_insert(key);
        let (install_live, checks_moved) = self.install_at_visit();
        // Under an install state the checking line is announced once 지금
        // 확인 was pressed during this visit, so a scheduled check after such
        // a press is announced too; before any press it says nothing.
        let live = match self.install_shown {
            InstallShown::Nothing => key != entry,
            _ => checks_moved,
        };
        let shown = ResultShown {
            look,
            presses: self.update_presses,
            finished,
            live,
            note: self.update_note(),
            install: self.install_shown,
            install_presses: self.install_presses,
            install_changes: self.install_changes,
            install_live,
            leaving_note: self.installing.leaving_stops(),
            setup_line: self.setup_line,
            outcome: self.take_outcome_seen(),
            // The rule, not the strip's close: the line stands always.
            cannot_update: self.cannot_update_here(),
        };
        self.tell_untold(&shown);
        Some(shown)
    }

    /// 버전 drawn with the line for an announced install that did not
    /// happen ([`info_view::tells`]) has told the user only in a pass in
    /// which the viewport does not report the window invisible, the window
    /// has the input focus and the session is not locked; the last two are
    /// read from the same sources as `Rows::focused` and `Rows::not_locked`
    /// in `setup_rows` (`window/app/install.rs`). A dialog open over the
    /// screen does not prevent it: the line is drawn under the dialog's
    /// dim. Then the strip's sentence for it ends.
    fn tell_untold(&mut self, shown: &ResultShown) {
        let seen = self.reported_now != Some(false)
            && self.focused_now == Some(true)
            && !self.keeper.locked();
        let untold = self.windows_install.untold();
        if seen && untold.is_some_and(|version| info_view::tells(shown, version)) {
            self.windows_install.told();
        }
    }

    /// The installer's outcome for this drawing of 버전, marked as seen: from
    /// its first drawing it lasts until [`App::end_outcome`].
    fn take_outcome_seen(&mut self) -> Option<Token> {
        self.outcome_seen |= self.outcome.is_some();
        self.outcome
    }

    /// The installer's outcome is said no more in this run: at a press of
    /// either button (`pressed`), and once it was drawn, when 버전 is left
    /// or the window hidden. Nothing of it is stored.
    fn end_outcome(&mut self, pressed: bool) {
        if pressed || self.outcome_seen {
            self.outcome = None;
        }
    }

    /// The install key of this pass of 버전, computed on every pass whatever
    /// the line shows and kept at the visit's first: whether it moved off
    /// that first key (a state's line is then announced), and whether the
    /// presses of 지금 확인 moved since the visit began.
    fn install_at_visit(&mut self) -> (bool, bool) {
        let key = InstallKey {
            shown: self.install_shown,
            changes: self.install_changes,
            presses: self.install_presses,
            checks: self.update_presses,
        };
        let entry = *self.install_at_entry.get_or_insert(key);
        (key != entry, key.checks != entry.checks)
    }

    /// Sets what 버전 shows of a newer version's install; a value that
    /// differs from the one shown counts as a change, so its line is a new
    /// node.
    fn set_install_shown(&mut self, shown: InstallShown) {
        if shown != self.install_shown {
            self.install_shown = shown;
            self.install_changes = self.install_changes.wrapping_add(1);
        }
    }

    /// The place a press of 지금 설치 is handled: it is counted, so the
    /// line it answers is announced again. Under an offer, or after a
    /// download failed in passing, it starts the found version's download
    /// and shows it in the same pass; a state a development build planted
    /// is not overwritten and reaches no client. On `Ready` (or
    /// `ReadyHeld`) it drops an outstanding unattended read and begins a
    /// pending press at the pass's instant, which reads the extension
    /// afresh before anything is sealed.
    fn ask_install(&mut self) {
        self.install_presses = self.install_presses.wrapping_add(1);
        if !self.install_follows {
            return;
        }
        if self.host == Host::WindowsOffered {
            self.ask_windows_install();
            return;
        }
        match self.install_shown {
            InstallShown::Offered(_) | InstallShown::FetchFailed(InstallRetry::Again, _) => {
                // Set here, in the press's path, and only by the call that
                // started the download: one press, one hand-on, and a
                // download Garim started by itself is never marked.
                if self.start_download() {
                    self.installing.pressed_download = true;
                }
                self.show_install();
            }
            InstallShown::Ready(_) | InstallShown::ReadyHeld(_) => {
                // The one place a press outranks the unattended path.
                if self.installing.unattended_read.take().is_some() {
                    tracing::debug!(
                        why = "press",
                        "update install: an unattended read was dropped"
                    );
                }
                if let Some(now) = self.now_of_pass {
                    self.begin_pending(false, now);
                }
            }
            _ => {}
        }
    }

    /// A press of 지금 설치 on Windows: under an offer, or after a fetch that
    /// failed in passing, the download, after a sweep of the update
    /// directory ([`App::pass_download_sweep`]); on a ready file, or after
    /// a start that installed nothing, a press for the Setup machine, which
    /// the next logic pass takes ([`App::pass_setup`]).
    fn ask_windows_install(&mut self) {
        match self.install_shown {
            InstallShown::Offered(_) | InstallShown::FetchFailed(InstallRetry::Again, _) => {
                if !self.windows_install.busy() {
                    self.download_sweep = install::DownloadSweep::AwaitStart { pressed: true };
                }
            }
            InstallShown::Ready(_)
            | InstallShown::ReadyHeld(_)
            | InstallShown::Failed(InstallRetry::Again, _) => self.setup_pressed = true,
            _ => {}
        }
    }

    /// What 버전 says about who asks: only a press where the automatic
    /// check is not in effect; Garim itself while the check at start has
    /// passed or not yet finished; and that this copy does not check by
    /// itself when that check said no (a development build's says no). A
    /// copy whose unasked check is fixed for the run (Windows) by that
    /// answer alone.
    fn update_note(&self) -> UpdateNote {
        if !self.auto_on() {
            return UpdateNote::Pressed;
        }
        match self.unasked_seen {
            Some(true) => return UpdateNote::Automatic,
            Some(false) => return UpdateNote::NotByItself,
            None => {}
        }
        match self.verdict_seen {
            SelfVerdict::Passed { .. } | SelfVerdict::Pending => UpdateNote::Automatic,
            SelfVerdict::Off(_) => UpdateNote::NotByItself,
        }
    }

    /// Whether the quit question or the confirmation is open.
    fn dialog_open(&self) -> bool {
        self.quit_question.is_some() || self.confirm.is_some()
    }

    /// Applies what the user did in the Settings list at `now`: a choice as
    /// the controls' choices are applied, 그대로 보여주기 as a question
    /// (shown from the next pass, which is asked for now), an information
    /// row as a move to its screen, a camera picked in the group as the choice of
    /// `items` (the items drawn in this pass) at its index. A choice asks
    /// for another pass.
    fn take_settings(
        &mut self,
        ctx: &egui::Context,
        list: SettingsOutput,
        items: Option<&CameraItems>,
        now: Instant,
    ) {
        let picked = list.camera.zip(items);
        if let Some(choice) = picked.and_then(|(index, items)| view_model::choice_at(index, items))
        {
            self.choose_camera(choice, now);
        }
        if let Some(next) = list.chosen {
            self.choose(next, now);
            // The list lays its rows out from the settings as the pass
            // began: a choice's dependent rows show in the next pass.
            ctx.request_repaint();
        }
        if list.ask_as_is {
            self.confirm = Some(Confirm {
                focus_pending: true,
                arming: Arming::NotShown,
            });
            ctx.request_repaint();
        }
        if let Some((row, by_pointer)) = list.opened {
            self.set_screen(ctx, Screen::of(row));
            // After `set_screen`, which clears both.
            self.opened_by_keyboard[0] = !by_pointer;
            if by_pointer {
                let time = ctx.input(|input| input.time);
                self.guard_until = Some(time + POINTER_GUARD);
            }
        }
    }

    /// What the window is: hidden counts as not visible, whatever the
    /// system reports.
    fn visible(&self, reported: Option<bool>) -> Option<bool> {
        if self.hidden { Some(false) } else { reported }
    }

    /// Whether the window asks for a loop: exactly when it shows the main
    /// screen with no setup step and is shown, which is when its passes
    /// renew the keeper's lease. Settings and its screens, Help, a setup step,
    /// a launch under way and a sealed install ask for none.
    fn wanted(&self, reported: Option<bool>) -> bool {
        self.screen.main_like()
            && !self.launching()
            && !self.installing.sealed
            && self.setup().is_none()
            && self.visible(reported) != Some(false)
    }

    /// No tray: `Absent`; else what the tray knows of its icon.
    fn presence(&self) -> TrayPresence {
        self.tray
            .as_ref()
            .map_or(TrayPresence::Absent, TrayState::presence)
    }

    /// The red button or ⌘W ([`take_command_w`]) asked to close.
    /// Goes ahead when a quit is under way or nothing could show the window
    /// again; otherwise the window is hidden. eframe honours `CancelClose`
    /// from a logic-only pass too (`epi_integration.rs`,
    /// `update_logic_only`), so a minimised window closed from the Dock
    /// hides as well.
    ///
    /// A close that goes ahead cannot be undone (eframe cancels a close
    /// only on a `CancelClose` in the same pass, sent only below), so it
    /// begins the keeper's stop here, sets `quitting` so that a tray Open
    /// later in this pass cannot show the window again, and hides the
    /// window: eframe applies the pass's commands before it calls
    /// `on_exit`, which then waits for the stop with nothing on screen.
    ///
    /// A close that would quit while an app is known to read Garim Camera
    /// (read from the facts at `now`) is cancelled and the quit question
    /// is asked instead ([`App::ask_quit`]); "Quit anyway" then sends the
    /// close again.
    fn on_close_request(&mut self, ctx: &egui::Context, now: Instant) {
        // In this order: a quit under way passes (the install's own exit
        // sends a Close); the last window's close is the machine's to see,
        // before the rule below would quit for want of a tray; then a close
        // that would cut a reader asks; then the install hears a close that
        // quits.
        if !self.quitting && self.installing.last_window.is_some() {
            self.installing.last_window_closed = true;
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            return;
        }
        let quits = close_action(self.presence()) == CloseAction::Quit;
        if !self.quitting && quits {
            let facts = self.unseen(now);
            if quit_cuts_a_reader(facts.readers, facts.loop_exists_or_starting) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.ask_quit(ctx, facts.garim_camera_app.as_ref(), QuitAsked::Close);
                return;
            }
            self.close_quits_install(ctx);
        }
        if self.quitting || quits {
            self.quitting = true;
            self.keeper.begin_quit();
            self.set_window_visible(ctx, false);
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        self.hide(ctx);
    }

    /// The one place `hidden` changes: a change to shown begins a showing,
    /// a change to hidden ends it (both taken by the next
    /// [`App::pass_setup`], the end first); setting the value it has
    /// changes nothing.
    fn set_hidden(&mut self, hidden: bool) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        if hidden {
            // A showing not yet taken ends unseen: a hidden window holds no
            // chance of a notice (a start with no window among them).
            self.showing_began = false;
            self.showing_ended = true;
        } else {
            self.showing_began = true;
        }
    }

    /// Hides the window to the tray and ends its demand in this pass, and
    /// writes a pending choice once: a hidden window may never be shown
    /// again before the session ends.
    fn hide(&mut self, ctx: &egui::Context) {
        self.set_hidden(true);
        self.quit_question = None;
        self.confirm = None;
        self.refocus_face_lost = false;
        self.focus_camera_group = false;
        self.list_wish = None;
        self.return_wish = None;
        self.ring_withheld = None;
        self.opened_by_keyboard = [false; 2];
        self.guard_until = None;
        self.guarded_press = false;
        self.open_after_request = None;
        self.update_at_entry = None;
        self.install_at_entry = None;
        self.end_outcome(false);
        self.set_window_visible(ctx, false);
        self.preview.idle(&self.keeper, Some(false));
        self.saved.flush();
        self.guide.flush(self.saved.path.as_deref());
    }

    /// Shows the window and brings it to the front. The order is
    /// LinuxBroadcast's (`crates/app/src/ui/mod.rs`): winit's macOS
    /// `focus_window` does nothing for a minimised or invisible window
    /// (`window_delegate.rs`), so both are undone before `Focus`, and
    /// egui-winit applies commands in order.
    fn show_window(&mut self, ctx: &egui::Context) {
        self.set_hidden(false);
        self.ever_shown = true;
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        self.set_window_visible(ctx, true);
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// Shows or hides the window. A hide is sent with the system's
    /// animation switched off and a show with it switched back on: the pass
    /// that hides paints nothing (on macOS that shows the window's fill, the
    /// clear colour), and the system would otherwise fade that empty window
    /// for about a fifth of a second. The property is set now;
    /// eframe applies the command after this pass's paint. A show first
    /// makes the window opaque, every time: a start with no window left it
    /// clear ([`App::start_unseen`]), and a shown window that stayed clear
    /// would show nothing, so a show that makes no window opaque while one
    /// is clear is warned of. A hide leaves the opacity as it is.
    fn set_window_visible(&mut self, ctx: &egui::Context, visible: bool) {
        if visible {
            let restored = (self.window_opaque)(true);
            if restored > 0 {
                self.cleared = false;
            } else if self.cleared {
                tracing::warn!("a window was shown but none was made opaque");
            }
        } else {
            // Here: every way of hiding passes this way (the hide to the
            // tray, the restart, the hand-over, the install's), a hidden
            // window is not reported by the toolkit, and a close and the
            // tray's Open can land in one pass.
            self.settings_trip = SettingsTrip::Idle;
        }
        (self.animate_window)(visible);
        ctx.send_viewport_cmd(ViewportCommand::Visible(visible));
    }

    /// Handles the tray's events in order. A quit that goes ahead ends the
    /// drain: an Open after it cannot undo it. Open and Settings each name
    /// the screen they show, so neither depends on the screen the window
    /// was hidden on; the quit question, if open, stays on top of
    /// it. Settings is set here, in `logic`, so the same frame's `ui` draws
    /// it: no main-screen pass, and so no loop, comes in between.
    fn drain_tray(&mut self, ctx: &egui::Context, now: Instant) {
        let events = self.tray.as_mut().map(TrayState::events);
        for event in events.unwrap_or_default() {
            if self.quitting {
                break;
            }
            match event {
                // While launching, and after an install's hand-over, nothing
                // shows the window or Settings again: no settings may be
                // written after the release, and no input of the window
                // exists after the hand-over.
                TrayEvent::Open | TrayEvent::Settings | TrayEvent::Help
                    if self.launching() || self.installing.handed_over => {}
                TrayEvent::Open => self.show_on(ctx, Screen::Main),
                TrayEvent::Settings => self.show_on(ctx, Screen::Settings),
                TrayEvent::Help => self.show_on(ctx, Screen::Help),
                TrayEvent::Quit => self.tray_quit(ctx, now),
            }
        }
    }

    /// The user opened Garim again while it runs ([`platform::on_reopen`]):
    /// a window hidden to the tray is shown on the main screen, as the
    /// tray's Open does (which starts the preview's camera); a visible or
    /// minimised one is brought forward on the screen it shows, which a
    /// reopen never changes. Several notices before a pass act once.
    ///
    /// A pass that had notices logs one INFO line, `opened again`, whose
    /// `answer` says what this handler decided: `main-screen` (the window
    /// was hidden), `in-place` (it was brought forward where it is) or
    /// `ignored` (below).
    ///
    /// The notices are dropped, and nothing is done but the log line, in a
    /// pass that had a close request (`closing`) and while quitting. A
    /// close in the same pass wins, as in the two egui applications that
    /// take this route
    /// (HasteClip, Mister Download Manager: the reopen's show and the
    /// close's hide meet in one frame and the hide is applied last); the
    /// tray's own Open keeps its place after the close. "Quitting" is
    /// [`App::quitting`]: the tray's Quit, or a close, that went ahead. A
    /// close with no tray drops the notices as a close request; Cmd-Q and
    /// the system's Quit do not set `quitting`, so a reopen in such a pass
    /// sends the show commands to a window that is closing, which is
    /// expected to change nothing (no `CancelClose` is sent), and logs
    /// `in-place` while the window is closing; this is not tested (a
    /// hands-on row).
    fn drain_opened_again(&mut self, ctx: &egui::Context, closing: bool) {
        let asked = self.opened_again.try_iter().count() > 0;
        if !asked {
            return;
        }
        let ignored = self.quitting || closing || self.launching() || self.installing.handed_over;
        // A reopen that is acted on is the user's show: first of all.
        if !ignored {
            self.open_camera_start(ctx);
        }
        // Every notice is a demand before the hand-over, also in a closing
        // pass and whatever is answered below.
        self.demand_now(ctx);
        let answer = if ignored {
            "ignored"
        } else if self.hidden {
            self.show_on(ctx, Screen::Main);
            "main-screen"
        } else {
            // `show_on` tells the driver for the hidden window; here the
            // reopen is the user's show of a window already shown.
            (self.driver.user_opened)();
            self.show_window(ctx);
            "in-place"
        };
        tracing::info!(answer, "opened again");
    }

    /// Shows the window on `screen`. The focus is left alone when the
    /// screen does not change; when it does, the change drops it, so the
    /// quit question's "Keep using Garim", if it is open, takes it again.
    fn show_on(&mut self, ctx: &egui::Context, screen: Screen) {
        // The user's show: first of all.
        self.open_camera_start(ctx);
        (self.driver.user_opened)();
        // An opening of the window is a demand even on the same screen.
        self.demand_now(ctx);
        self.show_window(ctx);
        if self.screen == screen {
            return;
        }
        self.set_screen(ctx, screen);
        if let Some(question) = self.quit_question.as_mut() {
            question.focus_pending = true;
        }
    }

    /// A quit raised by a set-up screen's button: goes ahead unless an
    /// application is known to read Garim Camera; when one is, the quit
    /// question is asked first ([`App::ask_quit`]). The tray's Quit has its
    /// own entry, which also answers the install ([`App::tray_quit`]).
    fn quit_from_tray(&mut self, ctx: &egui::Context, now: Instant) {
        let facts = self.unseen(now);
        if quit_cuts_a_reader(facts.readers, facts.loop_exists_or_starting) {
            self.ask_quit(ctx, facts.garim_camera_app.as_ref(), QuitAsked::Setup);
        } else {
            self.quit_now(ctx);
        }
    }

    /// Asks the quit question: the window comes back and says which app
    /// would lose its video (OBS's `promptToClose` and qBittorrent's
    /// `mainwindow.cpp` also show the window, then a dialog). A second ask
    /// replaces the first, so its arming starts again. `app` is the reading
    /// app's name from the same facts the caller decided on.
    ///
    /// Every caller asks only while a reader is counted, so the window is
    /// raised above other windows here, before the show orders it front;
    /// [`App::settle_window_level`] lowers it again.
    fn ask_quit(
        &mut self,
        ctx: &egui::Context,
        app: Option<&crate::view_model::AppName>,
        asked: QuitAsked,
    ) {
        // The user's show: first of all.
        self.open_camera_start(ctx);
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        self.raised = true;
        self.show_window(ctx);
        // One dialog at a time: the confirmation closes as "keep the cover".
        self.confirm = None;
        self.quit_question = Some(QuitQuestion {
            text: self.strings.quit_ask(app),
            asked,
            focus_pending: true,
            arming: Arming::NotShown,
        });
    }

    /// Whether the window is to stand above other windows: a quit question
    /// stands, Garim has not hidden the window, and a reader of Garim
    /// Camera may still be cut by the quit. Another application's window
    /// can cover the question's window, and the system does not bring a
    /// window forward for an application that is not active.
    fn question_wants_raise(&self) -> bool {
        self.quit_question.is_some() && !self.hidden && self.reader_may_be_cut()
    }

    /// The keeper's reader count is not a known zero: an unknown count may
    /// still hide a reader.
    fn reader_may_be_cut(&self) -> bool {
        self.keeper.view().readers != garim_vcam::ReaderCount::Known(0)
    }

    /// Asks for the window's level when what is wanted changed: above other
    /// windows while a quit question needs it, normal otherwise. Called in
    /// every logic pass after the tray's events, so every way a question
    /// ends, Garim's hide of the window to the tray and a reader's leaving
    /// bring the level back by the next pass. A restart's hide keeps the
    /// level, since its question still stands.
    fn settle_window_level(&mut self, ctx: &egui::Context) {
        let want = self.question_wants_raise();
        if want == self.raised {
            return;
        }
        self.raised = want;
        let level = if want {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
    }

    /// The quit goes ahead: the close is asked of the viewport, and the
    /// repaint makes a hidden window apply it now rather than at the next
    /// poll.
    fn quit_now(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
        ctx.request_repaint();
    }

    /// A drawn frame of a shown window counts toward the [`Shot`]: at its
    /// last the picture is asked of eframe. A second run of `ui` in the
    /// same frame does not count again. Each counted frame asks for the
    /// next at once, so a still screen does not wait for the tray's poll.
    fn shot_pass(&mut self, ctx: &egui::Context) {
        let ShotState::Waiting {
            left, last_frame, ..
        } = &mut self.shot
        else {
            return;
        };
        let frame = ctx.cumulative_frame_nr();
        if *last_frame == Some(frame) {
            return;
        }
        *last_frame = Some(frame);
        ctx.request_repaint();
        if let Some(fewer) = NonZeroU32::new(left.get() - 1) {
            *left = fewer;
            return;
        }
        let ShotState::Waiting { take, .. } = std::mem::replace(&mut self.shot, ShotState::None)
        else {
            return;
        };
        let delivered = Arc::new(AtomicBool::new(false));
        let spoiled = Arc::new(AtomicBool::new(false));
        let (done, unseen, wake) = (Arc::clone(&delivered), Arc::clone(&spoiled), ctx.clone());
        // eframe calls it after painting the next frame, on this thread.
        let callback = egui::ScreenshotCallback::new(move |image| {
            if !unseen.load(Ordering::Acquire) {
                take(image);
            }
            done.store(true, Ordering::Release);
            wake.request_repaint();
        });
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(callback));
        self.shot = ShotState::Asked { delivered, spoiled };
    }

    /// A pass after the ask that shows nothing current: the picture of
    /// it is not handed on.
    fn shot_unseen(&self) {
        if let ShotState::Asked { spoiled, .. } = &self.shot {
            spoiled.store(true, Ordering::Release);
        }
    }

    /// Once eframe has delivered the picture the window quits, from
    /// `logic`, which eframe runs whether the window is shown or not.
    fn shot_end(&mut self, ctx: &egui::Context) {
        if let ShotState::Asked { delivered, .. } = &self.shot
            && delivered.load(Ordering::Acquire)
        {
            self.shot = ShotState::None;
            self.quit_now(ctx);
        }
    }

    /// "Quit anyway" at `now`: the question is taken and the quit goes on
    /// the way that raised it. The tray's goes through the install's answer
    /// (an install that sealed while the question stood is given the quit
    /// first, as any tray Quit during a sealed install is).
    fn quit_anyway(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(question) = self.quit_question.take() else {
            return;
        };
        match question.asked {
            QuitAsked::Tray => self.tray_quit_answered(ctx, now),
            QuitAsked::Close => {
                self.close_quits_install(ctx);
                self.quit_now(ctx);
            }
            QuitAsked::Setup => self.quit_now(ctx),
        }
    }

    /// Tells the tray the state with no picture drawn, and the setup step
    /// whether or not a pass drew it, so the drawn and the unseen passes
    /// say the same.
    fn tell_tray_unseen(&mut self, now: Instant, reported: Option<bool>) {
        let facts = self.unseen(now);
        self.after_facts(&facts, self.wanted(reported), now, self.setup());
    }

    /// What follows from a pass's facts at `now`: the tray is told its view
    /// (with `setup`, the step the window shows or would show) and then
    /// refreshed, and the keeper is told whether a reader may start a
    /// loop: only while a tray is present, the surface that then says what
    /// the loop sends. The presence is read after the refresh, so a tray
    /// that stopped being present in this pass allows no start after it.
    /// A change of `setup`'s frame is logged ([`App::log_frame`]).
    fn after_facts(&mut self, facts: &Facts, wanted: bool, now: Instant, setup: Option<SetupStep>) {
        self.log_frame(setup);
        self.guide.seen(facts.readers, self.saved.path.as_deref());
        // A start that has just failed may be a chosen camera's, or a
        // format the camera group could help with: a list is asked once,
        // and only while none was made since the camera system could open
        // (the keeper lists again by itself on a camera's arrival after
        // the first).
        let listed = self.cameras.listed_since_open(facts.cameras_listed);
        if facts.start_failed && !self.start_failed_seen && !listed {
            self.keeper.list_cameras();
        }
        self.start_failed_seen = facts.start_failed;
        self.log_overdue_end(facts.camera_end);
        if let Some(tray) = self.tray.as_mut() {
            let view = tray_view(facts, wanted, setup);
            let shown = Shown {
                glyph: view.glyph,
                sentence: self.strings.text(&view.sentence),
            };
            tray.show(shown, now);
            tray.refresh(now);
        }
        self.sync_reader_starts();
    }

    /// One warning, in fixed words, at the first pass (drawn or not) whose
    /// facts read the camera's end overdue, and none more for that end: the
    /// mark is cleared by a pass that reads no end awaited or an end only
    /// awaited, since a newly awaited end is always a new stop.
    fn log_overdue_end(&mut self, end: CameraEnd) {
        match end {
            CameraEnd::Overdue if !self.end_overdue_logged => {
                tracing::warn!("the camera's end has not returned");
                self.end_overdue_logged = true;
            }
            CameraEnd::NotAwaited | CameraEnd::Awaited => self.end_overdue_logged = false,
            CameraEnd::Overdue => {}
        }
    }

    /// One INFO line when the setup frame the window shows or would show,
    /// `setup`, differs from the last logged (the first of a run
    /// included), with its fixed name; nothing while it stays. For the
    /// release rehearsal's rows: which frames a run went through, and when.
    /// The first still-missing frame of the process also gives one warning
    /// with fixed text and no field: the driver cannot say it, since it
    /// does not know that this Garim was started by Garim's restart.
    fn log_frame(&mut self, setup: Option<SetupStep>) {
        let frame = frame_name(setup, self.still_missing());
        if self.frame_logged != Some(frame) {
            tracing::info!(frame, "setup: the window's frame changed");
            self.frame_logged = Some(frame);
        }
        let still_missing = setup == Some(SetupStep::Driver(DriverStep::StillMissing));
        if still_missing && !std::mem::replace(&mut self.still_missing_logged, true) {
            tracing::warn!("a restarted Garim still does not list Garim Camera");
        }
    }

    /// Tells the keeper whether a reader may start a loop
    /// ([`Keeper::allow_reader_starts`]), when that differs from what it
    /// was last told.
    fn allow_reader_starts(&mut self, allowed: bool) {
        if self.reader_starts_sent != Some(allowed) {
            self.keeper.allow_reader_starts(allowed);
            self.reader_starts_sent = Some(allowed);
            if let Some(told) = &self.told_reader_starts {
                told(allowed);
            }
        }
    }

    /// The quit question at `now`, in egui's modal over the window, with the
    /// confirmation's body ([`confirm_body`]): its title, its sentence,
    /// "Keep using Garim", which takes keyboard focus once when the dialog
    /// appears, and "Quit anyway", disabled until [`CONFIRM_ARMS_AFTER`]
    /// after the question was first painted in a focused window
    /// ([`armed`]), as the confirmation holds its risky button. It appears
    /// whole, without egui's fade, so that the frame from which the delay
    /// counts shows all of it; its scrim ([`chrome::scrim`]) is painted at
    /// full strength at once, as the dialog is. "Keep using Garim", Escape and
    /// a click on the backdrop (`ModalResponse::should_close`) close it and
    /// change nothing else; "Quit anyway" quits ([`App::quit_anyway`]). It
    /// stays when the reader leaves: the user answers it. The state strip
    /// stays where it is, under the backdrop, so a bare-face warning is
    /// neither moved nor replaced.
    fn quit_question_dialog(&mut self, ctx: &egui::Context, now: Instant) {
        let strings = &self.strings;
        let Some(question) = self.quit_question.as_mut() else {
            return;
        };
        // Named by its visible title and described by its sentence, as
        // WAI-ARIA's modal dialog pattern labels a dialog by its title.
        let id = Id::unique("garim-quit-question");
        let texts = DialogTexts {
            title: strings.label("tray-quit-ask-title"),
            sentence: question.text.clone(),
            keep: strings.label("tray-quit-ask-keep"),
            risky: strings.label("tray-quit-ask-quit"),
        };
        let area = Modal::default_area(id)
            .fade_in(false)
            .accessible_name(texts.title.as_str());
        let slot = chrome::reserve_scrim(ctx, area.layer());
        let system = self.system;
        let response = Modal::new(id)
            .area(area)
            .backdrop_color(egui::Color32::TRANSPARENT)
            .show(ctx, |ui| {
                chrome::scrim(ui, slot, system);
                let state = (&mut question.focus_pending, &mut question.arming);
                confirm_body(ui, id, &texts, state, now)
            });
        cancel_arrow_focus(ctx);
        let (keep, quit) = response.inner;
        if quit {
            self.quit_anyway(ctx, now);
        } else if keep || response.should_close() {
            self.quit_question = None;
        }
    }

    /// The question before 그대로 보여주기 is stored, in egui's modal like
    /// the quit question: its title, its sentence, 가린 채로 두기 and
    /// 그대로 보여주기. Only the second button stores it (at `now`, as any
    /// choice); the first, Escape and a click on the backdrop keep the cover.
    /// The dialog appears whole, without egui's fade, as Chromium's autofill
    /// popup appears with no animation (`popup_base_view.cc`) before its own
    /// delay runs: the frame from which the delay counts shows all of it,
    /// and its scrim ([`chrome::scrim`]) is painted at full strength at
    /// once, as the dialog is. 그대로 보여주기 is disabled for
    /// [`CONFIRM_ARMS_AFTER`] after the dialog is first painted in a
    /// focused window ([`armed`]), as Firefox holds the accept button of
    /// its security-sensitive prompts for a delay, while Cancel stays
    /// enabled: egui attributes a press from the previous pass's
    /// widgets, so a click can only come from a press made after the
    /// button was enabled. When the window loses focus the confirmation
    /// closes, keeping the cover, so the click that brings the window back
    /// finds no button (egui sets the click flag only on a widget drawn in
    /// that pass). Where the system does not report focus, the button is
    /// disabled while the window is unfocused instead, and the delay starts
    /// again when focus returns.
    ///
    /// The safe button comes first on every system, as Apple's and GNOME's
    /// guidance and Signal Desktop put the cancelling button first, while
    /// Microsoft's guidance and Firefox on Windows order the two the other
    /// way. It also holds the initial focus, so an Enter keeps the cover.
    ///
    /// 가린 채로 두기 takes the keyboard focus when the dialog appears: the
    /// WAI-ARIA dialog (modal) pattern advises focus "on the least
    /// destructive action" (<https://www.w3.org/WAI/ARIA/apg/patterns/dialog-modal/>),
    /// and in egui the focused button is the one Enter presses, so an Enter
    /// pressed by habit keeps the cover. Apple's alert guidance differs (no
    /// Cancel button as the default); Garim follows WAI-ARIA here. When the
    /// dialog closes, either way, the focus goes back to the group that
    /// opened it, as the same pattern and the HTML Standard's "close the
    /// dialog" steps return it to the element that opened a modal dialog.
    ///
    /// That focus is asked for in the pass after the one that closes the
    /// dialog, once the group has been drawn. A request made in the closing
    /// pass is dropped: in the next pass the group is created under the
    /// previous pass's top modal layer, and egui takes the focus from a
    /// widget created there (`Context::create_widget` calls
    /// `Memory::ignore_focus`, egui 0.37). Asked for after the group is
    /// drawn in that next pass, it holds.
    fn confirm_dialog(&mut self, ctx: &egui::Context, now: Instant) {
        if std::mem::take(&mut self.refocus_face_lost) {
            let group = settings_view::face_lost_group();
            ctx.memory_mut(|memory| memory.request_focus(group));
        }
        let Some(confirm) = self.confirm.as_mut() else {
            return;
        };
        let strings = &self.strings;
        // Named by its visible title and described by its sentence, as
        // WAI-ARIA's modal dialog pattern labels a dialog by its title.
        let id = Id::unique("garim-confirm-as-is");
        let texts = DialogTexts {
            title: strings.label(settings_view::CONFIRM_TITLE_ID),
            sentence: strings.label(confirm_body_id(self.system)),
            keep: strings.label(settings_view::CONFIRM_KEEP_ID),
            risky: strings.label(settings_view::CONFIRM_SHOW_ID),
        };
        let area = Modal::default_area(id)
            .fade_in(false)
            .accessible_name(texts.title.as_str());
        let slot = chrome::reserve_scrim(ctx, area.layer());
        let system = self.system;
        let response = Modal::new(id)
            .area(area)
            .backdrop_color(egui::Color32::TRANSPARENT)
            .show(ctx, |ui| {
                chrome::scrim(ui, slot, system);
                let state = (&mut confirm.focus_pending, &mut confirm.arming);
                confirm_body(ui, id, &texts, state, now)
            });
        cancel_arrow_focus(ctx);
        let (keep, show) = response.inner;
        if show {
            let as_is = UserSettings {
                face_lost: FaceLost::AsIs,
                ..self.saved.user
            };
            self.choose(as_is, now);
        }
        if keep || show || response.should_close() {
            self.confirm = None;
            self.refocus_face_lost = true;
            ctx.request_repaint();
        }
    }
}

/// Cancels an arrow key's focus move in a dialog: egui would move the
/// focus to the button beside, and an arrow held from the list would carry
/// it from the safe button to the risky one. Called after the buttons ran,
/// because egui moves the focus for an arrow at the end of the pass
/// (`Focus::end_pass`) but for Tab and Shift+Tab while each button
/// registers (`Focus::interested_in_focus`), which a cancel before them
/// would stop too.
fn cancel_arrow_focus(ctx: &egui::Context) {
    ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
}

/// What a two-button dialog shows: its title, its sentence, the safe
/// button's label and the risky button's.
struct DialogTexts {
    title: String,
    sentence: String,
    keep: String,
    risky: String,
}

/// Whether a dialog's risky button is enabled in this pass at `now`: once
/// [`CONFIRM_ARMS_AFTER`] has passed since the start of the first frame
/// after the one that first drew the dialog in a focused window. A pass's
/// time is read before its frame is painted, so the frame that first draws
/// the dialog only records its number (`arming`) and asks for the next
/// frame at once; eframe hands a frame to the system to present before it
/// runs the next, so the delay starts once the frame that drew the dialog
/// has been handed over (the compositor may show it a refresh or more
/// later). A focused window that is fully covered runs no frame, so the
/// count can start with the first frame after it is uncovered. On macOS the
/// system's appearing animation of a re-shown window falls inside the
/// delay. A second pass of the same
/// frame (one egui discards) starts nothing. Chromium's input protector
/// for dialogs likewise starts its delay when the dialog becomes visible
/// (`widget_stationarity_monitor.cc`), not when it is asked for.
///
/// This is also the second line, for a system that does not report focus
/// in the viewport's information (where it does, [`App::on_logic`] closes
/// or disarms the dialog first): a drawn pass without focus starts the
/// wait again, so the click that brings the window back to the front
/// (which macOS and Windows deliver to the window) is judged against a pass
/// that drew the button disabled. While it waits, a frame is asked for at
/// the moment it arms; without focus none is needed, as regaining it brings
/// a pass.
fn armed(arming: &mut Arming, ui: &Ui, now: Instant) -> bool {
    if !ui.input(|input| input.focused) {
        *arming = Arming::NotShown;
        return false;
    }
    // Not from egui's invisible measuring pass of a newly shown area.
    if ui.is_sizing_pass() {
        return false;
    }
    let ctx = ui.ctx();
    let frame = ctx.cumulative_frame_nr();
    let start = match *arming {
        Arming::NotShown => {
            *arming = Arming::Drawn { frame };
            ctx.request_repaint();
            return false;
        }
        Arming::Drawn { frame: drawn } if frame > drawn => {
            *arming = Arming::Since(now);
            now
        }
        Arming::Drawn { .. } => {
            ctx.request_repaint();
            return false;
        }
        Arming::Since(start) => start,
    };
    let since = now.saturating_duration_since(start);
    if since < CONFIRM_ARMS_AFTER {
        ctx.request_repaint_after(CONFIRM_ARMS_AFTER - since);
        return false;
    }
    true
}

/// The message of the confirmation's one sentence on `system`: where "show
/// as is" is replaced while the window is not shown, the body and the
/// cases in which the setting is not used; elsewhere the body alone.
fn confirm_body_id(system: System) -> &'static str {
    if platform::needs_shown(system).as_is {
        settings_view::CONFIRM_BODY_NOT_SHOWN_ID
    } else {
        settings_view::CONFIRM_BODY_ID
    }
}

/// A two-button dialog's content at `now` (the show-as-is confirmation's
/// and the quit question's): the title (`t5-bold`), the sentence, then the
/// safe button and the risky one, the first taking the focus once while
/// `focus_pending`, the second disabled until [`CONFIRM_ARMS_AFTER`] after
/// the dialog was first painted in a focused window (`arming`, [`armed`]),
/// with a frame asked for at the moment it arms. Whether each button was
/// activated; the second not on the second or third click of a
/// multi-click. The sentence also describes the dialog's node `id` for a
/// screen reader.
fn confirm_body(
    ui: &mut Ui,
    id: Id,
    texts: &DialogTexts,
    (focus_pending, arming): (&mut bool, &mut Arming),
    now: Instant,
) -> (bool, bool) {
    ui.set_max_width(DIALOG_WIDTH);
    let title = theme::fonts::rich(texts.title.as_str(), &tokens::T5_BOLD);
    ui.add(egui::Label::new(title).wrap());
    ui.add_space(space::X2);
    let body = texts.sentence.as_str();
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_description(body));
    ui.label(body);
    ui.add_space(space::X3);
    ui.horizontal_wrapped(|ui| {
        let keep = ui.button(texts.keep.as_str());
        // egui measures a newly shown area invisibly on its first pass: the
        // focus is taken from the next.
        if *focus_pending && !ui.is_sizing_pass() {
            keep.request_focus();
            *focus_pending = false;
        }
        let risky = egui::Button::new(texts.risky.as_str());
        let show = ui.add_enabled(armed(arming, ui, now), risky);
        // egui counts clicks for the whole input by time and place, not by
        // widget (`InputState::click_count`): a button that appeared under
        // a pointer still clicking the row that asked sees that click as
        // the first of a double click.
        let multi = show.double_clicked() || show.triple_clicked();
        (keep.clicked(), show.clicked() && !multi)
    })
    .inner
}

/// Paints the window for one pass from `shown` alone: the frame, the top
/// bar, the resize zones, the preview block and, on the same surface
/// under it, the controls showing `choices`' settings and covering, with
/// the background effects offered only when the model is usable
/// (`has_segmenter`) and the
/// link to the picker only when a picture can be picked (`can_pick`), its
/// focus ring drawn only when `link_ring`.
/// Returns what the user did in the bar, in the block and in the controls.
fn paint(
    ui: &mut Ui,
    system: System,
    strings: &Strings,
    shown: &PassOutput,
    (choices, emoji_row): ((&UserSettings, Covering), (&mut EmojiPictures, &OwnRow)),
    (has_segmenter, can_pick, link_ring): (bool, bool, bool),
) -> (BarOutput, MainOutput, ControlsOutput) {
    chrome::frame(ui, system);
    let bar = chrome::top_bar(ui, system, strings, Bar::Main);
    chrome::resize_zones(ui, system);
    let (main, output) = block(ui, system, |ui| {
        let main = main_view(ui, shown, system, strings);
        // What the loop holds, from this pass's facts: the slot under 비활성
        // says the choice is not in effect while covering is replaced.
        let (user, covering) = choices;
        let output = controls(
            ui,
            strings,
            (user, shown.facts.replaced.covering_off, covering),
            emoji_row,
            has_segmenter,
            can_pick,
            link_ring,
        );
        (main, output)
    });
    (bar, main, output)
}

/// The window's block under the bar (`bg-layer-default`, `space-x4` above
/// and below, the system's corners), filled by `inside`.
fn block<R>(ui: &mut Ui, system: System, inside: impl FnOnce(&mut Ui) -> R) -> R {
    let palette = tokens::palette(ui.ctx().theme());
    let block = tokens::space::X4 as i8;
    egui::Frame::NONE
        .fill(palette.bg_layer_default.color32())
        .inner_margin(Margin::symmetric(0, block))
        .corner_radius(chrome::block_corners(system))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            inside(ui)
        })
        .inner
}

/// Paints the picker for one pass from `shown` alone: the frame, the
/// sub-screen bar with its title, the resize zones, the preview block as
/// [`paint`] draws it and, under it, the grid of pictures with `user`'s
/// picture chosen, making at most one thumbnail of `thumbs` first; on an
/// `opening` pass the chosen picture is put in view. Returns what the user
/// did in the bar and in the block, and the picture activated, if any.
fn paint_picker(
    ui: &mut Ui,
    system: System,
    strings: &Strings,
    shown: &PassOutput,
    (user, thumbs, opening): (&UserSettings, &mut BackgroundThumbs, bool),
) -> (BarOutput, MainOutput, Option<BackgroundPicture>) {
    chrome::frame(ui, system);
    let title = strings.label(picker_view::TITLE_ID);
    let bar = chrome::top_bar(ui, system, strings, Bar::Sub { title: &title });
    chrome::resize_zones(ui, system);
    thumbs.make_one(ui.ctx());
    let (main, picked) = block(ui, system, |ui| {
        let main = main_view(ui, shown, system, strings);
        let picked = picker_view::picker(ui, strings, user.background_picture, thumbs, opening);
        (main, picked)
    });
    (bar, main, picked)
}

/// Whether this pass's input holds a first press of Escape. The system's
/// repeats of a held key do not count (`Event::Key::repeat`), so a held
/// Escape goes back one screen, and an Escape that closed the quit
/// question does not go on to leave the screen under it. egui's
/// `key_pressed` counts repeats, so the events are read instead.
fn first_escape(ui: &Ui) -> bool {
    ui.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        })
    })
}

/// Takes this pass's first press of ⌘-, ("Open settings (preferences) for
/// the front app", Apple's "Mac keyboard shortcuts",
/// <https://support.apple.com/en-us/102650>) from the input, so no widget
/// sees the comma. Returns whether there was one.
///
/// Only ⌘ with no other modifier counts: `Modifiers::MAC_CMD` matched
/// exactly also rejects Ctrl, Shift and Alt. A repeat of a held key does
/// not count, as for [`first_escape`], so a ⌘-, still held after going
/// back does not open Settings again.
fn take_command_comma(ui: &Ui) -> bool {
    ui.input_mut(|input| {
        let first = input.events.iter().position(|event| {
            matches!(
                event,
                Event::Key {
                    key: Key::Comma,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.matches_exact(egui::Modifiers::MAC_CMD)
            )
        });
        first.map(|at| input.events.remove(at)).is_some()
    })
}

/// Takes every press of ⌘W ("Close the front window", Apple's "Mac
/// keyboard shortcuts", <https://support.apple.com/en-us/102650>) from this
/// pass's input, so no widget sees the key. Returns whether there was one.
///
/// Only ⌘ with no other modifier counts, as for ⌘-,. Unlike ⌘-, a press
/// that egui marks as a repeat counts too: egui marks a press as a repeat
/// while it still holds the key as down, and forgets its held keys when the
/// window reports a focus loss; the release of a key pressed with ⌘ can be
/// lost when its press hid the window (the system gives the release to the
/// key window, and a hidden window is not one); so if no focus loss is
/// reported in between, the first ⌘W after the window returns carries that
/// mark. A held key does no harm: the window is hidden on the next pass,
/// and a hidden window gets no key.
fn take_command_w(ui: &Ui) -> bool {
    ui.input_mut(|input| {
        let before = input.events.len();
        input.events.retain(|event| {
            !matches!(
                event,
                Event::Key {
                    key: Key::W,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.matches_exact(egui::Modifiers::MAC_CMD)
            )
        });
        input.events.len() != before
    })
}

/// Paints Settings, an information screen or Help for one pass from
/// `facts` alone: the frame, the sub-screen's top bar with `screen`'s
/// title, the resize zones, and the body on the layer's background, with
/// the bare-face warning when the facts' row is one of the three that say
/// a bare face is sent or shown (the sentence the main view's strip has
/// for that row); Settings shows `user`, with the language group's note
/// decided against `language`, its language select acting only while
/// `enabled` (no dialog open); 버전 shows the update check's row when
/// `update` (its look, the presses handled, the checks ended and whether
/// its node is live) is given. Returns what the user did in the bar, in
/// the Settings list (nothing elsewhere), and what was asked on 만든이,
/// 버전 or 오픈소스 라이선스 (nothing elsewhere).
/// Settings shows the camera group first when `camera` is given, and the
/// note `note` (an id) under 자동 업데이트 when given.
/// Paints nothing below the bar for [`Screen::Main`], which is
/// never passed.
fn paint_sub(
    ui: &mut Ui,
    system: System,
    (strings, language): (&Strings, &StartLanguage),
    screen: Screen,
    facts: &Facts,
    // `covering` stands last: the repository's convention scan refuses it before a comma.
    (user, camera, enabled, note, covering): (
        &UserSettings,
        Option<CameraSection<'_>>,
        bool,
        Option<&'static str>,
        Covering,
    ),
    update: Option<&ResultShown>,
) -> (BarOutput, SettingsOutput, Option<AboutAction>) {
    chrome::frame(ui, system);
    // Each information screen's title is the name of the row that opens
    // it: one message serves both.
    let title_id = match screen {
        Screen::Settings => settings_view::TITLE_ID,
        Screen::Help => help_view::TITLE_ID,
        Screen::Story => settings_view::STORY_ID,
        Screen::Maker => info_view::AUTHOR_ID,
        Screen::Version => info_view::VERSION_ID,
        Screen::Licences => info_view::LICENCES_ID,
        Screen::LicenceText => licence_text::TITLE_ID,
        // Never passed; the product's name, as the main screen's bar shows.
        Screen::Main | Screen::Picker => chrome::APP_NAME_ID,
    };
    let title = strings.label(title_id);
    let bar = chrome::top_bar(ui, system, strings, Bar::Sub { title: &title });
    chrome::resize_zones(ui, system);
    // Only the warning is read: the camera group changes no warning.
    let view = window_view(facts, false);
    let warning = view
        .bare_output_warning()
        .map(|message| strings.text(message));
    let palette = tokens::palette(ui.ctx().theme());
    let block = tokens::space::X4 as i8;
    let (list, asked) = egui::Frame::NONE
        .fill(palette.bg_layer_default.color32())
        .inner_margin(Margin::symmetric(0, block))
        .corner_radius(chrome::block_corners(system))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            match screen {
                Screen::Settings => {
                    // The 자동 업데이트 group where the system offers it.
                    let auto_update = platform::auto_update(system);
                    let shown = (user, camera, auto_update, note, covering);
                    let warning = warning.as_deref();
                    let list = settings_view(ui, strings, shown, language, warning, enabled);
                    (list, None)
                }
                Screen::Story => {
                    info_view::story(ui, strings, warning.as_deref());
                    (SettingsOutput::default(), None)
                }
                Screen::Maker => (
                    SettingsOutput::default(),
                    info_view::maker(ui, strings, system, warning.as_deref()),
                ),
                Screen::Version => (
                    SettingsOutput::default(),
                    info_view::version(ui, strings, system, warning.as_deref(), update),
                ),
                // Its one control is the link to the full text.
                Screen::Licences => (
                    SettingsOutput::default(),
                    licences_view::licences(ui, strings, system, warning.as_deref()),
                ),
                // Text only: it opens nothing and asks nothing.
                Screen::LicenceText => {
                    licence_text::licence_text(ui, strings, warning.as_deref());
                    (SettingsOutput::default(), None)
                }
                // Help returns nothing: it opens no address and asks nothing.
                Screen::Help => {
                    help_view(ui, strings, system, warning.as_deref());
                    (SettingsOutput::default(), None)
                }
                Screen::Main | Screen::Picker => (SettingsOutput::default(), None),
            }
        })
        .inner;
    (bar, list, asked)
}

/// A fresh draw in `[0, 1)`: where in its 24-hour window the next update
/// check falls (ADR-0029, section 6; Signal Desktop draws its moment
/// uniformly and stores nothing, as this does). A fresh `RandomState` is
/// enough: the standard library seeds its keys per thread from the system's
/// randomness and adds a counter for each instance, and SipHash spreads
/// them; nothing depends on the draw but the spread of a day's moment. The
/// top 53 bits make the value, so it is exact in an `f64` and below 1.
fn day_fraction() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

/// The fixed word the log gives the setup frame `setup`: one per step,
/// `none` for the main view; the still-missing screen one per step of
/// `still_missing`, which no other screen reads. The restart's waiting
/// frame is the checking frame and has its name.
fn frame_name(setup: Option<SetupStep>, still_missing: StillMissingStep) -> &'static str {
    use DriverStep as S;
    let Some(step) = setup else { return "none" };
    match step {
        SetupStep::CameraAccess => "camera-access",
        SetupStep::Checking => "checking",
        SetupStep::Driver(driver) => match driver {
            S::Install => "install",
            S::SwitchOn => "switch-on",
            S::RestartGarim => "restart",
            S::StillMissing => match still_missing {
                StillMissingStep::FixFirst => "still-missing",
                StillMissingStep::Reopen => "still-missing-reopen",
            },
            S::RestartFailed => "restart-failed",
            S::RestartMac => "restart-mac",
            S::MoveToApplications => "move",
            S::Blocked => "blocked",
            S::Failed => "failed",
            S::Finding => "finding",
            S::Unreadable => "unreadable",
        },
    }
}

/// Paints the main screen showing `step` for one pass, with its `progress`
/// and in System Settings' `layout`: the frame, the main screen's top bar,
/// the resize zones, and the block on the layer's background, 16 points in
/// at the sides, with the step's view filling it down to the window's
/// bottom, the still-missing screen at `still_missing`, `waiting` its
/// sentence and ring on a waiting frame. Returns what the user did in the
/// bar and in the step.
pub(super) fn paint_setup(
    ui: &mut Ui,
    system: System,
    strings: &Strings,
    (step, progress, layout): (SetupStep, Option<(u8, u8)>, SettingsLayout),
    still_missing: StillMissingStep,
    waiting: Waiting,
) -> (BarOutput, SetupOutput) {
    chrome::frame(ui, system);
    let bar = chrome::top_bar(ui, system, strings, Bar::Main);
    chrome::resize_zones(ui, system);
    let palette = tokens::palette(ui.ctx().theme());
    let side = tokens::space::X4 as i8;
    let output = egui::Frame::NONE
        .fill(palette.bg_layer_default.color32())
        .inner_margin(Margin::symmetric(side, 0))
        .corner_radius(chrome::block_corners(system))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            setup_view(ui, step, progress, layout, still_missing, strings, waiting)
        })
        .inner;
    (bar, output)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = (Instant::now(), SystemTime::now());
        let gaps = self.measure_gaps(now);
        self.woke_now = schedule::woke(gaps);
        self.gaps_now = gaps;
        self.on_logic(ctx, now.0);
        self.pass_schedule(gaps);
        self.quit_if_camera_idle(ctx, gaps);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let (bar, left) = chrome::traffic_lights();
        frame.set_traffic_lights_position(ui.ctx(), bar, left);
        self.on_ui(ui, (Instant::now(), SystemTime::now()));
        // Here, at the pass's end, where the window is at hand as the
        // panel's parent (ADR-0030).
        self.ask_panel(Some(frame));
    }

    /// What a pass leaves wherever it paints nothing. On macOS the window
    /// is opaque, so this is the window's own fill (`bg-layer-basement`,
    /// which the theme sets as `panel_fill`): a pass that paints nothing,
    /// as a hidden window's does, then shows the window's colour and not
    /// black. On Windows and Linux it is transparent, so the corners
    /// outside Garim's rounded fill show what is behind the window (egui's
    /// `custom_window_frame` example does the same) and a hidden window's
    /// pass shows nothing.
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        if self.system == System::Macos {
            visuals.panel_fill.to_normalized_gamma_f32()
        } else {
            [0.0; 4]
        }
    }

    /// Every orderly end comes here: the close that quits, the tray's
    /// Quit, and on macOS Cmd-Q and the Dock's Quit (winit's `terminate:`
    /// leads to eframe's `save_and_destroy`). A pending choice is written
    /// first; then the quit waits, at most `exit_wait`, for the keeper to
    /// stop the loop, so the camera is closed and the pipeline joined
    /// before the process exits. Cmd-Q and the Dock's Quit begin the stop
    /// here, with the window still on screen for the wait.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // First: a Setup not yet started is never started now, and only
        // then is its event let go.
        if let Some(run) = self.setup_run.take() {
            run.stop.stop();
            drop(run);
        }
        // Then: a running download touches the update directory no more.
        self.stop_download();
        // Before the flushes and the keeper's wait: a swap under way is
        // finished, stepped with the quit.
        self.finish_install_at_exit();
        self.saved.flush();
        self.guide.flush(self.saved.path.as_deref());
        let began = Instant::now();
        match self.keeper.quit_and_wait(self.exit_wait) {
            QuitOutcome::Stopped => {
                let waited_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
                tracing::info!(waited_ms, "quit: the loop stopped");
            }
            QuitOutcome::StillStopping => {
                let bound_ms = u64::try_from(self.exit_wait.as_millis()).unwrap_or(u64::MAX);
                tracing::warn!(bound_ms, "quit: the loop was still stopping");
            }
        }
    }
}

mod camera_start;
mod install;
mod own;

#[cfg(test)]
mod tests;

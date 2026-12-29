// SPDX-License-Identifier: GPL-3.0-or-later
//! What `main` does after the ONNX Runtime switches and `harden`: logging
//! to stderr, the hardening report, and the mode its arguments choose.
//! Here rather than in `main.rs` so it can be tested.
//!
//! Every build accepts the one argument a camera reader starts the host
//! with (`garim_vcam::STARTED_BY_CAMERA_ARGUMENT`, ADR-0012 item 2), alone:
//! such a start takes the system's start request, then the one-instance
//! lock, and ends when this login session is not at the console; where a
//! start by a camera has a host (macOS) and a window can be opened, it
//! opens the application with its window hidden, and elsewhere it logs one
//! line about itself and ends with no window.
//! A release build accepts no other argument. A
//! build with debug assertions also accepts `--self-check`, which loads
//! the runtime and builds the detector, the landmarker and the background
//! model, so the order of `main`'s first actions can be observed from
//! outside (ADR-0007), and `--onnxruntime <absolute path>` with
//! `--model <path>` (ADR-0019), always together, and optionally with them
//! `--landmark-model <path>` and `--segmenter-model <path>`: with
//! `--self-check` the self-check loads every one given; without it the
//! window's camera loop loads the runtime and the detector's model, and the
//! landmark model when the Mask style's hold asks for landmarks. Any other
//! start opens the window, through the opener
//! `main` passes in, once the one-instance lock `main` also passes in is
//! taken; no mode here opens a camera itself. A window start or a
//! reader's start in a process that may not feed the camera
//! (`garim_vcam::may_feed`, ADR-0021) ends with exit 1, no window and no
//! lock: the window start writes one line saying so, the reader's start
//! only logs.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use garim_core::{Stage, StageError};
use garim_vcam::{Console, LaunchEvent};

use crate::harden::{Outcome, Report};
use crate::i18n::{self, LanguageChoice, Locale, Strings};
use crate::install::{self, Paths};
use crate::instance::{InstanceLock, Refusal, SharedLock};
use crate::log_file::{Emptied, Filled, LogSlot};
use garim_vision::SegmenterKind;

use crate::pipeline::{landmark_factory, multiclass_shape_check, segmenter_factory, yunet_factory};
use crate::platform::{Settled, StartEnvironment};

/// The ids of `i18n/<locale>/start.ftl`: the lines [`run`] writes when
/// Garim cannot start. They take no argument.
pub const START_IDS: &[&str] = &[
    "start-no-local-display",
    "start-could-not-start",
    "start-already-running",
    "start-instance-check-failed",
    "start-limited-rights",
];

/// What the arguments ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// No `--self-check`: open the window, whose loop loads the runtime
    /// and the detector's model from the paths of `--onnxruntime` and
    /// `--model`, or, without them, from the installation
    /// (`install::installed`). The loop reads the landmark model's path
    /// when the Mask style's hold first asks for landmarks.
    Idle(Option<Paths>),
    /// Load the runtime and build the detector and, when the paths name
    /// them, the landmarker and the background model, then exit: from the
    /// paths of `--onnxruntime`, `--model`, `--landmark-model` and
    /// `--segmenter-model`, or, without them, from the installation
    /// (`install::installed`).
    SelfCheck(Option<Paths>),
    /// Started by a camera reader (ADR-0012 item 2): the one argument
    /// `garim_vcam::STARTED_BY_CAMERA_ARGUMENT`, alone, in every build.
    ByCamera,
    /// Started again by the Windows installer with what became of the
    /// update: `--update-outcome=<token>`, alone, in every build. Opens the
    /// window as [`Mode::Idle`] does, on 버전, which says the outcome once.
    UpdateOutcome(Token),
}

/// What the installer says became of an update, read from
/// `--update-outcome=<token>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    /// `installed`: this Garim is the new version.
    Installed,
    /// `in-use`: a program was reading Garim Camera, so nothing was
    /// installed.
    InUse,
    /// `failed`: the install did not finish.
    Failed,
    /// Any other well-formed token: the install did not finish, for a
    /// reason this build does not know.
    Unknown,
}

/// The argument's text before the token.
const OUTCOME_PREFIX: &str = "--update-outcome=";

/// The token of `text`: 1 to 32 lower-case ASCII letters and hyphens, read
/// as a known token or [`Token::Unknown`]; `None` for any other text.
fn token_of(text: &str) -> Option<Token> {
    let well_formed =
        (1..=32).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    well_formed.then_some(match text {
        "installed" => Token::Installed,
        "in-use" => Token::InUse,
        "failed" => Token::Failed,
        _ => Token::Unknown,
    })
}

/// The arguments are not ones this build accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageError {
    /// The 1-based position of the offending argument, or one past the
    /// last when a value is missing. The argument's text is not kept: it
    /// may be a path holding the user's name.
    pub position: usize,
}

/// Installs the stderr logger, at level INFO, without colour and without a
/// writer thread. Reads no environment variable of its own; the `fmt` layer
/// of `tracing-subscriber` reads `NO_COLOR`, after `main` has set the ONNX
/// Runtime switches. A second call changes nothing. Drops every event of
/// the HTTP client and TLS (`updater::QUIET_LOG_TARGETS`), of the inference
/// runtime's crate (`RUNTIME_LOG_TARGETS`) and of their modules: they log
/// error texts and paths, which this log never carries. Garim's own
/// records also go to `file` while it is filled (`log_file`); other
/// libraries' records go to standard error alone.
pub fn logging(file: LogSlot) {
    use tracing_subscriber::util::SubscriberInitExt as _;
    // An error means a logger is already installed; that one stays.
    let _ = subscriber(writer(std::io::stderr, file)).try_init();
}

/// The writer of [`logging`]: every record to `standard_error`, and Garim's
/// own ([`own`]) to `file` as well. The filter is asked before the slot's
/// lock is taken, so other libraries' records take no lock.
fn writer<E>(
    standard_error: E,
    file: LogSlot,
) -> impl for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static
where
    E: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    use tracing_subscriber::fmt::writer::MakeWriterExt as _;
    standard_error.and(file.with_filter(|meta| own(meta.target())))
}

/// Whether `target` is one of Garim's own crates or a module under one:
/// its first path segment is `garim` or begins with `garim_` (every crate
/// of the workspace).
fn own(target: &str) -> bool {
    let first = target.split("::").next().unwrap_or(target);
    first == "garim" || first.starts_with("garim_")
}

/// The subscriber of [`logging`], writing to `writer`, without colour, at
/// INFO and above, with the quiet targets (the HTTP client's, TLS's and the
/// inference runtime's) dropped.
fn subscriber<W>(writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    use tracing_subscriber::layer::SubscriberExt as _;
    // The filter is global and is asked when the logger is asked whether a
    // record is enabled: a record bridged from the `log` crate is asked
    // about with its own target, so it is refused there and never becomes
    // an event (whose target would be the generic "log"). The level hint
    // keeps dependencies' DEBUG and TRACE records from being asked about at
    // all.
    let filter = tracing_subscriber::filter::filter_fn(|meta| shown(meta.level(), meta.target()))
        .with_max_level_hint(tracing::level_filters::LevelFilter::INFO);
    tracing_subscriber::registry().with(filter).with(
        tracing_subscriber::fmt::layer()
            .with_writer(writer)
            .with_ansi(false),
    )
}

/// Targets of the inference runtime's crate. Its messages, ONNX Runtime's
/// own included, are free text at every level: at INFO they name the
/// library's full path, the model cache under the user's cache directory
/// and the machine's devices; a warning or an error carries whatever text
/// the runtime chose. This log carries no path and no text that is not
/// Garim's, so every event of these targets is dropped; what a failure was
/// is said by Garim's own lines, as a kind.
const RUNTIME_LOG_TARGETS: &[&str] = &["ort"];

/// Whether the log shows an event: at INFO or above, and not of a quiet target.
fn shown(level: &tracing::Level, target: &str) -> bool {
    *level <= tracing::Level::INFO && !quiet(target)
}

/// Whether `target` is a quiet target or a module under one: the HTTP
/// client's and TLS's (`updater::QUIET_LOG_TARGETS`) or the inference
/// runtime's (`RUNTIME_LOG_TARGETS`).
fn quiet(target: &str) -> bool {
    crate::updater::QUIET_LOG_TARGETS
        .iter()
        .chain(RUNTIME_LOG_TARGETS)
        .any(|name| {
            target
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        })
}

/// Logs each step of `hardened`: `info` for one done or skipped, `warn`
/// with the OS error code for one that failed (ADR-0018: the host goes on
/// and says so).
pub fn report(hardened: &Report) {
    for (step, outcome) in hardened.steps() {
        match outcome {
            Outcome::Failed(code) => {
                tracing::warn!(?step, code, "start-up protection failed; continuing");
            }
            Outcome::Done | Outcome::Skipped => {
                tracing::info!(?step, ?outcome, "start-up protection")
            }
        }
    }
}

/// Reads the arguments after the program's name.
///
/// The camera reader's argument alone is [`Mode::ByCamera`] in every build;
/// it is never taken together with another argument. So is
/// `--update-outcome=<token>` alone [`Mode::UpdateOutcome`]; a malformed
/// token is a [`UsageError`] at position 1.
///
/// # Errors
///
/// [`UsageError`] for any other argument when `accept_development` is
/// false; else for an unknown, repeated or value-less argument (the camera
/// reader's among them when it is not alone), for `--onnxruntime` or
/// `--model` without the other one, or for `--landmark-model` or
/// `--segmenter-model` without both of them (each is optional: without it
/// the paths name no such model). `--segmenter-model` also reaches
/// [`Mode::Idle`], whose window names the model in its paths.
pub fn parse(
    args: impl IntoIterator<Item = OsString>,
    accept_development: bool,
) -> Result<Mode, UsageError> {
    let mut args = args.into_iter().fuse();
    let (first, second) = (args.next(), args.next());
    let camera = std::ffi::OsStr::new(garim_vcam::STARTED_BY_CAMERA_ARGUMENT);
    if second.is_none() && first.as_deref() == Some(camera) {
        return Ok(Mode::ByCamera);
    }
    if second.is_none()
        && let Some(token) = first
            .as_deref()
            .and_then(std::ffi::OsStr::to_str)
            .and_then(|text| text.strip_prefix(OUTCOME_PREFIX))
    {
        return token_of(token)
            .map(Mode::UpdateOutcome)
            .ok_or(UsageError { position: 1 });
    }
    let mut args = first.into_iter().chain(second).chain(args).zip(1..);
    let (mut self_check, mut runtime, mut model) = (false, None, None);
    let (mut landmark, mut segmenter) = (None, None);
    // Where the first path argument stood, for the error when the other
    // path does not follow.
    let mut first_path = None;
    while let Some((arg, position)) = args.next() {
        let error = UsageError { position };
        // A release build takes no argument but the camera reader's, alone
        // (above).
        if !accept_development {
            return Err(error);
        }
        let slot = match arg.to_str() {
            Some("--self-check") if !self_check => {
                self_check = true;
                continue;
            }
            Some("--onnxruntime") => &mut runtime,
            Some("--model") => &mut model,
            Some("--landmark-model") => &mut landmark,
            Some("--segmenter-model") => &mut segmenter,
            _ => return Err(error),
        };
        if slot.is_some() {
            return Err(error);
        }
        let (value, _) = args.next().ok_or(UsageError {
            position: position + 1,
        })?;
        *slot = Some(PathBuf::from(value));
        first_path.get_or_insert(position);
    }
    match (self_check, first_path, runtime, model) {
        (false, None, ..) => Ok(Mode::Idle(None)),
        (true, None, ..) => Ok(Mode::SelfCheck(None)),
        (self_check, Some(_), Some(runtime_library), Some(model)) => {
            let paths = Some(Paths {
                runtime_library,
                model,
                landmark_model: landmark,
                segmenter_model: segmenter,
                // No development flag for it (the multiclass model runs
                // only from the macOS installation).
                multiclass_model: None,
            });
            Ok(if self_check {
                Mode::SelfCheck(paths)
            } else {
                Mode::Idle(paths)
            })
        }
        // One path without the other (ADR-0019: a development build takes
        // both), or the landmark or background model's without both of them.
        (_, Some(position), ..) => Err(UsageError { position }),
    }
}

/// Exit code 2 for a usage error, as GNU coreutils and `clap` use it.
const USAGE_EXIT: u8 = 2;

/// Which start asks for the one-instance lock. `main`'s lock step asks a
/// Garim that already runs to show its window for a window start, and
/// never for a start by a camera reader (ADR-0010).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Start {
    /// A start that opens the window (`Mode::Idle`).
    Window,
    /// A start by a camera reader (`Mode::ByCamera`).
    Camera,
    /// A start by the Windows installer with its outcome
    /// (`Mode::UpdateOutcome`): it opens the window, but asks no running
    /// Garim to show, since that one is the old host.
    Outcome,
}

/// Runs the mode the arguments choose and returns the process's exit code:
/// 0 when it succeeded, 1 when the start or the self-check failed (the
/// detector, the landmarker or the background model was not built, or a
/// step of `hardened` failed), 2 for a usage
/// error, and the window's own code when it opened.
///
/// `environment` is what `platform::settle_start_environment` returned.
/// `Failed` exits 1 before the arguments are read, in every mode: the
/// process does not hold the environment it was started with, or a failed
/// start again may have left it in a state the standard library does not
/// promise (std resets `SIGPIPE` before `execve`).
///
/// `log` is filled once the one-instance lock is held and emptied before
/// it goes (`with_shared`); a start that holds no lock never fills it.
///
/// `Mode::Idle` with `Settled` first calls `lock(Start::Window)` for the
/// one-instance lock (`instance`, ADR-0012 rule 2; `main`'s lock step
/// first asks a running Garim to show its window, [`Start`]) and holds
/// what it gives while `open_window` runs with the mode's paths, returning
/// what `open_window` returns. A lock held by another Garim writes one line and exits 0
/// without opening the window (qBittorrent and LinuxBroadcast end a second
/// launch with success); a
/// lock that could not be tried writes another line and exits 1, also
/// without the window, and so does a process that may not feed the camera
/// ([`Refusal::BelowMedium`], ADR-0021: the lock was not tried), with
/// its own line. With `NoLocalDisplay` `Mode::Idle` exits 1, since no
/// window can be shown.
///
/// `Mode::UpdateOutcome` is a window start with no paths that asks the
/// lock as [`Start::Outcome`] and hands its token to `open_window`; when
/// the lock is held it exits 0 and writes nothing to `messages`.
///
/// `Mode::ByCamera`, with `Settled` or `NoLocalDisplay` alike, never calls
/// `open_window`: it takes the system's start request (`reads.event`),
/// calls `lock(Start::Camera)`, asks `reads.console`, and, where this
/// system has a host for such a start and the environment is `Settled`,
/// returns what `open_camera` returns while it holds the lock; elsewhere it
/// exits 0 holding nothing. A lock held by another Garim exits 0; one that
/// could not be tried, or a process that may not feed the camera
/// ([`Refusal::BelowMedium`]), exits 1. It logs one line when it ends
/// without a host and writes nothing to `messages`: a reader's start shows
/// no notice (ADR-0021).
///
/// The self-check, usage errors and every outcome but `Mode::Idle` with
/// `Settled`, and `Mode::ByCamera` with `Settled` or `NoLocalDisplay`, call
/// neither `lock` nor an opener nor `reads`, and do not look at
/// `NoLocalDisplay` or `Settled`.
///
/// `Failed` and `NoLocalDisplay` in `Mode::Idle` also write one line, in
/// the system's language, to `messages` (`main` passes standard error).
/// That line is the program's message to the user at a moment no window
/// can exist, not logging, so it goes through Fluent like every
/// user-visible string and is written with `writeln!` rather than a print
/// macro. GTK 3 prints "cannot open display: %s" and exits 1
/// (`gtk/gtkmain.c`), and Firefox prints "Error: cannot open display: %s"
/// to standard error and returns 1 (`toolkit/xre/nsAppRunner.cpp`), both
/// unlocalised; uutils coreutils prints Fluent-translated errors to
/// standard error (`src/uu/cat/src/cat.rs` with `locales/en-US.ftl`). A
/// write that fails is ignored; the exit code stands.
///
/// Only `open_window` may tell the user that the window could not be
/// opened (`platform::tell_window_failed`): a start that asks for no window
/// must never reach that call. A run on a window station nobody can see is
/// kept from waiting by the check inside it.
///
/// The self-check opens no camera and no window and handles no frame. A
/// failed load logs which kind of failure it was, never the runtime
/// library's path or an error's text; a usage error logs the argument's
/// position, never its text.
#[expect(
    clippy::too_many_arguments,
    reason = "each system step is passed in, so tests reach every start without a system call"
)]
pub fn run(
    args: impl IntoIterator<Item = OsString>,
    accept_development: bool,
    hardened: &Report,
    environment: &StartEnvironment,
    log: &LogSlot,
    open_window: impl FnOnce(&Settled, Option<Paths>, SharedLock, Option<Token>) -> ExitCode,
    open_camera: impl FnOnce(&Settled, SharedLock) -> ExitCode,
    reads: CameraReads,
    lock: impl FnOnce(Start) -> Result<InstanceLock, Refusal>,
    messages: &mut dyn Write,
) -> ExitCode {
    if let StartEnvironment::Failed(kind) = environment {
        tracing::error!(?kind, "the start environment could not be settled");
        tell(messages, system_locale(), "start-could-not-start");
        return ExitCode::FAILURE;
    }
    match parse(args, accept_development) {
        Ok(Mode::Idle(paths)) => match environment {
            StartEnvironment::Settled(settled) => {
                open_locked(settled, paths, None, log, open_window, lock, messages)
            }
            _ => no_window(environment, messages),
        },
        Ok(Mode::UpdateOutcome(token)) => match environment {
            StartEnvironment::Settled(settled) => {
                open_locked(settled, None, Some(token), log, open_window, lock, messages)
            }
            _ => no_window(environment, messages),
        },
        Ok(Mode::SelfCheck(paths)) => self_check_exit(build_models(paths), hardened),
        Ok(Mode::ByCamera) => by_camera(
            environment,
            crate::platform::camera_start_has_host(crate::platform::SYSTEM),
            reads,
            log,
            open_camera,
            lock,
        ),
        Err(UsageError { position }) => {
            tracing::error!(
                position,
                "this build does not accept the argument at this position"
            );
            ExitCode::from(USAGE_EXIT)
        }
    }
}

/// A window start in an environment that cannot show a window: one line
/// for the user and exit 1.
fn no_window(environment: &StartEnvironment, messages: &mut dyn Write) -> ExitCode {
    match environment {
        StartEnvironment::NoLocalDisplay => {
            tracing::error!("no local display; the window cannot open");
            tell(messages, system_locale(), "start-no-local-display");
        }
        // `run` returns before this; kept so a moved return never says "no
        // display".
        StartEnvironment::Failed(_) | StartEnvironment::Settled(_) => {
            tell(messages, system_locale(), "start-could-not-start");
        }
    }
    ExitCode::FAILURE
}

/// The two things a start by a camera reader asks the system. Passed in,
/// so that no test of a start installs the system's handler or asks the
/// window server; `main` gives the real calls.
pub struct CameraReads {
    /// Takes the system's start request (`garim_vcam::take_launch_event`).
    pub event: fn() -> LaunchEvent,
    /// Whether this login session is at the console
    /// (`garim_vcam::console_session`).
    pub console: fn() -> Console,
}

/// A start by a camera reader. In this order: takes the system's start
/// request (a start that ends without taking it is started again by the
/// system); takes the one-instance lock, ending as before when it is held,
/// cannot be tried, or this process may not feed the camera; ends, the lock
/// released, when this login session is not the one at the console; then,
/// where a start by a camera has a host (`has_host`) and the environment
/// can hold a window, opens the host with no window shown. Elsewhere it
/// ends holding nothing. Writes nothing for the user, so the lines name no
/// path and no argument.
fn by_camera(
    environment: &StartEnvironment,
    has_host: bool,
    reads: CameraReads,
    log: &LogSlot,
    open_camera: impl FnOnce(&Settled, SharedLock) -> ExitCode,
    lock: impl FnOnce(Start) -> Result<InstanceLock, Refusal>,
) -> ExitCode {
    let taken = matches!((reads.event)(), LaunchEvent::Taken);
    let instance = match lock(Start::Camera) {
        Ok(instance) => instance,
        Err(refusal) => return camera_refused(refusal, taken),
    };
    if matches!((reads.console)(), Console::No) {
        tracing::info!(
            taken,
            "started by a camera reader; this session is not at the console; this start ends"
        );
        return ExitCode::SUCCESS;
    }
    match environment {
        StartEnvironment::Settled(settled) if has_host => {
            with_shared(instance, log, |lock| open_camera(settled, lock))
        }
        _ => {
            tracing::info!(
                taken,
                "started by a camera reader; no host for a camera start here; this start ends"
            );
            ExitCode::SUCCESS
        }
    }
}

/// A start by a camera reader whose lock was refused: one log line, with
/// whether the start request was `taken`, and its exit code.
fn camera_refused(refusal: Refusal, taken: bool) -> ExitCode {
    match refusal {
        Refusal::Held => {
            tracing::info!(
                taken,
                "started by a camera reader; Garim is already running; this start ends"
            );
            ExitCode::SUCCESS
        }
        Refusal::Unavailable(kind) => {
            tracing::error!(
                ?kind,
                taken,
                "started by a camera reader; the one-instance lock could not be tried"
            );
            ExitCode::FAILURE
        }
        Refusal::BelowMedium => {
            tracing::warn!(
                taken,
                "started by a camera reader; this process may not feed Garim Camera; this start ends"
            );
            ExitCode::FAILURE
        }
    }
}

/// Runs `f` with a second handle to `instance`, keeping this one until `f`
/// has returned, so the lock outlives whatever `f` opens on every path, a
/// failed window's included. `log` is filled once the lock is held and
/// emptied before this handle goes, so only the holder of the lock writes
/// the log file: on a return by the explicit drop of the slot's guard
/// before the lock's, and on an unwind because the guard, declared after
/// the lock, drops first.
fn with_shared(
    instance: InstanceLock,
    log: &LogSlot,
    f: impl FnOnce(SharedLock) -> ExitCode,
) -> ExitCode {
    let instance = SharedLock::new(std::cell::RefCell::new(instance));
    let emptied = opened(log);
    let code = f(SharedLock::clone(&instance));
    drop(emptied);
    drop(instance);
    code
}

/// Fills `log` and says how it went: one INFO line, with this build's
/// version and architecture and how many start-up protection steps
/// failed, when the file was opened (the only line in the file about what
/// happened before the lock); one warning with the error's kind when it
/// could not be had; nothing when the slot is off.
pub(crate) fn note_fill(log: &LogSlot) {
    match log.fill() {
        Ok(Filled::Open) => tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            arch = std::env::consts::ARCH,
            failed_steps = log.failed_steps(),
            "log file opened"
        ),
        Ok(Filled::Off) => {}
        Err(kind) => tracing::warn!(?kind, "log file not available"),
    }
}

/// [`note_fill`], and the guard that empties `log` when it is dropped.
fn opened(log: &LogSlot) -> Emptied {
    note_fill(log);
    Emptied(log.clone())
}

/// Takes the one-instance lock and opens the window while holding it; the
/// window does not open without the lock. The window is given a second
/// handle to the same lock (to release it for a successor and retake it);
/// this function keeps its own until `open_window` has returned
/// ([`with_shared`]). With `token` the lock is asked as [`Start::Outcome`],
/// and `open_window` is given the token.
fn open_locked(
    settled: &Settled,
    paths: Option<Paths>,
    token: Option<Token>,
    log: &LogSlot,
    open_window: impl FnOnce(&Settled, Option<Paths>, SharedLock, Option<Token>) -> ExitCode,
    lock: impl FnOnce(Start) -> Result<InstanceLock, Refusal>,
    messages: &mut dyn Write,
) -> ExitCode {
    let start = if token.is_some() {
        Start::Outcome
    } else {
        Start::Window
    };
    let instance = match lock(start) {
        Ok(instance) => instance,
        // The installer may start Garim with its outcome also while the old
        // host stayed open (a program read Garim Camera) or was slow to
        // close: that Garim keeps running, says nothing new, and this start
        // ends quietly, as a start nobody typed.
        Err(Refusal::Held) if token.is_some() => {
            tracing::info!(
                "started with an update's outcome; Garim is already running; this start ends"
            );
            return ExitCode::SUCCESS;
        }
        Err(Refusal::Held) => {
            tracing::info!("Garim is already running; this start ends");
            tell(messages, system_locale(), "start-already-running");
            return ExitCode::SUCCESS;
        }
        Err(Refusal::Unavailable(kind)) => {
            tracing::error!(?kind, "the one-instance lock could not be tried");
            tell(messages, system_locale(), "start-instance-check-failed");
            return ExitCode::FAILURE;
        }
        Err(Refusal::BelowMedium) => {
            tracing::error!(
                "this process may not feed Garim Camera (its integrity level is below medium or could not be judged); this start ends"
            );
            tell(messages, system_locale(), "start-limited-rights");
            return ExitCode::FAILURE;
        }
    };
    with_shared(instance, log, |lock| {
        open_window(settled, paths, lock, token)
    })
}

/// The locale of the start lines. The settings file has no language yet,
/// so the system's choice is the user's.
fn system_locale() -> Locale {
    i18n::resolve(LanguageChoice::System, &i18n::system_languages())
}

/// Writes the start line `id` (one of [`START_IDS`]) in `locale` to
/// `messages`.
fn tell(messages: &mut dyn Write, locale: Locale, id: &str) {
    // Failing to write leaves nothing better to do; the exit code says it.
    let _ = writeln!(messages, "{}", Strings::new(locale).label(id));
}

/// Builds the detector and, when the paths name them, the landmarker and
/// the background model, through the pipeline's factories, from the given
/// paths or else the installation's. An installation always names the
/// landmark and background models, so only a development start without
/// `--landmark-model` or `--segmenter-model` skips one, and says so; a
/// named model whose file is missing or cannot be built fails the check.
/// Last, the multiclass model where it is installed ([`check_multiclass`]).
/// Each failure is logged where it happens; each model built is dropped at
/// once.
fn build_models(paths: Option<Paths>) -> Result<(), StageError> {
    let paths = match paths {
        Some(paths) => paths,
        None => install::installed()?,
    };
    let landmarks = install::landmark_source(&paths);
    let segmenter = install::segmenter_source(&paths);
    yunet_factory(install::detector_source(paths.clone()))()?;
    tracing::info!("self-check: runtime loaded and detector ready");
    match landmarks {
        Some(source) => {
            landmark_factory(source)()?;
            tracing::info!("self-check: landmarker ready");
        }
        None => tracing::info!("self-check: no landmark model was given; not checked"),
    }
    match segmenter {
        Some(source) => {
            segmenter_factory(source)()?;
            tracing::info!("self-check: background model ready");
        }
        None => tracing::info!("self-check: no background model was given; not checked"),
    }
    check_multiclass(&paths)
}

/// The multiclass model, when it is installed (`install::segmenter_start`:
/// the macOS layout and the file present): its digest and one build on the
/// CPU provider, no run and no CoreML cache; logs its line when it is
/// ready. Not installed: nothing, no line.
///
/// # Errors
///
/// `stage: Segment`, `Fatal`, as `pipeline::multiclass_shape_check`.
fn check_multiclass(paths: &Paths) -> Result<(), StageError> {
    if install::segmenter_start(paths) != SegmenterKind::Multiclass {
        return Ok(());
    }
    let Some(source) = install::multiclass_source(paths) else {
        return Ok(());
    };
    multiclass_shape_check(&paths.runtime_library, &source)?;
    tracing::info!("self-check: multiclass background model ready");
    Ok(())
}

/// The self-check's exit code: 0 only when the models were built and no
/// step of `hardened` failed (plan H4). A failure of the landmarker (stage
/// `Pose`), of the background model (stage `Segment`) and of the detector
/// (any other stage) log their own lines.
fn self_check_exit(models: Result<(), StageError>, hardened: &Report) -> ExitCode {
    if let Err(error) = models {
        match error.stage {
            Stage::Pose => tracing::error!("self-check failed: no landmarker"),
            Stage::Segment => tracing::error!("self-check failed: no background model"),
            _ => tracing::error!("self-check failed: no detector"),
        }
        return ExitCode::FAILURE;
    }
    if !hardened.all_done() {
        tracing::error!("self-check failed: a start-up protection failed");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tracing::Level;
    use tracing::level_filters::LevelFilter;

    use super::*;
    use crate::harden::{Outcome, Step};
    use crate::i18n::Strings;
    use crate::instance::{self, tests::Scratch};
    use crate::platform::Failure;

    const NO_DISPLAY: StartEnvironment = StartEnvironment::NoLocalDisplay;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn parsed(list: &[&str]) -> Result<Mode, UsageError> {
        parse(args(list), true)
    }

    fn at(position: usize) -> Result<Mode, UsageError> {
        Err(UsageError { position })
    }

    #[test]
    fn no_argument_is_idle_in_every_build() {
        assert_eq!(parse(args(&[]), true), Ok(Mode::Idle(None)));
        assert_eq!(parse(args(&[]), false), Ok(Mode::Idle(None)));
    }

    #[test]
    fn the_development_arguments_choose_the_self_check() {
        assert_eq!(parsed(&["--self-check"]), Ok(Mode::SelfCheck(None)));
        let both = Ok(Mode::SelfCheck(Some(Paths {
            runtime_library: PathBuf::from("/lib/ort"),
            model: PathBuf::from("m.onnx"),
            landmark_model: None,
            segmenter_model: None,
            multiclass_model: None,
        })));
        assert_eq!(
            parsed(&[
                "--self-check",
                "--onnxruntime",
                "/lib/ort",
                "--model",
                "m.onnx"
            ]),
            both
        );
        assert_eq!(
            parsed(&[
                "--model",
                "m.onnx",
                "--onnxruntime",
                "/lib/ort",
                "--self-check"
            ]),
            both
        );
    }

    #[test]
    fn a_build_without_development_arguments_refuses_every_other_one() {
        for list in [
            &["--self-check"][..],
            &[
                "--self-check",
                "--onnxruntime",
                "/lib/ort",
                "--model",
                "m.onnx",
            ],
            &["--model", "m.onnx"],
            &["--landmark-model", "l.onnx"],
            &[
                "--onnxruntime",
                "/lib/ort",
                "--model",
                "m.onnx",
                "--landmark-model",
                "l.onnx",
            ],
            &["anything"],
        ] {
            assert_eq!(parse(args(list), false), at(1), "{list:?}");
        }
    }

    /// The landmark model's path is optional, and taken only together with
    /// both of ADR-0019's paths.
    #[test]
    fn the_landmark_model_is_taken_only_with_both_other_paths() {
        let all = [
            "--self-check",
            "--landmark-model",
            "l.onnx",
            "--onnxruntime",
            "/lib/ort",
            "--model",
            "m.onnx",
        ];
        assert_eq!(
            parsed(&all),
            Ok(Mode::SelfCheck(Some(Paths {
                runtime_library: PathBuf::from("/lib/ort"),
                model: PathBuf::from("m.onnx"),
                landmark_model: Some(PathBuf::from("l.onnx")),
                segmenter_model: None,
                multiclass_model: None,
            })))
        );
        assert_eq!(
            parsed(&["--self-check", "--landmark-model", "l.onnx"]),
            at(2)
        );
        assert_eq!(
            parsed(&["--landmark-model", "l.onnx", "--model", "m.onnx"]),
            at(1)
        );
        assert_eq!(
            parsed(&["--onnxruntime", "/lib/ort", "--landmark-model", "l.onnx"]),
            at(1)
        );
        assert_eq!(parsed(&["--landmark-model"]), at(2));
        assert_eq!(
            parsed(&["--landmark-model", "a", "--landmark-model", "b"]),
            at(3)
        );
        let without = parsed(&["--onnxruntime", "/lib/ort", "--model", "m.onnx"]);
        let Ok(Mode::Idle(Some(paths))) = without else {
            panic!("{without:?}");
        };
        assert_eq!(paths.landmark_model, None);
    }

    /// The background model's path is optional, and taken only together
    /// with both of ADR-0019's paths, as the landmark model's is.
    #[test]
    fn the_segmenter_model_is_taken_only_with_both_other_paths() {
        let all = [
            "--self-check",
            "--segmenter-model",
            "s.onnx",
            "--onnxruntime",
            "/lib/ort",
            "--model",
            "m.onnx",
        ];
        assert_eq!(
            parsed(&all),
            Ok(Mode::SelfCheck(Some(Paths {
                runtime_library: PathBuf::from("/lib/ort"),
                model: PathBuf::from("m.onnx"),
                landmark_model: None,
                segmenter_model: Some(PathBuf::from("s.onnx")),
                multiclass_model: None,
            })))
        );
        assert_eq!(
            parsed(&["--self-check", "--segmenter-model", "s.onnx"]),
            at(2)
        );
        assert_eq!(parsed(&["--segmenter-model", "s.onnx"]), at(1));
        assert_eq!(
            parsed(&["--onnxruntime", "/lib/ort", "--segmenter-model", "s.onnx"]),
            at(1)
        );
        assert_eq!(parsed(&["--segmenter-model"]), at(2));
        assert_eq!(
            parsed(&["--segmenter-model", "a", "--segmenter-model", "b"]),
            at(3)
        );
        assert_eq!(parse(args(&["--segmenter-model", "s.onnx"]), false), at(1));
        let window = parsed(&all[1..]);
        let Ok(Mode::Idle(Some(paths))) = window else {
            panic!("{window:?}");
        };
        assert_eq!(paths.segmenter_model, Some(PathBuf::from("s.onnx")));
        let without = parsed(&["--onnxruntime", "/lib/ort", "--model", "m.onnx"]);
        let Ok(Mode::Idle(Some(paths))) = without else {
            panic!("{without:?}");
        };
        assert_eq!(paths.segmenter_model, None);
    }

    #[test]
    fn unknown_repeated_and_value_less_arguments_are_usage_errors() {
        assert_eq!(parsed(&["--verbose"]), at(1));
        assert_eq!(parsed(&["--self-check", "--self-check"]), at(2));
        assert_eq!(
            parsed(&["--self-check", "--model", "a", "--model", "b"]),
            at(4)
        );
        assert_eq!(parsed(&["--self-check", "--onnxruntime"]), at(3));
        assert_eq!(parsed(&["--self-check", "--model"]), at(3));
    }

    /// ADR-0019: a development build takes both paths, or neither.
    #[test]
    fn one_path_without_the_other_is_a_usage_error() {
        assert_eq!(
            parsed(&["--self-check", "--onnxruntime", "/lib/ort"]),
            at(2)
        );
        assert_eq!(parsed(&["--self-check", "--model", "m.onnx"]), at(2));
        assert_eq!(parsed(&["--model", "m.onnx", "--self-check"]), at(1));
    }

    /// ADR-0019's development paths, without `--self-check`, go to the
    /// window's loop; still only both together.
    #[test]
    fn development_paths_reach_the_window_opener() {
        let list = ["--onnxruntime", "/lib/ort", "--model", "m.onnx"];
        let paths = Paths {
            runtime_library: PathBuf::from("/lib/ort"),
            model: PathBuf::from("m.onnx"),
            landmark_model: None,
            segmenter_model: None,
            multiclass_model: None,
        };
        assert_eq!(parsed(&list), Ok(Mode::Idle(Some(paths.clone()))));
        assert_eq!(parsed(&["--onnxruntime", "/lib/ort"]), at(1));
        assert_eq!(parsed(&["--model", "m.onnx"]), at(1));
        let (expected, environment) = settled();
        let idle = ran(args(&list), true, &done(), &environment);
        assert_eq!(idle.code, ExitCode::from(OPENED));
        assert_eq!(idle.opened, Some((expected, Some(paths))));
    }

    #[test]
    fn the_paths_are_still_refused_in_a_release_build() {
        let two = &["--onnxruntime", "/lib/ort", "--model", "m.onnx"][..];
        let three = &[
            "--onnxruntime",
            "/lib/ort",
            "--model",
            "m.onnx",
            "--landmark-model",
            "l.onnx",
        ][..];
        for list in [two, three] {
            assert_eq!(parse(args(list), false), at(1), "{list:?}");
            let (_, environment) = settled();
            let refused = ran(args(list), false, &done(), &environment);
            assert_eq!(refused.code, ExitCode::from(2), "{list:?}");
            assert_eq!(refused.opened, None, "{list:?}");
        }
    }

    /// The exit code the test opener returns, so a test can tell it from
    /// `run`'s own codes.
    const OPENED: u8 = 7;

    /// What one call of `run` did: its exit code, the `Settled` and the
    /// paths the opener was called with (if it was), and what it wrote to
    /// `messages`.
    struct Ran {
        code: ExitCode,
        opened: Option<(Settled, Option<Paths>)>,
        messages: String,
        /// The token the opener was given, when it was called.
        outcome: Option<Option<Token>>,
        /// The `Settled` the host of a start by a camera was opened with,
        /// when that opener was called.
        camera_opened: Option<Settled>,
    }

    /// The opener of a camera start's host for a `run` that must never
    /// call it.
    fn no_camera_host(_: &Settled, _: SharedLock) -> ExitCode {
        panic!("the host of a start by a camera was opened");
    }

    fn ran(
        list: impl IntoIterator<Item = OsString>,
        accept_development: bool,
        hardened: &Report,
        environment: &StartEnvironment,
    ) -> Ran {
        let scratch = Scratch::new("ran");
        ran_locked(
            list,
            accept_development,
            hardened,
            environment,
            a_lock(&scratch),
        )
    }

    /// The real lock, in a scratch directory of the test's own.
    fn a_lock(scratch: &Scratch) -> impl FnOnce(Start) -> Result<InstanceLock, Refusal> + '_ {
        |_| instance::acquire(Some(&scratch.dir()), 1, &mut || {})
    }

    fn ran_locked(
        list: impl IntoIterator<Item = OsString>,
        accept_development: bool,
        hardened: &Report,
        environment: &StartEnvironment,
        lock: impl FnOnce(Start) -> Result<InstanceLock, Refusal>,
    ) -> Ran {
        let mut opened = None;
        let mut outcome = None;
        let mut camera_opened = None;
        let mut messages = Vec::new();
        let opener = |settled: &Settled, paths: Option<Paths>, _: SharedLock, token| {
            assert!(opened.is_none(), "the opener runs at most once");
            opened = Some((settled.clone(), paths));
            outcome = Some(token);
            ExitCode::from(OPENED)
        };
        let camera_opener = |settled: &Settled, _: SharedLock| {
            camera_opened = Some(settled.clone());
            ExitCode::from(OPENED)
        };
        let code = run(
            list,
            accept_development,
            hardened,
            environment,
            &LogSlot::off(),
            opener,
            camera_opener,
            quiet_reads(),
            lock,
            &mut messages,
        );
        let messages = String::from_utf8(messages).unwrap();
        Ran {
            code,
            opened,
            messages,
            outcome,
            camera_opened,
        }
    }

    /// The line `run` writes for `id`, in the language this machine's
    /// settings choose.
    fn line(id: &str) -> String {
        let locale = i18n::resolve(LanguageChoice::System, &i18n::system_languages());
        let text = Strings::new(locale).label(id);
        assert_ne!(text, id, "{id} has no text");
        format!("{text}\n")
    }

    fn settled() -> (Settled, StartEnvironment) {
        let settled = Settled::for_tests(true, true, true);
        (settled.clone(), StartEnvironment::Settled(settled))
    }

    #[test]
    fn run_exits_2_on_a_usage_error_and_0_when_idle() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let (_, settled) = settled();
        assert_eq!(
            ran(args(&["--self-check"]), false, &done, &NO_DISPLAY).code,
            ExitCode::from(2)
        );
        assert_eq!(
            ran(args(&["--verbose"]), true, &done, &NO_DISPLAY).code,
            ExitCode::from(2)
        );
        let scratch = Scratch::new("idle");
        let idle = |code: u8| {
            let opener = |_: &Settled, _, _, _| ExitCode::from(code);
            let lock = a_lock(&scratch);
            run(
                args(&[]),
                false,
                &done,
                &settled,
                &LogSlot::off(),
                opener,
                no_camera_host,
                quiet_reads(),
                lock,
                &mut Vec::new(),
            )
        };
        assert_eq!(idle(0), ExitCode::SUCCESS);
        assert_eq!(idle(3), ExitCode::from(3));
    }

    #[test]
    fn idle_opens_the_window_only_when_settled() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let (expected, environment) = settled();
        for accept_development in [true, false] {
            let idle = ran(args(&[]), accept_development, &done, &environment);
            assert_eq!(idle.code, ExitCode::from(OPENED));
            assert_eq!(idle.opened, Some((expected.clone(), None)));
            assert_eq!(idle.messages, "");
        }
        let failed = StartEnvironment::Failed(Failure::Exec);
        for environment in [&NO_DISPLAY, &failed] {
            let idle = ran(args(&[]), true, &done, environment);
            assert_eq!(idle.opened, None, "{environment:?}");
        }
    }

    #[test]
    fn no_local_display_prints_its_message_and_exits_1() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let mut result = None;
        let text = logged(|| result = Some(ran(args(&[]), true, &done, &NO_DISPLAY)));
        let idle = result.unwrap();
        assert_eq!(idle.code, ExitCode::FAILURE);
        assert_eq!(idle.opened, None);
        assert_eq!(idle.messages, line("start-no-local-display"));
        assert!(text.contains(" ERROR ") && text.contains("no local display"));
    }

    #[test]
    fn a_failed_start_prints_its_message_and_exits_1() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        for kind in [Failure::NoExecutable, Failure::Exec, Failure::NotSettled] {
            let failed = StartEnvironment::Failed(kind);
            for list in [args(&[]), a_missing_runtime(), args(&["--verbose"])] {
                let mut result = None;
                let text = logged(|| result = Some(ran(list.clone(), true, &done, &failed)));
                let result = result.unwrap();
                assert_eq!(result.code, ExitCode::FAILURE, "{kind:?} {list:?}");
                assert_eq!(result.opened, None, "{kind:?} {list:?}");
                assert_eq!(result.messages, line("start-could-not-start"));
                assert!(text.contains("could not be settled"), "{text}");
                // The self-check did not run: none of its lines was logged.
                for line in [
                    "self-check failed: no detector",
                    "self-check failed: no landmarker",
                    "self-check failed: a start-up protection failed",
                    "self-check: runtime loaded and detector ready",
                    "self-check: landmarker ready",
                    "self-check: no landmark model was given; not checked",
                    "self-check failed: no background model",
                    "self-check: background model ready",
                    "self-check: no background model was given; not checked",
                ] {
                    assert!(!text.contains(line), "{text}");
                }
            }
        }
    }

    #[test]
    fn start_lines_are_written_in_the_given_locale() {
        let expected = [
            (
                Locale::En,
                "start-no-local-display",
                "Garim needs a display on this computer. It does not start on a remote display.\n",
            ),
            (
                Locale::En,
                "start-could-not-start",
                "Garim could not start. Please run it again.\n",
            ),
            (
                Locale::Ko,
                "start-no-local-display",
                "가림은 이 컴퓨터에 연결된 화면에서만 켤 수 있어요. 원격 화면에서는 켜지지 않아요.\n",
            ),
            (
                Locale::Ko,
                "start-could-not-start",
                "가림을 시작하지 못했어요. 다시 실행해 주세요.\n",
            ),
        ];
        for (locale, id, line) in expected {
            let mut messages = Vec::new();
            tell(&mut messages, locale, id);
            assert_eq!(
                String::from_utf8(messages).unwrap(),
                line,
                "{locale:?} {id}"
            );
        }
    }

    #[test]
    fn the_self_check_and_usage_errors_write_no_message_and_open_no_window() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let (_, settled) = settled();
        for environment in [&NO_DISPLAY, &settled] {
            for (list, accept_development) in [
                (a_missing_runtime(), true),
                (args(&["--self-check"]), false),
                (args(&["--verbose"]), true),
            ] {
                let result = ran(list.clone(), accept_development, &done, environment);
                assert_ne!(result.code, ExitCode::SUCCESS, "{list:?}");
                assert_eq!(result.opened, None, "{list:?} {environment:?}");
                assert_eq!(result.messages, "", "{list:?} {environment:?}");
            }
        }
    }

    #[test]
    fn a_writer_that_fails_does_not_change_the_exit_code() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let failed = StartEnvironment::Failed(Failure::Exec);
        for environment in [&NO_DISPLAY, &failed] {
            let opener = |_: &Settled, _, _, _| ExitCode::SUCCESS;
            let lock = |_| Err(Refusal::Held);
            let code = run(
                args(&[]),
                true,
                &done,
                environment,
                &LogSlot::off(),
                opener,
                no_camera_host,
                quiet_reads(),
                lock,
                &mut Broken,
            );
            assert_eq!(code, ExitCode::FAILURE, "{environment:?}");
        }
    }

    #[test]
    fn a_self_check_without_a_runtime_exits_1() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let missing = std::env::temp_dir().join("garim-no-such-dir/libonnxruntime");
        let list = [
            OsString::from("--self-check"),
            OsString::from("--onnxruntime"),
            missing.into_os_string(),
            OsString::from("--model"),
            OsString::from("m.onnx"),
        ];
        assert_eq!(ran(list, true, &done, &NO_DISPLAY).code, ExitCode::from(1));
    }

    #[test]
    fn the_self_check_exits_0_only_when_built_and_hardened() {
        let done = Report::with_steps([
            Some((Step::NotDumpable, Outcome::Skipped)),
            Some((Step::CoreLimit, Outcome::Done)),
            None,
            None,
        ]);
        let failed = Report::with_steps([
            Some((Step::ErrorMode, Outcome::Done)),
            Some((Step::ErrorReportHeap, Outcome::Failed(5))),
            None,
            None,
        ]);
        let detect = Err(StageError {
            stage: garim_core::Stage::Detect,
            recovery: garim_core::Recovery::Fatal,
        });
        let pose = Err(StageError {
            stage: garim_core::Stage::Pose,
            recovery: garim_core::Recovery::Fatal,
        });
        let segment = Err(StageError {
            stage: garim_core::Stage::Segment,
            recovery: garim_core::Recovery::Fatal,
        });
        assert_eq!(self_check_exit(Ok(()), &done), ExitCode::SUCCESS);
        assert_eq!(self_check_exit(Ok(()), &failed), ExitCode::from(1));
        let no_detector = "self-check failed: no detector";
        let no_landmarker = "self-check failed: no landmarker";
        let no_background = "self-check failed: no background model";
        let lines = [no_detector, no_landmarker, no_background];
        for report in [&done, &failed] {
            for (models, line) in [
                (detect, no_detector),
                (pose, no_landmarker),
                (segment, no_background),
            ] {
                let mut code = None;
                let text = logged(|| code = Some(self_check_exit(models, report)));
                assert_eq!(code, Some(ExitCode::from(1)), "{models:?}");
                assert!(text.contains(line), "{text}");
                for other in lines.iter().filter(|other| **other != line) {
                    assert!(!text.contains(other), "{text}");
                }
            }
        }
    }

    /// Everything logged on this thread while `body` runs, one formatted
    /// event per line.
    fn logged(body: impl FnOnce()) -> String {
        crate::test_log::captured(body)
    }

    const MULTICLASS_READY: &str = "self-check: multiclass background model ready";

    /// Paths with the test's ONNX Runtime library and `multiclass` as the
    /// installed multiclass model; the other models are not looked at.
    fn with_multiclass(multiclass: Option<PathBuf>) -> Paths {
        let library = std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY")
            .map(PathBuf::from)
            .expect("GARIM_ONNXRUNTIME_TEST_LIBRARY");
        Paths {
            runtime_library: library,
            model: PathBuf::from("unused.onnx"),
            landmark_model: None,
            segmenter_model: None,
            multiclass_model: multiclass,
        }
    }

    fn bundled_multiclass() -> PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/selfie_multiclass")
            .join(install::MULTICLASS_FILE)
    }

    #[test]
    fn the_self_check_builds_the_installed_multiclass_model() {
        let paths = with_multiclass(Some(bundled_multiclass()));
        let mut result = None;
        let text = logged(|| result = Some(check_multiclass(&paths)));
        assert_eq!(result, Some(Ok(())));
        assert_eq!(text.matches(MULTICLASS_READY).count(), 1, "{text}");
    }

    #[test]
    fn a_damaged_multiclass_file_fails_the_self_check() {
        let scratch = Scratch::new("self-check-multiclass");
        std::fs::create_dir_all(scratch.dir()).unwrap();
        let damaged = scratch.dir().join(install::MULTICLASS_FILE);
        std::fs::write(&damaged, b"not the bundled model").unwrap();
        let paths = with_multiclass(Some(damaged));
        let mut result = None;
        let text = logged(|| result = Some(check_multiclass(&paths)));
        assert_eq!(
            result,
            Some(Err(StageError {
                stage: Stage::Segment,
                recovery: garim_core::Recovery::Fatal,
            }))
        );
        assert!(!text.contains(MULTICLASS_READY), "{text}");
    }

    /// A broken multiclass file fails the self-check command only, as a
    /// broken model of the installation does: a release build refuses
    /// `--self-check` (a real start never builds the models here; there the
    /// pipeline falls back to the landscape model and the cover goes on),
    /// and the command's failure is exit 1 with the background model's line.
    #[test]
    fn a_broken_multiclass_file_fails_only_the_self_check_command() {
        assert_eq!(parse(args(&["--self-check"]), false), at(1));
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let failed = Err(StageError {
            stage: Stage::Segment,
            recovery: garim_core::Recovery::Fatal,
        });
        let mut code = None;
        let text = logged(|| code = Some(self_check_exit(failed, &done)));
        assert_eq!(code, Some(ExitCode::FAILURE));
        assert!(
            text.contains("self-check failed: no background model"),
            "{text}"
        );
    }

    /// Not installed (another layout, a development start, or no file): no
    /// build, no line, no failure.
    #[test]
    fn the_self_check_skips_a_multiclass_model_that_is_not_installed() {
        let scratch = Scratch::new("self-check-no-multiclass");
        for multiclass in [None, Some(scratch.dir().join("missing.onnx"))] {
            let paths = with_multiclass(multiclass);
            let mut result = None;
            let text = logged(|| result = Some(check_multiclass(&paths)));
            assert_eq!(result, Some(Ok(())));
            assert_eq!(text, "", "{paths:?}");
        }
    }

    #[test]
    fn report_warns_of_a_failed_step_with_its_code() {
        let report = Report::with_steps([
            Some((Step::NotDumpable, Outcome::Skipped)),
            Some((Step::CoreLimit, Outcome::Failed(1))),
            None,
            None,
        ]);
        let text = logged(|| self::report(&report));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains(" INFO ") && lines[0].contains("NotDumpable"));
        assert!(lines[0].contains("Skipped"), "{text}");
        assert!(lines[1].contains(" WARN ") && lines[1].contains("CoreLimit"));
        assert!(lines[1].contains("code=1"), "{text}");
    }

    #[test]
    fn report_says_info_for_steps_done() {
        let report = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let text = logged(|| self::report(&report));
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(
            text.contains(" INFO ") && text.contains("CoreLimit"),
            "{text}"
        );
    }

    fn a_missing_runtime() -> Vec<OsString> {
        let missing = std::env::temp_dir().join("garim-no-such-dir/libonnxruntime");
        vec![
            OsString::from("--self-check"),
            OsString::from("--onnxruntime"),
            missing.into_os_string(),
            OsString::from("--model"),
            OsString::from("m.onnx"),
        ]
    }

    #[test]
    fn no_local_display_does_not_stop_the_self_check() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let mut code = None;
        let text = logged(|| code = Some(ran(a_missing_runtime(), true, &done, &NO_DISPLAY).code));
        // The self-check ran and failed on its own account.
        assert_eq!(code, Some(ExitCode::FAILURE));
        assert!(text.contains("self-check failed: no detector"), "{text}");
        assert!(!text.contains("could not be settled"), "{text}");
    }

    #[test]
    fn a_settled_environment_runs_the_self_check_as_before() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let (_, settled) = settled();
        let mut code = None;
        let text = logged(|| code = Some(ran(a_missing_runtime(), true, &done, &settled).code));
        assert_eq!(code, Some(ExitCode::FAILURE));
        assert!(text.contains("self-check failed: no detector"), "{text}");
        assert!(!text.contains("could not be settled"), "{text}");
        assert_eq!(
            ran(args(&["--verbose"]), true, &done, &settled).code,
            ExitCode::from(2)
        );
    }

    fn done() -> Report {
        Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None])
    }

    #[test]
    fn a_held_lock_says_so_once_and_exits_0_without_a_window() {
        let (_, settled) = settled();
        let mut result = None;
        let text = logged(|| {
            let held = |_| Err(Refusal::Held);
            result = Some(ran_locked(args(&[]), true, &done(), &settled, held));
        });
        let result = result.unwrap();
        assert_eq!(result.code, ExitCode::SUCCESS);
        assert_eq!(result.opened, None);
        assert_eq!(result.messages, line("start-already-running"));
        assert!(
            text.contains(" INFO ") && text.contains("already running"),
            "{text}"
        );
    }

    #[test]
    fn an_unavailable_lock_says_so_and_exits_1_without_a_window() {
        let (_, settled) = settled();
        let mut result = None;
        let text = logged(|| {
            let unavailable = |_| Err(Refusal::Unavailable(std::io::ErrorKind::PermissionDenied));
            result = Some(ran_locked(args(&[]), true, &done(), &settled, unavailable));
        });
        let result = result.unwrap();
        assert_eq!(result.code, ExitCode::FAILURE);
        assert_eq!(result.opened, None);
        assert_eq!(result.messages, line("start-instance-check-failed"));
        assert!(
            text.contains(" ERROR ") && text.contains("PermissionDenied"),
            "{text}"
        );
    }

    #[test]
    fn only_a_window_start_or_a_readers_start_takes_the_lock() {
        let (_, settled) = settled();
        let failed = StartEnvironment::Failed(Failure::Exec);
        for (list, environment, expected) in [
            (a_missing_runtime(), &settled, false),
            (args(&["--verbose"]), &settled, false),
            (args(&[]), &NO_DISPLAY, false),
            (args(&[]), &failed, false),
            (by_camera_args(), &failed, false),
            (args(&[]), &settled, true),
            (by_camera_args(), &settled, true),
            (by_camera_args(), &NO_DISPLAY, true),
        ] {
            let mut taken = false;
            let lock = |_| {
                taken = true;
                Err(Refusal::Held)
            };
            let result = ran_locked(list.clone(), true, &done(), environment, lock);
            assert_eq!(taken, expected, "{list:?} {environment:?}");
            assert_eq!(result.opened, None, "{list:?} {environment:?}");
        }
    }

    fn by_camera_args() -> Vec<OsString> {
        vec![OsString::from(garim_vcam::STARTED_BY_CAMERA_ARGUMENT)]
    }

    /// `main`'s lock step asks a running Garim to show its window only for
    /// a window start, so the start it is given must be the right one.
    #[test]
    fn a_window_start_asks_for_the_lock_as_a_window_start() {
        let (_, settled) = settled();
        let mut given = Vec::new();
        let lock = |start| {
            given.push(start);
            Err(Refusal::Held)
        };
        ran_locked(args(&[]), true, &done(), &settled, lock);
        assert_eq!(given, [Start::Window]);
    }

    /// A start by a camera reader never asks a running Garim to show its
    /// window, with a display or without one.
    #[test]
    fn a_start_by_the_camera_asks_for_the_lock_as_a_camera_start() {
        let (_, settled) = settled();
        for environment in [&settled, &NO_DISPLAY] {
            let mut given = Vec::new();
            let lock = |start| {
                given.push(start);
                Err(Refusal::Held)
            };
            ran_locked(by_camera_args(), false, &done(), environment, lock);
            assert_eq!(given, [Start::Camera], "{environment:?}");
        }
    }

    fn outcome(token: &str) -> Vec<OsString> {
        vec![OsString::from(format!("--update-outcome={token}"))]
    }

    /// The installer starts Garim again with its outcome; a release build
    /// takes it, alone, as a development build does.
    #[test]
    fn an_update_outcome_is_accepted_in_a_release_build() {
        for accept_development in [false, true] {
            assert_eq!(
                parse(outcome("installed"), accept_development),
                Ok(Mode::UpdateOutcome(Token::Installed)),
                "{accept_development}"
            );
        }
    }

    #[test]
    fn each_known_token_and_an_unknown_well_formed_one() {
        let longest = "a".repeat(32);
        for (token, read) in [
            ("installed", Token::Installed),
            ("in-use", Token::InUse),
            ("failed", Token::Failed),
            // Sent by the Windows setup program when Garim itself holds its
            // program file: well-formed and unknown, shown by the general
            // sentence.
            ("held-by-garim", Token::Unknown),
            ("restarted-later", Token::Unknown),
            ("-", Token::Unknown),
            (longest.as_str(), Token::Unknown),
        ] {
            assert_eq!(
                parse(outcome(token), false),
                Ok(Mode::UpdateOutcome(read)),
                "{token}"
            );
        }
    }

    #[test]
    fn a_malformed_token_and_an_extra_argument_are_refused() {
        let too_long = "a".repeat(33);
        for token in [
            "",
            "Installed",
            "in_use",
            "in use",
            "faile1",
            too_long.as_str(),
            "é",
        ] {
            for accept_development in [false, true] {
                assert_eq!(
                    parse(outcome(token), accept_development),
                    Err(UsageError { position: 1 }),
                    "{token:?}"
                );
            }
        }
        for list in [
            vec!["--update-outcome"],
            vec!["--update-outcome", "installed"],
            vec!["--update-outcome=installed", "--update-outcome=installed"],
            vec!["--update-outcome=installed", "--self-check"],
            vec!["--self-check", "--update-outcome=installed"],
        ] {
            assert!(parse(args(&list), false).is_err(), "{list:?}");
            assert!(parse(args(&list), true).is_err(), "{list:?}");
        }
        let camera_too = vec![
            OsString::from("--update-outcome=installed"),
            OsString::from(garim_vcam::STARTED_BY_CAMERA_ARGUMENT),
        ];
        assert!(parse(camera_too, false).is_err());
    }

    /// The installer may start Garim with its outcome while the old host is
    /// still open (it stayed, or was slow to close): that start asks the
    /// lock as an outcome's start, so `main` asks no window to show, and
    /// when the lock is held it ends with exit 0 and writes nothing.
    #[test]
    fn a_token_start_that_finds_the_lock_held_exits_without_asking_the_window_to_show() {
        let (_, settled) = settled();
        let mut given = Vec::new();
        let lock = |start| {
            given.push(start);
            Err(Refusal::Held)
        };
        let result = ran_locked(outcome("installed"), false, &done(), &settled, lock);
        assert_eq!(given, [Start::Outcome]);
        assert_eq!(result.code, ExitCode::SUCCESS);
        assert_eq!(result.opened, None);
        assert_eq!(result.messages, "");
    }

    /// A start with an outcome opens the window as a window start does and
    /// hands it the token; one without hands none.
    #[test]
    fn a_token_start_hands_its_token_to_the_window() {
        let (_, settled) = settled();
        for (list, token) in [(outcome("in-use"), Some(Token::InUse)), (args(&[]), None)] {
            let scratch = Scratch::new("token-opened");
            let result = ran_locked(list.clone(), false, &done(), &settled, a_lock(&scratch));
            assert_eq!(result.code, ExitCode::from(OPENED), "{list:?}");
            assert_eq!(result.outcome, Some(token), "{list:?}");
        }
    }

    #[test]
    fn the_camera_argument_alone_is_by_camera_in_every_build() {
        for accept_development in [true, false] {
            assert_eq!(
                parse(by_camera_args(), accept_development),
                Ok(Mode::ByCamera),
                "{accept_development}"
            );
        }
    }

    /// The parser follows the constant the driver side is generated from;
    /// a near spelling is not it.
    #[test]
    fn the_camera_argument_is_the_one_the_driver_side_spells() {
        let spelled = garim_vcam::STARTED_BY_CAMERA_ARGUMENT;
        assert_eq!(parse(args(&[spelled]), false), Ok(Mode::ByCamera));
        let longer = format!("{spelled}x");
        let upper = spelled.to_uppercase();
        let shorter = &spelled[..spelled.len() - 1];
        for near in [longer.as_str(), upper.as_str(), shorter] {
            assert_eq!(parse(args(&[near]), false), at(1), "{near}");
            assert_eq!(parse(args(&[near]), true), at(1), "{near}");
        }
    }

    #[test]
    fn the_camera_argument_with_anything_else_is_a_usage_error() {
        let camera = garim_vcam::STARTED_BY_CAMERA_ARGUMENT;
        let release = [
            &[camera, "extra"][..],
            &["extra", camera],
            &[camera, camera],
            &[camera, ""],
            &["--self-check", camera],
            &[camera, "--onnxruntime", "/lib/ort", "--model", "m.onnx"],
        ];
        for list in release {
            assert_eq!(parse(args(list), false), at(1), "{list:?}");
        }
        let development: [(&[&str], usize); 8] = [
            (&[camera, "extra"], 1),
            (&["extra", camera], 1),
            (&[camera, camera], 1),
            (&[camera, ""], 1),
            (&[camera, "--self-check"], 1),
            (&["--self-check", camera], 2),
            (
                &["--onnxruntime", "/lib/ort", "--model", "m.onnx", camera],
                5,
            ),
            (
                &[camera, "--onnxruntime", "/lib/ort", "--model", "m.onnx"],
                1,
            ),
        ];
        for (list, position) in development {
            assert_eq!(parse(args(list), true), at(position), "{list:?}");
        }
    }

    /// One call of `run` with the camera argument, the lines it logged,
    /// and how often `lock` was called.
    fn ran_by_camera(
        environment: &StartEnvironment,
        lock: impl FnOnce(Start) -> Result<InstanceLock, Refusal>,
    ) -> (Ran, String, usize) {
        let mut calls = 0;
        let mut result = None;
        let text = logged(|| {
            let counted = |start| {
                calls += 1;
                lock(start)
            };
            result = Some(ran_locked(
                by_camera_args(),
                false,
                &done(),
                environment,
                counted,
            ));
        });
        (result.unwrap(), text, calls)
    }

    fn assert_one_line(text: &str, level: &str, words: &str) {
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1, "{text}");
        assert!(
            lines[0].contains(level) && lines[0].contains(words),
            "{text}"
        );
    }

    const READER_SECOND: &str =
        "started by a camera reader; Garim is already running; this start ends";
    const READER_NO_LOCK: &str =
        "started by a camera reader; the one-instance lock could not be tried";

    #[test]
    fn a_reader_started_first_instance_ends_at_once_with_one_log_line() {
        let (_, settled) = settled();
        for environment in [&settled, &NO_DISPLAY] {
            let scratch = Scratch::new("reader-first");
            steps();
            let result = camera_start(environment, false, quiet_reads(), a_lock(&scratch));
            assert_eq!(result.code, ExitCode::SUCCESS, "{environment:?}");
            assert_eq!(result.opened, None, "{environment:?}");
            assert_eq!(steps(), ["lock"], "{environment:?}");
            assert_one_line(&result.text, " INFO ", READER_NO_HOST);
            // The lock was released before `by_camera` returned.
            assert!(instance::acquire(Some(&scratch.dir()), 1, &mut || {}).is_ok());
        }
    }

    /// Silently: nothing is written for the user; the log line still is.
    #[test]
    fn a_reader_started_second_instance_ends_silently() {
        let (_, settled) = settled();
        for environment in [&settled, &NO_DISPLAY] {
            let scratch = Scratch::new("reader-second");
            let first = instance::acquire(Some(&scratch.dir()), 1, &mut || {});
            assert!(first.is_ok());
            let (result, text, calls) = ran_by_camera(environment, a_lock(&scratch));
            assert_eq!(result.code, ExitCode::SUCCESS, "{environment:?}");
            assert_eq!(result.opened, None, "{environment:?}");
            assert_eq!(result.messages, "", "{environment:?}");
            assert_eq!(calls, 1, "{environment:?}");
            assert_one_line(&text, " INFO ", READER_SECOND);
            drop(first);
        }
    }

    /// Silently: nothing is written for the user; the log line still is.
    #[test]
    fn a_reader_start_whose_lock_cannot_be_tried_exits_1_silently() {
        let (_, settled) = settled();
        for environment in [&settled, &NO_DISPLAY] {
            let unavailable = |_| Err(Refusal::Unavailable(std::io::ErrorKind::PermissionDenied));
            let (result, text, calls) = ran_by_camera(environment, unavailable);
            assert_eq!(result.code, ExitCode::FAILURE, "{environment:?}");
            assert_eq!(result.opened, None, "{environment:?}");
            assert_eq!(result.messages, "", "{environment:?}");
            assert_eq!(calls, 1, "{environment:?}");
            assert_one_line(&text, " ERROR ", READER_NO_LOCK);
            assert!(text.contains("PermissionDenied"), "{text}");
        }
    }

    thread_local! {
        /// The steps of one start by a camera reader, in the order the
        /// recording stubs below were called on this thread.
        static STEPS: std::cell::RefCell<Vec<&'static str>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn step(name: &'static str) {
        STEPS.with(|steps| steps.borrow_mut().push(name));
    }

    /// The steps recorded on this thread since the last call.
    fn steps() -> Vec<&'static str> {
        STEPS.with(std::cell::RefCell::take)
    }

    fn event_taken() -> LaunchEvent {
        step("event");
        LaunchEvent::Taken
    }

    fn console_yes() -> Console {
        step("console");
        Console::Yes
    }

    fn console_no() -> Console {
        step("console");
        Console::No
    }

    fn console_unknown() -> Console {
        step("console");
        Console::Unknown
    }

    /// Recording reads: the event is taken; the console answers `console`.
    fn reads(console: fn() -> Console) -> CameraReads {
        CameraReads {
            event: event_taken,
            console,
        }
    }

    /// Reads that record nothing: no event, the console's session.
    fn quiet_reads() -> CameraReads {
        CameraReads {
            event: || LaunchEvent::None,
            console: || Console::Yes,
        }
    }

    /// What one call of `by_camera` did: its exit code, the `Settled` the
    /// host's opener was given (if it was called), and the lines logged.
    struct ByCamera {
        code: ExitCode,
        opened: Option<Settled>,
        text: String,
    }

    /// `by_camera` with `lock` wrapped to record its step, and an opener
    /// that records its step and returns [`OPENED`].
    fn camera_start(
        environment: &StartEnvironment,
        has_host: bool,
        reads: CameraReads,
        lock: impl FnOnce(Start) -> Result<InstanceLock, Refusal>,
    ) -> ByCamera {
        let mut opened = None;
        let mut code = None;
        let text = logged(|| {
            let open = |settled: &Settled, _: SharedLock| {
                step("open");
                opened = Some(settled.clone());
                ExitCode::from(OPENED)
            };
            let recorded = |start| {
                step("lock");
                lock(start)
            };
            let log = LogSlot::off();
            code = Some(by_camera(
                environment,
                has_host,
                reads,
                &log,
                open,
                recorded,
            ));
        });
        ByCamera {
            code: code.unwrap(),
            opened,
            text,
        }
    }

    const READER_NO_HOST: &str =
        "started by a camera reader; no host for a camera start here; this start ends";
    const READER_OFF_CONSOLE: &str =
        "started by a camera reader; this session is not at the console; this start ends";

    #[test]
    fn a_camera_start_reads_the_event_then_the_lock_then_the_console() {
        let (_, settled) = settled();
        let scratch = Scratch::new("camera-order");
        steps();
        let result = camera_start(&settled, true, reads(console_yes), a_lock(&scratch));
        assert_eq!(result.code, ExitCode::from(OPENED));
        assert_eq!(steps(), ["event", "lock", "console", "open"]);
    }

    #[test]
    fn a_camera_start_off_the_console_releases_the_lock_and_opens_nothing() {
        let (_, settled) = settled();
        for has_host in [true, false] {
            let scratch = Scratch::new("camera-off-console");
            steps();
            let result = camera_start(&settled, has_host, reads(console_no), a_lock(&scratch));
            assert_eq!(result.code, ExitCode::SUCCESS, "{has_host}");
            assert_eq!(result.opened, None, "{has_host}");
            assert_eq!(steps(), ["event", "lock", "console"], "{has_host}");
            assert_one_line(&result.text, " INFO ", READER_OFF_CONSOLE);
            assert!(instance::acquire(Some(&scratch.dir()), 1, &mut || {}).is_ok());
        }
    }

    #[test]
    fn a_camera_start_with_an_unknown_console_goes_on() {
        let (expected, settled) = settled();
        let scratch = Scratch::new("camera-unknown-console");
        steps();
        let result = camera_start(&settled, true, reads(console_unknown), a_lock(&scratch));
        assert_eq!(result.code, ExitCode::from(OPENED));
        assert_eq!(result.opened, Some(expected));
        assert_eq!(steps(), ["event", "lock", "console", "open"]);
    }

    #[test]
    fn a_camera_start_with_a_free_lock_opens_the_host_where_one_exists() {
        let (expected, settled) = settled();
        let scratch = Scratch::new("camera-host");
        let result = camera_start(&settled, true, quiet_reads(), a_lock(&scratch));
        assert_eq!(result.code, ExitCode::from(OPENED));
        assert_eq!(result.opened, Some(expected));
        assert!(instance::acquire(Some(&scratch.dir()), 1, &mut || {}).is_ok());
    }

    #[test]
    fn a_camera_start_ends_holding_nothing_where_no_host_exists() {
        let (_, settled) = settled();
        for environment in [&settled, &NO_DISPLAY] {
            let scratch = Scratch::new("camera-no-host");
            let result = camera_start(environment, false, quiet_reads(), a_lock(&scratch));
            assert_eq!(result.code, ExitCode::SUCCESS, "{environment:?}");
            assert_eq!(result.opened, None, "{environment:?}");
            assert_one_line(&result.text, " INFO ", READER_NO_HOST);
            assert!(instance::acquire(Some(&scratch.dir()), 1, &mut || {}).is_ok());
        }
    }

    #[test]
    fn a_camera_start_with_no_display_ends_holding_nothing() {
        let scratch = Scratch::new("camera-no-display");
        let result = camera_start(&NO_DISPLAY, true, quiet_reads(), a_lock(&scratch));
        assert_eq!(result.code, ExitCode::SUCCESS);
        assert_eq!(result.opened, None);
        assert_one_line(&result.text, " INFO ", READER_NO_HOST);
        assert!(instance::acquire(Some(&scratch.dir()), 1, &mut || {}).is_ok());
    }

    /// The host is given a second handle to the lock; `by_camera` keeps
    /// its own until the host returns, so a host that drops its handle at
    /// once still finds the lock held.
    #[test]
    fn a_camera_start_keeps_the_lock_until_the_host_returns() {
        let scratch = Scratch::new("camera-kept");
        let dir = scratch.dir();
        let mut during = None;
        let held = instance::acquire(Some(&dir), 1, &mut || {}).unwrap();
        let code = with_shared(held, &LogSlot::off(), |lock| {
            drop(lock);
            during = Some(instance::acquire(Some(&dir), 1, &mut || {}).err());
            ExitCode::from(OPENED)
        });
        assert_eq!(code, ExitCode::from(OPENED));
        assert_eq!(during, Some(Some(Refusal::Held)));
        assert!(instance::acquire(Some(&dir), 1, &mut || {}).is_ok());
    }

    #[test]
    fn a_held_or_refused_lock_never_reads_the_console() {
        let (_, settled) = settled();
        type Lock = fn(Start) -> Result<InstanceLock, Refusal>;
        let cases: [(Lock, ExitCode); 3] = [
            (|_| Err(Refusal::Held), ExitCode::SUCCESS),
            (
                |_| Err(Refusal::Unavailable(std::io::ErrorKind::PermissionDenied)),
                ExitCode::FAILURE,
            ),
            (|_| Err(Refusal::BelowMedium), ExitCode::FAILURE),
        ];
        for (lock, code) in cases {
            steps();
            let result = camera_start(&settled, true, reads(console_yes), lock);
            assert_eq!(result.code, code);
            assert_eq!(result.opened, None);
            assert_eq!(steps(), ["event", "lock"]);
            assert_eq!(result.text.lines().count(), 1, "{}", result.text);
            assert!(result.text.contains("taken=true"), "{}", result.text);
        }
    }

    /// Only a camera start that opens its host holds the lock long enough
    /// to write the file; every early return ends before the slot is filled.
    #[test]
    fn a_camera_start_with_a_host_fills_the_slot_and_its_early_returns_do_not() {
        let (_, settled) = settled();
        let scratch = Scratch::new("log-camera-host");
        let logs = scratch.dir().join("logs");
        let slot = LogSlot::new(Some(logs.clone()), 0);
        tracing::subscriber::with_default(file_logger(&slot), || {
            let open = |_: &Settled, _: SharedLock| {
                tracing::info!("inside-the-camera-start");
                ExitCode::from(OPENED)
            };
            let code = by_camera(&settled, true, quiet_reads(), &slot, open, a_lock(&scratch));
            assert_eq!(code, ExitCode::from(OPENED));
            tracing::info!("after-the-camera-start");
        });
        let text = log_text(&logs);
        assert!(text.contains("inside-the-camera-start"), "{text}");
        assert!(!text.contains("after-the-camera-start"), "{text}");
        for (name, console, has_host, held) in [
            ("held", true, true, true),
            ("off-console", false, true, false),
            ("no-host", true, false, false),
        ] {
            let scratch = Scratch::new(&format!("log-camera-{name}"));
            let logs = scratch.dir().join("logs");
            let slot = LogSlot::new(Some(logs.clone()), 0);
            let camera_reads = if console {
                quiet_reads()
            } else {
                reads(console_no)
            };
            tracing::subscriber::with_default(file_logger(&slot), || {
                let open = |_: &Settled, _: SharedLock| ExitCode::from(OPENED);
                let free = a_lock(&scratch);
                let lock = |start| {
                    if held {
                        Err(Refusal::Held)
                    } else {
                        free(start)
                    }
                };
                let code = by_camera(&settled, has_host, camera_reads, &slot, open, lock);
                assert_ne!(code, ExitCode::from(OPENED), "{name}");
            });
            assert!(!logs.exists(), "{name}");
        }
    }

    /// Through `run`: a start by a camera reader with a free lock and a
    /// display opens its host exactly where this system has one, and the
    /// dispatch asks the platform's answer for this system.
    #[test]
    fn run_gives_a_camera_start_this_systems_answer_on_a_host() {
        let (expected, settled) = settled();
        let scratch = Scratch::new("camera-run");
        let result = ran_locked(by_camera_args(), false, &done(), &settled, a_lock(&scratch));
        let host = crate::platform::camera_start_has_host(crate::platform::SYSTEM);
        assert_eq!(result.camera_opened, host.then_some(expected));
        assert_eq!(result.opened, None);
        assert_eq!(result.messages, "");
        let text = include_str!("start.rs").replace("\r\n", "\n");
        let arm = text
            .lines()
            .find(|line| line.trim_start().starts_with("Ok(Mode::ByCamera) =>"))
            .unwrap_or("");
        let compact: String = text
            .lines()
            .skip_while(|line| *line != arm)
            .take_while(|line| !line.trim_start().starts_with("Err(UsageError"))
            .collect::<String>()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(
            compact.contains("crate::platform::camera_start_has_host(crate::platform::SYSTEM)"),
            "{compact}"
        );
    }

    /// Nothing before the one-instance lock step may touch AppKit or
    /// Launch Services: macOS counts a started Garim as launched only at
    /// a step after the lock step, and a Garim that restarts itself tells
    /// a living successor by the lock being held. So `run`, up to its call
    /// of `open_locked(`, names nothing of `platform` but the two types
    /// this file imports from it, and the import names only those.
    #[test]
    fn run_reaches_the_lock_step_without_a_system_call() {
        let text = include_str!("start.rs").replace("\r\n", "\n");
        let product: Vec<&str> = text
            .lines()
            .take_while(|line| line.trim() != "#[cfg(test)]")
            .collect();
        let imports: Vec<&&str> = product
            .iter()
            .filter(|line| line.starts_with("use crate::platform"))
            .collect();
        assert_eq!(
            imports,
            [&"use crate::platform::{Settled, StartEnvironment};"],
            "a new name from `platform` in start.rs"
        );
        let Some(start) = product.iter().position(|l| l.starts_with("pub fn run(")) else {
            panic!("start.rs has no line starting with `pub fn run(`");
        };
        let Some(length) = product[start..]
            .iter()
            .position(|l| l.contains("open_locked("))
        else {
            panic!("`run` has no call of `open_locked(`");
        };
        for line in &product[start..start + length] {
            let code = line.trim();
            if code.starts_with("//") {
                continue;
            }
            assert!(
                !code.contains("platform::"),
                "`{code}` in `run` before the lock step: nothing before the one-instance lock \
                 step may touch AppKit or Launch Services"
            );
        }
    }

    /// ADR-0021, "Who may feed": a start whose lock answers
    /// [`Refusal::BelowMedium`] ends with exit 1 and no window. This test
    /// proves what a start does with the refusal; its other half,
    /// `the_lock_is_not_tried_below_medium` in `main.rs`, proves that
    /// `take_instance_lock` gives the refusal before the lock is tried.
    #[test]
    fn a_host_started_below_medium_exits_before_the_instance_check() {
        let (_, settled) = settled();
        for (list, environment) in [
            (args(&[]), &settled),
            (by_camera_args(), &settled),
            (by_camera_args(), &NO_DISPLAY),
        ] {
            let window = list.is_empty();
            let mut calls = 0;
            let mut result = None;
            let text = logged(|| {
                let lock = |_| {
                    calls += 1;
                    Err(Refusal::BelowMedium)
                };
                result = Some(ran_locked(list.clone(), false, &done(), environment, lock));
            });
            let result = result.unwrap();
            let case = format!("{list:?} {environment:?}");
            assert_eq!(calls, 1, "{case}");
            assert_eq!(result.code, ExitCode::FAILURE, "{case}");
            assert_eq!(result.opened, None, "{case}");
            if window {
                assert_eq!(result.messages, line("start-limited-rights"), "{case}");
                assert_one_line(&text, " ERROR ", BELOW_MEDIUM_WINDOW);
            } else {
                assert_eq!(result.messages, "", "{case}");
                assert_one_line(&text, " WARN ", BELOW_MEDIUM_READER);
            }
        }
    }

    const BELOW_MEDIUM_WINDOW: &str = "this process may not feed Garim Camera (its integrity level is below medium or could not be judged); this start ends";
    const BELOW_MEDIUM_READER: &str =
        "started by a camera reader; this process may not feed Garim Camera; this start ends";

    #[test]
    fn the_lock_is_held_while_the_window_runs() {
        let scratch = Scratch::new("held-while-open");
        let dir = scratch.dir();
        let (_, settled) = settled();
        let mut second = None;
        let opener = |_: &Settled, _, _, _| {
            second = Some(instance::acquire(Some(&dir), 1, &mut || {}).err());
            ExitCode::from(OPENED)
        };
        let code = run(
            args(&[]),
            true,
            &done(),
            &settled,
            &LogSlot::off(),
            opener,
            no_camera_host,
            quiet_reads(),
            a_lock(&scratch),
            &mut Vec::new(),
        );
        assert_eq!(code, ExitCode::from(OPENED));
        assert_eq!(second, Some(Some(Refusal::Held)));
        assert!(instance::acquire(Some(&dir), 1, &mut || {}).is_ok());
    }

    /// The window releases and retakes the lock through the handle it is
    /// given, so that handle must be the one `run` took, held while the
    /// opener runs.
    #[test]
    fn the_window_opener_is_given_the_lock() {
        let scratch = Scratch::new("given");
        let dir = scratch.dir();
        let (_, settled) = settled();
        let mut seen = None;
        let opener = |_: &Settled, _, lock: SharedLock, _| {
            let held_by_other = instance::acquire(Some(&dir), 1, &mut || {}).err();
            // Released through the handle given, another handle takes it:
            // the handle is the one that holds the lock.
            let released = lock.borrow_mut().release().is_ok();
            let free = instance::acquire(Some(&dir), 1, &mut || {}).is_ok();
            seen = Some((held_by_other, released, free));
            ExitCode::from(OPENED)
        };
        let code = run(
            args(&[]),
            true,
            &done(),
            &settled,
            &LogSlot::off(),
            opener,
            no_camera_host,
            quiet_reads(),
            a_lock(&scratch),
            &mut Vec::new(),
        );
        assert_eq!(code, ExitCode::from(OPENED));
        assert_eq!(seen, Some((Some(Refusal::Held), true, true)));
    }

    /// Whatever the opener returns, the lock outlives it: the opener's
    /// clone is dropped when it returns, `run`'s own handle only after.
    #[test]
    fn the_lock_is_held_until_the_window_opener_has_returned() {
        for returned in [ExitCode::from(OPENED), ExitCode::FAILURE] {
            let scratch = Scratch::new("held-until-returned");
            let dir = scratch.dir();
            let (_, settled) = settled();
            let mut during = None;
            let opener = |_: &Settled, _, lock: SharedLock, _| {
                drop(lock);
                during = Some(instance::acquire(Some(&dir), 1, &mut || {}).err());
                returned
            };
            let code = run(
                args(&[]),
                true,
                &done(),
                &settled,
                &LogSlot::off(),
                opener,
                no_camera_host,
                quiet_reads(),
                a_lock(&scratch),
                &mut Vec::new(),
            );
            assert_eq!(code, returned);
            assert_eq!(during, Some(Some(Refusal::Held)), "{returned:?}");
            let after = instance::acquire(Some(&dir), 1, &mut || {});
            assert!(after.is_ok(), "{returned:?}: {after:?}");
        }
    }

    // The library names below are built from `updater::QUIET_LOG_TARGETS`
    // or quoted exactly: the repository's source scan reads test lines too
    // and exempts only the exact quoted names.

    #[test]
    fn the_quiet_targets_and_their_modules_are_dropped() {
        let targets = crate::updater::QUIET_LOG_TARGETS;
        for name in ["ureq", "ureq_proto", "rustls", "rustls_platform_verifier"] {
            assert!(targets.contains(&name), "{name}");
        }
        for name in targets {
            assert!(quiet(name), "{name}");
            assert!(quiet(&format!("{name}::client")), "{name}");
            assert!(!shown(&Level::ERROR, name), "{name}");
        }
    }

    /// A name that only begins like a quiet target is another crate; one
    /// listed target, `ureq_proto`, begins like another, `ureq`.
    #[test]
    fn a_name_that_only_begins_like_a_quiet_target_is_shown() {
        for name in crate::updater::QUIET_LOG_TARGETS {
            let other = format!("{name}x");
            assert!(!quiet(&other), "{other}");
            assert!(shown(&Level::ERROR, &other), "{other}");
        }
    }

    #[test]
    fn the_runtimes_targets_and_their_modules_are_dropped() {
        let targets = [
            "ort",
            "ort::logging",
            "ort::load_dynamic",
            "ort::ep",
            "ort::lifetime",
            "ort::session::builder::impl_commit",
        ];
        for target in targets {
            assert!(quiet(target), "{target}");
            for level in [Level::INFO, Level::WARN, Level::ERROR] {
                assert!(!shown(&level, target), "{target} at {level}");
            }
        }
    }

    /// `ort_sys` is the runtime's bindings crate, which logs nothing; the
    /// prefix rule leaves it, and any other name that only begins like
    /// `ort`, shown.
    #[test]
    fn a_name_that_only_begins_like_the_runtimes_target_is_shown() {
        for target in ["ortho", "ort_sys", "ortx"] {
            assert!(!quiet(target), "{target}");
            assert!(shown(&Level::ERROR, target), "{target}");
            assert!(shown(&Level::INFO, target), "{target}");
        }
    }

    #[test]
    fn garims_own_events_are_shown_at_info_and_not_below() {
        assert!(shown(&Level::INFO, "garim_app::keeper"));
        assert!(shown(&Level::WARN, "garim_app"));
        assert!(!shown(&Level::DEBUG, "garim_app"));
    }

    /// A writer that keeps what the subscriber writes, shared with the test.
    #[derive(Clone, Default)]
    struct Kept(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl Kept {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    impl Write for Kept {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Covers events of tracing's own macros, and that the lines carry no
    /// colour; records bridged from the `log` crate are covered by the two
    /// `a_bridged_log_record_of_a_quiet_target_*` tests.
    #[test]
    fn an_event_of_a_quiet_target_does_not_reach_the_writer() {
        let kept = Kept::default();
        let writer = kept.clone();
        tracing::subscriber::with_default(subscriber(move || writer.clone()), || {
            tracing::error!(target: "rustls", "quiet-x");
            tracing::info!(target: "garim_app", "shown-y");
        });
        let text = kept.text();
        assert!(text.contains("shown-y"), "{text}");
        assert!(!text.contains("quiet-x"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text:?}");
    }

    #[test]
    fn an_event_of_the_runtimes_target_does_not_reach_the_writer() {
        let kept = Kept::default();
        let writer = kept.clone();
        tracing::subscriber::with_default(subscriber(move || writer.clone()), || {
            tracing::error!(target: "ort::logging", "quiet-x");
            tracing::warn!(target: "ort::ep", "quiet-w");
            tracing::info!(target: "ort::load_dynamic", "quiet-i");
            tracing::info!(target: "garim_app", "shown-y");
        });
        let text = kept.text();
        assert!(text.contains("shown-y"), "{text}");
        for message in ["quiet-x", "quiet-w", "quiet-i"] {
            assert!(!text.contains(message), "{message}: {text}");
        }
    }

    /// The generic callsite a bridged record becomes an event on, as
    /// tracing-log's `loglevel_to_cs`: target "log", one field "message".
    struct Bridge;

    static BRIDGE: Bridge = Bridge;

    static BRIDGE_METADATA: tracing::Metadata<'static> = tracing::Metadata::new(
        "log event",
        "log",
        Level::ERROR,
        None,
        None,
        None,
        tracing::field::FieldSet::new(&["message"], tracing::callsite::Identifier(&BRIDGE)),
        tracing::metadata::Kind::EVENT,
    );

    impl tracing::callsite::Callsite for Bridge {
        fn set_interest(&self, _: tracing::subscriber::Interest) {}

        fn metadata(&self) -> &tracing::Metadata<'_> {
            &BRIDGE_METADATA
        }
    }

    /// A module under each quiet target, the runtime's included, as a
    /// bridged record names it.
    fn quiet_modules() -> Vec<String> {
        crate::updater::QUIET_LOG_TARGETS
            .iter()
            .chain(RUNTIME_LOG_TARGETS)
            .map(|name| format!("{name}::client"))
            .collect()
    }

    /// Asks `dispatch` whether a bridged record of `target` at ERROR is
    /// enabled, with the metadata tracing-log 0.2's `as_trace` builds.
    fn bridged_enabled(dispatch: &tracing::Dispatch, target: &str) -> bool {
        let asked = tracing::Metadata::new(
            "log record",
            target,
            Level::ERROR,
            None,
            None,
            None,
            tracing::field::FieldSet::new(&["message"], tracing::callsite::Identifier(&BRIDGE)),
            tracing::metadata::Kind::EVENT,
        );
        dispatch.enabled(&asked)
    }

    #[test]
    fn a_bridged_log_record_of_a_quiet_target_is_not_enabled() {
        let dispatch = tracing::Dispatch::new(subscriber(std::io::sink));
        for target in quiet_modules() {
            assert!(!bridged_enabled(&dispatch, &target), "{target}");
        }
        assert!(bridged_enabled(&dispatch, "garim_app::keeper"));
    }

    /// Makes the calls tracing-log 0.2's `LogTracer::log` and
    /// `dispatch_record` make for one record: `enabled` with the record's
    /// own target, twice, and only when both say yes an event on the
    /// generic callsite.
    #[test]
    fn a_bridged_log_record_of_a_quiet_target_does_not_reach_the_writer() {
        let kept = Kept::default();
        let writer = kept.clone();
        let dispatch = tracing::Dispatch::new(subscriber(move || writer.clone()));
        let bridged = |target: &str| {
            if bridged_enabled(&dispatch, target) && bridged_enabled(&dispatch, target) {
                let fields = BRIDGE_METADATA.fields();
                let message = fields.field("message").unwrap();
                let values = [(&message, Some(&target as &dyn tracing::Value))];
                dispatch.event(&tracing::Event::new(
                    &BRIDGE_METADATA,
                    &fields.value_set(&values),
                ));
            }
        };
        let quiet = quiet_modules();
        for target in &quiet {
            bridged(target);
        }
        bridged("garim_app::keeper");
        let text = kept.text();
        assert!(text.contains("garim_app::keeper"), "{text}");
        for target in &quiet {
            assert!(!text.contains(target.as_str()), "{target}: {text}");
        }
    }

    #[test]
    fn the_log_asks_for_nothing_below_info() {
        assert_eq!(
            tracing::Subscriber::max_level_hint(&subscriber(std::io::sink)),
            Some(LevelFilter::INFO)
        );
    }

    /// The text of the log file in `dir`, empty when there is none.
    fn log_text(dir: &std::path::Path) -> String {
        std::fs::read_to_string(dir.join("garim.log")).unwrap_or_default()
    }

    /// The writer `logging` builds, with `kept` in place of standard error.
    #[test]
    fn only_garims_own_records_reach_the_file() {
        for target in ["garim", "garim_core::a", "garim_app::keeper"] {
            assert!(own(target), "{target}");
        }
        for target in ["garimx", "ort", "eframe", "garimx::garim_app"] {
            assert!(!own(target), "{target}");
        }
        let scratch = Scratch::new("log-own");
        let dir = scratch.dir();
        let slot = LogSlot::new(Some(dir.clone()), 0);
        assert_eq!(slot.fill(), Ok(Filled::Open));
        let kept = Kept::default();
        let other = kept.clone();
        let made = subscriber(writer(move || other.clone(), slot.clone()));
        tracing::subscriber::with_default(made, || {
            tracing::info!(target: "garim_app::x", "own-record");
            tracing::info!(target: "eframe", "other-record");
        });
        let file = log_text(&dir);
        assert!(file.contains("own-record"), "{file}");
        assert!(!file.contains("other-record"), "{file}");
        let text = kept.text();
        assert!(text.contains("own-record") && text.contains("other-record"));
    }

    /// A slot on `logs` and the logger `logging` builds over it, with
    /// standard error replaced by nothing.
    fn file_logger(slot: &LogSlot) -> impl tracing::Subscriber + Send + Sync {
        subscriber(writer(std::io::sink, slot.clone()))
    }

    #[test]
    fn the_slot_is_filled_only_inside_the_lock_and_emptied_after() {
        let scratch = Scratch::new("log-inside");
        let logs = scratch.dir().join("logs");
        let slot = LogSlot::new(Some(logs.clone()), 0);
        let (_, settled) = settled();
        let mut inside = None;
        tracing::subscriber::with_default(file_logger(&slot), || {
            let opener = |_: &Settled, _, _, _| {
                tracing::info!("inside-the-window");
                inside = Some(log_text(&logs));
                ExitCode::from(OPENED)
            };
            let code = run(
                args(&[]),
                true,
                &done(),
                &settled,
                &slot,
                opener,
                no_camera_host,
                quiet_reads(),
                a_lock(&scratch),
                &mut Vec::new(),
            );
            assert_eq!(code, ExitCode::from(OPENED));
            tracing::info!("after-the-run");
        });
        let inside = inside.unwrap();
        assert!(inside.contains("inside-the-window"), "{inside}");
        let after = log_text(&logs);
        assert!(after.contains("inside-the-window"), "{after}");
        assert!(!after.contains("after-the-run"), "{after}");
        for (name, list) in [("held", args(&[])), ("self-check", a_missing_runtime())] {
            let scratch = Scratch::new(&format!("log-none-{name}"));
            let logs = scratch.dir().join("logs");
            let slot = LogSlot::new(Some(logs.clone()), 0);
            tracing::subscriber::with_default(file_logger(&slot), || {
                let held = |_| Err(Refusal::Held);
                let opener = |_: &Settled, _, _, _| ExitCode::from(OPENED);
                let code = run(
                    list.clone(),
                    true,
                    &done(),
                    &settled,
                    &slot,
                    opener,
                    no_camera_host,
                    quiet_reads(),
                    held,
                    &mut Vec::new(),
                );
                assert_ne!(code, ExitCode::from(OPENED), "{name}");
                tracing::info!("after-a-start-without-the-lock");
            });
            assert!(!logs.exists(), "{name}");
        }
    }

    #[test]
    fn a_panic_in_the_window_still_empties_the_slot() {
        let scratch = Scratch::new("log-panic");
        let logs = scratch.dir().join("logs");
        let slot = LogSlot::new(Some(logs.clone()), 0);
        let held = instance::acquire(Some(&scratch.dir()), 1, &mut || {}).unwrap();
        tracing::subscriber::with_default(file_logger(&slot), || {
            let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_shared(held, &slot, |_| {
                    tracing::info!("before-the-panic");
                    panic!("the window fails");
                })
            }));
            assert!(failed.is_err());
            tracing::info!("after-the-panic");
        });
        let text = log_text(&logs);
        assert!(text.contains("before-the-panic"), "{text}");
        assert!(!text.contains("after-the-panic"), "{text}");
        assert!(instance::acquire(Some(&scratch.dir()), 1, &mut || {}).is_ok());
    }

    #[test]
    fn a_record_before_the_fill_is_not_in_the_file_and_the_opened_line_is() {
        let scratch = Scratch::new("log-opened");
        let logs = scratch.dir().join("logs");
        let slot = LogSlot::new(Some(logs.clone()), 2);
        tracing::subscriber::with_default(file_logger(&slot), || {
            tracing::info!("before-the-fill");
            let emptied = opened(&slot);
            tracing::info!("while-filled");
            drop(emptied);
            tracing::info!("after-the-guard");
        });
        let text = log_text(&logs);
        assert!(!text.contains("before-the-fill"), "{text}");
        assert!(!text.contains("after-the-guard"), "{text}");
        assert!(text.contains("while-filled"), "{text}");
        let line = text.lines().find(|line| line.contains("log file opened"));
        let line = line.unwrap_or_else(|| panic!("no opened-line in {text}"));
        assert!(line.contains(" INFO "), "{line}");
        assert!(line.contains("version=") && line.contains(env!("CARGO_PKG_VERSION")));
        assert!(line.contains("arch=") && line.contains(std::env::consts::ARCH));
        assert!(line.contains("failed_steps=2"), "{line}");
    }

    /// On return and on unwind the slot is emptied before the lock goes:
    /// the order of the drops, which no behaviour shows, is pinned here.
    #[test]
    fn with_shared_empties_the_log_before_the_lock_goes() {
        let text = include_str!("start.rs").replace("\r\n", "\n");
        let product: Vec<&str> = text
            .lines()
            .take_while(|line| line.trim() != "#[cfg(test)]")
            .collect();
        let Some(start) = product
            .iter()
            .position(|l| l.starts_with("fn with_shared("))
        else {
            panic!("start.rs has no line starting with `fn with_shared(`");
        };
        let Some(length) = product[start..].iter().position(|l| *l == "}") else {
            panic!("`with_shared` has no closing brace at column 0");
        };
        let compact: String = product[start..=start + length]
            .iter()
            .filter(|line| !line.trim_start().starts_with("//"))
            .copied()
            .collect::<String>()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let body = compact.split_once("ExitCode{").map(|(_, body)| body);
        let expected = concat!(
            "letinstance=SharedLock::new(std::cell::RefCell::new(instance));",
            "letemptied=opened(log);",
            "letcode=f(SharedLock::clone(&instance));",
            "drop(emptied);drop(instance);code}"
        );
        assert_eq!(body, Some(expected), "{compact}");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS tray, the address opener ([`open`]), the window's animation
//! ([`window_animation`]) and opacity ([`window_opaque`]; safe), the loop threads'
//! class ([`raise_loop_thread`]), the calls of a Garim that restarts
//! itself ([`launch_new_instance`] and its neighbours; all safe), and the
//! code-signing calls of the check at start ([`start_self_check`]; safe).
//!
//! The tray is a status item in the menu bar, made with tray-icon:
//!
//! - The glyph is the committed 32 px render at scale 2.0, a 16-point
//!   image (tray-icon 0.27 `src/platform_impl/macos/mod.rs` caps the
//!   height at 22 pt and notes the guidelines' "nearer 16pt"; Qt's
//!   `qcocoasystemtrayicon.mm` keeps 18 pt as the maximum), handed over as
//!   a template image: Apple draws a template from its alpha alone and
//!   recolours it for a light or a dark menu bar, and the glyphs are black
//!   with alpha (`assets/tray/SOURCES.md`).
//! - A click opens the menu, the system's way on macOS (tray-icon's
//!   default `menu_on_left_click`); 가림 열기 is in the menu.
//! - The status item has no accessibility label of its own (tray-icon
//!   offers none): the tooltip is the state sentence and the menu's first
//!   line repeats it as text, as tray-icon, Qt and Electron do there.
//!
//! tray-icon's API is safe, and so are the two calls that open an address.
//! `unsafe` here: a loop thread raising its own class
//! (`raise_loop_thread`, rust.md's seventh exception), and the handler of
//! the "reopen application" Apple event ([`ReopenHandler`], the ninth):
//! one Objective-C class with one method, registered with
//! `NSAppleEventManager` and removed again before it is released.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, mpsc};

use core_foundation::bundle::CFBundle;
use core_foundation::string::CFString;
use core_foundation::url::CFURL;
use security_framework::os::macos::code_signing::{Flags, SecCode, SecRequirement, SecStaticCode};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, NSObject};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSRunningApplication, NSWindowAnimationBehavior, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{
    NSDictionary, NSError, NSFileManager, NSProcessInfo, NSString, NSThread, NSURL,
};

use super::self_check::{self, CheckError, Signing};
use super::tray_menu::{SIDE, actions, decoded, event_for, menu_text};
use super::{
    Address, Frontmost, Handed, Launch, LoopThread, NoTray, RaiseStep, Raised, ThreadClass,
    TrayLabels, bundle_of, frontmost_of, log_failure, successor_environment,
};
use crate::updater::{SelfCheck, SelfOff, SelfVerdict};
use crate::view_model::tray::{Glyph, TrayPresence};
use crate::window::tray::{Shown, TrayEvent, TrayHandle};

/// The icon of `glyph`, decoded from its render: `None` when it does not
/// decode to `SIDE` x `SIDE`.
fn icon(glyph: Glyph) -> Option<Icon> {
    // Two pixels per point: a literal, since `from_rgba_with_scale`
    // asserts that the factor is valid.
    Icon::from_rgba_with_scale(decoded(glyph)?, SIDE, SIDE, 2.0).ok()
}

/// The four icons, decoded once.
struct Icons {
    camera: Icon,
    mask_with_dot: Icon,
    solid_mask: Icon,
    hollow_mask: Icon,
}

impl Icons {
    fn decode() -> Option<Icons> {
        Some(Icons {
            camera: icon(Glyph::Camera)?,
            mask_with_dot: icon(Glyph::MaskWithDot)?,
            solid_mask: icon(Glyph::SolidMask)?,
            hollow_mask: icon(Glyph::HollowMask)?,
        })
    }

    fn of(&self, glyph: Glyph) -> &Icon {
        match glyph {
            Glyph::Camera => &self.camera,
            Glyph::MaskWithDot => &self.mask_with_dot,
            Glyph::SolidMask => &self.solid_mask,
            Glyph::HollowMask => &self.hollow_mask,
        }
    }
}

/// The status item, its state line and its icons.
struct MacTray {
    tray: TrayIcon,
    state: MenuItem,
    icons: Icons,
    events: mpsc::Receiver<TrayEvent>,
}

/// Builds the status item. A failure is logged once, as its kind only.
pub(super) fn build_tray(
    labels: &TrayLabels,
    wake: Box<dyn Fn() + Send + Sync>,
) -> Result<Box<dyn TrayHandle>, NoTray> {
    let built = build(labels, wake);
    if built.is_err() {
        tracing::warn!("the tray could not be built; closing the window quits");
    }
    built
}

fn build(
    labels: &TrayLabels,
    wake: Box<dyn Fn() + Send + Sync>,
) -> Result<Box<dyn TrayHandle>, NoTray> {
    let icons = Icons::decode().ok_or(NoTray::Failed)?;
    let events = listen(wake);
    let state = MenuItem::new("", false, None);
    let [open, settings, help, quit] = actions(labels);
    let menu = Menu::new();
    let separator = PredefinedMenuItem::separator();
    menu.append_items(&[&state, &separator, &open, &settings, &help, &quit])
        .map_err(|_| NoTray::Failed)?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_icon_templated(icons.of(Glyph::HollowMask).clone())
        .build()
        .map_err(|_| NoTray::Failed)?;
    Ok(Box::new(MacTray {
        tray,
        state,
        icons,
        events,
    }))
}

/// Sets both handlers, before the status item exists: tray-icon keeps its
/// icon handler in a set-once cell that the first event fixes to "none"
/// when no handler was set (`src/lib.rs`, `TRAY_EVENT_HANDLER`), after
/// which events would pile up in its unread global channel. Icon events
/// (enter, move, leave, a click that opens the menu) mean nothing here and
/// are dropped; menu choices are queued and wake the window.
fn listen(wake: Box<dyn Fn() + Send + Sync>) -> mpsc::Receiver<TrayEvent> {
    let (sender, receiver) = mpsc::channel();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::from(wake);
    TrayIconEvent::set_event_handler(Some(|_: TrayIconEvent| {}));
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if let Some(chosen) = event_for(event.id()) {
            // The receiver goes with the tray; a send after that is moot.
            let _ = sender.send(chosen);
            wake();
        }
    })));
    receiver
}

impl MacTray {
    /// Every icon change goes through here, and through
    /// `set_icon_templated` only: on macOS tray-icon's plain `set_icon`
    /// clears the template flag (0.27 `src/platform_impl/macos/mod.rs`,
    /// `set_icon_inner(icon, false)`), after which the glyph would draw
    /// black on a dark menu bar. The module's tests check that no plain
    /// call is written here. Answers whether the icon was set.
    fn set_glyph(&self, glyph: Glyph) -> bool {
        self.tray
            .set_icon_templated(Some(self.icons.of(glyph).clone()))
            .is_ok()
    }
}

impl TrayHandle for MacTray {
    /// Takes when both the icon and the tooltip were set, as the trait
    /// asks, so a failed update is tried again by the tray state (in
    /// tray-icon 0.27 neither call fails for Garim's icons). The menu's
    /// line is not counted: muda does not report an answer for it.
    fn show(&mut self, shown: &Shown) -> bool {
        let icon = self.set_glyph(shown.glyph);
        let tip = self.tray.set_tooltip(Some(&shown.sentence)).is_ok();
        self.state.set_text(menu_text(&shown.sentence));
        icon && tip
    }

    fn events(&mut self) -> Vec<TrayEvent> {
        self.events.try_iter().collect()
    }

    fn presence(&self) -> TrayPresence {
        TrayPresence::Present
    }

    /// Nothing: the menu bar recolours the template image itself.
    fn refresh(&mut self) {}
}

/// Hands `address` to the handler macOS has for its scheme. Plain
/// `openURL:` on the calling (UI) thread, as Firefox does
/// (`xpcom/io/CocoaFileUtils.mm`); its answer is read only for the
/// warning.
pub(super) fn open(address: Address) {
    // The window never offers the log folder here; a mistake shows in the
    // log, not as an empty address handed to the system.
    let Some(text) = address.text() else {
        log_failure(address, None);
        return;
    };
    let url = NSURL::URLWithString(&NSString::from_str(text));
    let opened = url.is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url));
    if !opened {
        log_failure(address, None);
    }
}

/// Sets `animationBehavior`, which governs the automatic animation of a
/// window's order-in and order-out, to default (`on`) or none on Garim's
/// window, so that a hide is not faded and a show grows in as usual.
///
/// The window is found among the application's windows as the titled ones:
/// Garim's one window is titled (with a transparent title bar), and the
/// tray's status window and the toolkit's helper windows are not. Only a
/// window whose behaviour is now default or none is touched: winit never
/// sets the property, so such a window holds AppKit's default or this
/// function's own value; a window whose behaviour is anything other than
/// default or none keeps it. The list is walked instead of reaching
/// eframe's window by its handle because the list is safe, and a raw
/// handle would need `unsafe`.
pub(super) fn window_animation(on: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        tracing::warn!("the window's animation was not set: not on the main thread");
        return;
    };
    let behaviour = if on {
        NSWindowAnimationBehavior::Default
    } else {
        NSWindowAnimationBehavior::None
    };
    let mut set = 0;
    for window in NSApplication::sharedApplication(mtm).windows().iter() {
        let current = window.animationBehavior();
        let ours = current == NSWindowAnimationBehavior::Default
            || current == NSWindowAnimationBehavior::None;
        if ours && window.styleMask().contains(NSWindowStyleMask::Titled) {
            window.setAnimationBehavior(behaviour);
            set += 1;
        }
    }
    if set == 0 {
        tracing::warn!("the window's animation was not set: no titled window");
    }
}

/// Sets `alphaValue` to 1 (`opaque`) or 0 on the application's titled
/// windows and returns how many it set; 0 off the main thread. The
/// windows are found as [`window_animation`] finds them, without its
/// check of the animation behaviour: a window must be made opaque again
/// whatever its behaviour. The callers log what a count of 0 means.
pub(super) fn window_opaque(opaque: bool) -> usize {
    let Some(mtm) = MainThreadMarker::new() else {
        return 0;
    };
    let alpha = if opaque { 1.0 } else { 0.0 };
    let mut set = 0;
    for window in NSApplication::sharedApplication(mtm).windows().iter() {
        if window.styleMask().contains(NSWindowStyleMask::Titled) {
            window.setAlphaValue(alpha);
            set += 1;
        }
    }
    set
}

/// The frontmost application, by its bundle identifier.
pub(super) fn frontmost() -> Frontmost {
    let bundle = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|front| front.bundleIdentifier());
    frontmost_of(bundle.map(|id| id.to_string()).as_deref())
}

/// Asks Launch Services for a new instance of this process's bundle. The
/// bundle is found from the canonical executable path by its layout
/// (`<name>.app/Contents/MacOS/<exe>`), not by where it lies; the camera
/// driver's own check of an installed bundle requires more (the
/// Applications folder).
pub(super) fn launch_new_instance(handed: Handed, done: Box<dyn Fn(Launch) + Send + Sync>) {
    let bundle = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|exe| bundle_of(&exe));
    let Some(url) = bundle.and_then(|bundle| NSURL::from_directory_path(&bundle)) else {
        done(Launch::Refused);
        return;
    };
    let pairs = successor_environment(std::env::vars_os(), handed);
    let names: Vec<Retained<NSString>> = pairs.iter().map(|(n, _)| NSString::from_str(n)).collect();
    let values: Vec<Retained<NSString>> =
        pairs.iter().map(|(_, v)| NSString::from_str(v)).collect();
    let name_refs: Vec<&NSString> = names.iter().map(|n| &**n).collect();
    let value_refs: Vec<&NSString> = values.iter().map(|v| &**v).collect();
    let environment = NSDictionary::from_slices(&name_refs, &value_refs);
    let configuration = NSWorkspaceOpenConfiguration::configuration();
    configuration.setCreatesNewApplicationInstance(true);
    configuration.setActivates(handed.activates());
    configuration.setEnvironment(&environment);
    // Called on a thread of the system's choosing. Neither pointer is
    // dereferenced: only the error's absence is read.
    let handler = block2::RcBlock::new(
        move |_app: *mut NSRunningApplication, error: *mut NSError| {
            done(if error.is_null() {
                Launch::Launched
            } else {
                Launch::Refused
            });
        },
    );
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &url,
        &configuration,
        Some(&handler),
    );
}

/// Asks Launch Services for a new instance of the bundle at
/// `/Applications/Garim.app` with `environment` as its environment. The
/// path is the installed one and never this process's own bundle, which
/// lies elsewhere once the update's swap has moved it aside; no caller
/// can name another.
pub(super) fn launch_installed_bundle(
    environment: Vec<(String, String)>,
    activate: bool,
    done: Box<dyn Fn(Launch) + Send + Sync>,
) {
    let Some(url) = NSURL::from_directory_path(Path::new(super::INSTALLED_BUNDLE)) else {
        done(Launch::Refused);
        return;
    };
    let names: Vec<Retained<NSString>> = environment
        .iter()
        .map(|(n, _)| NSString::from_str(n))
        .collect();
    let values: Vec<Retained<NSString>> = environment
        .iter()
        .map(|(_, v)| NSString::from_str(v))
        .collect();
    let name_refs: Vec<&NSString> = names.iter().map(|n| &**n).collect();
    let value_refs: Vec<&NSString> = values.iter().map(|v| &**v).collect();
    let dictionary = NSDictionary::from_slices(&name_refs, &value_refs);
    let configuration = NSWorkspaceOpenConfiguration::configuration();
    // A new instance: the process that launches it still runs.
    configuration.setCreatesNewApplicationInstance(true);
    configuration.setActivates(activate);
    configuration.setEnvironment(&dictionary);
    // Called on a thread of the system's choosing. Neither pointer is
    // dereferenced: only the error's absence is read.
    let handler = block2::RcBlock::new(
        move |_app: *mut NSRunningApplication, error: *mut NSError| {
            done(if error.is_null() {
                Launch::Launched
            } else {
                Launch::Refused
            });
        },
    );
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &url,
        &configuration,
        Some(&handler),
    );
}

/// The hook that builds eframe's event loop with winit's activation at
/// launch off, so a successor marked `back` or `back-silent`, or an
/// unattended update start, opens behind.
pub(super) fn event_loop_hook() -> eframe::EventLoopBuilderHook {
    Box::new(|builder| {
        use winit::platform::macos::EventLoopBuilderExtMacOS as _;
        builder.with_activate_ignoring_other_apps(false);
    })
}

/// The system's "reduce motion" accessibility setting.
pub(super) fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// The running system's major version (`NSProcessInfo`'s
/// `operatingSystemVersion`, which cannot fail), for the layout of System
/// Settings.
pub(super) fn major_version() -> isize {
    NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion
}

/// The running system's version as major, minor and patch (the same
/// `NSProcessInfo` call as [`major_version`]); a component outside `u32`
/// reads as 0. For the update bundle's minimum-system check: a
/// compatibility version (the system reporting an older number to a
/// process) can only make the system look older, so that check then
/// refuses, which fails closed.
pub(super) fn system_version() -> [u32; 3] {
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    [
        version.majorVersion,
        version.minorVersion,
        version.patchVersion,
    ]
    .map(|part| u32::try_from(part).unwrap_or(0))
}

/// Whether the system says the user may write `path`: `NSFileManager`'s
/// `isWritableFileAtPath:`, which answers for the real user and group ids,
/// asked inside an autorelease pool (the default manager may be used from
/// any thread). A path that is not UTF-8 is `false`.
pub(super) fn user_may_write(path: &std::path::Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    autoreleasepool(|_| {
        NSFileManager::defaultManager().isWritableFileAtPath(&NSString::from_str(text))
    })
}

/// The class for each role. Output presents a frame every tick and does
/// little; inference is the continuous heavy work, and the header says of
/// the top class that it "is not an energy-efficient QOS class to use for
/// large tasks" (`sys/qos.h`).
const fn class_of(role: LoopThread) -> libc::qos_class_t {
    match role {
        LoopThread::Output => libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE,
        LoopThread::Inference => libc::qos_class_t::QOS_CLASS_USER_INITIATED,
    }
}

/// Sets the calling thread's quality-of-service class for `role`. The call
/// returns its code ("Zero if successful, otherwise an errno value",
/// `pthread/qos.h`) and does not set `errno`, so the returned value is the
/// one kept. `NSThread`'s safe `setQualityOfService` is no route: it is
/// read-only once the thread has started (`NSThread.h`).
#[expect(
    unsafe_code,
    reason = "a loop thread raising its own class (rust.md, the seventh exception)"
)]
pub(super) fn raise_loop_thread(role: LoopThread) -> Raised {
    // SAFETY: the call takes a class constant from `class_of`'s closed
    // list and a relative priority of 0, and acts on the calling thread
    // only; it has no pointer argument (`pthread/qos.h`).
    let code = unsafe { libc::pthread_set_qos_class_self_np(class_of(role), 0) };
    let speed = if code == 0 {
        RaiseStep::Done
    } else {
        RaiseStep::Refused(code)
    };
    Raised {
        speed,
        priority: RaiseStep::NotAsked,
    }
}

/// The calling thread's `NSQualityOfService` raw value, read inside an
/// autorelease pool: the loop's threads have none of their own.
pub(super) fn current_thread_class() -> ThreadClass {
    autoreleasepool(|_| ThreadClass(NSThread::currentThread().qualityOfService().0))
}

/// The Core suite's event class and the "reopen application" event's id,
/// as the four-character codes (`FourCharCode`, a `u32`) the Apple Event
/// Manager takes (`AERegistry.h`: `kCoreEventClass`,
/// `kAEReopenApplication`).
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const REOPEN_APPLICATION: u32 = u32::from_be_bytes(*b"rapp");

// `define_class!`'s expansion does not trip `unsafe_code` (an `expect` on
// it goes unfulfilled); the hand-written `unsafe` below carries the
// `expect`s.
define_class!(
    // SAFETY: `NSObject` has no subclassing requirement; the class adds no
    // `Drop` and its one method takes the two descriptor objects the
    // manager passes (`v@:@@`, `NSAppleEventManager.h`). The default thread
    // kind adds no auto trait of its own, so the class's are `NSObject`'s
    // (`Send + Sync`) and its ivar's: the `Box<dyn Fn() + Send>` is `Send`
    // and NOT `Sync`, so the class is not `Sync`, and `Retained<T>` is
    // `Send` or `Sync` only for `T: Send + Sync` (objc2 0.6.5
    // `src/macros/define_class.rs:538`, `src/rc/retained.rs:865, 877`): a
    // `Retained` of it, and so `ReopenHandler`, cannot leave the thread
    // that made it.
    #[unsafe(super(NSObject))]
    #[name = "GarimReopenTarget"]
    #[ivars = Box<dyn Fn() + Send>]
    struct ReopenTarget;

    impl ReopenTarget {
        /// Reads neither argument: the event carries nothing Garim uses,
        /// and a nullable type means a nil one is no fault.
        #[unsafe(method(handleReopen:withReplyEvent:))]
        fn handle_reopen(&self, _event: Option<&AnyObject>, _reply: Option<&AnyObject>) {
            self.call_closure();
        }
    }
);

impl ReopenTarget {
    /// A new target that calls `reopened`.
    #[expect(
        unsafe_code,
        reason = "initialising the reopen handler's instance (rust.md, the ninth exception)"
    )]
    fn new(reopened: Box<dyn Fn() + Send>) -> Retained<ReopenTarget> {
        let this = Self::alloc().set_ivars(reopened);
        // SAFETY: `init` of `NSObject` on an instance just allocated with
        // its ivars set, as `define_class!` documents.
        unsafe { msg_send![super(this), init] }
    }

    /// Calls the closure; a panic of it stops here, so nothing unwinds into
    /// AppKit's event dispatch. It is logged as one fixed line; the log line
    /// carries no payload (Rust's default panic hook still prints the
    /// payload to standard error; this crate sets no hook).
    fn call_closure(&self) {
        let reopened = self.ivars();
        if catch_unwind(AssertUnwindSafe(reopened)).is_err() {
            tracing::error!("the reopen notice's callback panicked");
        }
    }
}

/// The registration of a [`ReopenTarget`] for ('aevt', 'rapp') with the
/// shared Apple Event Manager, which then calls it for each reopen of the
/// running application. It is made after AppKit installed its own
/// handlers (eframe's creator runs once launching has finished), and a
/// later registration for the same event replaces the earlier one
/// (Apple's `setEventHandler:andSelector:forEventClass:andEventID:`), so
/// it replaces AppKit's own. Two live registrations would unwire each
/// other (a second replaces the first, and dropping either removes
/// whichever is current); the app makes one.
///
/// Garim keeps its own strong reference to the target for the
/// registration's life and removes the registration in `Drop` before
/// releasing it, so the manager never calls a freed object whether or not
/// it retains its handler. Garim does not put AppKit's own handler back
/// at the removal; the hook is dropped with `App`, at exit.
pub(super) struct ReopenHandler {
    manager: Retained<AnyObject>,
    /// Held only to keep the target alive while it is registered.
    _target: Retained<ReopenTarget>,
}

impl ReopenHandler {
    /// Registers a new handler that calls `reopened`. Call it on the main
    /// thread (asserted in debug builds), where AppKit dispatches Apple
    /// events. `None`, logged once, when the manager cannot be found.
    pub(super) fn install(reopened: Box<dyn Fn() + Send>) -> Option<ReopenHandler> {
        debug_assert!(
            MainThreadMarker::new().is_some(),
            "the reopen handler is installed off the main thread"
        );
        let installed = Self::install_here(reopened);
        if installed.is_none() {
            tracing::warn!("the reopen notice could not be wired");
        }
        installed
    }

    /// [`ReopenHandler::install`] without the thread assertion, for the one
    /// test that registers, dispatches and removes
    /// (`dropping_the_hook_takes_the_handler_out_of_the_manager`), which
    /// runs off the main thread.
    #[expect(
        unsafe_code,
        reason = "fetching the Apple Event Manager and registering the reopen handler (rust.md, the ninth exception)"
    )]
    fn install_here(reopened: Box<dyn Fn() + Send>) -> Option<ReopenHandler> {
        autoreleasepool(|_| {
            let class = AnyClass::get(c"NSAppleEventManager")?;
            // SAFETY: a class method with no argument that returns the
            // shared manager, an object (`NSAppleEventManager.h`); taken as
            // nullable, so a nil one is `None`.
            let manager: Option<Retained<AnyObject>> =
                unsafe { msg_send![class, sharedAppleEventManager] };
            let manager = manager?;
            let target = ReopenTarget::new(reopened);
            // SAFETY: the selector is the one method `ReopenTarget`
            // defines, with the signature the manager calls (`v@:@@`); the
            // two codes are `AEEventClass` and `AEEventID`, both
            // `FourCharCode`. `target` outlives the registration: `Drop`
            // removes it before `target` is released.
            let () = unsafe {
                msg_send![
                    &manager,
                    setEventHandler: &*target,
                    andSelector: sel!(handleReopen:withReplyEvent:),
                    forEventClass: CORE_EVENT_CLASS,
                    andEventID: REOPEN_APPLICATION
                ]
            };
            Some(ReopenHandler {
                manager,
                _target: target,
            })
        })
    }
}

impl Drop for ReopenHandler {
    #[expect(
        unsafe_code,
        reason = "removing the reopen handler's registration (rust.md, the ninth exception)"
    )]
    fn drop(&mut self) {
        // SAFETY: the manager is the one the target was registered with,
        // still retained; the codes are the registration's. Runs before
        // the fields drop, so the target is released only after this.
        let () = unsafe {
            msg_send![
                &self.manager,
                removeEventHandlerForEventClass: CORE_EVENT_CLASS,
                andEventID: REOPEN_APPLICATION
            ]
        };
    }
}

/// Starts the check at start on a thread of its own and returns at once;
/// when the thread cannot be started the verdict is [`SelfOff::Spawn`],
/// set on the calling thread.
pub(super) fn start_self_check(holder: SelfCheck) {
    let kept = holder.clone();
    let started = std::thread::Builder::new()
        .name("garim-self-check".to_owned())
        .spawn(move || {
            let verdict = self_check::caught(|| self_check::verdict_of(&System));
            self_check::finish(&holder, verdict);
        });
    if started.is_err() {
        self_check::finish(&kept, SelfVerdict::Off(SelfOff::Spawn));
    }
}

/// The system's code-signing calls, through the safe API of
/// `security-framework` and `core-foundation`. No path is logged or kept.
struct System;

/// The flags of the running code's check: strict validation (the system's
/// strictest reading of the signature) and no network access (the check
/// runs at every start and must not connect, for a revocation lookup or
/// anything else). The dynamic check refuses the two static-only flags,
/// "all architectures" and "nested code", with `errSecCSInvalidFlags`.
const RUNNING_FLAGS: Flags = Flags::STRICT_VALIDATE.union(Flags::NO_NETWORK_ACCESS);

/// The flags of the bundle-on-disk check, those of the install's check of
/// a successor: every architecture of the universal binary, the nested
/// code (the camera extension), strict validation, and no network access.
const BUNDLE_FLAGS: Flags = Flags::CHECK_ALL_ARCHITECTURES
    .union(Flags::CHECK_NESTED_CODE)
    .union(Flags::STRICT_VALIDATE)
    .union(Flags::NO_NETWORK_ACCESS);

impl Signing for System {
    /// The bundle calls assert a non-null reference inside
    /// `core-foundation`; a panic there is caught by the check's boundary.
    fn team_entry(&self) -> Option<String> {
        let info = CFBundle::main_bundle().info_dictionary();
        let value = info.find(CFString::from_static_string(self_check::TEAM_KEY))?;
        value.downcast::<CFString>().map(|text| text.to_string())
    }

    /// The running code, with [`RUNNING_FLAGS`].
    fn check_running(&self, requirement: &str) -> Result<(), CheckError> {
        let requirement = parsed(requirement)?;
        SecCode::for_self(Flags::NONE)
            .and_then(|code| code.check_validity(RUNNING_FLAGS, &requirement))
            .map_err(|error| CheckError::Status(error.code()))
    }

    /// The running code's bundle on disk, found from the path the system
    /// gives for the running code: that path is the bundle itself when it
    /// ends in `.app`, else the executable inside it, whose bundle is found
    /// by its layout.
    fn check_bundle(&self, requirement: &str) -> Result<(), CheckError> {
        let url = SecCode::for_self(Flags::NONE)
            .and_then(|code| code.path(Flags::NONE))
            .map_err(|error| CheckError::Status(error.code()))?;
        let path = url.to_path().ok_or(CheckError::NotABundle)?;
        let bundle = if path.extension() == Some(std::ffi::OsStr::new("app")) {
            path
        } else {
            bundle_of(&path).ok_or(CheckError::NotABundle)?
        };
        check_bundle_at(&bundle, requirement)
    }
}

/// `requirement` as the system's requirement object.
fn parsed(requirement: &str) -> Result<SecRequirement, CheckError> {
    SecRequirement::from_str(requirement).map_err(|_| CheckError::RequirementText)
}

/// The bundle at `bundle` on disk against `requirement`, with
/// [`BUNDLE_FLAGS`].
pub(super) fn check_bundle_at(
    bundle: &std::path::Path,
    requirement: &str,
) -> Result<(), CheckError> {
    let requirement = parsed(requirement)?;
    let url = CFURL::from_path(bundle, true).ok_or(CheckError::NotABundle)?;
    SecStaticCode::from_path(&url, Flags::NONE)
        .and_then(|code| code.check_validity(BUNDLE_FLAGS, &requirement))
        .map_err(|error| CheckError::Status(error.code()))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2_foundation::NSQualityOfService;

    /// Sends the handler's method to `target` with two plain objects as the
    /// event and its reply, where the manager passes descriptors.
    #[expect(
        unsafe_code,
        reason = "a test sending the reopen handler's method to an instance (rust.md, the ninth exception)"
    )]
    fn send_reopen(target: &ReopenTarget) {
        let (event, reply) = (NSObject::new(), NSObject::new());
        // SAFETY: the one method `ReopenTarget` defines: two objects, no
        // result (`v@:@@`).
        let () = unsafe { msg_send![target, handleReopen: &*event, withReplyEvent: &*reply] };
    }

    /// The method calls its closure once and reads neither argument: they
    /// are plain `NSObject`s, so a handler that read one through a
    /// descriptor's selector (`eventClass`, `paramDescriptorForKeyword:`)
    /// would raise an Objective-C exception there, which aborts the test
    /// process (nextest runs each test in a process of its own).
    #[test]
    fn the_reopen_handler_calls_its_closure_and_reads_nothing() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let target = ReopenTarget::new(Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }));
        send_reopen(&target);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    /// A panic of the closure stops in the method (nothing unwinds into
    /// AppKit) and is logged as one fixed line without its payload.
    #[test]
    fn a_closure_that_panics_does_not_unwind_out_of_the_handler() {
        let target = ReopenTarget::new(Box::new(|| panic!("a payload that must not be logged")));
        let mut unwound = None;
        let line = crate::test_log::captured(|| {
            unwound = Some(catch_unwind(AssertUnwindSafe(|| send_reopen(&target))));
        });
        assert!(matches!(unwound, Some(Ok(()))), "it unwound out");
        assert!(line.contains("ERROR"), "{line}");
        assert!(
            line.contains("the reopen notice's callback panicked"),
            "{line}"
        );
        assert!(!line.contains("payload"), "{line}");
    }

    /// The C structure of an Apple event descriptor (`AEDataModel.h`:
    /// `AEDesc`, a `DescType` and an `AEDataStorage`, declared inside
    /// `#pragma pack(push, 2)`), declared only so that the dispatch below
    /// passes it with the encoding the manager's method states. Packed, so
    /// its fields are never borrowed: only written whole, by value.
    #[repr(C, packed(2))]
    struct AeDesc {
        _descriptor_type: u32,
        _data_handle: *mut *mut std::ffi::c_void,
    }

    // The header packs `AEDesc` to 2 bytes: 12 bytes, the handle at offset 4
    // (not 16 and 8, as plain `repr(C)` would lay it out on a 64-bit target).
    const _: () = assert!(std::mem::size_of::<AeDesc>() == 12);
    const _: () = assert!(std::mem::offset_of!(AeDesc, _data_handle) == 4);

    // SAFETY: the layout is `AEDesc`'s as `AEDataModel.h` declares it,
    // packed to 2 bytes (`#[repr(C, packed(2))]`: a `u32`, then at offset 4
    // the pointer to the opaque storage pointer; pinned by the assertions
    // above). objc2's encoding check cannot see packing, so this comment
    // carries it. The encoding is the one the runtime states for it,
    // `{AEDesc=I^^{OpaqueAEDataStorageType}}`.
    #[expect(
        unsafe_code,
        reason = "a test that dispatches a built reopen event declares the descriptor's C structure (rust.md, the ninth exception's test clause)"
    )]
    unsafe impl objc2::encode::Encode for AeDesc {
        const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
            "AEDesc",
            &[
                objc2::encode::Encoding::UInt,
                objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Pointer(
                    &objc2::encode::Encoding::Struct("OpaqueAEDataStorageType", &[]),
                )),
            ],
        );
    }

    // SAFETY: a reference to an `AeDesc` is a pointer to that structure.
    #[expect(
        unsafe_code,
        reason = "a test that dispatches a built reopen event declares the descriptor's C structure (rust.md, the ninth exception's test clause)"
    )]
    unsafe impl objc2::encode::RefEncode for AeDesc {
        const ENCODING_REF: objc2::encode::Encoding =
            objc2::encode::Encoding::Pointer(&<Self as objc2::encode::Encode>::ENCODING);
    }

    /// One built ('aevt', 'rapp') event with no target, kept as its
    /// descriptor object (which owns the C structure).
    #[expect(
        unsafe_code,
        reason = "a test that dispatches a built reopen event builds it (rust.md, the ninth exception's test clause)"
    )]
    fn reopen_event() -> Retained<AnyObject> {
        autoreleasepool(|_| {
            let class = AnyClass::get(c"NSAppleEventDescriptor").expect("the descriptor class");
            let no_target: Option<&AnyObject> = None;
            // SAFETY: the class method `NSAppleEventDescriptor.h` declares,
            // with two `FourCharCode`s, a nullable target,
            // `kAutoGenerateReturnID` (-1, an `AEReturnID`, `i16`) and
            // `kAnyTransactionID` (0, an `AETransactionID`, `i32`); it
            // returns a new descriptor.
            let event: Option<Retained<AnyObject>> = unsafe {
                msg_send![
                    class,
                    appleEventWithEventClass: CORE_EVENT_CLASS,
                    eventID: REOPEN_APPLICATION,
                    targetDescriptor: no_target,
                    returnID: -1i16,
                    transactionID: 0i32
                ]
            };
            event.expect("the event")
        })
    }

    /// Dispatches `event` through `manager` as if it had arrived, with a
    /// null reply of the test's own (both fields written: `typeNull` and a
    /// null handle); the manager's answer (an `OSErr`). In a pool: the
    /// manager wraps the raw event in descriptor objects for the handler.
    #[expect(
        unsafe_code,
        reason = "a test that dispatches a built reopen event through the manager (rust.md, the ninth exception's test clause)"
    )]
    fn dispatch(manager: &AnyObject, event: &AnyObject) -> i16 {
        autoreleasepool(|_| {
            let mut reply = AeDesc {
                _descriptor_type: u32::from_be_bytes(*b"null"),
                _data_handle: std::ptr::null_mut(),
            };
            // SAFETY: `aeDesc` returns the descriptor's own structure, valid
            // while `event` lives, which outlives this call.
            let event: *const AeDesc = unsafe { msg_send![event, aeDesc] };
            let no_context = std::ptr::null_mut::<std::ffi::c_void>();
            // SAFETY: the method `NSAppleEventManager.h` declares: the
            // event's structure, a reply structure the test owns for the
            // call, laid out as the header packs it, and an `SRefCon` the
            // handler is not given; it answers an `OSErr`.
            unsafe {
                msg_send![
                    manager,
                    dispatchRawAppleEvent: event,
                    withRawReply: &raw mut reply,
                    handlerRefCon: no_context
                ]
            }
        })
    }

    /// "The event was not handled" (`MacErrors.h`: `errAEEventNotHandled`).
    const NOT_HANDLED: i16 = -1708;

    /// The removal takes the handler out: a built reopen event dispatched
    /// through the manager reaches the closure while the handler is
    /// installed, and nobody after the drop. The only test that touches
    /// the manager; it runs off the main thread, as the dispatch allows.
    #[test]
    fn dropping_the_hook_takes_the_handler_out_of_the_manager() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let handler = ReopenHandler::install_here(Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }))
        .expect("the handler");
        let manager = handler.manager.clone();
        let event = reopen_event();
        assert_eq!(dispatch(&manager, &event), 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(handler);
        assert_eq!(dispatch(&manager, &event), NOT_HANDLED);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn class_of_follows_its_table() {
        assert_eq!(class_of(LoopThread::Output) as u32, 0x21);
        assert_eq!(class_of(LoopThread::Inference) as u32, 0x19);
    }

    /// Raises a fresh thread for `role` and returns what the call said and
    /// the class the thread reads back afterwards.
    fn raised_on_a_thread(role: LoopThread) -> (Raised, isize) {
        std::thread::spawn(move || {
            let raised = raise_loop_thread(role);
            (raised, current_thread_class().0)
        })
        .join()
        .unwrap()
    }

    fn assert_raised_to(role: LoopThread, class: NSQualityOfService) {
        let (raised, read) = raised_on_a_thread(role);
        if let RaiseStep::Refused(code) = raised.speed {
            panic!("{role:?}: the system refused the class, code {code}");
        }
        assert_eq!(
            raised,
            Raised {
                speed: RaiseStep::Done,
                priority: RaiseStep::NotAsked
            },
            "{role:?}: read {read}"
        );
        assert_eq!(read, class.0, "{role:?}: read {read}");
    }

    #[test]
    fn raising_output_reads_back_user_interactive() {
        assert_raised_to(LoopThread::Output, NSQualityOfService::UserInteractive);
    }

    #[test]
    fn raising_inference_reads_back_user_initiated() {
        assert_raised_to(LoopThread::Inference, NSQualityOfService::UserInitiated);
    }

    #[test]
    fn a_plain_thread_reads_the_default_class() {
        let read = std::thread::spawn(|| current_thread_class().0)
            .join()
            .unwrap();
        assert_eq!(read, NSQualityOfService::Default.0, "read {read}");
    }

    #[test]
    fn every_address_parses_as_a_url() {
        let addresses = [
            Address::Homepage,
            Address::Email,
            Address::Github,
            Address::Releases,
            Address::CameraSettings,
            Address::CameraExtensionSettings,
        ];
        for address in addresses {
            let own = address.text().unwrap();
            let parsed = NSURL::URLWithString(&NSString::from_str(own));
            let parsed = parsed.unwrap_or_else(|| panic!("{address:?}"));
            let text = parsed.absoluteString().map(|text| text.to_string());
            assert_eq!(text.as_deref(), Some(own), "{address:?}");
        }
    }

    /// The window never offers the log folder on macOS; if it were asked,
    /// nothing is handed to the system and the failure line names the kind.
    #[test]
    fn the_log_folder_is_not_opened_on_macos() {
        let line = crate::test_log::captured(|| open(Address::LogFolder));
        assert!(line.contains("could not open an address"), "{line}");
        assert!(line.contains("kind=LogFolder"), "{line}");
    }

    const GLYPHS: [Glyph; 4] = [
        Glyph::Camera,
        Glyph::MaskWithDot,
        Glyph::SolidMask,
        Glyph::HollowMask,
    ];

    #[test]
    fn every_glyph_has_a_32_px_render_that_decodes() {
        for glyph in GLYPHS {
            assert!(icon(glyph).is_some(), "{glyph:?}");
        }
        assert!(Icons::decode().is_some());
    }

    /// On macOS tray-icon's plain `set_icon` clears the template flag
    /// (0.27 `src/platform_impl/macos/mod.rs`), so the glyph would stop
    /// following the menu bar's colour, and the builder's plain `with_icon`
    /// makes no template; only the templated calls, once each, set the icon
    /// here.
    #[test]
    fn the_icon_is_never_set_without_the_template_flag() {
        let source = include_str!("macos.rs");
        // Spelt in pieces, so this test's own text is not what it finds.
        for prefix in ["set_", "with_"] {
            let plain = [prefix, "icon("].concat();
            let templated = [prefix, "icon_templated("].concat();
            assert!(!source.contains(&plain), "{plain}");
            assert_eq!(source.matches(&templated).count(), 1, "{templated}");
        }
    }

    /// `TrayHandle::show` answers false when the system did not take the
    /// view, so that the tray state tries it again. Outside the tests, no
    /// result of a status item call is assigned to `_` or turned into an
    /// `Option` with `.ok()` and left as a statement.
    #[test]
    fn no_tray_result_is_dropped() {
        let source = include_str!("macos.rs");
        // Spelt in pieces, so this test's own text is not what it finds.
        let test_module = ["#[cfg(test)]", "\nmod tests"].concat();
        let code = source.split(test_module.as_str()).next().unwrap_or(source);
        let code: String = code.split_whitespace().collect();
        let dropped = ["_=", "self.tray"].concat();
        assert!(!code.contains(&dropped), "{dropped}");
        let call = ["self.", "tray."].concat();
        let ignored = [".ok", "();"].concat();
        for statement in code.split(';') {
            let statement = [statement, ";"].concat();
            let ignores = statement.contains(&call) && statement.ends_with(&ignored);
            assert!(!ignores, "{statement}");
        }
    }

    /// The status the system returns for flags a check does not accept
    /// (`errSecCSInvalidFlags`).
    const INVALID_FLAGS: i32 = -67070;

    /// The requirement for a made-up team.
    fn made_up_requirement() -> String {
        let team = crate::updater::Team::parse("ABCDE12345").unwrap();
        self_check::requirement(&team)
    }

    /// A test binary is no bundle and has no information dictionary with
    /// the key; the core-foundation calls may assert on a null reference,
    /// which must be a caught panic, never an escaped one.
    #[test]
    fn a_test_process_has_no_team_entry() {
        let entry = catch_unwind(|| System.team_entry());
        assert!(matches!(entry, Ok(None) | Err(_)));
    }

    #[test]
    fn the_requirement_text_is_accepted_by_the_system() {
        assert!(SecRequirement::from_str(&made_up_requirement()).is_ok());
    }

    /// The test process is not signed by the made-up team, so the check
    /// fails; it must fail on the signature, not on the flags.
    #[test]
    fn the_running_checks_flags_are_accepted() {
        let checked = System.check_running(&made_up_requirement());
        assert!(
            matches!(checked, Err(CheckError::Status(code)) if code != INVALID_FLAGS),
            "{checked:?}"
        );
    }

    /// Calculator lies on the sealed system volume of every macOS; Apple's
    /// signature does not satisfy Garim's requirement, and the check must
    /// fail on that, not on the four flags.
    #[test]
    fn the_static_flags_are_accepted_on_a_system_bundle() {
        let calculator = std::path::Path::new("/System/Applications/Calculator.app");
        let checked = check_bundle_at(calculator, &made_up_requirement());
        assert!(
            matches!(checked, Err(CheckError::Status(code)) if code != INVALID_FLAGS),
            "{checked:?}"
        );
    }

    /// Both checks run at every start: neither may reach the network, and
    /// both validate strictly; the static one also covers every
    /// architecture and the nested code.
    #[test]
    fn both_checks_are_made_without_the_network_and_strictly() {
        assert_eq!(
            RUNNING_FLAGS,
            Flags::STRICT_VALIDATE | Flags::NO_NETWORK_ACCESS
        );
        assert_eq!(
            BUNDLE_FLAGS,
            Flags::CHECK_ALL_ARCHITECTURES
                | Flags::CHECK_NESTED_CODE
                | Flags::STRICT_VALIDATE
                | Flags::NO_NETWORK_ACCESS
        );
    }

    /// The path that passes: an Apple-signed system app satisfies
    /// `anchor apple` under the four flags (no ticket and no network are
    /// involved).
    #[test]
    fn the_static_check_passes_a_system_app_under_a_requirement_it_meets() {
        let calculator = std::path::Path::new("/System/Applications/Calculator.app");
        let checked = check_bundle_at(calculator, "anchor apple");
        assert_eq!(checked, Ok(()));
    }

    #[test]
    fn system_version_starts_with_the_major_version() {
        let major = u32::try_from(major_version()).unwrap();
        assert_eq!(system_version()[0], major);
    }

    #[test]
    fn a_test_process_is_no_bundle_or_fails_the_bundle_check() {
        let checked = System.check_bundle(&made_up_requirement());
        assert!(
            matches!(checked, Err(CheckError::NotABundle | CheckError::Status(_))),
            "{checked:?}"
        );
    }
}

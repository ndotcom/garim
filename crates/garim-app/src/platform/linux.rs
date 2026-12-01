// SPDX-License-Identifier: GPL-3.0-or-later
//! Linux: applies [`crate::linux_env`]'s decisions by starting the program
//! again, once, with the corrected environment (ADR-0010).
//!
//! The first process image decides, asks the accessibility bus for its
//! address, and executes the program again with the written variables and
//! a marker, `GARIM_ENV_SETTLED=<its pid>`. The pid survives `execve`, so
//! the image that finds the marker equal to its own pid is the one started
//! here; it asks nothing and starts nothing, and goes on only when its
//! environment is exactly what was written (`is_settled`). A process Garim
//! starts later inherits the marker with another pid and ignores it, as
//! systemd's `sd_listen_fds` honours `LISTEN_PID` only when it equals the
//! reader's pid (`src/libsystemd/sd-daemon/sd-daemon.c` L49-62 at v262.2).
//! The marker is checked as well as the values because the decision also
//! depends on the world (the accessibility bus's answer, the X socket), so
//! comparing values alone could restart again and again; OpenJDK's
//! launcher, which re-executes itself to correct `LD_LIBRARY_PATH`, checks
//! the values (`src/java.base/unix/native/libjli/java_md.c` at 842dd9f).
//!
//! The first image logs nothing about the decision: only the image that
//! returns from `settle_start_environment` logs, and only kinds.
//!
//! The settled image may also ask the desktop portal, once, for the
//! system's colour scheme (`system_theme`, ADR-0010's amendment of
//! 2026-12-02), over the session bus the settle permitted.

use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use zbus::zvariant::{OwnedValue, Value};

use super::{Failure, Scheme, Settled, StartEnvironment};
use crate::linux_env::{
    A11y, A11yAnswer, Bus, Change, Display, Seen, Start, VARIABLES, decide, decide_a11y, found,
    is_settled, written,
};

/// Set to the first image's pid in the environment of the image it starts.
const GUARD: &str = "GARIM_ENV_SETTLED";

/// How long the first image waits for `org.a11y.Bus` to give its address.
///
/// libatspi and GTK 4 make this very call blocking with the D-Bus
/// libraries' default of 25 s (`atspi/atspi-misc.c` at at-spi2-core 2.54.0
/// with libdbus's `_DBUS_DEFAULT_TIMEOUT_VALUE`; `gtk/a11y/
/// gtkatspicontext.c` at 4.14.4 with GLib's default in
/// `gio/gdbusconnection.c`); Firefox 128 bounds the lighter
/// `org.a11y.Status IsEnabled` at 1 s, for the reply only
/// (`accessible/atk/Platform.cpp` L182). `GetAddress` may also have to
/// start the bus launcher. Measured on Ubuntu 26.04 (at-spi2-core 2.60.4,
/// a fresh session each time): 10 to 14 ms cold, 5 to 14 ms warm. Too
/// short a wait loses the accessibility bridge for the whole run on a
/// loaded login, for exactly the user who needs it; too long only delays
/// a start when the launcher is wedged. 5 s is far above the measured
/// time and a fifth of the libraries' default.
const A11Y_WAIT: Duration = Duration::from_millis(5000);

/// What `settle` reads from and does to the system; scripted in tests.
pub(super) trait World {
    /// The value of the environment variable `name`.
    fn var(&self, name: &str) -> Option<OsString>;
    /// Whether `/tmp/.X11-unix/X<number>` exists.
    fn x11_socket_exists(&self, number: u32) -> bool;
    /// Whether `<runtime_dir>/bus` exists.
    fn runtime_bus_exists(&self, runtime_dir: &OsStr) -> bool;
    /// This process's id.
    fn pid(&self) -> u32;
    /// The accessibility bus's address, asked over the session bus at
    /// `session_address` and waited for at most `wait`; `None` when it does
    /// not answer in time.
    fn a11y_address(&self, session_address: &str, wait: Duration) -> Option<String>;
    /// Starts the program again with `changes` applied and the guard set
    /// to `guard_value`; returns only on failure.
    fn exec(&self, changes: &[Change], guard_value: &str) -> Failure;
}

/// Settles the environment: in the image the guard names, checks it; in
/// any other, decides and starts the program again.
pub(super) fn settle(world: &impl World) -> StartEnvironment {
    // One copy, so the decision and the check read the same values.
    let snapshot: Vec<(&str, OsString)> = VARIABLES
        .iter()
        .copied()
        .chain([GUARD])
        .filter_map(|name| world.var(name).map(|value| (name, value)))
        .collect();
    let var = |name: &str| {
        snapshot
            .iter()
            .find(|(held, _)| *held == name)
            .map(|(_, value)| value.as_os_str())
    };
    let x11_socket_exists = |number: u32| world.x11_socket_exists(number);
    let runtime_bus_exists = |dir: &OsStr| world.runtime_bus_exists(dir);
    let seen = Seen {
        var: &var,
        x11_socket_exists: &x11_socket_exists,
        runtime_bus_exists: &runtime_bus_exists,
    };
    let pid = world.pid().to_string();
    // Exact bytes: a pid with a sign, a space or a leading zero is another
    // process's marker, or a forged one.
    if var(GUARD) == Some(OsStr::new(&pid)) {
        settled_image(&seen)
    } else {
        first_image(world, &seen, &pid)
    }
}

/// Decides, asks the accessibility bus (only over a session bus that is
/// used), and starts the program again. Returns only when nothing is
/// started (`NoLocalDisplay`) or the start failed.
fn first_image(world: &impl World, seen: &Seen<'_>, pid: &str) -> StartEnvironment {
    let start = decide(&found(seen));
    let Start::Go { session_bus, .. } = &start else {
        return StartEnvironment::NoLocalDisplay;
    };
    let answer = match session_bus {
        Bus::Use(address) => world.a11y_address(address, A11Y_WAIT),
        Bus::None(_) => None,
    };
    let answer = answer
        .as_deref()
        .map_or(A11yAnswer::NoAnswer, A11yAnswer::Address);
    let a11y = decide_a11y(answer, session_bus);
    match written(&start, &a11y, (seen.var)("GDK_BACKEND")) {
        Some(changes) => StartEnvironment::Failed(world.exec(&changes, pid)),
        None => StartEnvironment::NoLocalDisplay,
    }
}

/// The image started by `first_image`: settled only when its environment
/// is exactly what was written. Asks nothing and starts nothing.
fn settled_image(seen: &Seen<'_>) -> StartEnvironment {
    if !is_settled(seen) {
        return StartEnvironment::Failed(Failure::NotSettled);
    }
    let Start::Go {
        display,
        session_bus,
        ..
    } = decide(&found(seen))
    else {
        return StartEnvironment::Failed(Failure::NotSettled);
    };
    let answer = (seen.var)("AT_SPI_BUS_ADDRESS")
        .and_then(OsStr::to_str)
        .map_or(A11yAnswer::NoAnswer, A11yAnswer::Address);
    StartEnvironment::Settled(Settled {
        x11: matches!(display, Display::Local { .. }),
        session_bus: matches!(session_bus, Bus::Use(_)),
        accessibility: matches!(decide_a11y(answer, &session_bus), A11y::Use(_)),
    })
}

/// The running system.
pub(super) struct Real;

impl World for Real {
    fn var(&self, name: &str) -> Option<OsString> {
        std::env::var_os(name)
    }

    /// The path exists, as ADR-0010 words it and as Flatpak tests the
    /// display's socket (`common/flatpak-run-x11.c` L183-196 at
    /// ee9f87b05638); nothing is connected to.
    fn x11_socket_exists(&self, number: u32) -> bool {
        Path::new(&format!("/tmp/.X11-unix/X{number}")).exists()
    }

    fn runtime_bus_exists(&self, runtime_dir: &OsStr) -> bool {
        Path::new(runtime_dir).join("bus").exists()
    }

    fn pid(&self) -> u32 {
        std::process::id()
    }

    fn a11y_address(&self, session_address: &str, wait: Duration) -> Option<String> {
        let address = session_address.to_owned();
        bounded("garim-a11y-query", wait, move || query(&address).ok())
    }

    /// Executes the resolved `current_exe()`, as OpenJDK's launcher does,
    /// not the literal `/proc/self/exe`: after an update replaced the file
    /// that would run the old program, which then cannot find its
    /// installation. With the resolved path that case is a failed start.
    /// `argv[0]` is kept, or the path when the process had none.
    fn exec(&self, changes: &[Change], guard_value: &str) -> Failure {
        let Ok(program) = std::env::current_exe() else {
            return Failure::NoExecutable;
        };
        let mut args = std::env::args_os();
        let arg0 = args
            .next()
            .unwrap_or_else(|| program.clone().into_os_string());
        let mut command = Command::new(&program);
        command.arg0(arg0).args(args);
        for change in changes {
            match change {
                Change::Set(name, value) => command.env(name, value),
                Change::Remove(name) => command.env_remove(name),
            };
        }
        command.env(GUARD, guard_value);
        let error = command.exec();
        tracing::warn!(code = error.raw_os_error(), "could not start again");
        Failure::Exec
    }
}

/// Runs `ask` on a thread named `name` and waits at most `wait` for its
/// answer: zbus bounds a method call but not the connect, the
/// authentication or `Hello` before it. `None` on timeout and when the
/// thread cannot be spawned.
///
/// The thread is not joined. In the first process image (the
/// accessibility query) `execve` ends it; after a failed exec it may stay
/// parked until the process ends. In the settled image (the colour
/// scheme) a stuck thread stays, holding its socket, until the process
/// ends. zbus starts its executor thread only once the connection is
/// built (`build_inner` in `src/connection/builder.rs` L568-583 at
/// 5.19.0: `build_` first, then `start_internal_executor`), so a thread
/// stuck in the connect, the authentication or `Hello` holds no executor
/// thread; one stuck after the build, in a blocked send or a reply that
/// never comes, leaves that thread too. That is why the theme read also
/// sets zbus's method timeout, so a portal that took the call and never
/// answers ends the thread by itself.
fn bounded<T: Send + 'static>(
    name: &str,
    wait: Duration,
    ask: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new().name(name.to_owned()).spawn(move || {
        // The receiver is gone after a timeout; nothing to tell.
        let _ = sender.send(ask());
    });
    if spawned.is_err() {
        return None;
    }
    receiver.recv_timeout(wait).ok().flatten()
}

/// Asks `org.a11y.Bus` for its address over a connection to exactly
/// `session_address`, never zbus's own lookup of the session bus.
///
/// zbus does not split an address on `;` (`src/address/mod.rs` L140-152
/// at 5.19.0), so a session address of several entries gets no answer
/// here and accessibility is off. `block_on` is a hidden public item of
/// zbus (`src/utils.rs` L32-36), `async_io::block_on` in this build; were
/// zbus's `tokio` feature ever on, it would run on a tokio runtime
/// instead, which is still correct here because `execve` ends every
/// thread.
fn query(session_address: &str) -> zbus::Result<String> {
    zbus::block_on(async {
        let connection = zbus::connection::Builder::address(session_address)?
            .build()
            .await?;
        let reply = connection
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .await?;
        reply.body().deserialize::<String>()
    })
}

/// How long `system_theme` waits for the portal's answer.
///
/// Other projects disagree: sctk-adwaita bounds this very read at 100 ms
/// (`dbus-send --reply-timeout=100`, `src/config.rs` L5-23 at 833c9c72);
/// dark-light 3.0.0 (`src/platforms/freedesktop.rs`) and ashpd 0.14.3
/// (`client/src/desktop/settings.rs` L278-307) set no bound. Measured on
/// Ubuntu 26.04 (xdg-desktop-portal with its GNOME and GTK backends, idle
/// machine, `ReadOne` through `gdbus call`): with the portal and its
/// backends stopped first, 1161, 440 and 485 ms; with them running, 16 to
/// 62 ms. A tray app starts at login, when the portal starts too and the
/// machine is loaded, so the cold time is the one that counts, and 100 ms
/// would turn a dark desktop's window light on such starts. A miss costs
/// a light window for the whole run; the wait costs time only when the
/// portal is wedged. 5 s is about four times the slowest measurement, and
/// the same bound as `A11Y_WAIT` (a consistency, not a precedent). With
/// both services wedged the window opens after 5 s plus 5 s.
const THEME_WAIT: Duration = Duration::from_millis(5000);

/// The D-Bus error a service answers for a method it does not have.
const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";

/// What the portal said. Carries no value beyond the kind, so it may be
/// logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Dark,
    Light,
    NoPreference,
    /// No session bus, no connection, an error or a time-out.
    Unanswered,
}

/// One portal method's outcome.
#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Value(u32),
    UnknownMethod,
    Failed,
}

/// The colour scheme over the settled session bus, asked once per call;
/// `platform::system_theme` makes it once per process. Logs the answer's
/// kind, never the address or the bus's error.
pub(super) fn system_theme(settled: &Settled) -> Scheme {
    // The settled image's own variable: `Settled` exists only when the
    // environment was verified to be what the settle wrote, and nothing
    // changes the environment afterwards.
    let address = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
    let address = address.as_deref().and_then(OsStr::to_str);
    let answer = theme_for(settled, address, |address| {
        let address = address.to_owned();
        bounded("garim-theme-query", THEME_WAIT, move || {
            Some(read_scheme(&address))
        })
        .unwrap_or(Answer::Unanswered)
    });
    tracing::info!(?answer, "system colour scheme");
    scheme_of(answer)
}

/// `Unanswered` without a session bus or an address, and then `ask` is
/// not called; otherwise `ask(address)`.
fn theme_for(settled: &Settled, address: Option<&str>, ask: impl FnOnce(&str) -> Answer) -> Answer {
    match address {
        Some(address) if settled.session_bus() => ask(address),
        _ => Answer::Unanswered,
    }
}

/// Asks the desktop portal for the colour scheme over a connection to
/// exactly `address`, never zbus's own lookup of the session bus.
///
/// `ReadOne` first; the deprecated `Read` only when the portal does not
/// know `ReadOne` (Settings interface version 1, xdg-desktop-portal
/// `data/org.freedesktop.portal.Settings.xml` at 1.20.0). A portal
/// without the Settings interface answers `ReadOne` with the same
/// `UnknownMethod` error (seen on Ubuntu 26.04 in a session without a
/// display), so `Read` follows and fails too: two calls with the same two
/// strings, as ADR-0010 allows. The error is told by its name, not its
/// text, which GLib translates. zbus does not split an address on `;`, so
/// a session address of several entries gets no answer. Every zbus error
/// is dropped here, never logged or wrapped: it can carry the address.
fn read_scheme(address: &str) -> Answer {
    let connection = zbus::block_on(async {
        zbus::connection::Builder::address(address)?
            .method_timeout(THEME_WAIT)
            .build()
            .await
    });
    let Ok(connection) = connection else {
        return Answer::Unanswered;
    };
    let call = |method: &str| zbus::block_on(portal_read(&connection, method));
    answer_after(call("ReadOne"), || call("Read"))
}

/// One call of the portal's `method` for the colour scheme.
async fn portal_read(connection: &zbus::Connection, method: &str) -> Reply {
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            method,
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .await;
    reply_from(reply)
}

/// A portal call's result as a `Reply`; only the error named
/// `UNKNOWN_METHOD` is `UnknownMethod`, the one outcome that lets `Read`
/// follow.
fn reply_from(result: zbus::Result<zbus::Message>) -> Reply {
    match result {
        Ok(message) => reply_of(&message),
        Err(zbus::Error::MethodError(name, ..)) if name.as_str() == UNKNOWN_METHOD => {
            Reply::UnknownMethod
        }
        Err(_) => Reply::Failed,
    }
}

/// The number in a reply's body, or `Failed`.
fn reply_of(message: &zbus::Message) -> Reply {
    match message.body().deserialize::<OwnedValue>() {
        Ok(value) => u32_in(&value).map_or(Reply::Failed, Reply::Value),
        Err(_) => Reply::Failed,
    }
}

/// The `u32` a portal reply holds: the value itself, or one variant
/// around it; nothing deeper and no other type.
///
/// zvariant's deserialiser consumes the body's own variant, so `ReadOne`'s
/// reply (a variant holding the number) arrives as the number, and
/// `Read`'s (the value inside two layers of variant, per the Settings
/// interface's XML) as one variant around it. `downcast_ref` unwraps
/// exactly one variant and converts to `u32` strictly.
fn u32_in(value: &Value<'_>) -> Option<u32> {
    value.downcast_ref::<u32>().ok()
}

/// `ReadOne`'s outcome, and `read` called only when `ReadOne` is an
/// unknown method, so a time-out is never paid twice.
fn answer_after(read_one: Reply, read: impl FnOnce() -> Reply) -> Answer {
    let reply = match read_one {
        Reply::UnknownMethod => read(),
        other => other,
    };
    match reply {
        Reply::Value(value) => answer_of(value),
        Reply::UnknownMethod | Reply::Failed => Answer::Unanswered,
    }
}

/// The portal's numbers: 1 dark, 2 light; 0 and anything unknown is no
/// preference.
fn answer_of(value: u32) -> Answer {
    match value {
        1 => Answer::Dark,
        2 => Answer::Light,
        _ => Answer::NoPreference,
    }
}

/// Only a dark preference gives a dark window; no preference is light,
/// as ADR-0010's amendment decides.
fn scheme_of(answer: Answer) -> Scheme {
    match answer {
        Answer::Dark => Scheme::Dark,
        Answer::Light | Answer::NoPreference | Answer::Unanswered => Scheme::Light,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::linux_env::Found;

    #[derive(Debug, PartialEq)]
    enum Call {
        Ask(String, Duration),
        Exec(Vec<Change>, String),
    }

    /// A world from a list of variables; every X socket exists when
    /// `sockets`, the runtime bus never; pid 4242.
    struct Script {
        vars: Vec<(&'static str, OsString)>,
        sockets: bool,
        runtime_bus: bool,
        answer: Option<&'static str>,
        exec_fails_with: Failure,
        calls: RefCell<Vec<Call>>,
    }

    fn script(vars: &[(&'static str, &str)]) -> Script {
        Script {
            vars: vars
                .iter()
                .map(|(name, value)| (*name, OsString::from(value)))
                .collect(),
            sockets: true,
            runtime_bus: false,
            answer: Some("unix:path=/run/user/1000/at-spi/bus"),
            exec_fails_with: Failure::Exec,
            calls: RefCell::new(Vec::new()),
        }
    }

    impl World for Script {
        fn var(&self, name: &str) -> Option<OsString> {
            self.vars
                .iter()
                .find(|(held, _)| *held == name)
                .map(|(_, value)| value.clone())
        }
        fn x11_socket_exists(&self, _: u32) -> bool {
            self.sockets
        }
        fn runtime_bus_exists(&self, _: &OsStr) -> bool {
            self.runtime_bus
        }
        fn pid(&self) -> u32 {
            4242
        }
        fn a11y_address(&self, session_address: &str, wait: Duration) -> Option<String> {
            self.calls
                .borrow_mut()
                .push(Call::Ask(session_address.to_owned(), wait));
            self.answer.map(str::to_owned)
        }
        fn exec(&self, changes: &[Change], guard_value: &str) -> Failure {
            self.calls
                .borrow_mut()
                .push(Call::Exec(changes.to_vec(), guard_value.to_owned()));
            self.exec_fails_with
        }
    }

    const SESSION: &str = "unix:path=/run/user/1000/bus";

    /// The changes of the one exec in `calls`, and its guard value.
    fn executed(world: &Script) -> (Vec<Change>, String) {
        let calls = world.calls.borrow();
        let execs: Vec<_> = calls
            .iter()
            .filter_map(|call| match call {
                Call::Exec(changes, guard) => Some((changes.clone(), guard.clone())),
                Call::Ask(..) => None,
            })
            .collect();
        assert_eq!(execs.len(), 1, "{calls:?}");
        execs[0].clone()
    }

    fn value_in(changes: &[Change], name: &str) -> Option<String> {
        changes.iter().find_map(|change| match change {
            Change::Set(held, value) if *held == name => Some(value.to_str().unwrap().to_owned()),
            _ => None,
        })
    }

    fn asks(world: &Script) -> Vec<String> {
        world
            .calls
            .borrow()
            .iter()
            .filter_map(|call| match call {
                Call::Ask(address, _) => Some(address.clone()),
                Call::Exec(..) => None,
            })
            .collect()
    }

    #[test]
    fn the_first_image_execs_with_the_written_environment_and_the_guard() {
        let world = script(&[
            ("DISPLAY", ":0"),
            ("DBUS_SESSION_BUS_ADDRESS", SESSION),
            ("BROADWAY_DISPLAY", ":tcp"),
        ]);
        assert!(matches!(
            settle(&world),
            StartEnvironment::Failed(Failure::Exec)
        ));
        let (changes, guard) = executed(&world);
        assert_eq!(guard, "4242");
        assert_eq!(value_in(&changes, "DISPLAY").as_deref(), Some("unix/:0"));
        assert_eq!(
            value_in(&changes, "DBUS_SESSION_BUS_ADDRESS").as_deref(),
            Some(SESSION)
        );
        assert_eq!(
            value_in(&changes, "AT_SPI_BUS_ADDRESS").as_deref(),
            Some("unix:path=/run/user/1000/at-spi/bus")
        );
        assert!(changes.contains(&Change::Remove("BROADWAY_DISPLAY")));
        assert_eq!(
            world.calls.borrow()[0],
            Call::Ask(SESSION.to_owned(), A11Y_WAIT)
        );
    }

    #[test]
    fn the_accessibility_bus_is_not_asked_without_a_session_bus() {
        for session in [None, Some("tcp:host=h,port=1")] {
            let mut vars = vec![("WAYLAND_DISPLAY", "wayland-0")];
            vars.extend(session.map(|value| ("DBUS_SESSION_BUS_ADDRESS", value)));
            let world = script(&vars);
            settle(&world);
            assert_eq!(asks(&world), Vec::<String>::new(), "{session:?}");
            let (changes, _) = executed(&world);
            assert_eq!(
                value_in(&changes, "AT_SPI_BUS_ADDRESS").as_deref(),
                Some("disabled:")
            );
        }
    }

    #[test]
    fn the_accessibility_bus_is_asked_over_the_decided_session_address() {
        let mut world = script(&[
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ]);
        world.runtime_bus = true;
        settle(&world);
        assert_eq!(asks(&world), vec![SESSION.to_owned()]);
    }

    #[test]
    fn no_local_display_neither_asks_nor_execs() {
        let world = script(&[
            ("DISPLAY", "remote.example:0"),
            ("DBUS_SESSION_BUS_ADDRESS", SESSION),
        ]);
        assert!(matches!(settle(&world), StartEnvironment::NoLocalDisplay));
        assert_eq!(*world.calls.borrow(), Vec::new());
    }

    #[test]
    fn an_exec_that_returns_is_failed() {
        for failure in [Failure::Exec, Failure::NoExecutable] {
            let mut world = script(&[("WAYLAND_DISPLAY", "wayland-0")]);
            world.exec_fails_with = failure;
            assert!(
                matches!(settle(&world), StartEnvironment::Failed(kind) if kind == failure),
                "{failure:?}"
            );
        }
    }

    /// The variables `written` leaves behind with a local display, the
    /// session bus and accessibility on.
    const SETTLED_LOCAL: [(&str, &str); 6] = [
        ("DISPLAY", "unix/:0"),
        ("DBUS_SESSION_BUS_ADDRESS", SESSION),
        ("AT_SPI_BUS_ADDRESS", "unix:path=/a11y"),
        ("GDK_BACKEND", "x11"),
        ("IBUS_ADDRESS", "disabled:"),
        ("GARIM_ENV_SETTLED", "4242"),
    ];

    /// Wayland only, no session bus, accessibility off.
    const SETTLED_WAYLAND: [(&str, &str); 7] = [
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("DBUS_SESSION_BUS_ADDRESS", "disabled:"),
        ("AT_SPI_BUS_ADDRESS", "disabled:"),
        ("NO_AT_BRIDGE", "1"),
        ("GDK_BACKEND", "wayland"),
        ("IBUS_ADDRESS", "disabled:"),
        ("GARIM_ENV_SETTLED", "4242"),
    ];

    #[test]
    fn a_settled_image_neither_asks_nor_execs() {
        for (vars, expected) in [
            (&SETTLED_LOCAL[..], Settled::for_tests(true, true, true)),
            (
                &SETTLED_WAYLAND[..],
                Settled::for_tests(false, false, false),
            ),
        ] {
            let world = script(vars);
            match settle(&world) {
                StartEnvironment::Settled(settled) => assert_eq!(settled, expected),
                other => panic!("{other:?}"),
            }
            assert_eq!(*world.calls.borrow(), Vec::new());
        }
    }

    #[test]
    fn a_settled_image_that_lost_its_display_is_failed() {
        let mut world = script(&SETTLED_LOCAL);
        world.sockets = false;
        assert!(matches!(
            settle(&world),
            StartEnvironment::Failed(Failure::NotSettled)
        ));
        assert_eq!(*world.calls.borrow(), Vec::new());
    }

    #[test]
    fn a_settled_image_with_a_changed_variable_is_failed() {
        let mut vars = SETTLED_LOCAL.to_vec();
        vars.push(("BROADWAY_DISPLAY", ":5"));
        let world = script(&vars);
        assert!(matches!(
            settle(&world),
            StartEnvironment::Failed(Failure::NotSettled)
        ));
        assert_eq!(*world.calls.borrow(), Vec::new());
    }

    #[test]
    fn the_guard_must_be_exactly_this_pid() {
        use std::os::unix::ffi::OsStringExt;
        let guards = ["", "1", "4243", " 4242", "4242 ", "+4242", "04242"]
            .map(OsString::from)
            .into_iter()
            .map(Some)
            .chain([None, Some(OsString::from_vec(b"4242\xff".to_vec()))]);
        for guard in guards {
            let mut world = script(&SETTLED_LOCAL[..5]);
            world.vars.extend(guard.clone().map(|value| (GUARD, value)));
            settle(&world);
            assert_eq!(asks(&world).len(), 1, "{guard:?} was taken as this pid");
        }
        let world = script(&SETTLED_LOCAL);
        assert!(matches!(settle(&world), StartEnvironment::Settled(_)));
    }

    #[test]
    fn bounded_gives_none_when_the_query_never_returns() {
        let (_keep, blocked) = mpsc::channel::<()>();
        let answer = bounded("test-query", Duration::ZERO, move || {
            let _ = blocked.recv();
            Some("unix:path=/late".to_owned())
        });
        assert_eq!(answer, None);
    }

    #[test]
    fn bounded_gives_the_answer() {
        let answer = bounded("test-query", Duration::from_secs(60), || {
            Some("unix:path=/a11y".to_owned())
        });
        assert_eq!(answer.as_deref(), Some("unix:path=/a11y"));
    }

    /// A panic drops the sender, so the wait ends at once instead of at
    /// the bound.
    #[test]
    fn bounded_gives_none_at_once_when_the_query_panics() {
        let bound = Duration::from_secs(60);
        let started = std::time::Instant::now();
        let answer = bounded("test-query", bound, || -> Option<String> {
            panic!("the query panicked")
        });
        let took = started.elapsed();
        assert_eq!(answer, None);
        assert!(took < bound / 4, "took {took:?}");
    }

    #[test]
    fn answer_of_maps_one_to_dark_two_to_light_and_the_rest_to_no_preference() {
        for (value, expected) in [
            (0, Answer::NoPreference),
            (1, Answer::Dark),
            (2, Answer::Light),
            (3, Answer::NoPreference),
            (u32::MAX, Answer::NoPreference),
        ] {
            assert_eq!(answer_of(value), expected, "{value}");
        }
    }

    #[test]
    fn only_dark_is_dark() {
        for (answer, expected) in [
            (Answer::Dark, Scheme::Dark),
            (Answer::Light, Scheme::Light),
            (Answer::NoPreference, Scheme::Light),
            (Answer::Unanswered, Scheme::Light),
        ] {
            assert_eq!(scheme_of(answer), expected, "{answer:?}");
        }
    }

    #[test]
    fn read_is_tried_only_after_unknown_method() {
        let never = || -> Reply { panic!("Read was called") };
        assert_eq!(answer_after(Reply::Value(1), never), Answer::Dark);
        assert_eq!(answer_after(Reply::Failed, never), Answer::Unanswered);
        for (read, expected) in [
            (Reply::Value(2), Answer::Light),
            (Reply::UnknownMethod, Answer::Unanswered),
            (Reply::Failed, Answer::Unanswered),
        ] {
            let calls = std::cell::Cell::new(0);
            let answer = answer_after(Reply::UnknownMethod, || {
                calls.set(calls.get() + 1);
                read
            });
            assert_eq!((answer, calls.get()), (expected, 1));
        }
    }

    /// A message with `$body`, built without a bus. A macro because the
    /// body's bound names `serde`, which this crate does not depend on.
    macro_rules! message {
        ($body:expr) => {
            zbus::Message::method_call("/p", "M")
                .unwrap()
                .build(&$body)
                .unwrap()
        };
    }

    #[test]
    fn replies_of_read_one_and_of_read_decode_alike() {
        let read_one = message!((Value::new(1u32),));
        let read = message!((Value::new(Value::new(1u32)),));
        assert_eq!(reply_of(&read_one), Reply::Value(1));
        assert_eq!(reply_of(&read), Reply::Value(1));
    }

    #[test]
    fn a_reply_of_another_shape_is_not_a_scheme() {
        let deep = Value::new(Value::new(Value::new(1u32)));
        for body in [
            message!(("prefer-dark",)),
            message!((Value::new("prefer-dark"),)),
            message!((Value::new(1i32),)),
            message!((deep,)),
            message!(()),
        ] {
            assert_eq!(
                reply_of(&body),
                Reply::Failed,
                "{:?}",
                body.body().signature()
            );
        }
    }

    /// The mapping alone decides whether `Read` follows `ReadOne`.
    #[test]
    fn only_an_unknown_method_error_is_unknown_method() {
        assert_eq!(UNKNOWN_METHOD, "org.freedesktop.DBus.Error.UnknownMethod");
        let method_error = |name: &str| {
            let name = zbus::names::OwnedErrorName::try_from(name).unwrap();
            Err(zbus::Error::MethodError(name, None, message!(())))
        };
        assert_eq!(
            reply_from(method_error(UNKNOWN_METHOD)),
            Reply::UnknownMethod
        );
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.portal.Error.NotFound",
        ] {
            assert_eq!(reply_from(method_error(name)), Reply::Failed, "{name}");
        }
        let timed_out = std::io::Error::from(std::io::ErrorKind::TimedOut);
        assert_eq!(
            reply_from(Err(zbus::Error::InputOutput(timed_out.into()))),
            Reply::Failed
        );
        assert_eq!(
            reply_from(Ok(message!((Value::new(1u32),)))),
            Reply::Value(1)
        );
    }

    fn the_bus_is_asked(_: &str) -> Answer {
        panic!("the bus was asked")
    }

    #[test]
    fn no_session_bus_asks_nothing() {
        let settled = Settled::for_tests(true, false, false);
        let answer = theme_for(&settled, Some("unix:path=/x"), the_bus_is_asked);
        assert_eq!(answer, Answer::Unanswered);
    }

    #[test]
    fn no_address_asks_nothing() {
        let settled = Settled::for_tests(false, true, false);
        assert_eq!(
            theme_for(&settled, None, the_bus_is_asked),
            Answer::Unanswered
        );
    }

    #[test]
    fn the_settled_address_is_the_one_asked() {
        let asked = RefCell::new(Vec::new());
        let settled = Settled::for_tests(false, true, false);
        let answer = theme_for(&settled, Some(SESSION), |address| {
            asked.borrow_mut().push(address.to_owned());
            Answer::Dark
        });
        assert_eq!(answer, Answer::Dark);
        assert_eq!(*asked.borrow(), vec![SESSION.to_owned()]);
    }

    fn report(line: &str) {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{line}");
    }

    /// A manual measurement, not a unit test, which is why it reads a
    /// clock. Run it by name with `DBUS_SESSION_BUS_ADDRESS` naming a
    /// logged-in desktop session's bus:
    /// `cargo test -p garim-app --lib the_portal_answers_in_a_real_session
    /// -- --ignored --nocapture`. It applies the start-up rule to that
    /// address, asks the portal as `system_theme` does, and prints the
    /// answer's kind and how long it took. Without a local session bus it
    /// fails with "no local session bus".
    #[test]
    #[ignore = "needs a session bus with a desktop portal; run by name in the Linux guest (see the test's doc)"]
    fn the_portal_answers_in_a_real_session() {
        let session = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
        let no_socket = |_: u32| false;
        let found = Found {
            display: None,
            wayland_display: Some(OsStr::new("wayland-0")),
            wayland_socket: None,
            session_bus: session.as_deref(),
            system_bus: None,
            starter_bus: None,
            runtime_dir: None,
            x11_socket_exists: &no_socket,
            runtime_bus_exists: false,
        };
        let Start::Go {
            session_bus: Bus::Use(address),
            ..
        } = decide(&found)
        else {
            panic!("no local session bus");
        };
        let started = std::time::Instant::now();
        let answer = read_scheme(&address);
        let took = started.elapsed().as_millis();
        report(&format!("system colour scheme: {answer:?} in {took} ms"));
    }
}

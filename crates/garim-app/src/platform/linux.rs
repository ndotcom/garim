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

use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{Failure, Settled, StartEnvironment};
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
        bounded(wait, move || query(&address).ok())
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

/// Runs `ask` on a thread of its own and waits at most `wait` for its
/// answer: zbus bounds a method call but not the connect, the
/// authentication or `Hello` before it. `None` on timeout and when the
/// thread cannot be spawned. The thread is not joined: `execve` ends it;
/// after a failed exec a thread stuck in the query may stay parked until
/// the process ends.
fn bounded(
    wait: Duration,
    ask: impl FnOnce() -> Option<String> + Send + 'static,
) -> Option<String> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new()
        .name("garim-a11y-query".to_owned())
        .spawn(move || {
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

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
        let answer = bounded(Duration::ZERO, move || {
            let _ = blocked.recv();
            Some("unix:path=/late".to_owned())
        });
        assert_eq!(answer, None);
    }

    #[test]
    fn bounded_gives_the_answer() {
        let answer = bounded(Duration::from_secs(60), || {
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
        let answer = bounded(bound, || panic!("the query panicked"));
        let took = started.elapsed();
        assert_eq!(answer, None);
        assert!(took < bound / 4, "took {took:?}");
    }
}

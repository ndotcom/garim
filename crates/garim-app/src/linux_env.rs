// SPDX-License-Identifier: GPL-3.0-or-later
//! ADR-0010's start-up decisions on Linux: which X display, which D-Bus
//! buses and which accessibility bus Garim lets its libraries see, so that
//! no display or bus that is not a local Unix socket is used.
//!
//! Pure: what the process was started with and what exists on disk come in
//! as parameters. Nothing here reads the environment, touches the file
//! system or logs; an address names a local path, so the caller logs only
//! the decision's kind, never a value. How the decisions reach the
//! libraries (a corrected environment for a re-executed process) is not
//! decided here. The module is compiled and tested on every system.

use std::ffi::OsStr;
use std::fmt;

/// What the process was started with, and what was found on disk.
///
/// Each variable is `None` when unset. A value that is not UTF-8 is
/// refused by the check that reads it; it is never treated as unset.
pub struct Found<'a> {
    /// `DISPLAY`.
    pub display: Option<&'a OsStr>,
    /// `WAYLAND_DISPLAY`; an empty value counts as unset.
    pub wayland_display: Option<&'a OsStr>,
    /// `WAYLAND_SOCKET` (an inherited descriptor); an empty value counts
    /// as unset.
    pub wayland_socket: Option<&'a OsStr>,
    /// `DBUS_SESSION_BUS_ADDRESS`.
    pub session_bus: Option<&'a OsStr>,
    /// `DBUS_SYSTEM_BUS_ADDRESS`.
    pub system_bus: Option<&'a OsStr>,
    /// `DBUS_STARTER_ADDRESS`.
    pub starter_bus: Option<&'a OsStr>,
    /// `XDG_RUNTIME_DIR`.
    pub runtime_dir: Option<&'a OsStr>,
    /// Whether `/tmp/.X11-unix/X<n>` exists, asked by display number.
    pub x11_socket_exists: &'a dyn Fn(u32) -> bool,
    /// Whether `<runtime_dir>/bus` exists.
    pub runtime_bus_exists: bool,
}

/// What Garim does with `DISPLAY`. `Debug` prints the variant and the
/// reason only, never the number.
#[derive(Clone, PartialEq, Eq)]
pub enum Display {
    /// A local display whose socket exists; passed on as [`Display::value`].
    Local {
        /// The display number `N`.
        number: u32,
        /// The screen `S`, when the value named one.
        screen: Option<u32>,
    },
    /// `DISPLAY` is withheld from the toolkit.
    Withheld(DisplayReason),
}

impl Display {
    /// The value to pass on as `DISPLAY`: `unix:N` or `unix:N.S` for a
    /// local display (some X libraries try TCP on localhost when given
    /// `:N` and no socket, ADR-0010), `None` when withheld.
    pub fn value(&self) -> Option<String> {
        match self {
            Self::Local {
                number,
                screen: None,
            } => Some(format!("unix:{number}")),
            Self::Local {
                number,
                screen: Some(screen),
            } => Some(format!("unix:{number}.{screen}")),
            Self::Withheld(_) => None,
        }
    }
}

impl fmt::Debug for Display {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local { .. } => f.write_str("Local(..)"),
            Self::Withheld(reason) => f.debug_tuple("Withheld").field(reason).finish(),
        }
    }
}

/// Why `DISPLAY` is withheld. Carries no part of the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayReason {
    /// `DISPLAY` is not set.
    Unset,
    /// The value names a host or a transport: not `:N` or `unix:N`.
    NotLocal,
    /// A local display whose socket `/tmp/.X11-unix/XN` does not exist.
    NoSocket,
    /// Not UTF-8, or the number or screen is not a decimal `u32`.
    Malformed,
}

/// What Garim does with one bus address variable. `Debug` prints the
/// variant and the reason only: an address names a path that holds the
/// user id (`/run/user/1000/bus`).
#[derive(Clone, PartialEq, Eq)]
pub enum Bus {
    /// Pass on exactly this address; every entry begins `unix:`.
    Use(String),
    /// No bus: no tray, no portal client, no accessibility bridge.
    ///
    /// Whoever applies the decision writes "no bus" explicitly and never
    /// by leaving the variable unset: with it unset, libdbus and GDBus
    /// look the address up themselves (autolaunch, the X root window), the
    /// trap ADR-0010 names for the accessibility bus. It also always
    /// overwrites or removes an inherited `AT_SPI_BUS_ADDRESS`.
    None(BusReason),
}

impl fmt::Debug for Bus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Use(_) => f.write_str("Use(..)"),
            Self::None(reason) => f.debug_tuple("None").field(reason).finish(),
        }
    }
}

/// Why a bus is not used. Carries no part of the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusReason {
    /// The variable is not set (and, for the session bus, there is no
    /// runtime socket to use instead).
    Unset,
    /// The variable is set but holds no entry (`""`, `";"`).
    Empty,
    /// An entry does not begin exactly `unix:`, the value holds a control
    /// character, or it is not UTF-8.
    NotLocal,
    /// The session bus is unset and `XDG_RUNTIME_DIR` cannot build a
    /// replacement: relative, not UTF-8, or a byte that would need
    /// escaping in a D-Bus address.
    RuntimeDirUnusable,
}

/// The start-up decision. Its derived `Debug` prints no address or display
/// number, because [`Display`]'s and [`Bus`]'s do not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// Start, with these values.
    Go {
        /// `DISPLAY`.
        display: Display,
        /// `DBUS_SESSION_BUS_ADDRESS`.
        session_bus: Bus,
        /// `DBUS_SYSTEM_BUS_ADDRESS`.
        system_bus: Bus,
        /// `DBUS_STARTER_ADDRESS`.
        starter_bus: Bus,
    },
    /// Neither a local X display nor a Wayland display: Garim exits with a
    /// message.
    NoLocalDisplay,
}

/// Decides what Garim lets its libraries see, from what it was started
/// with. Never fails: every value it cannot accept is withheld or refused.
pub fn decide(found: &Found<'_>) -> Start {
    let display = display_for(found.display, found.x11_socket_exists);
    let wayland = [found.wayland_display, found.wayland_socket]
        .into_iter()
        .flatten()
        .any(|value| !value.is_empty());
    if matches!(display, Display::Withheld(_)) && !wayland {
        return Start::NoLocalDisplay;
    }
    Start::Go {
        display,
        session_bus: session_bus_for(found),
        system_bus: bus_for(found.system_bus),
        starter_bus: bus_for(found.starter_bus),
    }
}

/// Local only as `:N` or `unix:N`, each with an optional `.S`, and only
/// when the socket exists (ADR-0010; the same parse as Flatpak's
/// `flatpak-run-x11.c`). `u32`'s parser accepts a leading `+`, so `:+0` is
/// display 0 and is passed on as `unix:0`: the same display, harmless.
fn display_for(value: Option<&OsStr>, socket_exists: &dyn Fn(u32) -> bool) -> Display {
    let Some(value) = value else {
        return Display::Withheld(DisplayReason::Unset);
    };
    let Some(value) = value.to_str() else {
        return Display::Withheld(DisplayReason::Malformed);
    };
    let Some(rest) = value
        .strip_prefix("unix:")
        .or_else(|| value.strip_prefix(':'))
    else {
        return Display::Withheld(DisplayReason::NotLocal);
    };
    let (number, screen) = match rest.split_once('.') {
        Some((number, screen)) => (number, Some(screen)),
        None => (rest, None),
    };
    let (Ok(number), Ok(screen)) = (
        number.parse::<u32>(),
        screen.map(str::parse::<u32>).transpose(),
    ) else {
        return Display::Withheld(DisplayReason::Malformed);
    };
    if !socket_exists(number) {
        return Display::Withheld(DisplayReason::NoSocket);
    }
    Display::Local { number, screen }
}

fn bus_for(value: Option<&OsStr>) -> Bus {
    match value.map(OsStr::to_str) {
        None => Bus::None(BusReason::Unset),
        Some(None) => Bus::None(BusReason::NotLocal),
        Some(Some(address)) => checked(address),
    }
}

/// Every `;`-separated entry must begin `unix:` (ADR-0010): libdbus and
/// GDBus try each entry in turn. The prefix includes the colon so that
/// `unixexec:`, which starts a program, is refused. Empty entries are
/// skipped, as the libraries skip a trailing `;`, but a value with no
/// entry is refused rather than read as unset: neither library falls back
/// to a default for a set but empty address. libdbus's `dbus_parse_address`
/// (dbus 484f24ba, `dbus/dbus-address.c` L386-389):
/// `if (len == 0) { dbus_set_error (error, DBUS_ERROR_BAD_ADDRESS, "Empty
/// address '%s'", address);`. GLib (8db43bd8, `gio/gdbusaddress.c`) looks
/// for the platform default only when the variable is unset, `ret =
/// g_strdup (g_getenv ("DBUS_SESSION_BUS_ADDRESS")); if (ret == NULL)`
/// (L1350-1352), and then refuses it: `addr_array = g_strsplit (address,
/// ";", 0); if (addr_array[0] == NULL)` ... `"The given address is empty"`
/// (L980-985).
///
/// A leading empty entry (`;unix:path=/x`) is accepted here, yet libdbus
/// fails the whole list on it ("Address does not contain a colon",
/// `dbus-address.c` L419-422), so that bus simply does not connect. A
/// control character (a newline, say) is refused outright: no library
/// accepts it unescaped, so it is never passed on.
fn checked(address: &str) -> Bus {
    if address.chars().any(char::is_control) {
        return Bus::None(BusReason::NotLocal);
    }
    let mut entries = address.split(';').filter(|entry| !entry.is_empty());
    let Some(first) = entries.next() else {
        return Bus::None(BusReason::Empty);
    };
    if std::iter::once(first)
        .chain(entries)
        .all(|entry| entry.starts_with("unix:"))
    {
        Bus::Use(address.to_owned())
    } else {
        Bus::None(BusReason::NotLocal)
    }
}

/// An unset session address is replaced by `unix:path=$XDG_RUNTIME_DIR/bus`
/// when that socket exists (ADR-0010); a set one, even empty, never is.
fn session_bus_for(found: &Found<'_>) -> Bus {
    if found.session_bus.is_some() {
        return bus_for(found.session_bus);
    }
    let Some(dir) = found.runtime_dir else {
        return Bus::None(BusReason::Unset);
    };
    let Some(dir) = dir.to_str().filter(|dir| usable_runtime_dir(dir)) else {
        return Bus::None(BusReason::RuntimeDirUnusable);
    };
    if !found.runtime_bus_exists {
        return Bus::None(BusReason::Unset);
    }
    checked(&format!("unix:path={dir}/bus"))
}

/// The directory is pasted into an address unescaped, so it must be
/// absolute and hold only bytes an address value may carry unescaped.
///
/// XDG Base Directory Specification
/// (<https://specifications.freedesktop.org/basedir-spec/latest/>): "All
/// paths set in these environment variables must be absolute. If an
/// implementation encounters a relative path in any of these variables it
/// should consider the path invalid and ignore it."
///
/// D-Bus Specification, "Server Addresses"
/// (<https://dbus.freedesktop.org/doc/dbus-specification.html>): "The set
/// of optionally-escaped bytes is: `[-0-9A-Za-z_/.\*]`." and "It is an
/// error if a non-optionally-escaped byte is seen unescaped."
///
/// This is stricter than libdbus, whose own set
/// (`_DBUS_ADDRESS_OPTIONALLY_ESCAPED_BYTE`, `dbus-address.c` L89-98 at
/// 484f24ba) also allows `\`; a directory with a backslash is refused.
fn usable_runtime_dir(dir: &str) -> bool {
    dir.starts_with('/')
        && dir
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_/.*".contains(&byte))
}

/// What `org.a11y.Bus` answered when asked for its address. `Debug` prints
/// the variant only.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum A11yAnswer<'a> {
    /// The address it gave.
    Address(&'a str),
    /// It did not answer.
    NoAnswer,
}

impl fmt::Debug for A11yAnswer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Address(_) => "Address(..)",
            Self::NoAnswer => "NoAnswer",
        })
    }
}

/// What Garim does about the accessibility bus. `Debug` prints the variant
/// only.
#[derive(Clone, PartialEq, Eq)]
pub enum A11y {
    /// Pass on `AT_SPI_BUS_ADDRESS=<address>`.
    Use(String),
    /// Both bridges switched off explicitly.
    Off,
}

impl fmt::Debug for A11y {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Use(_) => "Use(..)",
            Self::Off => "Off",
        })
    }
}

/// Decides the accessibility bus from the answer and the session bus
/// decided by [`decide`]. `Off` when there is no session bus, whatever the
/// answer ("no bus: ... no accessibility bridge", ADR-0010). The answer is
/// a D-Bus address too, so it passes the same check as a bus variable:
/// every entry must begin `unix:`, not only the first.
pub fn decide_a11y(answer: A11yAnswer<'_>, session_bus: &Bus) -> A11y {
    match (answer, session_bus) {
        (A11yAnswer::Address(address), Bus::Use(_)) => match checked(address) {
            Bus::Use(address) => A11y::Use(address),
            Bus::None(_) => A11y::Off,
        },
        _ => A11y::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn every_socket(_: u32) -> bool {
        true
    }

    fn no_socket(_: u32) -> bool {
        false
    }

    fn os(value: &str) -> Option<&OsStr> {
        Some(OsStr::new(value))
    }

    /// Nothing set; every X socket exists, the runtime bus does not.
    fn nothing() -> Found<'static> {
        Found {
            display: None,
            wayland_display: None,
            wayland_socket: None,
            session_bus: None,
            system_bus: None,
            starter_bus: None,
            runtime_dir: None,
            x11_socket_exists: &every_socket,
            runtime_bus_exists: false,
        }
    }

    /// Wayland present, so the decision is always `Go`.
    fn on_wayland() -> Found<'static> {
        Found {
            wayland_display: os("wayland-0"),
            ..nothing()
        }
    }

    fn display_of(found: &Found<'_>) -> Display {
        match decide(found) {
            Start::Go { display, .. } => display,
            Start::NoLocalDisplay => panic!("expected Go"),
        }
    }

    fn buses_of(found: &Found<'_>) -> [Bus; 3] {
        match decide(found) {
            Start::Go {
                session_bus,
                system_bus,
                starter_bus,
                ..
            } => [session_bus, system_bus, starter_bus],
            Start::NoLocalDisplay => panic!("expected Go"),
        }
    }

    fn session_of(found: &Found<'_>) -> Bus {
        let [session, _, _] = buses_of(found);
        session
    }

    fn session_from(address: &str) -> Bus {
        session_of(&Found {
            session_bus: os(address),
            ..on_wayland()
        })
    }

    fn use_bus(address: &str) -> Bus {
        Bus::Use(address.to_owned())
    }

    #[test]
    fn a_bus_list_with_a_tcp_entry_is_refused() {
        for address in [
            "tcp:host=localhost,port=1",
            "unix:path=/run/bus;tcp:host=localhost,port=1",
            "unix:path=/run/bus;unix:path=/x;tcp:host=h",
        ] {
            assert_eq!(
                session_from(address),
                Bus::None(BusReason::NotLocal),
                "{address}"
            );
        }
    }

    #[test]
    fn an_entry_not_starting_exactly_unix_is_refused() {
        for address in [
            " unix:path=/x",
            "UNIX:path=/x",
            "unix:path=/x; unix:path=/y",
            "\tunix:path=/x",
        ] {
            assert_eq!(
                session_from(address),
                Bus::None(BusReason::NotLocal),
                "{address:?}"
            );
        }
    }

    #[test]
    fn an_address_with_a_control_character_is_refused() {
        for address in [
            "unix:path=/x\n",
            "unix:path=/x\nunix:path=/y",
            "unix:path=/x\0",
            "unix:path=/x\u{7f}",
        ] {
            assert_eq!(
                session_from(address),
                Bus::None(BusReason::NotLocal),
                "{address:?}"
            );
        }
        assert_eq!(
            decide_a11y(A11yAnswer::Address("unix:path=/x\n"), &a_session_bus()),
            A11y::Off
        );
    }

    #[test]
    fn debug_prints_no_address() {
        let start = decide(&Found {
            display: os(":7.3"),
            session_bus: os("unix:path=/run/user/1000/bus"),
            ..nothing()
        });
        let answer = A11yAnswer::Address("unix:path=/run/user/1000/at-spi");
        let printed = format!(
            "{start:?} {:?} {answer:?}",
            decide_a11y(answer, &a_session_bus())
        );
        assert_eq!(
            printed,
            "Go { display: Local(..), session_bus: Use(..), system_bus: None(Unset), \
             starter_bus: None(Unset) } Use(..) Address(..)"
        );
    }

    #[test]
    fn a_bus_list_with_unixexec_is_refused() {
        for address in [
            "unixexec:path=/bin/sh",
            "unix:path=/x;unixexec:path=/bin/sh",
        ] {
            assert_eq!(
                session_from(address),
                Bus::None(BusReason::NotLocal),
                "{address}"
            );
        }
    }

    #[test]
    fn every_bus_variable_is_checked_and_only_the_session_bus_is_replaced() {
        let found = Found {
            system_bus: os("tcp:host=h"),
            starter_bus: os("unix:path=/run/dbus/system_bus_socket"),
            runtime_dir: os("/run/user/1000"),
            runtime_bus_exists: true,
            ..on_wayland()
        };
        assert_eq!(
            buses_of(&found),
            [
                use_bus("unix:path=/run/user/1000/bus"),
                Bus::None(BusReason::NotLocal),
                use_bus("unix:path=/run/dbus/system_bus_socket"),
            ]
        );
        let unset = buses_of(&Found {
            starter_bus: None,
            system_bus: None,
            ..found
        });
        assert_eq!(unset[1], Bus::None(BusReason::Unset));
        assert_eq!(unset[2], Bus::None(BusReason::Unset));
    }

    #[test]
    fn a_unix_bus_list_is_passed_on_exactly() {
        let address = "unix:path=/run/user/1000/bus,guid=00;unix:abstract=/tmp/x";
        assert_eq!(session_from(address), use_bus(address));
    }

    #[test]
    fn an_unset_session_bus_uses_the_runtime_socket_when_it_exists() {
        let found = Found {
            runtime_dir: os("/run/user/1000"),
            runtime_bus_exists: true,
            ..on_wayland()
        };
        assert_eq!(session_of(&found), use_bus("unix:path=/run/user/1000/bus"));
    }

    #[test]
    fn an_unset_session_bus_without_the_runtime_socket_is_none() {
        let without_socket = Found {
            runtime_dir: os("/run/user/1000"),
            ..on_wayland()
        };
        assert_eq!(session_of(&without_socket), Bus::None(BusReason::Unset));
        let without_dir = Found {
            runtime_bus_exists: true,
            ..on_wayland()
        };
        assert_eq!(session_of(&without_dir), Bus::None(BusReason::Unset));
    }

    #[test]
    fn a_runtime_dir_with_a_byte_outside_the_dbus_set_is_unusable() {
        for dir in [
            "/run/a;b",
            "/run/a;tcp:host=h",
            "/run/a,b",
            "/run/a=b",
            "/run/a%3b",
            "/run/a b",
            "/run/ä",
        ] {
            let found = Found {
                runtime_dir: os(dir),
                runtime_bus_exists: true,
                ..on_wayland()
            };
            assert_eq!(
                session_of(&found),
                Bus::None(BusReason::RuntimeDirUnusable),
                "{dir}"
            );
        }
    }

    #[test]
    fn a_relative_runtime_dir_is_unusable() {
        for dir in ["run/user/1000", "./bus", ""] {
            let found = Found {
                runtime_dir: os(dir),
                runtime_bus_exists: true,
                ..on_wayland()
            };
            assert_eq!(
                session_of(&found),
                Bus::None(BusReason::RuntimeDirUnusable),
                "{dir:?}"
            );
        }
    }

    #[test]
    fn a_set_but_empty_bus_address_is_refused_not_replaced() {
        for address in ["", ";", ";;"] {
            let found = Found {
                session_bus: os(address),
                runtime_dir: os("/run/user/1000"),
                runtime_bus_exists: true,
                ..on_wayland()
            };
            assert_eq!(
                session_of(&found),
                Bus::None(BusReason::Empty),
                "{address:?}"
            );
        }
    }

    #[test]
    fn empty_entries_between_semicolons_are_ignored() {
        for address in [
            "unix:path=/x;",
            ";unix:path=/x",
            "unix:path=/x;;unix:path=/y",
        ] {
            assert_eq!(session_from(address), use_bus(address), "{address}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_value_that_is_not_utf8_is_refused_not_unset() {
        use std::os::unix::ffi::OsStrExt;
        let bad = OsStr::from_bytes(b"unix:path=/\xff");
        let found = Found {
            display: Some(OsStr::from_bytes(b":0\xff")),
            session_bus: Some(bad),
            system_bus: Some(bad),
            runtime_dir: os("/run/user/1000"),
            runtime_bus_exists: true,
            ..on_wayland()
        };
        assert_eq!(
            display_of(&found),
            Display::Withheld(DisplayReason::Malformed)
        );
        let [session, system, _] = buses_of(&found);
        assert_eq!(session, Bus::None(BusReason::NotLocal));
        assert_eq!(system, Bus::None(BusReason::NotLocal));
        let bad_dir = Found {
            session_bus: None,
            runtime_dir: Some(OsStr::from_bytes(b"/run/\xff")),
            ..found
        };
        assert_eq!(
            session_of(&bad_dir),
            Bus::None(BusReason::RuntimeDirUnusable)
        );
    }

    #[test]
    fn a_display_with_a_host_part_is_withheld() {
        for display in [
            "localhost:0",
            "host:0.0",
            "tcp/localhost:0",
            "host/unix:0",
            "[::1]:0",
            "unixfoo:0",
            "",
        ] {
            let found = Found {
                display: os(display),
                ..on_wayland()
            };
            assert_eq!(
                display_of(&found),
                Display::Withheld(DisplayReason::NotLocal),
                "{display:?}"
            );
        }
    }

    #[test]
    fn a_display_with_a_bad_number_is_withheld() {
        for display in [
            ":",
            ":0.",
            ":x",
            "::0",
            ":0x1",
            ":-1",
            ":99999999999",
            ":0.-1",
        ] {
            let found = Found {
                display: os(display),
                ..on_wayland()
            };
            assert_eq!(
                display_of(&found),
                Display::Withheld(DisplayReason::Malformed),
                "{display}"
            );
        }
    }

    #[test]
    fn display_zero_without_its_socket_is_withheld() {
        let found = Found {
            display: os(":0"),
            x11_socket_exists: &no_socket,
            ..on_wayland()
        };
        assert_eq!(
            display_of(&found),
            Display::Withheld(DisplayReason::NoSocket)
        );
    }

    #[test]
    fn display_zero_dot_zero_is_local() {
        let found = Found {
            display: os(":0.0"),
            ..nothing()
        };
        let display = display_of(&found);
        assert_eq!(
            display,
            Display::Local {
                number: 0,
                screen: Some(0)
            }
        );
        assert_eq!(display.value().as_deref(), Some("unix:0.0"));
    }

    #[test]
    fn the_socket_is_asked_for_the_display_number() {
        let only_seven = |n: u32| n == 7;
        let found = Found {
            display: os(":7.1"),
            x11_socket_exists: &only_seven,
            ..nothing()
        };
        assert_eq!(display_of(&found).value().as_deref(), Some("unix:7.1"));
    }

    #[test]
    fn unix_colon_n_is_local_and_passed_on_in_the_unix_form() {
        let found = Found {
            display: os("unix:1"),
            ..nothing()
        };
        assert_eq!(display_of(&found).value().as_deref(), Some("unix:1"));
    }

    #[test]
    fn a_local_display_is_rewritten_to_unix_n() {
        for (given, passed) in [(":0", "unix:0"), (":00", "unix:0"), (":+0", "unix:0")] {
            let found = Found {
                display: os(given),
                ..nothing()
            };
            assert_eq!(
                display_of(&found).value().as_deref(),
                Some(passed),
                "{given}"
            );
        }
    }

    #[test]
    fn a_remote_display_beside_wayland_starts_without_x11() {
        let found = Found {
            display: os("remote.example:10.0"),
            ..on_wayland()
        };
        assert_eq!(
            display_of(&found),
            Display::Withheld(DisplayReason::NotLocal)
        );
    }

    #[test]
    fn no_local_display_and_no_wayland_does_not_start() {
        for display in [None, os("remote.example:10.0"), os(":0")] {
            let found = Found {
                display,
                x11_socket_exists: &no_socket,
                ..nothing()
            };
            assert_eq!(decide(&found), Start::NoLocalDisplay, "{display:?}");
        }
    }

    #[test]
    fn an_empty_wayland_display_counts_as_unset() {
        let found = Found {
            wayland_display: os(""),
            wayland_socket: os(""),
            ..nothing()
        };
        assert_eq!(decide(&found), Start::NoLocalDisplay);
    }

    #[test]
    fn wayland_socket_counts_as_a_wayland_display() {
        let found = Found {
            wayland_socket: os("3"),
            ..nothing()
        };
        assert_eq!(display_of(&found), Display::Withheld(DisplayReason::Unset));
    }

    fn a_session_bus() -> Bus {
        use_bus("unix:path=/run/user/1000/bus")
    }

    #[test]
    fn an_accessibility_bus_answering_unix_is_used() {
        let address = "unix:path=/run/user/1000/at-spi/bus_0,guid=00";
        assert_eq!(
            decide_a11y(A11yAnswer::Address(address), &a_session_bus()),
            A11y::Use(address.to_owned())
        );
    }

    #[test]
    fn an_accessibility_bus_answering_tcp_is_off() {
        for address in ["tcp:host=localhost,port=1", "unix:path=/x;tcp:host=h", ""] {
            assert_eq!(
                decide_a11y(A11yAnswer::Address(address), &a_session_bus()),
                A11y::Off,
                "{address:?}"
            );
        }
    }

    #[test]
    fn an_accessibility_bus_that_does_not_answer_is_off() {
        assert_eq!(
            decide_a11y(A11yAnswer::NoAnswer, &a_session_bus()),
            A11y::Off
        );
    }

    #[test]
    fn accessibility_is_off_without_a_session_bus() {
        for reason in [
            BusReason::Unset,
            BusReason::Empty,
            BusReason::NotLocal,
            BusReason::RuntimeDirUnusable,
        ] {
            assert_eq!(
                decide_a11y(A11yAnswer::Address("unix:path=/x"), &Bus::None(reason)),
                A11y::Off
            );
        }
    }

    fn display_text() -> impl Strategy<Value = String> {
        let prefix = prop::sample::select(vec![
            "",
            ":",
            "unix:",
            "tcp/",
            "localhost:",
            "host/unix:",
            "::",
            "[::1]:",
        ]);
        let number =
            prop::sample::select(vec!["0", "00", "+0", "", "0x1", "99999999999", "-1", "7"]);
        let screen = prop::sample::select(vec!["", ".", ".0", ".1", ".x", ".+2"]);
        (prefix, number, screen).prop_map(|(p, n, s)| format!("{p}{n}{s}"))
    }

    fn bus_text() -> impl Strategy<Value = String> {
        let entry = prop::sample::select(vec![
            "unix:path=/x",
            "unix:",
            " unix:path=/x",
            "UNIX:path=/x",
            "unixexec:path=/x",
            "autolaunch:",
            "nonce-tcp:",
            "tcp:",
            "",
        ]);
        prop::collection::vec(entry, 0..4).prop_map(|entries| entries.join(";"))
    }

    fn runtime_dir_text() -> impl Strategy<Value = String> {
        let part = prop::sample::select(vec![
            "/", "run", "user", "1000", ";", ",", "=", "%", " ", ".", "-_*", "tcp:",
        ]);
        prop::collection::vec(part, 0..6).prop_map(|parts| parts.concat())
    }

    fn every_entry_is_unix(address: &str) -> bool {
        address
            .split(';')
            .filter(|entry| !entry.is_empty())
            .all(|entry| entry.starts_with("unix:"))
    }

    proptest! {
        #[test]
        fn a_go_never_carries_an_entry_not_starting_unix(
            display in prop::option::of(display_text()),
            session in prop::option::of(bus_text()),
            system in prop::option::of(bus_text()),
            starter in prop::option::of(bus_text()),
            runtime_dir in prop::option::of(runtime_dir_text()),
            runtime_bus_exists in any::<bool>(),
            wayland in any::<bool>(),
            answer in prop::option::of(bus_text()),
        ) {
            let found = Found {
                display: display.as_deref().map(OsStr::new),
                wayland_display: wayland.then(|| OsStr::new("wayland-0")),
                wayland_socket: None,
                session_bus: session.as_deref().map(OsStr::new),
                system_bus: system.as_deref().map(OsStr::new),
                starter_bus: starter.as_deref().map(OsStr::new),
                runtime_dir: runtime_dir.as_deref().map(OsStr::new),
                x11_socket_exists: &every_socket,
                runtime_bus_exists,
            };
            if let Start::Go { display, session_bus, system_bus, starter_bus } = decide(&found) {
                if let Some(value) = display.value() {
                    prop_assert!(value.starts_with("unix:"));
                }
                for bus in [&session_bus, &system_bus, &starter_bus] {
                    if let Bus::Use(address) = bus {
                        prop_assert!(!address.split(';').all(str::is_empty));
                        prop_assert!(every_entry_is_unix(address));
                    }
                }
                let answer = answer.as_deref().map_or(A11yAnswer::NoAnswer, A11yAnswer::Address);
                if let A11y::Use(address) = decide_a11y(answer, &session_bus) {
                    prop_assert!(every_entry_is_unix(&address));
                }
            } else {
                prop_assert!(!wayland);
            }
        }

        #[test]
        fn a_runtime_bus_is_built_only_from_an_absolute_unescaped_dir(
            dir in runtime_dir_text(),
        ) {
            let found = Found {
                runtime_dir: Some(OsStr::new(&dir)),
                runtime_bus_exists: true,
                ..on_wayland()
            };
            if let Bus::Use(address) = session_of(&found) {
                prop_assert_eq!(address, format!("unix:path={dir}/bus"));
                prop_assert!(dir.starts_with('/'));
                prop_assert!(dir.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_/.*".contains(&b)));
            }
        }

        #[test]
        fn a_local_display_round_trips_through_the_unix_form(display in display_text()) {
            let found = Found { display: Some(OsStr::new(&display)), ..on_wayland() };
            let first = display_of(&found);
            if let Some(value) = first.value() {
                let again = Found { display: Some(OsStr::new(&value)), ..on_wayland() };
                prop_assert_eq!(display_of(&again), first);
            }
        }
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! ADR-0010's start-up decisions on Linux: which X display, which D-Bus
//! buses and which accessibility bus Garim lets its libraries see, so that
//! no display or bus that is not a local Unix socket is used.
//!
//! Pure: what the process was started with and what exists on disk come in
//! as parameters. Nothing here reads the environment, touches the file
//! system or logs; an address names a local path, so the caller logs only
//! the decision's kind, never a value. [`written`] turns the decisions into
//! the environment the program is started again with, and [`is_settled`]
//! checks that a process holds exactly that environment; starting the
//! program again is `crate::platform`'s job. The module is compiled and
//! tested on every system; that is why the items for the written
//! environment are `pub` although their only caller is Linux-only.

use std::ffi::{OsStr, OsString};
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
    /// A local display whose socket exists.
    ///
    /// This is a decision, not the text to pass on: the task that applies
    /// it chooses that text. ADR-0010 names `unix:N`, but libxcb 1.16 and
    /// later read a value starting `unix:` as a socket path (libxcb commit
    /// 09525553, "DISPLAY starting with / or unix: is always a socket
    /// path"; xcb issue 73, open), so `unix:0` fails there. `unix:N` is
    /// still accepted as an input, as ADR-0010 lists it and older libxcb
    /// understood it.
    Local {
        /// The display number `N`.
        number: u32,
        /// The screen `S`, when the value named one.
        screen: Option<u32>,
    },
    /// `DISPLAY` is withheld from the toolkit.
    Withheld(DisplayReason),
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
    /// The value names a host or a transport: not `:N`, `unix:N` or
    /// `unix/:N`.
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
        /// Whether a Wayland display is present (`WAYLAND_DISPLAY` or
        /// `WAYLAND_SOCKET` set and not empty).
        wayland: bool,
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
        wayland,
    }
}

/// Local only as `unix/:N`, `unix:N` or `:N`, each with an optional `.S`,
/// and only when the socket exists (ADR-0010; the same parse as Flatpak's
/// `flatpak-run-x11.c`). `unix/:N` is the form [`written`] passes on, so a
/// process started with it must read it as local. `u32`'s parser accepts a
/// leading `+`, so `:+0` is decided as display 0: the same display,
/// harmless.
fn display_for(value: Option<&OsStr>, socket_exists: &dyn Fn(u32) -> bool) -> Display {
    let Some(value) = value else {
        return Display::Withheld(DisplayReason::Unset);
    };
    let Some(value) = value.to_str() else {
        return Display::Withheld(DisplayReason::Malformed);
    };
    let Some(rest) = value
        .strip_prefix("unix/:")
        .or_else(|| value.strip_prefix("unix:"))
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
/// entry is refused (`Empty`) and, for the session bus, not replaced.
///
/// The libraries disagree on a set but empty value. libdbus reads it as
/// unset and looks the address up itself (`$XDG_RUNTIME_DIR/bus`, then
/// autolaunch): `get_from_env` has `if (s == NULL || *s == '\0') return
/// TRUE; /* successfully didn't use the env var */` (dbus 484f24ba,
/// `dbus/dbus-bus.c` L131-133; the session lookup follows at L150-166).
/// GLib reads only an absent variable as unset, `ret = g_strdup (g_getenv
/// ("DBUS_SESSION_BUS_ADDRESS")); if (ret == NULL)` (8db43bd8,
/// `gio/gdbusaddress.c` L1350-1352), and fails an empty one with "The
/// given address is empty" (L980-985); zbus 5.19 fails it too ("Invalid
/// address"). Garim refuses it, so whoever applies the decision must never
/// pass an empty value on: libdbus would start its own lookup.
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
/// every entry must begin `unix:`, not only the first. An answer longer
/// than 4096 bytes is `Off` (`A11Y_ADDRESS_MAX`).
pub fn decide_a11y(answer: A11yAnswer<'_>, session_bus: &Bus) -> A11y {
    match (answer, session_bus) {
        (A11yAnswer::Address(address), Bus::Use(_)) if address.len() > A11Y_ADDRESS_MAX => {
            A11y::Off
        }
        (A11yAnswer::Address(address), Bus::Use(_)) => match checked(address) {
            Bus::Use(address) => A11y::Use(address),
            Bus::None(_) => A11y::Off,
        },
        _ => A11y::Off,
    }
}

/// The longest accessibility address passed on, in bytes. The answer comes
/// from another process and is written into the environment of the
/// program started again. On Linux one argument or environment string may
/// be at most `MAX_ARG_STRLEN`, 32 pages (131072 bytes with 4 KiB pages,
/// `include/uapi/linux/binfmts.h`); beyond it `execve` fails with `E2BIG`,
/// so an oversized answer would stop every start. A Unix socket path is at
/// most 108 bytes (`sun_path`, unix(7)), and the rest of a real address is
/// keys such as `guid=`. 4096 is far above any real address and far below
/// that limit: a sanity bound, not a tuned number.
const A11Y_ADDRESS_MAX: usize = 4096;

/// Every variable [`found`], [`is_settled`] and [`written`] read or write.
/// A caller that copies the environment for [`Seen`] copies these; a name
/// missing here would read as unset.
pub const VARIABLES: [&str; 13] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "DBUS_SESSION_BUS_ADDRESS",
    "DBUS_SYSTEM_BUS_ADDRESS",
    "DBUS_STARTER_ADDRESS",
    "XDG_RUNTIME_DIR",
    "AT_SPI_BUS_ADDRESS",
    "NO_AT_BRIDGE",
    "GDK_BACKEND",
    "BROADWAY_DISPLAY",
    "IBUS_ADDRESS",
    "IBUS_ADDRESS_FILE",
];

/// "No bus" and "no accessibility bus", written as a well-formed address
/// whose transport no library knows. libdbus, GDBus and zbus each fail it
/// ("Unknown address type", "Unknown or unsupported transport",
/// "unsupported transport") without looking an address up themselves, as
/// they do for an unset (and libdbus for an empty) variable. Chromium
/// writes the same value for the same reason (`content/app/content_main.cc`
/// at a8bc004b, "Auto-launch is dangerous").
const DISABLED: &str = "disabled:";

/// One variable of the environment the program is started again with.
/// `Debug` prints the kind and the name only: a value may be an address.
#[derive(Clone, PartialEq, Eq)]
pub enum Change {
    /// Set the variable to this value, never empty.
    Set(&'static str, OsString),
    /// Remove the variable.
    Remove(&'static str),
}

impl Change {
    /// The variable's name.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Set(name, _) | Self::Remove(name) => name,
        }
    }
}

impl fmt::Debug for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Set(name, _) => write!(f, "Set({name})"),
            Self::Remove(name) => write!(f, "Remove({name})"),
        }
    }
}

/// The governed variables as they must stand for `start` and `a11y`.
/// `gdk_backend` is the inherited `GDK_BACKEND`.
///
/// `DISPLAY` is `unix/:N[.S]` for a local display, which libxcb and x11rb
/// open over the socket only (ADR-0010's amendment), and is removed when
/// withheld. A session bus that is not used is `disabled:`; a system or
/// starter bus is named only when it was set, since unset they follow the
/// session value or a fixed local path. Accessibility off writes
/// `AT_SPI_BUS_ADDRESS=disabled:` and `NO_AT_BRIDGE=1`: GTK's bridge
/// otherwise finds the bus through the X root window, and at-spi2-core's
/// `atk-adaptor/bridge.c` stops on `NO_AT_BRIDGE=1` alone. The toolkit's
/// rows (`GDK_BACKEND`, broadway, IBus) are explained on `toolkit_changes`.
///
/// `None` for [`Start::NoLocalDisplay`], and for a `Go` with neither a
/// local display nor Wayland, which [`decide`] never returns. Never writes
/// an empty value.
pub fn written(start: &Start, a11y: &A11y, gdk_backend: Option<&OsStr>) -> Option<Vec<Change>> {
    let Start::Go {
        display,
        session_bus,
        system_bus,
        starter_bus,
        wayland,
    } = start
    else {
        return None;
    };
    let x11 = matches!(display, Display::Local { .. });
    if !x11 && !wayland {
        return None;
    }
    let mut changes = vec![
        display_change(display),
        Change::Set("DBUS_SESSION_BUS_ADDRESS", bus_value(session_bus)),
    ];
    for (name, bus) in [
        ("DBUS_SYSTEM_BUS_ADDRESS", system_bus),
        ("DBUS_STARTER_ADDRESS", starter_bus),
    ] {
        if *bus != Bus::None(BusReason::Unset) {
            changes.push(Change::Set(name, bus_value(bus)));
        }
    }
    changes.extend(a11y_changes(a11y));
    changes.extend(toolkit_changes(gdk_backend_value(
        gdk_backend,
        *wayland,
        x11,
    )));
    Some(changes)
}

fn a11y_changes(a11y: &A11y) -> Vec<Change> {
    match a11y {
        A11y::Use(address) => vec![Change::Set("AT_SPI_BUS_ADDRESS", address.into())],
        A11y::Off => vec![
            Change::Set("AT_SPI_BUS_ADDRESS", DISABLED.into()),
            Change::Set("NO_AT_BRIDGE", "1".into()),
        ],
    }
}

/// The four rows written on every start, with `gdk_backend` already
/// filtered (`gdk_backend_value`).
///
/// Broadway: GDK tries its broadway backend by itself, last, when
/// `GDK_BACKEND` is unset or `*` (`gdk/gdkdisplaymanager.c` L259-276,
/// L427-466 at GTK 3.24.52). With `BROADWAY_DISPLAY=:tcp...` its client
/// connects to 127.0.0.1:9090+N, otherwise to a local socket of
/// `broadwayd` (`gdk/broadway/gdkbroadway-server.c` L108-152), which
/// serves the user interface over HTTP on every interface by default
/// (`gdk/broadway/broadway-server.c` L1313). So `GDK_BACKEND` names only
/// the displays kept and `BROADWAY_DISPLAY` is removed.
///
/// IBus (1.5.31): with `IBUS_ADDRESS` set, `ibus_get_address` reads no
/// file (`src/ibusshare.c` L207-209); unset, it reads the address from
/// `$IBUS_ADDRESS_FILE` or `~/.config/ibus/bus/<machine-id>-<host>-<display>`
/// (`ibus_get_socket_path`). Either way the address goes to
/// `g_dbus_connection_new_for_address` unchecked, and a failed connect is
/// an error with no other attempt (`src/ibusbus.c` L498, L544-551). So
/// `IBUS_ADDRESS=disabled:` switches IBus's client off. `IBUS_ADDRESS_FILE`
/// is removed because IBus creates the file's directory and places a file
/// monitor on it even when the address is set (L592-596, L708).
/// Precedents differ: Firejail copies the `IBUS_*` values into its sandbox
/// unchecked (`src/firejail/env.c` L54-108 at bbafd1d3); Flatpak's list of
/// variables it exports or clears has no `IBUS_*` entry
/// (`common/flatpak-run.c` L538-597 at 1.16.0), and inside a sandbox
/// IBus's client then uses the portal over the session bus
/// (`src/ibusbus.c` L508-527). Neither refuses a non-local
/// address; refusing it is Garim's addition, as ADR-0010 refuses a remote
/// display. Reading the file and checking its address is not done because
/// nothing in Garim's process uses IBus today: there is no GTK text entry,
/// and typing in the window goes through winit over the display
/// connection.
fn toolkit_changes(gdk_backend: String) -> [Change; 4] {
    [
        Change::Set("GDK_BACKEND", gdk_backend.into()),
        Change::Remove("BROADWAY_DISPLAY"),
        Change::Set("IBUS_ADDRESS", DISABLED.into()),
        Change::Remove("IBUS_ADDRESS_FILE"),
    ]
}

fn display_change(display: &Display) -> Change {
    match display {
        Display::Local {
            number,
            screen: Some(screen),
        } => Change::Set("DISPLAY", format!("unix/:{number}.{screen}").into()),
        Display::Local {
            number,
            screen: None,
        } => Change::Set("DISPLAY", format!("unix/:{number}").into()),
        Display::Withheld(_) => Change::Remove("DISPLAY"),
    }
}

/// A `Use` address is never empty: [`checked`] refuses a value with no
/// entry.
fn bus_value(bus: &Bus) -> OsString {
    match bus {
        Bus::Use(address) => address.into(),
        Bus::None(_) => DISABLED.into(),
    }
}

/// The inherited `GDK_BACKEND`, keeping in the user's order and once each
/// the entries that are exactly `wayland` (with a Wayland display) or
/// exactly `x11` (with a local X display). GDK splits the value on `,` and
/// compares each entry exactly (`g_strsplit`, `g_str_equal`,
/// `gdk/gdkdisplaymanager.c` L443, L459 at 3.24.52), so no trimming and no
/// case folding here either. Chromium likewise lets GDK honour the user's
/// list inside the backends it allows (`gdk_set_allowed_backends`,
/// `ui/gtk/x/gtk_ui_platform_x11.cc` L25 at a8bc004b). Where nothing is
/// left, GDK's own default order among the kept displays
/// (`gdkdisplaymanager.c` L259-276), so a stray value cannot leave GDK
/// with no backend. Empty only when neither display is kept.
///
/// Flatpak is the precedent that disagrees: it clears `GDK_BACKEND`
/// (`common/flatpak-run.c` L588 at 1.16.0), which leaves GDK its own
/// fallback order, broadway included; Garim writes the filtered value
/// instead.
fn gdk_backend_value(inherited: Option<&OsStr>, wayland: bool, x11: bool) -> String {
    let allowed = |entry: &str| (wayland && entry == "wayland") || (x11 && entry == "x11");
    let mut kept: Vec<&str> = Vec::new();
    for entry in inherited.and_then(OsStr::to_str).unwrap_or("").split(',') {
        if allowed(entry) && !kept.contains(&entry) {
            kept.push(entry);
        }
    }
    if kept.is_empty() {
        kept = [wayland.then_some("wayland"), x11.then_some("x11")]
            .into_iter()
            .flatten()
            .collect();
    }
    kept.join(",")
}

/// Where [`decide`]'s inputs come from: a lookup of variables by name and
/// the two facts on disk. Values are borrowed from the caller's copy of
/// the environment.
pub struct Seen<'e> {
    /// The value of a variable, `None` when unset.
    pub var: &'e dyn Fn(&str) -> Option<&'e OsStr>,
    /// Whether `/tmp/.X11-unix/X<n>` exists.
    pub x11_socket_exists: &'e dyn Fn(u32) -> bool,
    /// Whether `<dir>/bus` exists, asked with `XDG_RUNTIME_DIR`'s value.
    pub runtime_bus_exists: &'e dyn Fn(&OsStr) -> bool,
}

/// [`Found`] built from `seen`: the one way both the deciding and the
/// checking process read the environment, so the decision and the check
/// cannot use two sources. Asks `runtime_bus_exists` only when
/// `XDG_RUNTIME_DIR` is set.
pub fn found<'e>(seen: &Seen<'e>) -> Found<'e> {
    let var = seen.var;
    let runtime_dir = var("XDG_RUNTIME_DIR");
    Found {
        display: var("DISPLAY"),
        wayland_display: var("WAYLAND_DISPLAY"),
        wayland_socket: var("WAYLAND_SOCKET"),
        session_bus: var("DBUS_SESSION_BUS_ADDRESS"),
        system_bus: var("DBUS_SYSTEM_BUS_ADDRESS"),
        starter_bus: var("DBUS_STARTER_ADDRESS"),
        runtime_dir,
        x11_socket_exists: seen.x11_socket_exists,
        runtime_bus_exists: runtime_dir.is_some_and(|dir| (seen.runtime_bus_exists)(dir)),
    }
}

/// Whether the environment in `seen` is exactly what [`written`] produces
/// for it: [`decide`] gives `Go`; the accessibility decision is taken with
/// `AT_SPI_BUS_ADDRESS` as the answer (unset, empty or not UTF-8: no
/// answer); and every [`Change`] already holds byte for byte (`Set`:
/// present and equal; `Remove`: absent). `false` for
/// [`Start::NoLocalDisplay`].
///
/// A process started with the written environment passes, unless the
/// world changed in between (an X socket gone); then it fails, and the
/// caller does not go on.
pub fn is_settled(seen: &Seen<'_>) -> bool {
    let var = seen.var;
    let start = decide(&found(seen));
    let Start::Go { session_bus, .. } = &start else {
        return false;
    };
    let answer = var("AT_SPI_BUS_ADDRESS")
        .and_then(OsStr::to_str)
        .filter(|address| !address.is_empty())
        .map_or(A11yAnswer::NoAnswer, A11yAnswer::Address);
    let a11y = decide_a11y(answer, session_bus);
    let Some(changes) = written(&start, &a11y, var("GDK_BACKEND")) else {
        return false;
    };
    changes.iter().all(|change| match change {
        Change::Set(name, value) => var(name) == Some(value.as_os_str()),
        Change::Remove(name) => var(name).is_none(),
    })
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
             starter_bus: None(Unset), wayland: false } Use(..) Address(..)"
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
    }

    #[test]
    fn the_socket_is_asked_for_the_display_number() {
        let only_seven = |n: u32| n == 7;
        let found = Found {
            display: os(":7.1"),
            x11_socket_exists: &only_seven,
            ..nothing()
        };
        assert_eq!(
            display_of(&found),
            Display::Local {
                number: 7,
                screen: Some(1)
            }
        );
    }

    #[test]
    fn unix_colon_n_is_accepted_as_local() {
        let found = Found {
            display: os("unix:1"),
            ..nothing()
        };
        assert_eq!(
            display_of(&found),
            Display::Local {
                number: 1,
                screen: None
            }
        );
    }

    #[test]
    fn every_local_form_of_display_zero_decides_display_zero() {
        for given in [":0", ":00", ":+0", "unix:0"] {
            let found = Found {
                display: os(given),
                ..nothing()
            };
            assert_eq!(
                display_of(&found),
                Display::Local {
                    number: 0,
                    screen: None
                },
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
            "unix/:",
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
            let given = display.clone().unwrap_or_default();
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
            if let Start::Go { display, session_bus, system_bus, starter_bus, wayland: _ } = decide(&found) {
                if let Display::Local { .. } = display {
                    prop_assert!(
                        given.starts_with(':') || given.starts_with("unix:") || given.starts_with("unix/:")
                    );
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
    }

    // ---- The written environment and the settled check. ----

    use std::cell::RefCell;
    use std::ffi::OsString;

    /// Variables by name, as a process would hold them.
    #[derive(Clone, Debug, Default)]
    struct Env(Vec<(&'static str, OsString)>);

    impl Env {
        fn with(mut self, name: &'static str, value: impl Into<OsString>) -> Env {
            self.0.retain(|(n, _)| *n != name);
            self.0.push((name, value.into()));
            self
        }

        fn without(mut self, name: &str) -> Env {
            self.0.retain(|(n, _)| *n != name);
            self
        }

        fn get(&self, name: &str) -> Option<&OsStr> {
            self.0
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, value)| value.as_os_str())
        }

        fn applied(mut self, changes: &[Change]) -> Env {
            for change in changes {
                self = match change {
                    Change::Set(name, value) => self.with(name, value.clone()),
                    Change::Remove(name) => self.without(name),
                };
            }
            self
        }
    }

    /// Runs `body` with a `Seen` over `env`; `sockets` answers for every X
    /// socket and `runtime_bus` for `<dir>/bus`.
    fn with_seen<R>(
        env: &Env,
        sockets: bool,
        runtime_bus: bool,
        body: impl FnOnce(&Seen<'_>) -> R,
    ) -> R {
        let var = |name: &str| env.get(name);
        let x11 = move |_: u32| sockets;
        let bus = move |_: &OsStr| runtime_bus;
        body(&Seen {
            var: &var,
            x11_socket_exists: &x11,
            runtime_bus_exists: &bus,
        })
    }

    fn settled(env: &Env, sockets: bool, runtime_bus: bool) -> bool {
        with_seen(env, sockets, runtime_bus, is_settled)
    }

    /// `decide`, then `decide_a11y` with `answer`, then `written`.
    fn carried(
        found: &Found<'_>,
        answer: A11yAnswer<'_>,
        gdk: Option<&OsStr>,
    ) -> Option<Vec<Change>> {
        let start = decide(found);
        let a11y = match &start {
            Start::Go { session_bus, .. } => decide_a11y(answer, session_bus),
            Start::NoLocalDisplay => A11y::Off,
        };
        written(&start, &a11y, gdk)
    }

    /// What `changes` does to `name`: `Some(Some(value))` sets it,
    /// `Some(None)` removes it, `None` leaves it alone.
    fn change_of(changes: &[Change], name: &str) -> Option<Option<String>> {
        let found: Vec<_> = changes.iter().filter(|c| c.name() == name).collect();
        assert!(found.len() <= 1, "{name} named twice: {changes:?}");
        found.first().map(|change| match change {
            Change::Set(_, value) => Some(value.to_str().unwrap().to_owned()),
            Change::Remove(_) => None,
        })
    }

    fn set(value: &str) -> Option<Option<String>> {
        Some(Some(value.to_owned()))
    }

    const REMOVED: Option<Option<String>> = Some(None);

    fn go(display: Display, session_bus: Bus, wayland: bool) -> Start {
        Start::Go {
            display,
            session_bus,
            system_bus: Bus::None(BusReason::Unset),
            starter_bus: Bus::None(BusReason::Unset),
            wayland,
        }
    }

    fn local(number: u32, screen: Option<u32>) -> Display {
        Display::Local { number, screen }
    }

    fn written_for(display: Display, session_bus: Bus, a11y: A11y) -> Vec<Change> {
        written(&go(display, session_bus, true), &a11y, None).unwrap()
    }

    fn gdk_for(inherited: Option<&OsStr>, display: Display, wayland: bool) -> String {
        let changes = written(
            &go(display, a_session_bus(), wayland),
            &A11y::Off,
            inherited,
        )
        .unwrap();
        change_of(&changes, "GDK_BACKEND").unwrap().unwrap()
    }

    #[test]
    fn unix_slash_colon_n_is_read_as_local() {
        for (given, expected) in [
            ("unix/:0", local(0, None)),
            ("unix/:7.1", local(7, Some(1))),
        ] {
            let found = Found {
                display: os(given),
                ..nothing()
            };
            assert_eq!(display_of(&found), expected, "{given}");
        }
        for given in ["unix/", "unix/host:0", "unix//:0", "unix/tcp/:0", "UNIX/:0"] {
            let found = Found {
                display: os(given),
                ..on_wayland()
            };
            assert_eq!(
                display_of(&found),
                Display::Withheld(DisplayReason::NotLocal),
                "{given}"
            );
        }
        for given in ["unix/:", "unix/::0"] {
            let found = Found {
                display: os(given),
                ..on_wayland()
            };
            assert_eq!(
                display_of(&found),
                Display::Withheld(DisplayReason::Malformed),
                "{given}"
            );
        }
    }

    #[test]
    fn a_local_display_is_written_as_unix_slash_colon_n() {
        for (given, expected) in [
            (":0.0", "unix/:0.0"),
            ("unix:1", "unix/:1"),
            (":+0", "unix/:0"),
        ] {
            let found = Found {
                display: os(given),
                ..nothing()
            };
            let changes = carried(&found, A11yAnswer::NoAnswer, None).unwrap();
            assert_eq!(change_of(&changes, "DISPLAY"), set(expected), "{given}");
        }
    }

    #[test]
    fn a_withheld_display_is_removed() {
        let changes = written_for(
            Display::Withheld(DisplayReason::NotLocal),
            a_session_bus(),
            A11y::Off,
        );
        assert_eq!(change_of(&changes, "DISPLAY"), REMOVED);
    }

    #[test]
    fn no_session_bus_is_written_as_disabled() {
        for reason in [
            BusReason::Unset,
            BusReason::Empty,
            BusReason::NotLocal,
            BusReason::RuntimeDirUnusable,
        ] {
            let changes = written_for(local(0, None), Bus::None(reason), A11y::Off);
            assert_eq!(
                change_of(&changes, "DBUS_SESSION_BUS_ADDRESS"),
                set("disabled:"),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn a_session_bus_is_written_as_given() {
        let changes = written_for(local(0, None), a_session_bus(), A11y::Off);
        assert_eq!(
            change_of(&changes, "DBUS_SESSION_BUS_ADDRESS"),
            set("unix:path=/run/user/1000/bus")
        );
    }

    #[test]
    fn an_unset_system_or_starter_bus_is_not_named() {
        let changes = written_for(local(0, None), a_session_bus(), A11y::Off);
        assert_eq!(change_of(&changes, "DBUS_SYSTEM_BUS_ADDRESS"), None);
        assert_eq!(change_of(&changes, "DBUS_STARTER_ADDRESS"), None);
    }

    #[test]
    fn a_refused_system_or_starter_bus_is_written_as_disabled() {
        for reason in [BusReason::Empty, BusReason::NotLocal] {
            let start = Start::Go {
                display: local(0, None),
                session_bus: a_session_bus(),
                system_bus: Bus::None(reason),
                starter_bus: Bus::None(reason),
                wayland: false,
            };
            let changes = written(&start, &A11y::Off, None).unwrap();
            assert_eq!(
                change_of(&changes, "DBUS_SYSTEM_BUS_ADDRESS"),
                set("disabled:")
            );
            assert_eq!(
                change_of(&changes, "DBUS_STARTER_ADDRESS"),
                set("disabled:")
            );
        }
        let start = Start::Go {
            display: local(0, None),
            session_bus: a_session_bus(),
            system_bus: use_bus("unix:path=/run/dbus/system_bus_socket"),
            starter_bus: use_bus("unix:path=/s"),
            wayland: false,
        };
        let changes = written(&start, &A11y::Off, None).unwrap();
        assert_eq!(
            change_of(&changes, "DBUS_SYSTEM_BUS_ADDRESS"),
            set("unix:path=/run/dbus/system_bus_socket")
        );
        assert_eq!(
            change_of(&changes, "DBUS_STARTER_ADDRESS"),
            set("unix:path=/s")
        );
    }

    #[test]
    fn accessibility_off_writes_both_switches() {
        let changes = written_for(local(0, None), a_session_bus(), A11y::Off);
        assert_eq!(change_of(&changes, "AT_SPI_BUS_ADDRESS"), set("disabled:"));
        assert_eq!(change_of(&changes, "NO_AT_BRIDGE"), set("1"));
    }

    #[test]
    fn accessibility_on_writes_the_address_and_does_not_name_no_at_bridge() {
        let a11y = A11y::Use("unix:path=/run/user/1000/at-spi/bus".to_owned());
        let changes = written_for(local(0, None), a_session_bus(), a11y);
        assert_eq!(
            change_of(&changes, "AT_SPI_BUS_ADDRESS"),
            set("unix:path=/run/user/1000/at-spi/bus")
        );
        assert_eq!(change_of(&changes, "NO_AT_BRIDGE"), None);
    }

    #[test]
    fn broadway_display_is_removed() {
        let changes = written_for(local(0, None), a_session_bus(), A11y::Off);
        assert_eq!(change_of(&changes, "BROADWAY_DISPLAY"), REMOVED);
    }

    #[test]
    fn ibus_address_is_written_as_disabled() {
        let changes = written_for(local(0, None), a_session_bus(), A11y::Off);
        assert_eq!(change_of(&changes, "IBUS_ADDRESS"), set("disabled:"));
    }

    #[test]
    fn the_ibus_address_file_is_removed() {
        let changes = written_for(local(0, None), a_session_bus(), A11y::Off);
        assert_eq!(change_of(&changes, "IBUS_ADDRESS_FILE"), REMOVED);
    }

    #[test]
    fn gdk_backend_keeps_the_users_choice_among_the_displays_kept() {
        let withheld = || Display::Withheld(DisplayReason::NotLocal);
        for (given, display, wayland, expected) in [
            ("x11", local(0, None), true, "x11"),
            ("x11,wayland", local(0, None), true, "x11,wayland"),
            ("wayland,x11,wayland", local(0, None), true, "wayland,x11"),
            ("broadway,x11", local(0, None), true, "x11"),
            ("x11", withheld(), true, "wayland"),
        ] {
            assert_eq!(gdk_for(os(given), display, wayland), expected, "{given}");
        }
    }

    #[test]
    fn gdk_backend_falls_back_to_the_default() {
        for given in [None, os(""), os("*"), os("help"), os("broadway")] {
            assert_eq!(
                gdk_for(given, local(0, None), true),
                "wayland,x11",
                "{given:?}"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let bad = Some(OsStr::from_bytes(b"x11\xff"));
            assert_eq!(gdk_for(bad, local(0, None), true), "wayland,x11");
        }
        let withheld = Display::Withheld(DisplayReason::Unset);
        assert_eq!(gdk_for(None, withheld, true), "wayland");
        assert_eq!(gdk_for(None, local(0, None), false), "x11");
    }

    #[test]
    fn gdk_backend_keeps_entries_only_by_exact_name() {
        // `X11` alone falls back to the default, which is `x11` here, so
        // `X11,wayland` beside both displays is what tells an exact match
        // from a case-folded one.
        for (given, wayland, expected) in [
            ("X11", false, "x11"),
            ("X11,wayland", true, "wayland"),
            ("wayland, x11", true, "wayland"),
            ("x11,,wayland", true, "x11,wayland"),
            ("wayland,*", true, "wayland"),
        ] {
            assert_eq!(
                gdk_for(os(given), local(0, None), wayland),
                expected,
                "{given}"
            );
        }
    }

    #[test]
    fn an_empty_wayland_display_is_no_wayland_for_gdk() {
        let found = Found {
            display: os(":0"),
            wayland_display: os(""),
            ..nothing()
        };
        let changes = carried(&found, A11yAnswer::NoAnswer, os("wayland,x11")).unwrap();
        assert_eq!(change_of(&changes, "GDK_BACKEND"), set("x11"));
    }

    #[test]
    fn wayland_socket_alone_is_wayland_for_gdk() {
        let found = Found {
            wayland_socket: os("3"),
            ..nothing()
        };
        let changes = carried(&found, A11yAnswer::NoAnswer, None).unwrap();
        assert_eq!(change_of(&changes, "GDK_BACKEND"), set("wayland"));
        assert_eq!(change_of(&changes, "DISPLAY"), REMOVED);
    }

    // ADR-0010's cases, each from what the process found to what it writes.

    #[test]
    fn adr_case_a_local_display_is_passed_on_as_unix_slash() {
        let found = Found {
            display: os(":0.0"),
            ..nothing()
        };
        let changes = carried(&found, A11yAnswer::NoAnswer, None).unwrap();
        assert_eq!(change_of(&changes, "DISPLAY"), set("unix/:0.0"));
    }

    #[test]
    fn adr_case_a_display_without_its_socket_beside_wayland_is_removed() {
        let found = Found {
            display: os(":0"),
            x11_socket_exists: &no_socket,
            ..on_wayland()
        };
        let changes = carried(&found, A11yAnswer::NoAnswer, None).unwrap();
        assert_eq!(change_of(&changes, "DISPLAY"), REMOVED);
    }

    #[test]
    fn adr_case_a_remote_display_beside_wayland_is_removed() {
        let found = Found {
            display: os("remote.example:10.0"),
            ..on_wayland()
        };
        let changes = carried(&found, A11yAnswer::NoAnswer, None).unwrap();
        assert_eq!(change_of(&changes, "DISPLAY"), REMOVED);
    }

    #[test]
    fn adr_case_no_local_display_and_no_wayland_writes_nothing() {
        let found = Found {
            display: os("remote.example:10.0"),
            ..nothing()
        };
        assert_eq!(carried(&found, A11yAnswer::NoAnswer, None), None);
    }

    #[test]
    fn adr_case_a_bus_with_a_tcp_entry_is_written_as_disabled() {
        let found = Found {
            session_bus: os("unix:path=/x;tcp:host=h"),
            system_bus: os("tcp:host=h"),
            ..on_wayland()
        };
        let changes = carried(&found, A11yAnswer::Address("unix:path=/a"), None).unwrap();
        assert_eq!(
            change_of(&changes, "DBUS_SESSION_BUS_ADDRESS"),
            set("disabled:")
        );
        assert_eq!(
            change_of(&changes, "DBUS_SYSTEM_BUS_ADDRESS"),
            set("disabled:")
        );
    }

    #[test]
    fn adr_case_an_unset_session_bus_is_written_as_the_runtime_socket() {
        let found = Found {
            runtime_dir: os("/run/user/1000"),
            runtime_bus_exists: true,
            ..on_wayland()
        };
        let changes = carried(&found, A11yAnswer::NoAnswer, None).unwrap();
        assert_eq!(
            change_of(&changes, "DBUS_SESSION_BUS_ADDRESS"),
            set("unix:path=/run/user/1000/bus")
        );
    }

    #[test]
    fn adr_case_a_unix_accessibility_answer_is_passed_on() {
        let found = Found {
            session_bus: os("unix:path=/run/user/1000/bus"),
            ..on_wayland()
        };
        let changes = carried(&found, A11yAnswer::Address("unix:path=/a11y"), None).unwrap();
        assert_eq!(
            change_of(&changes, "AT_SPI_BUS_ADDRESS"),
            set("unix:path=/a11y")
        );
        assert_eq!(change_of(&changes, "NO_AT_BRIDGE"), None);
    }

    #[test]
    fn adr_case_an_accessibility_answer_not_unix_or_missing_switches_both_off() {
        let found = Found {
            session_bus: os("unix:path=/run/user/1000/bus"),
            ..on_wayland()
        };
        for answer in [
            A11yAnswer::Address("tcp:host=h,port=1"),
            A11yAnswer::NoAnswer,
        ] {
            let changes = carried(&found, answer, None).unwrap();
            assert_eq!(
                change_of(&changes, "AT_SPI_BUS_ADDRESS"),
                set("disabled:"),
                "{answer:?}"
            );
            assert_eq!(change_of(&changes, "NO_AT_BRIDGE"), set("1"), "{answer:?}");
        }
    }

    #[test]
    fn adr_case_no_session_bus_switches_accessibility_off_whatever_the_answer() {
        let found = on_wayland();
        let changes = carried(&found, A11yAnswer::Address("unix:path=/a11y"), None).unwrap();
        assert_eq!(change_of(&changes, "AT_SPI_BUS_ADDRESS"), set("disabled:"));
        assert_eq!(change_of(&changes, "NO_AT_BRIDGE"), set("1"));
    }

    #[test]
    fn nothing_is_written_for_no_local_display() {
        assert_eq!(written(&Start::NoLocalDisplay, &A11y::Off, None), None);
        // A `Go` built by hand with no display at all is refused too, so
        // `GDK_BACKEND` is never written empty.
        let start = go(
            Display::Withheld(DisplayReason::Unset),
            a_session_bus(),
            false,
        );
        assert_eq!(written(&start, &A11y::Off, None), None);
    }

    #[test]
    fn change_debug_prints_the_kind_and_name_only() {
        let printed = format!(
            "{:?} {:?}",
            Change::Set("DISPLAY", OsString::from("unix/:0")),
            Change::Remove("BROADWAY_DISPLAY")
        );
        assert_eq!(printed, "Set(DISPLAY) Remove(BROADWAY_DISPLAY)");
    }

    #[test]
    fn every_variable_read_or_written_is_listed() {
        let env = settled_env(true, true, true).with("XDG_RUNTIME_DIR", "/run/user/1000");
        let asked = RefCell::new(Vec::new());
        let var = |name: &str| {
            asked.borrow_mut().push(name.to_owned());
            env.get(name)
        };
        let seen = Seen {
            var: &var,
            x11_socket_exists: &every_socket,
            runtime_bus_exists: &|_| true,
        };
        assert!(is_settled(&seen));
        let changes = carried(&found(&seen), A11yAnswer::NoAnswer, None).unwrap();
        let named = changes.iter().map(|change| change.name().to_owned());
        for name in asked.borrow().iter().cloned().chain(named) {
            assert!(
                VARIABLES.contains(&name.as_str()),
                "{name} is not in VARIABLES"
            );
        }
    }

    // `is_settled`.

    /// An environment as `written` leaves it: a local display (or none,
    /// beside Wayland), a session bus or `disabled:`, accessibility on or
    /// off.
    fn settled_env(local_display: bool, session: bool, a11y: bool) -> Env {
        let mut env = Env::default().with("IBUS_ADDRESS", "disabled:").with(
            "DBUS_SESSION_BUS_ADDRESS",
            if session {
                "unix:path=/run/user/1000/bus"
            } else {
                "disabled:"
            },
        );
        env = if local_display {
            env.with("DISPLAY", "unix/:0").with("GDK_BACKEND", "x11")
        } else {
            env.with("WAYLAND_DISPLAY", "wayland-0")
                .with("GDK_BACKEND", "wayland")
        };
        if a11y {
            env.with("AT_SPI_BUS_ADDRESS", "unix:path=/run/user/1000/at-spi/bus")
        } else {
            env.with("AT_SPI_BUS_ADDRESS", "disabled:")
                .with("NO_AT_BRIDGE", "1")
        }
    }

    #[test]
    fn a_settled_environment_is_accepted() {
        for local_display in [true, false] {
            for (session, a11y) in [(true, true), (true, false), (false, false)] {
                let env = settled_env(local_display, session, a11y);
                assert!(settled(&env, true, false), "{env:?}");
            }
        }
        let inherited_switch = settled_env(true, true, true).with("NO_AT_BRIDGE", "1");
        assert!(settled(&inherited_switch, true, false));
        let both = settled_env(true, true, true)
            .with("WAYLAND_DISPLAY", "wayland-0")
            .with("GDK_BACKEND", "x11,wayland");
        assert!(settled(&both, true, false));
    }

    #[test]
    fn an_unset_session_bus_is_not_settled() {
        let env = settled_env(true, true, false).without("DBUS_SESSION_BUS_ADDRESS");
        assert!(!settled(&env, true, false));
        let with_runtime = env.with("XDG_RUNTIME_DIR", "/run/user/1000");
        assert!(!settled(&with_runtime, true, true));
    }

    #[test]
    fn a_display_not_in_the_written_form_is_not_settled() {
        for display in [":0", "unix:0", "unix/:+0", "unix/:00"] {
            let env = settled_env(true, true, true).with("DISPLAY", display);
            assert!(!settled(&env, true, false), "{display}");
        }
    }

    #[test]
    fn an_accessibility_address_without_a_session_bus_is_not_settled() {
        let env = settled_env(true, false, false)
            .with("AT_SPI_BUS_ADDRESS", "unix:path=/x")
            .without("NO_AT_BRIDGE");
        assert!(!settled(&env, true, false));
    }

    #[test]
    fn a_missing_or_empty_accessibility_address_is_not_settled() {
        let env = settled_env(true, true, true);
        assert!(!settled(
            &env.clone().without("AT_SPI_BUS_ADDRESS"),
            true,
            false
        ));
        assert!(!settled(
            &env.clone().with("AT_SPI_BUS_ADDRESS", ""),
            true,
            false
        ));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let bad = OsStr::from_bytes(b"unix:path=/\xff");
            assert!(!settled(&env.with("AT_SPI_BUS_ADDRESS", bad), true, false));
        }
    }

    #[test]
    fn accessibility_off_without_its_switch_is_not_settled() {
        let env = settled_env(true, true, false);
        assert!(!settled(&env.clone().without("NO_AT_BRIDGE"), true, false));
        assert!(!settled(&env.with("NO_AT_BRIDGE", "0"), true, false));
    }

    #[test]
    fn a_gdk_backend_not_as_written_is_not_settled() {
        let env = settled_env(true, true, true);
        assert!(!settled(&env.clone().without("GDK_BACKEND"), true, false));
        for value in ["broadway", "x11,x11", "wayland"] {
            assert!(
                !settled(&env.clone().with("GDK_BACKEND", value), true, false),
                "{value}"
            );
        }
    }

    #[test]
    fn a_broadway_display_is_not_settled() {
        let env = settled_env(true, true, true).with("BROADWAY_DISPLAY", ":5");
        assert!(!settled(&env, true, false));
    }

    #[test]
    fn an_ibus_address_not_disabled_is_not_settled() {
        let env = settled_env(true, true, true);
        assert!(!settled(&env.clone().without("IBUS_ADDRESS"), true, false));
        assert!(!settled(
            &env.with("IBUS_ADDRESS", "unix:path=/x"),
            true,
            false
        ));
    }

    #[test]
    fn an_ibus_address_file_is_not_settled() {
        let env = settled_env(true, true, true).with("IBUS_ADDRESS_FILE", "/x");
        assert!(!settled(&env, true, false));
    }

    /// A well-formed accessibility address of exactly `length` bytes.
    fn an_a11y_address_of(length: usize) -> String {
        let address = format!("unix:path=/{}", "a".repeat(length - "unix:path=/".len()));
        assert_eq!(address.len(), length);
        address
    }

    #[test]
    fn an_accessibility_answer_too_long_is_off() {
        let at_bound = an_a11y_address_of(4096);
        assert_eq!(
            decide_a11y(A11yAnswer::Address(&at_bound), &a_session_bus()),
            A11y::Use(at_bound.clone())
        );
        let over = an_a11y_address_of(4097);
        assert_eq!(
            decide_a11y(A11yAnswer::Address(&over), &a_session_bus()),
            A11y::Off
        );
        // The bound counts bytes, not characters: `é` is two bytes.
        let ends_in_two_bytes = format!("{}é", an_a11y_address_of(4094));
        assert_eq!(ends_in_two_bytes.len(), 4096);
        assert_eq!(
            decide_a11y(A11yAnswer::Address(&ends_in_two_bytes), &a_session_bus()),
            A11y::Use(ends_in_two_bytes.clone())
        );
        let over_in_bytes = format!("unix:path=/{}", "é".repeat(2043));
        assert_eq!(over_in_bytes.len(), 4097);
        assert!(over_in_bytes.chars().count() < 4096);
        assert_eq!(
            decide_a11y(A11yAnswer::Address(&over_in_bytes), &a_session_bus()),
            A11y::Off
        );
    }

    #[test]
    fn a_too_long_accessibility_address_is_not_settled() {
        let env = settled_env(true, true, true);
        let at_bound = env
            .clone()
            .with("AT_SPI_BUS_ADDRESS", an_a11y_address_of(4096));
        assert!(settled(&at_bound, true, false));
        let over = env.with("AT_SPI_BUS_ADDRESS", an_a11y_address_of(4097));
        assert!(!settled(&over, true, false));
    }

    #[test]
    fn a_tcp_system_bus_is_not_settled() {
        let env = settled_env(true, true, true).with("DBUS_SYSTEM_BUS_ADDRESS", "tcp:host=h");
        assert!(!settled(&env, true, false));
    }

    #[test]
    fn a_display_whose_socket_is_gone_is_not_settled() {
        let alone = settled_env(true, true, true);
        assert!(!settled(&alone, false, false));
        let beside_wayland = alone.with("WAYLAND_DISPLAY", "wayland-0");
        assert!(!settled(&beside_wayland, false, false));
    }

    fn maybe(values: Vec<&'static str>) -> impl Strategy<Value = Option<&'static str>> {
        prop::option::of(prop::sample::select(values))
    }

    /// Inherited values for every variable `found` and `written` use.
    fn inherited() -> impl Strategy<Value = Env> {
        let first = (
            prop::option::of(display_text()),
            maybe(vec!["", "wayland-0"]),
            maybe(vec!["", "3"]),
            prop::option::of(bus_text()),
            prop::option::of(bus_text()),
            prop::option::of(bus_text()),
            maybe(vec!["/run/user/1000", "run", "/run/a b"]),
        );
        let second = (
            prop::option::of(bus_text()),
            maybe(vec!["1", "0", ""]),
            maybe(vec![
                "",
                "x11",
                "wayland",
                "x11,wayland",
                "broadway",
                "X11,wayland,x11",
                "*",
            ]),
            maybe(vec![":5", "", ":tcp"]),
            prop::option::of(bus_text()),
            maybe(vec!["/x", ""]),
        );
        (first, second).prop_map(
            |((d, wd, ws, session, system, starter, run), (at, nab, gdk, bw, ib, ibf))| {
                let pairs: [(&'static str, Option<String>); 13] = [
                    ("DISPLAY", d),
                    ("WAYLAND_DISPLAY", wd.map(str::to_owned)),
                    ("WAYLAND_SOCKET", ws.map(str::to_owned)),
                    ("DBUS_SESSION_BUS_ADDRESS", session),
                    ("DBUS_SYSTEM_BUS_ADDRESS", system),
                    ("DBUS_STARTER_ADDRESS", starter),
                    ("XDG_RUNTIME_DIR", run.map(str::to_owned)),
                    ("AT_SPI_BUS_ADDRESS", at),
                    ("NO_AT_BRIDGE", nab.map(str::to_owned)),
                    ("GDK_BACKEND", gdk.map(str::to_owned)),
                    ("BROADWAY_DISPLAY", bw.map(str::to_owned)),
                    ("IBUS_ADDRESS", ib),
                    ("IBUS_ADDRESS_FILE", ibf.map(str::to_owned)),
                ];
                Env(pairs
                    .into_iter()
                    .filter_map(|(name, value)| value.map(|value| (name, OsString::from(value))))
                    .collect())
            },
        )
    }

    /// What the first image writes for `env`, given the accessibility
    /// bus's `answer`.
    fn first_written(
        env: &Env,
        sockets: bool,
        runtime_bus: bool,
        answer: Option<&str>,
    ) -> Option<Vec<Change>> {
        with_seen(env, sockets, runtime_bus, |seen| {
            let answer = answer.map_or(A11yAnswer::NoAnswer, A11yAnswer::Address);
            carried(&found(seen), answer, (seen.var)("GDK_BACKEND"))
        })
    }

    proptest! {
        #[test]
        fn an_empty_value_is_never_written(
            env in inherited(),
            sockets in any::<bool>(),
            runtime_bus in any::<bool>(),
            answer in prop::option::of(bus_text()),
        ) {
            for change in first_written(&env, sockets, runtime_bus, answer.as_deref()).unwrap_or_default() {
                if let Change::Set(name, value) = change {
                    prop_assert!(!value.is_empty(), "{name} written empty");
                }
            }
        }

        #[test]
        fn the_written_environment_is_settled(
            env in inherited(),
            sockets in any::<bool>(),
            runtime_bus in any::<bool>(),
            answer in prop::option::of(bus_text()),
        ) {
            let Some(changes) = first_written(&env, sockets, runtime_bus, answer.as_deref()) else {
                return Ok(());
            };
            let after = env.applied(&changes);
            prop_assert!(settled(&after, sockets, runtime_bus), "{after:?}");
            let again = with_seen(&after, sockets, runtime_bus, |seen| {
                let answer = (seen.var)("AT_SPI_BUS_ADDRESS")
                    .and_then(OsStr::to_str)
                    .map_or(A11yAnswer::NoAnswer, A11yAnswer::Address);
                carried(&found(seen), answer, (seen.var)("GDK_BACKEND"))
            });
            prop_assert_eq!(again, Some(changes));
        }
    }
}

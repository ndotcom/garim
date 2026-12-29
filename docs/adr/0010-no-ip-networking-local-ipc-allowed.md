---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [privacy review of task 0.4, privacy-invariants.md, ADR-0002, ADR-0007]
informed: [contributors]
---

# "No network" means no IP networking; local IPC is allowed in named forms

## Context and Problem Statement

Invariant 3 says "only the updater crate may open sockets". Read literally
it forbids things Garim cannot do without: on Linux the window, its
accessibility bridge (`eframe`'s `accesskit` feature, through
`accesskit_unix` and `zbus`), the tray and a PipeWire client all use
Unix-domain sockets. The privacy review of task 0.4 raised this before any
of that code runs. It also found that `zbus` always compiles a TCP
transport and uses it, resolving a host name, when the bus address it is
given is a `tcp:` address.

## Decision Drivers

- The promise users are given: no frame leaves the machine except the
  covered picture the user sends to a meeting.
- A rule a reviewer can apply without interpretation.
- Screen-reader support is not traded away (ui-spec 8).

## Considered Options

1. Keep the wording: no sockets of any kind outside the updater.
2. Say what is meant: no IP networking outside the updater; local IPC is
   allowed in named forms, each with a limit on what it carries.
3. Option 2, and refuse a desktop bus that is not local.
4. Drop the accessibility bridge on Linux to remove `zbus`.

## Decision Outcome

Chosen option: 3.

**IP networking** (`AF_INET`, `AF_INET6`: TCP, UDP, DNS, HTTP, TLS) is
opened only by `garim-app`'s updater module, off until the user enables
it. This is the old rule, unchanged in effect.

**Local IPC is allowed in these forms, and no other:**

| Form | Carries | Never carries |
| --- | --- | --- |
| Display server (Wayland, X11, the macOS and Windows window servers, with their accessibility interfaces), and the clipboard for text | the window: UI, its accessibility tree, and the preview of the `OutputFrame` | an input frame, a crop, a mask, landmarks |
| Desktop session bus (tray, accessibility, file chooser) | UI state, the app's own artwork, settings requests, paths the user chose | a pixel from the camera or from a user's image |
| Operating-system services (the system bus: polkit, logind; XPC, launchd, LaunchServices (which also sends a running Garim the reopen event when the user opens it again: Garim handles that one event and reads nothing from it) and, for the request that starts the host, the notification centre (ADR-0012) [2026-12-27: on macOS that is a Darwin notification (`notify_post`, notifyd; launchd's event stream `com.apple.notifyd.matching`, taken by the started host through libxpc): the name only; nothing in the event is read; any local process can post it and can observe it]; the macOS window server's session dictionary (`CGSessionCopyCurrentDictionary`), asked by a host that a camera reader started: it also holds the session's id and the user's name and id; Garim reads only whether the session is on the console and releases it; nothing of Garim's is sent; ServiceManagement's `SMAppService` (macOS; the start agent's status and its registration, ADR-0012 item 6): Garim gives the name of the agent's property list inside its own bundle and reads back a status and, on a refusal, an error code; nothing else (entered by the coordinator on 2026-12-27 on the maintainer's word of that day, "최대한 다 구현하고 공개"; wording to be reviewed by them); COM and an elevated installer; the Windows session service (`wtsapi32`): the session service is asked whether the current session is locked; its reply also holds the session's id and its user, domain and station names; Garim reads only the reply's level and lock flags and frees it; nothing of Garim's is sent) and Garim's own helper or second instance (the capture process of ADR-0032 is not this row's helper: it has the row below) | requests and their results | any pixel |
| The system's open panel, on macOS and Windows, shown when the user asks to choose a picture for the cover (ADR-0030) | the request to show the panel with the two picture types as its filter and Garim's window as its parent; back, the path of the one file the user chose, or nothing | a pixel from the camera, a frame, a crop, landmarks; anything of the picture itself (Garim reads the file afterwards, itself, as ADR-0030 says) |
| The operating system's camera service (AVFoundation, Media Foundation, V4L2, the PipeWire camera portal) | frames coming in, device control going out | any frame going out |
| Garim's capture process (ADR-0032; amendment of 2026-12-29): the process the host itself started, of the same user, to open the camera; shared memory that has no name (on Windows taken by that process from its host at its start, by duplication, nothing of the host being inheritable; on macOS sent to it after its code signature was validated), and one control channel to its host; on macOS one bootstrap name in the user's session by which the two find each other, each accepting nothing before it has validated the other's code signature | camera frames from the capture process to its host; control signals and fixed log lines | a frame to any other process; anything to a file |
| The virtual camera (the transports the transport ADRs choose; on Windows the three named objects of ADR-0021: the frames section, the table of readers, the wake event) | the `OutputFrame` and control signals (on Windows: the layout's header, a frame's sequence number and time, a reader's token and heartbeat) | an input frame; on Windows also anything that names a reader (no process id, no path) |

A lock on an empty file in Garim's configuration directory, taken at
start so that one instance runs per user (ADR-0012), is not a channel: the
file carries nothing and nothing is read from it. A second launch that
finds it held says so in one line and exits (maintainer, 2026-12-02;
LinuxBroadcast guards with a lock file and activates over a bus name,
`crates/app/src/lock.rs`). A second start asking the first instance to
show its window: on macOS this is the reopen event of the row above and
no channel of Garim's own. It may cause only this: a window hidden to
the tray is shown on the main screen, as the tray's "open" does (which
starts the preview's camera); a visible or minimised window is brought
forward where it is (un-minimising a window on the main screen starts
the preview's camera as any un-minimising does); nothing once the tray's Quit has gone
ahead, and nothing in a pass that also had a close request (after
Cmd-Q or the system's Quit a later reopen still sends its show commands
to a window that is closing, which is expected to change nothing and is
not tested). A hidden window is shown each time Garim is opened again. A reader start does not use it (ADR-0012). On Windows it is one named auto-reset event in the
session's namespace (`Local\me.netwalk.garim.show-window`), made by the
running Garim after it holds the one-instance lock and has its window,
and set by a window start, after that start is known to be allowed to
feed the camera and before it tries the lock; a start by the camera
filter never sets it. It carries one bit and Garim reads nothing from
it. Who can set it: the object lives in the session's namespace with
the default security descriptor of the Garim that made it (Microsoft's
text); that this admits the same user's other processes in that
session is inferred, not read at a primary source; measured in a guest
on 2026-12-04: a start at medium integrity of the same administrator
account set the event of a Garim running elevated (3 of 3); another
user's process was not tried. Each signal causes what the macOS reopen causes, each
time. A name already taken by another object is not trusted: no
activation until it is free; on
Linux it is not built (maintainer, 2026-12-04; the wording "sends a
running Garim the reopen event" is the coordinator's, in place of
"activates": activation was not observed for a hidden accessory
application).

[Added 2026-12-21, by the maintainer's word of
2026-12-21 (asked for their word on this event, one bit, "close now",
from Setup to the Garim that started it, no data, with the limits of
the update mode; answered "응"): a second named event on Windows, for the
update only:
`Local\me.netwalk.garim.update-<32 hexadecimal digits>`, made by the
running Garim with the default security descriptor when it starts Setup
for an update, its name passed to Setup on the command line. Setup's
elevated instance of the same user opens it to set it and for nothing
else (measured 2026-12-21: an elevated process of the same user set an
event a non-elevated one had made; another account's process was not
tried and is expected to be refused). It carries one bit, "close now";
Garim reads nothing from it and acts on it only while it waits for a
Setup it started itself. Garim makes it new: a name that already exists
is an error and no update is started. Setup refuses a name without that
prefix and form. (Entered by the coordinator; wording to be reviewed by
the maintainer.)]

Garim's two programs on Linux, the host and the camera helper
(ADR-0022), read each other's presence from locks and from nothing
else: beside the host's one-instance lock the configuration directory
holds the helper's own one-instance lock and, with the resting state, a
lock the helper holds while it holds Garim Camera's writer stream. Each
is an empty file that carries one fact, held or not; nothing is read
from or written to any of them, and a process that dies frees its lock
through the kernel. The helper also probes the host's lock (a shared,
non-blocking try, let go at once) to know whether a host runs. (Entered
on 2026-12-02 on the maintainer's word to proceed, the wording to be
reviewed by them. Considered and not taken: a socket between the two,
which would be a channel; signalling by process id.)

On Linux Garim writes one file outside its own directory: the
autostart entry `<configuration home>/autostart/
garim-camera-helper.desktop` (ADR-0022; `privacy-invariants.md`,
review item 2), and what writing it takes: the `autostart` directory,
created when it is missing and left in place; and a sibling
`garim-camera-helper.desktop.<pid>` until the rename, removed on
failure, and a left-over one at the next write. One file, written and
removed only on the user's act;
watched by the helper for its removal; never read for anything but
its presence and whether its text is Garim's. It carries a command
line (the helper's program, the configuration home it was written
under, the host's command) and no data; it is not a channel: nothing
is sent through it, and the helper's command-line value is compared
with the helper's own configuration home and used for nothing else.
The watch is inotify on the `autostart` directory, a kernel interface
with no peer. (Entered on 2026-12-02 on the maintainer's word to
proceed, the wording to be reviewed by them.)

Handing a web or mail address to the system's browser or mail client is a
request to an operating-system service; Garim opens no connection.

Forbidden by name, because they would carry pixels over the session bus:
the screencast portal, images on the clipboard, dragging the preview out,
camera or user images in notifications, and any D-Bus service of Garim's
own that returns pixels.

On Linux the virtual camera is a device or node that other local
applications read; that is its purpose, and it holds only the
`OutputFrame`. Who may write to a transport is set by its ADR.

**A display or bus that is not a local Unix socket is not used, so the
first sentence stays true.** On Linux, before any toolkit or thread
starts, Garim settles the addresses it will let its libraries see:

- **X11**, whenever `DISPLAY` is set (the toolkit can fall back to X11
  from Wayland): it must name a local display, `:N` or `unix:N` with an optional
  screen (`.S`), and the socket `/tmp/.X11-unix/XN` must exist. Garim
  then passes on the `unix/:N` form (amended 2026-12-02, below), because some X libraries try TCP on localhost when given
  `:N` and no socket. Any other value is withheld from the toolkit; with
  no Wayland display either, Garim exits with a message.
- **Buses**: every `;`-separated entry of `DBUS_SESSION_BUS_ADDRESS`,
  `DBUS_SYSTEM_BUS_ADDRESS` and `DBUS_STARTER_ADDRESS` must begin with
  `unix:`. An unset session
  address is replaced by `unix:path=$XDG_RUNTIME_DIR/bus` when that
  socket exists. Otherwise Garim uses no bus (no tray, no portal client,
  no accessibility bridge), shows its window and says why.
- **Accessibility**: Garim asks `org.a11y.Bus` for its address itself.
  Only a `unix:` answer is passed on, as `AT_SPI_BUS_ADDRESS`, to
  `accesskit` and to GTK; otherwise, and when the service does not answer, both bridges are
  switched off explicitly: leaving the variable unset would make each
  library look the address up by itself.

How the corrected values reach the libraries without `unsafe` (changing
the process environment is unsafe in edition 2024; starting the real
process with a corrected environment is one way) is track A4's design,
with precedent and a test for every case above.

Known consequence: where the only display is remote (WSL2 without WSLg,
`ssh -X`), Garim does not start.

**Out of scope, and said so:** a remote-desktop session, and a local
socket that something else forwards or bind-mounts (containers such as
toolbox and distrobox, WSLg); Garim cannot see either. The window shows
the preview, the settings, the user's chosen images and which application
reads the camera, so where a local display is shown onward is the user's
concern.

Accepting this ADR amends invariant 3 in `CLAUDE.md`; the "No network, no
persistence" section and checklist item 2 of `privacy-invariants.md`;
item 3 of `.claude/agents/privacy-reviewer.md` (Unix sockets are not IP
networking); ui-spec 7.1 ("opens no connection" stays true, and now cites
this ADR); ADR-0007's driver "only the updater opens sockets"; and item 3
of "Waiting for the maintainer" in roadmap section 9. `clippy.toml` is
unchanged.

### Consequences

- Good, because the rule matches what the drivers and every desktop
  application need, and still forbids any byte leaving the machine
  outside the updater.
- Bad, because "local" is kept by review and one start-up check, not by a
  type: clippy does not lint dependencies, and `zbus` has no feature that
  removes its TCP transport.
- Bad, because the accessibility tree (window and menu text) is readable
  by the session's assistive technology, as for any accessible program.
- License consequence: none.

### Confirmation

Phase 3 runs a smoke session of the whole app with IP sockets watched,
and fails on any: on the Linux guest under
`strace -f -e trace=socket` (`AF_INET`, `AF_INET6`); on macOS with
`nettop` or `lsof -i` for Garim's processes; on the Windows guest with an
outbound firewall rule that blocks and logs them. This shows that the
paths the session exercised open no IP socket; it does not see a name
resolved by another process, or a path the session did not take, so
`privacy-reviewer` still checks each new IPC against the table. Tests in
track A4: a bus address list with a `tcp:` entry, one with `unixexec:`,
the unset case, `DISPLAY` with a host part, `DISPLAY=:0` with no socket,
`DISPLAY=:0.0`, a remote `DISPLAY` beside a Wayland display, an
accessibility bus that answers `tcp:`, and one that does not answer. The camera extension's sandbox carries no network
entitlement (spike S1).

## Pros and Cons of the Options

- **Keep the wording**: one sentence. Bad: it forbids the window, the
  tray, accessibility and PipeWire, so it would be ignored.
- **Say what is meant**: KeePassXC separates "code that reaches out to
  external networks" from its D-Bus and Unix-socket features; Flatpak
  lists "No access to the network" beside "Limited access to the session
  D-Bus instance"; systemd's own D-Bus services run with
  `RestrictAddressFamilies=AF_UNIX` and `IPAddressDeny=any`. Bad alone: a
  `tcp:` bus address would still be honoured.
- **Use only a local bus and display**: the D-Bus specification says TCP
  "should normally only be used across the local loopback interface" and
  calls other use "strongly deprecated". Flatpak shares the session and
  system bus with an application only when
  `extract_unix_path_from_dbus_address` finds a Unix path in the address,
  and tells a local X11 display from a remote one by the same parse used
  here (`display == colon` or a `unix:` prefix means the socket
  `/tmp/.X11-unix/XN`). They differ from Garim on the remote case:
  Flatpak carries the remote host's authority entry along and lets a
  remote display work when the application has network access. Not using
  a remote display at all is Garim's addition, with no precedent found
  (read: Flatpak's `flatpak-run-x11.c`; zbus's issues for "tcp").
- **Drop accessibility on Linux**: removes `zbus`. Bad: no screen reader,
  and D-Bus stays through the tray and GTK.

## More Information

- KeePassXC: <https://github.com/keepassxreboot/keepassxc/blob/98c810334da539d3cc4671d8c7db8da5d5321459/CMakeLists.txt>.
- Flatpak: <https://github.com/flatpak/flatpak-docs/blob/1017976c15fe847c48603de9301d873aeb77b197/docs/sandbox-permissions.rst>.
- systemd: <https://github.com/systemd/systemd/blob/d019650788d3d31d175ba1b6d79c69631919d780/units/systemd-hostnamed.service.in>.
- Flatpak's bus sharing: <https://github.com/flatpak/flatpak/blob/ee9f87b05638/common/flatpak-run-dbus.c#L193>
  and lines 245 to 252, 336; its X11 parse:
  <https://github.com/flatpak/flatpak/blob/ee9f87b05638/common/flatpak-run-x11.c#L183-L196>.
- D-Bus specification: <https://dbus.freedesktop.org/doc/dbus-specification.html>.
- `zbus` 5.19.0: `src/address/transport/mod.rs` (TCP not behind a
  feature), `src/address/mod.rs` (it does not split on `;`; GDBus and
  libdbus do, which is why every entry is checked).
- `x11rb-protocol` 0.13.2 `src/parse_display/connect_instruction.rs`: an
  empty host adds a TCP attempt on localhost after the socket.
- Not verified: that GTK and libayatana-appindicator use only the session
  bus; whether libxcb has the same localhost fallback.
- **Amendment, 2026-12-02 (maintainer): the display is passed on as
  `unix/:N[.S]`, not `unix:N`.** libxcb 1.16 and later read a value
  starting `unix:` as a socket path (libxcb commit 09525553, "DISPLAY
  starting with / or unix: is always a socket path"; xcb issue 73,
  <https://gitlab.freedesktop.org/xorg/lib/libxcb/-/work_items/73>), so
  `unix:0` makes it look for a file named `0`. Measured in the Linux
  test guest (libxcb 1.17.0, `Xvfb :99 -nolisten tcp`, `strace -e
  trace=connect xdpyinfo`): `unix:99` does not open; `:99`, `unix/:99`
  and `unix/:99.0` open over the Unix socket only; `:98` (no socket)
  tries the socket and then TCP on 127.0.0.1:6098; `unix/:98` tries the
  socket only. The second "not verified" above is thereby settled:
  libxcb has the localhost fallback (`src/xcb_util.c`, `_xcb_open`:
  taken when no protocol is given and the host is empty).
  `x11rb-protocol` 0.13.2 parses `unix/:N` as protocol `unix` with an
  empty host, which gives the socket only (read, not run). `unix:N` is
  still accepted as an input. Not verified: how Xauthority entries
  match the `unix/:N` form; the task that applies the decision tests a
  display that needs a cookie.
- Also read for that task, from source: libdbus treats a set but empty
  session address as unset and looks one up (`dbus/dbus-bus.c`
  L131-133 at 484f24ba), while GLib and `zbus` fail it, so an empty
  value is never passed on; `accesskit_unix` 0.24.1 connects to the
  session bus before it reads `AT_SPI_BUS_ADDRESS` (`context.rs` L58,
  `atspi/bus.rs` L43-45), so with no permitted session bus the
  accessibility bridge cannot be used at all.
- **Amendment, 2026-12-02 (track A4-3b): how the start-up check is applied on Linux.** The decisions reach the libraries by starting the program again, once, with a corrected environment (`CommandExt::exec` on the resolved `current_exe()`, after `harden`; no `unsafe`). The first process image decides, asks `org.a11y.Bus` for its address, and executes itself with the variables below and a marker, `GARIM_ENV_SETTLED=<its pid>`; the image that finds the marker equal to its own pid asks nothing and starts nothing, and goes on only if its environment is exactly what the table produces for it; otherwise it exits (exit 1). A process Garim starts later inherits the marker with another pid and ignores it. Precedents: OpenJDK's launcher re-executes itself to correct `LD_LIBRARY_PATH` and guards by checking the values (`src/java.base/unix/native/libjli/java_md.c` at 842dd9f); systemd honours `LISTEN_PID` only when it equals the reader's pid (`src/libsystemd/sd-daemon/sd-daemon.c` L49-62 at v262.2); rustup counts hops (`RUST_RECURSION_COUNT`). Garim uses the pid marker and the value check together, because its decision depends on the world (the accessibility bus's answer, the X socket) as well as on the environment. The marker is not a security boundary: whoever sets Garim's environment can do more; a forged marker gets only what the check accepts, local Unix addresses.

  | Variable | Written |
  | --- | --- |
  | `DISPLAY` | `unix/:N[.S]` for a local display whose socket exists; removed otherwise |
  | `DBUS_SESSION_BUS_ADDRESS` | the validated address; `disabled:` when no bus is used |
  | `DBUS_SYSTEM_BUS_ADDRESS`, `DBUS_STARTER_ADDRESS` | the validated address; left unset when unset; `disabled:` when refused |
  | `AT_SPI_BUS_ADDRESS` | the bus's answer when every entry is `unix:` (and at most 4096 bytes); else `disabled:` |
  | `NO_AT_BRIDGE` | `1` when accessibility is off; otherwise left as found |
  | `GDK_BACKEND` | the inherited value's entries that are exactly `wayland` (with a Wayland display) or `x11` (with a local X display), in the user's order; the default among the kept displays when none is left |
  | `BROADWAY_DISPLAY` | removed |
  | `IBUS_ADDRESS` | `disabled:` |
  | `IBUS_ADDRESS_FILE` | removed |

  No empty value is ever written. `unix/:N` is now also accepted as an input.

  **`disabled:`** is a well-formed address whose transport no library knows. Measured in the Linux test guest (libdbus 1.16.2, GLib 2.88.0, zbus 5.19.0; `strace -f -e trace=connect,socket,execve`), for the session and the system bus: all three fail it ("Unknown address type", "Unknown or unsupported transport", "unsupported transport") and connect to and execute nothing; an empty value makes libdbus connect to `$XDG_RUNTIME_DIR/bus`; unset, without a runtime directory and with an X display, libdbus and GLib try to execute `dbus-launch`. Chromium writes the same value in production (`content/app/content_main.cc` L215-226 at a8bc004b: "Auto-launch is dangerous as it can cause hangs"); docker-selenium writes `/dev/null` instead (a parse error); GLib's `g_test_dbus_unset` unsets the variables together with `DISPLAY` and `XDG_RUNTIME_DIR`, which Garim cannot do.

  **Accessibility off** needs both switches. Measured (at-spi2-core 2.60.4, GTK 3.24.52, accesskit_unix 0.24.1; a private `dbus-run-session`, Xvfb): accesskit with `AT_SPI_BUS_ADDRESS=disabled:` connects to the session bus only; with a `tcp:` value it opens a TCP socket once `org.a11y.Status IsEnabled` is true; GTK 3 with a `tcp:` value attempts TCP whatever `IsEnabled` says, and with the session bus disabled still finds the accessibility bus through the `AT_SPI_BUS` property of the X root window; with `NO_AT_BRIDGE=1` it reaches neither (`atk-adaptor/bridge.c` L1016-1027 at 2.62.2). accesskit has no switch but the environment and eframe creates its adapter unconditionally (`eframe` 0.37.0 `src/native/glow_integration.rs` L382-393). Precedents for `NO_AT_BRIDGE=1`: Guix's cinnamon package, taffybar; none found for an invalid `AT_SPI_BUS_ADDRESS` (searched GitHub code for it with `disabled`, `/dev/null`, `none`), so it rests on the sources and the measurement.

  **The wait for `org.a11y.Bus`** is 5000 ms, on a thread of its own (zbus bounds a method call, not the connect, the authentication or `Hello`). libatspi and GTK 4 block 25 s on the same call (`atspi/atspi-misc.c` L1791-1794 at 2.54.0; `gtk/a11y/gtkatspicontext.c` L1736-1745 at 4.14.4); Firefox 128 bounds the lighter `IsEnabled` at 1 s (`accessible/atk/Platform.cpp` L182). Measured in the guest: a cold `GetAddress`, with the launcher's activation, 10 to 14 ms; warm 5 to 14 ms. Garim follows neither end: too short loses the bridge for a whole run on a loaded login; too long only delays a start when the launcher is wedged. A timeout is "does not answer".

  **`GDK_BACKEND`, `BROADWAY_DISPLAY`.** GTK 3's broadway backend is built into Debian, Ubuntu, Fedora and Arch packages, and GDK tries it by itself as its last backend when `GDK_BACKEND` is unset or `*` (`gdk/gdkdisplaymanager.c` L259-276, L427-466 at 3.24.52); with `BROADWAY_DISPLAY=:tcp…` the client connects to 127.0.0.1:9090+N, otherwise to `broadwayd`, which serves the UI over HTTP on every interface (`gdk/broadway/gdkbroadway-server.c` L108-152; `broadway-server.c` L1313). Chromium restricts GDK to the backend it chose and GDK still honours the user's list inside that set (`ui/gtk/x/gtk_ui_platform_x11.cc` L25); Flatpak unsets the variable (`common/flatpak-run.c` L588 at 1.16.0), which leaves the fallback. Garim keeps the user's choice among the displays it kept and writes the default where nothing is left. Consequences: Garim cannot be shown through broadway; a user's `x11` beside Wayland becomes `wayland` when the X display was withheld.

  **IBus.** With `IBUS_ADDRESS` unset IBus reads an address from `$IBUS_ADDRESS_FILE` or `~/.config/ibus/bus/…` and passes it to GDBus unchecked, `tcp:` included (`src/ibusshare.c` L98-135, L196-249; `src/ibusbus.c` L498, L544 at 1.5.31); set, it reads no file and a failed connect is final. Firejail copies the values unchecked; Flatpak uses the portal. Nothing in Garim's process reads IBus today (no GTK text entry; typing goes through winit over the display connection). Consequence: a GTK text entry inside Garim's process would have no IBus input method; this row is revisited if one is ever added. With `IBUS_USE_PORTAL` IBus's client uses the session bus, which is the validated one.

  **Known consequences.** Every mode, the self-check included, settles first (one extra `exec`; the hardening report is logged by both images; the query may start the accessibility bus launcher by activation). A program Garim starts later inherits the corrected environment (the marker, `NO_AT_BRIDGE=1`, `disabled:` values): the task that first starts a child gives it its own environment or goes through the portal. A session address with several `;` entries is passed on, but zbus does not split on `;` (`src/address/mod.rs` L140-152), so the query gets no answer and accessibility is off.

  **Xauthority (settles the earlier "not verified").** Measured in the guest (libxcb 1.17.0, libX11 1.8.13, x11rb 0.13.2; `Xvfb :97 -nolisten tcp -auth`, which refuses a client without the cookie): with an authority entry written by `xauth add :97` (`<hostname>/unix:97`) and with a wild-family entry, `:97`, `unix/:97` and `unix/:97.0` all open, over the Unix socket only, in `xdpyinfo`, `xwininfo` and x11rb; with an entry for another host name all three forms are refused alike; `unix:97` does not parse; `unix/:96` (no server) tries the socket only, `:96` goes on to TCP 127.0.0.1:6096 in both libxcb and x11rb. So `unix/:N` matches cookies exactly as `:N` does.

  **Confirmation, added:** the unit and property tests of `linux_env` (every row; ADR-0010's nine cases carried through to the written environment; the written environment is a fixed point of the check) and the Linux integration test that runs the binary (one restart, the marker, arguments kept, no address in the log).
- **Amendment, 2026-12-02: one portal call, for the system's colour scheme.** winit 0.30 reports no system theme on Linux, and the maintainer wants Garim to follow it. On the session bus the start-up check permitted, and only there, Garim asks the desktop portal once, at start, before the window opens: `org.freedesktop.portal.Settings.ReadOne("org.freedesktop.appearance", "color-scheme")` at `/org/freedesktop/portal/desktop` on `org.freedesktop.portal.Desktop`, and the deprecated `Read` only when the portal answers `UnknownMethod` (interface version 1; xdg-desktop-portal `data/org.freedesktop.portal.Settings.xml` at tag 1.20.0: `ReadOne` "was added in version 2"). After the bus's own handshake (authentication and `Hello`, as for the accessibility query; the call may start the portal by bus activation) it sends those two fixed strings and receives one unsigned number (0 no preference, 1 dark, 2 light; unknown values are treated as 0). Nothing of the user, the camera or the window is sent. The read is bounded; with no permitted session bus, on an error or a time-out the call is not made or its answer not used, and the window is light. No new dependency: `zbus`, as ADR-0007 already allows. The read is made before the window opens and the window waits for it, as Qt 6.8 reads the setting on its GUI thread before showing (the maintainer's choice of 2026-12-02 over opening light and switching on arrival, which Zed and dark-light do): measured in the Linux guest, 6 to 35 ms warm, about 1.5 s with a cold portal, once 4.3 s right after a heavy build. There is no `SettingChanged` subscription: a theme changed while Garim runs is followed at the next start (sctk-adwaita reads once; dark-light 3.0.0, Zed through ashpd and Qt 6.8 subscribe; a subscription would keep a second bus connection and an executor thread for the life of the process). This is the one portal call ADR-0010 allows so far; another needs its own amendment.
- **Note, 2026-12-02: the Windows filter starts the host and reads one machine-wide value.** [2026-12-09 (#619): the shipped filter does neither today: the call that reads the value and may start the host is absent until the conditions of ADR-0019's note are complete. (Entered by the coordinator; wording to be reviewed by the maintainer.)] Garim Camera's DirectShow filter, which runs inside the programs that read the camera, starts Garim's host when a reader streams and no host runs (ADR-0012 item 2; ADR-0021, amendment "the filter starts the host"). That is a process start, not a channel: one fixed argument (`--started-by-camera`), no handle inherited, an environment built for the user and not taken from the reader, and nothing sent or received afterwards; it falls under the table's row for Garim's own helper or second instance, with nothing carried. What the start cannot hide is the parent: the host's parent process is the reader, so the reader's process id can be read by the host, and the host never looks at it (the virtual camera's row forbids anything that names a reader from crossing; nothing is passed, and this is not read). The filter also reads one value from the machine's registry, `HostPath` under `HKEY_LOCAL_MACHINE\SOFTWARE\Garim`, which only the installer writes: the host's own path, read to start it and used for nothing else. [2026-12-21: the filter reads no value of Garim's; it reads Windows' `ProgramFilesDir` in the 64-bit view, ADR-0021. (Entered by the coordinator; wording to be reviewed by the maintainer.)] It accepts only a path on a fixed local disk, since a path on a network share would make the reader's process open a network connection.
- Relates to ADR-0002, ADR-0007, ADR-0008. Amends invariant 3.

## Amendment, 2026-12-08: the Windows setup program may fetch Microsoft's C++ runtime

Approved by the maintainer on 2026-12-08, who asked for it ("런타임이 없으면
자동으로 다운받아서 설치되게는 못해?") and then answered "응" to the exception
with the conditions below. It is the second IP user after the update check,
and it is not the app: the host, the filters and every crate stay as this
ADR says.

The Windows setup program (ADR-0027) may make ONE kind of request:

- to Microsoft's documented address for the C++ runtime of the machine's
  architecture (`https://aka.ms/vc14/vc_redist.x64.exe` or `.arm64.exe`).
  What that one request causes on the wire, as the maintainer approved
  it on 2026-12-08 ("응 승인"): Setup sends one HTTPS request to the
  address shown and follows Microsoft's redirect; Windows' proxy settings
  apply, which may include looking up a proxy script on the local
  network; certificate checks may contact the certificate issuers'
  servers; Microsoft's installer and Windows' own protections act as for
  any download. Measured on the Windows 11 ARM64 guest (build 26300,
  2026-12-08, three runs with proxy auto-detection on, off, and with warm
  caches, packets matched to the Setup process): Setup contacted `aka.ms`
  (two redirects) and `download.visualstudio.microsoft.com`, both on port
  443, and nothing else; no proxy-script look-up and no revocation host
  were seen there (that network answers no proxy auto-discovery, and the
  revocation cache could not be cleared), so the sentence is the upper
  bound and that list the observed case;
- only when Setup's runtime check has failed;
- only after the user pressed the button that says so, with the address
  visible and a sentence that the software is Microsoft's under Microsoft's
  terms; never in a silent run, which refuses with `runtime-missing` as
  before;
- sending nothing but the request itself (no identifier, no machine or user
  data; the engine's user-agent string names Setup, and is made generic if
  the engine allows);
- the downloaded file is run (elevated, with Microsoft's `/passive`: its
  own progress window, asking nothing) only when it is Microsoft's
  redistributable by four tests together: the Authenticode policy passes
  with no network retrieval; the chain ends in Microsoft's 2011
  application root (Windows' Microsoft-root chain policy with its
  application-root flag); the signer's name is exactly "Microsoft
  Corporation"; and the file's version resource says it is the Visual C++
  redistributable of the installer's own architecture: its product name
  begins with "Microsoft Visual C++ " and holds " Redistributable
  (<architecture>)" (Arm64 or x64, without case), and its version
  numbers are at least the runtime Garim needs; nothing else of the name
  is matched, because the two packages of one release name themselves
  differently (measured on the guest on 2026-12-08: "Microsoft Visual
  C++ 2022 Redistributable (Arm64) - 14.52.37029" and "Microsoft Visual
  C++ v14 Redistributable (x64) - 14.52.37029", both 14.52.37029.0).
  A package of the other architecture is not run. Measured
  on the guest: the first test alone also passes files of other signers;
  the second, without its flag, rejects the real package. No issuer's
  name is pinned (a shipped installer cannot be updated). The file is
  never verified or run where it was downloaded (Setup's temporary
  directory lies under the user's own Temp): it is copied into a fresh
  directory only administrators can write and verified and run there
  (ADR-0027). Otherwise nothing is run;
- any failure (offline, a proxy, a file that is not Microsoft's, a
  non-zero exit) falls back to the sentence and the address. Setup goes
  on only when its runtime check passes, whatever Microsoft's installer
  reported: the check is the one thing Garim needs to be true, and the
  same a second run of Setup would make (so a failure code with the
  runtime present goes on, and a success code without it does not).
  Until then Setup installs nothing of Garim's; what Microsoft's
  installer did, it did (it writes its own log, and an exit that asks
  for a restart has already changed the system). A press made after the
  runtime has appeared makes no request.

Garim conveys nothing of Microsoft's by this: the user's machine fetches
Microsoft's package from Microsoft, as when the user does it by hand.

Precedent, read at the sources by the Windows lane on 2026-12-08:
InnoDependencyInstaller (`DomGries/InnoDependencyInstaller` at 212f4ab9,
`CodeDependencies.iss` L605-625) downloads the runtime through Inno Setup's
download page and runs it; by default from fixed links with a SHA-256
each, and in its opt-in mode from the same permalinks with no check.
UniGetUI, VapourSynth and Power Tab Editor (GPL-3.0) use it with the
permalink and an empty checksum. None of those read verifies Microsoft's
signature; Garim does, since the file is run elevated. Where they
disagree: the fixed link with a pinned hash is checked by the engine
itself and needs no signature code, at the cost of a link and hash kept
current by hand; Garim takes the documented permalink and the signature.

Considered and not taken: carrying Microsoft's package inside Garim's
installer (no network; Wireshark and ProtonVPN do it), because conveying
Microsoft's binaries reopens the licence question the maintainer closed by
choosing to ship none (ADR-0027); and showing only the address (the first
installer's behaviour, which stays the fallback).

Confirmation: a script-text test that the installer script holds exactly
that address pair and one download call; a test of the refusal in a silent
run; the signature check tested against an unsigned and a wrongly signed
file; the hands-on rows (offline; a proxy; a standard user elevating).
Built in its own change after the first installer; until then Setup opens
no connection.
- **Amendment, 2026-12-15: the system's open panel (macOS and Windows).** ADR-0030 lets the user pick one picture file through the system's own panel (the maintainer's approval of 2026-12-15 of that panel and of the rule sentence "reading the one file the user picks in the system's open panel, when they pick it"). What that is as IPC, said plainly. **macOS.** Apple documents it: "In macOS 10.15 and later, the system always draws Open panels in a separate process, regardless of whether the app is sandboxed" (`NSOpenPanel`, developer.apple.com/documentation/appkit/nsopenpanel; the same on `NSSavePanel`). It agrees with what was seen on macOS 26.6.2 with a program outside the sandbox (a four-line probe, `rfd` 0.18.0): while the panel was up AppKit's `com.apple.appkit.xpc.openAndSavePanelService` and `QuickLookUIService` ran as children of launchd and were gone when the program ended. So the panel's names, previews and thumbnails are the system's, in its process; Garim receives the chosen path. A file picked there is read without the folder prompt: the user "implicitly grants your app access to a file in the Downloads folder when selecting the file in an Open or Save panel" (Apple, `NSDownloadsFolderUsageDescription`; read for Downloads). What AppKit keeps of the panel's state in the application's defaults (the last folder) is observed, not documented: opening the panel without a pick wrote nothing; a completed pick is looked at by hand with this change and recorded in its pull request. **Windows.** The Common Item Dialog runs in Garim's process. Microsoft: "In-process extensions are loaded into any processes that trigger them", and the display of a common file dialog is named as such a trigger ("Guidance for Implementing In-Process Extensions", learn.microsoft.com/windows/win32/shell/shell-and-managed-code). So shell extensions that other vendors registered as in-process (namespace extensions, for one) can be loaded into the process that holds camera frames while the dialog is open. Preview handlers ("always run out of process") and thumbnail handlers ("run by default in a separate process") are not among them (Microsoft's pages of those names). Microsoft documents no dialog option that keeps extensions out and does not say whether they unload when the dialog closes. Garim passes the dialog nothing but its filter and its parent window. **What Windows records, an open decision for the Windows release.** Documented: the dialog's state, "the last visited folder" among it, "is persisted based on the name of the executable file" (`IFileDialog::SetClientGuid`), and for a file opened through the dialog "the Shell calls SHAddToRecentDocs on behalf of the application" (`SHAddToRecentDocs`): the picked file enters Recent Items and the program's Jump List unless `FOS_DONTADDTORECENT` is set. `rfd` 0.18.0 sets no such option and offers none (its `src/backend/win_cid/file_dialog/dialog_ffi.rs` at tag 0.18.0). So on Windows, as built, the name of the picture the user picked appears in Garim's Jump List and in Recent Items, and Windows remembers the folder under Garim's executable name. That is the system's act, not Garim's (ADR-0030's "stored or logged by Garim" holds), and it is a trace the user did not ask for: whether to accept it as every Windows program's behaviour or to make the call ourselves with the flag (a new `unsafe` exception: an ADR and the maintainer's word) is decided before the Windows release; 0.1.0 is macOS. The panel is asked for only by the user's own press of the control that chooses a picture, never at start, never by a setting, and never on Linux (where a panel would be the desktop portal's file chooser on the session bus: not used: there is no control that adds a picture). Nothing of the camera is given to the panel on either system.
- **Amendment, 2026-12-29: the capture process (ADR-0032).** Until now no process of Garim's but the host held a camera frame, and a helper carried no pixel. ADR-0032 moves the opening of the camera into a process the host starts and ends, so that a driver which does not answer cannot keep Garim's hold on the camera. The rule, as the maintainer approved it on 2026-12-29 ("승인함"): camera frames pass between the host and the capture process the host itself started, of the same user, through shared memory that has no name, handed over at that process's start. Garim writes them to no file; the capture process's dumps and error reports are switched off, and it opens no camera if they cannot be. On macOS the two find each other by one bootstrap name in the user's session and accept nothing before each has validated the other's code signature (by audit token, never by process id). Stated limits, approved with it: such memory can be paged out by the system, as the host's own memory can; and on Windows a program of the same user can start Garim's executable in the capture mode itself: it then receives frames while Windows' privacy list names Garim, and the running Garim's tray does not know of it; that program could already open the camera under its own name. Precedent for unnamed shared memory handed to a child: Chromium (`platform_shared_memory_region_win.cc`, a section created without a name; its capture path's `UnsafeSharedMemoryRegion`); Microsoft documents that such a mapping "can be shared … through inheriting the handle at process creation". (Entered by the coordinator; wording to be reviewed by the maintainer.)
- **Amendment, 2026-12-29 (second of that day): how the memory reaches the capture process.** "Handed over at that process's start" in the amendment above is made exact by ADR-0032's amendment of the same day: on Windows no handle of the host is inheritable at any time, and the capture process duplicates the section and its channel from its host at its start; on macOS the memory is a Mach memory entry sent only in the rendezvous message, after validation, to the one process the host started (a random value of that start, the same build). The bootstrap name on macOS has a random part. Nothing else of the rule changes: no name on the memory, no file, no other process. (Entered by the coordinator; a tightening of the sentence the maintainer approved; wording to be reviewed by them.)

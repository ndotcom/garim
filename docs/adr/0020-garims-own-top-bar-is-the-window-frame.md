---
status: "proposed"
date: 2026-12-02
decision-makers: [maintainer]
consulted: []
informed: []
---

# Garim's own top bar is the window frame

## Context and Problem Statement

`docs/ui-spec.md` 4.3 asks for one window design on macOS, Windows and
Linux: no separate title bar, the top bar carrying the window controls,
12 px corners. ADR-0005 said "The window frame is the operating
system's". The maintainer chose Garim's own top bar on 2026-12-01.
ui-spec 4.3 leaves to "settle when the window is built": the corner
radius on macOS, rounding and transparency on Windows and Linux, and
keyboard and screen-reader reach of an undecorated window. The window
is built on eframe/egui 0.37 with winit 0.30 (ADR-0007).

## Decision Drivers

- One look on every system (ADR-0005).
- No platform code of Garim's own for the frame, and no `unsafe`.
- The window stays reachable by keyboard and by screen readers
  (ui-spec 8).

## Considered Options

1. The system's frame everywhere. LinuxBroadcast builds its viewport
   with size, title and icon only
   ([`crates/app/src/ui/mod.rs`](https://github.com/Pedrojok01/linux-broadcast/blob/73e3ae26/crates/app/src/ui/mod.rs),
   L123-138); Ruffle's desktop window is
   `WindowAttributes::default().with_title("Ruffle")`
   ([`desktop/src/app.rs`](https://github.com/ruffle-rs/ruffle/blob/ebaaae86/desktop/src/app.rs),
   L506-508).
2. The system's buttons inside a full-size content view on macOS; an
   undecorated, transparent window with Garim's own close button on
   Windows and Linux. egui's own example does this
   ([`examples/custom_window_frame/src/main.rs`](https://github.com/emilk/egui/blob/0.37.0/examples/custom_window_frame/src/main.rs),
   L17-24, L79, L139-150), as does Rerun
   ([`crates/ui_tools/re_ui/src/lib.rs`](https://github.com/rerun-io/rerun/blob/24cb68b5/crates/ui_tools/re_ui/src/lib.rs),
   L100-134).
3. Undecorated on macOS too, with imitation buttons.

## Decision Outcome

Chosen option: 2. It supersedes ADR-0005's sentence "The window frame
is the operating system's".

- **macOS.** Full-size content view, transparent title bar, hidden
  title. The system draws its three buttons; eframe 0.37 centres them
  in the 52 px bar (`eframe::Frame::set_traffic_lights_position`,
  `eframe-0.37.0/src/epi.rs` L823-864), and the bar's content starts
  after them. The corner radius is the system's: 12 px is not promised
  on macOS. A title bar still exists under the content, so a double
  click on the bar does what the user's system setting says.
- **Windows and Linux.** No decorations, a transparent window, and
  Garim paints one 12 px rounded fill with its content clipped to it,
  plus its own close button. Where the system gives no transparent
  pixels the window is a square with the rounded fill inside it; Garim
  does not detect this and nothing depends on it. Known cases: a GL
  configuration without alpha (eframe logs "Cannot create transparent
  window", `eframe-0.37.0/src/native/glow_integration.rs` L206-211),
  and egui issue #8750 (open): on Windows a transparent undecorated
  window shows the system's frame through its transparent pixels.
  A double click on the bar does nothing.
- **Size.** 420x588 at first, resizable in height only: minimum and
  maximum width are equal, the maximum height is a large finite number
  (egui-winit drops a maximum with an infinite component,
  `egui-winit-0.37.0/src/lib.rs` L2025-2028). On Windows and Linux two
  invisible 6 px zones at the top and bottom edge start the resize
  (Rerun's edge width, `crates/top/re_viewer/src/app/ui.rs` L388-497);
  there is none on the sides. No precedent was found for a height-only
  custom frame (searched Rerun, Lenny, LinuxBroadcast and egui's
  examples); the zones are those projects' with the side and corner
  zones left out. No minimise or maximise button.
- **Moving.** Dragging the bar's background moves the window
  (`ViewportCommand::StartDrag`, as the egui example and Rerun do).
- **Keyboard and screen readers.** The close button is a named Tab stop
  that Enter or Space activates, and it has an accessibility node
  (Rerun's own window buttons have none). The drag area is not a Tab
  stop. Moving the window by keyboard is the system's: winit keeps
  `WS_SYSMENU` on undecorated windows
  (`winit-0.30.13/src/platform_impl/windows/window_state.rs` L256-258),
  so Alt+Space and Alt+F4 should work on Windows; on Linux it is the
  window manager's shortcut.
- **Wayland.** Garim always draws its own frame. Rerun probes
  `xdg-decoration` and steps back when the compositor insists on
  server-side decorations (`re_ui/src/lib.rs` L145-178); Garim does
  not probe, so such a compositor shows both.

### Consequences

- Good, because the window looks the same on the three systems.
- Good, because no platform code and no `unsafe` of Garim's own is
  needed.
- Bad, because these rest on a look at each system, not on a test:
  the corners on Windows (egui #8750), transparency with OpenGL on
  Windows on ARM, moving by keyboard on Windows and Linux, a compositor
  with server-side decorations, the position of the macOS buttons. The
  results are recorded in the pull request that builds the window.
- Bad, because Windows and Linux lose the system's snap and tiling
  affordances of a title bar beyond what `WS_CAPTION` keeps.

### Confirmation

- Headless tests of the top bar for each system: the macOS bar has no
  close button of Garim's; the Windows and Linux bars end with a named
  close button that is a Tab stop; the drag area is not one; the
  viewport's minimum and maximum width are equal and only macOS keeps
  system decorations.
- A table in the window's pull request with what was seen on the Mac,
  in the Windows guest and in the Linux guest.

## More Information

- `docs/ui-spec.md` 4.3; ADR-0005 (one sentence superseded); ADR-0007
  (eframe's features).
- Lenny, a borderless egui window of the same size
  ([`desktop/src/main.rs`](https://github.com/spizganed/Lenny/blob/763f169b/desktop/src/main.rs),
  L36-38).

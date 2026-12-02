SPIKE: passes during the tray menu's modal loop (branch spike/menu-loop-passes, never merged)

Question: on Windows, while the tray icon's menu is open (and while the window
is dragged, resized or minimised), does the window still make passes, and does
a repaint asked from another thread (egui::Context::request_repaint) produce
one? Does the keeper stop and restart a running loop across a held menu?

Build: release, from this branch. Run garim-app from a console; the log goes to
standard error (tracing, INFO).

The variable GARIM_SPIKE_MENU_LOOP (read once at start-up):
  unset or empty  only the counters and the log line; the real source is used.
  contains "fake" the loop source is a fake: no camera, no model, no driver,
                  no reader watch. Its loop starts at once and stays Running
                  (a pipeline with no threads; status "starting", nothing
                  composed). Nothing is written to disk.
  contains "ask"  a thread "garim-spike-ask" calls ctx.request_repaint()
                  every 250 ms for the life of the process.
  e.g. GARIM_SPIKE_MENU_LOOP=fake or GARIM_SPIKE_MENU_LOOP=fake,ask
  (PowerShell: $env:GARIM_SPIKE_MENU_LOOP = "fake,ask")

The log line, once a second, from thread "garim-spike-log":
  spike t=<s since start> logic=<n> drawn=<n> shown=<n> asked=<n>
        phase=<keeper phase> generation=<n> starts=<n or -1>
  logic       eframe logic passes in the last second (every pass, drawn or not)
  drawn       drawn passes of a window that is not hidden, last second
  shown       calls of Keeper::shown (lease renewals), last second
  asked       request_repaint calls by the asking thread, last second
  phase       the keeper's phase now (Idle, Starting, Running, Stopping),
              read from the log thread, so it stays live with no passes
  generation  loops started so far (keeper's count), now
  starts      the fake source's start count, now; -1 without "fake"

Rows: run each with GARIM_SPIKE_MENU_LOOP=fake (control) and again with
GARIM_SPIKE_MENU_LOOP=fake,ask. Window open on the main screen; wait until
phase=Running before each row; note the t of each action.
  1. Idle 10 s.
  2. Right-click the tray icon, hold the menu open 16 s, close it (Escape or
     a click elsewhere), then 10 s more.
  3. Drag the window by its title bar for 10 s, keep moving, then release.
  4. Drag an edge of the window to resize for 10 s, keep moving, then release.
  5. Minimise the window for 10 s, then restore it.

Report for each row: the log lines covering it (before, during, after), the
per-second logic/drawn/shown/asked, the phase, and whether generation or
starts changed across the row (a change means the loop was stopped and
started again).

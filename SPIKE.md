SPIKE: passes during the tray menu's modal loop (branch spike/menu-loop-passes-2, never merged)

Built on main at 86a9c9b (#337, "on Windows a stalled interface thread no
longer ends a shown window's demand"). The spike only counts and logs; main's
keeper and window behave exactly as on main, so the rows measure main's rule.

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
  logic       eframe logic passes in the last second (every pass, drawn or
              not; each one is also a Keeper::alive report)
  drawn       drawn passes of a window that is not hidden, last second
  shown       calls of Keeper::shown (lease renewals), last second
  asked       request_repaint calls by the asking thread, last second
  phase       the keeper's phase now (Idle, Starting, Running, Stopping),
              read from the log thread, so it stays live with no passes
  generation  loops started so far (keeper's count), now
  starts      the fake source's start count, now; -1 without "fake"

Rows: run each with GARIM_SPIKE_MENU_LOOP=fake. Window open on the main view;
wait until phase=Running (generation=1, starts=1) before each row; note the t
of each action.
  1. Right-click the tray icon, hold the menu open 16 s, close it (Escape or
     a click elsewhere), then 10 s more.
     Expected under main's rule: generation and starts stay 1, phase stays
     Running throughout.
  2. Right-click the tray icon, hold the menu open 70 s, close it, then 10 s
     more.
     Expected: phase leaves Running about 60 s after the last drawn pass
     (the stall bound); a new start (generation and starts go up by one)
     when the menu closes.
  3. Minimise the window for 10 s, then restore it.
     Expected: phase goes to Idle within the second after minimising; a new
     start on restore.

Report for each row: the log lines covering it (before, during, after), the
per-second logic/drawn/shown/asked, the phase, and whether generation or
starts changed across the row (a change means the loop was stopped and
started again).

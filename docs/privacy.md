# Privacy

Garim itself sends no camera picture, no face data, no usage data and no
telemetry anywhere. What the camera sees is processed on your computer and goes only
to Garim's own window and to the virtual camera "Garim Camera" on that
computer, for the programs you point at it.

This page says what Garim does with data. It is derived from the project's
own rules (`.claude/rules/privacy-invariants.md`), against which changes to
the program are reviewed.

## What Garim looks at

Garim finds where a face is in the camera picture so that it can draw a
cover over it. It does not recognise whose face it is: it computes, stores,
compares and sends no identity data. To keep the cover on, Garim
remembers, in memory only, where a face was, until the camera's picture
starts anew; while a face is in view, where the points of its outline are,
so that the mask is drawn steadily; and, for up to a minute, the last
covered picture it sent, in which the parts of a face that the cover leaves
open can show. It writes none of this down and compares none of it with
anything. Garim covers faces for
appearance; it is not an anonymity tool.

## What leaves the computer

Only requests about updates, to GitHub (with the name lookup and the
system's certificate checks that any secure request makes):

- **The update check.** Garim asks for one signed release file of
  `github.com/ndotcom/garim`. The request carries nothing about you or your
  computer beyond what any web request carries (your address, as GitHub
  sees it). On macOS, and on Windows in a release installed by its setup
  program, Garim asks by itself about once a day, and 30 seconds after it
  starts, while **Automatic updates** is on in Settings; it is on by default
  and can be switched off there. On macOS, a Garim that a program started
  by opening Garim Camera asks nothing until you open its window. On Linux, and in
  any other copy on Windows, Garim asks only when you press **Check now**.
- **The update's download.** On macOS and Windows, when a newer version is
  found, Garim fetches the one file that the verified release file names,
  from the same GitHub release: when you press **Install now**, or by
  itself while **Automatic updates** is on (on macOS; on Windows in a
  release installed by its setup program, where Garim then says so for 8
  seconds when its window is next opened and starts that setup program).
  Nothing is downloaded on Linux.

Nothing is stored about when a check was made. GitHub's handling of these
requests is described in GitHub's own privacy statement.

One more request can be made outside the app: the Windows setup program
fetches Microsoft's Visual C++ runtime from Microsoft's own address, only
when that runtime is missing and only when you press the button for it.
That request follows Microsoft's redirect and Windows' proxy settings,
which may look up a proxy script on your network, and its certificate
checks may contact the certificate issuers.

Garim has no telemetry, no crash reporter and no account. When it starts
it switches off core dumps (on Windows, it keeps its memory out of the
system's error reports); a crash report made by the system itself may
still hold part of Garim's memory and is handled by your system's own
settings.

## What is kept on the computer

- No camera picture, no part of one and no face position is written to
  disk or to a log.
- Your settings, in Garim's configuration folder. One of them is the camera
  you chose, kept as the system's identifier and name for that camera.
- If you choose a picture of your own as a cover, the cover Garim makes
  from it (`own-cover.png` in the configuration folder).
- A downloaded update and, on macOS, the unpacked new version and the
  previous version of Garim, in Garim's update folder, until a later start
  clears them.
- On macOS, while the background effect's larger model is used, a compiled
  copy of that bundled model in Garim's cache folder. It holds the model
  and nothing of yours. Apple's runtime keeps a cache of its own for the
  same compiled model. Neither is removed when Garim is dragged to the bin.
- On Windows, a log: at most three files of 1 MB in `logs` inside Garim's
  configuration folder (`%LOCALAPPDATA%\garim\logs`). It holds the fixed
  words and numbers Garim logs about itself (that it started, that a
  camera's close did not return, and the like), each record with its time:
  so the file shows WHEN Garim's window was opened and when its camera
  was started and stopped, for as far back as three megabytes of lines
  reach (weeks to months of ordinary use). Each file begins with one
  line that says which Garim wrote it: its version, the processor type
  and how many of its start-up protection steps failed. It holds nothing
  else: never a picture, a face's position, a file path under your
  folder or a name.
  Only the running Garim writes it; another program on your computer can
  read it, and could add lines to it. It stays after uninstalling; to
  remove it, quit Garim first and then delete that folder: while Garim
  runs, a deleted `logs` folder (and the `garim` folder above it) is
  made again within about a minute, holding only the log.
  On macOS and Linux Garim writes no log file. Everywhere its log lines
  also go to the standard error stream; the camera extension's lines
  (macOS) go to the system log, and the camera filter's (Windows) to the
  debugger output. None holds a picture.
- On Linux, if you switch on the setting that lets a program's use of Garim
  Camera start Garim, one autostart entry.

## Changes

A change that would send or keep more than this page says needs a recorded
decision of the project and the maintainer's approval first.

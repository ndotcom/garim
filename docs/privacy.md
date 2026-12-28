# Privacy

Garim sends no camera picture, no face data, no usage data and no telemetry
anywhere. What the camera sees is processed on your computer and goes only
to the virtual camera "Garim Camera" on that computer, for the programs you
point at it.

This page says what Garim does with data. It is derived from the project's
own rules (`.claude/rules/privacy-invariants.md`), which every change is
reviewed against.

## What Garim looks at

Garim finds where a face is in the camera picture so that it can draw a
cover over it. It does not recognise whose face it is: it computes, stores,
compares and sends no identity data, and it has no feature that remembers a
face. Garim covers faces for appearance; it is not an anonymity tool.

## What leaves the computer

Only requests about updates, all to GitHub:

- **The update check.** Garim asks for one signed release file of
  `github.com/ndotcom/garim`. The request carries nothing about you or your
  computer beyond what any web request carries (your address, as GitHub
  sees it). On macOS, and on Windows in a release installed by its setup
  program, Garim asks by itself about once a day, and 30 seconds after it
  starts, while **Automatic update** is on in Settings; it is on by default
  and can be switched off there. A Garim that a program started by opening
  Garim Camera asks nothing until you open its window. On Linux, and in
  any other copy on Windows, Garim asks only when you press **Check now**.
- **The update's download.** When a newer version is found, Garim fetches
  the one file that the verified release file names, from the same GitHub
  release: when you press **Install now**, or by itself while **Automatic
  update** is on.

Nothing is stored about when a check was made. GitHub's handling of these
requests is described in GitHub's own privacy statement.

One more request can be made outside the app: the Windows setup program
fetches Microsoft's Visual C++ runtime from Microsoft's own address, only
when that runtime is missing and only when you press the button for it.

Garim has no telemetry, no crash reporting and no account.

## What is kept on the computer

- No camera picture, no part of one and no face position is written to
  disk or to a log.
- Your settings, in Garim's configuration folder. One of them is the camera
  you chose, kept as the system's identifier and name for that camera.
- If you choose a picture of your own as a cover, the cover Garim makes
  from it (`own-cover.png` in the configuration folder).
- A downloaded update, in Garim's cache folder, until it is installed or
  cleared at a later start.
- On macOS, while the background effect's larger model is used, a compiled
  copy of that bundled model in Garim's cache folder. It holds the model
  and nothing of yours.
- On Linux, if you switch on the setting that lets a program's use of Garim
  Camera start Garim, one autostart entry.

## Changes

A change that would send or keep more than this page says needs a recorded
decision of the project and the maintainer's approval first, and this page
changes with it.

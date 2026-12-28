# Updates

How Garim updates itself. Back to the [README](../README.md).

Garim updates itself, and this is **on by default**, also on a fresh
install before you have opened Settings. About once a day, and shortly after
it starts, Garim asks GitHub whether a newer version exists; GitHub and the
services that vouch for its certificate can see your computer's IP address,
and your network's name service can see which site is asked. Garim sends no identifier and nothing about you or your camera.
A Garim that an app started on macOS asks nothing until you open its
window.

- What it downloads is checked against release information signed with
  Garim's update key before it is used. On macOS the new app must also be
  signed by the same developer and notarised by Apple. The Windows Setup is
  not signed in this release; it is checked against the signed release
  information only.
- On macOS a new version is installed while Garim's window is closed and no
  app has used Garim Camera for five minutes.
- On Windows, when you open Garim's window and no app is using Garim
  Camera, a row over the preview says "Installing 0.1.1 in a moment." (with
  the new version's number) for eight seconds, with **Skip this version**;
  then Setup starts and Windows asks for administrator rights. Garim closes
  for Setup, which starts it again afterwards. Each version is tried by itself
  once; if it was not installed and Garim still runs, the strip under the
  picture says "The update was not installed. Settings, then Version, says
  what to do", and the Version screen offers **Install now**. This was measured
  for a user who is an administrator of the PC, also with Windows 11's
  Administrator protection on; it has not been tried for a standard user
  who approves with an administrator's password.
  If an upgrade fails half-way, Setup does not put the old version back:
  install Garim again from the releases page.
- To turn it off: Settings > Automatic updates > Off. "Check now" under
  Version still works.

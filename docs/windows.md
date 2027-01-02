# Garim on Windows: what to know

What to know when Garim runs on Windows. Installing it is described in the
[README](../README.md#download).

- **Garim needs OpenGL 2.0.** On a computer whose graphics driver does not
  provide it (a PC without its graphics driver, some virtual machines, some
  remote-desktop sessions), Garim says that it cannot open its window and
  does not run; Garim Camera then shows only its picture for "Garim is not
  running" ([README](../README.md#what-it-does)).
  Updating the graphics driver, or turning on the virtual machine's 3D
  acceleration, may fix it.
- **If the window opens but stays empty or black**, the graphics driver is
  not showing what Garim draws. Install the current driver from the maker
  of your graphics hardware or of your PC, restart Windows and start Garim
  again. Garim still runs meanwhile: quit it from its icon in the
  notification area (if an app is using Garim Camera, stop the video in
  that app first: Garim's question about quitting would appear in the
  window you cannot see). If the window stays empty with a current driver,
  please tell us the graphics hardware and the driver's version in an
  issue.
- **Setup's buttons can be off the screen.** On a screen 768 pixels high
  (1366x768, for example) with the display scaling at 150 %, Setup's window
  is taller than the screen and its buttons lie under the taskbar: press
  Enter to install or Esc to cancel. At 125 % and 100 % the buttons show.
- **Closing Garim's window hides it to the notification area.** Garim keeps
  running there, and an app that opens Garim Camera gets Garim's picture
  (nothing is started for an app while the screen is locked). With no app
  reading, the camera is released when the window is hidden, and when the
  screen is locked. An app left
  reading Garim Camera keeps your camera on for as long as it reads; the
  tray icon shows it. For the first seconds after Garim starts, until
  Windows has confirmed the tray icon, closing the window quits Garim
  instead.
- While the window is minimised, closed to the notification area, or shows
  Settings, Help or a screen opened from Settings, and until Windows has
  confirmed the tray icon, **Show as is** and **Off** are not used: soon
  **Blur the whole picture** is used in place of **Show as is**, and faces
  are covered in place of **Off**.
- A left click on the tray icon opens the window; a right click opens the
  menu.
- ARM64 PCs are not supported in 0.1.0: Setup refuses them.
- **What was and was not tried before this release.** Setup was built and
  tested on GitHub's Windows machines and looked at in a Windows 11
  virtual machine on ARM64 (the x64 program under emulation, on the virtual
  machine's own graphics). There Edge, Firefox and Zoom listed Garim Camera
  and showed its picture, with nobody in view; hiding the window and
  locking the screen released the camera within about a second; and Setup's
  first page was opened in each of its eleven languages. The project has not run
  Garim on an x64 PC or on Windows 10, so no graphics driver of Intel, AMD
  or NVIDIA has been seen to draw Garim's window; nor with a standard
  (non-administrator) account, with Teams, or with a covered face seen in
  a meeting app on Windows.
  <!-- pending: restated when an x64 PC has run the released files -->
- To remove Garim, use **Installed apps** (Windows 11) or **Apps &
  features** (Windows 10) in Windows Settings. The uninstaller refuses while
  Garim or an app using Garim Camera is running, and names the programs; it
  leaves your settings file.

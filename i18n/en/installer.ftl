# The sentences of Garim's Windows installer. The app never shows them:
# platform/windows/scripts/installer_messages.ps1 turns them into the
# installer's messages when it is built, and accepts only one-line
# messages: no attribute, no percent sign, and no placeable except
# { $names } (the programs found holding Garim's files) in
# installer-in-use-named and installer-in-use-named-more, once each.
# installer-registration-failed is appended to the installer's own error.
# installer-needs-x64 and installer-needs-arm64, one per Setup, replace
# Inno Setup's own sentence for a computer that Setup refuses before it
# starts (the wrong processor, a 32-bit Windows, or a Windows older than
# the least it supports).

# draft (Windows installer): not yet confirmed by the maintainer
installer-no-close-applications = Garim's Setup does not close other programs. Run it again without the option (/CLOSEAPPLICATIONS) or settings file that tells it to close them.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim is open. Quit it from its tray icon and try again.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Programs using Garim Camera: { $names }. Close all windows of each one and try again. If this message comes back, wait a minute and try again.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Programs using Garim Camera: { $names } and others. Close all windows of each one and try again. If this message comes back, wait a minute and try again.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = A program in another account is using Garim Camera. Sign that account out, or close its browser and meeting apps, and try again.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim, or an app that has used a camera since it was opened (a browser or a meeting app), is still open. Close all of its windows and try again. If this message comes back, wait a minute and try again. Garim may also be running in another account.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = A newer version of Garim is already installed. Remove it first to install this version.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim installs only into its own folder under Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = The Garim folder has unusual permissions. Remove the folder and run Setup again.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Garim's Setup needs 64-bit Windows 10 version 21H2 or later on an Intel or AMD processor (x64). This computer does not meet that.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Garim's Setup for Arm needs Windows 11 on an Arm processor (ARM64). This computer does not meet that.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = See the README if this version of Garim is not signed.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Your settings were kept.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Open Garim from the Start menu.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim needs the Microsoft Visual C++ runtime, a free component made by Microsoft that this computer does not have yet, or has an older version of. It is installed once per computer. Download it from the address below and install it, then run Garim's Setup again.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Download and install
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = This downloads the Microsoft Visual C++ runtime from Microsoft, at the address above, and installs it. It is Microsoft's software and comes under Microsoft's terms.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Downloading from Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Microsoft's installer is running...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = The runtime is installed. Press Install to go on.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = The runtime is installed. Press Install to go on, and restart Windows before you open Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Another installation was running, or Microsoft's installer was closed. Wait a moment and press the button again.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = The runtime could not be downloaded or installed. Install it yourself from the address above, then press Install.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = The runtime is not installed yet. Use the button above, or install it yourself from the address above, then press Install.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = The runtime is not installed yet. Install it yourself from the address above, then press Install.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim needs the Microsoft Visual C++ runtime, a free component made by Microsoft that this computer does not have yet, or has an older version of. It is installed once per computer.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = What Setup does
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Read this before anything is installed.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = Setup installs Garim into its own folder under Program Files and adds it to the Start menu, for every user of this computer.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = It registers a camera named Garim Camera for every user of this computer. Apps that list cameras can then show it.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = To remove all of this, uninstall Garim from Windows' list of installed apps, under Settings > Apps. The folder with your Garim settings is kept.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = With automatic updates on, which is how it starts out, Garim asks GitHub whether a newer version exists, shortly after it starts and about once a day while it runs. It downloads a newer version by itself and, after saying so in its window, starts that version's Setup. Windows then asks you to allow it.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = These requests carry nothing about you or this computer beyond what any request carries: GitHub sees your network address, and a download shows that this copy is not the newest. To switch all of this off, open Settings in Garim and turn Automatic updates off. The privacy statement:

# The sentences of Garim's Windows installer. The app never shows them:
# platform/windows/scripts/installer_messages.ps1 turns them into the
# installer's messages when it is built, and accepts only one-line
# messages: no attribute, no percent sign, and no placeable except
# { $names } (the programs found holding Garim's files) in
# installer-in-use-named and installer-in-use-named-more, once each.
# installer-registration-failed is appended to the installer's own error.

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
installer-registration-failed = See the README if this version of Garim is not signed.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Your settings were kept.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Open Garim from the Start menu.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim needs the Microsoft Visual C++ runtime, a free component made by Microsoft that this computer does not have yet, or has an older version of. It is installed once per computer. Download it from the address below and install it, then run Garim's Setup again.

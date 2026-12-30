# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = I recently went on a blind date with someone special—someone I really hope things work out with. Not long ago, she mentioned that wearing a mask through seven hours of video classes every day was really taking a toll on her skin.
about-readme-2 = I kept wondering what I could do to help. Since writing code is pretty much the only thing I’m good at, I decided to build this myself. I figured it might make things a little easier if it looked like you were wearing a mask on screen without actually having to put one on.
about-readme-3 = Knowing there are probably others dealing with the same problem, I decided to make it free for everyone. Instead of paying a fee, if this tool helps you out even a little, please take a moment to wish us luck. Enjoy!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Made by
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Name
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Nickname
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = I build websites and applications and do consulting. Development enquiries are always welcome.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Homepage
# draft (A4-6): not yet confirmed by the maintainer
about-email = Email
# draft (A4-6): not yet confirmed by the maintainer
about-version = Version

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Check now
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Pressing this asks GitHub once whether a newer version exists. GitHub and the services that vouch for its certificate can see this computer's IP address, and the network's name service can see which site is asked.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim asks GitHub about once a day whether a newer version exists. GitHub and the services that vouch for its certificate can see this computer's IP address, and the network's name service can see which site is asked. You can turn this off in Settings.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = This copy of Garim does not check by itself.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = This copy of Garim cannot update itself. Quit Garim, open the Garim disk image you downloaded, drag Garim from it into the Applications folder (replace the one there), then open it from there.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Checking for updates…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = You have the latest version
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = A new version is available: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Could not check
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = This Garim is too old to read the update details. See the releases page.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Releases page
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim keeps a log of what it did, with times and no pictures. If you report a problem, the files in this folder help.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Open the log folder

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Install now
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = A new version is available: { $version }. Garim cannot install it on this Mac.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = A new version is available: { $version }. It can be installed once Garim Camera is turned on.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = A new version is available: { $version }. Garim cannot be changed where it is.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = A new version is available: { $version }. This copy of Garim cannot install new versions.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = A new version is available: { $version }. Press Install now to download and install it.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Downloading the new version: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = The new version is downloaded: { $version }. When Garim's window is closed and no app is using the camera, Garim tries to install it.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = The new version is downloaded: { $version }. Press Install now to install it.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = The new version is downloaded: { $version }. Press Install now to install it. Otherwise, when Garim's window is next opened and no program is using Garim Camera, Garim says so and then tries to install it.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = The new version is downloaded: { $version }. It cannot be installed while an app is using the camera.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Installing: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Could not install: { $version }. When Garim is restarted, Garim tries again.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Could not install: { $version }. After Garim is restarted, it can be installed again.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Could not install: { $version }. Please download it from the releases page.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Could not download the new version: { $version }. Garim tries again later.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Could not download the new version: { $version }. Press Install now to try again.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Could not download the new version: { $version }. Please download it from the releases page.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Leaving this screen stops the installation.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim is starting the installer. Windows will ask for your approval.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = A program is using Garim Camera, so Garim stays open and the installer will stop without installing.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = A program is using Garim Camera. Close it, then install.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = The update could not be installed. Quit Garim and run the installer from the releases page; if a program is using Garim Camera, close it first.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = The update was not installed.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim was updated to { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = The update could not be installed because a program was using Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = The update did not finish. Run the installer from the releases page.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = The update did not finish.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = Installing { $version } in a moment.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Skip this version
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Please install Garim again
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = The update could not be finished. Please download Garim from the releases page and install it again. Garim quits when this window is closed.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = The update was interrupted
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garim may or may not still be in place. If Garim does not start, please download it from the releases page and install it again. Garim quits when this window is closed.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Open-source licences
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim is released under the GNU General Public License, version 3 or later, and comes with no warranty. The parts it includes keep their own licences.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim is free software: you may share and change it under the GNU General Public License, version 3 or any later version. It comes with no warranty.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = The parts listed below keep their own licences. Garim's own licence text comes with Garim; the GNU General Public License can also be read at { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Read the full GPL
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = What ships in Garim
# A name.
licences-yunet = YuNet
# A name.
licences-face-landmarks = MediaPipe Face Landmarker
# A name.
licences-selfie-landscape = MediaPipe Selfie Segmenter (landscape)
# A name.
licences-selfie-multiclass = MediaPipe Selfie Multiclass
# A name.
licences-onnx-runtime = ONNX Runtime
# A licence line in words; keep the identifier as it is.
# draft (licences screen): not yet confirmed by the maintainer
licences-onnx-runtime-licence = MIT, with the notices of the parts it includes
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT for the icons from Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 or MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Default background images
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Generated with OpenAI image generation; GPL-3.0-or-later, to the extent they are subject to copyright
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Public domain
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = The Rust libraries Garim is built with
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Their own licences

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License

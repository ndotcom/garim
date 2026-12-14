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
about-story = Why Garim was made

# The maker's note: ui-spec 7.1's English source text, split into the
# Korean's three paragraphs. Keep its plain, spoken tone; do not embellish.
about-story-1 = I met someone on a blind date. She sits through seven hours of online classes a day, and wearing a mask the whole time was giving her skin trouble.
about-story-2 = It stayed with me. I thought: what if she did not have to wear one, as long as the screen showed one? So I made Garim.
about-story-3 = Others must have the same trouble, so it is free for anyone. I hope it helps.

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
about-update-releases = Open the releases page

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Open-source licences
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim is released under the GNU General Public License, version 3 or later, and comes with no warranty. The parts it includes keep their own licences.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, then what ships in Garim, one entry per work. A work's name is
# its own and the same in every language; the licence names and the
# attribution lines are quotations kept in the code, not here. The address
# enters as an argument and is shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim is free software: you may share and change it under the GNU General Public License, version 3 or any later version. It comes with no warranty.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = The parts listed below keep their own licences. Garim's own licence text comes with Garim; the GNU General Public License can also be read at { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = What ships in Garim
# A name.
licences-yunet = YuNet
# draft (licences screen): not yet confirmed by the maintainer
licences-yunet-purpose = Finds faces in the picture
# A name.
licences-face-landmarks = MediaPipe Face Landmarker
# draft (licences screen): not yet confirmed by the maintainer
licences-face-landmarks-purpose = Fits the mask to the face
# A name.
licences-selfie-landscape = MediaPipe Selfie Segmenter (landscape)
# draft (licences screen): not yet confirmed by the maintainer
licences-selfie-landscape-purpose = Tells the person from the background
# A name.
licences-selfie-multiclass = MediaPipe Selfie Multiclass
# draft (licences screen): not yet confirmed by the maintainer
licences-selfie-multiclass-purpose = Tells the person from the background
# A name.
licences-onnx-runtime = ONNX Runtime
# draft (licences screen): not yet confirmed by the maintainer
licences-onnx-runtime-purpose = Runs the models
# A licence line in words; keep the identifier as it is.
# draft (licences screen): not yet confirmed by the maintainer
licences-onnx-runtime-licence = MIT, with the notices of the parts it includes
# A name.
licences-pretendard = Pretendard
# draft (licences screen): not yet confirmed by the maintainer
licences-pretendard-purpose = The window's typeface
# A name.
licences-noto-emoji = Noto Emoji
# draft (licences screen): not yet confirmed by the maintainer
licences-noto-emoji-purpose = The emoji that cover a face
# A name.
licences-lucide = Lucide
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-purpose = The window's icons
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT for the icons from Feather
# A name.
licences-mediapipe = MediaPipe
# draft (licences screen): not yet confirmed by the maintainer
licences-mediapipe-purpose = The face's geometry and code adapted from it
# A name.
licences-seed = SEED Design
# draft (licences screen): not yet confirmed by the maintainer
licences-seed-purpose = The window's colours, type and spacing
# A name.
licences-fluent-pseudo = fluent-pseudo
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-purpose = The accents of the test language
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 or MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-photographs = Background photographs
# The three titles are the picker's own (controls.ftl); keep them equal.
# draft (licences screen): not yet confirmed by the maintainer
licences-photographs-purpose = Living room photo, Sea and Lake among the background pictures
# A licence line in words; keep "CC0 1.0" and "Wikimedia Commons" as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-photographs-licence = CC0 1.0, as published on Wikimedia Commons
# A name.
licences-libdshowcapture = libdshowcapture
# draft (licences screen): not yet confirmed by the maintainer
licences-libdshowcapture-purpose = Part of the Windows camera filter
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-purpose = Part of the Windows camera filter
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Public domain
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-inno-setup-purpose = The uninstaller it leaves installed
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = The Rust libraries Garim is built with
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-purpose = Their names and licence texts are in the licences page packaged with Garim's releases
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Their own licences

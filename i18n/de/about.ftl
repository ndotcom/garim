### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Vor Kurzem hatte ich ein Blind Date mit einem besonderen Menschen – jemandem, bei dem ich wirklich hoffe, dass es klappt. Vor nicht allzu langer Zeit erzählte sie mir, dass ihre Haut ziemlich darunter leidet, jeden Tag sieben Stunden Videounterricht lang eine Maske zu tragen.
about-readme-2 = Ich habe mich immer wieder gefragt, was ich tun könnte, um ihr zu helfen. Da Programmieren so ziemlich das Einzige ist, was ich gut kann, habe ich beschlossen, das selbst zu bauen. Ich dachte, es könnte die Sache ein bisschen leichter machen, wenn es auf dem Bildschirm so aussieht, als trüge man eine Maske, ohne dass man wirklich eine aufsetzen muss.
about-readme-3 = Weil es bestimmt noch andere mit demselben Problem gibt, habe ich beschlossen, es für alle kostenlos zu machen. Statt einer Gebühr: Wenn Ihnen dieses Tool auch nur ein bisschen hilft, nehmen Sie sich bitte einen Moment und drücken Sie uns die Daumen. Viel Freude damit!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Erstellt von
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Name
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Nickname
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Ich entwickle Websites und Anwendungen und biete Beratung an. Anfragen zur Entwicklung sind jederzeit willkommen.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Website
# draft (A4-6): not yet confirmed by the maintainer
about-email = E-Mail
# draft (A4-6): not yet confirmed by the maintainer
about-version = Version

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Jetzt prüfen
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Ein Klick hierauf fragt GitHub einmal, ob es eine neuere Version gibt. GitHub und die Zertifizierungsstellen seines Zertifikats können die IP-Adresse dieses Computers sehen, und der DNS-Server des Netzwerks kann sehen, welche Website angefragt wird.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim fragt GitHub etwa einmal täglich, ob es eine neuere Version gibt. GitHub und die Zertifizierungsstellen seines Zertifikats können die IP-Adresse dieses Computers sehen, und der DNS-Server des Netzwerks kann sehen, welche Website angefragt wird. Sie können das in den Einstellungen ausschalten.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Diese Kopie von Garim sucht nicht selbstständig nach Updates.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Diese Kopie von Garim kann sich nicht selbst aktualisieren. Beenden Sie Garim, öffnen Sie das heruntergeladene Image von Garim, ziehen Sie Garim daraus in den Ordner „Programme“ (und ersetzen Sie die dort vorhandene Kopie) und öffnen Sie es dann von dort.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Suche nach Updates …
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = Sie haben die neueste Version
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Eine neue Version ist verfügbar: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Prüfung nicht möglich
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Diese Version von Garim ist zu alt, um die Update-Angaben zu lesen. Sehen Sie auf der Release-Seite nach.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Release-Seite
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim protokolliert, was es getan hat, mit Zeitangaben und ohne Bilder. Wenn Sie ein Problem melden, helfen die Dateien in diesem Ordner.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Protokollordner öffnen

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Jetzt installieren
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Eine neue Version ist verfügbar: { $version }. Garim kann sie auf diesem Mac nicht installieren.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Eine neue Version ist verfügbar: { $version }. Sie kann installiert werden, sobald Garim Camera eingeschaltet ist.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Eine neue Version ist verfügbar: { $version }. Garim kann an seinem jetzigen Ort nicht geändert werden.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Eine neue Version ist verfügbar: { $version }. Diese Kopie von Garim kann keine neuen Versionen installieren.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Eine neue Version ist verfügbar: { $version }. Klicken Sie auf „Jetzt installieren“, um sie herunterzuladen und zu installieren.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Die neue Version wird heruntergeladen: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = Die neue Version ist heruntergeladen: { $version }. Wenn das Fenster von Garim geschlossen ist und keine App die Kamera verwendet, versucht Garim, sie zu installieren.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = Die neue Version ist heruntergeladen: { $version }. Klicken Sie auf „Jetzt installieren“, um sie zu installieren.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = Die neue Version ist heruntergeladen: { $version }. Klicken Sie auf „Jetzt installieren“, um sie zu installieren. Andernfalls weist Garim beim nächsten Öffnen seines Fensters darauf hin, sofern keine App Garim Camera verwendet, und versucht dann, sie zu installieren.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = Die neue Version ist heruntergeladen: { $version }. Sie kann nicht installiert werden, solange eine App die Kamera verwendet.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Wird installiert: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Installation fehlgeschlagen: { $version }. Nach einem Neustart von Garim versucht Garim es erneut.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Installation fehlgeschlagen: { $version }. Nach einem Neustart von Garim kann sie erneut installiert werden.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Installation fehlgeschlagen: { $version }. Bitte laden Sie sie von der Release-Seite herunter.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Die neue Version konnte nicht heruntergeladen werden: { $version }. Garim versucht es später erneut.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Die neue Version konnte nicht heruntergeladen werden: { $version }. Klicken Sie auf „Jetzt installieren“, um es erneut zu versuchen.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Die neue Version konnte nicht heruntergeladen werden: { $version }. Bitte laden Sie sie von der Release-Seite herunter.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Wenn Sie diesen Bildschirm verlassen, wird die Installation abgebrochen.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim startet das Installationsprogramm. Windows wird Sie um Ihre Zustimmung bitten.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Eine App verwendet Garim Camera, daher bleibt Garim geöffnet, und das Installationsprogramm wird ohne Installation beendet.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Eine App verwendet Garim Camera. Schließen Sie sie und installieren Sie dann.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Das Update konnte nicht installiert werden. Beenden Sie Garim und führen Sie das Installationsprogramm von der Release-Seite aus; verwendet eine App Garim Camera, schließen Sie sie zuerst.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = Das Update wurde nicht installiert.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim wurde auf { $version } aktualisiert.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Das Update konnte nicht installiert werden, weil eine App Garim Camera verwendet hat.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = Das Update wurde nicht abgeschlossen. Führen Sie das Installationsprogramm von der Release-Seite aus.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = Das Update wurde nicht abgeschlossen.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = { $version } wird gleich installiert.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Überspringen
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Bitte installieren Sie Garim erneut
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Das Update konnte nicht abgeschlossen werden. Bitte laden Sie Garim von der Release-Seite herunter und installieren Sie es erneut. Garim wird beendet, wenn dieses Fenster geschlossen wird.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = Das Update wurde unterbrochen
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Es ist unklar, ob Garim noch vorhanden ist. Wenn Garim nicht startet, laden Sie es bitte von der Release-Seite herunter und installieren Sie es erneut. Garim wird beendet, wenn dieses Fenster geschlossen wird.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Open-Source-Lizenzen
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim wird unter der GNU General Public License, Version 3 oder neuer, veröffentlicht und ohne jede Gewährleistung bereitgestellt. Die enthaltenen Bestandteile behalten ihre eigenen Lizenzen.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim ist freie Software: Sie dürfen es unter der GNU General Public License, Version 3 oder einer späteren Version, weitergeben und verändern. Es wird ohne jede Gewährleistung bereitgestellt.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Die unten aufgeführten Bestandteile behalten ihre eigenen Lizenzen. Der Lizenztext von Garim liegt Garim bei; die GNU General Public License ist auch unter { $address } zu lesen.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Vollständige GPL lesen
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Was in Garim enthalten ist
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
licences-onnx-runtime-licence = MIT, mit den Hinweisen der enthaltenen Bestandteile
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT für die Symbole aus Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 oder MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Standard-Hintergrundbilder
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Mit der Bildgenerierung von OpenAI erstellt; GPL-3.0-or-later, soweit sie dem Urheberrecht unterliegen
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Gemeinfrei
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Die Rust-Bibliotheken, mit denen Garim gebaut wird
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Ihre eigenen Lizenzen

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License

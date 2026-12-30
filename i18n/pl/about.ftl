### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Niedawno byłem na randce w ciemno z kimś wyjątkowym – z kimś, z kim bardzo chciałbym, żeby nam się ułożyło. Jakiś czas temu wspomniała, że noszenie maski przez siedem godzin zajęć online każdego dnia naprawdę niszczy jej skórę.
about-readme-2 = Ciągle zastanawiałem się, jak mógłbym pomóc. Ponieważ pisanie kodu to właściwie jedyna rzecz, w której jestem dobry, postanowiłem sam to zbudować. Pomyślałem, że byłoby jej choć trochę łatwiej, gdyby na ekranie wyglądała, jakby nosiła maskę, choć wcale nie musiałaby jej zakładać.
about-readme-3 = Wiedząc, że inni pewnie mają ten sam problem, postanowiłem udostępnić to narzędzie wszystkim za darmo. Zamiast opłaty: jeśli to narzędzie choć trochę Ci pomoże, poświęć chwilę, by życzyć nam szczęścia. Miłego korzystania!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Autor
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Imię i nazwisko
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Pseudonim
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Tworzę strony internetowe i aplikacje oraz zajmuję się doradztwem. Zapytania o projekty programistyczne są zawsze mile widziane.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Strona internetowa
# draft (A4-6): not yet confirmed by the maintainer
about-email = E-mail
# draft (A4-6): not yet confirmed by the maintainer
about-version = Wersja

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Sprawdź teraz
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Gdy klikniesz ten przycisk, Garim jeden raz zapyta GitHub, czy istnieje nowsza wersja. GitHub i urzędy certyfikacji, które poręczają za jego certyfikat, mogą zobaczyć adres IP tego komputera, a serwer DNS sieci może zobaczyć, o którą witrynę pyta ten komputer.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim mniej więcej raz dziennie pyta GitHub, czy istnieje nowsza wersja. GitHub i urzędy certyfikacji, które poręczają za jego certyfikat, mogą zobaczyć adres IP tego komputera, a serwer DNS sieci może zobaczyć, o którą witrynę pyta ten komputer. Możesz to wyłączyć w Ustawieniach.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Ta kopia aplikacji Garim nie sprawdza aktualizacji sama.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Ta kopia aplikacji Garim nie może sama się zaktualizować. Zakończ Garim, otwórz pobrany obraz dysku aplikacji Garim, przeciągnij Garim z niego do folderu Aplikacje (zastępując kopię, która tam jest), a potem otwórz go stamtąd.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Sprawdzanie aktualizacji…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = Masz najnowszą wersję
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Dostępna jest nowa wersja: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Nie udało się sprawdzić
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Ta wersja aplikacji Garim jest zbyt stara, by odczytać informacje o aktualizacji. Zajrzyj na stronę wydań.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Strona wydań
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim zapisuje w dzienniku, co robił, z godziną każdej czynności i bez żadnych obrazów. Jeśli zgłaszasz problem, pliki z tego folderu będą pomocne.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Otwórz folder dzienników

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Zainstaluj teraz
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Dostępna jest nowa wersja: { $version }. Garim nie może jej zainstalować na tym Macu.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Dostępna jest nowa wersja: { $version }. Będzie można ją zainstalować po włączeniu kamery Garim Camera.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Dostępna jest nowa wersja: { $version }. Garim nie może zostać zmieniony w swojej obecnej lokalizacji.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Dostępna jest nowa wersja: { $version }. Ta kopia aplikacji Garim nie może instalować nowych wersji.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Dostępna jest nowa wersja: { $version }. Kliknij „Zainstaluj teraz”, aby ją pobrać i zainstalować.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Pobieranie nowej wersji: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = Nowa wersja została pobrana: { $version }. Gdy okno aplikacji Garim jest zamknięte i żadna aplikacja nie używa kamery, Garim próbuje ją zainstalować.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = Nowa wersja została pobrana: { $version }. Kliknij „Zainstaluj teraz”, aby ją zainstalować.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = Nowa wersja została pobrana: { $version }. Kliknij „Zainstaluj teraz”, aby ją zainstalować. W przeciwnym razie przy następnym otwarciu okna aplikacji Garim, jeśli żadna aplikacja nie będzie używać kamery Garim Camera, Garim najpierw Cię uprzedzi, a potem spróbuje ją zainstalować.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = Nowa wersja została pobrana: { $version }. Nie można jej zainstalować, dopóki jakaś aplikacja używa kamery.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Instalowanie: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Nie udało się zainstalować: { $version }. Gdy Garim zostanie uruchomiony ponownie, spróbuje jeszcze raz.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Nie udało się zainstalować: { $version }. Po ponownym uruchomieniu aplikacji Garim będzie można ją zainstalować jeszcze raz.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Nie udało się zainstalować: { $version }. Pobierz ją ze strony wydań.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Nie udało się pobrać nowej wersji: { $version }. Garim spróbuje ponownie później.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Nie udało się pobrać nowej wersji: { $version }. Kliknij „Zainstaluj teraz”, aby spróbować ponownie.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Nie udało się pobrać nowej wersji: { $version }. Pobierz ją ze strony wydań.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Opuszczenie tego ekranu zatrzyma instalację.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim uruchamia instalator. System Windows poprosi o Twoją zgodę.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Jakaś aplikacja używa kamery Garim Camera, więc Garim pozostaje otwarty, a instalator zakończy działanie bez instalowania.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Jakaś aplikacja używa kamery Garim Camera. Zamknij ją, a potem zainstaluj aktualizację.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Nie udało się zainstalować aktualizacji. Zakończ Garim i uruchom instalator ze strony wydań; jeśli jakaś aplikacja używa kamery Garim Camera, najpierw ją zamknij.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = Aktualizacja nie została zainstalowana.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim został zaktualizowany do wersji { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Nie udało się zainstalować aktualizacji, ponieważ jakaś aplikacja używała kamery Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = Aktualizacja nie została ukończona. Uruchom instalator ze strony wydań.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = Aktualizacja nie została ukończona.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = Za chwilę instalacja wersji { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Pomiń
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Zainstaluj Garim ponownie
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Nie udało się ukończyć aktualizacji. Pobierz Garim ze strony wydań i zainstaluj go ponownie. Garim zakończy działanie po zamknięciu tego okna.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = Aktualizacja została przerwana
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garim może nadal być na swoim miejscu, ale nie musi. Jeśli Garim się nie uruchamia, pobierz go ze strony wydań i zainstaluj ponownie. Garim zakończy działanie po zamknięciu tego okna.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Licencje open source
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim jest udostępniany na licencji GNU General Public License w wersji 3 lub nowszej i nie jest objęty żadną gwarancją. Dołączone do niego składniki zachowują własne licencje.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim jest wolnym oprogramowaniem: możesz go rozpowszechniać i modyfikować na warunkach licencji GNU General Public License w wersji 3 lub dowolnej późniejszej. Nie jest objęty żadną gwarancją.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Wymienione poniżej składniki zachowują własne licencje. Tekst licencji aplikacji Garim jest do niej dołączony; licencję GNU General Public License można też przeczytać pod adresem { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Przeczytaj pełny tekst licencji GPL
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Co zawiera Garim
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
licences-onnx-runtime-licence = MIT, z informacjami o dołączonych składnikach
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT dla ikon pochodzących z Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 lub MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Domyślne obrazy tła
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Wygenerowane za pomocą generatora obrazów OpenAI; GPL-3.0-or-later w zakresie, w jakim podlegają prawu autorskiemu
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Domena publiczna
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Biblioteki Rust użyte do zbudowania aplikacji Garim
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Własne licencje

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License

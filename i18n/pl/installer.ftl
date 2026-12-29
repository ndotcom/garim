### Machine-made translation, not read by a native speaker. Corrections are welcome.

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
installer-no-close-applications = Instalator aplikacji Garim nie zamyka innych aplikacji. Uruchom go ponownie bez opcji (/CLOSEAPPLICATIONS) lub pliku ustawień, które każą mu je zamknąć.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim jest otwarty. Zakończ go za pomocą jego ikony w zasobniku systemowym i spróbuj ponownie.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Aplikacje używające kamery Garim Camera: { $names }. Zamknij wszystkie okna każdej z nich i spróbuj ponownie. Jeśli ten komunikat wróci, odczekaj minutę i spróbuj ponownie.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Aplikacje używające kamery Garim Camera: { $names } i inne. Zamknij wszystkie okna każdej z nich i spróbuj ponownie. Jeśli ten komunikat wróci, odczekaj minutę i spróbuj ponownie.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Aplikacja na innym koncie używa kamery Garim Camera. Wyloguj to konto albo zamknij jego przeglądarkę i aplikacje do wideokonferencji, a potem spróbuj ponownie.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Nadal otwarta jest aplikacja Garim albo inna aplikacja, która od chwili otwarcia używała jakiejś kamery (przeglądarka lub aplikacja do wideokonferencji). Zamknij wszystkie jej okna i spróbuj ponownie. Jeśli ten komunikat wróci, odczekaj minutę i spróbuj ponownie. Garim może też działać na innym koncie.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Nowsza wersja aplikacji Garim jest już zainstalowana. Aby zainstalować tę wersję, najpierw odinstaluj nowszą.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim instaluje się tylko we własnym folderze w katalogu Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Folder Garim ma nietypowe uprawnienia. Usuń ten folder i uruchom instalator ponownie.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Instalator aplikacji Garim wymaga 64-bitowego systemu Windows 10 w wersji 21H2 lub nowszej na procesorze Intel lub AMD (x64). Ten komputer nie spełnia tego wymagania.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Instalator aplikacji Garim dla procesorów Arm wymaga systemu Windows 11 na procesorze Arm (ARM64). Ten komputer nie spełnia tego wymagania.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Jeśli ta wersja aplikacji Garim nie jest podpisana, zajrzyj do pliku README.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Twoje ustawienia zostały zachowane.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Otwórz Garim z menu Start.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim wymaga środowiska uruchomieniowego Microsoft Visual C++, bezpłatnego składnika firmy Microsoft, którego ten komputer jeszcze nie ma albo ma w starszej wersji. Instaluje się je raz na komputer. Pobierz je spod poniższego adresu i zainstaluj, a potem ponownie uruchom instalator aplikacji Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Pobierz i zainstaluj
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Spowoduje to pobranie środowiska uruchomieniowego Microsoft Visual C++ od firmy Microsoft, spod powyższego adresu, i jego instalację. Jest to oprogramowanie firmy Microsoft, objęte warunkami firmy Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Pobieranie od firmy Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Trwa działanie instalatora firmy Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Środowisko uruchomieniowe jest zainstalowane. Kliknij przycisk „Instaluj”, aby kontynuować.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Środowisko uruchomieniowe jest zainstalowane. Kliknij przycisk „Instaluj”, aby kontynuować, i uruchom ponownie system Windows, zanim otworzysz Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Trwała inna instalacja albo instalator firmy Microsoft został zamknięty. Odczekaj chwilę i ponownie kliknij przycisk.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Nie udało się pobrać ani zainstalować środowiska uruchomieniowego. Zainstaluj je samodzielnie spod powyższego adresu, a potem kliknij przycisk „Instaluj”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Środowisko uruchomieniowe nie jest jeszcze zainstalowane. Użyj przycisku powyżej albo zainstaluj je samodzielnie spod powyższego adresu, a potem kliknij przycisk „Instaluj”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Środowisko uruchomieniowe nie jest jeszcze zainstalowane. Zainstaluj je samodzielnie spod powyższego adresu, a potem kliknij przycisk „Instaluj”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim wymaga środowiska uruchomieniowego Microsoft Visual C++, bezpłatnego składnika firmy Microsoft, którego ten komputer jeszcze nie ma albo ma w starszej wersji. Instaluje się je raz na komputer.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Co robi instalator
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Przeczytaj to, zanim cokolwiek zostanie zainstalowane.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = Instalator instaluje Garim we własnym folderze w katalogu Program Files i dodaje go do menu Start dla wszystkich użytkowników tego komputera.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Rejestruje kamerę o nazwie Garim Camera dla wszystkich użytkowników tego komputera. Aplikacje, które wyświetlają listę kamer, mogą ją wtedy pokazywać.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Aby to wszystko usunąć, odinstaluj Garim z listy zainstalowanych aplikacji systemu Windows w obszarze Ustawienia > Aplikacje. Folder z Twoimi ustawieniami aplikacji Garim zostanie zachowany.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Gdy automatyczne aktualizacje są włączone (domyślnie są), Garim krótko po uruchomieniu, a potem mniej więcej raz dziennie podczas działania pyta GitHub, czy istnieje nowsza wersja. Sam pobiera nowszą wersję i po zapowiedzi w swoim oknie uruchamia jej instalator. System Windows prosi wtedy o Twoją zgodę.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Te żądania nie zawierają żadnych informacji o Tobie ani o tym komputerze poza tym, co zawiera każde żądanie: GitHub widzi Twój adres sieciowy, a pobieranie pokazuje, że ta kopia nie jest najnowsza. Aby to wszystko wyłączyć, otwórz Ustawienia w aplikacji Garim i wyłącz Automatyczne aktualizacje. Oświadczenie o ochronie prywatności:

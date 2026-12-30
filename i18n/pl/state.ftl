### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Twarz zakryta
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Twarz zakryta · { $app }
state-badge-resting = W spoczynku
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Trwa podgląd
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Zamykanie kamery
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Nie zwolniono kamery
state-badge-setup-needed = Wymagana konfiguracja
state-badge-normal-camera = Zwykła kamera w użyciu
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Zwykła kamera w użyciu · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Szukanie twarzy
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Szukanie twarzy · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Zatrzymany
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Przygotowywanie
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Przygotowywanie · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Nikogo w kadrze
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Nikogo w kadrze · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Nie można zakryć
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Obraz innej aplikacji
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Brak połączenia
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Sprawdź kamerę
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Brak kamery
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Sprawdź kamerę
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Twarze niezakryte
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Twarze niezakryte · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Twoja twarz jest widoczna bez zakrycia w aplikacji { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Nie znaleziono twarzy, więc obraz jest rozmyty
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Nie znaleziono twarzy. Obraz pozostaje rozmyty, dopóki Garim nie może potwierdzić, że jego ikona jest w zasobniku systemowym
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Nie znaleziono twarzy, więc wysyłany jest czarny obraz
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Nie znaleziono twarzy, więc ostatni obraz jest wysyłany jako stopklatka
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Nie znaleziono twarzy, więc obraz jest wysyłany bez zmian
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Teraz nie można umieścić maski, więc ostatni obraz jest wysyłany jako stopklatka
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = Twarz nie ma jeszcze maski, więc jest rozmyta
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = Nie można użyć opcji „Maska”, więc twarze są rozmyte
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Twarz, na której nie można teraz umieścić maski, jest widoczna
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Zakrywanie jest ustawione na „Brak”, ale to nie obowiązuje, dopóki Garim nie może potwierdzić, że jego ikona jest w zasobniku systemowym
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = Tło jest przygotowywane, więc cały obraz jest rozmyty
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = Tło jest przygotowywane, więc wysyłany jest tylko obraz tła
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = Tło jest przygotowywane, więc wysyłany jest tylko jednolity obraz
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = Efekt tła nie może działać, więc cały obraz jest rozmyty
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = Efekt tła nie może działać, więc wysyłany jest tylko obraz tła
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = Efekt tła nie może działać, więc wysyłany jest tylko jednolity obraz
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Nie można używać obrazków większych niż 15 MB
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Nie można używać obrazków, których bok ma więcej niż 4096 pikseli
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Tego pliku nie można odczytać jako obrazka PNG ani JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = Na tym obrazku nie ma nic do narysowania
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Nie udało się zapisać Twojego obrazka, więc nie jest używany
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Nie udało się usunąć kopii obrazka
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Nie można znaleźć Twojego obrazka. Wybierz go ponownie
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Twój obrazek nie zakrywa całej twarzy
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Nie znaleziono twarzy. Przy obecnym ustawieniu obraz byłby wysyłany bez zmian
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim się zatrzymał. Aplikacja do wideokonferencji może nadal pokazywać Twój ostatni obraz z niezakrytą twarzą
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Zakrywanie jest ustawione na „Brak”, więc twarze są wysyłane bez zakrycia
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Zakrywanie jest ustawione na „Brak”. Twarze nie są zakrywane
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim nie wysyła wideo
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Nie udało się zakryć twarzy, więc kamera została wyłączona
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim nie mógł przygotować się do otwarcia kamery. Spróbuj ponownie albo zakończ Garim i otwórz go ponownie
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Nie udało się uruchomić zakrywania twarzy, więc wysyłany jest pusty obraz
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Inna aplikacja przesyła obraz do kamery Garim Camera. To nie jest obraz z aplikacji Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim nie może przesłać obrazu do kamery Garim Camera. Do aplikacji do wideokonferencji nic nie trafia
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Nie można otworzyć kamery. Może jej używać inna aplikacja albo została odłączona
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = Kamera nie dostarcza obrazu, którego Garim może użyć
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Żadna kamera nie jest podłączona. Podłącz kamerę, a potem kliknij „Spróbuj ponownie”
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim nie może użyć formatu obrazu tej kamery
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Nie udało się uruchomić zakrywania twarzy. Kamera nie została włączona
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim uruchomi się, gdy tylko zezwolisz na dostęp do kamery
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = Nie można znaleźć wybranej kamery. Podłącz ją albo wybierz inną
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim nie mógł zwolnić kamery. Jeśli zakończysz Garim, kamera zostanie zwolniona
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Wybierz kamerę Garim Camera w ustawieniach kamery w aplikacji do wideokonferencji
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Ta kopia aplikacji Garim nie może sama się zaktualizować. Co zrobić, wyjaśnia ekran „Ustawienia” > „Wersja”
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = Aktualizacja nie została zainstalowana. Co zrobić, wyjaśnia ekran „Ustawienia” > „Wersja”
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Zamknij komunikat

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Dostęp do kamery jest wyłączony
        [windows] Dostęp do kamery jest wyłączony
       *[linux] Brak uprawnień do otwarcia kamery
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Włącz dostęp do kamery dla aplikacji Garim w Ustawieniach systemowych. Potem zakończ Garim i otwórz go ponownie
        [windows] Włącz w Ustawieniach dostęp do kamery dla aplikacji klasycznych
       *[linux] Sprawdź, czy Twoje konto może używać kamery
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Otwórz ustawienia kamery
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Jak przełączyć
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Spróbuj ponownie
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Wybierz kamerę

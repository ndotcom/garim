### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Ustawienia
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Kamera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Kamera domyślna
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Kamera domyślna ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · niepodłączona
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Kamera bez nazwy
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = Używana kamera zmieni się, gdy aplikacja wideo się rozłączy.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Gdy Garim nie znajduje twarzy
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Rozmyj cały obraz
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Wyłącz wideo
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Zatrzymaj na ostatniej scenie
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Pokaż bez zmian
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Nieużywane, gdy zakrywanie jest ustawione na „Brak”
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Gdy Garim nie znajduje twarzy, cały obraz jest mocno rozmywany.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Gdy Garim nie znajduje twarzy, cały obraz staje się czarny.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Gdy twarzy nie da się zakryć, na przykład przy mocnym obrocie głowy, obraz zastyga na ostatniej zakrytej scenie.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Nawet gdy Garim nie znajduje twarzy, obraz jest wysyłany bez zmian, bez zakrycia.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Pokazywać obraz bez zmian, gdy Garim nie znajduje twarzy?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Gdy Garim nie znajduje twarzy, niezakryty obraz trafia bez zmian do aplikacji do wideokonferencji.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Gdy okno aplikacji Garim jest zminimalizowane, zamknięte (Garim działa wtedy dalej w zasobniku systemowym) albo pokazuje Ustawienia, Pomoc lub ekran otwarty z Ustawień, to ustawienie nie jest używane: po chwili zamiast niego używane jest ustawienie „Rozmyj cały obraz”.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Zostaw zakryte
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Pokaż bez zmian
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Rozmiar zakrycia
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Duży
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Dopasowany
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Bardzo duży
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Użyj języka systemu
# Each language by its own name, the same text in every locale: names, not
# translations.
language-name-en = English
language-name-ko = 한국어
language-name-de = Deutsch
language-name-es = Español
language-name-fr = Français
language-name-pt-br = Português (Brasil)
language-name-id = Bahasa Indonesia
language-name-pl = Polski
language-name-tr = Türkçe
language-name-ru = Русский
language-name-uk = Українська
language-name-vi = Tiếng Việt
# draft (A4-6): not yet confirmed by the maintainer
settings-language-note = Zmiana nastąpi przy następnym otwarciu aplikacji.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Automatyczne aktualizacje
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Włączone
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Wyłączone
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim sam pobiera nowe wersje. Gdy otworzysz jego okno, najpierw Cię uprzedzi, a potem poprosi system Windows o instalację.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = Dlaczego powstał Garim
